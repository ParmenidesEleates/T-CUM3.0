// SPDX-License-Identifier: AGPL-3.0-only
//! Comandos que configuran mensajes y roles. La aplicación ya comprobó el permiso.
use serenity::all::{
    Channel, ChannelId, ChannelType, CommandInteraction, CommandOptionType, CreateAllowedMentions,
    CreateCommandOption, CreateMessage, GuildId, Http, PartialGuild, Permissions, ResolvedOption,
    ResolvedValue, RoleId, UserId,
};

use crate::{
    birthdays,
    members::render,
    roles,
    settings::{Greeting, Notice, Settings, Store},
};

#[cfg(test)]
mod tests;

const WELCOME: &str =
    "¡Bienvenido/a, {persona}! Ya sos parte de {servidor}. Pasá por las reglas y elegí tus roles.";
const FAREWELL: &str = "{persona} se fue de {servidor}.";
const BIRTHDAY: &str = "🎂 ¡Feliz CUMpleaños, {personas}!";
const ZONES: std::ops::RangeInclusive<i8> = -11..=13;
const DEFAULT_HOUR: u8 = 9;
const MAX_TEXT: u16 = 1000;
const MAX_ROLES: usize = 10;

fn subcommand(name: &str, description: &str) -> CreateCommandOption {
    CreateCommandOption::new(CommandOptionType::SubCommand, name, description)
}

pub fn options(command: &str) -> Vec<CreateCommandOption> {
    let off = subcommand("desactivar", "Dejá de usar esta función.");
    // Discord admite hasta 25 opciones.
    let zone = CreateCommandOption::new(
        CommandOptionType::Integer,
        "zona",
        "Diferencia en horas con UTC. Por ejemplo, Argentina es UTC-3.",
    )
    .required(true);
    let zone = ZONES.fold(zone, |option, offset| {
        option.add_int_choice(format!("UTC{offset:+}"), offset.into())
    });
    match command {
        "bienvenida" | "despedida" => vec![
            subcommand("activar", "Elegí el canal y, si querés, cambiá el texto.")
                .add_sub_option(
                    CreateCommandOption::new(
                        CommandOptionType::Channel,
                        "canal",
                        "Dónde publicar el mensaje.",
                    )
                    .channel_types(vec![ChannelType::Text, ChannelType::News])
                    .required(true),
                )
                .add_sub_option(
                    CreateCommandOption::new(
                        CommandOptionType::String,
                        "texto",
                        "Podés usar {persona}, {servidor} y \\n para saltar de línea.",
                    )
                    .max_length(MAX_TEXT),
                ),
            off,
        ],
        "cumple-avisos" => vec![
            subcommand("activar", "Elegí dónde y cuándo saludar.")
                .add_sub_option(
                    CreateCommandOption::new(
                        CommandOptionType::Channel,
                        "canal",
                        "Dónde publicar el saludo.",
                    )
                    .channel_types(vec![ChannelType::Text, ChannelType::News])
                    .required(true),
                )
                .add_sub_option(zone)
                .add_sub_option(
                    CreateCommandOption::new(
                        CommandOptionType::Integer,
                        "hora",
                        "Hora del saludo, de 0 a 23. Si no elegís, a las 9.",
                    )
                    .min_int_value(0)
                    .max_int_value(23),
                )
                .add_sub_option(
                    CreateCommandOption::new(
                        CommandOptionType::String,
                        "texto",
                        "Incluí {personas}. Podés usar {servidor} y \\n para saltar de línea.",
                    )
                    .max_length(MAX_TEXT),
                ),
            off,
        ],
        "rol-automatico" => vec![
            subcommand("activar", "Elegí el rol para cada persona nueva.").add_sub_option(
                CreateCommandOption::new(
                    CommandOptionType::Role,
                    "rol",
                    "Rol sin permisos especiales.",
                )
                .required(true),
            ),
            off,
        ],
        "panel-roles" => {
            let text = CreateCommandOption::new(
                CommandOptionType::String,
                "texto",
                "Mensaje que acompaña a los botones. Usá \\n para saltar de línea.",
            )
            .max_length(MAX_TEXT)
            .required(true);
            let roles = (1..=MAX_ROLES).map(|number| {
                CreateCommandOption::new(
                    CommandOptionType::Role,
                    format!("rol{number}"),
                    "Rol que se puede elegir.",
                )
                .required(number == 1)
            });
            std::iter::once(text).chain(roles).collect()
        }
        _ => Vec::new(),
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Change {
    Show,
    Enable(ChannelId, Option<String>),
    Greet {
        channel: ChannelId,
        offset: i8,
        hour: Option<u8>,
        text: Option<String>,
    },
    AutoRole(RoleId),
    Panel(String, Vec<RoleId>),
    Disable,
}

fn text(value: &str) -> Option<String> {
    let value = value.replace("\\n", "\n").trim().to_owned();
    (!value.is_empty() && value.chars().count() <= MAX_TEXT.into()).then_some(value)
}

fn parse(command: &CommandInteraction) -> Option<Change> {
    let options = command.data.options();
    if command.data.name == "ajustes" {
        return options.is_empty().then_some(Change::Show);
    }
    if command.data.name == "panel-roles" {
        let (mut content, mut chosen) = (None, Vec::new());
        for option in options {
            match option.value {
                ResolvedValue::String(value) => content = Some(text(value)?),
                // Un botón repetido invalida el mensaje completo.
                ResolvedValue::Role(role) if !chosen.contains(&role.id) => chosen.push(role.id),
                ResolvedValue::Role(_) => {}
                _ => return None,
            }
        }
        let valid = (1..=MAX_ROLES).contains(&chosen.len());
        return valid.then_some(Change::Panel(content?, chosen));
    }
    let [
        ResolvedOption {
            name: action,
            value: ResolvedValue::SubCommand(options),
            ..
        },
    ] = options.as_slice()
    else {
        return None;
    };
    if *action == "desactivar" {
        return options.is_empty().then_some(Change::Disable);
    }
    let (mut channel, mut role, mut content) = (None, None, None);
    let (mut offset, mut hour) = (None, None);
    for option in options {
        match &option.value {
            ResolvedValue::Channel(value) => channel = Some(value.id),
            ResolvedValue::Role(value) => role = Some(value.id),
            ResolvedValue::String(value) => content = Some(text(value)?),
            ResolvedValue::Integer(value) if option.name == "zona" => {
                offset = i8::try_from(*value).ok().filter(|v| ZONES.contains(v));
            }
            ResolvedValue::Integer(value) => {
                hour = Some(u8::try_from(*value).ok().filter(|v| *v < 24)?);
            }
            _ => return None,
        }
    }
    match command.data.name.as_str() {
        "rol-automatico" => role.map(Change::AutoRole),
        "cumple-avisos" => Some(Change::Greet {
            channel: channel?,
            offset: offset?,
            hour,
            text: content,
        }),
        _ => channel.map(|channel| Change::Enable(channel, content)),
    }
}

struct Server {
    details: PartialGuild,
    bot: serenity::all::Member,
}

impl Server {
    async fn load(
        http: &Http,
        guild: GuildId,
        command: &CommandInteraction,
    ) -> serenity::Result<Self> {
        let bot = UserId::new(command.application_id.get());
        Ok(Self {
            details: http.get_guild(guild).await?,
            bot: http.get_member(guild, bot).await?,
        })
    }

    async fn can_write(&self, http: &Http, channel: ChannelId) -> serenity::Result<bool> {
        let Channel::Guild(channel) = http.get_channel(channel).await? else {
            return Ok(false);
        };
        let needed = Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES;
        let granted = self.details.user_permissions_in(&channel, &self.bot);
        Ok(channel.guild_id == self.details.id && granted.contains(needed))
    }

    fn offerable(
        &self,
        command: &CommandInteraction,
        role: RoleId,
    ) -> Result<&serenity::all::Role, &'static str> {
        let actor_roles = command
            .member
            .as_ref()
            .map_or(&[][..], |member| &member.roles);
        roles::offerable(
            &self.details,
            role,
            (command.user.id, actor_roles),
            &self.bot.roles,
        )
    }
}

fn cannot_write(channel: ChannelId) -> String {
    format!("No puedo escribir en <#{channel}>. Dame permiso para ver el canal y enviar mensajes.")
}

fn describe(settings: &Settings, warning: &str) -> String {
    let notice = |name: &str, notice: &Option<Notice>| match notice {
        // El texto se recorta para respetar el límite de Discord.
        Some(Notice { channel, text }) => {
            let text: String = text.chars().take(400).collect();
            format!("**{name}** en <#{channel}>\n{text}\n")
        }
        None => format!("**{name}** desactivada\n"),
    };
    let role = match settings.auto_role {
        Some(role) => format!("**Rol automático** <@&{role}>"),
        None => "**Rol automático** desactivado".into(),
    };
    let greeting = match &settings.birthdays {
        Some(greeting) => {
            let text: String = greeting.text.chars().take(400).collect();
            format!(
                "**Cumpleaños** en <#{}> a las {} h (UTC{:+})\n{text}\n",
                greeting.channel, greeting.hour, greeting.offset
            )
        }
        None => "**Cumpleaños** desactivados\n".into(),
    };
    // Los cumpleaños no dependen de los avisos de ingreso.
    let in_use =
        settings.welcome.is_some() || settings.farewell.is_some() || settings.auto_role.is_some();
    format!(
        "{}{}{greeting}{role}{}",
        notice("Bienvenida", &settings.welcome),
        notice("Despedida", &settings.farewell),
        if in_use { warning } else { "" }
    )
}

pub async fn run(
    http: &Http,
    command: &CommandInteraction,
    guild: GuildId,
    store: &Store,
    warning: &str,
    birthdays: bool,
) -> serenity::Result<String> {
    let Some(change) = parse(command) else {
        return Ok("Revisá los datos del comando.".into());
    };
    let name = command.data.name.as_str();
    let (saved, answer) = match change {
        Change::Show => return Ok(describe(&store.get().await, warning)),
        Change::Disable => {
            let saved = store.change(|settings| match name {
                "bienvenida" => settings.welcome = None,
                "despedida" => settings.farewell = None,
                "cumple-avisos" => settings.birthdays = None,
                _ => settings.auto_role = None,
            });
            let answer = if name == "cumple-avisos" {
                "Saludos desactivados. Las fechas siguen guardadas y cada persona puede borrar la suya."
            } else {
                "Función desactivada."
            };
            (saved.await, answer.into())
        }
        Change::Enable(channel, content) => {
            let server = Server::load(http, guild, command).await?;
            if !server.can_write(http, channel).await? {
                return Ok(cannot_write(channel));
            }
            let welcome = name == "bienvenida";
            let settings = store.get().await;
            let (previous, default) = if welcome {
                (settings.welcome, WELCOME)
            } else {
                (settings.farewell, FAREWELL)
            };
            // Cambiar solo el canal conserva el texto anterior.
            let text = content
                .or_else(|| previous.map(|notice| notice.text))
                .unwrap_or_else(|| default.into());
            let person = format!("<@{}>", command.user.id);
            let preview: String = render(&text, &person, &server.details.name)
                .chars()
                .take(1200)
                .collect();
            let notice = Some(Notice { channel, text });
            let saved = store.change(|settings| {
                if welcome {
                    settings.welcome = notice;
                } else {
                    settings.farewell = notice;
                }
            });
            (
                saved.await,
                format!("Listo. Voy a publicar en <#{channel}>:\n{preview}{warning}"),
            )
        }
        Change::Greet { .. } if !birthdays => return Ok(birthdays::UNAVAILABLE.into()),
        Change::Greet {
            channel,
            offset,
            hour,
            text,
        } => {
            let server = Server::load(http, guild, command).await?;
            if !server.can_write(http, channel).await? {
                return Ok(cannot_write(channel));
            }
            let previous = store.get().await.birthdays;
            let text = text
                .or_else(|| previous.as_ref().map(|greeting| greeting.text.clone()))
                .unwrap_or_else(|| BIRTHDAY.into());
            if text.matches("{personas}").count() != 1 {
                return Ok("El texto tiene que incluir {personas} una sola vez.".into());
            }
            let hour = hour
                .or_else(|| previous.as_ref().map(|greeting| greeting.hour))
                .unwrap_or(DEFAULT_HOUR);
            let preview: String =
                birthdays::render(&text, &[command.user.id], &server.details.name)
                    .chars()
                    .take(1200)
                    .collect();
            let saved = store.change(|settings| {
                // Cambiar la configuración no repite el saludo de hoy.
                let greeted = settings.birthdays.take().and_then(|old| old.greeted);
                settings.birthdays = Some(Greeting {
                    channel,
                    text,
                    hour,
                    offset,
                    greeted,
                });
            });
            (
                saved.await,
                format!(
                    "Listo. A las {hour} h (UTC{offset:+}) voy a publicar en <#{channel}>:\n{preview}\nCada persona carga su fecha con `/cumple guardar`."
                ),
            )
        }
        Change::AutoRole(role) => {
            let server = Server::load(http, guild, command).await?;
            if let Err(reason) = server.offerable(command, role) {
                return Ok(reason.into());
            }
            let saved = store.change(|settings| settings.auto_role = Some(role));
            (
                saved.await,
                format!("Listo. Cada persona nueva va a recibir <@&{role}>.{warning}"),
            )
        }
        Change::Panel(content, chosen) => {
            let server = Server::load(http, guild, command).await?;
            let mut offered = Vec::new();
            for role in chosen {
                match server.offerable(command, role) {
                    Ok(role) => offered.push(role),
                    Err(reason) => return Ok(format!("<@&{role}>: {reason}")),
                }
            }
            // Los botones contienen los roles. El panel no necesita guardar nada.
            let message = CreateMessage::new()
                .content(content)
                .allowed_mentions(CreateAllowedMentions::new())
                .components(roles::buttons(&offered));
            command.channel_id.send_message(http, message).await?;
            return Ok("Publiqué el panel. Para quitarlo, borrá el mensaje.".into());
        }
    };
    Ok(saved.map_or_else(Into::into, |()| answer))
}
