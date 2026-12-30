// SPDX-License-Identifier: AGPL-3.0-only
//! Recorrido completo con el ejecutable, un puerto local y datos ficticios.
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    process::{Child, Command, Stdio},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use ed25519_dalek::{Signer, SigningKey};
use serde_json::json;

const PRIVATE: [&str; 5] = [
    "persona-ficticia",
    "apodo-ficticio",
    "765432109876543210",
    "876543210987654321",
    "credencial-de-respuesta",
];

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn command() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_bot-discord"));
    let key = SigningKey::from_bytes(&[7; 32]).verifying_key();
    command
        .env_remove("DISCORD_TOKEN")
        .env_remove("CREDENTIALS_DIRECTORY")
        .env("DISCORD_PUBLIC_KEY", hex(key.as_bytes()))
        .env("DISCORD_GUILD_ID", "42")
        .env("BOT_SOURCE_URL", "https://example.org/source.zip")
        .env("BOT_LISTEN", "127.0.0.1:0")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

fn post(address: &str, path: &str, signature: &str, time: &str, body: &str) -> String {
    let mut stream = TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    // El servidor puede responder antes de leer un cuerpo demasiado grande.
    let _ = write!(
        stream,
        "POST {path} HTTP/1.1\r\nHost: prueba\r\nConnection: close\r\nX-Signature-Ed25519: {signature}\r\nX-Signature-Timestamp: {time}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let mut answer = Vec::new();
    let _ = stream.read_to_end(&mut answer);
    String::from_utf8(answer).unwrap()
}

#[test]
fn answers_signed_commands_without_logging_personal_data() {
    let mut server = Server(command().arg("serve").spawn().unwrap());
    let mut output = BufReader::new(server.0.stdout.take().unwrap());
    let mut line = String::new();
    output.read_line(&mut line).unwrap();
    let address = line
        .trim()
        .strip_prefix("Escuchando en http://")
        .and_then(|rest| rest.strip_suffix("/discord"))
        .unwrap()
        .to_owned();

    let request = |id: &str, name: &str| {
        json!({
        "type": 2, "id": id, "application_id": "101", "guild_id": "42",
        "channel_id": PRIVATE[3], "context": 0,
        "data": {"type": 1, "id": "103", "name": name, "guild_id": "42"},
        "member": {
            "user": {"id": PRIVATE[2], "username": PRIVATE[0]}, "nick": PRIVATE[1],
            "roles": [], "mute": false, "deaf": false, "flags": 0
        },
        "app_permissions": "8", "token": PRIVATE[4], "version": 1,
        "locale": "es-ES", "entitlements": [], "attachment_size_limit": 10485760
        })
        .to_string()
    };
    let body = request("100", "ping");
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let time = now.as_secs().to_string();
    let sign = |body: &str| {
        hex(&SigningKey::from_bytes(&[7; 32])
            .sign(format!("{time}{body}").as_bytes())
            .to_bytes())
    };
    let signature = sign(&body);

    let answer = post(&address, "/discord", &signature, &time, &body);
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    assert!(answer.contains("application/json") && answer.contains("Pong"));
    let mut answers = answer;
    let help = request("200", "ayuda");
    let answer = post(&address, "/discord", &sign(&help), &time, &help);
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    assert!(answer.contains("`/ping`") && answer.contains("AGPL-3.0-only"));
    assert!(!answer.contains("`/estado`") && !answer.contains("`/cumple`"));
    answers.push_str(&answer);
    for (path, body, status) in [
        ("/discord", body.as_str(), "401"),
        ("/otra", body.as_str(), "404"),
        ("/discord", "{}", "401"),
        ("/discord", &"x".repeat(70_000), "413"),
    ] {
        let answer = post(&address, path, &signature, &time, body);
        assert!(
            answer.starts_with(&format!("HTTP/1.1 {status}")),
            "{answer}"
        );
        answers.push_str(&answer);
    }

    server.0.kill().unwrap();
    output.read_to_string(&mut line).unwrap();
    let mut errors = server.0.stderr.take().unwrap();
    errors.read_to_string(&mut line).unwrap();
    for value in PRIVATE {
        assert!(!line.contains(value), "El registro contiene {value}");
        assert!(!answers.contains(value), "La respuesta contiene {value}");
    }
}

#[test]
fn refuses_to_start_with_a_token() {
    let output = command()
        .arg("serve")
        .env("DISCORD_TOKEN", "token-falso")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    let text = String::from_utf8(output.stderr).unwrap();
    assert!(text.contains("no usa el token") && !text.contains("token-falso"));
}
