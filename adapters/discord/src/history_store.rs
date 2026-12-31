// SPDX-License-Identifier: AGPL-3.0-only
//! Historial de moderación cifrado en disco, junto con sus reglas.
use std::path::Path;

use bot_application::history::{
    Act, Case, Change, Error, History, Kind, Note, Outcome, Previous, Reason, Rules,
};
use serde::{Deserialize, Serialize};
use serenity::all::GuildId;
use tokio::sync::Mutex;

use crate::sealed::{Failure, Sealed};

#[cfg(test)]
mod tests;

const UNREADABLE: &str = "No se pudo descifrar el historial de moderación. No lo modifiqué.";
pub const FAILED: &str = "No pude guardar el cambio en el equipo del bot. Probá de nuevo.";
const PENDING: &str =
    "Un cambio del historial de moderación no llegó al disco. Voy a reintentarlo.";

pub fn kind_key(kind: Kind) -> &'static str {
    match kind {
        Kind::Timeout => "silenciar",
        Kind::EndTimeout => "desilenciar",
        Kind::Kick => "expulsar",
        Kind::Ban => "banear",
        Kind::Unban => "desbanear",
        Kind::Purge => "limpiar",
    }
}

pub fn kind(key: &str) -> Option<Kind> {
    Kind::ALL.into_iter().find(|kind| kind_key(*kind) == key)
}

pub fn reason_key(reason: Reason) -> &'static str {
    match reason {
        Reason::Unspecified => "sin-indicar",
        Reason::Spam => "spam",
        Reason::Harassment => "acoso",
        Reason::Content => "contenido",
        Reason::Impersonation => "suplantacion",
        Reason::Other => "otro",
    }
}

pub fn reason(key: &str) -> Option<Reason> {
    Reason::ALL.into_iter().find(|r| reason_key(*r) == key)
}

pub fn outcome_key(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Pending => "en-curso",
        Outcome::Done => "hecha",
        Outcome::Failed => "rechazada",
        Outcome::Uncertain => "dudosa",
    }
}

pub fn outcome(key: &str) -> Option<Outcome> {
    use Outcome::{Done, Failed, Pending, Uncertain};
    [Pending, Done, Failed, Uncertain]
        .into_iter()
        .find(|outcome| outcome_key(*outcome) == key)
}

// Formato del archivo. No implementar Debug. Puede identificar a personas.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    rules: SavedRules,
    last: u32,
    cases: Vec<SavedCase>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedRules {
    enabled: bool,
    days: u16,
    ignored: Vec<String>,
    excluded: Vec<u64>,
    destination: Option<u64>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedCase {
    id: u32,
    event: u64,
    kind: String,
    target: Option<u64>,
    author: u64,
    channel: u64,
    at: i64,
    outcome: String,
    reason: String,
    resolved: bool,
    notes: Vec<SavedNote>,
    links: Vec<u32>,
    changes: Vec<SavedChange>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedNote {
    author: u64,
    at: i64,
    text: Box<str>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedChange {
    author: u64,
    at: i64,
    previous: SavedPrevious,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum SavedPrevious {
    Reason(String),
    Outcome(String),
}

fn encode(history: &History) -> Option<Vec<u8>> {
    let rules = history.rules();
    let (last, cases) = history.entries();
    let cases = cases.iter().map(|case| SavedCase {
        id: case.id,
        event: case.act.event,
        kind: kind_key(case.act.kind).into(),
        target: case.act.target,
        author: case.act.author,
        channel: case.act.channel,
        at: case.act.at,
        outcome: outcome_key(case.outcome).into(),
        reason: reason_key(case.reason).into(),
        resolved: case.resolved,
        notes: case
            .notes
            .iter()
            .map(|note| SavedNote {
                author: note.author,
                at: note.at,
                text: note.text.clone(),
            })
            .collect(),
        links: case.links.clone(),
        changes: case
            .changes
            .iter()
            .map(|change| SavedChange {
                author: change.author,
                at: change.at,
                previous: match change.previous {
                    Previous::Reason(old) => SavedPrevious::Reason(reason_key(old).into()),
                    Previous::Outcome(old) => SavedPrevious::Outcome(outcome_key(old).into()),
                },
            })
            .collect(),
    });
    let saved = Saved {
        rules: SavedRules {
            enabled: rules.enabled,
            days: rules.days,
            ignored: rules.ignored.iter().map(|k| kind_key(*k).into()).collect(),
            excluded: rules.excluded.clone(),
            destination: rules.destination,
        },
        last,
        cases: cases.collect(),
    };
    serde_json::to_vec(&saved).ok()
}

/// El núcleo vuelve a validar los límites y las relaciones entre los casos.
fn decode(data: &[u8]) -> Option<History> {
    let saved: Saved = serde_json::from_slice(data).ok()?;
    let ignored = saved.rules.ignored.iter().map(|key| kind(key));
    let rules = Rules {
        enabled: saved.rules.enabled,
        days: saved.rules.days,
        ignored: ignored.collect::<Option<_>>()?,
        excluded: saved.rules.excluded,
        destination: saved.rules.destination,
    };
    let change = |change: SavedChange| {
        Some(Change {
            author: change.author,
            at: change.at,
            previous: match change.previous {
                SavedPrevious::Reason(key) => Previous::Reason(reason(&key)?),
                SavedPrevious::Outcome(key) => Previous::Outcome(outcome(&key)?),
            },
        })
    };
    let note = |note: SavedNote| Note {
        author: note.author,
        at: note.at,
        text: note.text,
    };
    let cases = saved.cases.into_iter().map(|case| {
        Some(Case {
            id: case.id,
            act: Act {
                event: case.event,
                kind: kind(&case.kind)?,
                target: case.target,
                author: case.author,
                channel: case.channel,
                at: case.at,
            },
            outcome: outcome(&case.outcome)?,
            reason: reason(&case.reason)?,
            resolved: case.resolved,
            notes: case.notes.into_iter().map(note).collect(),
            links: case.links,
            changes: case
                .changes
                .into_iter()
                .map(change)
                .collect::<Option<_>>()?,
        })
    });
    History::restore(rules, saved.last, cases.collect::<Option<_>>()?).ok()
}

// No implementar Debug. Puede identificar a personas.
#[derive(Default)]
struct State {
    history: History,
    /// La memoria tiene algo que no llegó al disco.
    unsaved: bool,
}

// No implementar Debug. Contiene la clave y datos personales.
pub struct HistoryStore {
    file: Sealed,
    state: Mutex<State>,
}

impl HistoryStore {
    /// Un historial nuevo empieza apagado y no crea el archivo.
    pub fn open(directory: &Path, guild: GuildId, key: [u8; 32]) -> Result<Self, &'static str> {
        let file = Sealed::new(directory, "historial", guild, &key).ok_or(UNREADABLE)?;
        let history = match file.read() {
            Ok(Some(data)) => decode(&data).ok_or(UNREADABLE)?,
            Ok(None) => History::default(),
            Err(Failure::Undecipherable) => return Err(UNREADABLE),
            Err(Failure::Unreadable) => {
                return Err("No se pudo leer el archivo del historial de moderación.");
            }
        };
        Ok(Self {
            file,
            state: Mutex::new(State {
                history,
                unsaved: false,
            }),
        })
    }

    fn save(&self, history: &History) -> Option<()> {
        self.file.write(encode(history)?)
    }

    pub async fn read<T>(&self, look: impl FnOnce(&History) -> T) -> T {
        look(&self.state.lock().await.history)
    }

    /// Un cambio solo vale después de guardarlo. El error interior es la decisión del núcleo.
    pub async fn change<T>(
        &self,
        edit: impl FnOnce(&mut History) -> Result<T, Error>,
    ) -> Result<Result<T, Error>, &'static str> {
        let mut state = self.state.lock().await;
        let mut next = state.history.clone();
        let result = edit(&mut next);
        if result.is_ok() && next != state.history {
            self.save(&next).ok_or(FAILED)?;
            *state = State {
                history: next,
                unsaved: false,
            };
        }
        Ok(result)
    }

    /// El hecho ya ocurrió, así que vale aunque falle el disco. `maintain` lo reintenta.
    pub async fn force(&self, edit: impl FnOnce(&mut History) -> bool) -> Result<(), &'static str> {
        let mut state = self.state.lock().await;
        state.unsaved |= edit(&mut state.history);
        self.persist(&mut state)
    }

    /// Retira lo vencido y reintenta lo pendiente. Sin cambios no escribe.
    pub async fn maintain(&self, now: i64) -> Result<(), &'static str> {
        self.force(|history| history.expire(now)).await
    }

    fn persist(&self, state: &mut State) -> Result<(), &'static str> {
        if state.unsaved {
            self.save(&state.history).ok_or(PENDING)?;
            state.unsaved = false;
        }
        Ok(())
    }
}
