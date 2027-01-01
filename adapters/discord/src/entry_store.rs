// SPDX-License-Identifier: AGPL-3.0-only
//! Verificación, paneles y roles con vencimiento, en un solo archivo cifrado. Juntos, porque
//! todos deciden sobre los roles de una misma persona.
use std::{
    collections::HashMap,
    path::Path,
    sync::{Mutex as Shared, PoisonError},
    time::{Duration, Instant},
};

use bot_application::{
    admission::{Admissions, Mode},
    catalog::{Catalog, Look, Panel},
    loans::{End, Loan, Loans, Order, Stage, Why},
    review::{Queue, Topic, Waiting},
};
use serde::{Deserialize, Serialize};
use serenity::all::{GuildId, UserId};
use tokio::sync::Mutex;

use crate::{
    configure::MAX_TEXT,
    role_admin::Previews,
    sealed::{Failure, Sealed},
};

#[cfg(test)]
pub mod tests;

const UNREADABLE: &str =
    "No se pudieron descifrar la verificación ni los roles. No modifiqué el archivo.";
pub const FAILED: &str = "No pude guardar el cambio en el equipo del bot. No hice la acción.";
const PENDING: &str =
    "Un cambio de la verificación o los roles no llegó al disco. Voy a reintentarlo.";
/// Texto más largo de las reglas, en unidades UTF-16. Tiene que entrar en un mensaje.
pub const MAX_RULES: usize = 1800;
/// Margen para que un pedido sin respuesta termine de aplicarse.
const LINGER: Duration = Duration::from_secs(30);

/// Cómo se acepta la entrada. Empieza apagada.
#[derive(Clone, Default, Eq, PartialEq)]
pub struct Rules {
    pub enabled: bool,
    pub mode: Mode,
    /// Rol que recibe quien acepta.
    pub role: Option<u64>,
    pub text: String,
    /// Cambia con el texto. Quien pulsa un panel viejo aceptaría otra cosa.
    pub version: u32,
    /// Canal y mensaje del panel vigente.
    pub panel: Option<(u64, u64)>,
}

impl Rules {
    fn valid(&self) -> bool {
        let ids = [self.role, self.panel.map(|p| p.0), self.panel.map(|p| p.1)];
        !ids.contains(&Some(0))
            && self.text.encode_utf16().count() <= MAX_RULES
            && self.text.is_empty() == (self.version == 0)
            && (!self.enabled || self.role.is_some() && self.panel.is_some() && self.version > 0)
    }
}

// No implementar Debug. Identifica a personas.
#[derive(Clone, Default, Eq, PartialEq)]
pub struct Book {
    pub rules: Rules,
    pub admissions: Admissions,
    pub catalog: Catalog,
    pub loans: Loans,
}

impl Book {
    /// Olvida lo que una persona tenía hasta ese momento.
    pub fn depart(&mut self, person: u64, until: i64) -> bool {
        self.admissions.depart(person, until) | self.loans.depart(person, until)
    }

    fn expire(&mut self, now: i64) -> bool {
        self.admissions.expire(now) | self.loans.expire(now)
    }
}

// Formato del archivo. No implementar Debug. Identifica a personas.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    rules: SavedRules,
    last_case: u32,
    waiting: Vec<SavedWaiting>,
    refused: Vec<(u64, i64)>,
    delivering: Vec<(u64, i64)>,
    last_panel: u32,
    panels: Vec<SavedPanel>,
    groups: Vec<Vec<u64>>,
    needs: Vec<(u64, u64)>,
    last_loan: u32,
    loans: Vec<SavedLoan>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedRules {
    enabled: bool,
    mode: SavedMode,
    role: Option<u64>,
    text: String,
    version: u32,
    panel: Option<(u64, u64)>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum SavedMode {
    Direct,
    Review,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedWaiting {
    id: u32,
    topic: SavedTopic,
    person: u64,
    at: i64,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum SavedTopic {
    Admission,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedPanel {
    id: u32,
    version: u32,
    menu: bool,
    channel: u64,
    message: Option<u64>,
    text: String,
    roles: Vec<u64>,
    max: Option<u8>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedLoan {
    id: u32,
    event: u64,
    person: u64,
    role: u64,
    author: u64,
    at: i64,
    due: i64,
    stage: String,
    changed: i64,
}

const STAGES: [(Stage, &str); 10] = [
    (Stage::Giving, "entregando"),
    (Stage::Active, "activa"),
    (Stage::Unconfirmed, "sin-confirmar"),
    (Stage::Taking, "retirando"),
    (Stage::Review(Why::Refused), "revisar-rechazo"),
    (Stage::Review(Why::Doubtful), "revisar-duda"),
    (Stage::Closed(End::Taken), "retirada"),
    (Stage::Closed(End::Removed), "sin-rol"),
    (Stage::Closed(End::Kept), "conservada"),
    (Stage::Closed(End::Rejected), "no-entregada"),
];

fn encode(book: &Book) -> Option<Vec<u8>> {
    let rules = &book.rules;
    let (last_case, waiting) = book.admissions.queue.entries();
    let waiting = waiting.iter().map(|case| SavedWaiting {
        id: case.id,
        topic: match case.topic {
            Topic::Admission => SavedTopic::Admission,
        },
        person: case.person,
        at: case.at,
    });
    let (refused, delivering) = book.admissions.notes();
    let catalog = book.catalog.parts();
    let panels = catalog.panels.iter().map(|panel| SavedPanel {
        id: panel.id,
        version: panel.version,
        menu: panel.look == Look::Menu,
        channel: panel.channel,
        message: panel.message,
        text: panel.text.clone(),
        roles: panel.roles.clone(),
        max: panel.max,
    });
    let (last_loan, loans) = book.loans.entries();
    let loans = loans.iter().map(|loan| {
        let (_, stage) = STAGES.iter().find(|(stage, _)| *stage == loan.stage)?;
        let order = &loan.order;
        Some(SavedLoan {
            id: loan.id,
            event: order.event,
            person: order.person,
            role: order.role,
            author: order.author,
            at: order.at,
            due: order.due,
            stage: (*stage).into(),
            changed: loan.changed,
        })
    });
    let saved = Saved {
        rules: SavedRules {
            enabled: rules.enabled,
            mode: match rules.mode {
                Mode::Direct => SavedMode::Direct,
                Mode::Review => SavedMode::Review,
            },
            role: rules.role,
            text: rules.text.clone(),
            version: rules.version,
            panel: rules.panel,
        },
        last_case,
        waiting: waiting.collect(),
        refused: refused.to_vec(),
        delivering: delivering.to_vec(),
        last_panel: catalog.last,
        panels: panels.collect(),
        groups: catalog.groups.to_vec(),
        needs: catalog.needs.to_vec(),
        last_loan,
        loans: loans.collect::<Option<_>>()?,
    };
    serde_json::to_vec(&saved).ok()
}

/// El núcleo vuelve a validar los límites.
fn decode(data: &[u8]) -> Option<Book> {
    let saved: Saved = serde_json::from_slice(data).ok()?;
    let rules = Rules {
        enabled: saved.rules.enabled,
        mode: match saved.rules.mode {
            SavedMode::Direct => Mode::Direct,
            SavedMode::Review => Mode::Review,
        },
        role: saved.rules.role,
        text: saved.rules.text,
        version: saved.rules.version,
        panel: saved.rules.panel,
    };
    let long = |panel: &SavedPanel| panel.text.chars().count() > usize::from(MAX_TEXT);
    if !rules.valid() || saved.panels.iter().any(long) {
        return None;
    }
    let waiting = saved.waiting.into_iter().map(|case| Waiting {
        id: case.id,
        topic: match case.topic {
            SavedTopic::Admission => Topic::Admission,
        },
        person: case.person,
        at: case.at,
    });
    let queue = Queue::restore(saved.last_case, waiting.collect()).ok()?;
    let panels = saved.panels.into_iter().map(|panel| Panel {
        id: panel.id,
        version: panel.version,
        look: if panel.menu {
            Look::Menu
        } else {
            Look::Buttons
        },
        channel: panel.channel,
        message: panel.message,
        text: panel.text,
        roles: panel.roles,
        max: panel.max,
    });
    let loans = saved.loans.into_iter().map(|loan| {
        let (stage, _) = STAGES.iter().find(|(_, key)| *key == loan.stage)?;
        Some(Loan {
            id: loan.id,
            order: Order {
                event: loan.event,
                person: loan.person,
                role: loan.role,
                author: loan.author,
                at: loan.at,
                due: loan.due,
            },
            stage: *stage,
            changed: loan.changed,
        })
    });
    Some(Book {
        rules,
        admissions: Admissions::restore(queue, saved.refused, saved.delivering)?,
        catalog: Catalog::restore(
            saved.last_panel,
            panels.collect(),
            saved.groups,
            saved.needs,
        )
        .ok()?,
        loans: Loans::restore(saved.last_loan, loans.collect::<Option<_>>()?).ok()?,
    })
}

// No implementar Debug. Identifica a personas.
#[derive(Default)]
struct State {
    book: Book,
    /// La memoria tiene algo que no llegó al disco.
    unsaved: bool,
}

/// Personas con una operación en curso. `Some` si quedó una sin respuesta, hasta ese momento.
type Busy = Shared<HashMap<UserId, Option<Instant>>>;

/// Una sola operación a la vez por persona. Se libera al terminar.
pub struct Turn<'a> {
    busy: &'a Busy,
    person: UserId,
    lost: bool,
}

impl Turn<'_> {
    /// Discord no respondió. El pedido todavía puede aplicarse, así que nadie más decide aún.
    pub fn linger(&mut self) {
        self.lost = true;
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        let mut busy = self.busy.lock().unwrap_or_else(PoisonError::into_inner);
        if self.lost {
            busy.insert(self.person, Some(Instant::now() + LINGER));
        } else {
            busy.remove(&self.person);
        }
    }
}

// No implementar Debug. Contiene la clave y datos personales.
pub struct EntryStore {
    file: Sealed,
    state: Mutex<State>,
    busy: Busy,
    /// Publicar, editar o borrar un panel y los cambios en lote. De a uno.
    pub desk: Mutex<()>,
    pub previews: Previews,
}

/// Archivo de esta comunidad dentro de la carpeta de datos.
pub fn file_name(guild: GuildId) -> String {
    format!("{PURPOSE}-{guild}.bin")
}

const PURPOSE: &str = "ingreso";

impl EntryStore {
    /// Sin uso no crea el archivo.
    pub fn open(directory: &Path, guild: GuildId, key: [u8; 32]) -> Result<Self, &'static str> {
        let file = Sealed::new(directory, PURPOSE, guild, &key).ok_or(UNREADABLE)?;
        let book = match file.read() {
            Ok(Some(data)) => decode(&data).ok_or(UNREADABLE)?,
            Ok(None) => Book::default(),
            Err(Failure::Undecipherable) => return Err(UNREADABLE),
            Err(Failure::Unreadable) => {
                return Err("No se pudo leer el archivo de la verificación y los roles.");
            }
        };
        Ok(Self {
            file,
            state: Mutex::new(State {
                book,
                unsaved: false,
            }),
            busy: Busy::default(),
            desk: Mutex::default(),
            previews: Previews::default(),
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

    /// `None` si hay otra operación sobre la misma persona.
    pub fn turn(&self, person: UserId) -> Option<Turn<'_>> {
        let mut busy = self.busy.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        busy.retain(|_, until| until.is_none_or(|until| now < until));
        if busy.contains_key(&person) {
            return None;
        }
        busy.insert(person, None);
        drop(busy);
        Some(Turn {
            busy: &self.busy,
            person,
            lost: false,
        })
    }

    /// Espera la operación en curso, con un límite.
    pub async fn patient_turn(&self, person: UserId) -> Option<Turn<'_>> {
        let limit = Instant::now() + 2 * LINGER;
        loop {
            if let Some(turn) = self.turn(person) {
                return Some(turn);
            }
            if Instant::now() >= limit {
                return None;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }
}
