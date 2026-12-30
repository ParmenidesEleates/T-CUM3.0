// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::{
    fake::{self, Discord, Respond, TestDir, member, role},
    gateway::explain,
    translate::tests::GUILD,
};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

const SAFE: &str = "10";
const EQUAL: &str = "20";
const HIGH: &str = "30";
const OTHER: &str = "13";
const POWERFUL: &str = "11";
const MANAGED: &str = "12";
const ACTOR: &str = "/guilds/42/members/104";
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
                role(OTHER, 3, 0),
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
        ("GET", ACTOR) => (200, member("104", EQUAL)),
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
    let roles: serde_json::Map<String, Value> = ["42", SAFE, OTHER, EQUAL, HIGH, POWERFUL, MANAGED]
        .iter()
        .map(|id| ((*id).to_owned(), role(id, 1, 0)))
        .collect();
    // El 204 es de voz y el 205 es de anuncios.
    let channels: serde_json::Map<String, Value> = [
        ("200", 0),
        ("201", 0),
        ("202", 0),
        ("203", 0),
        ("204", 2),
        ("205", 5),
    ]
    .iter()
    .map(|(id, kind)| {
        let channel = json!({"id": id, "type": kind, "name": "canal", "permissions": "0"});
        ((*id).to_owned(), channel)
    })
    .collect();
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

fn number(name: &str, value: i64) -> Value {
    json!({"name": name, "type": 4, "value": value})
}

/// Ajustes en una carpeta exclusiva, que se borra al soltar el primer valor.
fn new_store(label: &str) -> (TestDir, Store) {
    let dir = TestDir::new(label);
    let store = Store::at(Some(&dir), GUILD).unwrap();
    (dir, store)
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
async fn each_store_starts_without_inherited_settings() {
    let (dir, first) = new_store("aislados");
    let change = first.change(|settings| settings.auto_role = Some(RoleId::new(10)));
    change.await.unwrap();
    let (_other, second) = new_store("aislados");
    assert_eq!(second.get().await, Settings::default());
    // El primero sí quedó en el disco, así que la carpeta es la que los separa.
    let reopened = Store::at(Some(&dir), GUILD).unwrap();
    assert_eq!(reopened.get().await.auto_role, Some(RoleId::new(10)));
}

#[tokio::test]
async fn notices_are_saved_previewed_and_disabled() {
    let discord = Discord::start(respond).await;
    let (_dir, store) = new_store("avisos");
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
    let (_dir, store) = new_store("saludos");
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
    let (_dir, store) = new_store("canales");
    for id in ["201", "202"] {
        let text = run(&discord, &store, "bienvenida", on(json!([channel(id)]))).await;
        assert!(text.starts_with("No puedo escribir"), "{id}: {text}");
    }
    assert_eq!(store.get().await, Settings::default());
}

#[tokio::test]
async fn unsafe_roles_are_never_configured_or_offered() {
    let discord = Discord::start(respond).await;
    let (_dir, store) = new_store("roles");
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
    let (_dir, store) = new_store("panel");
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

#[tokio::test]
async fn invalid_options_are_rejected_without_any_effect() {
    let long = "x".repeat(1001);
    let mut cases = vec![
        // Faltan datos obligatorios.
        ("bienvenida", json!([])),
        ("bienvenida", on(json!([]))),
        ("bienvenida", on(json!([string("Hola")]))),
        ("rol-automatico", on(json!([]))),
        ("cumple-avisos", on(json!([channel("200")]))),
        ("cumple-avisos", on(json!([number("zona", 0)]))),
        ("panel-roles", json!([])),
        ("panel-roles", json!([string("Elegí")])),
        ("panel-roles", json!([pick("rol1", SAFE)])),
        ("panel-roles", json!([string("Elegí"), pick("rol2", SAFE)])),
        // Textos vacíos o más largos que lo registrado, aunque se acorten después.
        ("bienvenida", on(json!([channel("200"), string(&long)]))),
        ("bienvenida", on(json!([channel("200"), string(" \\n ")]))),
        (
            "bienvenida",
            on(json!([channel("200"), string(&"\\n".repeat(501))])),
        ),
        ("panel-roles", json!([string(&long), pick("rol1", SAFE)])),
        // Canales de un tipo que no se ofrece o sin datos.
        ("despedida", on(json!([channel("204")]))),
        ("despedida", on(json!([channel("999")]))),
        ("rol-automatico", on(json!([pick("rol", "999")]))),
        // Un tipo distinto del registrado, aunque el valor parezca válido.
        (
            "bienvenida",
            on(json!([{"name": "canal", "type": 3, "value": "200"}])),
        ),
        (
            "rol-automatico",
            on(json!([{"name": "rol", "type": 9, "value": SAFE}])),
        ),
        (
            "panel-roles",
            json!([string("Elegí"), {"name": "rol1", "type": 9, "value": SAFE}]),
        ),
        // Los nombres cuentan aunque el tipo coincida.
        ("bienvenida", on(json!([pick("canal", SAFE)]))),
        (
            "bienvenida",
            on(json!([{"name": "otro", "type": 7, "value": "200"}])),
        ),
        ("rol-automatico", on(json!([pick("rol1", SAFE)]))),
        ("panel-roles", json!([string("Elegí"), pick("rol", SAFE)])),
        // Subcomandos ausentes, repetidos, desconocidos o de más.
        ("bienvenida", json!([channel("200")])),
        (
            "bienvenida",
            json!([on(json!([channel("200")]))[0], off()[0]]),
        ),
        ("bienvenida", json!([off()[0], off()[0]])),
        (
            "bienvenida",
            json!([{"name": "otro", "type": 1, "options": [channel("200")]}]),
        ),
        (
            "bienvenida",
            json!([{"name": "desactivar", "type": 2, "options": [off()[0]]}]),
        ),
        (
            "bienvenida",
            json!([{"name": "desactivar", "type": 1, "options": [channel("200")]}]),
        ),
        (
            "panel-roles",
            on(json!([string("Elegí"), pick("rol1", SAFE)])),
        ),
        ("panel-roles", off()),
        ("ajustes", off()),
        ("ajustes", json!([string("Hola")])),
        // Comandos que este módulo no ofrece.
        ("ping", json!([])),
        ("ping", off()),
        ("ping", on(json!([channel("200")]))),
    ];
    for zone in [-12, 14, 300, i64::MIN] {
        let options = json!([channel("200"), number("zona", zone)]);
        cases.push(("cumple-avisos", on(options)));
    }
    for hour in [-1, 24, 256] {
        let options = json!([channel("200"), number("zona", 0), number("hora", hour)]);
        cases.push(("cumple-avisos", on(options)));
    }
    for name in ["rol", "rol0", "rol01", "rol11", "otro"] {
        let options = json!([string("Elegí"), pick("rol1", SAFE), pick(name, SAFE)]);
        cases.push(("panel-roles", options));
    }

    // Opciones repetidas o de otro comando, agregadas a un pedido válido.
    let every = [
        channel("200"),
        string("Hola {personas}"),
        number("zona", 0),
        number("hora", 9),
        pick("rol", SAFE),
        pick("rol1", SAFE),
        number("otro", 1),
    ];
    for (name, valid) in [
        ("bienvenida", &every[..2]),
        ("despedida", &every[..2]),
        ("cumple-avisos", &every[..4]),
        ("rol-automatico", &every[4..5]),
    ] {
        for extra in &every {
            let mut options = valid.to_vec();
            options.push(extra.clone());
            cases.push((name, on(json!(options))));
        }
    }
    let panel = [string("Elegí"), pick("rol1", SAFE), pick("rol2", SAFE)];
    for extra in panel.iter().chain(&every) {
        let mut options = panel.to_vec();
        options.push(extra.clone());
        cases.push(("panel-roles", json!(options)));
    }
    // Un valor correcto no corrige uno anterior inválido.
    let zones = json!([channel("200"), number("zona", 99), number("zona", 0)]);
    cases.push(("cumple-avisos", on(zones)));

    let requests = Arc::new(AtomicUsize::new(0));
    let counter = requests.clone();
    let discord = Discord::start(move |method: &str, path: &str| {
        counter.fetch_add(1, Ordering::SeqCst);
        respond(method, path)
    })
    .await;
    let (_dir, store) = new_store("rechazos");
    assert_eq!(store.get().await, Settings::default());
    let notice = |id| {
        Some(Notice {
            channel: ChannelId::new(id),
            text: "Antes".into(),
        })
    };
    store
        .change(|settings| {
            settings.welcome = notice(203);
            settings.farewell = notice(203);
            settings.auto_role = Some(RoleId::new(10));
        })
        .await
        .unwrap();
    let before = store.get().await;
    for (name, options) in cases {
        let text = run(&discord, &store, name, options.clone()).await;
        assert_eq!(text, "Revisá los datos del comando.", "{name} {options}");
        assert_eq!(requests.load(Ordering::SeqCst), 0, "{name} {options}");
        assert_eq!(store.get().await, before, "{name} {options}");
    }
}

#[test]
fn everything_the_catalog_offers_is_accepted() {
    let accepts = |name: &str, options: Value| {
        let change = parse(&command(name, options.clone()));
        change.unwrap_or_else(|| panic!("{name} {options}"))
    };
    let longest = "ñ".repeat(1000);
    for name in ["bienvenida", "despedida"] {
        // Texto y anuncios, en cualquier orden.
        let options = on(json!([string(&longest), channel("205")]));
        let expected = Change::Enable(ChannelId::new(205), Some(longest.clone()));
        assert_eq!(accepts(name, options), expected);
    }
    for name in ["bienvenida", "despedida", "cumple-avisos", "rol-automatico"] {
        assert_eq!(accepts(name, off()), Change::Disable);
    }

    let registered = json!(options("cumple-avisos"));
    let zones = registered[0]["options"][1]["choices"].as_array().unwrap();
    assert_eq!(zones.len(), 25);
    for zone in zones {
        let zone = zone["value"].as_i64().unwrap();
        for hour in [0, 23] {
            let sent = json!([channel("200"), number("zona", zone), number("hora", hour)]);
            let Change::Greet {
                offset, hour: at, ..
            } = accepts("cumple-avisos", on(sent))
            else {
                panic!("Se esperaba un saludo");
            };
            assert_eq!((i64::from(offset), at.map(i64::from)), (zone, Some(hour)));
        }
    }

    // Todas las opciones del panel. El rol repetido produce un solo botón.
    let registered = json!(options("panel-roles"));
    let names = registered.as_array().unwrap().iter().skip(1);
    let mut sent = vec![string("Elegí")];
    for (index, option) in names.enumerate() {
        let id = if index == 1 { POWERFUL } else { SAFE };
        sent.push(pick(option["name"].as_str().unwrap(), id));
    }
    assert_eq!(sent.len(), 11);
    let expected = vec![RoleId::new(10), RoleId::new(11)];
    assert_eq!(
        accepts("panel-roles", json!(sent)),
        Change::Panel("Elegí".into(), expected)
    );
}

/// Discord simulado que cuenta las consultas sobre quien usa el comando.
async fn counting(respond: impl Respond) -> (Discord, Arc<AtomicUsize>) {
    let queries = Arc::new(AtomicUsize::new(0));
    let counter = queries.clone();
    let discord = Discord::start(move |method: &str, path: &str| {
        if path == ACTOR {
            counter.fetch_add(1, Ordering::SeqCst);
        }
        respond(method, path)
    })
    .await;
    (discord, queries)
}

fn role_requests() -> [(&'static str, Value); 2] {
    [
        ("rol-automatico", on(json!([pick("rol", SAFE)]))),
        ("panel-roles", json!([string("Elegí"), pick("rol1", SAFE)])),
    ]
}

#[tokio::test]
async fn roles_are_not_handed_out_without_the_current_roles_of_the_person() {
    let (_dir, store) = new_store("actor");
    let failure = |code: i64| json!({"code": code, "message": "x"});
    for (status, answer, expected) in [
        // El comando todavía trae el rol 20, pero la persona ya no lo tiene.
        (200, member("104", SAFE), "debajo del tuyo"),
        (200, member("104", "999"), "debajo del tuyo"),
        (200, Value::Null, "No pude confirmar"),
        (404, failure(10007), "No pude confirmar"),
        (403, failure(50001), "Discord no me lo permitió"),
        (500, Value::Null, "No pude confirmar"),
    ] {
        let sent = answer.clone();
        let discord = Discord::start(move |method: &str, path: &str| {
            if path == ACTOR {
                (status, sent.clone())
            } else {
                respond(method, path)
            }
        })
        .await;
        for (name, options) in role_requests() {
            let text = run(&discord, &store, name, options).await;
            assert!(text.contains(expected), "{name} {status} {answer}: {text}");
            assert!(discord.changes().is_empty(), "{name} {status} {answer}");
            assert_eq!(store.get().await, Settings::default(), "{name} {status}");
        }
    }
}

#[tokio::test]
async fn the_person_is_queried_once_and_only_to_hand_out_roles() {
    let (discord, queries) = counting(respond).await;
    let (_dir, store) = new_store("consultas");
    for (name, options) in [
        ("bienvenida", on(json!([channel("200")]))),
        (
            "cumple-avisos",
            on(json!([channel("200"), number("zona", 0)])),
        ),
        ("rol-automatico", off()),
        ("ajustes", json!([])),
    ] {
        run(&discord, &store, name, options).await;
        assert_eq!(queries.load(Ordering::SeqCst), 0, "{name}");
    }

    let auto = on(json!([pick("rol", SAFE)]));
    let text = run(&discord, &store, "rol-automatico", auto).await;
    assert!(text.starts_with("Listo."), "{text}");
    assert_eq!(queries.swap(0, Ordering::SeqCst), 1);

    let panel = json!([string("Elegí"), pick("rol1", SAFE), pick("rol2", OTHER)]);
    let text = run(&discord, &store, "panel-roles", panel).await;
    assert!(text.starts_with("Publiqué"), "{text}");
    assert_eq!(queries.load(Ordering::SeqCst), 1);
    let changes = discord.changes();
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert!(changes[0].contains("rol:10") && changes[0].contains("rol:13"));
}

#[tokio::test]
async fn the_owner_can_hand_out_roles_without_having_any() {
    let (discord, _) = counting(|method: &str, path: &str| {
        let (status, mut answer) = respond(method, path);
        match path {
            "/guilds/42" => answer["owner_id"] = json!("104"),
            ACTOR => answer["roles"] = json!([]),
            _ => {}
        }
        (status, answer)
    })
    .await;
    let (_dir, store) = new_store("propietario");
    for (name, options) in role_requests() {
        let text = run(&discord, &store, name, options).await;
        assert!(
            text.starts_with("Listo.") || text.starts_with("Publiqué"),
            "{name}: {text}"
        );
    }
    assert_eq!(store.get().await.auto_role, Some(RoleId::new(10)));
}
