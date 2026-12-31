// SPDX-License-Identifier: AGPL-3.0-only
//! Restricciones de canales, vigilancia de ingresos e inventario del servidor, en un solo
//! archivo cifrado. Juntos, porque deshacer una restricción depende de todos ellos.
use std::path::Path;

use bot_application::{
    containment::{End, Entry, Ledger, Order, Stage, Value, Why},
    integrity::{Channel, Difference, Incident, Inventory, Logged, Record, Role, What},
    raid::Rules,
};
use serde::{Deserialize, Serialize};
use serenity::all::GuildId;
use tokio::sync::Mutex;

use crate::sealed::{Failure, Sealed};

#[cfg(test)]
mod tests;

const UNREADABLE: &str =
    "No se pudieron descifrar las restricciones de canales. No modifiqué el archivo.";
pub const FAILED: &str = "No pude guardar el cambio en el equipo del bot. No hice la acción.";
const PENDING: &str =
    "Un cambio de las restricciones de canales no llegó al disco. Voy a reintentarlo.";

/// Pausa de invitaciones pedida por el bot. Discord la termina sola.
#[derive(Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Invites {
    pub until: i64,
    pub by: u64,
}

// No implementar Debug. Puede identificar a quien modera.
#[derive(Clone, Default, Eq, PartialEq)]
pub struct Book {
    pub rules: Rules,
    /// Canal privado para los avisos de ingresos y de restricciones.
    pub raid_alerts: Option<u64>,
    pub ledger: Ledger,
    pub invites: Option<Invites>,
    /// Se compara el servidor cada minuto.
    pub watching: bool,
    pub integrity_alerts: Option<u64>,
    pub record: Record,
}

impl Book {
    /// Retira lo que cumplió su plazo.
    fn expire(&mut self, now: i64) -> bool {
        let ledger = self.ledger.expire(now);
        let record = self.record.expire(now);
        let ended = self.invites.take_if(|invites| invites.until <= now);
        ledger || record || ended.is_some()
    }
}

// Formato del archivo. No implementar Debug. Puede identificar a personas.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    raid: SavedRules,
    raid_alerts: Option<u64>,
    last: u32,
    entries: Vec<SavedEntry>,
    invites: Option<Invites>,
    watching: bool,
    integrity_alerts: Option<u64>,
    accepted: Option<SavedInventory>,
    seen: Option<SavedInventory>,
    log: Vec<SavedChange>,
    last_incident: u32,
    incidents: Vec<SavedIncident>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedRules {
    enabled: bool,
    joins: u16,
    seconds: u16,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedEntry {
    id: u32,
    event: u64,
    channel: u64,
    author: u64,
    at: i64,
    due: Option<i64>,
    before: SavedValue,
    after: SavedValue,
    grouped: bool,
    stage: String,
    changed: i64,
    by: Option<u64>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum SavedValue {
    Slow(u16),
    Access {
        allow: u64,
        deny: u64,
        present: bool,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedInventory {
    at: i64,
    roles: Vec<SavedRole>,
    channels: Vec<SavedChannel>,
    hooks: Option<Vec<u64>>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedRole {
    id: u64,
    name: String,
    permissions: u64,
    bot: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedChannel {
    id: u64,
    name: String,
    rules: Vec<(u64, u64, u64)>,
    people: u16,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedChange {
    at: i64,
    id: u64,
    name: String,
    what: SavedWhat,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum SavedWhat {
    RoleAdded,
    RoleRemoved,
    RolePowers { gained: u64, lost: u64 },
    BotAdded,
    BotRemoved,
    ChannelAdded,
    ChannelRemoved,
    ChannelAccess,
    HookAdded,
    HookRemoved,
    Wave { joins: u32, young: u32 },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedIncident {
    id: u32,
    opened: i64,
    by: u64,
    closed: Option<(i64, u64)>,
}

const STAGES: [(Stage, &str); 10] = [
    (Stage::Applying, "aplicando"),
    (Stage::Active, "activa"),
    (Stage::Unconfirmed, "sin-confirmar"),
    (Stage::Lifting, "deshaciendo"),
    (Stage::Review(Why::Changed), "revisar-cambio"),
    (Stage::Review(Why::Refused), "revisar-rechazo"),
    (Stage::Closed(End::Restored), "restaurada"),
    (Stage::Closed(End::Kept), "aceptada"),
    (Stage::Closed(End::Gone), "sin-canal"),
    (Stage::Closed(End::Rejected), "rechazada"),
];

impl From<Value> for SavedValue {
    fn from(value: Value) -> Self {
        match value {
            Value::Slow(seconds) => Self::Slow(seconds),
            Value::Access {
                allow,
                deny,
                present,
            } => Self::Access {
                allow,
                deny,
                present,
            },
        }
    }
}

impl From<SavedValue> for Value {
    fn from(value: SavedValue) -> Self {
        match value {
            SavedValue::Slow(seconds) => Self::Slow(seconds),
            SavedValue::Access {
                allow,
                deny,
                present,
            } => Self::Access {
                allow,
                deny,
                present,
            },
        }
    }
}

impl From<What> for SavedWhat {
    fn from(what: What) -> Self {
        match what {
            What::RoleAdded => Self::RoleAdded,
            What::RoleRemoved => Self::RoleRemoved,
            What::RolePowers { gained, lost } => Self::RolePowers { gained, lost },
            What::BotAdded => Self::BotAdded,
            What::BotRemoved => Self::BotRemoved,
            What::ChannelAdded => Self::ChannelAdded,
            What::ChannelRemoved => Self::ChannelRemoved,
            What::ChannelAccess => Self::ChannelAccess,
            What::HookAdded => Self::HookAdded,
            What::HookRemoved => Self::HookRemoved,
            What::Wave { joins, young } => Self::Wave { joins, young },
        }
    }
}

impl From<SavedWhat> for What {
    fn from(what: SavedWhat) -> Self {
        match what {
            SavedWhat::RoleAdded => Self::RoleAdded,
            SavedWhat::RoleRemoved => Self::RoleRemoved,
            SavedWhat::RolePowers { gained, lost } => Self::RolePowers { gained, lost },
            SavedWhat::BotAdded => Self::BotAdded,
            SavedWhat::BotRemoved => Self::BotRemoved,
            SavedWhat::ChannelAdded => Self::ChannelAdded,
            SavedWhat::ChannelRemoved => Self::ChannelRemoved,
            SavedWhat::ChannelAccess => Self::ChannelAccess,
            SavedWhat::HookAdded => Self::HookAdded,
            SavedWhat::HookRemoved => Self::HookRemoved,
            SavedWhat::Wave { joins, young } => Self::Wave { joins, young },
        }
    }
}

fn save_inventory(inventory: &Inventory) -> SavedInventory {
    let roles = inventory.roles.iter().map(|role| SavedRole {
        id: role.id,
        name: role.name.clone(),
        permissions: role.permissions,
        bot: role.bot,
    });
    let channels = inventory.channels.iter().map(|channel| SavedChannel {
        id: channel.id,
        name: channel.name.clone(),
        rules: channel.rules.clone(),
        people: channel.people,
    });
    SavedInventory {
        at: inventory.at,
        roles: roles.collect(),
        channels: channels.collect(),
        hooks: inventory.hooks.clone(),
    }
}

/// El núcleo vuelve a ordenar y validar.
fn load_inventory(saved: SavedInventory) -> Option<Inventory> {
    let roles = saved.roles.into_iter().map(|role| Role {
        id: role.id,
        name: role.name,
        permissions: role.permissions,
        bot: role.bot,
    });
    let channels = saved.channels.into_iter().map(|channel| Channel {
        id: channel.id,
        name: channel.name,
        rules: channel.rules,
        people: channel.people,
    });
    Inventory::new(saved.at, roles.collect(), channels.collect(), saved.hooks)
}

fn encode(book: &Book) -> Option<Vec<u8>> {
    let (last, entries) = book.ledger.entries();
    let entries = entries.iter().map(|entry| {
        let (_, stage) = STAGES.iter().find(|(stage, _)| *stage == entry.stage)?;
        let order = &entry.order;
        Some(SavedEntry {
            id: entry.id,
            event: order.event,
            channel: order.channel,
            author: order.author,
            at: order.at,
            due: order.due,
            before: order.before.into(),
            after: order.after.into(),
            grouped: order.grouped,
            stage: (*stage).into(),
            changed: entry.changed,
            by: entry.by,
        })
    });
    let log = book.record.log().iter().map(|entry| SavedChange {
        at: entry.at,
        id: entry.difference.id,
        name: entry.difference.name.clone(),
        what: entry.difference.what.into(),
    });
    let (last_incident, incidents) = book.record.incidents();
    let incidents = incidents.iter().map(|incident| SavedIncident {
        id: incident.id,
        opened: incident.opened,
        by: incident.by,
        closed: incident.closed,
    });
    let saved = Saved {
        raid: SavedRules {
            enabled: book.rules.enabled,
            joins: book.rules.joins,
            seconds: book.rules.seconds,
        },
        raid_alerts: book.raid_alerts,
        last,
        entries: entries.collect::<Option<_>>()?,
        invites: book.invites,
        watching: book.watching,
        integrity_alerts: book.integrity_alerts,
        accepted: book.record.accepted.as_ref().map(save_inventory),
        seen: book.record.seen.as_ref().map(save_inventory),
        log: log.collect(),
        last_incident,
        incidents: incidents.collect(),
    };
    serde_json::to_vec(&saved).ok()
}

/// El núcleo vuelve a validar los límites.
fn decode(data: &[u8]) -> Option<Book> {
    let saved: Saved = serde_json::from_slice(data).ok()?;
    let rules = Rules {
        enabled: saved.raid.enabled,
        joins: saved.raid.joins,
        seconds: saved.raid.seconds,
    };
    // Un identificador nulo no existe en Discord.
    if !rules.valid()
        || [saved.raid_alerts, saved.integrity_alerts].contains(&Some(0))
        || saved
            .invites
            .is_some_and(|pause| pause.until <= 0 || pause.by == 0)
    {
        return None;
    }
    let entries = saved.entries.into_iter().map(|entry| {
        if [entry.channel, entry.author, entry.event].contains(&0)
            || entry.by == Some(0)
            || (entry.grouped && entry.due.is_none())
        {
            return None;
        }
        // Una restauración nunca puede conceder permisos ajenos a la escritura.
        for value in [&entry.before, &entry.after] {
            match value {
                SavedValue::Access { allow, deny, .. }
                    if (allow | deny) & !crate::channels::WRITING.bits() != 0 =>
                {
                    return None;
                }
                SavedValue::Slow(seconds) if *seconds > 21_600 => return None,
                _ => {}
            }
        }
        let (stage, _) = STAGES.iter().find(|(_, key)| *key == entry.stage)?;
        Some(Entry {
            id: entry.id,
            order: Order {
                event: entry.event,
                channel: entry.channel,
                author: entry.author,
                at: entry.at,
                due: entry.due,
                before: entry.before.into(),
                after: entry.after.into(),
                grouped: entry.grouped,
            },
            stage: *stage,
            changed: entry.changed,
            by: entry.by,
        })
    });
    let ledger = Ledger::restore(saved.last, entries.collect::<Option<_>>()?).ok()?;
    let inventory = |saved: Option<SavedInventory>| match saved {
        Some(saved) => load_inventory(saved).map(Some),
        None => Some(None),
    };
    let log = saved.log.into_iter().map(|entry| Logged {
        at: entry.at,
        difference: Difference {
            id: entry.id,
            name: entry.name,
            what: entry.what.into(),
        },
    });
    let incidents = saved.incidents.into_iter().map(|incident| Incident {
        id: incident.id,
        opened: incident.opened,
        by: incident.by,
        closed: incident.closed,
    });
    let record = Record::restore(
        inventory(saved.accepted)?,
        inventory(saved.seen)?,
        log.collect(),
        saved.last_incident,
        incidents.collect(),
    );
    Some(Book {
        rules,
        raid_alerts: saved.raid_alerts,
        ledger,
        invites: saved.invites,
        watching: saved.watching,
        integrity_alerts: saved.integrity_alerts,
        record: record.ok()?,
    })
}

// No implementar Debug. Puede identificar a personas.
#[derive(Default)]
struct State {
    book: Book,
    /// La memoria tiene algo que no llegó al disco.
    unsaved: bool,
}

// No implementar Debug. Contiene la clave y datos personales.
pub struct ContainmentStore {
    file: Sealed,
    state: Mutex<State>,
}

impl ContainmentStore {
    /// Sin uso no crea el archivo.
    pub fn open(directory: &Path, guild: GuildId, key: [u8; 32]) -> Result<Self, &'static str> {
        let file = Sealed::new(directory, "contencion", guild, &key).ok_or(UNREADABLE)?;
        let book = match file.read() {
            Ok(Some(data)) => decode(&data).ok_or(UNREADABLE)?,
            Ok(None) => Book::default(),
            Err(Failure::Undecipherable) => return Err(UNREADABLE),
            Err(Failure::Unreadable) => {
                return Err("No se pudo leer el archivo de las restricciones de canales.");
            }
        };
        Ok(Self {
            file,
            state: Mutex::new(State {
                book,
                unsaved: false,
            }),
        })
    }

    fn save(&self, book: &Book) -> Option<()> {
        self.file.write(encode(book)?)
    }

    pub async fn read<T>(&self, look: impl FnOnce(&Book) -> T) -> T {
        look(&self.state.lock().await.book)
    }

    /// Un cambio solo vale después de guardarlo.
    pub async fn change<T>(&self, edit: impl FnOnce(&mut Book) -> T) -> Result<T, &'static str> {
        let mut state = self.state.lock().await;
        let mut next = state.book.clone();
        let result = edit(&mut next);
        if next != state.book {
            self.save(&next).ok_or(FAILED)?;
            *state = State {
                book: next,
                unsaved: false,
            };
        }
        Ok(result)
    }

    /// El hecho ya ocurrió, así que vale aunque falle el disco. `maintain` lo reintenta.
    pub async fn force(&self, edit: impl FnOnce(&mut Book) -> bool) -> Result<(), &'static str> {
        let mut state = self.state.lock().await;
        state.unsaved |= edit(&mut state.book);
        if state.unsaved {
            self.save(&state.book).ok_or(PENDING)?;
            state.unsaved = false;
        }
        Ok(())
    }

    /// Retira lo vencido y reintenta lo pendiente. No usa la red. Sin cambios no escribe.
    pub async fn maintain(&self, now: i64) -> Result<(), &'static str> {
        self.force(|book| book.expire(now)).await
    }
}
