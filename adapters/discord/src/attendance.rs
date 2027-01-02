// SPDX-License-Identifier: AGPL-3.0-only
//! Quién atiende en este momento. Consulta a Discord después de confirmar la interacción, porque
//! un rol o un acceso pudo cambiar desde que la persona envió el comando.
use bot_application::{access::Function, support::Colleague};
use serenity::all::{CommandInteraction, GuildId, Http, InteractionId, Member, Timestamp, UserId};
use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
};

use crate::{
    access_admin, access_store::AccessStore, channels::limited, diagnostic_checks::is_complete,
    diagnostic_checks::permissions, member_roles, report,
};

pub const UNCHECKED: &str = "No pude comprobar en Discord qué podés hacer ahora, así que no mostré ni cambié nada. Probá de nuevo en un rato.";

/// Miembro actual y si gestiona el servidor. El interior es `None` si no está en la comunidad.
/// El error ya quedó informado.
pub async fn current(
    http: &Http,
    guild: GuildId,
    person: UserId,
) -> Result<Option<(Member, bool)>, ()> {
    let found = tokio::try_join!(
        limited(http.get_guild(guild)),
        member_roles::member(http, guild, person),
    );
    let (details, member) = found.map_err(|error| report("comprobar un acceso", error))?;
    let Some(member) = member else {
        return Ok(None);
    };
    // Con un rol sin informar, el resultado podría ser otro.
    if details.id != guild || !is_complete(&details, &member, person) {
        return Err(());
    }
    let manages = permissions(&details, None, &member).manage_guild();
    Ok(Some((member, manages)))
}

/// La persona gestiona el servidor ahora. El error es para mostrar.
pub async fn manages(http: &Http, guild: GuildId, person: UserId) -> Result<(), &'static str> {
    match current(http, guild, person).await {
        Ok(Some((_, true))) => Ok(()),
        Ok(_) => Err("Ya no tenés **Gestionar servidor**. No hice ningún cambio."),
        Err(()) => Err(UNCHECKED),
    }
}

/// Accesos actuales de alguien del equipo. Las delegaciones valen en el canal de `command` o, sin
/// él, en cualquiera.
pub async fn colleague(
    http: &Http,
    guild: GuildId,
    person: UserId,
    grants: Option<&AccessStore>,
    command: Option<&CommandInteraction>,
) -> Result<Option<Colleague<UserId>>, ()> {
    let Some((member, manages)) = current(http, guild, person).await? else {
        return Ok(None);
    };
    if member.user.bot {
        return Ok(None);
    }
    let roles: Vec<_> = member.roles.iter().map(|role| role.get()).collect();
    let general = grants.is_some_and(|store| {
        let current = store.current();
        let channels = match command {
            Some(command) => access_admin::channels(command),
            None => current.entries().iter().filter_map(|g| g.channel).collect(),
        };
        let requester = bot_application::access::Requester {
            person: person.get(),
            roles: &roles,
            channels: &channels,
        };
        current
            .granted(&requester, Timestamp::now().unix_timestamp())
            .contains(Function::Support)
    });
    Ok(Some(Colleague {
        person,
        manages,
        general,
        roles,
    }))
}

/// Las interacciones pueden quedar en vuelo después de la limpieza de una baja.
/// Conservamos solo las salidas recientes. Al purgar, también caducan los pedidos más viejos.
#[derive(Default)]
pub struct Departures(Mutex<Recent>);

#[derive(Default)]
struct Recent {
    left: HashMap<UserId, i64>,
    floor: i64,
}

impl Departures {
    pub fn record(&self, user: UserId, at: i64) {
        let mut recent = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let last = recent.left.entry(user).or_default();
        *last = (*last).max(at);
    }

    pub fn tidy(&self, now: i64) {
        // Al vencer la interacción ya no hace falta recordar a la persona.
        const LIFETIME_MS: i64 = 15 * 60 * 1000;
        let mut recent = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let expired = now.saturating_sub(LIFETIME_MS);
        recent.floor = recent.floor.max(expired);
        recent.left.retain(|_, at| *at > expired);
    }

    pub fn allows(&self, user: UserId, id: InteractionId) -> bool {
        let recent = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let created = crate::instance_report::millis(id.created_at());
        created > recent.floor && recent.left.get(&user).is_none_or(|left| created > *left)
    }
}

pub async fn present(http: &Http, guild: GuildId, person: UserId) -> bool {
    match member_roles::member(http, guild, person).await {
        Ok(Some(member)) => member.user.id == person && !member.user.bot,
        _ => false,
    }
}
