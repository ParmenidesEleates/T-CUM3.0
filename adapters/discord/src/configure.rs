// SPDX-License-Identifier: AGPL-3.0-only
//! Comandos que configuran mensajes y roles. La aplicación ya comprobó el permiso.
use serenity::all::{
    Channel, ChannelId, ChannelType, CommandDataOption, CommandDataOptionValue,
    CommandDataResolved, CommandInteraction, CommandOptionType, CreateAllowedMentions,
    CreateCommandOption, CreateMessage, GuildId, Http, Member, PartialGuild, Permissions, RoleId,
    UserId,
};

use crate::{
    birthdays,
    members::render,
    notices, roles,
    settings::{Greeting, Notice, Settings, Store},
};

#[cfg(test)]
mod tests;

pub const WELCOME: &str =
    "¡Bienvenido/a, {persona}! Ya sos parte de {servidor}. Pasá por las reglas y elegí tus roles.";
pub const FAREWELL: &str = "{persona} se fue de {servidor}.";
const BIRTHDAY: &str = "🎂 ¡Feliz CUMpleaños, {personas}!";
const ZONES: std::ops::RangeInclusive<i8> = -11..=13;
const HOURS: std::ops::RangeInclusive<u8> = 0..=23;
const CHANNELS: [ChannelType; 2] = [ChannelType::Text, ChannelType::News];
const DEFAULT_HOUR: u8 = 9;
pub const MAX_TEXT: u16 = 1000;
const MAX_ROLES: usize = 10;

fn role_name(number: usize) -> String {
    format!("rol{number}")
}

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
        "bienvenida" | "despedida" => [
            subcommand("activar", "Elegí el canal y, si querés, cambiá el texto.")
                .add_sub_option(
                    CreateCommandOption::new(
                        CommandOptionType::Channel,
                        "canal",
                        "Dónde publicar el mensaje.",
                    )
                    .channel_types(CHANNELS.to_vec())
                    .required(true),
                )
                .add_sub_option(
                    CreateCommandOption::new(
                        CommandOptionType::String,
                        "texto",
                        "Podés usar {persona}, {servidor}, {cantidad} y \\n para saltar de línea.",
                    )
                    .max_length(MAX_TEXT),
                ),
            off,
        ]
        .into_iter()
        .chain(notices::options(command))
        .collect(),
        "cumple-avisos" => vec![
            subcommand("activar", "Elegí dónde y cuándo saludar.")
                .add_sub_option(
                    CreateCommandOption::new(
                        CommandOptionType::Channel,
                        "canal",
                        "Dónde publicar el saludo.",
                    )
                    .channel_types(CHANNELS.to_vec())
                    .required(true),
                )
                .add_sub_option(zone)
                .add_sub_option(
                    CreateCommandOption::new(
                        CommandOptionType::Integer,
                        "hora",
                        "Hora del saludo, de 0 a 23. Si no elegís, a las 9.",
                    )
                    .min_int_value((*HOURS.start()).into())
                    .max_int_value((*HOURS.end()).into()),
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
                    role_name(number),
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

pub fn text(value: &str) -> Option<String> {
    // El límite registrado se aplica a lo que escribió la persona.
    if value.chars().count() > MAX_TEXT.into() {
        return None;
    }
    let value = value.replace("\\n", "\n").trim().to_owned();
    (!value.is_empty()).then_some(value)
}

fn repeated(options: &[CommandDataOption]) -> bool {
    let mut names: Vec<_> = options.iter().map(|option| &option.name).collect();
    names.sort_unstable();
    names.windows(2).any(|pair| pair[0] == pair[1])
}

/// Acepta solo lo que ofrece el registro. Una opción repetida, ajena o de otro tipo anula todo.
fn parse(command: &CommandInteraction) -> Option<Change> {
    let data = &command.data;
    match (data.name.as_str(), data.options.as_slice()) {
        ("ajustes", []) => Some(Change::Show),
        ("panel-roles", options) => parse_panel(options, &data.resolved),
        ("bienvenida" | "despedida" | "cumple-avisos" | "rol-automatico", [action]) => {
            // Se leen los tipos originales porque serenity presenta una mención genérica como rol.
            let CommandDataOptionValue::SubCommand(options) = &action.value else {
                return None;
            };
            match action.name.as_str() {
                "activar" => parse_activation(&data.name, options, &data.resolved),
                "desactivar" => options.is_empty().then_some(Change::Disable),
                _ => None,
            }
        }
        _ => None,
    }
}

fn parse_panel(options: &[CommandDataOption], resolved: &CommandDataResolved) -> Option<Change> {
    use CommandDataOptionValue::{Role, String};
    let named = |name: &str| options.iter().any(|option| option.name == name);
    if repeated(options) || !named(&role_name(1)) {
        return None;
    }
    let (mut content, mut chosen) = (None, Vec::new());
    for option in options {
        match &option.value {
            String(value) if option.name == "texto" => content = Some(text(value)?),
            Role(id)
                if (1..=MAX_ROLES).any(|number| option.name == role_name(number))
                    && resolved.roles.contains_key(id) =>
            {
                // Un botón repetido invalida el mensaje completo.
                if !chosen.contains(id) {
                    chosen.push(*id);
                }
            }
            _ => return None,
        }
    }
    Some(Change::Panel(content?, chosen))
}

fn parse_activation(
    command: &str,
    options: &[CommandDataOption],
    resolved: &CommandDataResolved,
) -> Option<Change> {
    use CommandDataOptionValue::{Channel, Integer, Role, String};
    if repeated(options) {
        return None;
    }
    let offered = |id| {
        let channel = resolved.channels.get(id);
        channel.is_some_and(|channel| CHANNELS.contains(&channel.kind))
    };
    let (mut channel, mut role, mut content) = (None, None, None);
    let (mut offset, mut hour) = (None, None);
    for option in options {
        match (option.name.as_str(), &option.value) {
            ("canal", Channel(id)) if offered(id) => channel = Some(*id),
            ("rol", Role(id)) if resolved.roles.contains_key(id) => role = Some(*id),
            ("texto", String(value)) => content = Some(text(value)?),
            ("zona", Integer(value)) => {
                offset = Some(i8::try_from(*value).ok().filter(|v| ZONES.contains(v))?);
            }
            ("hora", Integer(value)) => {
                hour = Some(u8::try_from(*value).ok().filter(|v| HOURS.contains(v))?);
            }
            _ => return None,
        }
    }
    // Cada comando enumera todas las opciones, también las que no admite.
    match (command, channel, role, content, offset, hour) {
        ("bienvenida" | "despedida", Some(channel), None, text, None, None) => {
            Some(Change::Enable(channel, text))
        }
        ("cumple-avisos", Some(channel), None, text, Some(offset), hour) => Some(Change::Greet {
            channel,
            offset,
            hour,
            text,
        }),
        ("rol-automatico", None, Some(role), None, None, None) => Some(Change::AutoRole(role)),
        _ => None,
    }
}

pub struct Server {
    details: PartialGuild,
    bot: Member,
}

impl Server {
    pub async fn load(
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

    pub async fn can_write(&self, http: &Http, channel: ChannelId) -> serenity::Result<bool> {
        self.can_post(http, channel, false).await
    }

    /// `embeds` exige además que se vea la imagen del mensaje.
    pub async fn can_post(
        &self,
        http: &Http,
        channel: ChannelId,
        embeds: bool,
    ) -> serenity::Result<bool> {
        let Channel::Guild(channel) = http.get_channel(channel).await? else {
            return Ok(false);
        };
        let mut needed = Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES;
        needed.set(Permissions::EMBED_LINKS, embeds);
        let granted = self.details.user_permissions_in(&channel, &self.bot);
        Ok(channel.guild_id == self.details.id && granted.contains(needed))
    }

    pub fn offerable(
        &self,
        actor: &Member,
        role: RoleId,
    ) -> Result<&serenity::all::Role, &'static str> {
        let actor = (actor.user.id, actor.roles.as_slice());
        roles::offerable(&self.details, role, actor, &self.bot.roles)
    }
}

pub fn cannot_write(channel: ChannelId) -> String {
    format!("No puedo escribir en <#{channel}>. Dame permiso para ver el canal y enviar mensajes.")
}

fn describe(settings: &Settings, warning: &str) -> String {
    let notice = |name: &str, notice: &Option<Notice>| match notice {
        // El texto se recorta para respetar el límite de Discord.
        Some(notice) => {
            let text: String = notice.text.chars().take(400).collect();
            let image = notice.image.as_ref().map_or("", |_| " · con imagen");
            let guide = if notice.guide {
                " · con botón de guía"
            } else {
                ""
            };
            format!(
                "**{name}** en <#{}>{image}{guide}\n{text}\n",
                notice.channel
            )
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
            let welcome = name == "bienvenida";
            let settings = store.get().await;
            let (previous, default) = if welcome {
                (settings.welcome, WELCOME)
            } else {
                (settings.farewell, FAREWELL)
            };
            if !server.can_write(http, channel).await? {
                return Ok(cannot_write(channel));
            }
            let image = previous.as_ref().is_some_and(|old| old.image.is_some());
            if image && !server.can_post(http, channel, true).await? {
                return Ok(notices::NO_EMBED.into());
            }
            // Cambiar solo el canal conserva el texto anterior.
            let notice = match previous {
                Some(old) => {
                    let moved = Notice { channel, ..old };
                    match content {
                        Some(text) => moved.with_text(text),
                        None => moved,
                    }
                }
                None => Notice::new(channel, content.unwrap_or_else(|| default.into())),
            };
            let text = notice.text.clone();
            let person = format!("<@{}>", command.user.id);
            let preview: String = render(&text, &person, &server.details.name)
                .chars()
                .take(1200)
                .collect();
            let notice = Some(notice);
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
        // Al repartir roles se consulta a la persona: los del comando pueden haber cambiado.
        Change::AutoRole(role) => {
            let server = Server::load(http, guild, command).await?;
            let actor = http.get_member(guild, command.user.id).await?;
            if let Err(reason) = server.offerable(&actor, role) {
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
            let actor = http.get_member(guild, command.user.id).await?;
            let mut offered = Vec::new();
            for role in chosen {
                match server.offerable(&actor, role) {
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
