// SPDX-License-Identifier: AGPL-3.0-only
//! El lanzador y el binario se copian juntos. El ejecutable instalado queda fuera de la prueba.
use super::{FILES, TestDir, entries, fill};
use std::{fs, path::Path, process::Command};

#[test]
fn powershell_recovers_a_legacy_server_with_both_encrypted_files() {
    let root = TestDir::new("respaldo-windows");
    let script = root.join("tools/respaldo.ps1");
    let bin = root.join("target/release/bot-discord.exe");
    fs::create_dir_all(script.parent().unwrap()).unwrap();
    fs::create_dir_all(bin.parent().unwrap()).unwrap();
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/respaldo.ps1"),
        &script,
    )
    .unwrap();
    fs::copy(env!("CARGO_BIN_EXE_bot-discord"), bin).unwrap();
    let source = root.join("datos de prueba");
    let copy = root.join("copia verificada");
    let restored = root.join("recuperación separada");
    fill(&source);
    let key = root.join("clave ficticia.xml");
    let powershell = || {
        let mut command = Command::new("powershell.exe");
        command
            .current_dir(&*root)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
            ])
            .env_remove("DISCORD_TOKEN")
            .env_remove("CREDENTIALS_DIRECTORY")
            .env("BOT_DATA_KEY", "08".repeat(32));
        command
    };
    let fixture = powershell()
        .env("TEST_KEY_PATH", &key)
        .args([
            "-Command",
            r#"$ErrorActionPreference = 'Stop'
            $secret = ConvertTo-SecureString ('07' * 32) -AsPlainText -Force
            [PSCredential]::new('datos', $secret) | Export-Clixml -LiteralPath $env:TEST_KEY_PATH"#,
        ])
        .output()
        .unwrap();
    assert!(fixture.status.success());
    let run = |action: &str, from: &Path, to: Option<&Path>, with_key: bool| {
        let mut command = powershell();
        command
            .arg("-File")
            .arg(&script)
            .args([action, "-Servidor", "42", "-Origen"])
            .arg(from);
        if let Some(to) = to {
            command.arg("-Destino").arg(to);
        }
        if with_key {
            command.arg("-ClaveXml").arg(&key);
        }
        let output = command.output().unwrap();
        for data in [output.stdout, output.stderr] {
            let text = String::from_utf8_lossy(&data);
            assert!(!text.contains(&"07".repeat(32)));
            assert!(!text.contains("texto-privado"));
        }
        output.status.success()
    };
    assert!(!run("crear", &source, Some(&copy), false));
    assert!(!copy.exists());
    assert!(run("crear", &source, Some(&copy), true));
    assert!(run("verificar", &copy, None, true));
    assert!(run("restaurar", &copy, Some(&restored), true));
    assert_eq!(entries(&restored), FILES);
    for name in FILES {
        assert_eq!(
            fs::read(source.join(name)).unwrap(),
            fs::read(restored.join(name)).unwrap()
        );
    }
}
