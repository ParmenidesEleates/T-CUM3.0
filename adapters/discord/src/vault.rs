// SPDX-License-Identifier: AGPL-3.0-only
//! Fechas de cumpleaños cifradas en disco. Son el único dato personal que guarda el bot.
use std::{
    fs, io,
    path::{Path, PathBuf},
};

use ring::{
    aead::{Aad, CHACHA20_POLY1305, LessSafeKey, NONCE_LEN, Nonce, UnboundKey},
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};
use serenity::all::{GuildId, UserId};
use tokio::sync::Mutex;

use crate::settings::replace;

const VERSION: u8 = 1;
const UNREADABLE: &str = "No se pudieron descifrar las fechas de cumpleaños. No las modifiqué.";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Birthday {
    pub day: u8,
    pub month: u8,
}

// No implementar Debug. Contiene la clave y datos personales.
pub struct Vault {
    path: PathBuf,
    key: LessSafeKey,
    guild: GuildId,
    people: Mutex<Vec<(UserId, Birthday)>>,
}

impl Vault {
    pub fn open(directory: &Path, guild: GuildId, key: [u8; 32]) -> Result<Self, &'static str> {
        let key = UnboundKey::new(&CHACHA20_POLY1305, &key).map_err(|_| UNREADABLE)?;
        let mut vault = Self {
            path: directory.join(format!("cumples-{guild}.bin")),
            key: LessSafeKey::new(key),
            guild,
            people: Mutex::default(),
        };
        match fs::read(&vault.path) {
            Ok(data) => vault.people = Mutex::new(vault.decrypt(data).ok_or(UNREADABLE)?),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return Err("No se pudo leer el archivo de cumpleaños."),
        }
        Ok(vault)
    }

    /// Liga el contenido a su uso y a su servidor. Impide intercambiar archivos.
    fn context(&self) -> Aad<String> {
        Aad::from(format!("T-CUM3.0 cumples {VERSION} {}", self.guild))
    }

    fn decrypt(&self, mut data: Vec<u8>) -> Option<Vec<(UserId, Birthday)>> {
        let (version, rest) = data.split_first_mut()?;
        if *version != VERSION || rest.len() < NONCE_LEN {
            return None;
        }
        let (nonce, content) = rest.split_at_mut(NONCE_LEN);
        let nonce = Nonce::try_assume_unique_for_key(nonce).ok()?;
        let content = self.key.open_in_place(nonce, self.context(), content);
        serde_json::from_slice(content.ok()?).ok()
    }

    fn encrypt(&self, people: &[(UserId, Birthday)]) -> Option<Vec<u8>> {
        let mut nonce = [0; NONCE_LEN];
        SystemRandom::new().fill(&mut nonce).ok()?;
        let mut content = serde_json::to_vec(people).ok()?;
        let unique = Nonce::assume_unique_for_key(nonce);
        self.key
            .seal_in_place_append_tag(unique, self.context(), &mut content)
            .ok()?;
        Some([&[VERSION], &nonce[..], &content].concat())
    }

    async fn change(
        &self,
        change: impl FnOnce(&mut Vec<(UserId, Birthday)>),
    ) -> Result<(), &'static str> {
        const FAILED: &str = "No pude guardar el cambio en el equipo del bot. Probá de nuevo.";
        let mut people = self.people.lock().await;
        let mut next = people.clone();
        change(&mut next);
        if *people != next {
            let data = self.encrypt(&next).ok_or(FAILED)?;
            replace(&self.path, &data).map_err(|_| FAILED)?;
            *people = next;
        }
        Ok(())
    }

    pub async fn set(&self, user: UserId, date: Birthday) -> Result<(), &'static str> {
        self.change(|people| {
            people.retain(|(id, _)| *id != user);
            people.push((user, date));
        })
        .await
    }

    pub async fn remove(&self, user: UserId) -> Result<(), &'static str> {
        self.change(|people| people.retain(|(id, _)| *id != user))
            .await
    }

    pub async fn get(&self, user: UserId) -> Option<Birthday> {
        let people = self.people.lock().await;
        let found = people.iter().find(|(id, _)| *id == user);
        found.map(|(_, date)| *date)
    }

    pub async fn matching(&self, matches: impl Fn(Birthday) -> bool) -> Vec<UserId> {
        let people = self.people.lock().await;
        let found = people.iter().filter(|(_, date)| matches(*date));
        found.map(|(id, _)| *id).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GUILD: GuildId = GuildId::new(42);
    const KEY: [u8; 32] = [7; 32];

    #[tokio::test]
    async fn dates_are_encrypted_and_only_open_with_their_key_and_server() {
        let dir = std::env::temp_dir().join(format!("bot-cumples-{}", std::process::id()));
        let user = UserId::new(123_456_789);
        let date = Birthday { day: 5, month: 3 };
        let vault = Vault::open(&dir, GUILD, KEY).unwrap();
        vault
            .set(user, Birthday { day: 1, month: 1 })
            .await
            .unwrap();
        let first = fs::read(&vault.path).unwrap();
        vault.set(user, date).await.unwrap();
        let data = fs::read(&vault.path).unwrap();
        // Cada escritura usa un valor aleatorio distinto.
        assert_ne!(first[1..=NONCE_LEN], data[1..=NONCE_LEN]);
        assert!(!String::from_utf8_lossy(&data).contains("123456789"));

        let reopened = Vault::open(&dir, GUILD, KEY).unwrap();
        assert_eq!(reopened.get(user).await, Some(date));
        assert_eq!(reopened.matching(|_| true).await, [user]);

        assert!(Vault::open(&dir, GUILD, [8; 32]).is_err());
        fs::copy(&vault.path, dir.join("cumples-43.bin")).unwrap();
        assert!(Vault::open(&dir, GuildId::new(43), KEY).is_err());
        for damaged in [&data[..data.len() - 1], &data[..5], &[]] {
            fs::write(&vault.path, damaged).unwrap();
            assert!(Vault::open(&dir, GUILD, KEY).is_err());
            assert_eq!(fs::read(&vault.path).unwrap(), damaged);
        }

        vault.remove(user).await.unwrap();
        let empty = Vault::open(&dir, GUILD, KEY).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(empty.get(user).await, None);
    }
}
