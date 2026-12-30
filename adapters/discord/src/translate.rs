// SPDX-License-Identifier: AGPL-3.0-only
//! Traducción sin red. El mismo catálogo define el registro y la recepción.
use crate::Mode;
use bot_application::{Capabilities, Operation, Reply};
use serenity::all::{
    CommandInteraction, CommandType, CreateAllowedMentions, CreateCommand,
    CreateInteractionResponse, CreateInteractionResponseMessage, GuildId, InteractionContext,
    Permissions,
};

#[cfg(test)]
pub mod tests;

struct Command {
    name: &'static str,
    description: &'static str,
    operation: Operation,
}

const COMMANDS: &[Command] = &[
    Command {
        name: "fuente",
        description: "Consultá el código fuente, su licencia, la política de privacidad y los términos.",
        operation: Operation::GetSource,
    },
    Command {
        name: "ping",
        description: "Comprobá si el bot responde.",
        operation: Operation::CheckHealth,
    },
    Command {
        name: "estado",
        description: "Consultá el tiempo de actividad y las solicitudes de esta instancia.",
        operation: Operation::ReadDiagnostics,
    },
];

pub fn definitions() -> impl Iterator<Item = CreateCommand> {
    COMMANDS.iter().map(|command| {
        let definition = CreateCommand::new(command.name)
            .kind(CommandType::ChatInput)
            .description(command.description);
        match command.operation {
            Operation::ReadDiagnostics => {
                definition.default_member_permissions(Permissions::MANAGE_GUILD)
            }
            Operation::CheckHealth | Operation::GetSource => definition,
        }
    })
}

pub fn request(command: &CommandInteraction, guild: GuildId) -> Option<(Operation, Capabilities)> {
    if command.guild_id != Some(guild)
        || command.data.guild_id != Some(guild)
        || command
            .context
            .is_some_and(|ctx| ctx != InteractionContext::Guild)
        || command.data.kind != CommandType::ChatInput
        || !command.data.options.is_empty()
    {
        return None;
    }
    let spec = COMMANDS
        .iter()
        .find(|spec| spec.name == command.data.name)?;
    // Los permisos de la aplicación no describen a la persona que invocó el comando.
    let permissions = command
        .member
        .as_ref()
        .and_then(|member| member.permissions);
    let inspect_runtime = permissions
        .is_some_and(|p| p.intersects(Permissions::MANAGE_GUILD | Permissions::ADMINISTRATOR));
    Some((spec.operation, Capabilities { inspect_runtime }))
}

pub fn response(reply: Reply, mode: &Mode) -> CreateInteractionResponse {
    let content = match reply {
        Reply::Alive => "Pong. El bot está activo.".into(),
        Reply::Diagnostics(stats) => {
            let mut text = format!(
                "**Estado de la instancia**\nActividad: {} s\nSolicitudes aceptadas: {} · denegadas: {}",
                stats.uptime.as_secs(),
                stats.accepted,
                stats.denied,
            );
            // El modo HTTP no abre sesiones del Gateway.
            if stats.sessions > 0 {
                text.push_str(&format!(
                    "\nSesiones: {} · reanudaciones: {}",
                    stats.sessions, stats.recoveries
                ));
            }
            text
        }
        Reply::Source => match mode {
            Mode::Public(_) => {
                "Descargá gratis el código fuente de esta versión, bajo GNU AGPL v3.".into()
            }
            Mode::Private(_) => {
                "Código local en crates/ y adapters/. Consultá LICENSE en el proyecto.".into()
            }
        },
        Reply::Forbidden => {
            "Necesitás el permiso de gestionar el servidor para consultar el estado.".into()
        }
    };
    let mut content = match mode {
        Mode::Public(source) => format!("{content}\nCódigo fuente · AGPL-3.0-only · <{source}>"),
        Mode::Private(_) => format!("{content}\nPrueba privada · AGPL-3.0-only"),
    };
    if matches!(reply, Reply::Source) {
        content.push_str(concat!(
            "\n[Privacidad](https://github.com/ParmenidesEleates/T-CUM3.0/blob/main/PRIVACY.md)",
            " · [Términos](https://github.com/ParmenidesEleates/T-CUM3.0/blob/main/TERMS.md)",
            "\nSoporte por mensaje privado a la administración del servidor.",
        ));
    }
    let message = CreateInteractionResponseMessage::new()
        .content(content)
        .ephemeral(true)
        .allowed_mentions(CreateAllowedMentions::new());
    CreateInteractionResponse::Message(message)
}
