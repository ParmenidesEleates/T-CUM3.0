// SPDX-License-Identifier: AGPL-3.0-only
//! Copia y recuperación con el ejecutable real y datos ficticios.
use std::{
    ffi::OsStr,
    fs,
    path::Path,
    process::{Command, Output},
};

use ring::{
    aead::{Aad, CHACHA20_POLY1305, LessSafeKey, Nonce, UnboundKey},
    hkdf::{HKDF_SHA256, Salt},
};

mod common;
#[cfg(windows)]
#[path = "recovery/windows.rs"]
mod windows;
use common::TestDir;

const KEY: [u8; 32] = [7; 32];
const SETTINGS: &str = r#"{"welcome":{"channel":"7","text":"texto-privado"}}"#;
const FILES: [&str; 3] = ["ajustes-42.json", "cumples-42.bin", "soporte-42.bin"];

fn seal(key: UnboundKey, context: &str, text: &str) -> Vec<u8> {
    let nonce = [9; 12];
    let mut content = text.as_bytes().to_vec();
    LessSafeKey::new(key)
        .seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce),
            Aad::from(context),
            &mut content,
        )
        .unwrap();
    [&[1], &nonce[..], &content].concat()
}

fn fill(dir: &Path) {
    fs::create_dir(dir).unwrap();
    let birthdays = seal(
        UnboundKey::new(&CHACHA20_POLY1305, &KEY).unwrap(),
        "T-CUM3.0 cumples 1 42",
        r#"[["300",{"day":5,"month":3}]]"#,
    );
    let secret = Salt::new(HKDF_SHA256, b"T-CUM3.0").extract(&KEY);
    let support = seal(
        UnboundKey::from(secret.expand(&[b"soporte"], &CHACHA20_POLY1305).unwrap()),
        "T-CUM3.0 soporte 1 42",
        r#"{"enabled":true,"cases":[{"owner":"300","closed":false,"notes":[{"id":"10","at":1800000000,"staff":false,"text":"texto-privado"}]}]}"#,
    );
    for (name, data) in FILES.iter().zip([SETTINGS.into(), birthdays, support]) {
        fs::write(dir.join(name), data).unwrap();
    }
    fs::write(dir.join("discord_token"), "token-ajeno").unwrap();
}

/// Sin token ni servidor configurado. Las demás variables no deben influir.
fn backup(key: Option<&str>, args: &[&OsStr]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_bot-discord"));
    command
        .env_clear()
        .env("DISCORD_PUBLIC_KEY", "clave-heredada")
        .env("BOT_DATA_DIR", "carpeta-heredada")
        .arg("backup")
        .args(args);
    if let Some(key) = key {
        command.env("BOT_DATA_KEY", key);
    }
    let output = command.output().unwrap();
    let text = String::from_utf8([&output.stdout[..], &output.stderr].concat()).unwrap();
    for private in ["texto-privado", "tcum-", "heredada", "token-ajeno"] {
        assert!(!text.contains(private), "{private}");
    }
    assert!(key.is_none_or(|key| !text.contains(key)));
    assert_eq!(output.stderr.is_empty(), output.status.success());
    output
}

fn entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn a_copy_is_created_verified_and_restored_without_a_token() {
    let root = TestDir::new("respaldo");
    let [source, copy, restored] =
        ["origen con espacios", "copia ñ", "nueva"].map(|name| root.join(name));
    fill(&source);
    let id = OsStr::new("42");
    let key = "07".repeat(32);
    let key = Some(key.as_str());
    let create = ["create".as_ref(), id, source.as_os_str(), copy.as_os_str()];
    let verify = ["verify".as_ref(), id, copy.as_os_str()];
    let restore = [
        "restore".as_ref(),
        id,
        copy.as_os_str(),
        restored.as_os_str(),
    ];

    for bad in [None, Some("valor-ficticio"), Some(&*"08".repeat(32))] {
        assert_eq!(backup(bad, &create).status.code(), Some(1));
    }
    assert_eq!(entries(&root), ["origen con espacios"]);

    for args in [&create[..], &verify, &restore] {
        let output = backup(key, args);
        assert!(output.status.success());
        assert!(String::from_utf8_lossy(&output.stdout).contains("copia antigua"));
    }
    assert_eq!(entries(&restored), FILES);
    for name in FILES {
        let original = fs::read(source.join(name)).unwrap();
        assert_eq!(fs::read(copy.join(name)).unwrap(), original);
        assert_eq!(fs::read(restored.join(name)).unwrap(), original);
    }
    // Nada se sobrescribe.
    assert_eq!(backup(key, &create).status.code(), Some(1));
    assert_eq!(backup(key, &restore).status.code(), Some(1));

    // Una copia incompleta no llega a un destino.
    fs::remove_file(copy.join(FILES[2])).unwrap();
    let other = root.join("otra");
    let restore = ["restore".as_ref(), id, copy.as_os_str(), other.as_os_str()];
    assert_eq!(backup(key, &verify).status.code(), Some(1));
    assert_eq!(backup(key, &restore).status.code(), Some(1));
    assert!(!other.exists());

    let inside = source.join("copia");
    let create = [
        "create".as_ref(),
        id,
        source.as_os_str(),
        inside.as_os_str(),
    ];
    assert_eq!(backup(key, &create).status.code(), Some(1));
    assert_eq!(entries(&source).len(), FILES.len() + 1);
}

#[test]
fn incorrect_arguments_show_the_usage_and_write_nothing() {
    let root = TestDir::new("respaldo-uso");
    let [source, copy] = ["origen", "copia"].map(|name| root.join(name));
    fill(&source);
    let (source, copy) = (source.to_str().unwrap(), copy.to_str().unwrap());
    for args in [
        &[][..],
        &["create"],
        &["create", "42", source],
        &["create", "42", source, copy, "otro"],
        &["create", "042", source, copy],
        &["create", "0", source, copy],
        &["verify", "42"],
        &["verify", "42", source, copy],
        &["restore", "42", source],
        &["otro", "42", source, copy],
    ] {
        let args: Vec<_> = args.iter().map(|arg| OsStr::new(*arg)).collect();
        let output = backup(None, &args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(String::from_utf8_lossy(&output.stderr).contains("backup create"));
    }
    assert_eq!(entries(&root), ["origen"]);
}
