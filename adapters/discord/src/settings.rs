// SPDX-License-Identifier: AGPL-3.0-only
//! Ajustes del servidor. Contienen canales, roles y textos. Nunca datos de personas.
use std::{
    env, fs, io,
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
};

use serde::{Deserialize, Serialize};
use serenity::all::{ChannelId, GuildId, RoleId};
use tokio::sync::Mutex;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notice {
    pub channel: ChannelId,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Greeting {
    pub channel: ChannelId,
    pub text: String,
    pub hour: u8,
    /// Horas de diferencia con UTC.
    pub offset: i8,
    /// Último día con saludo, para no repetirlo.
    pub greeted: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub welcome: Option<Notice>,
    pub farewell: Option<Notice>,
    pub auto_role: Option<RoleId>,
    pub birthdays: Option<Greeting>,
}

#[derive(Clone)]
pub struct Store {
    path: Option<PathBuf>,
    current: Arc<Mutex<Settings>>,
}

/// `STATE_DIRECTORY` es la carpeta privada que systemd asigna al servicio.
pub fn directory() -> Option<PathBuf> {
    ["BOT_DATA_DIR", "STATE_DIRECTORY"]
        .into_iter()
        .find_map(|name| env::var_os(name).filter(|value| !value.is_empty()))
        .map(PathBuf::from)
}

impl Store {
    pub fn open(guild: GuildId) -> Result<Self, &'static str> {
        Self::at(directory().as_deref(), guild)
    }

    pub fn at(directory: Option<&Path>, guild: GuildId) -> Result<Self, &'static str> {
        let path = directory.map(|directory| directory.join(format!("ajustes-{guild}.json")));
        let current = match path.as_deref().map(fs::read) {
            None => Settings::default(),
            Some(Err(error)) if error.kind() == io::ErrorKind::NotFound => Settings::default(),
            Some(Err(_)) => return Err("No se pudieron leer los ajustes guardados."),
            // No reemplazar un archivo dañado. Puede recuperarse a mano.
            Some(Ok(data)) => serde_json::from_slice(&data).map_err(
                |_| "El archivo de ajustes está dañado. Corregilo o movelo a otra carpeta.",
            )?,
        };
        Ok(Self {
            path,
            current: Arc::new(Mutex::new(current)),
        })
    }

    #[cfg(test)]
    pub fn fixed(settings: Settings) -> Self {
        Self {
            path: None,
            current: Arc::new(Mutex::new(settings)),
        }
    }

    pub async fn get(&self) -> Settings {
        self.current.lock().await.clone()
    }

    /// Guarda en disco antes de aplicar el cambio.
    pub async fn change(&self, change: impl FnOnce(&mut Settings)) -> Result<(), &'static str> {
        let Some(path) = &self.path else {
            return Err("Esta instalación no puede guardar ajustes. Definí BOT_DATA_DIR.");
        };
        let mut current = self.current.lock().await;
        let mut next = current.clone();
        change(&mut next);
        serde_json::to_vec_pretty(&next)
            .map_err(io::Error::from)
            .and_then(|data| replace(path, &data))
            .map_err(|_| "No pude guardar los ajustes en el equipo del bot.")?;
        *current = next;
        Ok(())
    }
}

/// Escribe una copia y la renombra, para no dejar un archivo a medias ante un corte.
pub fn replace(path: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(directory) = path.parent() {
        fs::create_dir_all(directory)?;
    }
    let copy = path.with_extension("tmp");
    let mut file = fs::File::create(&copy)?;
    file.write_all(data)?;
    file.sync_all()?;
    drop(file);
    fs::rename(copy, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn changes_survive_a_restart_and_damaged_files_are_kept() {
        let guild = GuildId::new(42);
        let dir = env::temp_dir().join(format!("bot-ajustes-{}", std::process::id()));
        let store = Store::at(Some(&dir), guild).unwrap();
        assert_eq!(store.get().await, Settings::default());
        for role in [7, 8] {
            store
                .change(|settings| settings.auto_role = Some(RoleId::new(role)))
                .await
                .unwrap();
        }
        let reopened = Store::at(Some(&dir), guild).unwrap().get().await;
        let other = Store::at(Some(&dir), GuildId::new(43)).unwrap().get().await;
        let path = dir.join("ajustes-42.json");
        fs::write(&path, "{").unwrap();
        let damaged = Store::at(Some(&dir), guild).err();
        let content = fs::read_to_string(&path).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(reopened.auto_role, Some(RoleId::new(8)));
        assert_eq!(other, Settings::default());
        assert!(damaged.is_some_and(|text| text.contains("dañado")));
        assert_eq!(content, "{");
    }

    #[tokio::test]
    async fn a_failed_save_changes_nothing() {
        let store = Store::at(None, GuildId::new(42)).unwrap();
        let result = store
            .change(|settings| settings.auto_role = Some(RoleId::new(7)))
            .await;
        assert!(result.is_err());
        assert_eq!(store.get().await, Settings::default());
    }
}
