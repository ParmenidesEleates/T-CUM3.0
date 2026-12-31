// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::{
    fake::{self, Discord, command as invoke, role},
    translate::tests::GUILD,
};
use serde_json::{Value, json};

async fn answer(action: &str, options: Value) -> String {
    let discord = Discord::start(|_, path| match path {
        "/guilds/42?&with_counts=true" => {
            let mut guild = fake::guild(&[role("42", 0, 0), role("20", 1, 0)]);
            guild["name"] = json!("**Mi** <@&20>");
            guild["approximate_member_count"] = json!(12);
            (200, guild)
        }
        _ => (500, json!({})),
    })
    .await;
    let channel = |id: &str, permissions: &str| json!({"id": id, "type": 0, "name": "secreto", "permissions": permissions});
    let resolved = json!({
        "roles": {"20": role("20", 3, 8)},
        "users": {
            "300": {"id": "300", "username": "ana_b", "global_name": "@everyone [x](y)"},
            "301": {"id": "301", "username": "afuera"}
        },
        "members": {"300": {"roles": ["20"], "joined_at": "2026-01-01T00:00:00Z",
            "deaf": false, "mute": false, "flags": 0}},
        "channels": {"200": channel("200", "1024"), "201": channel("201", "0")}
    });
    let options = json!([{"name": action, "type": 1, "options": options}]);
    let mut command = invoke("info", options, resolved);
    command.channel = serde_json::from_value(channel("102", "0")).unwrap();
    let member = command.member.as_mut().unwrap();
    member.permissions = Some(Permissions::VIEW_CHANNEL);
    member.joined_at = Some(Timestamp::from_unix_timestamp(1_767_225_600).unwrap());
    let text = run(&discord.http, &command, GUILD).await.unwrap();
    assert!(discord.changes().is_empty());
    assert!(text.encode_utf16().count() < 1000, "{text}");
    text
}

fn one(name: &str, kind: u8, value: &str) -> Value {
    json!([{"name": name, "type": kind, "value": value}])
}

#[tokio::test]
async fn names_cannot_mention_or_format() {
    let server = answer("servidor", json!([])).await;
    assert!(server.contains(r"\*\*Mi\*\* \<\@\&20\>"), "{server}");
    assert!(server.contains("Miembros: 12") && server.contains("Roles: 1"));
    let user = answer("usuario", one("persona", 6, "300")).await;
    assert!(user.contains(r"\@everyone \[x\]\(y\)"), "{user}");
    assert!(user.contains(r"ana\_b") && user.contains("Roles: 1"));
}

#[tokio::test]
async fn a_person_can_be_oneself_someone_else_or_an_outsider() {
    let own = answer("usuario", json!([])).await;
    assert!(
        own.contains("`104`") && own.contains("En el servidor desde"),
        "{own}"
    );
    let outsider = answer("usuario", one("persona", 6, "301")).await;
    assert!(outsider.contains("No está en este servidor"), "{outsider}");
    let avatar = answer("avatar", one("persona", 6, "300")).await;
    assert!(avatar.contains("https://cdn.discordapp.com/"), "{avatar}");
}

#[tokio::test]
async fn a_hidden_channel_looks_like_an_unknown_one() {
    let visible = answer("canal", one("canal", 7, "200")).await;
    assert!(
        visible.contains("secreto") && visible.contains("Texto"),
        "{visible}"
    );
    let hidden = answer("canal", one("canal", 7, "201")).await;
    assert_eq!(hidden, HIDDEN);
    assert_eq!(answer("canal", one("canal", 7, "999")).await, HIDDEN);
    // En el actual valen los permisos de quien escribe.
    assert!(answer("canal", json!([])).await.contains("<#102>"));
}

#[tokio::test]
async fn roles_and_the_bot_have_their_own_summary() {
    let role = answer("rol", one("rol", 8, "20")).await;
    assert!(
        role.contains("Posición: 3") && role.contains("sin color"),
        "{role}"
    );
    let bot = answer("bot", json!([])).await;
    assert!(bot.contains(env!("CARGO_PKG_VERSION")), "{bot}");
    for (action, options) in [
        ("rol", json!([])),
        ("rol", one("rol", 8, "99")),
        ("bot", one("persona", 6, "300")),
        ("usuario", one("persona", 6, "999")),
        ("otra", json!([])),
    ] {
        assert_eq!(answer(action, options).await, INVALID, "{action}");
    }
}

#[test]
fn only_one_real_emoji_is_accepted() {
    let custom = describe_emoji("<:pizza_1:123456789012345678>");
    assert!(custom.contains("pizza\\_1") && custom.ends_with("/123456789012345678.webp"));
    assert!(describe_emoji("<a:baile:123456789012345678>").ends_with(".gif"));
    for standard in ["🎂", "👩‍👩‍👧", "1️⃣", "❤️", "🇦🇷", "👍🏽", "©️"]
    {
        let text = describe_emoji(standard);
        assert!(text.contains("Emoji estándar"), "{standard}");
    }
    for other in [
        "",
        "hola",
        "1",
        "ñ",
        "@everyone",
        "<:x:1>",
        "<:pizza:0>",
        "<:pizza:+5>",
        "<@104>",
        "日本",
        "<:a:b:1>",
        &"🎂".repeat(13),
    ] {
        assert_eq!(describe_emoji(other), NOT_AN_EMOJI, "{other}");
    }
}
