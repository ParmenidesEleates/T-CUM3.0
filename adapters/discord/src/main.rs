// SPDX-License-Identifier: AGPL-3.0-only
mod absences;
mod access_admin;
mod access_store;
mod admin;
mod agenda;
mod antiraid;
mod antispam;
mod appeals;
mod args;
mod attendance;
mod attention_store;
mod automod;
mod birthdays;
mod case_notices;
mod cases;
mod channels;
mod community;
mod community_store;
mod config;
mod configure;
mod containment_store;
mod diagnostic_checks;
mod diagnostics;
mod directory;
mod dispatch;
mod draft;
mod drawing;
mod entry_store;
mod event_time;
#[cfg(test)]
mod fake;
mod faq;
mod forms;
mod gateway;
mod history_store;
mod http;
mod info;
mod instance_report;
mod inventory;
mod invitations;
mod member_roles;
mod members;
mod moderation;
mod notices;
mod previews;
mod privacy;
mod purge;
mod record;
mod recovery;
mod reminders;
mod role_admin;
mod roles;
mod sanctions;
mod sealed;
mod settings;
mod tickets;
mod translate;
mod utilities;
mod vault;
mod verification;
mod visibility;
mod warnings;

use std::{env, ffi::OsString, io::Write, process::ExitCode};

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

/// La misma definición que se registra, sin abrir ajustes ni consultar Discord.
fn catalog() -> ExitCode {
    let mut out = std::io::stdout().lock();
    let entries = translate::definitions().collect::<Vec<_>>();
    if serde_json::to_writer_pretty(&mut out, &entries).is_err() || writeln!(out).is_err() {
        eprintln!("No pude escribir el catálogo.");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

#[tokio::main]
async fn main() -> ExitCode {
    // Sin configuración ni transporte. Las rutas pueden no ser Unicode.
    let raw: Vec<OsString> = env::args_os().skip(1).collect();
    if let Some((mode, rest)) = raw.split_first()
        && mode == "backup"
    {
        return recovery::run(rest);
    }
    let mut args = env::args().skip(1);
    let mode = args.next().unwrap_or_default();
    if mode == "--version" && args.len() == 0 {
        println!("{}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    let http = match (mode.as_str(), args.next().as_deref(), args.len()) {
        ("catalog", None, 0) => return catalog(),
        ("check", Some("gateway"), 0) | ("register" | "run", None, 0) => false,
        ("check", Some("http"), 0) | ("serve", None, 0) => true,
        ("check", None, 0) => HttpConfig::is_selected(),
        _ => {
            eprintln!(
                "Uso: bot-discord <--version|catalog|check [gateway|http]|register|run|serve|backup>"
            );
            return ExitCode::from(2);
        }
    };
    if http {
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
            match config::optional_data_key() {
                Ok(Some(_)) => {
                    println!("Formato válido de la clave de datos para cumpleaños y soporte.")
                }
                Ok(None) => println!(
                    "Sin clave de datos. Los cumpleaños y el soporte quedan deshabilitados."
                ),
                Err(error) => {
                    eprintln!("{error}");
                    return ExitCode::from(2);
                }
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
