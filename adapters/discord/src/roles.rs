// SPDX-License-Identifier: AGPL-3.0-only
//! Roles que el bot reparte. Se revisan al configurarlos y en cada entrega, porque sus permisos
//! pueden cambiar después.
use serenity::all::{
    ButtonStyle, ComponentInteraction, CreateActionRow, CreateButton, GuildId, Http, Member,
    PartialGuild, Permissions, Role, RoleId, UserId,
};

use crate::diagnostic_checks::permissions;

const PREFIX: &str = "rol:";

/// Permisos que nunca se reparten de forma automática.
const SENSITIVE: Permissions = Permissions::ADMINISTRATOR
    .union(Permissions::MANAGE_GUILD)
    .union(Permissions::MANAGE_ROLES)
    .union(Permissions::MANAGE_CHANNELS)
    .union(Permissions::MANAGE_WEBHOOKS)
    .union(Permissions::MANAGE_MESSAGES)
    .union(Permissions::MANAGE_THREADS)
    .union(Permissions::MANAGE_NICKNAMES)
    .union(Permissions::MANAGE_EVENTS)
    .union(Permissions::MANAGE_GUILD_EXPRESSIONS)
    .union(Permissions::KICK_MEMBERS)
    .union(Permissions::BAN_MEMBERS)
    .union(Permissions::MODERATE_MEMBERS)
    .union(Permissions::MUTE_MEMBERS)
    .union(Permissions::DEAFEN_MEMBERS)
    .union(Permissions::MOVE_MEMBERS)
    .union(Permissions::MENTION_EVERYONE)
    .union(Permissions::VIEW_AUDIT_LOG)
    .union(Permissions::VIEW_GUILD_INSIGHTS);

/// Devuelve el rol si se puede repartir o el motivo que lo impide.
pub fn shareable(guild: &PartialGuild, id: RoleId) -> Result<&Role, &'static str> {
    let role = guild.roles.get(&id).ok_or("Ese rol ya no existe.")?;
    if id.get() == guild.id.get() || role.managed {
        return Err("Discord no permite asignar ese rol.");
    }
    if role.permissions.intersects(SENSITIVE) {
        return Err("Ese rol tiene permisos de moderación o administración y no lo reparto.");
    }
    Ok(role)
}

/// Comprueba además que la persona que configura y el bot estén por encima del rol.
pub fn offerable<'a>(
    guild: &'a PartialGuild,
    id: RoleId,
    (actor, actor_roles): (UserId, &[RoleId]),
    bot_roles: &[RoleId],
) -> Result<&'a Role, &'static str> {
    let role = shareable(guild, id)?;
    let highest = |roles: &[RoleId]| roles.iter().filter_map(|id| guild.roles.get(id)).max();
    if actor != guild.owner_id && highest(actor_roles) <= Some(role) {
        return Err("Solo podés ofrecer roles que estén por debajo del tuyo.");
    }
    if highest(bot_roles) <= Some(role) {
        return Err("Mi rol tiene que estar por encima de los roles que reparto.");
    }
    Ok(role)
}

/// Comprueba que el bot pueda entregarlo ahora: lo que se ofreció pudo cambiar después.
pub fn deliverable<'a>(
    guild: &'a PartialGuild,
    id: RoleId,
    bot: &Member,
) -> Result<&'a Role, &'static str> {
    let role = shareable(guild, id)?;
    if !permissions(guild, None, bot).manage_roles() {
        return Err("Me falta el permiso **Gestionar roles**.");
    }
    // La jerarquía no perdona a quien administra, salvo a quien es dueño, y un bot no lo es.
    let highest = bot.roles.iter().filter_map(|id| guild.roles.get(id)).max();
    if highest <= Some(role) {
        return Err("Ese rol quedó por encima del mío y no lo puedo entregar ni quitar.");
    }
    Ok(role)
}

pub fn buttons(roles: &[&Role]) -> Vec<CreateActionRow> {
    roles
        .chunks(5)
        .map(|row| {
            let buttons = row.iter().map(|role| {
                CreateButton::new(format!("{PREFIX}{}", role.id))
                    .label(role.name.chars().take(80).collect::<String>())
                    .style(ButtonStyle::Secondary)
            });
            CreateActionRow::Buttons(buttons.collect())
        })
        .collect()
}

pub fn from_button(custom_id: &str) -> Option<RoleId> {
    let id = custom_id.strip_prefix(PREFIX)?;
    id.parse::<std::num::NonZeroU64>().ok().map(RoleId::from)
}

pub async fn toggle(
    http: &Http,
    guild: GuildId,
    button: &ComponentInteraction,
    role: RoleId,
) -> serenity::Result<String> {
    let audit = Some("Panel de roles");
    let user = button.user.id;
    let has_role = button
        .member
        .as_ref()
        .is_some_and(|member| member.roles.contains(&role));
    // Quitarse un rol siempre es seguro.
    if has_role {
        http.remove_member_role(guild, user, role, audit).await?;
        return Ok(format!("Te quité el rol <@&{role}>."));
    }
    let details = http.get_guild(guild).await?;
    if let Err(reason) = shareable(&details, role) {
        return Ok(reason.into());
    }
    http.add_member_role(guild, user, role, audit).await?;
    Ok(format!("Te di el rol <@&{role}>."))
}
