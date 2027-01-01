// SPDX-License-Identifier: AGPL-3.0-only
use std::fs;

use serde_json::{Value, json};
use serenity::all::Permissions;

use super::*;
use crate::{
    fake::{TestDir, command},
    member_roles::tests::button as pressing,
    visibility::tests::{HIDDEN_CHANNEL, OPEN, World},
};

const GUILD: GuildId = GuildId::new(42);
const MANAGER: Permissions = Permissions::MANAGE_GUILD;

fn open(dir: &TestDir) -> CommunityStore {
    CommunityStore::open(dir, GUILD, [7; 32]).unwrap()
}

fn text(name: &str, value: &str) -> Value {
    json!({"name": name, "type": 3, "value": value})
}

fn place(id: u64) -> Value {
    json!({"name": "canal", "type": 7, "value": id.to_string()})
}

fn remove() -> Value {
    json!({"name": "quitar", "type": 5, "value": true})
}

async fn send(world: &World, store: &CommunityStore, action: &str, options: Value) -> String {
    let channel =
        |id: u64| json!({"id": id.to_string(), "name": "x", "type": 0, "permissions": "0"});
    let resolved = json!({
        "channels": {"200": channel(OPEN), "201": channel(HIDDEN_CHANNEL)},
        "roles": {"20": crate::fake::role("20", 1, 0), "42": crate::fake::role("42", 0, 0)}
    });
    let options = json!([{"name": action, "type": 1, "options": options}]);
    let command = command("directorio", options, resolved);
    let desk = Desk {
        http: &world.discord.http,
        guild: GUILD,
        store,
    };
    desk.run(&command).await
}

#[tokio::test]
async fn a_hidden_channel_is_neither_named_nor_counted() {
    let (dir, world) = (
        TestDir::new("oculto"),
        World::new(Permissions::empty()).await,
    );
    let store = open(&dir);
    let empty = send(&world, &store, "canales", json!([])).await;
    let rules = send(&world, &store, "reglas", json!([])).await;
    let add = |id: u64| Entry {
        id,
        note: format!("nota {id}"),
    };
    store
        .change(|book| {
            book.directory.channels = vec![add(HIDDEN_CHANNEL)];
            book.directory.rules_channel = Some(HIDDEN_CHANNEL);
        })
        .await
        .unwrap();
    // Con todo oculto responde lo mismo que sin nada cargado.
    assert_eq!(send(&world, &store, "canales", json!([])).await, empty);
    assert_eq!(send(&world, &store, "reglas", json!([])).await, rules);
    let button = pressing(300, BUTTON, None, 500);
    assert!(pressed(&button));
    let desk = Desk {
        http: &world.discord.http,
        guild: GUILD,
        store: &store,
    };
    assert!(
        desk.guide(&button)
            .await
            .starts_with("Todavía no hay información")
    );

    let both = store.change(|book| book.directory.channels.push(add(OPEN)));
    both.await.unwrap();
    for shown in [
        send(&world, &store, "canales", json!([])).await,
        desk.guide(&button).await,
    ] {
        assert!(shown.contains("<#200> · nota 200"), "{shown}");
        assert!(
            !shown.contains("201") && !shown.contains("Página"),
            "{shown}"
        );
    }
    world.edit(|model| model.actor = Permissions::ADMINISTRATOR);
    let shown = send(&world, &store, "canales", json!([])).await;
    assert!(shown.contains("<#201>"), "{shown}");

    // Sin poder comprobarlo no muestra ninguno.
    world.edit(|model| model.broken = true);
    for action in ["canales", "reglas"] {
        let shown = send(&world, &store, action, json!([])).await;
        assert!(
            shown.contains(UNCHECKED) && !shown.contains("<#"),
            "{shown}"
        );
    }
}

#[tokio::test]
async fn loading_checks_the_current_permission_and_the_disk() {
    let (dir, world) = (TestDir::new("cargar"), World::new(MANAGER).await);
    let store = open(&dir);
    let note = text("descripcion", "Charla *general*");
    let done = send(&world, &store, "canales", json!([place(OPEN), note])).await;
    assert!(done.starts_with("Listo"), "{done}");
    let shown = send(&world, &store, "canales", json!([])).await;
    assert!(shown.contains("<#200> · Charla \\*general\\*"), "{shown}");
    // Gestionar servidor no alcanza para usar un canal que no se ve.
    for options in [
        json!([place(HIDDEN_CHANNEL)]),
        json!([place(HIDDEN_CHANNEL), remove()]),
    ] {
        assert_eq!(send(&world, &store, "canales", options).await, HIDDEN);
    }
    for value in ["Ver <#201>", "https://discord.com/channels/42/201"] {
        let refused = send(&world, &store, "reglas", json!([text("texto", value)])).await;
        assert_eq!(refused, NAMES_A_CHANNEL);
    }
    let everyone = json!([{"name": "rol", "type": 8, "value": "42"}]);
    assert!(
        send(&world, &store, "equipo", everyone)
            .await
            .starts_with("No cambié nada")
    );
    let role = json!([{"name": "rol", "type": 8, "value": "20"}]);
    send(&world, &store, "equipo", role).await;
    assert!(
        send(&world, &store, "equipo", json!([]))
            .await
            .contains("<@&20>")
    );

    // Con el disco lleno no confirma ni aplica nada.
    let before = fs::read(dir.join("comunidad-42.bin")).unwrap();
    fs::create_dir(dir.join("comunidad-42.tmp")).unwrap();
    let options = json!([text("texto", "Respeto")]);
    let failed = send(&world, &store, "reglas", options.clone()).await;
    assert_eq!(failed, crate::community_store::FAILED);
    assert!(
        !send(&world, &store, "reglas", json!([]))
            .await
            .contains("Respeto")
    );
    assert_eq!(fs::read(dir.join("comunidad-42.bin")).unwrap(), before);
    fs::remove_dir(dir.join("comunidad-42.tmp")).unwrap();

    world.edit(|model| model.actor = Permissions::empty());
    assert_eq!(send(&world, &store, "reglas", options).await, NOT_ALLOWED);
}

#[tokio::test]
async fn resources_and_languages_are_validated_replaced_and_removed() {
    let (dir, world) = (TestDir::new("recursos"), World::new(MANAGER).await);
    let store = open(&dir);
    for link in [
        "http://a.example",
        "https://ana:clave@a.example",
        "javascript:alert(1)",
        "a.example",
    ] {
        let options = json!([text("nombre", "Wiki"), text("enlace", link)]);
        let refused = send(&world, &store, "recursos", options).await;
        assert!(refused.starts_with("No cambié nada"), "{link}: {refused}");
    }
    let wiki = json!([
        text("nombre", "[Wiki]"),
        text("enlace", "https://a.example/x")
    ]);
    send(&world, &store, "recursos", wiki).await;
    let shown = send(&world, &store, "recursos", json!([])).await;
    assert!(
        shown.contains("**\\[Wiki\\]**: <https://a.example/x>"),
        "{shown}"
    );
    let gone = json!([text("nombre", "[WIKI]"), remove()]);
    assert!(
        send(&world, &store, "recursos", gone.clone())
            .await
            .starts_with("Listo")
    );
    assert_eq!(send(&world, &store, "recursos", gone).await, ABSENT);

    let load = |key: &str, value: &str| json!([text("idioma", key), text("texto", value)]);
    send(&world, &store, "idioma", load("en", "Hello")).await;
    // El pedido simulado usa español de España.
    assert!(
        send(&world, &store, "idioma", json!([]))
            .await
            .contains(NO_LANGUAGE)
    );
    send(&world, &store, "idioma", load("es", "Hola\\nvecinas")).await;
    assert!(
        send(&world, &store, "idioma", json!([]))
            .await
            .contains("Hola\nvecinas")
    );
    assert_eq!(
        send(&world, &store, "idioma", load("xx", "x")).await,
        INVALID
    );
    assert!(open(&dir).read(|book| book.directory.languages.len()).await == 2);
}

#[test]
fn every_offered_language_exists_in_discord_and_in_the_file_limits() {
    for (name, key) in LANGUAGES {
        assert!(!name.is_empty() && key.len() <= 8);
        let mut directory = Directory::default();
        directory.put_language(key, "x".into()).unwrap();
        assert!(directory.is_valid());
    }
    let sv = LANGUAGES.iter().filter(|(_, key)| *key == "sv");
    assert_eq!(sv.count(), 1);
}

#[tokio::test]
async fn the_button_summary_never_cuts_a_link() {
    let (dir, world) = (TestDir::new("resumen-guia"), World::new(MANAGER).await);
    let store = open(&dir);
    store
        .change(|book| {
            let long = |n: usize| Resource {
                name: format!("r{n}"),
                link: format!("https://a.example/{}", "x".repeat(270)),
            };
            book.directory.resources = (0..6).map(long).collect();
            book.directory.rules = "ñ".repeat(MAX_RULES);
            book.directory.languages = vec![("es".into(), "ñ".repeat(MAX_RULES))];
        })
        .await
        .unwrap();
    let desk = Desk {
        http: &world.discord.http,
        guild: GUILD,
        store: &store,
    };
    let shown = desk.guide(&pressing(300, BUTTON, None, 500)).await;
    assert!(units(&shown) < 975, "{shown}");
    assert!(
        shown.contains("**Recursos**: consultá `/directorio recursos`"),
        "{shown}"
    );
}
