// SPDX-License-Identifier: AGPL-3.0-only
//! Discord simulado en un puerto local. Solo existe en las pruebas.
use std::{
    fs,
    sync::{Arc, Mutex},
};

use bot_application::support::{Actor, Agent};
use serde_json::{Value, json};
use serenity::all::{CommandInteraction, Http, HttpBuilder, Interaction, UserId};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    task::JoinHandle,
};

use crate::translate::tests::payload;

/// Alguien del equipo de soporte que gestiona el servidor.
pub const BOSS: Actor<'static, UserId> = Actor::Staff(Agent {
    person: UserId::new(500),
    manages: true,
    general: false,
    roles: &[],
});

#[path = "../tests/common/mod.rs"]
mod common;
pub use common::TestDir;

#[test]
fn repeated_labels_get_independent_directories() {
    let first = TestDir::new("datos");
    fs::write(first.join("marca"), b"primera").unwrap();
    let second = TestDir::new("datos");
    let path = second.to_path_buf();
    assert!(path.is_dir());
    assert!(!path.join("marca").exists());
    drop(second);
    assert!(!path.exists());
    assert_eq!(fs::read(first.join("marca")).unwrap(), b"primera");
}

pub trait Respond: Fn(&str, &str) -> (u16, Value) + Send + Sync + 'static {}
impl<T: Fn(&str, &str) -> (u16, Value) + Send + Sync + 'static> Respond for T {}

/// También recibe el cuerpo del pedido.
pub trait Remember: Fn(&str, &str, &str) -> (u16, Value) + Send + Sync + 'static {}
impl<T: Fn(&str, &str, &str) -> (u16, Value) + Send + Sync + 'static> Remember for T {}

pub fn command(name: &str, options: Value, resolved: Value) -> CommandInteraction {
    let mut input = payload(name);
    // Un identificador actual. Los mensajes simulados son anteriores.
    input["id"] = json!("9000000000000000000");
    input["member"]["roles"] = json!(["20"]);
    input["data"]["resolved"] = resolved;
    input["data"]["options"] = options;
    let Interaction::Command(command) = serde_json::from_value(input).unwrap() else {
        panic!("Se esperaba un comando");
    };
    command
}

pub fn role(id: &str, position: u16, permissions: u64) -> Value {
    json!({
        "id": id, "guild_id": "42", "name": id, "position": position, "permissions": permissions.to_string(),
        "color": 0, "colors": {"primary_color": 0}, "hoist": false, "managed": false, "mentionable": false, "flags": 0
    })
}

pub fn guild(roles: &[Value]) -> Value {
    json!({
        "id": "42", "name": "prueba", "owner_id": "1", "afk_timeout": 300,
        "verification_level": 0, "default_message_notifications": 0,
        "explicit_content_filter": 0, "emojis": [], "stickers": [], "features": [],
        "roles": roles, "mfa_level": 0, "system_channel_flags": 0, "premium_tier": 0,
        "preferred_locale": "es-ES", "nsfw_level": 0, "premium_progress_bar_enabled": false
    })
}

pub fn message() -> Value {
    json!({
        "id": "500", "channel_id": "102", "content": "", "type": 0,
        "author": {"id": "101", "username": "bot"}, "timestamp": "2026-01-01T00:00:00Z",
        "edited_timestamp": null, "tts": false, "mention_everyone": false, "mentions": [],
        "mention_roles": [], "attachments": [], "embeds": [], "pinned": false
    })
}

pub fn member(id: &str, role: &str) -> Value {
    json!({
        "user": {"id": id, "username": "sample"}, "roles": [role],
        "joined_at": "2026-01-01T00:00:00Z", "deaf": false, "mute": false, "flags": 0
    })
}

fn client(address: &str) -> Http {
    HttpBuilder::new("prueba")
        .proxy(address)
        .ratelimiter_disabled(true)
        .build()
}

pub struct Discord {
    pub http: Http,
    address: String,
    changes: Arc<Mutex<Vec<String>>>,
    server: JoinHandle<()>,
}

impl Discord {
    pub async fn start(respond: impl Respond) -> Self {
        Self::remembering(move |method: &str, path: &str, _: &str| respond(method, path)).await
    }

    pub async fn remembering(respond: impl Remember) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let changes = Arc::new(Mutex::new(Vec::new()));
        let server = tokio::spawn(serve(listener, changes.clone(), respond));
        Self {
            http: client(&address),
            address,
            changes,
            server,
        }
    }

    pub fn client(&self) -> Http {
        client(&self.address)
    }

    /// Pedidos que modifican algo, desde la consulta anterior.
    pub fn changes(&self) -> Vec<String> {
        std::mem::take(&mut self.changes.lock().unwrap())
    }
}

impl Drop for Discord {
    fn drop(&mut self) {
        self.server.abort();
    }
}

/// Una lectura TCP puede terminar en medio de un carácter del cuerpo.
fn complete_request(data: &[u8]) -> Option<(&str, &str)> {
    let split = data.windows(4).position(|bytes| bytes == b"\r\n\r\n")?;
    let head = std::str::from_utf8(&data[..split]).unwrap();
    let length = head
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .map_or(0, |(_, value)| value.trim().parse().unwrap());
    let body = data[split + 4..].get(..length)?;
    Some((head, std::str::from_utf8(body).unwrap()))
}

#[test]
fn reads_utf8_only_after_the_whole_body_arrives() {
    let head = "POST / HTTP/1.1\r\nContent-Length: 6";
    let bytes = format!("{head}\r\n\r\nñ🎂");
    for end in 0..bytes.len() {
        assert!(complete_request(&bytes.as_bytes()[..end]).is_none());
    }
    assert_eq!(complete_request(bytes.as_bytes()), Some((head, "ñ🎂")));
}

async fn serve(listener: TcpListener, log: Arc<Mutex<Vec<String>>>, respond: impl Remember) {
    loop {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut data = Vec::new();
        let (head, body) = loop {
            let mut chunk = [0; 4096];
            let read = stream.read(&mut chunk).await.unwrap();
            data.extend_from_slice(&chunk[..read]);
            if let Some(request) = complete_request(&data) {
                break request;
            }
            assert!(read > 0, "Pedido incompleto");
        };
        let request = head.lines().next().unwrap();
        let request = request.trim_end_matches(" HTTP/1.1").to_owned();
        let (method, path) = request.split_once(' ').unwrap();
        let (status, answer) = respond(method, path.trim_start_matches("/api/v10"), body);
        if !request.starts_with("GET") {
            let reason = head
                .lines()
                .find(|line| line.to_ascii_lowercase().starts_with("x-audit-log-reason"));
            log.lock()
                .unwrap()
                .push(format!("{request} {body} {}", reason.unwrap_or_default()));
        }
        let answer = if status == 204 {
            String::new()
        } else {
            answer.to_string()
        };
        let answer = format!(
            "HTTP/1.1 {status} x\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{answer}",
            answer.len()
        );
        stream.write_all(answer.as_bytes()).await.unwrap();
    }
}
