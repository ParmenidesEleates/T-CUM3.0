// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::{
    fake::{BOSS, TestDir},
    vault::Birthday,
};
use bot_application::history::{Act, Filter, Kind, Reason, Rules};
use bot_application::support::{Actor, Request, Response};
use serenity::all::{InteractionId, RoleId, UserId};
use std::cell::Cell;

const GUILD: GuildId = GuildId::new(42);
const KEY: [u8; 32] = [7; 32];
const NOW: i64 = 1_800_000_000;
const ANA: UserId = UserId::new(300);
const DATE: Birthday = Birthday { day: 5, month: 3 };

fn key() -> Result<[u8; 32]> {
    Ok(KEY)
}

fn missing() -> Result<[u8; 32]> {
    Err("sin clave")
}

/// Los cinco almacenes recuperables con datos ficticios, y archivos que no se deben copiar.
async fn fill(dir: &Path) {
    let store = Store::at(Some(dir), GUILD).unwrap();
    store
        .change(|settings| settings.auto_role = Some(RoleId::new(7)))
        .await
        .unwrap();
    let vault = Vault::open(dir, GUILD, KEY).unwrap();
    vault.set(ANA, DATE).await.unwrap();
    let cases = CaseStore::open(dir, GUILD, KEY).unwrap();
    for (actor, id, request) in [
        (BOSS, 1, Request::Enable(true)),
        (Actor::Member(ANA), 10, Request::Open("ficticio".into())),
    ] {
        let id = InteractionId::new(id);
        let result = cases.handle(GUILD, actor, id, NOW, request).await;
        assert!(result.unwrap().is_ok());
    }
    let history = HistoryStore::open(dir, GUILD, KEY).unwrap();
    let edit = history.change(|h| {
        h.configure(Rules {
            enabled: true,
            ..Rules::default()
        })?;
        let act = Act {
            event: 20,
            kind: Kind::Kick,
            target: Some(300),
            author: 104,
            channel: 102,
            at: NOW,
        };
        h.reserve(act, Reason::Spam)
    });
    assert!(edit.await.unwrap().is_ok());
    let inbox = crate::appeals::Inbox::open(dir, GUILD, KEY).unwrap();
    let command = crate::fake::command(
        "denuncia",
        serde_json::json!([{"name":"crear","type":1,"options":[
            {"name":"persona","type":6,"value":"300"},
            {"name":"categoria","type":3,"value":"spam"}
        ]}]),
        serde_json::json!({"users":{"300":{"id":"300","username":"ana"}}}),
    );
    let receipt = crate::appeals::run(&command, &inbox, &history, false, NOW).await;
    assert!(receipt.contains("Denuncia 1 recibida"), "{receipt}");
    // No reactivar concesiones ni tareas de moderación desde copias antiguas.
    for name in [
        "ajustes-43.json",
        "ajustes-42.tmp",
        "accesos-42.bin",
        "sanciones-42.bin",
        "contencion-42.bin",
        "ingreso-42.bin",
        "comunidad-42.bin",
        "atencion-42.bin",
        "soporte-42.lugar",
        "discord_token",
    ] {
        fs::write(dir.join(name), "ajeno").unwrap();
    }
}

fn contents(dir: &Path) -> Vec<(OsString, Vec<u8>)> {
    let mut files: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap())
        .map(|entry| (entry.file_name(), fs::read(entry.path()).unwrap()))
        .collect();
    files.sort();
    files
}

fn entries(dir: &Path) -> Vec<OsString> {
    let mut names: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    names.sort();
    names
}

#[tokio::test]
async fn the_five_stores_survive_a_copy_and_a_restore() {
    let root = TestDir::new("copia");
    let [source, copy, restored] = ["origen", "copia", "nueva"].map(|name| root.join(name));
    fill(&source).await;
    let before = contents(&source);
    create(GUILD, &source, &copy, &key).unwrap();
    let saved = contents(&copy);
    assert!(verify(GUILD, &copy, &key).is_ok());
    restore(GUILD, &copy, &restored, &key).unwrap();
    assert_eq!(contents(&source), before);
    assert_eq!(contents(&copy), saved);
    assert_eq!(entries(&root), ["copia", "nueva", "origen"]);
    let mut expected = names(GUILD).map(OsString::from);
    expected.sort();
    assert_eq!(entries(&restored), expected);
    for name in names(GUILD) {
        let original = fs::read(source.join(&name)).unwrap();
        assert_eq!(fs::read(restored.join(&name)).unwrap(), original);
    }

    let inbox = crate::appeals::Inbox::open(&restored, GUILD, KEY).unwrap();
    let owner = crate::fake::command("denuncia", serde_json::json!([]), serde_json::json!({}))
        .user
        .id;
    assert_eq!(inbox.owned(owner, NOW).0.len(), 1);
    assert!(inbox.owned(ANA, NOW).0.is_empty());
    let history = HistoryStore::open(&restored, GUILD, KEY).unwrap();
    let kept = history.read(|h| h.search(Filter::default(), NOW).count());
    assert_eq!(kept.await, 1);
    let settings = Store::at(Some(&restored), GUILD).unwrap().get().await;
    assert_eq!(settings.auto_role, Some(RoleId::new(7)));
    let vault = Vault::open(&restored, GUILD, KEY).unwrap();
    assert_eq!(vault.get(ANA).await, Some(DATE));
    let cases = CaseStore::open(&restored, GUILD, KEY).unwrap();
    let request = Request::Read {
        id: InteractionId::new(10),
        page: None,
    };
    let read = cases
        .handle(GUILD, BOSS, InteractionId::new(11), NOW, request)
        .await;
    let Ok(Ok(Response::Read { note, .. })) = read else {
        panic!("Se esperaba el caso");
    };
    assert!(note.text.to_string() == "ficticio");
}

#[tokio::test]
async fn an_incomplete_or_altered_copy_is_never_restored() {
    let root = TestDir::new("alterada");
    let [source, copy, target] = ["origen", "copia", "nueva"].map(|name| root.join(name));
    fill(&source).await;
    create(GUILD, &source, &copy, &key).unwrap();
    let good = contents(&copy);
    let text = fs::read_to_string(copy.join(MANIFEST)).unwrap();
    let rejected = |label: &str| {
        let before = contents(&copy);
        assert!(verify(GUILD, &copy, &key).is_err(), "{label}");
        assert!(restore(GUILD, &copy, &target, &key).is_err(), "{label}");
        assert_eq!(contents(&copy), before, "{label}");
        assert_eq!(entries(&root), ["copia", "origen"], "{label}");
        for (name, data) in &good {
            fs::write(copy.join(name), data).unwrap();
        }
    };

    for (name, data) in &good {
        fs::remove_file(copy.join(name)).unwrap();
        rejected("ausente");
        fs::write(copy.join(name), &data[..data.len() - 1]).unwrap();
        rejected("truncado");
        fs::write(copy.join(name), []).unwrap();
        rejected("vacío");
    }
    // Sigue siendo un JSON válido, pero no son los bytes copiados.
    let mut settings = fs::read(copy.join("ajustes-42.json")).unwrap();
    settings.push(b'\n');
    fs::write(copy.join("ajustes-42.json"), settings).unwrap();
    rejected("modificado");
    fs::write(copy.join("ajeno"), "").unwrap();
    assert!(verify(GUILD, &copy, &key).is_err());
    fs::remove_file(copy.join("ajeno")).unwrap();
    fs::create_dir(copy.join("carpeta")).unwrap();
    assert!(verify(GUILD, &copy, &key).is_err());
    fs::remove_dir(copy.join("carpeta")).unwrap();

    let value: serde_json::Value = serde_json::from_str(&text).unwrap();
    let edit = |change: &dyn Fn(&mut serde_json::Value)| {
        let mut value = value.clone();
        change(&mut value);
        value.to_string()
    };
    for (label, manifest) in [
        ("versión", edit(&|v| v["version"] = 2.into())),
        ("servidor", edit(&|v| v["guild"] = "43".into())),
        ("campo", edit(&|v| v["otro"] = 1.into())),
        ("tamaño", edit(&|v| v["files"][0]["size"] = 1.into())),
        (
            "ruta",
            edit(&|v| v["files"][0]["name"] = "../origen/ajustes-42.json".into()),
        ),
        (
            "repetido",
            edit(&|v| {
                let first = v["files"][0].clone();
                v["files"].as_array_mut().unwrap().push(first);
            }),
        ),
        (
            "faltante",
            edit(&|v| {
                v["files"].as_array_mut().unwrap().pop();
            }),
        ),
        ("clave", text.replacen('{', "{\"version\": 1,", 1)),
    ] {
        fs::write(copy.join(MANIFEST), manifest).unwrap();
        rejected(label);
    }
    assert!(verify(GuildId::new(43), &copy, &key).is_err());
    assert!(verify(GUILD, &copy, &|| Ok([8; 32])).is_err());
    assert_eq!(verify(GUILD, &copy, &missing).err(), Some("sin clave"));
    assert!(verify(GUILD, &copy, &key).is_ok());
}

/// Un ID equivocado o una versión futura no son una copia dañada.
#[tokio::test]
async fn another_server_or_format_is_reported_without_the_key_or_writes() {
    const FOREIGN: &str = "La copia es de otro servidor.";
    const UNKNOWN: &str = "La copia usa una versión de formato desconocida.";
    let root = TestDir::new("diagnostico");
    let [source, copy, target] = ["origen", "copia", "nueva"].map(|name| root.join(name));
    fill(&source).await;
    create(GUILD, &source, &copy, &key).unwrap();
    let rejected = |guild: u64, expected: &'static str| {
        let guild = GuildId::new(guild);
        let unused = || -> Result<[u8; 32]> { panic!("No hace falta la clave") };
        let before = contents(&copy);
        assert_eq!(verify(guild, &copy, &unused).err(), Some(expected));
        assert_eq!(restore(guild, &copy, &target, &unused), Err(expected));
        assert_eq!(contents(&copy), before);
        assert_eq!(entries(&root), ["copia", "origen"]);
    };
    rejected(43, FOREIGN);

    let current = fs::read(copy.join(MANIFEST)).unwrap();
    let current: serde_json::Value = serde_json::from_slice(&current).unwrap();
    let mut future = current.clone();
    future["version"] = 2.into();
    future["nuevo"] = true.into();
    future["files"][0]["nuevo"] = true.into();
    fs::write(copy.join(MANIFEST), future.to_string()).unwrap();
    rejected(42, UNKNOWN);
    // Otra versión puede cambiar los demás campos y el conjunto de archivos.
    fs::write(copy.join(MANIFEST), r#"{"version":4294967296,"guild":42}"#).unwrap();
    fs::write(copy.join("nuevo-42.bin"), "").unwrap();
    rejected(42, UNKNOWN);
    fs::remove_file(copy.join("nuevo-42.bin")).unwrap();

    // La versión vigente sigue sin admitir campos ajenos.
    for at in ["", "/files/0"] {
        let mut strict = current.clone();
        strict.pointer_mut(at).unwrap()["nuevo"] = true.into();
        fs::write(copy.join(MANIFEST), strict.to_string()).unwrap();
        rejected(42, DAMAGED);
    }
}

/// Un manifiesto coherente no alcanza. El contenido también debe abrirse.
#[tokio::test]
async fn consistent_checksums_do_not_hide_unreadable_data() {
    let root = TestDir::new("ilegible");
    let [source, copy] = ["origen", "copia"].map(|name| root.join(name));
    fill(&source).await;
    create(GUILD, &source, &copy, &key).unwrap();
    for name in names(GUILD) {
        let good = fs::read(copy.join(&name)).unwrap();
        fs::write(copy.join(&name), "roto").unwrap();
        let manifest = Snapshot::read(&copy, GUILD).unwrap().manifest(GUILD);
        let manifest = serde_json::to_vec(&manifest).unwrap();
        fs::write(copy.join(MANIFEST), manifest).unwrap();
        assert!(verify(GUILD, &copy, &key).is_err(), "{name}");
        assert!(create(GUILD, &copy, &root.join("otra"), &key).is_err());
        fs::write(copy.join(&name), good).unwrap();
    }
    assert_eq!(entries(&root), ["copia", "origen"]);
}

#[tokio::test]
async fn the_target_must_be_new_and_outside_the_source() {
    let root = TestDir::new("destino");
    let source = root.join("origen");
    fill(&source).await;
    let copy = root.join("copia");
    create(GUILD, &source, &copy, &key).unwrap();
    fs::create_dir(root.join("vacia")).unwrap();
    fs::write(root.join("archivo"), "previo").unwrap();
    fs::create_dir(source.join("dentro")).unwrap();
    let before = entries(&source);
    for target in [
        source.clone(),
        source.join("nueva"),
        source.join("dentro").join("nueva"),
        root.join("vacia").join("..").join("origen").join("nueva"),
        root.join("vacia"),
        root.join("archivo"),
        root.join("sin").join("carpeta"),
        root.join("vacia").join(".."),
        PathBuf::new(),
    ] {
        assert!(create(GUILD, &source, &target, &key).is_err());
        assert!(restore(GUILD, &copy, &copy.join("nueva"), &key).is_err());
    }
    assert_eq!(entries(&source), before);
    assert_eq!(entries(&root), ["archivo", "copia", "origen", "vacia"]);
    assert_eq!(fs::read(root.join("archivo")).unwrap(), b"previo");
    assert!(entries(&root.join("vacia")).is_empty());
    assert!(verify(GUILD, &copy, &key).is_ok());
}

#[tokio::test]
async fn a_failure_after_writing_leaves_no_result() {
    let root = TestDir::new("interrumpida");
    let [source, copy, target] = ["origen", "copia", "nueva"].map(|name| root.join(name));
    fill(&source).await;
    // La clave deja de estar disponible después de validar el origen.
    let calls = Cell::new(0);
    let once = || {
        calls.set(calls.get() + 1);
        if calls.get() == 1 { key() } else { missing() }
    };
    assert_eq!(create(GUILD, &source, &copy, &once), missing().map(|_| ()));
    assert_eq!(entries(&root), ["origen"]);

    // Otro proceso guarda ajustes mientras se comprueba la copia.
    let calls = Cell::new(0);
    let writer = || {
        calls.set(calls.get() + 1);
        if calls.get() == 2 {
            fs::write(source.join("ajustes-42.json"), "{}").unwrap();
        }
        key()
    };
    assert_eq!(create(GUILD, &source, &copy, &writer), Err(CHANGED));
    assert_eq!(entries(&root), ["origen"]);

    create(GUILD, &source, &copy, &key).unwrap();
    calls.set(0);
    let once = || {
        calls.set(calls.get() + 1);
        if calls.get() == 1 { key() } else { missing() }
    };
    assert!(restore(GUILD, &copy, &target, &once).is_err());
    assert_eq!(entries(&root), ["copia", "origen"]);

    // Lo que dejó un proceso cortado no se reutiliza, no se borra y no pasa por una copia.
    let partial = root.join("nueva.parcial");
    fs::create_dir(&partial).unwrap();
    fs::copy(
        copy.join("ajustes-42.json"),
        partial.join("ajustes-42.json"),
    )
    .unwrap();
    assert!(verify(GUILD, &partial, &key).is_err());
    assert!(restore(GUILD, &partial, &root.join("otra"), &key).is_err());
    assert!(restore(GUILD, &copy, &target, &key).is_err());
    assert_eq!(entries(&partial), ["ajustes-42.json"]);
    assert_eq!(entries(&root), ["copia", "nueva.parcial", "origen"]);
}

#[tokio::test]
async fn the_key_is_only_requested_for_encrypted_files() {
    let root = TestDir::new("solo-ajustes");
    let [source, copy, target] = ["origen", "copia", "nueva"].map(|name| root.join(name));
    fs::create_dir(&source).unwrap();
    fs::write(source.join("ajustes-43.json"), "{}").unwrap();
    assert!(create(GUILD, &source, &copy, &missing).is_err());
    fs::write(source.join("ajustes-42.json"), "{}").unwrap();
    create(GUILD, &source, &copy, &missing).unwrap();
    restore(GUILD, &copy, &target, &missing).unwrap();
    assert_eq!(fs::read(target.join("ajustes-42.json")).unwrap(), b"{}");
    // Una carpeta con el nombre de los datos no es una ausencia.
    fs::create_dir(source.join("cumples-42.bin")).unwrap();
    assert!(create(GUILD, &source, &root.join("otra"), &key).is_err());
}

#[cfg(unix)]
#[test]
fn links_are_not_followed() {
    use std::os::unix::fs::symlink;
    let root = TestDir::new("enlaces");
    let [source, copy] = ["origen", "copia"].map(|name| root.join(name));
    fs::create_dir(&source).unwrap();
    fs::write(root.join("real"), "{}").unwrap();
    symlink(root.join("real"), source.join("ajustes-42.json")).unwrap();
    assert!(create(GUILD, &source, &copy, &key).is_err());
    fs::remove_file(source.join("ajustes-42.json")).unwrap();
    fs::write(source.join("ajustes-42.json"), "{}").unwrap();
    symlink(&source, root.join("alias")).unwrap();
    let hidden = root.join("alias").join("nueva");
    assert!(create(GUILD, &source, &hidden, &key).is_err());
    create(GUILD, &source, &copy, &key).unwrap();
    fs::remove_file(copy.join("ajustes-42.json")).unwrap();
    symlink(root.join("real"), copy.join("ajustes-42.json")).unwrap();
    assert!(verify(GUILD, &copy, &key).is_err());
}

#[test]
fn only_canonical_ids_are_accepted() {
    for id in ["1", "42", "18446744073709551615"] {
        assert_eq!(parse_guild(OsStr::new(id)).unwrap().to_string(), id);
    }
    for id in [
        "",
        "0",
        "042",
        "+42",
        "-1",
        " 42",
        "abc",
        "18446744073709551616",
    ] {
        assert!(parse_guild(OsStr::new(id)).is_none(), "{id}");
    }
}
