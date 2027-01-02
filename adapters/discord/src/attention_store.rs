// SPDX-License-Identifier: AGPL-3.0-only
//! Formularios con sus respuestas y preguntas frecuentes, en un archivo cifrado. No entra en las
//! copias: una vieja devolvería respuestas que alguien ya borró.
use std::path::Path;

use bot_application::{
    faq::{Entry, Faq, Suggestion},
    forms::{Field, Form, Forms, Reply, Stage},
};
use serde::{Deserialize, Serialize};
use serenity::all::GuildId;
use tokio::sync::Mutex;

use crate::sealed::{Failure, Sealed};

#[cfg(test)]
mod tests;

const PURPOSE: &str = "atencion";
const UNREADABLE: &str = "No se pudieron descifrar los formularios ni las preguntas frecuentes. No modifiqué el archivo.";
pub const FAILED: &str = "No pude guardar el cambio en el equipo del bot. No lo apliqué.";
const PENDING: &str =
    "Un borrado de los formularios o de las sugerencias no llegó al disco. Voy a reintentarlo.";

// No implementar Debug. Contiene respuestas de personas.
#[derive(Clone, Default, Eq, PartialEq)]
pub struct Book {
    pub forms: Forms,
    pub faq: Faq,
}

impl Book {
    fn expire(&mut self, now: i64) -> bool {
        now > 0 && (self.forms.expire(now) | self.faq.expire(now))
    }

    /// Retira lo que una persona escribió hasta ese momento.
    pub fn depart(&mut self, person: u64, until: i64) -> bool {
        self.forms.depart(person, until) | self.faq.depart(person, until)
    }
}

// Formato del archivo. No implementar Debug.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    forms: Vec<SavedForm>,
    last_entry: u32,
    entries: Vec<SavedEntry>,
    suggestions: Vec<SavedSuggestion>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedForm {
    id: u64,
    version: u32,
    name: String,
    about: String,
    role: u64,
    days: i64,
    stage: SavedStage,
    fields: Vec<SavedField>,
    replies: Vec<SavedReply>,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
enum SavedStage {
    #[serde(rename = "borrador")]
    Draft,
    #[serde(rename = "abierto")]
    Open,
    #[serde(rename = "cerrado")]
    Closed,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedField {
    name: String,
    max: u16,
    required: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedReply {
    person: u64,
    at: i64,
    answers: Vec<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedEntry {
    id: u32,
    question: String,
    answer: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedSuggestion {
    id: u32,
    person: u64,
    at: i64,
    question: String,
    answer: String,
}

fn encode(book: &Book) -> Option<Vec<u8>> {
    let field = |field: &Field| SavedField {
        name: field.name.clone(),
        max: field.max,
        required: field.required,
    };
    let reply = |reply: &Reply| SavedReply {
        person: reply.person,
        at: reply.at,
        answers: reply.answers.clone(),
    };
    let form = |form: &Form| SavedForm {
        id: form.id,
        version: form.version,
        name: form.name.clone(),
        about: form.about.clone(),
        role: form.role,
        days: form.days,
        stage: match form.stage {
            Stage::Draft => SavedStage::Draft,
            Stage::Open => SavedStage::Open,
            Stage::Closed => SavedStage::Closed,
        },
        fields: form.fields.iter().map(field).collect(),
        replies: form.replies.iter().map(reply).collect(),
    };
    let entry = |entry: &Entry| SavedEntry {
        id: entry.id,
        question: entry.question.clone(),
        answer: entry.answer.clone(),
    };
    let suggestion = |one: &Suggestion| SavedSuggestion {
        id: one.id,
        person: one.person,
        at: one.at,
        question: one.question.clone(),
        answer: one.answer.clone(),
    };
    let forms = book.forms.entries();
    let saved = Saved {
        forms: forms.iter().map(form).collect(),
        last_entry: book.faq.last(),
        entries: book.faq.entries().iter().map(entry).collect(),
        suggestions: book.faq.suggestions().iter().map(suggestion).collect(),
    };
    serde_json::to_vec(&saved).ok()
}

/// El núcleo vuelve a validar los límites.
fn decode(data: &[u8]) -> Option<Book> {
    let saved: Saved = serde_json::from_slice(data).ok()?;
    let field = |field: SavedField| Field {
        name: field.name,
        max: field.max,
        required: field.required,
    };
    let reply = |reply: SavedReply| Reply {
        person: reply.person,
        at: reply.at,
        answers: reply.answers,
    };
    let form = |form: SavedForm| Form {
        id: form.id,
        version: form.version,
        name: form.name,
        about: form.about,
        role: form.role,
        days: form.days,
        stage: match form.stage {
            SavedStage::Draft => Stage::Draft,
            SavedStage::Open => Stage::Open,
            SavedStage::Closed => Stage::Closed,
        },
        fields: form.fields.into_iter().map(field).collect(),
        replies: form.replies.into_iter().map(reply).collect(),
    };
    let entry = |entry: SavedEntry| Entry {
        id: entry.id,
        question: entry.question,
        answer: entry.answer,
    };
    let suggestion = |one: SavedSuggestion| Suggestion {
        id: one.id,
        person: one.person,
        at: one.at,
        question: one.question,
        answer: one.answer,
    };
    let forms = saved.forms.into_iter().map(form).collect();
    let entries = saved.entries.into_iter().map(entry).collect();
    let suggestions = saved.suggestions.into_iter().map(suggestion).collect();
    Some(Book {
        forms: Forms::restore(forms).ok()?,
        faq: Faq::restore(saved.last_entry, entries, suggestions).ok()?,
    })
}

// No implementar Debug.
#[derive(Default)]
struct State {
    book: Book,
    /// La memoria tiene un borrado que no llegó al disco.
    unsaved: bool,
}

// No implementar Debug. Contiene la clave y datos personales.
pub struct AttentionStore {
    file: Sealed,
    state: Mutex<State>,
    // Solo definiciones confirmadas. El botón no espera al archivo ni copia respuestas.
    definitions: std::sync::RwLock<Vec<Form>>,
}

impl AttentionStore {
    /// Sin uso no crea el archivo.
    pub fn open(directory: &Path, guild: GuildId, key: [u8; 32]) -> Result<Self, &'static str> {
        let file = Sealed::new(directory, PURPOSE, guild, &key).ok_or(UNREADABLE)?;
        let book = match file.read() {
            Ok(Some(data)) => decode(&data).ok_or(UNREADABLE)?,
            Ok(None) => Book::default(),
            Err(Failure::Undecipherable) => return Err(UNREADABLE),
            Err(Failure::Unreadable) => {
                return Err("No se pudo leer el archivo de los formularios y las preguntas.");
            }
        };
        let state = State {
            book,
            unsaved: false,
        };
        Ok(Self {
            file,
            definitions: std::sync::RwLock::new(Self::definitions(&state.book)),
            state: Mutex::new(state),
        })
    }

    fn definitions(book: &Book) -> Vec<Form> {
        book.forms
            .entries()
            .iter()
            .map(|f| Form {
                id: f.id,
                version: f.version,
                name: f.name.clone(),
                about: f.about.clone(),
                role: f.role,
                days: f.days,
                stage: f.stage,
                fields: f.fields.clone(),
                replies: Vec::new(),
            })
            .collect()
    }

    pub fn definition(&self, id: u64) -> Option<Form> {
        self.definitions
            .read()
            .ok()?
            .iter()
            .find(|f| f.id == id)
            .cloned()
    }

    fn save(&self, book: &Book) -> Option<()> {
        self.file.write(encode(book)?)
    }

    pub async fn read<T>(&self, look: impl FnOnce(&Book) -> T) -> T {
        look(&self.state.lock().await.book)
    }

    /// Un cambio solo vale después de guardarlo. Con un rechazo no cambia nada.
    pub async fn change<T, E>(
        &self,
        edit: impl FnOnce(&mut Book) -> Result<T, E>,
    ) -> Result<Result<T, E>, &'static str> {
        let mut state = self.state.lock().await;
        self.apply(&mut state, edit)
    }

    /// Una autorización recién comprobada no se conserva si hay que esperar al disco.
    pub fn change_now<T, E>(
        &self,
        edit: impl FnOnce(&mut Book) -> Result<T, E>,
    ) -> Result<Result<T, E>, &'static str> {
        let mut state = self
            .state
            .try_lock()
            .map_err(|_| "Estoy guardando otro cambio. Volvé a intentarlo en un momento.")?;
        self.apply(&mut state, edit)
    }

    fn apply<T, E>(
        &self,
        state: &mut State,
        edit: impl FnOnce(&mut Book) -> Result<T, E>,
    ) -> Result<Result<T, E>, &'static str> {
        let mut next = state.book.clone();
        let result = edit(&mut next);
        if result.is_ok() && (state.unsaved || next != state.book) {
            self.save(&next).ok_or(FAILED)?;
            let definitions = Self::definitions(&next);
            *self
                .definitions
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = definitions;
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

    /// Retira lo vencido y reintenta lo pendiente. Sin cambios no escribe.
    pub async fn maintain(&self, now: i64) -> Result<(), &'static str> {
        self.force(|book| book.expire(now)).await
    }
}
