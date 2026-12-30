// SPDX-License-Identifier: AGPL-3.0-only
//! Traducción sin red. El mismo catálogo define el registro y la recepción.
use crate::{Mode, birthdays, configure, moderation};
use bot_application::{Capabilities, Moderation, Operation, Reply, Setting};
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
    Command {
        name: "silenciar",
        description: "Impedí que una persona escriba o hable durante un tiempo.",
        operation: Operation::Moderate(Moderation::Timeout),
    },
    Command {
        name: "desilenciar",
        description: "Quitá el silencio de una persona antes de tiempo.",
        operation: Operation::Moderate(Moderation::Timeout),
    },
    Command {
        name: "expulsar",
        description: "Expulsá a una persona. Puede volver con una invitación.",
        operation: Operation::Moderate(Moderation::Kick),
    },
    Command {
        name: "banear",
        description: "Impedí que una persona vuelva a entrar al servidor.",
        operation: Operation::Moderate(Moderation::Ban),
    },
    Command {
        name: "desbanear",
        description: "Permití que una persona baneada vuelva a entrar.",
        operation: Operation::Moderate(Moderation::Ban),
    },
    Command {
        name: "limpiar",
        description: "Borrá mensajes recientes de este canal.",
        operation: Operation::Moderate(Moderation::ManageMessages),
    },
    Command {
        name: "bienvenida",
        description: "Configurá el mensaje para quienes entran al servidor.",
        operation: Operation::Configure(Setting::Messages),
    },
    Command {
        name: "despedida",
        description: "Configurá el mensaje para cuando alguien se va del servidor.",
        operation: Operation::Configure(Setting::Messages),
    },
    Command {
        name: "cumple",
        description: "Guardá, consultá o borrá tu cumpleaños.",
        operation: Operation::OwnBirthday,
    },
    Command {
        name: "cumple-avisos",
        description: "Configurá el saludo de cumpleaños.",
        operation: Operation::Configure(Setting::Messages),
    },
    Command {
        name: "ajustes",
        description: "Consultá los mensajes, los saludos y el rol automático configurados.",
        operation: Operation::Configure(Setting::Messages),
    },
    Command {
        name: "rol-automatico",
        description: "Configurá el rol que recibe cada persona nueva.",
        operation: Operation::Configure(Setting::Roles),
    },
    Command {
        name: "panel-roles",
        description: "Publicá en este canal un mensaje con botones para elegir roles.",
        operation: Operation::Configure(Setting::Roles),
    },
];

fn setting_permission(setting: Setting) -> Permissions {
    match setting {
        Setting::Messages => Permissions::MANAGE_GUILD,
        Setting::Roles => Permissions::MANAGE_ROLES,
    }
}

/// Permiso de Discord que habilita cada acción, tanto para la persona como para el bot.
pub fn permission(action: Moderation) -> Permissions {
    match action {
        Moderation::Timeout => Permissions::MODERATE_MEMBERS,
        Moderation::Kick => Permissions::KICK_MEMBERS,
        Moderation::Ban => Permissions::BAN_MEMBERS,
        Moderation::ManageMessages => Permissions::MANAGE_MESSAGES,
    }
}

pub fn definitions() -> impl Iterator<Item = CreateCommand> {
    COMMANDS.iter().map(|command| {
        let definition = CreateCommand::new(command.name)
            .kind(CommandType::ChatInput)
            .description(command.description)
            .set_options(match command.operation {
                Operation::Moderate(_) => moderation::options(command.name),
                Operation::Configure(_) => configure::options(command.name),
                Operation::OwnBirthday => birthdays::options(),
                _ => Vec::new(),
            });
        match command.operation {
            Operation::ReadDiagnostics => {
                definition.default_member_permissions(Permissions::MANAGE_GUILD)
            }
            Operation::Moderate(action) => {
                definition.default_member_permissions(permission(action))
            }
            Operation::Configure(setting) => {
                definition.default_member_permissions(setting_permission(setting))
            }
            Operation::CheckHealth
            | Operation::GetSource
            | Operation::ChooseRole
            | Operation::OwnBirthday => definition,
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
    {
        return None;
    }
    let spec = COMMANDS
        .iter()
        .find(|spec| spec.name == command.data.name)?;
    // Los datos de una acción se validan por separado, después de autorizarla.
    if !matches!(
        spec.operation,
        Operation::Moderate(_) | Operation::Configure(_) | Operation::OwnBirthday
    ) && !command.data.options.is_empty()
    {
        return None;
    }
    // Los permisos de la aplicación no describen a la persona que invocó el comando.
    let permissions = command
        .member
        .as_ref()
        .and_then(|member| member.permissions)
        .unwrap_or(Permissions::empty());
    let has = |required| permissions.intersects(required | Permissions::ADMINISTRATOR);
    Some((
        spec.operation,
        Capabilities {
            inspect_runtime: has(Permissions::MANAGE_GUILD),
            timeout_members: has(permission(Moderation::Timeout)),
            kick_members: has(permission(Moderation::Kick)),
            ban_members: has(permission(Moderation::Ban)),
            manage_messages: has(permission(Moderation::ManageMessages)),
            configure_messages: has(setting_permission(Setting::Messages)),
            configure_roles: has(setting_permission(Setting::Roles)),
        },
    ))
}

/// Toda respuesta ofrece las fuentes.
pub fn with_footer(content: String, mode: &Mode) -> String {
    match mode {
        Mode::Public(source) => format!("{content}\nCódigo fuente · AGPL-3.0-only · <{source}>"),
        Mode::Private(_) => format!("{content}\nPrueba privada · AGPL-3.0-only"),
    }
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
        // El Gateway ejecuta la acción. El modo HTTP no tiene el token necesario.
        Reply::Authorized => {
            "Esta instalación funciona sin token y no puede actuar sobre el servidor.".into()
        }
        Reply::Forbidden => {
            "No tenés el permiso de Discord que hace falta para usar este comando.".into()
        }
    };
    let mut content = with_footer(content, mode);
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
