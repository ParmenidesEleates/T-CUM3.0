// SPDX-License-Identifier: AGPL-3.0-only
use std::fs;

use serde_json::{Value, json};

use super::*;
use crate::{
    fake::{TestDir, command},
    visibility::tests::{HIDDEN_CHANNEL, OPEN, World},
};

const GUILD: GuildId = GuildId::new(42);
const MANAGER: Permissions = Permissions::MANAGE_GUILD;

fn open(dir: &TestDir) -> CommunityStore {
    CommunityStore::open(dir, GUILD, [7; 32]).unwrap()
}

fn now() -> i64 {
    Timestamp::now().unix_timestamp()
}

fn integer(name: &str, value: i64) -> Value {
    json!({"name": name, "type": 4, "value": value})
}

fn flag(name: &str, value: bool) -> Value {
    json!({"name": name, "type": 5, "value": value})
}

fn creation(channel: u64) -> Value {
    let channel = json!({"name": "canal", "type": 7, "value": channel.to_string()});
    json!([channel, integer("vence", 60), integer("usos", 5)])
}

async fn send(world: &World, store: &CommunityStore, action: &str, options: Value) -> String {
    let channel =
        |id: u64| json!({"id": id.to_string(), "name": "x", "type": 0, "permissions": "0"});
    let resolved = json!({"channels": {"200": channel(OPEN), "201": channel(HIDDEN_CHANNEL)}});
    let options = json!([{"name": action, "type": 1, "options": options}]);
    let command = command("invitaciones", options, resolved);
    let desk = Desk {
        http: &world.discord.http,
        command: &command,
        guild: GUILD,
        store,
        sees_joins: true,
        now: now(),
    };
    desk.run().await
}

#[tokio::test]
async fn an_invitation_is_created_listed_and_revoked() {
    let (dir, world) = (TestDir::new("invitar"), World::new(MANAGER).await);
    let store = open(&dir);
    let text = send(&world, &store, "crear", creation(OPEN)).await;
    assert!(text.contains("https://discord.gg/nueva0"), "{text}");
    let changes = world.discord.changes().join("\n");
    for part in ["\"max_age\":3600", "\"max_uses\":5", "\"unique\":true"] {
        assert!(changes.contains(part), "{changes}");
    }
    let list = send(&world, &store, "listar", json!([])).await;
    assert!(
        list.contains("`1` · <#200> · https://discord.gg/nueva0"),
        "{list}"
    );

    let ask = send(&world, &store, "caducar", json!([integer("numero", 1)])).await;
    assert!(ask.starts_with("No anulé nada"), "{ask}");
    assert!(world.discord.changes().is_empty());
    let confirm = json!([integer("numero", 1), flag("confirmar", true)]);
    world.edit(|model| model.revoke = 500);
    let text = send(&world, &store, "caducar", confirm.clone()).await;
    assert!(text.contains("No pude confirmar"), "{text}");
    world.edit(|model| model.revoke = 200);
    world.discord.changes();
    let text = send(&world, &store, "caducar", confirm.clone()).await;
    assert!(text.starts_with("Listo"), "{text}");
    assert_eq!(world.discord.changes().len(), 1);
    assert_eq!(send(&world, &store, "caducar", confirm).await, UNKNOWN);
    assert!(
        open(&dir)
            .read(|book| book.invites.entries().is_empty())
            .await
    );
}

#[tokio::test]
async fn limits_and_permissions_are_checked_before_creating() {
    let (dir, world) = (TestDir::new("invitar-permisos"), World::new(MANAGER).await);
    let store = open(&dir);
    assert_eq!(
        send(&world, &store, "crear", creation(HIDDEN_CHANNEL)).await,
        HIDDEN
    );
    let with = |minutes, uses| {
        let mut options = creation(OPEN);
        options[1] = integer("vence", minutes);
        options[2] = integer("usos", uses);
        options
    };
    for options in [
        with(0, 5),
        with(61, 5),
        with(60, 0),
        with(60, 101),
        json!([]),
    ] {
        assert_eq!(send(&world, &store, "crear", options).await, INVALID);
    }
    world.edit(|model| model.actor = Permissions::empty());
    assert_eq!(
        send(&world, &store, "crear", creation(OPEN)).await,
        NOT_ALLOWED
    );
    world.edit(|model| (model.actor, model.broken) = (MANAGER, true));
    assert_eq!(
        send(&world, &store, "crear", creation(OPEN)).await,
        INCOMPLETE
    );
    assert!(world.discord.changes().is_empty());
}

#[tokio::test]
async fn an_invitation_that_cannot_be_saved_is_revoked() {
    let (dir, world) = (TestDir::new("invitar-disco"), World::new(MANAGER).await);
    let store = open(&dir);
    fs::create_dir(dir.join("comunidad-42.tmp")).unwrap();
    let text = send(&world, &store, "crear", creation(OPEN)).await;
    assert!(
        text.contains("la anulé") && !text.contains("nueva0"),
        "{text}"
    );
    let changes = world.discord.changes();
    assert!(
        changes[1].starts_with("DELETE /api/v10/invites/nueva0"),
        "{changes:?}"
    );
    world.edit(|model| model.revoke = 500);
    let text = send(&world, &store, "crear", creation(OPEN)).await;
    assert!(text.contains("ni confirmar que la anulé"), "{text}");
    assert!(store.read(|book| book.invites.entries().is_empty()).await);
}

#[tokio::test]
async fn hidden_channels_and_foreign_codes_are_never_shown() {
    let (dir, world) = (TestDir::new("invitar-oculto"), World::new(MANAGER).await);
    let store = open(&dir);
    let before = send(&world, &store, "listar", json!([])).await;
    let saved = store.change(|book| {
        let id = book
            .invites
            .add("propia".into(), HIDDEN_CHANNEL, now(), 600, 5);
        assert!(id == Ok(1));
    });
    saved.await.unwrap();
    world.edit(|model| {
        model.invites = vec![
            ("propia".into(), HIDDEN_CHANNEL, 1, 5, 101),
            ("ajena-oculta".into(), HIDDEN_CHANNEL, 9, 0, 300),
            ("ajena".into(), OPEN, 7, 0, 300),
            ("suelta".into(), OPEN, 0, 0, 101),
        ];
    });
    assert_eq!(send(&world, &store, "listar", json!([])).await, before);
    let confirm = json!([integer("numero", 1), flag("confirmar", true)]);
    assert_eq!(send(&world, &store, "caducar", confirm).await, UNKNOWN);
    let text = send(&world, &store, "resumen", json!([])).await;
    assert!(
        text.contains(
            "<#200> · del bot: 0 · del bot sin registrar: 1 · de otras cuentas: 1, con 7 usos"
        ),
        "{text}"
    );
    for secret in ["201", "ajena", "propia", "suelta", "discord.gg"] {
        assert!(!text.contains(secret), "{secret}: {text}");
    }
    assert!(world.discord.changes().is_empty());
}

#[tokio::test]
async fn origins_start_off_and_simultaneous_arrivals_stay_unknown() {
    let (dir, world) = (TestDir::new("origen"), World::new(MANAGER).await);
    let store = open(&dir);
    let http = &world.discord.http;
    world.edit(|model| {
        model.invites = vec![
            ("propia".into(), OPEN, 0, 5, 101),
            ("ajena".into(), OPEN, 0, 0, 300),
        ];
    });
    let saved = store.change(|book| {
        assert!(book.invites.add("propia".into(), OPEN, now(), 600, 5) == Ok(1));
    });
    saved.await.unwrap();
    arrived(http, GUILD, &store).await;
    assert!(store.read(|book| book.invites.counts().is_none()).await);

    let on = json!([flag("activar", true)]);
    assert!(
        send(&world, &store, "origen", on)
            .await
            .starts_with("Listo")
    );
    let totals = || {
        store.read(|book| {
            let counts = book.invites.counts().unwrap();
            (
                book.invites.find(1).unwrap().joins,
                counts.others,
                counts.unknown,
            )
        })
    };
    let used = |index: usize| world.edit(|model| model.invites[index].2 += 1);
    used(0);
    arrived(http, GUILD, &store).await;
    assert_eq!(totals().await, (1, 0, 0));
    used(1);
    arrived(http, GUILD, &store).await;
    assert_eq!(totals().await, (1, 1, 0));
    // Dos personas a la vez, cada una con su invitación.
    used(0);
    used(1);
    tokio::join!(arrived(http, GUILD, &store), arrived(http, GUILD, &store));
    assert_eq!(totals().await, (1, 1, 2));
    // La siguiente no tiene con qué compararse. La otra ya sí.
    used(0);
    arrived(http, GUILD, &store).await;
    used(0);
    arrived(http, GUILD, &store).await;
    assert_eq!(totals().await, (2, 1, 3));
    // Un corte entre dos ingresos tampoco permite adivinar.
    store.tracker().reset();
    used(0);
    arrived(http, GUILD, &store).await;
    assert_eq!(totals().await, (2, 1, 4));
    baseline(http, GUILD, &store).await;
    used(1);
    arrived(http, GUILD, &store).await;
    assert_eq!(totals().await, (2, 2, 4));

    let off = json!([flag("activar", false)]);
    send(&world, &store, "origen", off).await;
    assert!(
        open(&dir)
            .read(|book| book.invites.counts().is_none())
            .await
    );
}

#[tokio::test]
async fn counting_needs_the_events_and_the_permission_of_the_bot() {
    let (dir, world) = (TestDir::new("origen-permisos"), World::new(MANAGER).await);
    let store = open(&dir);
    world.edit(|model| model.bot = Permissions::empty());
    let on = json!([flag("activar", true)]);
    assert_eq!(
        send(&world, &store, "origen", on.clone()).await,
        BOT_CANNOT_READ
    );
    assert_eq!(
        send(&world, &store, "resumen", json!([])).await,
        BOT_CANNOT_READ
    );
    let options = json!([{"name": "origen", "type": 1, "options": on}]);
    let command = command("invitaciones", options, json!({}));
    let desk = Desk {
        http: &world.discord.http,
        command: &command,
        guild: GUILD,
        store: &store,
        sees_joins: false,
        now: now(),
    };
    assert_eq!(desk.run().await, UNSEEN);
}
