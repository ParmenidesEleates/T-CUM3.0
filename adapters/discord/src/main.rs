// SPDX-License-Identifier: AGPL-3.0-only
mod config;
mod http;
mod moderation;
mod translate;

use std::{env, process::ExitCode, time::Duration};

use bot_application::{Application, Reply, SessionEvent};
use serenity::all::{
    Client, Context, EventHandler, GatewayIntents, GuildId, Http, Interaction, Ready, ResumedEvent,
    UserId,
};
use serenity::async_trait;
use tokio::time::timeout;
use url::Url;

use config::{Config, HttpConfig};

struct Gateway {
    app: Application,
    guild: GuildId,
    mode: Mode,
}

enum Mode {
    Private(UserId),
    Public(Url),
}

impl Mode {
    fn allows(&self, user: UserId) -> bool {
        match self {
            Self::Private(owner) => user == *owner,
            Self::Public(_) => true,
        }
    }
}

// Los errores HTTP completos pueden incluir el token de una interacción en la URL.
fn report(action: &str, error: serenity::Error) {
    if let serenity::Error::Http(http) = &error
        && let Some(status) = http.status_code()
    {
        eprintln!("Error al {action} (HTTP {}).", status.as_u16());
        return;
    }
    eprintln!("Error al {action}. Revisá la conexión y las credenciales.");
}

#[async_trait]
impl EventHandler for Gateway {
    async fn ready(&self, _: Context, _: Ready) {
        self.app.observe(SessionEvent::Started);
        println!("Sesión iniciada.");
    }

    async fn resume(&self, _: Context, _: ResumedEvent) {
        self.app.observe(SessionEvent::Resumed);
        println!("Sesión reanudada.");
    }

    async fn interaction_create(&self, ctx: Context, interaction: Interaction) {
        let Interaction::Command(command) = interaction else {
            return;
        };
        if !self.mode.allows(command.user.id) {
            return;
        }
        let Some((operation, capabilities)) = translate::request(&command, self.guild) else {
            return;
        };
        let reply = self.app.execute(operation, capabilities);
        if reply == Reply::Authorized {
            moderation::handle(&ctx.http, &command, self.guild, &self.mode).await;
            return;
        }
        let response = translate::response(reply, &self.mode);
        // Estas operaciones son inmediatas. La moderación difiere la respuesta.
        match timeout(
            Duration::from_millis(2500),
            command.create_response(&ctx.http, response),
        )
        .await
        {
            Ok(Ok(())) => {}
            Ok(Err(error)) => report("responder a la interacción", error),
            Err(_) => eprintln!("Se agotó el plazo local de respuesta."),
        }
    }
}

async fn register(config: Config) -> serenity::Result<()> {
    let http = Http::new(&config.token);
    http.set_application_id(http.get_current_application_info().await?.id);
    for command in translate::definitions() {
        // Alta individual para conservar los demás comandos de la aplicación.
        let saved = config.guild.create_command(&http, command).await?;
        println!("Registrado /{}", saved.name);
    }
    Ok(())
}

async fn run(config: Config) -> serenity::Result<()> {
    let mode = match config.source {
        Some(url) => Mode::Public(url),
        None => {
            let app = Http::new(&config.token)
                .get_current_application_info()
                .await?;
            let owner = app
                .team
                .map(|team| team.owner_user_id)
                .or_else(|| app.owner.map(|user| user.id))
                .ok_or(serenity::Error::Other(
                    "No se pudo identificar al propietario.",
                ))?;
            Mode::Private(owner)
        }
    };
    let gateway = Gateway {
        app: Application::default(),
        guild: config.guild,
        mode,
    };
    let mut client = Client::builder(&config.token, GatewayIntents::empty())
        .event_handler(gateway)
        .await?;
    let shards = client.shard_manager.clone();
    tokio::select! {
        result = client.start() => result,
        signal = tokio::signal::ctrl_c() => {
            signal?;
            shards.shutdown_all().await;
            Ok(())
        }
    }
}

async fn serve(mode: &str) -> ExitCode {
    let config = match HttpConfig::load() {
        Ok(config) => config,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::from(2);
        }
    };
    if mode == "check" {
        println!("Formato de configuración HTTP válido. Sin conexión ni verificación remota.");
        return ExitCode::SUCCESS;
    }
    match http::serve(config).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => {
            eprintln!("No se pudo abrir el puerto local. Revisá BOT_LISTEN y si ya está en uso.");
            ExitCode::FAILURE
        }
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let mut args = env::args().skip(1);
    let mode = args.next().unwrap_or_default();
    if !matches!(mode.as_str(), "check" | "register" | "run" | "serve") || args.next().is_some() {
        eprintln!("Uso: bot-discord <check|register|run|serve>");
        return ExitCode::from(2);
    }
    if mode == "serve" || mode == "check" && HttpConfig::is_selected() {
        return serve(&mode).await;
    }
    let config = match Config::load() {
        Ok(config) => config,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::from(2);
        }
    };
    if config.source.is_none() {
        println!("Prueba privada. Solo responderé a la cuenta propietaria de la aplicación.");
    }
    let (action, result) = match mode.as_str() {
        "register" => ("registrar comandos", register(config).await),
        "run" => ("ejecutar el bot", run(config).await),
        _ => {
            println!("Formato de configuración válido. Sin conexión ni verificación remota.");
            return ExitCode::SUCCESS;
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            report(action, error);
            ExitCode::FAILURE
        }
    }
}
