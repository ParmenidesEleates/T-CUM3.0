// SPDX-License-Identifier: AGPL-3.0-only
//! Recepción de comandos por HTTP firmado. Este modo funciona sin el token del bot.
//! No registrar encabezados, contenido ni errores de lectura: pueden identificar a una persona.
use std::{
    collections::HashMap,
    convert::Infallible,
    io,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use bot_application::{Access, Application, access::Granted, modules::Modules};
use http_body_util::{BodyExt, Full, Limited};
use hyper::{
    Method, Request, Response, StatusCode,
    body::{Bytes, Incoming},
    header::CONTENT_TYPE,
    server::conn::http1,
    service::service_fn,
};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde_json::{Value, json};
use serenity::{
    all::{GuildId, Interaction},
    interactions_endpoint::Verifier,
};
use tokio::{
    net::TcpListener,
    sync::Semaphore,
    time::{sleep, timeout},
};

use crate::{
    Mode,
    config::HttpConfig,
    translate::{self, Features},
};

#[cfg(test)]
mod tests;

const PATH: &str = "/discord";
const MAX_BODY: usize = 64 * 1024;
const MAX_CONNECTIONS: usize = 128;
/// Diferencia admitida, en segundos, entre la firma y el reloj local.
const WINDOW: u64 = 300;

struct Endpoint {
    app: Application,
    guild: GuildId,
    mode: Mode,
    verifier: Verifier,
    /// Comandos atendidos dentro de la ventana, con la hora de su firma.
    seen: Mutex<HashMap<u64, u64>>,
}

impl Endpoint {
    fn new(verifier: Verifier, guild: GuildId, source: url::Url) -> Self {
        Self {
            app: Application::default(),
            guild,
            mode: Mode::Public(source),
            verifier,
            seen: Mutex::default(),
        }
    }

    fn answer(
        &self,
        signature: &str,
        timestamp: &str,
        body: &[u8],
        now: u64,
    ) -> Result<Value, StatusCode> {
        // La firma se comprueba antes de interpretar cualquier dato recibido.
        self.verifier
            .verify(signature, timestamp, body)
            .map_err(|()| StatusCode::UNAUTHORIZED)?;
        let signed_at: u64 = timestamp.parse().map_err(|_| StatusCode::UNAUTHORIZED)?;
        if signed_at.abs_diff(now) > WINDOW {
            eprintln!("Pedido fuera de plazo. Revisá la hora de este equipo.");
            return Err(StatusCode::UNAUTHORIZED);
        }
        match serde_json::from_slice(body).map_err(|_| StatusCode::BAD_REQUEST)? {
            Interaction::Ping(_) => Ok(json!({ "type": 1 })),
            Interaction::Command(command) => {
                // Una misma firma admite varias escrituras. El ID firmado es único.
                if !self.is_first(command.id.get(), signed_at, now) {
                    return Err(StatusCode::UNAUTHORIZED);
                }
                let (operation, capabilities) =
                    translate::request(&command, self.guild).ok_or(StatusCode::BAD_REQUEST)?;
                // Sin token no hay ajustes. Los comandos opcionales tampoco pueden actuar.
                let access = Access {
                    capabilities,
                    granted: Granted::NONE,
                    modules: Modules::ALL_ENABLED,
                };
                let reply = self.app.execute(operation, access);
                let features = Features::default();
                let response = translate::response(&command, reply, &self.mode, &features, now);
                serde_json::to_value(response).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
            }
            _ => Err(StatusCode::BAD_REQUEST),
        }
    }

    fn is_first(&self, id: u64, signed_at: u64, now: u64) -> bool {
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        seen.retain(|_, time| time.saturating_add(WINDOW) >= now);
        seen.insert(id, signed_at).is_none()
    }

    async fn receive(&self, request: Request<Incoming>) -> Result<Value, StatusCode> {
        if request.uri().path() != PATH {
            return Err(StatusCode::NOT_FOUND);
        }
        if request.method() != Method::POST {
            return Err(StatusCode::METHOD_NOT_ALLOWED);
        }
        let (parts, body) = request.into_parts();
        let header = |name: &str| {
            parts
                .headers
                .get(name)
                .and_then(|value| value.to_str().ok())
                .ok_or(StatusCode::UNAUTHORIZED)
        };
        let signature = header("x-signature-ed25519")?;
        let timestamp = header("x-signature-timestamp")?;
        let body = timeout(
            Duration::from_secs(5),
            Limited::new(body, MAX_BODY).collect(),
        )
        .await
        .map_err(|_| StatusCode::REQUEST_TIMEOUT)?
        .map_err(|_| StatusCode::PAYLOAD_TOO_LARGE)?
        .to_bytes();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
            .as_secs();
        self.answer(signature, timestamp, &body, now)
    }
}

fn render(answer: Result<Value, StatusCode>) -> Response<Full<Bytes>> {
    let (status, body) = match answer {
        Ok(value) => (StatusCode::OK, value.to_string()),
        Err(status) => (status, String::new()),
    };
    let mut response = Response::new(Full::from(body));
    *response.status_mut() = status;
    if status == StatusCode::OK {
        response.headers_mut().insert(
            CONTENT_TYPE,
            hyper::header::HeaderValue::from_static("application/json"),
        );
    }
    response
}

pub async fn serve(config: HttpConfig) -> io::Result<()> {
    let listener = TcpListener::bind(config.listen).await?;
    println!("Escuchando en http://{}{PATH}", listener.local_addr()?);
    if !config.listen.ip().is_loopback() {
        println!("El puerto acepta conexiones de otros equipos sin cifrar. Usá un proxy HTTPS.");
    }
    let endpoint = Arc::new(Endpoint::new(config.verifier, config.guild, config.source));
    let slots = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let stop = tokio::signal::ctrl_c();
    tokio::pin!(stop);
    loop {
        let next = async {
            let slot = slots.clone().acquire_owned().await;
            (slot, listener.accept().await)
        };
        let (slot, accepted) = tokio::select! {
            signal = &mut stop => return signal,
            next = next => next,
        };
        let Ok((stream, _)) = accepted else {
            // Por ejemplo, demasiados archivos abiertos. Evitar un ciclo sin pausa.
            sleep(Duration::from_secs(1)).await;
            continue;
        };
        let endpoint = endpoint.clone();
        tokio::spawn(async move {
            let _slot = slot;
            let service = service_fn(|request| async {
                Ok::<_, Infallible>(render(endpoint.receive(request).await))
            });
            let _ = http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(Duration::from_secs(10))
                .serve_connection(TokioIo::new(stream), service)
                .await;
        });
    }
}
