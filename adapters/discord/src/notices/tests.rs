// SPDX-License-Identifier: AGPL-3.0-only
use serde_json::{Value, json};
use serenity::all::Permissions;

use super::*;
use crate::{
    fake::{Discord, TestDir, command, guild, member, role},
    translate::tests::GUILD,
};

async fn world(bot: Permissions) -> Discord {
    Discord::start(move |_, path| match path {
        "/guilds/42" => (200, guild(&[role("42", 0, 0), role("20", 1, bot.bits())])),
        "/channels/200" | "/channels/201" => (
            200,
            json!({
                "id": path.rsplit('/').next(), "guild_id": "42", "type": 0, "name": "x",
                "position": 0, "permission_overwrites": []
            }),
        ),
        _ => (200, member("101", "20")),
    })
    .await
}

fn option(name: &str, kind: u8, value: impl Into<Value>) -> Value {
    json!([{"name": name, "type": kind, "value": value.into()}])
}

async fn send(discord: &Discord, store: &Store, name: &str, action: &str, options: Value) -> Shown {
    let options = json!([{"name": action, "type": 1, "options": options}]);
    let channel = json!({"id": "201", "name": "x", "type": 0, "permissions": "0"});
    let command = command(name, options, json!({"channels": {"201": channel}}));
    assert!(handles(&command));
    let shown = run(&discord.http, &command, GUILD, store, true, "").await;
    shown.unwrap()
}

fn store(dir: &TestDir) -> Store {
    Store::at(Some(dir), GUILD).unwrap()
}

async fn enable(store: &Store) {
    let notice = || Some(Notice::new(200.into(), "Hola {persona}".into()));
    let enabled = store.change(|settings| {
        (settings.welcome, settings.farewell) = (notice(), notice());
    });
    enabled.await.unwrap();
}

const WRITES: Permissions = Permissions::VIEW_CHANNEL.union(Permissions::SEND_MESSAGES);

#[tokio::test]
async fn each_part_changes_alone_and_the_preview_publishes_nothing() {
    let dir = TestDir::new("plantilla");
    let (store, discord) = (store(&dir), world(WRITES | Permissions::EMBED_LINKS).await);
    for action in ["plantilla", "guia"] {
        let options = match action {
            "guia" => option("activar", 5, true),
            _ => option("texto", 3, "Hola"),
        };
        let shown = send(&discord, &store, "bienvenida", action, options).await;
        assert_eq!(shown.text, INACTIVE);
    }
    let shown = send(&discord, &store, "bienvenida", "probar", json!([])).await;
    assert!(shown.text.contains("desactivada") && shown.text.contains("@Persona de ejemplo"));

    enable(&store).await;
    let template = "Hola {persona}, sos {cantidad} en {servidor} {:";
    for (action, options) in [
        ("plantilla", option("texto", 3, template)),
        ("imagen", option("url", 3, "https://a.example/x.png")),
        ("guia", option("activar", 5, true)),
        ("canal", option("canal", 7, "201")),
    ] {
        let shown = send(&discord, &store, "bienvenida", action, options).await;
        assert!(shown.text.starts_with("Listo"), "{action}: {}", shown.text);
    }
    let saved = Store::at(Some(&dir), GUILD)
        .unwrap()
        .get()
        .await
        .welcome
        .unwrap();
    assert_eq!(saved.channel, ChannelId::new(201));
    assert!(saved.guide && saved.counts && saved.image.is_some());
    let shown = send(&discord, &store, "bienvenida", "probar", json!([])).await;
    assert!(
        shown
            .text
            .ends_with("Hola @Persona de ejemplo, sos 128 en Servidor de ejemplo {:"),
        "{}",
        shown.text
    );
    assert!(shown.embed.is_some() && shown.button.is_some());
    let shown = send(&discord, &store, "bienvenida", "plantilla", json!([])).await;
    assert!(shown.text.contains(template));
    let original = option("original", 5, true);
    send(&discord, &store, "despedida", "plantilla", original).await;
    assert_eq!(store.get().await.farewell.unwrap().text, FAREWELL);
    assert!(discord.changes().is_empty());
}

#[tokio::test]
async fn unknown_markers_addresses_and_missing_permissions_change_nothing() {
    let dir = TestDir::new("plantilla-rechazo");
    let (store, discord) = (store(&dir), world(WRITES).await);
    enable(&store).await;
    let before = store.get().await;
    for (action, options, reason) in [
        (
            "plantilla",
            option("texto", 3, "Hola {nombre}"),
            "`{nombre}`",
        ),
        (
            "plantilla",
            option("texto", 3, "{ {Persona}"),
            "`{Persona}`",
        ),
        ("plantilla", option("texto", 3, "ñ".repeat(1001)), INVALID),
        (
            "imagen",
            option("url", 3, "http://a.example/x.png"),
            "https://",
        ),
        (
            "imagen",
            option("url", 3, "https://a:b@a.example/"),
            "https://",
        ),
        (
            "imagen",
            option("url", 3, "https://a.example/x.png"),
            "Insertar enlaces",
        ),
        ("imagen", json!([]), "No cambié nada"),
    ] {
        let shown = send(&discord, &store, "bienvenida", action, options).await;
        assert!(shown.text.contains(reason), "{}", shown.text);
    }
    let silent = world(Permissions::VIEW_CHANNEL).await;
    let shown = send(
        &silent,
        &store,
        "bienvenida",
        "canal",
        option("canal", 7, "201"),
    )
    .await;
    assert!(shown.text.contains("No puedo escribir"), "{}", shown.text);
    std::fs::create_dir(dir.join("ajustes-42.tmp")).unwrap();
    let shown = send(
        &discord,
        &store,
        "bienvenida",
        "guia",
        option("activar", 5, true),
    )
    .await;
    assert!(!shown.text.contains("Listo"), "{}", shown.text);
    assert!(store.get().await == before);
}
