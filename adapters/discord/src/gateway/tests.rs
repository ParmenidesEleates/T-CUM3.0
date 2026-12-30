// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::{
    fake::{self, Discord, role},
    settings::Notice,
    translate::tests::GUILD,
};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use serenity::all::{ChannelId, Permissions, RoleId};
use tokio::net::TcpListener;
use tokio_tungstenite::{
    accept_async,
    tungstenite::{Message, protocol::CloseFrame},
};

const ROLE: &str = "PUT /api/v10/guilds/42/members/300/roles/10";
const POST: &str = "POST /api/v10/channels/200/messages";

fn respond(method: &str, path: &str) -> (u16, Value) {
    match (method, path) {
        ("GET", "/guilds/42") => (
            200,
            fake::guild(&[
                role("42", 0, 0),
                role("10", 1, 0),
                role("11", 2, Permissions::BAN_MEMBERS.bits()),
            ]),
        ),
        ("PUT" | "DELETE", _) | ("POST", "/interactions/100/test-only/callback") => {
            (204, Value::Null)
        }
        _ => (200, fake::message()),
    }
}

fn gateway(auto_role: u64) -> Gateway {
    let notice = |text: &str| {
        Some(Notice {
            channel: ChannelId::new(200),
            text: text.into(),
        })
    };
    let settings = Settings {
        welcome: notice("Hola {persona}, esto es {servidor} @everyone"),
        farewell: notice("Chau {persona}"),
        auto_role: Some(RoleId::new(auto_role)),
        birthdays: None,
    };
    Gateway {
        app: Application::default(),
        guild: GUILD,
        mode: Mode::Public("https://example.org/fuentes.zip".parse().unwrap()),
        store: Store::fixed(settings),
        vault: None,
        sees_members: true,
        screening: Mutex::default(),
    }
}

fn person(id: &str, bot: bool, pending: bool) -> Value {
    json!({
        "user": {"id": id, "username": "una_persona", "global_name": "@everyone", "bot": bot},
        "guild_id": "42", "roles": [], "joined_at": "2026-01-01T00:00:00Z",
        "deaf": false, "mute": false, "flags": 0, "pending": pending
    })
}

fn joining(bot: bool, pending: bool) -> Member {
    serde_json::from_value(person("300", bot, pending)).unwrap()
}

fn updated(pending: bool) -> GuildMemberUpdateEvent {
    serde_json::from_value(person("300", false, pending)).unwrap()
}

#[tokio::test]
async fn a_new_person_gets_the_role_and_a_single_mention() {
    let discord = Discord::start(respond).await;
    gateway(10)
        .on_join(&discord.http, &joining(false, false))
        .await;
    let changes = discord.changes();
    assert_eq!(changes.len(), 2, "{changes:?}");
    assert!(changes[0].starts_with(ROLE), "{changes:?}");
    assert!(changes[1].starts_with(POST), "{changes:?}");
    assert!(changes[1].contains("Hola <@300>, esto es prueba @everyone"));
    assert!(
        changes[1].contains("\"allowed_mentions\":{\"parse\":[],\"users\":[\"300\"]"),
        "{changes:?}"
    );
}

#[tokio::test]
async fn the_role_waits_until_the_rules_are_accepted() {
    let discord = Discord::start(respond).await;
    let gateway = gateway(10);
    // Sin un ingreso pendiente, un cambio de perfil no da roles.
    gateway.on_update(&discord.http, &updated(false)).await;
    assert!(discord.changes().is_empty());

    gateway.on_join(&discord.http, &joining(false, true)).await;
    let changes = discord.changes();
    assert!(
        changes.len() == 1 && changes[0].starts_with(POST),
        "{changes:?}"
    );
    gateway.on_update(&discord.http, &updated(true)).await;
    assert!(discord.changes().is_empty());
    gateway.on_update(&discord.http, &updated(false)).await;
    let changes = discord.changes();
    assert!(
        changes.len() == 1 && changes[0].starts_with(ROLE),
        "{changes:?}"
    );
    // Solo una vez, para no devolver un rol quitado a mano.
    gateway.on_update(&discord.http, &updated(false)).await;
    assert!(discord.changes().is_empty());

    gateway.on_join(&discord.http, &joining(false, true)).await;
    let user = joining(false, true).user;
    gateway.on_leave(&discord.http, GUILD, &user).await;
    assert!(gateway.screening.lock().await.is_empty());
}

#[tokio::test]
async fn leaving_the_server_deletes_the_birthday() {
    let discord = Discord::start(respond).await;
    let folder = std::env::temp_dir().join(format!("bot-salida-{}", std::process::id()));
    let vault = Arc::new(Vault::open(&folder, GUILD, [7; 32]).unwrap());
    let user = joining(false, false).user;
    let date = crate::vault::Birthday { day: 5, month: 3 };
    vault.set(user.id, date).await.unwrap();
    let mut gateway = gateway(10);
    gateway.vault = Some(vault.clone());
    // Salir de otro servidor no afecta la fecha guardada para este.
    gateway
        .on_leave(&discord.http, GuildId::new(43), &user)
        .await;
    assert_eq!(vault.get(user.id).await, Some(date));
    gateway.on_leave(&discord.http, GUILD, &user).await;
    let reopened = Vault::open(&folder, GUILD, [7; 32]).unwrap();
    std::fs::remove_dir_all(&folder).unwrap();
    assert_eq!(reopened.get(user.id).await, None);
}

#[tokio::test]
async fn a_role_that_became_powerful_is_not_given() {
    let discord = Discord::start(respond).await;
    let gateway = gateway(11);
    gateway.on_join(&discord.http, &joining(false, false)).await;
    let changes = discord.changes();
    assert!(
        changes.len() == 1 && changes[0].starts_with(POST),
        "{changes:?}"
    );

    gateway
        .on_button(&discord.http, &button("rol:11", &[]))
        .await;
    let changes = discord.changes();
    assert!(
        changes.iter().all(|change| !change.starts_with("PUT")),
        "{changes:?}"
    );
}

#[tokio::test]
async fn goodbye_uses_the_username_and_mentions_nobody() {
    let discord = Discord::start(respond).await;
    let user = joining(false, false).user;
    gateway(10).on_leave(&discord.http, GUILD, &user).await;
    let changes = discord.changes();
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert!(
        changes[0].contains(r"Chau **una\\_persona**"),
        "{changes:?}"
    );
    assert!(
        changes[0].contains("\"allowed_mentions\":{\"parse\":[],\"users\":[]"),
        "{changes:?}"
    );
}

#[tokio::test]
async fn bots_other_servers_and_private_mode_are_ignored() {
    let discord = Discord::start(respond).await;
    let mut gateway = gateway(10);
    gateway.on_join(&discord.http, &joining(true, false)).await;
    let mut other = joining(false, false);
    other.guild_id = GuildId::new(43);
    gateway.on_join(&discord.http, &other).await;
    gateway.mode = Mode::Private(UserId::new(1));
    gateway.on_join(&discord.http, &joining(false, false)).await;
    let user = joining(false, false).user;
    gateway.on_leave(&discord.http, GUILD, &user).await;
    assert!(discord.changes().is_empty());
}

fn button(custom_id: &str, roles: &[&str]) -> ComponentInteraction {
    let mut member = person("300", false, false);
    member["roles"] = json!(roles);
    member["permissions"] = json!("0");
    serde_json::from_value(json!({
        "type": 3, "id": "100", "application_id": "101", "guild_id": "42", "channel_id": "102",
        "data": {"custom_id": custom_id, "component_type": 2}, "member": member,
        "message": fake::message(),
        "app_permissions": "8", "token": "test-only", "version": 1, "locale": "es-ES",
        "entitlements": [], "attachment_size_limit": 10485760
    }))
    .unwrap()
}

#[tokio::test]
async fn a_button_gives_or_removes_only_its_role() {
    let discord = Discord::start(respond).await;
    discord.http.set_application_id(101.into());
    let gateway = gateway(10);
    for (roles, method, answer) in [
        (&[][..], "PUT", "Te di el rol <@&10>."),
        (&["10"][..], "DELETE", "Te quité el rol <@&10>."),
    ] {
        gateway
            .on_button(&discord.http, &button("rol:10", roles))
            .await;
        let changes = discord.changes();
        assert_eq!(changes.len(), 3, "{changes:?}");
        let expected = format!("{method} /api/v10/guilds/42/members/300/roles/10");
        assert!(changes[1].starts_with(&expected), "{changes:?}");
        assert!(changes[2].contains(answer), "{changes:?}");
    }
    for unknown in ["rol:", "rol:0", "rol:x", "otro:10"] {
        gateway
            .on_button(&discord.http, &button(unknown, &[]))
            .await;
    }
    let mut foreign = button("rol:10", &[]);
    foreign.guild_id = Some(GuildId::new(43));
    gateway.on_button(&discord.http, &foreign).await;
    assert!(discord.changes().is_empty());
}

/// Gateway simulado. Cierra cada conexión con el código indicado y devuelve los permisos pedidos.
async fn requested_intents(listener: TcpListener, codes: [u16; 2]) -> Vec<u64> {
    let mut requested = Vec::new();
    for code in codes {
        let (stream, _) = listener.accept().await.unwrap();
        let mut socket = accept_async(stream).await.unwrap();
        let hello = json!({"op": 10, "d": {"heartbeat_interval": 40000}});
        socket.send(Message::Text(hello.to_string())).await.unwrap();
        loop {
            let message = socket.next().await.unwrap().unwrap();
            let Ok(message) = serde_json::from_slice::<Value>(&message.into_data()) else {
                continue;
            };
            if message["op"] == 2 {
                requested.push(message["d"]["intents"].as_u64().unwrap());
                break;
            }
        }
        let frame = CloseFrame {
            code: code.into(),
            reason: "".into(),
        };
        socket.close(Some(frame)).await.unwrap();
        while let Some(Ok(_)) = socket.next().await {}
    }
    requested
}

#[tokio::test]
async fn without_the_members_intent_the_bot_reconnects_without_it() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let discord = Discord::start(move |_: &str, _: &str| {
        let limit = json!({"total": 9, "remaining": 9, "reset_after": 0, "max_concurrency": 1});
        (
            200,
            json!({"url": url, "shards": 1, "session_start_limit": limit}),
        )
    })
    .await;
    // 4014 indica un permiso desactivado. 4004 rechaza el token y termina la prueba.
    let server = tokio::spawn(requested_intents(listener, [4014, 4004]));
    let mode = Mode::Public("https://example.org/fuentes.zip".parse().unwrap());
    let store = Store::fixed(Settings::default());
    let connection = stay_connected(|| discord.client(), GUILD, &mode, &store, None);
    let result = timeout(Duration::from_secs(30), connection).await.unwrap();
    assert!(matches!(
        result,
        Err(serenity::Error::Gateway(
            GatewayError::InvalidAuthentication
        ))
    ));
    assert_eq!(server.await.unwrap(), [2, 0]);
}
