// SPDX-License-Identifier: AGPL-3.0-only
//! Datos del servidor que cualquier miembro ya puede ver en Discord. No guarda nada.
use std::num::NonZeroU64;

use serenity::all::{
    ChannelType, CommandDataOptionValue, CommandInteraction, CommandOptionType,
    CreateCommandOption, EmojiId, GuildId, Http, PartialChannel, PartialMember, Permissions, Role,
    Timestamp, User,
};

use crate::translate;

#[cfg(test)]
mod tests;

const INVALID: &str = "Revisá los datos del comando.";
/// Igual para un canal ajeno, invisible o inexistente.
const HIDDEN: &str = "No puedo mostrar ese canal. Elegí uno que puedas ver.";
const NOT_AN_EMOJI: &str = "Escribí un solo emoji.";
const MAX_EMOJI: u16 = 80;

pub fn options() -> Vec<CreateCommandOption> {
    use CommandOptionType::{Channel, Role, String, SubCommand, User};
    let action = |name: &str, text: &str| CreateCommandOption::new(SubCommand, name, text);
    let person = || CreateCommandOption::new(User, "persona", "Persona. Si no elegís, vos.");
    vec![
        action("servidor", "Consultá los datos generales del servidor."),
        action("usuario", "Consultá los datos públicos de una cuenta.").add_sub_option(person()),
        action("rol", "Consultá los datos de un rol.")
            .add_sub_option(CreateCommandOption::new(Role, "rol", "Rol.").required(true)),
        action("canal", "Consultá los datos de un canal.").add_sub_option(
            CreateCommandOption::new(Channel, "canal", "Canal. Si no elegís, este."),
        ),
        action("avatar", "Abrí la foto de perfil de una cuenta.").add_sub_option(person()),
        action("emoji", "Consultá los datos de un emoji.").add_sub_option(
            CreateCommandOption::new(String, "emoji", "Un solo emoji.")
                .max_length(MAX_EMOJI)
                .required(true),
        ),
        action("bot", "Consultá la versión y las guías del bot."),
    ]
}

/// Un nombre ajeno no puede dar formato, mencionar ni crear enlaces.
pub fn escape(name: &str) -> String {
    let mut text = String::new();
    for character in name.chars().filter(|c| !c.is_control()) {
        if character.is_ascii_punctuation() {
            text.push('\\');
        }
        text.push(character);
    }
    text
}

fn date(time: Timestamp) -> String {
    let seconds = time.unix_timestamp();
    format!("<t:{seconds}:D> (<t:{seconds}:R>)")
}

fn yes_no(value: bool) -> &'static str {
    if value { "sí" } else { "no" }
}

/// Persona elegida o, si no hay, quien hizo el pedido.
fn person<'a>(
    command: &'a CommandInteraction,
    options: &[(&str, &CommandDataOptionValue)],
) -> Option<(&'a User, Option<&'a PartialMember>)> {
    match options {
        [] => Some((&command.user, None)),
        [("persona", CommandDataOptionValue::User(id))] => {
            let resolved = &command.data.resolved;
            Some((resolved.users.get(id)?, resolved.members.get(id)))
        }
        _ => None,
    }
}

fn describe_user(
    command: &CommandInteraction,
    user: &User,
    member: Option<&PartialMember>,
) -> String {
    let own = command
        .member
        .as_deref()
        .filter(|_| user.id == command.user.id);
    let joined = member
        .and_then(|member| member.joined_at)
        .or(own.and_then(|member| member.joined_at));
    let roles = member
        .map(|member| member.roles.len())
        .or(own.map(|member| member.roles.len()));
    let kind = if user.bot { "Bot" } else { "Persona" };
    let mut text = format!(
        "**{}**\nUsuario: {}\nTipo: {kind}\nID: `{}`\nCuenta creada: {}",
        escape(user.global_name.as_deref().unwrap_or(&user.name)),
        escape(&user.name),
        user.id,
        date(user.id.created_at()),
    );
    if let Some(joined) = joined {
        text.push_str(&format!("\nEn el servidor desde: {}", date(joined)));
    }
    match roles {
        Some(roles) => text.push_str(&format!("\nRoles: {roles}")),
        None => text.push_str("\nNo está en este servidor."),
    }
    text
}

fn describe_role(role: &Role) -> String {
    let color = if role.colour.0 == 0 {
        "sin color".into()
    } else {
        format!("#{}", role.colour.hex())
    };
    format!(
        "**{}**\nID: `{}`\nColor: {color}\nPosición: {}\nSe muestra aparte: {}\nSe puede mencionar: {}\nLo administra una integración: {}\nCreado: {}",
        escape(&role.name),
        role.id,
        role.position,
        yes_no(role.hoist),
        yes_no(role.mentionable),
        yes_no(role.managed),
        date(role.id.created_at()),
    )
}

fn kind(kind: ChannelType) -> &'static str {
    match kind {
        ChannelType::Text => "Texto",
        ChannelType::News => "Anuncios",
        ChannelType::Voice => "Voz",
        ChannelType::Stage => "Escenario",
        ChannelType::Category => "Categoría",
        ChannelType::Forum => "Foro",
        ChannelType::NewsThread | ChannelType::PublicThread => "Hilo público",
        ChannelType::PrivateThread => "Hilo privado",
        _ => "Otro",
    }
}

/// `own` son los permisos de quien consulta. Sin ese dato no se muestra nada.
fn describe_channel(channel: &PartialChannel, own: Option<Permissions>) -> String {
    let seen = Permissions::VIEW_CHANNEL | Permissions::ADMINISTRATOR;
    if !own.is_some_and(|own| own.intersects(seen)) {
        return HIDDEN.into();
    }
    let name = channel.name.as_deref().unwrap_or("Sin nombre");
    format!(
        "**{}** · <#{}>\nTipo: {}\nID: `{}`\nCreado: {}",
        escape(name),
        channel.id,
        kind(channel.kind),
        channel.id,
        date(channel.id.created_at()),
    )
}

/// Un emoji propio de un servidor, tal como lo escribe Discord.
fn custom_emoji(text: &str) -> Option<(bool, &str, EmojiId)> {
    let text = text.strip_prefix('<')?.strip_suffix('>')?;
    let (animated, text) = match text.strip_prefix("a:") {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix(':')?),
    };
    let (name, id) = text.split_once(':')?;
    let valid = (2..=32).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && id.bytes().all(|b| b.is_ascii_digit());
    let id: NonZeroU64 = id.parse().ok().filter(|_| valid)?;
    Some((animated, name, id.into()))
}

fn describe_emoji(text: &str) -> String {
    let text = text.trim();
    if let Some((animated, name, id)) = custom_emoji(text) {
        let format = if animated { "gif" } else { "webp" };
        return format!(
            "**{}**\nID: `{id}`\nAnimado: {}\nCreado: {}\nhttps://cdn.discordapp.com/emojis/{id}.{format}",
            escape(name),
            yes_no(animated),
            date(id.created_at()),
        );
    }
    // Los emojis estándar combinan pocos caracteres y ninguno es una letra.
    let points: Vec<_> = text.chars().collect();
    let standard = (1..=12).contains(&points.len())
        && points
            .iter()
            .all(|c| matches!(c, '#' | '*' | '0'..='9') || !c.is_ascii() && !c.is_alphanumeric())
        && points
            .iter()
            .any(|c| *c >= '\u{2000}' || matches!(c, '©' | '®'));
    if !standard {
        return NOT_AN_EMOJI.into();
    }
    let codes: Vec<_> = points
        .iter()
        .map(|c| format!("U+{:04X}", u32::from(*c)))
        .collect();
    format!(
        "{text}\nEmoji estándar, sin ID propio.\nCódigos: `{}`",
        codes.join(" ")
    )
}

async fn server(http: &Http, guild: GuildId) -> serenity::Result<String> {
    let guild = http.get_guild_with_counts(guild).await?;
    let members = guild.approximate_member_count;
    let members = members.map_or("sin datos".into(), |count| format!("{count} (aproximado)"));
    // El rol @everyone no se puede asignar.
    let roles = guild.roles.len().saturating_sub(1);
    Ok(format!(
        "**{}**\nID: `{}`\nDueño/a: <@{}>\nMiembros: {members}\nRoles: {roles}\nMejoras: {}\nCreado: {}",
        escape(&guild.name),
        guild.id,
        guild.owner_id,
        guild.premium_subscription_count.unwrap_or(0),
        date(guild.id.created_at()),
    ))
}

fn about() -> String {
    const DOCS: &str = "https://github.com/ParmenidesEleates/T-CUM3.0";
    format!(
        "**T-CUM3.0 {}**\nComandos: {}\nTus opciones: `/ayuda` · Tus datos: `/privacidad resumen` · Tus permisos: `/acceso comprobar`\nGuías: <{DOCS}#readme>",
        env!("CARGO_PKG_VERSION"),
        translate::definitions().count(),
    )
}

/// Atiende `/info`. Solo el servidor necesita una consulta. El resto llega con el pedido.
pub async fn run(
    http: &Http,
    command: &CommandInteraction,
    guild: GuildId,
) -> serenity::Result<String> {
    use CommandDataOptionValue::{Channel, Role, String, SubCommand};
    let data = &command.data;
    let [action] = data.options.as_slice() else {
        return Ok(INVALID.into());
    };
    let SubCommand(options) = &action.value else {
        return Ok(INVALID.into());
    };
    let options: Vec<_> = options
        .iter()
        .map(|o| (o.name.as_str(), &o.value))
        .collect();
    let answer = match (action.name.as_str(), options.as_slice()) {
        ("servidor", []) => return server(http, guild).await,
        ("bot", []) => Some(about()),
        ("usuario", options) => {
            person(command, options).map(|(user, member)| describe_user(command, user, member))
        }
        ("avatar", options) => person(command, options)
            .map(|(user, _)| format!("**{}**\n{}", escape(&user.name), user.face())),
        ("rol", [("rol", Role(id))]) => data.resolved.roles.get(id).map(describe_role),
        ("canal", []) => {
            let own = command.member.as_ref().and_then(|m| m.permissions);
            let channel = command.channel.as_ref();
            Some(channel.map_or(HIDDEN.into(), |channel| describe_channel(channel, own)))
        }
        ("canal", [("canal", Channel(id))]) => {
            let channel = data.resolved.channels.get(id);
            Some(channel.map_or(HIDDEN.into(), |channel| {
                describe_channel(channel, channel.permissions)
            }))
        }
        ("emoji", [("emoji", String(text))]) => Some(describe_emoji(text)),
        _ => None,
    };
    Ok(answer.unwrap_or_else(|| INVALID.into()))
}
