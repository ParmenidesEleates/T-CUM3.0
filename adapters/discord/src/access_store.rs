// SPDX-License-Identifier: AGPL-3.0-only
//! Accesos concedidos, cifrados en disco. No forman parte de las copias, para que recuperar
//! una no devuelva un acceso que ya se había quitado.
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use bot_application::access::{Error, Function, Grant, Grants, Holder};
use bot_storage::{read_optional, replace};
use ring::{
    aead::{Aad, LessSafeKey, NONCE_LEN, Nonce},
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};
use serenity::all::{GuildId, UserId};
use tokio::sync::{Mutex, watch};

use crate::{access_admin, cases};

#[cfg(test)]
mod tests;

const VERSION: u8 = 1;
const UNREADABLE: &str = "No se pudieron descifrar los accesos concedidos. No los modifiqué.";
const FAILED: &str = "No pude guardar el cambio en el equipo del bot. No concedí el acceso.";
const PENDING: &str = "El acceso ya no vale, pero no pude borrarlo del equipo del bot. Voy a reintentarlo. Si el bot se reinicia antes, revisá `/acceso listar`.";

// Formato del archivo. No implementar Debug. Puede identificar a personas.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    holder: SavedHolder,
    function: String,
    channel: Option<u64>,
    expires: Option<i64>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum SavedHolder {
    Role(u64),
    Person(u64),
}

fn encode(grants: &Grants) -> Option<Vec<u8>> {
    let saved = grants.entries().iter().map(|grant| Saved {
        holder: match grant.holder {
            Holder::Role(id) => SavedHolder::Role(id),
            Holder::Person(id) => SavedHolder::Person(id),
        },
        function: access_admin::key(grant.function).into(),
        channel: grant.channel,
        expires: grant.expires,
    });
    serde_json::to_vec(&saved.collect::<Vec<_>>()).ok()
}

/// El núcleo vuelve a validar los límites y los plazos.
fn decode(data: &[u8]) -> Option<Grants> {
    let saved: Vec<Saved> = serde_json::from_slice(data).ok()?;
    let grants = saved.into_iter().map(|saved| {
        Some(Grant {
            holder: match saved.holder {
                SavedHolder::Role(id) => Holder::Role(id),
                SavedHolder::Person(id) => Holder::Person(id),
            },
            function: access_admin::function(&saved.function)?,
            channel: saved.channel,
            expires: saved.expires,
        })
    });
    Grants::restore(grants.collect::<Option<_>>()?).ok()
}

// No implementar Debug. Contiene la clave y datos personales.
pub struct AccessStore {
    path: PathBuf,
    key: LessSafeKey,
    guild: GuildId,
    /// Ordena los cambios. Indica si la memoria tiene algo que no llegó al disco.
    unsaved: Mutex<bool>,
    /// Lo vigente. Una consulta nunca espera al disco.
    current: watch::Sender<Arc<Grants>>,
}

impl AccessStore {
    pub fn open(directory: &Path, guild: GuildId, key: [u8; 32]) -> Result<Self, &'static str> {
        let store = Self {
            path: directory.join(format!("accesos-{guild}.bin")),
            key: cases::derive(&key, b"accesos").ok_or(UNREADABLE)?,
            guild,
            unsaved: Mutex::default(),
            current: watch::Sender::default(),
        };
        match read_optional(&store.path) {
            // No reemplazar un archivo ilegible. Sin él no vale ninguna concesión.
            Ok(Some(data)) => {
                let grants = store.decrypt(data).ok_or(UNREADABLE)?;
                store.current.send_replace(Arc::new(grants));
            }
            Ok(None) => {}
            Err(_) => return Err("No se pudo leer el archivo de accesos."),
        }
        Ok(store)
    }

    /// Liga el contenido a su uso y a su servidor. Impide intercambiar archivos.
    fn context(&self) -> Aad<String> {
        Aad::from(format!("T-CUM3.0 accesos {VERSION} {}", self.guild))
    }

    fn decrypt(&self, mut data: Vec<u8>) -> Option<Grants> {
        let (version, rest) = data.split_first_mut()?;
        if *version != VERSION {
            return None;
        }
        let (nonce, content) = rest.split_at_mut_checked(NONCE_LEN)?;
        let nonce = Nonce::try_assume_unique_for_key(nonce).ok()?;
        let content = self.key.open_in_place(nonce, self.context(), content);
        decode(content.ok()?)
    }

    fn save(&self, grants: &Grants) -> Option<()> {
        let mut nonce = [0; NONCE_LEN];
        SystemRandom::new().fill(&mut nonce).ok()?;
        let mut content = encode(grants)?;
        let unique = Nonce::assume_unique_for_key(nonce);
        self.key
            .seal_in_place_append_tag(unique, self.context(), &mut content)
            .ok()?;
        replace(&self.path, &[&[VERSION], &nonce[..], &content].concat()).ok()
    }

    pub fn current(&self) -> Arc<Grants> {
        self.current.borrow().clone()
    }

    /// Cuántos valen en ese momento, aunque falte retirar los vencidos.
    pub fn valid(&self, now: i64) -> usize {
        let mut grants = Grants::clone(&self.current());
        grants.expire(now);
        grants.entries().len()
    }

    /// Concede solo si se pudo guardar. El error interior es la decisión del núcleo.
    pub async fn give(
        &self,
        actor: UserId,
        holder: Holder,
        function: Function,
        channel: Option<u64>,
        days: Option<i64>,
        now: i64,
    ) -> Result<Result<Grant, Error>, &'static str> {
        let mut unsaved = self.unsaved.lock().await;
        let mut next = Grants::clone(&self.current());
        let given = next.give(actor.get(), holder, function, channel, days, now);
        if given.is_ok() {
            self.save(&next).ok_or(FAILED)?;
            *unsaved = false;
            self.current.send_replace(Arc::new(next));
        }
        Ok(given)
    }

    /// Quita de inmediato, aunque falle el disco. `maintain` reintenta el guardado.
    pub async fn take(
        &self,
        holder: Holder,
        function: Option<Function>,
    ) -> Result<usize, &'static str> {
        let mut unsaved = self.unsaved.lock().await;
        let mut next = Grants::clone(&self.current());
        let taken = next.take(holder, function);
        if taken > 0 {
            self.current.send_replace(Arc::new(next));
            *unsaved = true;
        }
        self.persist(&mut unsaved)?;
        Ok(taken)
    }

    /// Retira lo vencido y reintenta lo pendiente. Sin cambios no escribe.
    pub async fn maintain(&self, now: i64) -> Result<(), &'static str> {
        let mut unsaved = self.unsaved.lock().await;
        let mut next = Grants::clone(&self.current());
        if next.expire(now) {
            self.current.send_replace(Arc::new(next));
            *unsaved = true;
        }
        self.persist(&mut unsaved)
    }

    fn persist(&self, unsaved: &mut bool) -> Result<(), &'static str> {
        if *unsaved {
            self.save(&self.current()).ok_or(PENDING)?;
            *unsaved = false;
        }
        Ok(())
    }
}
