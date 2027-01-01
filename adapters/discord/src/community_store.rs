// SPDX-License-Identifier: AGPL-3.0-only
//! Directorio, invitaciones del bot y ausencias, en un archivo cifrado. No entra en las copias:
//! tiene códigos vigentes y datos personales con plazo.
use std::{
    path::Path,
    sync::{Mutex as Shared, MutexGuard, PoisonError},
};

use bot_application::{
    absences::{Absence, Absences},
    directory::{Directory, Entry, Resource},
    invites::{Arrival, Counts, Invite, Invites, Origin, Snapshot, Tracker},
};
use serde::{Deserialize, Serialize};
use serenity::all::GuildId;
use tokio::sync::Mutex;

use crate::sealed::{Failure, Sealed};

#[cfg(test)]
mod tests;

const PURPOSE: &str = "comunidad";
const UNREADABLE: &str = "No se pudieron descifrar el directorio, las invitaciones ni las ausencias. No modifiqué el archivo.";
pub const FAILED: &str = "No pude guardar el cambio en el equipo del bot. No lo apliqué.";
const PENDING: &str =
    "Un cambio de las invitaciones o las ausencias no llegó al disco. Voy a reintentarlo.";

// No implementar Debug. Identifica a personas y contiene códigos vigentes.
#[derive(Clone, Default, Eq, PartialEq)]
pub struct Book {
    pub directory: Directory,
    pub invites: Invites,
    pub absences: Absences,
}

impl Book {
    fn expire(&mut self, now: i64) -> bool {
        self.invites.expire(now) | self.absences.expire(now)
    }
}

// Formato del archivo. No implementar Debug.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    directory: SavedDirectory,
    last_invite: u32,
    invites: Vec<SavedInvite>,
    origins: Option<SavedCounts>,
    absences: Vec<SavedAbsence>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedDirectory {
    rules: String,
    rules_channel: Option<u64>,
    channels: Vec<(u64, String)>,
    team: Vec<(u64, String)>,
    resources: Vec<(String, String)>,
    languages: Vec<(String, String)>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedInvite {
    id: u32,
    code: String,
    channel: u64,
    at: i64,
    expires: i64,
    max_uses: u8,
    joins: u32,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedCounts {
    since: i64,
    others: u32,
    unknown: u32,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedAbsence {
    person: u64,
    at: i64,
    until: i64,
    reason: String,
}

fn encode(book: &Book) -> Option<Vec<u8>> {
    let directory = &book.directory;
    let notes = |list: &[Entry]| list.iter().map(|e| (e.id, e.note.clone())).collect();
    let resource = |item: &Resource| (item.name.clone(), item.link.clone());
    let invite = |invite: &Invite| SavedInvite {
        id: invite.id,
        code: invite.code.clone(),
        channel: invite.channel,
        at: invite.at,
        expires: invite.expires,
        max_uses: invite.max_uses,
        joins: invite.joins,
    };
    let absence = |absence: &Absence| SavedAbsence {
        person: absence.person,
        at: absence.at,
        until: absence.until,
        reason: absence.reason.clone(),
    };
    let saved = Saved {
        directory: SavedDirectory {
            rules: directory.rules.clone(),
            rules_channel: directory.rules_channel,
            channels: notes(&directory.channels),
            team: notes(&directory.team),
            resources: directory.resources.iter().map(resource).collect(),
            languages: directory.languages.clone(),
        },
        last_invite: book.invites.last(),
        invites: book.invites.entries().iter().map(invite).collect(),
        origins: book.invites.counts().map(|counts| SavedCounts {
            since: counts.since,
            others: counts.others,
            unknown: counts.unknown,
        }),
        absences: book.absences.entries().iter().map(absence).collect(),
    };
    serde_json::to_vec(&saved).ok()
}

/// El núcleo vuelve a validar los límites.
fn decode(data: &[u8]) -> Option<Book> {
    let saved: Saved = serde_json::from_slice(data).ok()?;
    let notes = |list: Vec<(u64, String)>| {
        let entry = |(id, note)| Entry { id, note };
        list.into_iter().map(entry).collect()
    };
    let directory = Directory {
        rules: saved.directory.rules,
        rules_channel: saved.directory.rules_channel,
        channels: notes(saved.directory.channels),
        team: notes(saved.directory.team),
        resources: saved
            .directory
            .resources
            .into_iter()
            .map(|(name, link)| Resource { name, link })
            .collect(),
        languages: saved.directory.languages,
    };
    let invites = saved.invites.into_iter().map(|invite| Invite {
        id: invite.id,
        code: invite.code,
        channel: invite.channel,
        at: invite.at,
        expires: invite.expires,
        max_uses: invite.max_uses,
        joins: invite.joins,
    });
    let counts = saved.origins.map(|counts| Counts {
        since: counts.since,
        others: counts.others,
        unknown: counts.unknown,
    });
    let absences = saved.absences.into_iter().map(|absence| Absence {
        person: absence.person,
        at: absence.at,
        until: absence.until,
        reason: absence.reason,
    });
    Some(Book {
        directory: Some(directory).filter(Directory::is_valid)?,
        invites: Invites::restore(saved.last_invite, invites.collect(), counts).ok()?,
        absences: Absences::restore(absences.collect()).ok()?,
    })
}

// No implementar Debug.
#[derive(Default)]
struct State {
    book: Book,
    /// La memoria tiene algo que no llegó al disco.
    unsaved: bool,
}

// No implementar Debug. Contiene la clave, códigos vigentes y datos personales.
pub struct CommunityStore {
    file: Sealed,
    state: Mutex<State>,
    tracker: Shared<Tracker>,
    /// Crear o caducar invitaciones. De a una.
    pub desk: Mutex<()>,
}

/// Una entrada en curso. Si se abandona, cuenta como una consulta fallida.
pub struct Joining<'a> {
    store: &'a CommunityStore,
    arrival: Option<Arrival>,
}

impl Joining<'_> {
    pub fn settle(mut self, list: Option<Snapshot>) -> Origin {
        match self.arrival.take() {
            Some(arrival) => self.store.tracker().settle(arrival, list),
            None => Origin::Unknown,
        }
    }
}

impl Drop for Joining<'_> {
    fn drop(&mut self) {
        if let Some(arrival) = self.arrival.take() {
            self.store.tracker().settle(arrival, None);
        }
    }
}

impl CommunityStore {
    /// Sin uso no crea el archivo.
    pub fn open(directory: &Path, guild: GuildId, key: [u8; 32]) -> Result<Self, &'static str> {
        let file = Sealed::new(directory, PURPOSE, guild, &key).ok_or(UNREADABLE)?;
        let book = match file.read() {
            Ok(Some(data)) => decode(&data).ok_or(UNREADABLE)?,
            Ok(None) => Book::default(),
            Err(Failure::Undecipherable) => return Err(UNREADABLE),
            Err(Failure::Unreadable) => {
                return Err(
                    "No se pudo leer el archivo del directorio, las invitaciones y las ausencias.",
                );
            }
        };
        Ok(Self {
            file,
            state: Mutex::new(State {
                book,
                unsaved: false,
            }),
            tracker: Shared::default(),
            desk: Mutex::default(),
        })
    }

    pub fn tracker(&self) -> MutexGuard<'_, Tracker> {
        self.tracker.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Se llama apenas llega el aviso de una entrada, antes de esperar nada.
    pub fn joining(&self) -> Joining<'_> {
        let arrival = Some(self.tracker().arrive());
        Joining {
            store: self,
            arrival,
        }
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
        // Una baja pendiente todavía no está guardada, aunque en memoria no cambie nada.
        if state.unsaved || next != state.book {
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
