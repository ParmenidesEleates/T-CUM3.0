// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::{
    fake::{self, Discord, member, role},
    gateway::explain,
    translate::tests::GUILD,
};
use serde_json::{Value, json};

const SAFE: &str = "10";
const EQUAL: &str = "20";
const HIGH: &str = "30";
const POWERFUL: &str = "11";
const MANAGED: &str = "12";
const WARNING: &str = "\n(aviso)";

fn respond(method: &str, path: &str) -> (u16, Value) {
    let mut managed = role(MANAGED, 2, 0);
    managed["managed"] = json!(true);
    match (method, path) {
        ("GET", "/guilds/42") => (
            200,
            fake::guild(&[
                role("42", 0, 0),
                role(SAFE, 1, 0),
                role(POWERFUL, 2, Permissions::MANAGE_MESSAGES.bits()),
                managed,
                role(
                    EQUAL,
                    5,
                    Permissions::VIEW_CHANNEL.bits() | Permissions::SEND_MESSAGES.bits(),
                ),
                role("25", 6, 0),
                role(HIGH, 7, 0),
            ]),
        ),
        // El bot tiene el rol 20 y también el 25, que está por encima de quien configura.
        ("GET", "/guilds/42/members/101") => {
            let mut bot = member("101", EQUAL);
            bot["roles"] = json!([EQUAL, "25"]);
            (200, bot)
        }
        ("GET", path) if path.starts_with("/channels/") => {
            let id = path.trim_start_matches("/channels/");
            let hidden = json!([{"id": "42", "type": 0, "allow": "0", "deny": "2048"}]);
            let overwrites = if id == "201" { hidden } else { json!([]) };
            (
                200,
                json!({
                    "id": id, "type": 0, "name": "canal", "position": 0,
                    "guild_id": if id == "202" { "43" } else { "42" },
                    "permission_overwrites": overwrites
                }),
            )
        }
        _ => (200, fake::message()),
    }
}

fn command(name: &str, options: Value) -> CommandInteraction {
    let roles: serde_json::Map<String, Value> = ["42", SAFE, EQUAL, HIGH, POWERFUL, MANAGED]
        .iter()
        .map(|id| ((*id).to_owned(), role(id, 1, 0)))
        .collect();
    let channel = |id: &str| json!({"id": id, "type": 0, "name": "canal", "permissions": "0"});
    let channels = json!({"200": channel("200"), "201": channel("201"), "202": channel("202"), "203": channel("203")});
    fake::command(name, options, json!({"roles": roles, "channels": channels}))
}

fn on(options: Value) -> Value {
    json!([{"name": "activar", "type": 1, "options": options}])
}

fn off() -> Value {
    json!([{"name": "desactivar", "type": 1, "options": []}])
}

fn channel(id: &str) -> Value {
    json!({"name": "canal", "type": 7, "value": id})
}

fn string(value: &str) -> Value {
    json!({"name": "texto", "type": 3, "value": value})
}

fn pick(name: &str, id: &str) -> Value {
    json!({"name": name, "type": 8, "value": id})
}

/// Carpeta propia de cada prueba. Se borra al terminar.
struct Folder(std::path::PathBuf);

impl Folder {
    fn new(name: &str) -> (Self, Store) {
        let path = std::env::temp_dir().join(format!("bot-{name}-{}", std::process::id()));
        let store = Store::at(Some(&path), GUILD).unwrap();
        (Self(path), store)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn run(discord: &Discord, store: &Store, name: &str, options: Value) -> String {
    super::run(
        &discord.http,
        &command(name, options),
        GUILD,
        store,
        WARNING,
        true,
    )
    .await
    .unwrap_or_else(explain)
}

#[tokio::test]
async fn notices_are_saved_previewed_and_disabled() {
    let discord = Discord::start(respond).await;
    let (_folder, store) = Folder::new("avisos");
    let text = run(&discord, &store, "bienvenida", on(json!([channel("200")]))).await;
    assert_eq!(
        text,
        "Listo. Voy a publicar en <#200>:\n¡Bienvenido/a, <@104>! Ya sos parte de prueba. Pasá por las reglas y elegí tus roles.\n(aviso)"
    );

    let options = on(json!([channel("200"), string("Hola\\n{persona}")]));
    let text = run(&discord, &store, "despedida", options).await;
    assert!(text.contains("Hola\n<@104>"), "{text}");
    // Al cambiar solo el canal se conserva el texto.
    let options = on(json!([channel("203")]));
    run(&discord, &store, "despedida", options).await;
    let farewell = store.get().await.farewell.unwrap();
    assert_eq!(farewell.channel, ChannelId::new(203));
    assert_eq!(farewell.text, "Hola\n{persona}");

    let text = run(&discord, &store, "ajustes", json!([])).await;
    assert!(text.contains("**Bienvenida** en <#200>") && text.ends_with(WARNING));

    run(&discord, &store, "bienvenida", off()).await;
    let settings = store.get().await;
    assert!(settings.welcome.is_none() && settings.farewell.is_some());
    run(&discord, &store, "despedida", off()).await;
    assert_eq!(store.get().await, Settings::default());
    // Configurar no publica nada en el servidor.
    assert!(discord.changes().is_empty());
}

#[tokio::test]
async fn birthday_greetings_keep_their_text_hour_and_last_day() {
    let discord = Discord::start(respond).await;
    let (_folder, store) = Folder::new("saludos");
    let number = |name: &str, value: i64| json!({"name": name, "type": 4, "value": value});
    let options = on(json!([channel("200"), number("zona", -3)]));
    let text = run(&discord, &store, "cumple-avisos", options).await;
    assert!(
        text.starts_with(
            "Listo. A las 9 h (UTC-3) voy a publicar en <#200>:\n🎂 ¡Feliz CUMpleaños, <@104>!"
        ),
        "{text}"
    );
    let options = on(json!([
        channel("200"),
        number("zona", -3),
        number("hora", 0),
        string("Hola {personas}")
    ]));
    run(&discord, &store, "cumple-avisos", options).await;
    store
        .change(|s| s.birthdays.as_mut().unwrap().greeted = Some("2026-12-30".into()))
        .await
        .unwrap();
    let options = on(json!([channel("203"), number("zona", 13)]));
    run(&discord, &store, "cumple-avisos", options).await;
    let expected = Greeting {
        channel: ChannelId::new(203),
        text: "Hola {personas}".into(),
        hour: 0,
        offset: 13,
        greeted: Some("2026-12-30".into()),
    };
    assert_eq!(store.get().await.birthdays, Some(expected.clone()));

    for wrong in ["Hola", "{personas} {personas}"] {
        let options = on(json!([channel("200"), number("zona", 0), string(wrong)]));
        let text = run(&discord, &store, "cumple-avisos", options).await;
        assert!(text.contains("una sola vez"), "{text}");
    }
    let options = on(json!([channel("201"), number("zona", 0)]));
    let text = run(&discord, &store, "cumple-avisos", options).await;
    assert!(text.starts_with("No puedo escribir"), "{text}");
    assert_eq!(store.get().await.birthdays, Some(expected));

    // Los cumpleaños no necesitan los avisos de ingreso.
    let text = run(&discord, &store, "ajustes", json!([])).await;
    assert!(
        text.contains("**Cumpleaños** en <#203> a las 0 h (UTC+13)"),
        "{text}"
    );
    assert!(!text.contains(WARNING));
    run(&discord, &store, "cumple-avisos", off()).await;
    assert_eq!(store.get().await, Settings::default());

    for options in [
        json!([channel("200")]),
        json!([number("zona", 0)]),
        json!([channel("200"), number("zona", 14)]),
        json!([channel("200"), number("zona", 0), number("hora", 24)]),
        json!([channel("200"), number("zona", 0), number("hora", -1)]),
    ] {
        assert_eq!(
            parse(&command("cumple-avisos", on(options.clone()))),
            None,
            "{options}"
        );
    }
}

#[tokio::test]
async fn channels_the_bot_cannot_use_are_rejected() {
    let discord = Discord::start(respond).await;
    let (_folder, store) = Folder::new("canales");
    for id in ["201", "202"] {
        let text = run(&discord, &store, "bienvenida", on(json!([channel(id)]))).await;
        assert!(text.starts_with("No puedo escribir"), "{id}: {text}");
    }
    assert_eq!(store.get().await, Settings::default());
}

#[tokio::test]
async fn unsafe_roles_are_never_configured_or_offered() {
    let discord = Discord::start(respond).await;
    let (_folder, store) = Folder::new("roles");
    for (id, expected) in [
        ("42", "Discord no permite asignar"),
        (MANAGED, "Discord no permite asignar"),
        (POWERFUL, "permisos de moderación"),
        (EQUAL, "debajo del tuyo"),
        (HIGH, "debajo del tuyo"),
    ] {
        let auto = on(json!([pick("rol", id)]));
        let text = run(&discord, &store, "rol-automatico", auto).await;
        assert!(text.contains(expected), "{id}: {text}");
        let panel = json!([string("Elegí"), pick("rol1", SAFE), pick("rol2", id)]);
        let text = run(&discord, &store, "panel-roles", panel).await;
        assert!(text.contains(expected), "{id}: {text}");
    }
    assert_eq!(store.get().await, Settings::default());
    assert!(discord.changes().is_empty());

    let auto = on(json!([pick("rol", SAFE)]));
    let text = run(&discord, &store, "rol-automatico", auto).await;
    assert!(text.starts_with("Listo."), "{text}");
    assert_eq!(store.get().await.auto_role, Some(RoleId::new(10)));
    run(&discord, &store, "rol-automatico", off()).await;
    assert_eq!(store.get().await.auto_role, None);
}

#[test]
fn the_bot_and_the_person_must_both_be_above_the_role() {
    let guild: PartialGuild = serde_json::from_value(respond("GET", "/guilds/42").1).unwrap();
    let (low, high) = ([RoleId::new(10)], [RoleId::new(30)]);
    let (person, owner) = (UserId::new(104), guild.owner_id);
    let offer =
        |actor, bot: &[RoleId]| roles::offerable(&guild, RoleId::new(25), actor, bot).is_ok();
    assert!(offer((person, &high), &high));
    assert!(offer((owner, &[]), &high));
    assert!(!offer((person, &low), &high));
    assert!(!offer((person, &[]), &high));
    assert!(!offer((person, &high), &low));
    assert!(!offer((owner, &[]), &[]));
}

#[tokio::test]
async fn panel_has_one_button_per_role_and_mentions_nobody() {
    let discord = Discord::start(respond).await;
    let (_folder, store) = Folder::new("panel");
    let options = json!([
        string("Elegí @everyone"),
        pick("rol1", SAFE),
        pick("rol2", SAFE)
    ]);
    let text = run(&discord, &store, "panel-roles", options).await;
    let changes = discord.changes();
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert!(changes[0].starts_with("POST /api/v10/channels/102/messages"));
    assert_eq!(changes[0].matches("\"custom_id\":\"rol:10\"").count(), 1);
    assert!(
        changes[0].contains("\"allowed_mentions\":{\"parse\":[]"),
        "{changes:?}"
    );
    assert!(!text.is_empty());
}

#[tokio::test]
async fn nothing_is_announced_as_saved_when_it_was_not() {
    let discord = Discord::start(respond).await;
    let store = Store::at(None, GUILD).unwrap();
    for (name, options) in [
        ("bienvenida", on(json!([channel("200")]))),
        ("rol-automatico", on(json!([pick("rol", SAFE)]))),
        ("despedida", off()),
    ] {
        let text = run(&discord, &store, name, options).await;
        assert!(text.contains("no puede guardar"), "{name}: {text}");
    }
}

#[test]
fn invalid_values_are_rejected_even_if_discord_sends_them() {
    let long = "x".repeat(1001);
    for (name, options) in [
        ("bienvenida", json!([])),
        ("bienvenida", on(json!([]))),
        ("bienvenida", on(json!([channel("200"), string(&long)]))),
        ("bienvenida", on(json!([channel("200"), string(" \\n ")]))),
        ("rol-automatico", on(json!([]))),
        ("panel-roles", json!([string("Elegí")])),
        ("panel-roles", json!([pick("rol1", SAFE)])),
        ("panel-roles", json!([string(&long), pick("rol1", SAFE)])),
        ("ajustes", off()),
    ] {
        assert_eq!(
            parse(&command(name, options.clone())),
            None,
            "{name} {options}"
        );
    }
}
