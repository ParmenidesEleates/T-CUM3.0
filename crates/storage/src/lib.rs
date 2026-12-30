// SPDX-License-Identifier: AGPL-3.0-only
//! Archivos locales de una instancia. La carpeta es privada y tiene un único
//! escritor. El adaptador decide el formato, la ruta y la protección del contenido.
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

/// Límite por archivo, tanto al guardar como al abrir.
pub const MAX_BYTES: usize = 64 * 1024 * 1024;

fn check_size(size: u64) -> io::Result<()> {
    if size > MAX_BYTES as u64 {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    Ok(())
}

/// Un archivo ausente es distinto de uno ilegible. No seguir enlaces finales.
fn regular(path: &Path) -> io::Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => Ok(Some(meta)),
        Ok(_) => Err(io::ErrorKind::InvalidInput.into()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

pub fn read_optional(path: &Path) -> io::Result<Option<Vec<u8>>> {
    let Some(meta) = regular(path)? else {
        return Ok(None);
    };
    check_size(meta.len())?;
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    check_size(bytes.len() as u64)?;
    Ok(Some(bytes))
}

/// Nunca truncar una copia anterior. Un archivo temporal de un proceso
/// interrumpido puede ser la única copia recuperable de un cambio.
fn temporary(path: &Path) -> io::Result<(PathBuf, File)> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut candidate = path.with_extension("tmp");
    for i in 1..=32 {
        if candidate != path {
            match options.open(&candidate) {
                Ok(file) => return Ok((candidate, file)),
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                    regular(&candidate)?;
                }
                Err(err) => return Err(err),
            }
        }
        candidate = path.with_extension(format!("tmp.{i}"));
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// Publica por cambio de nombre en la misma carpeta. Un error indica que
/// el llamador debe conservar el estado anterior en memoria.
pub fn replace(path: &Path, data: &[u8]) -> io::Result<()> {
    check_size(data.len() as u64)?;
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    fs::create_dir_all(parent)?;
    regular(path)?;
    let (copy, mut file) = temporary(path)?;
    let written = file.write_all(data).and_then(|()| file.sync_all());
    drop(file);
    if let Err(err) = written.and_then(|()| fs::rename(&copy, path)) {
        let _ = fs::remove_file(&copy);
        return Err(err);
    }
    // Una vez publicado, informar un fallo como si se hubiera revertido
    // desincronizaría la memoria del proceso y el archivo visible.
    #[cfg(unix)]
    if File::open(parent).and_then(|dir| dir.sync_all()).is_err() {
        eprintln!("Cambio publicado. No se pudo confirmar la sincronización de la carpeta.");
    }
    Ok(())
}
