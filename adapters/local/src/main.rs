// SPDX-License-Identifier: AGPL-3.0-only
//! Adaptador de diagnóstico sin red. Nunca comparte estado con el servicio en línea.

use std::{env, process::ExitCode};

use bot_application::{Application, Capabilities, Operation, Reply, SessionEvent};

const USAGE: &str = "Uso: bot-local [--operador] <ping|estado|fuente|reanudar> ...";

fn main() -> ExitCode {
    let mut args = env::args().skip(1).peekable();
    let inspect_runtime = args.next_if(|arg| arg == "--operador").is_some();
    if args.peek().is_none() {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }
    let app = Application::default();
    let access = Capabilities {
        inspect_runtime,
        ..Capabilities::default()
    };
    app.observe(SessionEvent::Started);
    let mut code = ExitCode::SUCCESS;
    for arg in args {
        let operation = match arg.as_str() {
            "ping" => Operation::CheckHealth,
            "estado" => Operation::ReadDiagnostics,
            "fuente" => Operation::GetSource,
            "reanudar" => {
                app.observe(SessionEvent::Resumed);
                continue;
            }
            _ => {
                eprintln!("{USAGE}");
                return ExitCode::from(2);
            }
        };
        match app.execute(operation, access) {
            Reply::Alive => println!("Pong"),
            Reply::Diagnostics(stats) => println!(
                "Activo {} s | aceptadas {} | denegadas {} | sesiones {} | reanudaciones {}",
                stats.uptime.as_secs(),
                stats.accepted,
                stats.denied,
                stats.sessions,
                stats.recoveries
            ),
            Reply::Source => println!(
                "AGPL-3.0-only | Código local en crates/ y adapters/ | Licencia en LICENSE"
            ),
            // La consola no ofrece moderación. No hay personas sobre las que actuar.
            Reply::Authorized | Reply::Forbidden => {
                eprintln!("Acceso denegado al diagnóstico local.");
                code = ExitCode::FAILURE;
            }
        }
    }
    code
}
