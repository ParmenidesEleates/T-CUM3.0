// SPDX-License-Identifier: AGPL-3.0-only
//! Casos de soporte cifrados en disco. Cada comunidad tiene su propio archivo.
use std::{
    borrow::Cow,
    path::{Path, PathBuf},
};

use bot_application::support::{self, Actor, Case, Desk, Note, Request, Response, Scope};
use ring::{
    aead::{Aad, CHACHA20_POLY1305, LessSafeKey, NONCE_LEN, Nonce, UnboundKey},
    hkdf::{HKDF_SHA256, Salt},
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};
use serenity::all::{GuildId, InteractionId, UserId};
use tokio::sync::Mutex;

use bot_storage::{read_optional, replace};

#[cfg(test)]
mod tests;

const VERSION: u8 = 1;
const UNREADABLE: &str = "No se pudieron descifrar los casos de soporte. No los modifiqué.";
const FAILED: &str = "No pude guardar el cambio en el equipo del bot. Probá de nuevo.";
const PENDING: &str = "No pude terminar de borrar casos de soporte. Voy a reintentarlo.";
const FOREIGN: &str = "El pedido no corresponde a este servidor.";

type Cases = Desk<UserId, InteractionId>;

// Formato del archivo. No implementar Debug. Contienen datos personales.
// Un campo desconocido indica otra versión. Ignorarlo lo perdería al guardar.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved<'a> {
    enabled: bool,
    #[serde(borrow)]
    cases: Vec<SavedCase<'a>>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedCase<'a> {
    owner: UserId,
    closed: bool,
    #[serde(borrow)]
    notes: Vec<SavedNote<'a>>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedNote<'a> {
    id: InteractionId,
    at: i64,
    staff: bool,
    #[serde(borrow)]
    text: Cow<'a, str>,
}

impl<'a> From<&'a Note<InteractionId>> for SavedNote<'a> {
    fn from(note: &'a Note<InteractionId>) -> Self {
        Self {
            id: note.id,
            at: note.at,
            staff: note.from == Scope::Staff,
            text: Cow::Borrowed(&note.text),
        }
    }
}

fn encode(desk: &Cases) -> Option<Vec<u8>> {
    let cases = desk.cases().iter().map(|case| SavedCase {
        owner: case.owner,
        closed: case.closed,
        notes: case.notes.iter().map(SavedNote::from).collect(),
    });
    let saved = Saved {
        enabled: desk.enabled(),
        cases: cases.collect(),
    };
    serde_json::to_vec(&saved).ok()
}

/// El núcleo vuelve a validar los límites y las relaciones entre los casos.
fn decode(data: &[u8]) -> Option<Cases> {
    let saved: Saved = serde_json::from_slice(data).ok()?;
    let note = |note: SavedNote| Note {
        id: note.id,
        at: note.at,
        from: if note.staff {
            Scope::Staff
        } else {
            Scope::Personal
        },
        text: note.text.into(),
    };
    let cases = saved.cases.into_iter().map(|case| Case {
        owner: case.owner,
        closed: case.closed,
        notes: case.notes.into_iter().map(note).collect(),
    });
    Desk::restore(saved.enabled, cases.collect()).ok()
}

// No implementar Debug. Contiene datos personales.
#[derive(Default)]
struct State {
    desk: Cases,
    /// La memoria tiene bajas o vencimientos que no llegaron al disco.
    unsaved: bool,
}

// No implementar Debug. Contiene la clave y datos personales.
pub struct CaseStore {
    path: PathBuf,
    key: LessSafeKey,
    guild: GuildId,
    state: Mutex<State>,
}

/// Deriva una clave propia para cada uso. La original solo cifra los cumpleaños.
pub fn derive(key: &[u8; 32], purpose: &[u8]) -> Option<LessSafeKey> {
    let secret = Salt::new(HKDF_SHA256, b"T-CUM3.0").extract(key);
    let purpose = [purpose];
    let derived = secret.expand(&purpose, &CHACHA20_POLY1305).ok()?;
    Some(LessSafeKey::new(UnboundKey::from(derived)))
}

impl CaseStore {
    /// Un almacén nuevo empieza desactivado y no crea el archivo.
    pub fn open(directory: &Path, guild: GuildId, key: [u8; 32]) -> Result<Self, &'static str> {
        let mut store = Self {
            path: directory.join(format!("soporte-{guild}.bin")),
            key: derive(&key, b"soporte").ok_or(UNREADABLE)?,
            guild,
            state: Mutex::default(),
        };
        match read_optional(&store.path) {
            // No reemplazar un archivo ilegible. Puede recuperarse con la clave original.
            Ok(Some(data)) => store.state.get_mut().desk = store.decrypt(data).ok_or(UNREADABLE)?,
            Ok(None) => {}
            Err(_) => return Err("No se pudo leer el archivo de soporte."),
        }
        Ok(store)
    }

    /// Liga el contenido a su uso y a su servidor. Impide intercambiar archivos.
    fn context(&self) -> Aad<String> {
        Aad::from(format!("T-CUM3.0 soporte {VERSION} {}", self.guild))
    }

    fn decrypt(&self, mut data: Vec<u8>) -> Option<Cases> {
        let (version, rest) = data.split_first_mut()?;
        if *version != VERSION {
            return None;
        }
        let (nonce, content) = rest.split_at_mut_checked(NONCE_LEN)?;
        let nonce = Nonce::try_assume_unique_for_key(nonce).ok()?;
        let content = self.key.open_in_place(nonce, self.context(), content);
        decode(content.ok()?)
    }

    fn encrypt(&self, desk: &Cases) -> Option<Vec<u8>> {
        let mut nonce = [0; NONCE_LEN];
        SystemRandom::new().fill(&mut nonce).ok()?;
        let mut content = encode(desk)?;
        let unique = Nonce::assume_unique_for_key(nonce);
        self.key
            .seal_in_place_append_tag(unique, self.context(), &mut content)
            .ok()?;
        Some([&[VERSION], &nonce[..], &content].concat())
    }

    fn save(&self, desk: &Cases) -> Option<()> {
        replace(&self.path, &self.encrypt(desk)?).ok()
    }

    fn persist(&self, state: &mut State) -> Result<(), &'static str> {
        if state.unsaved {
            self.save(&state.desk).ok_or(PENDING)?;
            state.unsaved = false;
        }
        Ok(())
    }

    /// El resultado exterior informa fallas del almacén. El interior es la decisión del
    /// núcleo. Un cambio solo se confirma y se hace visible después de guardarlo.
    pub async fn handle(
        &self,
        guild: GuildId,
        actor: Actor<UserId>,
        event: InteractionId,
        now: i64,
        request: Request<InteractionId>,
    ) -> Result<Result<Response<InteractionId>, support::Error>, &'static str> {
        if guild != self.guild {
            return Err(FOREIGN);
        }
        let mut state = self.state.lock().await;
        let mut next = state.desk.clone();
        let result = next.execute(actor, event, now, request);
        if matches!(&result, Ok(response) if response.changed()) {
            if self.save(&next).is_none() {
                // El cambio pedido no vale, pero lo vencido no vuelve a mostrarse.
                state.unsaved |= state.desk.expire(now);
                return Err(FAILED);
            }
            *state = State {
                desk: next,
                unsaved: false,
            };
        } else if now > 0 {
            state.unsaved |= state.desk.expire(now);
        }
        Ok(result)
    }

    /// Casos vigentes de una persona, para que pueda llevárselos.
    pub async fn owned(&self, owner: UserId, now: i64) -> Vec<Case<UserId, InteractionId>> {
        let mut desk = self.state.lock().await.desk.clone();
        desk.expire(now);
        let own = desk.cases().iter().filter(|case| case.owner == owner);
        own.cloned().collect()
    }

    /// Borra los casos de quien dejó el servidor o lo pidió. Vale en memoria aunque falle el disco,
    /// y `maintain` lo reintenta.
    pub async fn depart(&self, owner: UserId) -> Result<(), &'static str> {
        let mut state = self.state.lock().await;
        state.unsaved |= state.desk.depart(owner);
        self.persist(&mut state)
    }

    /// Elimina los casos vencidos y reintenta los borrados pendientes. Sin cambios no escribe.
    pub async fn maintain(&self, now: i64) -> Result<(), &'static str> {
        let mut state = self.state.lock().await;
        if now > 0 {
            state.unsaved |= state.desk.expire(now);
        }
        self.persist(&mut state)
    }
}
