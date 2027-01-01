// SPDX-License-Identifier: AGPL-3.0-only
//! Ajustes del servidor. Contienen canales, roles y textos. Nunca datos de personas.
use std::{
    env, io,
    path::{Path, PathBuf},
    sync::Arc,
};

use bot_application::modules::Modules;
use bot_storage::{read_optional, replace};
use serde::{Deserialize, Deserializer, Serialize};
use serenity::all::{ChannelId, GuildId, RoleId};
use tokio::sync::{Mutex, watch};

use crate::{
    antispam::policy::Policy,
    automod::{self, native::Saved},
    notices,
};

#[cfg(test)]
mod tests;

const DAMAGED: &str = "El archivo de ajustes está dañado. Corregilo o movelo a otra carpeta.";
const VERSIONED: &str =
    "Los ajustes guardados usan un formato que esta versión no conoce. No los modifiqué.";
const FOREIGN: &str = "Los ajustes guardados son de otra comunidad. No los modifiqué.";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Notice {
    pub channel: ChannelId,
    pub text: String,
    /// Dirección de la imagen que acompaña al mensaje. La muestra Discord.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// Agrega un botón que abre el directorio en privado.
    #[serde(default, skip_serializing_if = "is_default")]
    pub guide: bool,
    /// El texto usa `{cantidad}`. Uno guardado antes de la 0.13.0 la muestra tal cual.
    #[serde(default, skip_serializing_if = "is_default")]
    pub counts: bool,
}

impl Notice {
    pub fn new(channel: ChannelId, text: String) -> Self {
        Self {
            channel,
            text: String::new(),
            image: None,
            guide: false,
            counts: false,
        }
        .with_text(text)
    }

    /// Cambia el texto y conserva lo demás.
    pub fn with_text(self, text: String) -> Self {
        let counts = text.contains(notices::COUNT);
        Self {
            text,
            counts,
            ..self
        }
    }

    /// Lo que solo existe desde el formato 3.
    fn is_extended(&self) -> bool {
        self.image.is_some() || self.guide || self.counts
    }

    fn is_valid(&self) -> bool {
        let image = self.image.as_deref();
        image.is_none_or(|url| notices::web_address(url).is_ok_and(|same| same == url))
            && (!self.counts || self.text.contains(notices::COUNT))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Greeting {
    pub channel: ChannelId,
    pub text: String,
    pub hour: u8,
    /// Horas de diferencia con UTC.
    pub offset: i8,
    /// Último día con saludo, para no repetirlo.
    pub greeted: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    pub modules: Modules,
    pub reminders: Arc<crate::agenda::Agenda>,
    pub welcome: Option<Notice>,
    pub farewell: Option<Notice>,
    pub auto_role: Option<RoleId>,
    pub birthdays: Option<Greeting>,
    /// Límites y exclusiones del antispam. La vigilancia no se guarda.
    pub antispam: Arc<Policy>,
    /// Reglas nativas que creó el bot, como las dejó.
    pub automod: Arc<Vec<Saved>>,
}

/// Imagen, botón o cantidad en la bienvenida o la despedida.
const VERSION: u64 = 3;
/// Límites del antispam o reglas nativas.
const EXTENDED: u64 = 2;
/// Cada archivo usa el formato más bajo que alcance, para que una versión anterior pueda leerlo.
const FIRST: u64 = 1;

/// Se lee antes que el resto, para distinguir un formato posterior de un archivo dañado.
#[derive(Deserialize)]
struct Header {
    #[serde(default, deserialize_with = "present")]
    version: Option<u64>,
}

/// Contenido del archivo. Hasta la versión 0.5.0 no tenía `version` ni `guild`.
/// Un campo desconocido se rechaza, porque el próximo guardado lo borraría.
#[derive(Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Document {
    #[serde(deserialize_with = "present")]
    version: Option<u64>,
    #[serde(deserialize_with = "present")]
    guild: Option<GuildId>,
    #[serde(with = "crate::admin::codec")]
    disabled_modules: Modules,
    #[serde(with = "crate::agenda")]
    reminders: Arc<crate::agenda::Agenda>,
    welcome: Option<Notice>,
    farewell: Option<Notice>,
    auto_role: Option<RoleId>,
    birthdays: Option<Greeting>,
    #[serde(skip_serializing_if = "is_default")]
    antispam: Policy,
    #[serde(skip_serializing_if = "is_default")]
    automod: Vec<Saved>,
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

impl Document {
    fn notices(&self) -> impl Iterator<Item = &Notice> {
        self.welcome.iter().chain(&self.farewell)
    }

    /// El formato más bajo que admite este contenido.
    fn needed(&self) -> u64 {
        if self.notices().any(Notice::is_extended) {
            VERSION
        } else if !(is_default(&self.antispam) && is_default(&self.automod)) {
            EXTENDED
        } else {
            FIRST
        }
    }

    fn is_valid(&self) -> bool {
        let farewell = self.farewell.as_ref();
        self.antispam.is_valid()
            && automod::are_valid(&self.automod)
            && self.notices().all(Notice::is_valid)
            // Quien se fue no puede abrir el directorio.
            && farewell.is_none_or(|notice| !notice.guide && notice.image.is_none())
    }
}

/// Un `null` explícito no equivale a un campo ausente.
fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    input: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(input).map(Some)
}

fn decode(data: &[u8], guild: GuildId) -> Result<Settings, &'static str> {
    // Serde también acepta una lista en lugar de un objeto.
    if !data.trim_ascii_start().starts_with(b"{") {
        return Err(DAMAGED);
    }
    let header: Header = serde_json::from_slice(data).map_err(|_| DAMAGED)?;
    if header
        .version
        .is_some_and(|version| !(FIRST..=VERSION).contains(&version))
    {
        return Err(VERSIONED);
    }
    let document: Document = serde_json::from_slice(data).map_err(|_| DAMAGED)?;
    match (document.version, document.guild) {
        // En el formato anterior, el nombre del archivo es la única referencia.
        (None, None) => {}
        (Some(_), Some(owner)) if owner == guild => {}
        (Some(_), Some(_)) => return Err(FOREIGN),
        _ => return Err(DAMAGED),
    }
    let needed = document.needed();
    if needed > FIRST && (document.version.unwrap_or(FIRST) < needed || !document.is_valid()) {
        return Err(DAMAGED);
    }
    Ok(Settings {
        modules: document.disabled_modules,
        reminders: document.reminders,
        welcome: document.welcome,
        farewell: document.farewell,
        auto_role: document.auto_role,
        birthdays: document.birthdays,
        antispam: Arc::new(document.antispam),
        automod: Arc::new(document.automod),
    })
}

fn encode(settings: &Settings, guild: GuildId) -> serde_json::Result<Vec<u8>> {
    // Sin `..`, para que un ajuste nuevo no pueda quedar fuera del archivo.
    let Settings {
        modules,
        reminders,
        welcome,
        farewell,
        auto_role,
        birthdays,
        antispam,
        automod,
    } = settings.clone();
    let mut document = Document {
        version: Some(FIRST),
        guild: Some(guild),
        disabled_modules: modules,
        reminders,
        welcome,
        farewell,
        auto_role,
        birthdays,
        antispam: Arc::unwrap_or_clone(antispam),
        automod: Arc::unwrap_or_clone(automod),
    };
    document.version = Some(document.needed());
    serde_json::to_vec_pretty(&document)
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
    /// Archivo y comunidad a la que pertenece.
    file: Option<(PathBuf, GuildId)>,
    current: Arc<Mutex<Settings>>,
    /// Copia del último estado guardado. El disco nunca la retiene.
    status: Arc<watch::Sender<Status>>,
    /// Lo mismo para el antispam, que lo consulta en cada mensaje.
    policy: Arc<watch::Sender<Arc<Policy>>>,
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
        let file = directory.map(|dir| (dir.join(format!("ajustes-{guild}.json")), guild));
        let current = match file.as_ref().map(|(path, _)| read_optional(path)) {
            None | Some(Ok(None)) => Settings::default(),
            Some(Err(_)) => return Err("No se pudieron leer los ajustes guardados."),
            // No reemplazar un archivo dañado. Puede recuperarse a mano.
            Some(Ok(Some(data))) => decode(&data, guild)?,
        };
        Ok(Self::new(file, current))
    }

    fn new(file: Option<(PathBuf, GuildId)>, settings: Settings) -> Self {
        Self {
            file,
            status: Arc::new(watch::Sender::new(Status::from(&settings))),
            policy: Arc::new(watch::Sender::new(settings.antispam.clone())),
            current: Arc::new(Mutex::new(settings)),
        }
    }

    #[cfg(test)]
    pub fn fixed(settings: Settings) -> Self {
        Self::new(None, settings)
    }

    /// Hay una carpeta configurada. No comprueba que se pueda escribir en ella.
    pub fn can_save(&self) -> bool {
        self.file.is_some()
    }

    /// Último estado guardado, sin esperar a un cambio en curso.
    pub fn status(&self) -> Status {
        *self.status.borrow()
    }

    /// Último antispam guardado. Es el mismo puntero mientras no cambie.
    pub fn policy(&self) -> Arc<Policy> {
        self.policy.borrow().clone()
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
        let (path, guild) = self.file.as_ref().ok_or(UNSAVED)?;
        encode(&next, *guild)
            .map_err(io::Error::from)
            .and_then(|data| replace(path, &data))
            .map_err(|_| "No pude guardar los ajustes en el equipo del bot.")?;
        // Se publica con los ajustes todavía retenidos, para conservar el orden de los cambios.
        self.status.send_replace(Status::from(&next));
        self.policy.send_replace(next.antispam.clone());
        *current = next;
        Ok(result)
    }
}
