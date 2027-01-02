// SPDX-License-Identifier: AGPL-3.0-only
//! Copias de los datos de un servidor, sin conexión ni token.
//! Los mensajes son fijos. No incluyen rutas, contenido ni errores de bibliotecas.
use std::{
    ffi::{OsStr, OsString},
    fs,
    io::{self, Write},
    num::NonZeroU64,
    path::{Path, PathBuf},
    process::ExitCode,
};

use bot_storage::{read_optional, replace};
use ring::digest::{SHA256, digest};
use serde::{Deserialize, Serialize};
use serenity::all::GuildId;

use crate::{cases::CaseStore, config, history_store::HistoryStore, settings::Store, vault::Vault};

#[cfg(test)]
mod tests;

const VERSION: u32 = 1;
const MANIFEST: &str = "manifiesto.json";

const USAGE: &str = "Uso: bot-discord backup create <guild> <origen> <destino-nuevo>
     bot-discord backup verify <guild> <copia>
     bot-discord backup restore <guild> <copia> <destino-nuevo>
El ID del servidor es decimal, positivo y sin ceros iniciales.";
const STALE: &str = "Una copia antigua puede contener avisos o datos que después se borraron. Revisalo antes de usarla. La copia no incluye tareas de moderación. También excluye la contención, la verificación, los paneles de `/roles`, el directorio, las invitaciones, las ausencias, los formularios y las preguntas frecuentes. En soporte, volvé a elegir los roles de cada área y quién tiene cada caso. Revisá los baneos temporales, las restricciones de canales y los roles temporales antes de migrar.";
const DAMAGED: &str = "La copia está incompleta, dañada o tiene archivos de más.";
const CHANGED: &str = "Los datos cambiaron durante la operación. Detené el bot y probá de nuevo.";
const UNWRITTEN: &str = "No se pudo escribir en el destino. La operación no se completó.";

type Result<T> = std::result::Result<T, &'static str>;
type Key<'a> = &'a dyn Fn() -> Result<[u8; 32]>;

/// Inventario de la copia. Detecta corrupción accidental, no autentica al autor.
#[derive(PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u32,
    guild: String,
    files: Vec<Entry>,
}

/// Lo único que se lee de un formato desconocido. Admite campos de versiones futuras.
#[derive(Deserialize)]
struct Header {
    version: u64,
}

#[derive(PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    name: String,
    size: u64,
    sha256: String,
}

/// Contenido exacto de los archivos presentes, en el orden de `names`.
// No implementar Debug. Contiene datos personales.
#[derive(PartialEq, Eq)]
struct Snapshot(Vec<(String, Vec<u8>)>);

fn names(guild: GuildId) -> [String; 5] {
    [
        format!("ajustes-{guild}.json"),
        format!("cumples-{guild}.bin"),
        format!("soporte-{guild}.bin"),
        format!("historial-{guild}.bin"),
        format!("revisiones-{guild}.bin"),
    ]
}

impl Snapshot {
    fn read(directory: &Path, guild: GuildId) -> Result<Self> {
        let mut files = Vec::new();
        for name in names(guild) {
            let data = read_optional(&directory.join(&name))
                .map_err(|_| "No se pudo leer un archivo de datos, o no es un archivo común.")?;
            files.extend(data.map(|data| (name, data)));
        }
        Ok(Self(files))
    }

    fn manifest(&self, guild: GuildId) -> Manifest {
        let entry = |(name, data): &(String, Vec<u8>)| Entry {
            name: name.clone(),
            size: data.len() as u64,
            sha256: digest(&SHA256, data)
                .as_ref()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect(),
        };
        Manifest {
            version: VERSION,
            guild: guild.to_string(),
            files: self.0.iter().map(entry).collect(),
        }
    }

    /// Abre los archivos con los lectores del bot y confirma que sean estos mismos bytes.
    fn check(&self, directory: &Path, guild: GuildId, key: Key) -> Result<()> {
        let [_, birthdays, support, history, reviews] = names(guild);
        let has = |name: &String| self.0.iter().any(|(file, _)| file == name);
        Store::at(Some(directory), guild)?;
        if has(&birthdays) || has(&support) || has(&history) || has(&reviews) {
            let key = key()?;
            if has(&birthdays) {
                Vault::open(directory, guild, key)?;
            }
            if has(&support) {
                CaseStore::open(directory, guild, key)?;
            }
            if has(&history) {
                HistoryStore::open(directory, guild, key)?;
            }
            if has(&reviews) {
                crate::appeals::Inbox::open(directory, guild, key)?;
            }
        }
        if Self::read(directory, guild)? != *self {
            return Err(CHANGED);
        }
        Ok(())
    }

    fn write(&self, directory: &Path) -> Result<()> {
        for (name, data) in &self.0 {
            replace(&directory.join(name), data).map_err(|_| UNWRITTEN)?;
        }
        Ok(())
    }
}

/// Carpeta exclusiva junto al destino. El nombre definitivo solo aparece con todo verificado.
struct Staging {
    path: PathBuf,
    target: PathBuf,
    guild: GuildId,
    published: bool,
}

impl Staging {
    /// El destino debe ser nuevo, estar fuera de `source` y tener una carpeta superior existente.
    fn new(source: &Path, target: &Path, guild: GuildId) -> Result<Self> {
        const PARENT: &str = "La carpeta que contiene al destino debe existir.";
        let source =
            fs::canonicalize(source).map_err(|_| "No se pudo abrir la carpeta de origen.")?;
        let name = target.file_name().ok_or("El destino no es válido.")?;
        let parent = match target.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent,
            _ => Path::new("."),
        };
        // Con las rutas resueltas, un enlace o `..` no puede ocultar que apunta al origen.
        if fs::canonicalize(parent)
            .map_err(|_| PARENT)?
            .starts_with(&source)
        {
            return Err("El destino debe estar fuera de la carpeta de origen.");
        }
        let target = parent.join(name);
        vacant(&target)?;
        let mut partial = name.to_owned();
        partial.push(".parcial");
        let path = parent.join(partial);
        let builder = fs::DirBuilder::new();
        #[cfg(unix)]
        let builder = {
            use std::os::unix::fs::DirBuilderExt;
            let mut builder = builder;
            builder.mode(0o700);
            builder
        };
        builder.create(&path).map_err(|error| match error.kind() {
            io::ErrorKind::AlreadyExists => {
                "Quedó una carpeta .parcial de un intento anterior. Revisala o elegí otro destino."
            }
            _ => UNWRITTEN,
        })?;
        Ok(Self {
            path,
            target,
            guild,
            published: false,
        })
    }

    fn publish(mut self) -> Result<()> {
        vacant(&self.target)?;
        fs::rename(&self.path, &self.target).map_err(|_| UNWRITTEN)?;
        self.published = true;
        #[cfg(unix)]
        if let Some(parent) = self.target.parent()
            && fs::File::open(parent)
                .and_then(|dir| dir.sync_all())
                .is_err()
        {
            eprintln!("Resultado publicado. No se pudo confirmar la sincronización de la carpeta.");
        }
        Ok(())
    }
}

impl Drop for Staging {
    /// Borra solo lo que se creó acá. Una carpeta con algo ajeno se conserva.
    fn drop(&mut self) {
        if self.published {
            return;
        }
        let _ = fs::remove_file(self.path.join(MANIFEST));
        for name in names(self.guild) {
            let _ = fs::remove_file(self.path.join(name));
        }
        let _ = fs::remove_dir(&self.path);
    }
}

fn vacant(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err("No se pudo comprobar el destino."),
        Ok(_) => Err("El destino ya existe. Elegí una carpeta nueva."),
    }
}

fn create(guild: GuildId, source: &Path, target: &Path, key: Key) -> Result<()> {
    let snapshot = Snapshot::read(source, guild)?;
    if snapshot.0.is_empty() {
        return Err("El origen no tiene datos de ese servidor.");
    }
    snapshot.check(source, guild, key)?;
    let staging = Staging::new(source, target, guild)?;
    snapshot.write(&staging.path)?;
    snapshot.check(&staging.path, guild, key)?;
    if Snapshot::read(source, guild)? != snapshot {
        return Err(CHANGED);
    }
    // El manifiesto va último. Sin él, una copia interrumpida no pasa la verificación.
    let manifest = serde_json::to_vec_pretty(&snapshot.manifest(guild)).map_err(|_| UNWRITTEN)?;
    replace(&staging.path.join(MANIFEST), &manifest).map_err(|_| UNWRITTEN)?;
    if verify(guild, &staging.path, key)? != snapshot {
        return Err(DAMAGED);
    }
    staging.publish()
}

/// Solo lee. El manifiesto nunca aporta rutas, se compara con el que corresponde a la carpeta.
fn verify(guild: GuildId, copy: &Path, key: Key) -> Result<Snapshot> {
    let listing = fs::read_dir(copy).map_err(|_| "No se pudo abrir la copia.")?;
    let manifest = read_optional(&copy.join(MANIFEST))
        .ok()
        .flatten()
        .ok_or(DAMAGED)?;
    // Antes del esquema estricto y de los nombres, que dependen de la versión y del servidor.
    let header: Header = serde_json::from_slice(&manifest).map_err(|_| DAMAGED)?;
    if header.version != u64::from(VERSION) {
        return Err("La copia usa una versión de formato desconocida.");
    }
    let manifest: Manifest = serde_json::from_slice(&manifest).map_err(|_| DAMAGED)?;
    if manifest.guild != guild.to_string() {
        return Err("La copia es de otro servidor.");
    }
    let known = names(guild);
    for entry in listing {
        let name = entry.map_err(|_| DAMAGED)?.file_name();
        if name != MANIFEST && !known.iter().any(|known| name == known.as_str()) {
            return Err(DAMAGED);
        }
    }
    let snapshot = Snapshot::read(copy, guild)?;
    if snapshot.0.is_empty() || snapshot.manifest(guild) != manifest {
        return Err(DAMAGED);
    }
    snapshot.check(copy, guild, key)?;
    Ok(snapshot)
}

fn restore(guild: GuildId, copy: &Path, target: &Path, key: Key) -> Result<()> {
    let snapshot = verify(guild, copy, key)?;
    let staging = Staging::new(copy, target, guild)?;
    snapshot.write(&staging.path)?;
    snapshot.check(&staging.path, guild, key)?;
    staging.publish()
}

fn parse_guild(text: &OsStr) -> Option<GuildId> {
    let text = text.to_str()?;
    let id: NonZeroU64 = text.parse().ok()?;
    (id.to_string() == text).then(|| id.into())
}

/// Argumentos posteriores a `backup`. Las rutas pueden no ser Unicode.
pub fn run(args: &[OsString]) -> ExitCode {
    let key: Key = &config::data_key;
    let command = args.split_first().and_then(|(action, rest)| {
        let (guild, paths) = rest.split_first()?;
        Some((action.to_str()?, parse_guild(guild)?, paths))
    });
    let result = match command {
        Some(("create", guild, [source, target])) => {
            create(guild, source.as_ref(), target.as_ref(), key)
                .map(|()| "Copia creada y verificada. Los ajustes quedan sin cifrar.")
        }
        Some(("verify", guild, [copy])) => {
            verify(guild, copy.as_ref(), key).map(|_| "Copia verificada.")
        }
        Some(("restore", guild, [copy, target])) => {
            restore(guild, copy.as_ref(), target.as_ref(), key)
                .map(|()| "Datos recuperados en la carpeta nueva. No se activó nada.")
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(done) => {
            // El resultado ya está en el disco, aunque no se pueda informar.
            let _ = writeln!(io::stdout(), "{done}\n{STALE}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
