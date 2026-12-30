// SPDX-License-Identifier: AGPL-3.0-only
//! Las acciones se prueban contra un Discord simulado en un puerto local.
use super::*;
use crate::{
    fake::{self, Discord, member, role},
    gateway::explain,
    translate::tests::GUILD,
};
use serde_json::Value;

const OWNER: &str = "1";
const MODERATOR: &str = "104";
const MEMBER: &str = "300";
const PEER: &str = "301";
const ABSENT: &str = "302";
const BOT: &str = "101";

fn command(name: &str, options: Value) -> CommandInteraction {
    let users: serde_json::Map<String, Value> = [OWNER, MODERATOR, MEMBER, PEER, ABSENT, BOT]
        .iter()
        .map(|id| ((*id).to_owned(), json!({"id": id, "username": "sample"})))
        .collect();
    fake::command(name, options, json!({ "users": users }))
}

fn person(id: &str) -> Value {
    json!({"name": "persona", "type": 6, "value": id})
}

fn number(name: &str, value: i64) -> Value {
    json!({"name": name, "type": 4, "value": value})
}

fn message(id: u64, author: &str, age_days: i64, pinned: bool) -> Value {
    let time = Timestamp::from_unix_timestamp(
        Timestamp::now().unix_timestamp() - age_days * 24 * 60 * 60 - 60,
    )
    .unwrap();
    json!({
        "id": id.to_string(), "channel_id": "102", "content": "", "type": 0,
        "author": {"id": author, "username": "sample"}, "timestamp": time.to_string(),
        "edited_timestamp": null, "tts": false, "mention_everyone": false, "mentions": [],
        "mention_roles": [], "attachments": [], "embeds": [], "pinned": pinned
    })
}

fn respond(method: &str, path: &str) -> (u16, Value) {
    match (method, path) {
        ("GET", "/guilds/42") => (
            200,
            fake::guild(&[role("42", 0, 0), role("10", 1, 0), role("20", 5, 0)]),
        ),
        ("GET", "/guilds/42/members/302") => (404, json!({"code": 10007, "message": "x"})),
        ("GET", "/guilds/42/members/300") => (200, member(MEMBER, "10")),
        ("GET", "/guilds/42/members/1") => (200, member(OWNER, "42")),
        ("GET", path) if path.starts_with("/guilds/42/members/") => (200, member(PEER, "20")),
        ("GET", path) if path.starts_with("/channels/102/messages") => (
            200,
            json!([
                message(500, MEMBER, 0, false),
                message(501, MEMBER, 0, true),
                message(502, PEER, 0, false),
                message(503, MEMBER, 1, false),
                message(504, MEMBER, 15, false)
            ]),
        ),
        ("PATCH", _) => (200, member(MEMBER, "10")),
        ("DELETE", "/guilds/42/bans/302") => (404, json!({"code": 10026, "message": "x"})),
        // Simula que el rol del bot está por debajo.
        ("DELETE", "/guilds/42/members/300") => (403, json!({"code": 50013, "message": "x"})),
        _ => (204, Value::Null),
    }
}

/// Ejecuta el comando y devuelve la respuesta y los pedidos que modifican algo.
async fn run(command: CommandInteraction) -> (String, Vec<String>) {
    let discord = Discord::start(respond).await;
    let text = super::run(&discord.http, &command, GUILD).await;
    (text.unwrap_or_else(explain), discord.changes())
}

#[tokio::test]
async fn allowed_actions_reach_discord_with_an_audit_reason() {
    let reason = json!({"name": "motivo", "type": 3, "value": "spam"});
    for (name, options, request, expected) in [
        (
            "silenciar",
            json!([person(MEMBER), number("tiempo", 60), reason]),
            "PATCH /api/v10/guilds/42/members/300 {\"communication_disabled_until\":\"20",
            "Silenciaste a <@300>",
        ),
        (
            "desilenciar",
            json!([person(MEMBER), reason]),
            "PATCH /api/v10/guilds/42/members/300 {\"communication_disabled_until\":null}",
            "Le quitaste el silencio",
        ),
        (
            "banear",
            json!([person(MEMBER), number("borrar", 1), reason]),
            "PUT /api/v10/guilds/42/bans/300 {\"delete_message_seconds\":86400}",
            "Baneaste a <@300>",
        ),
        // Se puede banear a quien no está en el servidor.
        (
            "banear",
            json!([person(ABSENT), reason]),
            "PUT /api/v10/guilds/42/bans/302 {\"delete_message_seconds\":0}",
            "Baneaste a <@302>",
        ),
        (
            "desbanear",
            json!([person(MEMBER), reason]),
            "DELETE /api/v10/guilds/42/bans/300",
            "ya puede volver",
        ),
    ] {
        let (text, changes) = run(command(name, options)).await;
        assert!(text.contains(expected), "{name}: {text}");
        assert_eq!(changes.len(), 1, "{name}: {changes:?}");
        assert!(changes[0].starts_with(request), "{name}: {changes:?}");
        assert!(
            changes[0].contains("sample%20%28104%29%3A%20spam"),
            "{name}: {changes:?}"
        );
    }
}

#[tokio::test]
async fn nobody_can_moderate_an_equal_the_owner_the_bot_or_themselves() {
    for name in ["silenciar", "desilenciar", "expulsar", "banear"] {
        for target in [PEER, OWNER, BOT, MODERATOR] {
            let mut options = vec![person(target)];
            if name == "silenciar" {
                options.push(number("tiempo", 5));
            }
            let (text, changes) = run(command(name, json!(options))).await;
            let expected = if target == BOT {
                "No puedo aplicarme esa acción."
            } else {
                "No podés moderar a esa persona."
            };
            assert!(text.starts_with(expected), "{name} {target}: {text}");
            assert!(changes.is_empty(), "{name} {target}: {changes:?}");
        }
    }
}

#[tokio::test]
async fn purge_skips_pinned_old_and_other_peoples_messages() {
    let (text, changes) = run(command("limpiar", json!([number("cantidad", 100)]))).await;
    assert_eq!(text, "Borraste 3 mensajes.");
    assert!(changes[0].contains("{\"messages\":[\"500\",\"502\",\"503\"]}"));

    let options = json!([number("cantidad", 100), person(MEMBER)]);
    let (_, changes) = run(command("limpiar", options)).await;
    assert!(changes[0].contains("{\"messages\":[\"500\",\"503\"]}"));

    let (text, changes) = run(command("limpiar", json!([number("cantidad", 1)]))).await;
    assert_eq!(text, "Borraste 1 mensaje.");
    assert!(changes[0].starts_with("DELETE /api/v10/channels/102/messages/500"));

    let options = json!([number("cantidad", 5), person(ABSENT)]);
    let (text, changes) = run(command("limpiar", options)).await;
    assert!(text.contains("No encontré") && changes.is_empty());
}

#[tokio::test]
async fn failures_are_explained() {
    for (name, target, expected) in [
        ("expulsar", MEMBER, "Discord no me lo permitió"),
        ("expulsar", ABSENT, "no está en el servidor"),
        ("desbanear", ABSENT, "no está baneada"),
    ] {
        let (text, _) = run(command(name, json!([person(target)]))).await;
        assert!(text.contains(expected), "{name} {target}: {text}");
    }
}

#[test]
fn invalid_values_are_rejected_even_if_discord_sends_them() {
    let long = json!({"name": "motivo", "type": 3, "value": "x".repeat(301)});
    for (name, options) in [
        ("silenciar", json!([person(MEMBER)])),
        ("silenciar", json!([person(MEMBER), number("tiempo", 0)])),
        (
            "silenciar",
            json!([person(MEMBER), number("tiempo", MAX_MINUTES + 1)]),
        ),
        ("banear", json!([])),
        ("banear", json!([person(MEMBER), number("borrar", 8)])),
        ("banear", json!([person(MEMBER), number("borrar", -1)])),
        ("limpiar", json!([])),
        ("limpiar", json!([number("cantidad", 0)])),
        ("limpiar", json!([number("cantidad", 101)])),
        ("expulsar", json!([person(MEMBER), long])),
        ("expulsar", json!([person(MEMBER), number("otro", 1)])),
    ] {
        assert!(
            parse(&command(name, options.clone())).is_none(),
            "{name} {options}"
        );
    }
}

#[test]
fn only_a_higher_role_or_the_owner_can_act() {
    let guild: PartialGuild = serde_json::from_value(respond("GET", "/guilds/42").1).unwrap();
    let (low, high) = ([RoleId::new(10)], [RoleId::new(20)]);
    let (a, b, owner) = (UserId::new(104), UserId::new(300), guild.owner_id);
    assert!(outranks(&guild, (owner, &[]), (b, &high)));
    assert!(outranks(&guild, (a, &high), (b, &low)));
    assert!(outranks(&guild, (a, &low), (b, &[])));
    assert!(!outranks(&guild, (a, &low), (b, &high)));
    assert!(!outranks(&guild, (a, &high), (b, &high)));
    assert!(!outranks(&guild, (a, &[]), (b, &[])));
    assert!(!outranks(&guild, (a, &high), (owner, &[])));
}
