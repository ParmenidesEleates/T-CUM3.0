// SPDX-License-Identifier: AGPL-3.0-only
//! Ingresos y salidas del servidor. No guarda ni registra a quién corresponden.
use serenity::all::{
    CreateAllowedMentions, CreateMessage, GuildId, Http, Member, PartialGuild, User, UserId,
};

use crate::{report, roles, settings::Notice, settings::Settings};

const MAX_MESSAGE: usize = 2000;

pub fn render(text: &str, person: &str, server: &str) -> String {
    text.replace("{servidor}", server)
        .replace("{persona}", person)
        .chars()
        .take(MAX_MESSAGE)
        .collect()
}

async fn announce(http: &Http, notice: &Notice, person: &str, server: &str, ping: Option<UserId>) {
    // Un texto con @everyone o menciones a roles no notifica a nadie más.
    let message = CreateMessage::new()
        .content(render(&notice.text, person, server))
        .allowed_mentions(CreateAllowedMentions::new().users(ping));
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

async fn details(http: &Http, guild: GuildId) -> Option<PartialGuild> {
    http.get_guild(guild)
        .await
        .map_err(|error| report("consultar el servidor", error))
        .ok()
}

pub async fn joined(http: &Http, settings: &Settings, member: &Member) {
    if settings.welcome.is_none() && settings.auto_role.is_none() {
        return;
    }
    let Some(guild) = details(http, member.guild_id).await else {
        return;
    };
    let user = member.user.id;
    // Dar un rol antes de tiempo permitiría saltear la aceptación de reglas.
    if !member.pending {
        give_auto_role(http, settings, &guild, user).await;
    }
    if let Some(notice) = &settings.welcome {
        let person = format!("<@{user}>");
        announce(http, notice, &person, &guild.name, Some(user)).await;
    }
}

pub async fn accepted_rules(http: &Http, settings: &Settings, guild: GuildId, user: UserId) {
    if settings.auto_role.is_some()
        && let Some(guild) = details(http, guild).await
    {
        give_auto_role(http, settings, &guild, user).await;
    }
}

pub async fn left(http: &Http, settings: &Settings, guild: GuildId, user: &User) {
    if let Some(notice) = &settings.farewell
        && let Some(guild) = details(http, guild).await
    {
        // El nombre de usuario no admite enlaces ni menciones. El guion bajo da formato.
        let person = format!("**{}**", user.name.replace('_', "\\_"));
        announce(http, notice, &person, &guild.name, None).await;
    }
}
