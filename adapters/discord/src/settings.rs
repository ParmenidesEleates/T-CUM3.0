// SPDX-License-Identifier: AGPL-3.0-only
//! Ajustes del servidor. Contienen canales, roles y textos. Nunca datos de personas.
use std::{
    env, fs, io,
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
};

use bot_application::modules::Modules;
use serde::{Deserialize, Serialize};
use serenity::all::{ChannelId, GuildId, RoleId};
use tokio::sync::{Mutex, watch};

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
    #[serde(with = "crate::admin::codec", rename = "disabled_modules")]
    pub modules: Modules,
    #[serde(with = "crate::agenda")]
    pub reminders: Arc<crate::agenda::Agenda>,
    pub welcome: Option<Notice>,
    pub farewell: Option<Notice>,
    pub auto_role: Option<RoleId>,
    pub birthdays: Option<Greeting>,
}

pub const UNSAVED: &str = "Esta instalación no puede guardar ajustes. Definí BOT_DATA_DIR.";

/// Lo que hace falta para autorizar y armar la ayuda sin esperar a un guardado.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub modules: Modules,
    /// Los saludos de cumpleaños están activados.
    pub greets: bool,
}

impl From<&Settings> for Status {
    fn from(settings: &Settings) -> Self {
        Self {
            modules: settings.modules,
            greets: settings.birthdays.is_some(),
        }
    }
}

#[derive(Clone)]
pub struct Store {
    path: Option<PathBuf>,
    current: Arc<Mutex<Settings>>,
    /// Copia del último estado guardado. El disco nunca la retiene.
    status: Arc<watch::Sender<Status>>,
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
        Ok(Self::new(path, current))
    }

    fn new(path: Option<PathBuf>, settings: Settings) -> Self {
        Self {
            path,
            status: Arc::new(watch::Sender::new(Status::from(&settings))),
            current: Arc::new(Mutex::new(settings)),
        }
    }

    #[cfg(test)]
    pub fn fixed(settings: Settings) -> Self {
        Self::new(None, settings)
    }

    /// Hay una carpeta configurada. No comprueba que se pueda escribir en ella.
    pub fn can_save(&self) -> bool {
        self.path.is_some()
    }

    /// Último estado guardado, sin esperar a un cambio en curso.
    pub fn status(&self) -> Status {
        *self.status.borrow()
    }

    pub async fn get(&self) -> Settings {
        self.current.lock().await.clone()
    }

    /// Guarda en disco antes de aplicar el cambio.
    pub async fn change(&self, change: impl FnOnce(&mut Settings)) -> Result<(), &'static str> {
        self.update(|settings| {
            let mut next = settings.clone();
            change(&mut next);
            (Some(next), ())
        })
        .await
    }

    /// Decide y guarda sin que otro cambio pueda intercalarse. Con `None` no escribe.
    /// El resultado solo se entrega si no hacía falta guardar o si el guardado funcionó.
    pub async fn update<T>(
        &self,
        decide: impl FnOnce(&Settings) -> (Option<Settings>, T),
    ) -> Result<T, &'static str> {
        let mut current = self.current.lock().await;
        let (next, result) = decide(&current);
        let Some(next) = next else {
            return Ok(result);
        };
        let path = self.path.as_ref().ok_or(UNSAVED)?;
        serde_json::to_vec_pretty(&next)
            .map_err(io::Error::from)
            .and_then(|data| replace(path, &data))
            .map_err(|_| "No pude guardar los ajustes en el equipo del bot.")?;
        // Se publica con los ajustes todavía retenidos, para conservar el orden de los cambios.
        self.status.send_replace(Status::from(&next));
        *current = next;
        Ok(result)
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
    use crate::fake::TestDir;
    use bot_application::modules::Module;

    #[tokio::test]
    async fn changes_survive_a_restart_and_damaged_files_are_kept() {
        let guild = GuildId::new(42);
        let dir = TestDir::new("ajustes");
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
        assert_eq!(reopened.auto_role, Some(RoleId::new(8)));
        assert_eq!(other, Settings::default());
        assert!(damaged.is_some_and(|text| text.contains("dañado")));
        assert_eq!(content, "{");
    }

    #[tokio::test]
    async fn the_store_tells_whether_it_can_save_and_whether_greetings_are_on() {
        let dir = TestDir::new("capacidad");
        assert!(Store::at(Some(&dir), GuildId::new(42)).unwrap().can_save());
        assert_eq!(
            Store::fixed(Settings::default()).status(),
            Status::default()
        );
        let greeting = Greeting {
            channel: ChannelId::new(200),
            text: "{personas}".into(),
            hour: 9,
            offset: -3,
            greeted: None,
        };
        let store = Store::fixed(Settings {
            birthdays: Some(greeting),
            ..Settings::default()
        });
        assert!(store.status().greets);
    }

    #[tokio::test]
    async fn the_status_only_reflects_saved_changes() {
        let dir = TestDir::new("estado");
        let store = Store::at(Some(&dir), GuildId::new(42)).unwrap();
        let other = store.clone();
        let pause = |settings: &mut Settings| settings.modules.set(Module::Roles, false);
        // Una carpeta con el nombre de la copia impide guardar.
        let blocker = dir.join("ajustes-42.tmp");
        fs::create_dir(&blocker).unwrap();
        assert!(store.change(pause).await.is_err());
        assert_eq!(other.status(), Status::default());
        fs::remove_dir(&blocker).unwrap();
        store.change(pause).await.unwrap();
        assert!(!other.status().modules.enabled(Module::Roles));
        let reopened = Store::at(Some(&dir), GuildId::new(42)).unwrap();
        assert_eq!(reopened.status(), other.status());
    }

    #[tokio::test]
    async fn a_failed_save_changes_nothing() {
        let store = Store::at(None, GuildId::new(42)).unwrap();
        assert!(!store.can_save());
        let result = store
            .change(|settings| settings.auto_role = Some(RoleId::new(7)))
            .await;
        assert!(result.is_err());
        assert_eq!(store.get().await, Settings::default());
    }

    #[tokio::test]
    async fn an_update_only_writes_when_there_is_something_new() {
        let dir = TestDir::new("condicional");
        let store = Store::at(Some(&dir), GuildId::new(42)).unwrap();
        let blocker = dir.join("ajustes-42.tmp");
        fs::create_dir(&blocker).unwrap();
        // Una consulta no necesita el disco.
        assert_eq!(store.update(|_| (None, 1)).await, Ok(1));
        let pause = |settings: &Settings| {
            let mut next = settings.clone();
            next.modules.set(Module::Roles, false);
            (Some(next), 2)
        };
        assert!(store.update(pause).await.is_err());
        assert_eq!(store.get().await, Settings::default());
        assert_eq!(store.status(), Status::default());
        fs::remove_dir(&blocker).unwrap();
        assert_eq!(store.update(pause).await, Ok(2));
        assert!(!store.status().modules.enabled(Module::Roles));
        let reopened = Store::at(Some(&dir), GuildId::new(42)).unwrap();
        assert_eq!(reopened.get().await, store.get().await);
        let nowhere = Store::fixed(Settings::default());
        assert_eq!(nowhere.update(|_| (None, 3)).await, Ok(3));
        assert_eq!(nowhere.update(pause).await, Err(UNSAVED));
    }
}
