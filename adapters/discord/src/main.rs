// SPDX-License-Identifier: AGPL-3.0-only
mod birthdays;
mod config;
mod configure;
#[cfg(test)]
mod fake;
mod gateway;
mod http;
mod members;
mod moderation;
mod roles;
mod settings;
mod translate;
mod vault;

use std::{env, process::ExitCode};

use serenity::all::{Http, UserId};
use url::Url;

use config::{Config, HttpConfig};
use settings::Store;

#[derive(Clone)]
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
    let store = match Store::open(config.guild) {
        Ok(store) => store,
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
        "run" => ("ejecutar el bot", gateway::run(config, store).await),
        _ => {
            if config::data_key().is_ok() {
                println!("Clave de los cumpleaños válida.");
            }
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
