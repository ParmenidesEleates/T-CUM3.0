// SPDX-License-Identifier: AGPL-3.0-only
//! Archivo cifrado de una comunidad para un solo uso. Decide la protección, no el contenido.
use std::path::{Path, PathBuf};

use bot_storage::{read_optional, replace};
use ring::{
    aead::{Aad, LessSafeKey, NONCE_LEN, Nonce},
    rand::{SecureRandom, SystemRandom},
};
use serenity::all::GuildId;

use crate::cases::derive;

const VERSION: u8 = 1;

#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    /// No se pudo leer del disco.
    Unreadable,
    /// Otra clave, otro servidor, otro uso, otra versión o contenido dañado.
    Undecipherable,
}

// No implementar Debug. Contiene la clave.
pub struct Sealed {
    pub path: PathBuf,
    key: LessSafeKey,
    context: String,
}

impl Sealed {
    /// `purpose` distingue la clave, el archivo y su contexto de los de otros almacenes.
    pub fn new(directory: &Path, purpose: &str, guild: GuildId, key: &[u8; 32]) -> Option<Self> {
        Some(Self {
            path: directory.join(format!("{purpose}-{guild}.bin")),
            key: derive(key, purpose.as_bytes())?,
            context: format!("T-CUM3.0 {purpose} {VERSION} {guild}"),
        })
    }

    /// `None` si el archivo todavía no existe. Nunca lo modifica.
    pub fn read(&self) -> Result<Option<Vec<u8>>, Failure> {
        let data = read_optional(&self.path).map_err(|_| Failure::Unreadable)?;
        data.map(|data| self.open(data).ok_or(Failure::Undecipherable))
            .transpose()
    }

    fn open(&self, mut data: Vec<u8>) -> Option<Vec<u8>> {
        let (version, rest) = data.split_first_mut()?;
        if *version != VERSION {
            return None;
        }
        let (nonce, content) = rest.split_at_mut_checked(NONCE_LEN)?;
        let nonce = Nonce::try_assume_unique_for_key(nonce).ok()?;
        let context = Aad::from(&self.context);
        let content = self.key.open_in_place(nonce, context, content).ok()?;
        Some(content.to_vec())
    }

    pub fn write(&self, mut content: Vec<u8>) -> Option<()> {
        let mut nonce = [0; NONCE_LEN];
        SystemRandom::new().fill(&mut nonce).ok()?;
        let unique = Nonce::assume_unique_for_key(nonce);
        self.key
            .seal_in_place_append_tag(unique, Aad::from(&self.context), &mut content)
            .ok()?;
        replace(&self.path, &[&[VERSION], &nonce[..], &content].concat()).ok()
    }
}
