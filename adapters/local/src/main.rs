// SPDX-License-Identifier: AGPL-3.0-only
//! Adaptador de diagnóstico sin red. Nunca comparte estado con el servicio en línea.

use std::{
    env,
    process::ExitCode,
    time::{SystemTime, UNIX_EPOCH},
};

use bot_application::{
    Access, Application, Capabilities, Operation, Reply, SessionEvent,
    access::Granted,
    event_time::{EventTime, Relative, TimeAction},
    modules::Modules,
};

struct Action {
    name: &'static str,
    description: &'static str,
    /// Sin operación, la acción solo simula un evento local.
    operation: Option<Operation>,
}

const ACTIONS: &[Action] = &[
    Action {
        name: "ayuda",
        description: "Mostrá las acciones disponibles.",
        operation: Some(Operation::GetHelp),
    },
    Action {
        name: "ping",
        description: "Comprobá si la aplicación responde.",
        operation: Some(Operation::CheckHealth),
    },
    Action {
        name: "estado",
        description: "Consultá el diagnóstico de esta ejecución.",
        operation: Some(Operation::ReadDiagnostics),
    },
    Action {
        name: "fuente",
        description: "Consultá dónde están el código y la licencia.",
        operation: Some(Operation::GetSource),
    },
    Action {
        name: "fecha",
        description: "Convertí una fecha y hora a segundos Unix. Usá AAAA-MM-DD HH:MM ±HH:MM.",
        operation: Some(Operation::EventTime(TimeAction::Date)),
    },
    Action {
        name: "cuenta-atras",
        description: "Consultá la diferencia en segundos. Usá AAAA-MM-DD HH:MM ±HH:MM.",
        operation: Some(Operation::EventTime(TimeAction::Countdown)),
    },
    Action {
        name: "reanudar",
        description: "Simulá la reanudación de una sesión.",
        operation: None,
    },
];

fn usage() -> ExitCode {
    let names: Vec<_> = ACTIONS.iter().map(|action| action.name).collect();
    eprintln!("Uso: bot-local [--operador] <{}> ...", names.join("|"));
    eprintln!("Horario de ejemplo: bot-local fecha 2028-02-29 20:30 -03:00");
    ExitCode::from(2)
}

fn help(access: Access) {
    println!("Acciones de la consola:");
    for action in ACTIONS {
        if action.operation.is_none_or(|op| access.check(op).is_ok()) {
            println!("  {}: {}", action.name, action.description);
        }
    }
    println!("AGPL-3.0-only");
}

fn main() -> ExitCode {
    let mut args = env::args().skip(1).peekable();
    let inspect_runtime = args.next_if(|arg| arg == "--operador").is_some();
    if args.peek().is_none() {
        return usage();
    }
    let app = Application::default();
    let access = Access {
        capabilities: Capabilities {
            inspect_runtime,
            ..Capabilities::default()
        },
        granted: Granted::NONE,
        modules: Modules::ALL_ENABLED,
    };
    app.observe(SessionEvent::Started);
    let mut code = ExitCode::SUCCESS;
    while let Some(arg) = args.next() {
        let Some(action) = ACTIONS.iter().find(|action| action.name == arg) else {
            return usage();
        };
        let Some(operation) = action.operation else {
            app.observe(SessionEvent::Resumed);
            continue;
        };
        match app.execute(operation, access) {
            Reply::EventTime(action) => {
                let (Some(date), Some(clock), Some(zone)) = (args.next(), args.next(), args.next())
                else {
                    return usage();
                };
                let Ok(event) = EventTime::parse(&date, &clock, &zone) else {
                    eprintln!("Fecha, hora o desplazamiento UTC inválido.");
                    return usage();
                };
                match action {
                    TimeAction::Date => println!("Segundos Unix: {}", event.unix()),
                    TimeAction::Countdown => {
                        let Ok(now) = SystemTime::now().duration_since(UNIX_EPOCH) else {
                            eprintln!("No se pudo leer una hora válida del sistema.");
                            return ExitCode::FAILURE;
                        };
                        match event.relative_to(now.as_secs()) {
                            Relative::Future(seconds) => println!("Faltan {seconds} s"),
                            Relative::Now => println!("Es ahora"),
                            Relative::Past(seconds) => println!("Pasaron {seconds} s"),
                        }
                    }
                }
            }
            Reply::Help(granted) => help(granted),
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
            Reply::Authorized | Reply::Denied(_) => {
                eprintln!("Acceso denegado al diagnóstico local.");
                code = ExitCode::FAILURE;
            }
        }
    }
    code
}
