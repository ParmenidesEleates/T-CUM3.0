// SPDX-License-Identifier: AGPL-3.0-only
use std::sync::{Arc, Mutex};

use serde_json::json;

use super::*;
use crate::fake::{self, Discord, guild, member, role};

/// Lo ven todas las personas.
pub const OPEN: u64 = 200;
/// Solo lo ven el bot y la administración.
pub const HIDDEN_CHANNEL: u64 = 201;
const EVERYONE: Permissions = Permissions::VIEW_CHANNEL
    .union(Permissions::READ_MESSAGE_HISTORY)
    .union(Permissions::CREATE_INSTANT_INVITE);

/// Lo que responde el servidor simulado.
pub struct Model {
    /// Permisos que suma el rol de quien pide, la cuenta 104.
    pub actor: Permissions,
    pub bot: Permissions,
    /// Discord no puede informar los canales.
    pub broken: bool,
    /// Código, canal, usos, máximo y autor.
    pub invites: Vec<(String, u64, u64, u8, u64)>,
    /// Estado con el que responde al anular una invitación.
    pub revoke: u16,
}

fn channel(id: u64, closed: bool) -> Value {
    let deny = if closed {
        Permissions::VIEW_CHANNEL
    } else {
        Permissions::empty()
    };
    let allow = Permissions::VIEW_CHANNEL.bits().to_string();
    json!({
        "id": id.to_string(), "type": 0, "name": format!("canal-{id}"), "position": 0,
        "permission_overwrites": [
            {"id": "42", "type": 0, "allow": "0", "deny": deny.bits().to_string()},
            {"id": "30", "type": 0, "allow": allow, "deny": "0"}
        ]
    })
}

fn invite((code, channel, uses, max, author): &(String, u64, u64, u8, u64)) -> Value {
    json!({
        "code": code, "channel": {"id": channel.to_string(), "name": "x", "type": 0},
        "inviter": {"id": author.to_string(), "username": "x"}, "max_age": 3600,
        "max_uses": max, "uses": uses, "temporary": false, "created_at": "2026-01-01T00:00:00Z"
    })
}

pub struct World {
    pub discord: Discord,
    pub model: Arc<Mutex<Model>>,
}

impl World {
    pub async fn new(actor: Permissions) -> Self {
        let model = Arc::new(Mutex::new(Model {
            actor,
            bot: Permissions::MANAGE_GUILD,
            broken: false,
            invites: Vec::new(),
            revoke: 200,
        }));
        let shared = model.clone();
        let discord = Discord::start(move |method, path| {
            let mut model = shared.lock().unwrap();
            answer(&mut model, method, path)
        })
        .await;
        Self { discord, model }
    }

    pub fn edit(&self, change: impl FnOnce(&mut Model)) {
        change(&mut self.model.lock().unwrap());
    }
}

fn answer(model: &mut Model, method: &str, path: &str) -> (u16, Value) {
    match (method, path) {
        ("GET", "/guilds/42") => (
            200,
            guild(&[
                role("42", 0, EVERYONE.bits()),
                role("20", 1, model.actor.bits()),
                role("30", 2, model.bot.bits()),
            ]),
        ),
        ("GET", "/guilds/42/channels") if model.broken => (500, Value::Null),
        ("GET", "/guilds/42/channels") => (
            200,
            json!([channel(OPEN, false), channel(HIDDEN_CHANNEL, true)]),
        ),
        ("GET", "/guilds/42/invites") => (200, model.invites.iter().map(invite).collect()),
        ("GET", "/guilds/42/members/101") => (200, member("101", "30")),
        ("GET", path) if path.starts_with("/guilds/42/members/") => {
            (200, member(path.rsplit('/').next().unwrap(), "20"))
        }
        ("GET", path) if path.ends_with("/messages/500") => (200, fake::message()),
        ("POST", path) if path.ends_with("/invites") => {
            let id: u64 = path.split('/').nth(2).unwrap().parse().unwrap();
            let fresh = (format!("nueva{}", model.invites.len()), id, 0, 5, 101);
            model.invites.push(fresh.clone());
            (200, invite(&fresh))
        }
        ("DELETE", path) if path.starts_with("/invites/") => match model.revoke {
            200 => {
                let code = path.rsplit('/').next().unwrap();
                model.invites.retain(|invite| invite.0 != code);
                (200, json!({"code": code}))
            }
            404 => (404, json!({"code": 10006, "message": "x"})),
            status => (status, json!({"code": 0, "message": "x"})),
        },
        _ => (404, json!({"code": 10008, "message": "x"})),
    }
}

#[tokio::test]
async fn a_view_needs_every_answer_and_hides_what_the_person_cannot_see() {
    let world = World::new(Permissions::empty()).await;
    let http = &world.discord.http;
    let look = || View::of(http, GuildId::new(42), UserId::new(101), UserId::new(104));
    let view = look().await.unwrap();
    assert!(view.sees(OPEN) && !view.sees(HIDDEN_CHANNEL) && !view.sees(999));
    assert!(!view.is_gone(HIDDEN_CHANNEL) && view.is_gone(999));
    assert!(!view.manages() && view.bot_manages());
    world.edit(|model| model.broken = true);
    assert!(look().await.is_none());

    // Un canal sin sus permisos parecería abierto.
    let partial = Discord::start(|_, path| {
        let list = json!([{"id": "200", "type": 0, "name": "x", "position": 0}]);
        if path.ends_with("/channels") {
            (200, list)
        } else {
            (200, member("101", "42"))
        }
    })
    .await;
    assert!(
        channels(&partial.http, GuildId::new(42))
            .await
            .unwrap()
            .is_none()
    );
}

#[test]
fn pages_keep_whole_lines_and_leave_room_for_the_footer() {
    let lines: Vec<_> = (0..40)
        .map(|n| format!("{n} {}", "ñ🎂".repeat(60)))
        .collect();
    let mut seen = Vec::new();
    for page in 1.. {
        let text = paged("**Título**", &lines, page, "/x");
        if text.starts_with("Esa página no existe") {
            break;
        }
        assert!(units(&text) < 950, "{text}");
        let whole = text.lines().filter(|line| lines.iter().any(|l| l == line));
        seen.extend(whole.map(str::to_owned));
    }
    assert_eq!(seen, lines);
    assert!(paged("a", &lines[..1], 0, "/x").starts_with("Esa página no existe"));
    assert!(!paged("a", &lines[..1], 1, "/x").contains("Página"));
}
