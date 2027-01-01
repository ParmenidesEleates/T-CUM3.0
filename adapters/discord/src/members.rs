// SPDX-License-Identifier: AGPL-3.0-only
//! Ingresos y salidas del servidor. No guarda ni registra a quién corresponden.
use serenity::all::{
    CreateAllowedMentions, CreateMessage, GuildId, Http, Member, PartialGuild, User, UserId,
};

use crate::{directory, notices, report, roles, settings::Notice, settings::Settings};

const MAX_MESSAGE: usize = 2000;

pub fn render(text: &str, person: &str, server: &str) -> String {
    render_template(text, "{persona}", person, server)
}

/// Primero se separan las variables originales. El nombre de la comunidad no
/// puede introducir otra variable ni desplazar a la persona fuera del mensaje.
pub fn render_template(text: &str, marker: &str, people: &str, server: &str) -> String {
    fn prefix(text: &str, room: usize) -> &str {
        let mut used = 0;
        for (at, c) in text.char_indices() {
            used += c.len_utf16();
            if used > room {
                return &text[..at];
            }
        }
        text
    }
    let mut parts = text.split(marker).map(|s| s.replace("{servidor}", server));
    let mut out = parts.next().unwrap_or_default();
    let first_end = out.len();
    for part in parts {
        out.push_str(people);
        out.push_str(&part);
    }
    if out.encode_utf16().count() <= MAX_MESSAGE {
        return out;
    }
    let (before, after) = out.split_at(first_end);
    let mentions = people.encode_utf16().count();
    if mentions + 2 <= MAX_MESSAGE
        && let Some(after) = after.strip_prefix(people)
    {
        // En producción el lote contiene como máximo 30 menciones completas.
        let room = MAX_MESSAGE - mentions - 2;
        let left = prefix(before, room);
        if left.len() < before.len() {
            return format!("{left}… {people}");
        }
        let right = prefix(after, room - left.encode_utf16().count());
        return format!("{left}{people}{right}…");
    }
    format!("{}…", prefix(&out, MAX_MESSAGE - 1))
}

/// Reemplaza `{cantidad}` si el texto la usa. Son solo cifras: no pueden agregar otra variable.
pub fn with_count(notice: &Notice, count: Option<u64>) -> String {
    if !notice.counts {
        return notice.text.clone();
    }
    let count = count.map_or_else(|| "muchas".into(), |count| count.to_string());
    notice.text.replace(notices::COUNT, &count)
}

async fn announce(
    http: &Http,
    notice: &Notice,
    person: &str,
    guild: &PartialGuild,
    ping: Option<UserId>,
) {
    let text = with_count(notice, guild.approximate_member_count);
    // Un texto con @everyone o menciones a roles no notifica a nadie más.
    let mut message = CreateMessage::new()
        .content(render(&text, person, &guild.name))
        .allowed_mentions(CreateAllowedMentions::new().users(ping));
    if let Some(embed) = notices::embed(notice) {
        message = message.embed(embed);
    }
    if notice.guide {
        message = message.components(vec![directory::button()]);
    }
    if let Err(error) = notice.channel.send_message(http, message).await {
        report("publicar un mensaje de miembros", error);
    }
}

async fn give_auto_role(http: &Http, settings: &Settings, guild: &PartialGuild, user: UserId) {
    let Some(role) = settings.auto_role else {
        return;
    };
    if let Err(reason) = roles::shareable(guild, role) {
        eprintln!("Rol automático omitido. {reason}");
        return;
    }
    let audit = Some("Rol automático");
    if let Err(error) = http.add_member_role(guild.id, user, role, audit).await {
        report("dar el rol automático", error);
    }
}

/// La cantidad solo se pide si algún texto la usa. Sin ella, el mensaje sale igual.
async fn details(http: &Http, guild: GuildId, count: bool) -> Option<PartialGuild> {
    if count {
        match http.get_guild_with_counts(guild).await {
            Ok(guild) => return Some(guild),
            Err(error) => report("consultar la cantidad de personas", error),
        }
    }
    http.get_guild(guild)
        .await
        .map_err(|error| report("consultar el servidor", error))
        .ok()
}

pub async fn joined(http: &Http, settings: &Settings, member: &Member) {
    if settings.welcome.is_none() && settings.auto_role.is_none() {
        return;
    }
    let counts = settings
        .welcome
        .as_ref()
        .is_some_and(|notice| notice.counts);
    let Some(guild) = details(http, member.guild_id, counts).await else {
        return;
    };
    let user = member.user.id;
    // Dar un rol antes de tiempo permitiría saltear la aceptación de reglas.
    if !member.pending {
        give_auto_role(http, settings, &guild, user).await;
    }
    if let Some(notice) = &settings.welcome {
        let person = format!("<@{user}>");
        announce(http, notice, &person, &guild, Some(user)).await;
    }
}

pub async fn accepted_rules(http: &Http, settings: &Settings, guild: GuildId, user: UserId) {
    if settings.auto_role.is_some()
        && let Some(guild) = details(http, guild, false).await
    {
        give_auto_role(http, settings, &guild, user).await;
    }
}

pub async fn left(http: &Http, settings: &Settings, guild: GuildId, user: &User) {
    if let Some(notice) = &settings.farewell
        && let Some(guild) = details(http, guild, notice.counts).await
    {
        // El nombre de usuario no admite enlaces ni menciones. El guion bajo da formato.
        let person = format!("**{}**", user.name.replace('_', "\\_"));
        announce(http, notice, &person, &guild, None).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_server_name_cannot_push_the_mentions_out_of_the_message() {
        let server = "🎂".repeat(100);
        let text = "{servidor} ".repeat(89) + "{persona}";
        let rendered = render(&text, "<@42>", &server);
        assert!(rendered.ends_with("<@42>"));
        assert!(rendered.encode_utf16().count() <= MAX_MESSAGE);
        assert_eq!(
            render("{servidor} {persona}", "Ana", "{persona}"),
            "{persona} Ana"
        );
        let plain = render(&"🎂".repeat(1100), "Ana", "abc");
        assert!(plain.encode_utf16().count() <= MAX_MESSAGE);
    }

    #[test]
    fn long_suffixes_do_not_hide_the_first_mention() {
        let input = "Hola {persona} ".to_owned() + &"{servidor}".repeat(85);
        let text = render(&input, "<@42>", &"ñ🎂".repeat(50));
        assert!(text.starts_with("Hola <@42> "));
        assert!(text.ends_with('…'));
        assert!(text.encode_utf16().count() <= MAX_MESSAGE);
    }
}
