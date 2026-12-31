// SPDX-License-Identifier: AGPL-3.0-only
//! `/integridad`: compara los roles, canales, bots y webhooks con un estado aceptado. Dice qué
//! cambió, nunca quién lo hizo, y no revierte nada.
use bot_application::integrity::{
    Channel, Difference, Error, Incident, Inventory, Logged, MAX_CHANNELS, MAX_HOOKS, MAX_ROLES,
    Record, Role, What, compare, serious,
};
use serenity::all::{
    ChannelId, ChannelType, CommandOptionType, CreateCommandOption, GuildId, Http,
    PermissionOverwriteType, Permissions, RoleId,
};

use crate::{
    antiraid::staff_channel,
    args::{Args, INVALID},
    channels::{self, Desk, WRITING, alert, limited},
    containment_store::{Book, ContainmentStore},
    info::escape,
};

#[cfg(test)]
mod tests;

/// Permisos que alcanzan para dañar el servidor.
const DELICATE: [(Permissions, &str); 8] = [
    (Permissions::ADMINISTRATOR, "Administrador"),
    (Permissions::MANAGE_GUILD, "Gestionar servidor"),
    (Permissions::MANAGE_ROLES, "Gestionar roles"),
    (Permissions::MANAGE_CHANNELS, "Gestionar canales"),
    (Permissions::MANAGE_WEBHOOKS, "Gestionar webhooks"),
    (Permissions::BAN_MEMBERS, "Banear miembros"),
    (Permissions::KICK_MEMBERS, "Expulsar miembros"),
    (
        Permissions::MENTION_EVERYONE,
        "Mencionar a todo el servidor",
    ),
];
const PER_PAGE: usize = 12;
// Reserva espacio para el encabezado, la página y las advertencias en Discord.
const PAGE_UNITS: usize = 650;
const MAX_NAME: usize = 40;

const NOT_ACCEPTED: &str = "Todavía no hay un estado aceptado para comparar. Revisá `/integridad inventario` y aceptalo con la opción `aceptar`.";
const WHO: &str = "Para saber quién hizo un cambio, mirá el registro de auditoría de Discord.";

fn delicate() -> u64 {
    DELICATE.iter().fold(0, |all, (one, _)| all | one.bits())
}

/// Nombres de los permisos delicados. Los demás se cuentan.
fn powers(bits: u64) -> String {
    let own = Permissions::from_bits_retain(bits);
    let mut names: Vec<String> = DELICATE
        .iter()
        .filter(|(one, _)| own.contains(*one))
        .map(|(_, name)| format!("**{name}**"))
        .collect();
    let others = (bits & !delicate()).count_ones();
    match others {
        0 => {}
        1 => names.push("1 permiso común".into()),
        others => names.push(format!("{others} permisos comunes")),
    }
    names.join(", ")
}

/// Un nombre corto que no puede dar formato ni mencionar.
fn named(name: &str) -> String {
    let short: String = name.chars().take(MAX_NAME).collect();
    let cut = if short.len() < name.len() { "…" } else { "" };
    format!("{}{cut}", escape(&short))
}

/// `private` nombra los canales. En un aviso no, porque no todo el equipo los ve.
fn describe(difference: &Difference, private: bool) -> String {
    let Difference { id, name, what } = difference;
    let name = named(name);
    let channel = || {
        if private {
            format!("<#{id}> ({name})")
        } else {
            format!("<#{id}>")
        }
    };
    match *what {
        What::RoleAdded => format!("Rol nuevo: {name}"),
        What::RoleRemoved => format!("Rol borrado: {name}"),
        What::RolePowers { gained, lost } => {
            let mut text = format!("Permisos del rol {name}");
            if gained != 0 {
                text.push_str(&format!(" · sumó {}", powers(gained)));
            }
            if lost != 0 {
                text.push_str(&format!(" · perdió {}", powers(lost)));
            }
            text
        }
        What::BotAdded => format!("Bot nuevo: {name}"),
        What::BotRemoved => format!("Bot quitado: {name}"),
        // Discord no lista los canales que el bot no puede ver. No se distinguen de uno borrado.
        What::ChannelAdded => format!("Canal nuevo o recién visible para el bot: {}", channel()),
        What::ChannelRemoved if private => {
            format!("Canal borrado u oculto para el bot: {name}")
        }
        What::ChannelRemoved => "Canal borrado u oculto para el bot".into(),
        What::ChannelAccess => format!("Permisos cambiados en {}", channel()),
        What::HookAdded => "Webhook nuevo".into(),
        What::HookRemoved => "Webhook borrado".into(),
        What::Wave { joins, young } => {
            format!("Oleada de {joins} ingresos, {young} con cuentas nuevas")
        }
    }
}

/// Estado actual. `None` si es demasiado grande o Discord informó algo incoherente.
async fn snapshot(http: &Http, guild: GuildId, now: i64) -> serenity::Result<Option<Inventory>> {
    let (details, channels, hooks) = tokio::join!(
        limited(http.get_guild(guild)),
        limited(http.get_channels(guild)),
        limited(http.get_guild_webhooks(guild)),
    );
    let details = details?;
    let channels = channels?;
    if details.id != guild
        || !details.roles.contains_key(&RoleId::new(guild.get()))
        || channels.iter().any(|channel| channel.guild_id != guild)
    {
        return Ok(None);
    }
    let hooks = match hooks {
        Ok(hooks) => {
            if hooks
                .iter()
                .any(|hook| hook.guild_id.is_some_and(|id| id != guild))
            {
                return Ok(None);
            }
            let mut ids: Vec<_> = hooks.iter().map(|hook| hook.id.get()).collect();
            ids.sort_unstable();
            if ids.windows(2).any(|pair| pair[0] == pair[1]) {
                return Ok(None);
            }
            Some(ids)
        }
        // Falta el permiso. El resto se puede comparar igual.
        Err(serenity::Error::Http(error))
            if error.status_code().is_some_and(|code| code == 403) =>
        {
            None
        }
        Err(error) => return Err(error),
    };
    let roles = details.roles.into_values().map(|role| Role {
        id: role.id.get(),
        permissions: role.permissions.bits(),
        bot: role.tags.bot_id.is_some(),
        name: role.name,
    });
    let channels = channels.into_iter().map(|channel| {
        let mut people = 0_u16;
        let mut rules = Vec::new();
        for rule in &channel.permission_overwrites {
            match rule.kind {
                PermissionOverwriteType::Role(id) => {
                    rules.push((id.get(), rule.allow.bits(), rule.deny.bits()));
                }
                _ => people = people.saturating_add(1),
            }
        }
        Channel {
            id: channel.id.get(),
            name: channel.name,
            rules,
            people,
        }
    });
    Ok(Inventory::new(
        now,
        roles.collect(),
        channels.collect(),
        hooks,
    ))
}

/// Quita del inventario lo que el propio bot cambia al cerrar un canal. Cualquier otro cambio en
/// ese canal se sigue notando.
fn masked(inventory: &Inventory, book: &Book, guild: GuildId, now: i64) -> Inventory {
    let mut inventory = inventory.clone();
    for channel in &mut inventory.channels {
        if !book.ledger.explains(channel.id, now) {
            continue;
        }
        for (role, allow, deny) in &mut channel.rules {
            if *role == guild.get() {
                *allow &= !WRITING.bits();
                *deny &= !WRITING.bits();
            }
        }
        channel
            .rules
            .retain(|(role, allow, deny)| *role != guild.get() || allow | deny != 0);
    }
    inventory
}

/// Solo los cambios graves que corresponde avisar al equipo.
struct News {
    differences: Vec<Difference>,
    channel: u64,
}

fn update(book: &mut Book, new: Inventory, guild: GuildId, now: i64) -> Option<News> {
    let Some(old) = book.record.seen.take() else {
        book.record.seen = Some(new);
        return None;
    };
    let new = new.keeping_hooks(&old);
    let unchanged =
        old.roles == new.roles && old.channels == new.channels && old.hooks == new.hooks;
    if unchanged {
        // Sin cambios no hay nada que escribir.
        book.record.seen = Some(old);
        return None;
    }
    let mut differences = compare(
        &masked(&old, book, guild, now),
        &masked(&new, book, guild, now),
    );
    book.record.seen = Some(new);
    book.record.note(differences.iter().cloned(), now);
    let channel = book.integrity_alerts?;
    // Las bajas son graves en conjunto. Un alta peligrosa no vuelve graves las demás.
    let removed = |item: &Difference| {
        matches!(
            item.what,
            What::RoleRemoved | What::BotRemoved | What::ChannelRemoved
        )
    };
    let mass =
        differences.iter().filter(|item| removed(item)).count() >= bot_application::integrity::MASS;
    let seen = book.record.seen.as_ref()?;
    differences.retain(|item| {
        (mass && removed(item)) || serious(std::slice::from_ref(item), seen, delicate())
    });
    (!differences.is_empty()).then_some(News {
        differences,
        channel,
    })
}

/// Compara el servidor con la última revisión. También nota lo que cambió con el bot apagado.
pub async fn tick(
    http: &Http,
    guild: GuildId,
    store: &ContainmentStore,
    now: i64,
) -> Result<(), String> {
    if !store.read(|book| book.watching).await {
        return Ok(());
    }
    let new = match snapshot(http, guild, now).await {
        Ok(Some(new)) => new,
        Ok(None) => return Err(too_large()),
        Err(error) => {
            crate::report("consultar los roles y canales", error);
            return Err("No pude comparar el servidor. Voy a reintentarlo.".into());
        }
    };
    let news = store
        .change(|book| {
            // Pudo apagarse durante la consulta.
            if book.watching {
                update(book, new, guild, now)
            } else {
                None
            }
        })
        .await?;
    if let Some(news) = news {
        alert(http, guild, Some(news.channel), &notice(&news)).await;
    }
    Ok(())
}

fn notice(news: &News) -> String {
    let title = "**⚠️ Cambios importantes en el servidor**";
    let lines: Vec<_> = news
        .differences
        .iter()
        .map(|difference| format!("- {}", describe(difference, false)))
        .collect();
    format!("{title}\n{}\n{WHO}", listed(&lines, PAGE_UNITS))
}

/// Conserva renglones completos, incluso si los nombres tienen caracteres de dos unidades.
fn fitting(lines: &[String], limit: usize) -> usize {
    let mut remaining = limit;
    lines
        .iter()
        .take(PER_PAGE)
        .take_while(|line| {
            let Some(rest) = remaining.checked_sub(line.encode_utf16().count() + 1) else {
                return false;
            };
            remaining = rest;
            true
        })
        .count()
}

fn listed(lines: &[String], limit: usize) -> String {
    let shown = fitting(lines, limit).min(8);
    let mut text = lines[..shown].join("\n");
    if lines.len() > shown {
        text.push_str(&format!("\n…y {} más.", lines.len() - shown));
    }
    text
}

fn too_large() -> String {
    format!(
        "No pude hacer el inventario. Los datos son incompletos, incoherentes o superan el límite de {MAX_ROLES} roles, {MAX_CHANNELS} canales y {MAX_HOOKS} webhooks."
    )
}

fn dated(entry: &Logged) -> String {
    format!("<t:{}:f> · {}", entry.at, describe(&entry.difference, true))
}

impl Desk<'_> {
    async fn take_inventory(&self, accept: bool) -> serenity::Result<String> {
        let Some(new) = snapshot(self.http, self.guild, self.now).await? else {
            return Ok(too_large());
        };
        let mut strong: Vec<_> = new
            .roles
            .iter()
            .filter(|role| role.permissions & delicate() != 0)
            .map(|role| {
                let kind = if role.bot { " (bot)" } else { "" };
                let own = powers(role.permissions & delicate());
                format!("- {}{kind}: {own}", named(&role.name))
            })
            .collect();
        strong.sort_unstable();
        let bots = new.roles.iter().filter(|role| role.bot).count();
        let hooks = match &new.hooks {
            Some(hooks) => hooks.len().to_string(),
            None => "sin datos, me falta **Gestionar webhooks**".into(),
        };
        let mut text = format!(
            "**Inventario del servidor**\nRoles: {}\nCanales que puedo ver: {}\nBots con rol propio: {bots}\nWebhooks: {hooks}\n**Roles con permisos delicados: {}**\n{}",
            new.roles.len(),
            new.channels.len(),
            strong.len(),
            listed(&strong, PAGE_UNITS)
        );
        if accept {
            let accepted = self
                .store
                .change(|book| book.record.accepted = Some(new))
                .await;
            text.push_str(match accepted {
                Ok(()) => "\nAcepté este estado. `/integridad comparar` lo usa como referencia.",
                Err(error) => error,
            });
        } else {
            let known = self
                .store
                .read(|book| book.record.accepted.as_ref().map(|one| one.at))
                .await;
            text.push_str(&match known {
                Some(at) => format!("\nEl estado aceptado es del <t:{at}:f>."),
                None => "\nSi todo está bien, aceptalo con la opción `aceptar`.".into(),
            });
        }
        Ok(text)
    }

    async fn watch(&self, active: bool) -> serenity::Result<String> {
        if !active {
            let stopped = self.store.change(|book| {
                book.watching = false;
                // Lo que cambie desde ahora no se compara con un estado viejo.
                book.record.seen = None;
            });
            return Ok(match stopped.await {
                Ok(()) => {
                    "Dejé de vigilar los cambios. Conservo los que ya anoté, hasta 30 días.".into()
                }
                Err(error) => error.into(),
            });
        }
        let Some(new) = snapshot(self.http, self.guild, self.now).await? else {
            return Ok(too_large());
        };
        let hooks = new.hooks.is_some();
        let started = self.store.change(|book| {
            if !book.watching {
                book.watching = true;
                book.record.seen = Some(new.clone());
            }
            let first = book.record.accepted.is_none();
            if first {
                book.record.accepted = Some(new);
            }
            (first, book.integrity_alerts)
        });
        let (first, channel) = match started.await {
            Ok(started) => started,
            Err(error) => return Ok(error.into()),
        };
        let mut text = "**Vigilancia activa**\nCada minuto comparo los roles, los permisos, los canales, los bots y los webhooks. No revierto nada ni sé quién hizo cada cambio.".to_owned();
        if first {
            text.push_str(
                "\nTomé el estado actual como referencia. Revisalo con `/integridad inventario`.",
            );
        }
        if !hooks {
            text.push_str("\n⚠️ No veo los webhooks. Me falta **Gestionar webhooks**.");
        }
        if channel.is_none() {
            text.push_str("\nPara recibir los avisos elegí un canal con `/integridad alertas`.");
        }
        Ok(text)
    }

    async fn integrity_alerts(&self, channel: Option<ChannelId>) -> serenity::Result<String> {
        if let Some(id) = channel
            && let Err(text) = staff_channel(self, id).await?
        {
            return Ok(text);
        }
        let changed = self
            .store
            .change(|book| book.integrity_alerts = channel.map(ChannelId::get));
        Ok(match (changed.await, channel) {
            (Err(error), _) => error.into(),
            (Ok(()), Some(id)) => format!(
                "Voy a avisar los cambios graves del servidor en <#{id}>. No escribo el nombre de los canales privados."
            ),
            (Ok(()), None) => {
                "Dejé de avisar en un canal. Los cambios quedan en `/integridad cambios`.".into()
            }
        })
    }

    async fn changes(&self, page: usize) -> String {
        let read = self.store.read(|book| {
            let lines = book.record.log().iter().rev().map(dated);
            (book.watching, lines.collect::<Vec<_>>())
        });
        let (watching, lines) = read.await;
        let mut text = if lines.is_empty() {
            "No hay cambios anotados en los últimos 30 días.".to_owned()
        } else {
            let mut remaining = lines.as_slice();
            let mut pages = 0;
            let mut shown = None;
            while !remaining.is_empty() {
                let (part, rest) = remaining.split_at(fitting(remaining, PAGE_UNITS).max(1));
                remaining = rest;
                pages += 1;
                if pages == page {
                    shown = Some(part);
                }
            }
            let Some(shown) = shown else {
                return format!("Esa página no existe. Hay {pages}.");
            };
            let position = if pages > 1 {
                format!("\nPágina {page} de {pages}")
            } else {
                String::new()
            };
            let list = shown.join("\n");
            format!(
                "**Cambios anotados: {}**\n{list}{position}\n{WHO}",
                lines.len()
            )
        };
        if !watching {
            text.push_str("\n⚠️ La vigilancia está apagada. Activala con `/integridad vigilar`.");
        }
        text
    }

    async fn contrast(&self) -> serenity::Result<String> {
        let accepted = self.store.read(|book| book.record.accepted.clone()).await;
        let Some(accepted) = accepted else {
            return Ok(NOT_ACCEPTED.into());
        };
        let Some(new) = snapshot(self.http, self.guild, self.now).await? else {
            return Ok(too_large());
        };
        let blind = new.hooks.is_none() || accepted.hooks.is_none();
        let (guild, now) = (self.guild, self.now);
        let compared = self.store.read(|book| {
            compare(
                &masked(&accepted, book, guild, now),
                &masked(&new, book, guild, now),
            )
        });
        let lines: Vec<_> = compared
            .await
            .iter()
            .map(|difference| format!("- {}", describe(difference, true)))
            .collect();
        let mut text = if lines.is_empty() {
            format!(
                "**Sin diferencias** con el estado aceptado el <t:{}:f>.",
                accepted.at
            )
        } else {
            format!(
                "**Diferencias con el estado aceptado el <t:{}:f>: {}**\n{}\n{WHO}\nSi están bien, aceptá el estado actual con `/integridad inventario`.",
                accepted.at,
                lines.len(),
                listed(&lines, PAGE_UNITS)
            )
        };
        if blind {
            text.push_str("\nNo comparé los webhooks, porque falta la lista de alguno de los dos.");
        }
        Ok(text)
    }

    async fn incident(&self, action: &str) -> Option<String> {
        let (by, now) = (self.command.user.id.get(), self.now);
        Some(match action {
            "abrir" => match self.store.change(|book| book.record.open(by, now)).await {
                Ok(Ok(id)) => format!(
                    "**Incidente {id} abierto**\nDesde ahora reúno los cambios del servidor, las oleadas y los canales restringidos. Cerralo con `/integridad incidente` cuando termine.\nPara contener usá `/antiraid contener` o `/canal bloquear`."
                ),
                Ok(Err(Error::Open(id))) => {
                    format!("El incidente {id} ya está abierto. Consultalo con la acción **Ver**.")
                }
                Ok(Err(Error::Clock)) => "La hora del equipo del bot es incorrecta.".into(),
                Ok(Err(_)) => INVALID.into(),
                Err(error) => error.into(),
            },
            "cerrar" => {
                let closed = self.store.change(|book| {
                    let closed = book.record.close(by, now);
                    closed.map(|incident| summary(book, &incident))
                });
                match closed.await {
                    Ok(Ok(text)) => text,
                    Ok(Err(_)) => "No hay ningún incidente abierto.".into(),
                    Err(error) => error.into(),
                }
            }
            "ver" => {
                let read = self.store.read(|book| {
                    let latest = book.record.latest();
                    latest.map(|incident| summary(book, &incident))
                });
                read.await
                    .unwrap_or_else(|| "Todavía no se abrió ningún incidente.".into())
            }
            _ => return None,
        })
    }
}

fn summary(book: &Book, incident: &Incident) -> String {
    let state = if incident.closed.is_some() {
        "cerrado"
    } else {
        "abierto"
    };
    let mut text = format!(
        "**Incidente {} · {state}**\nAbierto: <t:{}:f> por <@{}>",
        incident.id, incident.opened, incident.by
    );
    if let Some((at, by)) = incident.closed {
        text.push_str(&format!("\nCerrado: <t:{at}:f> por <@{by}>"));
    }
    let record: &Record = &book.record;
    let mut changes: Vec<_> = record.during(incident).map(dated).collect();
    changes.reverse();
    text.push_str(&format!("\n**Cambios anotados: {}**", changes.len()));
    if !changes.is_empty() {
        text.push_str(&format!("\n{}", listed(&changes, 800)));
    }
    let until = incident.closed.map_or(i64::MAX, |(at, _)| at);
    let (_, entries) = book.ledger.entries();
    let during: Vec<_> = entries
        .iter()
        .filter(|entry| (incident.opened..=until).contains(&entry.order.at))
        .map(channels::line)
        .collect();
    text.push_str(&format!("\n**Canales restringidos: {}**", during.len()));
    if !during.is_empty() {
        text.push_str(&format!("\n{}", listed(&during, 800)));
    }
    if !book.watching {
        text.push_str("\n⚠️ La vigilancia está apagada, así que puede haber cambios sin anotar.");
    }
    text
}

pub fn options() -> Vec<CreateCommandOption> {
    use CommandOptionType::{Boolean, Channel, Integer, String, SubCommand};
    let sub = |name: &str, text: &str| CreateCommandOption::new(SubCommand, name, text);
    vec![
        sub(
            "inventario",
            "Consultá los roles, canales, bots y webhooks actuales.",
        )
        .add_sub_option(CreateCommandOption::new(
            Boolean,
            "aceptar",
            "Verdadero para usar el estado actual como referencia.",
        )),
        sub("vigilar", "Activá o apagá la comparación de cada minuto.").add_sub_option(
            CreateCommandOption::new(Boolean, "activo", "Verdadero para activarla.").required(true),
        ),
        sub("cambios", "Consultá los últimos cambios anotados.").add_sub_option(
            CreateCommandOption::new(Integer, "pagina", "Número de página.").min_int_value(1),
        ),
        sub(
            "alertas",
            "Elegí un canal privado del equipo para los avisos.",
        )
        .add_sub_option(
            CreateCommandOption::new(
                Channel,
                "canal",
                "Canal del equipo. Si no elegís, deja de avisar.",
            )
            .channel_types(vec![ChannelType::Text]),
        ),
        sub("incidente", "Reuní lo que pase durante un problema.").add_sub_option(
            CreateCommandOption::new(String, "accion", "Qué hacer.")
                .add_string_choice("Ver el último", "ver")
                .add_string_choice("Abrir uno", "abrir")
                .add_string_choice("Cerrar el actual", "cerrar")
                .required(true),
        ),
        sub("comparar", "Compará el servidor con el estado aceptado."),
    ]
}

/// Lee y valida la orden completa antes de consultar a Discord. `None` si algo no corresponde.
async fn attend(desk: &Desk<'_>) -> Option<serenity::Result<String>> {
    let (action, mut args) = Args::of(desk.command)?;
    Some(match action {
        "inventario" => {
            let accept = args.flag("aceptar").unwrap_or(false);
            args.finish()?;
            desk.take_inventory(accept).await
        }
        "vigilar" => {
            let active = args.flag("activo")?;
            args.finish()?;
            desk.watch(active).await
        }
        "cambios" => {
            let page = usize::try_from(args.number("pagina").unwrap_or(1)).ok()?;
            args.finish()?;
            Ok(desk.changes(page).await)
        }
        "alertas" => {
            let channel = args.channel("canal");
            args.finish()?;
            desk.integrity_alerts(channel).await
        }
        "incidente" => {
            let action = args.text("accion")?;
            args.finish()?;
            Ok(desk.incident(action).await?)
        }
        "comparar" => {
            args.finish()?;
            desk.contrast().await
        }
        _ => return None,
    })
}

pub async fn run(desk: &Desk<'_>) -> serenity::Result<String> {
    attend(desk).await.unwrap_or_else(|| Ok(INVALID.into()))
}
