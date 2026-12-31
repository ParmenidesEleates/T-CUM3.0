// SPDX-License-Identifier: AGPL-3.0-only
//! Las acciones se prueban contra un Discord simulado en un puerto local.
use super::*;
use crate::{
    fake::{self, Discord, Respond, member, role},
    gateway::explain,
    translate::tests::GUILD,
};
use serde_json::Value;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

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
        ("GET", "/guilds/42/bans/302") => (404, json!({"code": 10026, "message": "x"})),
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
    run_against(respond, command).await
}

async fn run_against(respond: impl Respond, command: CommandInteraction) -> (String, Vec<String>) {
    let discord = Discord::start(respond).await;
    let text = super::run(&discord.http, &command, GUILD, None).await;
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

/// Cambia una sola respuesta del servidor simulado.
fn except(path: &'static str, status: u16, answer: Value) -> impl Respond {
    move |method, requested| {
        if method == "GET" && requested == path {
            (status, answer.clone())
        } else {
            respond(method, requested)
        }
    }
}

#[tokio::test]
async fn hierarchy_uses_the_current_roles_of_the_moderator() {
    // El comando todavía trae el rol 20, pero la persona ya no lo tiene.
    let demoted = member(MODERATOR, "10");
    let respond = except("/guilds/42/members/104", 200, demoted);
    let (text, changes) = run_against(respond, command("banear", json!([person(MEMBER)]))).await;
    assert!(text.starts_with("No podés moderar"), "{text}");
    assert!(changes.is_empty(), "{changes:?}");
}

#[tokio::test]
async fn a_moderator_who_left_cannot_act() {
    for target in [MEMBER, ABSENT] {
        let gone = json!({"code": 10007, "message": "x"});
        let respond = except("/guilds/42/members/104", 404, gone);
        let (text, changes) =
            run_against(respond, command("banear", json!([person(target)]))).await;
        assert!(text.starts_with("No pude confirmar"), "{target}: {text}");
        assert!(changes.is_empty(), "{target}: {changes:?}");
    }
}

#[tokio::test]
async fn unknown_roles_block_the_action() {
    let unknown = member(MEMBER, "999");
    let respond = except("/guilds/42/members/300", 200, unknown);
    let (text, changes) = run_against(respond, command("banear", json!([person(MEMBER)]))).await;
    assert!(text.starts_with("No podés moderar"), "{text}");
    assert!(changes.is_empty(), "{changes:?}");
}

#[tokio::test]
async fn only_an_unknown_member_counts_as_absent() {
    // Hacen falta el 404 y ese código para saber que la persona está fuera del servidor.
    let absent = json!({"code": 10007, "message": "x"});
    for (status, answer) in [
        (404, json!({"code": 10004, "message": "x"})),
        (404, json!({"code": 0, "message": "404: Not Found"})),
        (404, Value::Null),
        (400, absent.clone()),
        (403, absent.clone()),
        (500, absent),
    ] {
        let respond = except("/guilds/42/members/300", status, answer.clone());
        let (text, changes) =
            run_against(respond, command("banear", json!([person(MEMBER)]))).await;
        let expected = if status == 403 {
            "Discord no me lo permitió"
        } else {
            "No pude confirmar"
        };
        assert!(text.starts_with(expected), "{status} {answer}: {text}");
        assert!(changes.is_empty(), "{status} {answer}: {changes:?}");
    }
}

#[tokio::test]
async fn the_owner_is_protected_even_if_reported_absent() {
    let absent = json!({"code": 10007, "message": "x"});
    let respond = except("/guilds/42/members/1", 404, absent);
    let (text, changes) = run_against(respond, command("banear", json!([person(OWNER)]))).await;
    assert!(text.starts_with("No podés moderar"), "{text}");
    assert!(changes.is_empty(), "{changes:?}");
}

#[tokio::test]
async fn only_an_unknown_ban_counts_as_not_banned() {
    for (status, code, expected) in [
        (404, 10004, "No pude confirmar"),
        (400, 10026, "No pude confirmar"),
        (403, 10026, "Discord no me lo permitió"),
        (500, 10026, "No pude confirmar"),
    ] {
        let respond = move |method: &str, path: &str| match (method, path) {
            ("DELETE", "/guilds/42/bans/300") => (status, json!({"code": code, "message": "x"})),
            _ => respond(method, path),
        };
        let (text, _) = run_against(respond, command("desbanear", json!([person(MEMBER)]))).await;
        assert!(text.starts_with(expected), "{status} {code}: {text}");
    }
}

#[tokio::test]
async fn invalid_options_are_rejected_before_contacting_discord() {
    let text = |name: &str, value: &str| json!({"name": name, "type": 3, "value": value});
    let long = text("motivo", &"x".repeat(301));
    let (user, minutes) = (person(MEMBER), number("tiempo", 5));
    let (days, amount) = (number("borrar", 1), number("cantidad", 5));
    let mut cases = vec![
        // Faltan datos obligatorios.
        ("silenciar", json!([user])),
        ("silenciar", json!([minutes])),
        ("banear", json!([])),
        ("limpiar", json!([])),
        // Valores que el registro no ofrece.
        ("silenciar", json!([user, number("tiempo", 0)])),
        ("silenciar", json!([user, number("tiempo", 7)])),
        (
            "silenciar",
            json!([user, number("tiempo", 28 * 24 * 60 + 1)]),
        ),
        ("banear", json!([user, number("borrar", -1)])),
        ("banear", json!([user, number("borrar", 2)])),
        ("banear", json!([user, number("borrar", 8)])),
        ("limpiar", json!([number("cantidad", 0)])),
        ("limpiar", json!([number("cantidad", 101)])),
        ("limpiar", json!([number("cantidad", i64::MIN)])),
        // Un tipo distinto del registrado, aunque el valor parezca válido.
        ("silenciar", json!([user, text("tiempo", "5")])),
        (
            "silenciar",
            json!([user, {"name": "tiempo", "type": 10, "value": 5.0}]),
        ),
        ("expulsar", json!([text("persona", MEMBER)])),
        (
            "expulsar",
            json!([{"name": "persona", "type": 9, "value": MEMBER}]),
        ),
        ("expulsar", json!([user, number("motivo", 1)])),
        (
            "expulsar",
            json!([{"name": "persona", "type": 1, "options": [user]}]),
        ),
        // Discord no envió los datos de esa persona.
        ("banear", json!([person("999")])),
        // Un comando que este módulo no ofrece.
        ("ping", json!([])),
    ];
    for (name, valid) in [
        ("silenciar", vec![&user, &minutes]),
        ("desilenciar", vec![&user]),
        ("expulsar", vec![&user]),
        ("banear", vec![&user, &days]),
        ("desbanear", vec![&user]),
        ("limpiar", vec![&amount, &user]),
    ] {
        let with = |extra: &Value| {
            let mut options = valid.clone();
            options.push(extra);
            json!(options)
        };
        // Opciones desconocidas o que pertenecen a otro comando.
        for extra in [&minutes, &days, &amount, &number("otro", 1)] {
            if !valid.contains(&extra) {
                cases.push((name, with(extra)));
            }
        }
        // Opciones repetidas, con el mismo valor o con otro.
        for option in &valid {
            cases.push((name, with(option)));
        }
        cases.push((name, with(&person(PEER))));
        let mut reasons = valid.clone();
        let (first, second) = (text("motivo", "a"), text("motivo", "b"));
        reasons.extend([&first, &second]);
        cases.push((name, json!(reasons)));
        cases.push((name, with(&long)));
    }

    let requests = Arc::new(AtomicUsize::new(0));
    let counter = requests.clone();
    let discord = Discord::start(move |method: &str, path: &str| {
        counter.fetch_add(1, Ordering::SeqCst);
        respond(method, path)
    })
    .await;
    for (name, options) in cases {
        let command = command(name, options.clone());
        let text = super::run(&discord.http, &command, GUILD, None).await;
        assert_eq!(
            text.unwrap_or_else(explain),
            "Revisá los datos del comando.",
            "{name} {options}"
        );
        assert_eq!(requests.load(Ordering::SeqCst), 0, "{name} {options}");
    }
}

#[test]
fn every_registered_choice_is_accepted() {
    for (name, option, others) in [
        ("silenciar", "tiempo", vec![person(MEMBER)]),
        ("banear", "borrar", vec![person(MEMBER)]),
    ] {
        let registered = json!(options(name));
        let choices = registered
            .as_array()
            .unwrap()
            .iter()
            .find(|registered| registered["name"] == option)
            .and_then(|option| option["choices"].as_array())
            .unwrap();
        assert!(!choices.is_empty());
        for choice in choices {
            let mut sent = others.clone();
            sent.push(number(option, choice["value"].as_i64().unwrap()));
            assert!(
                parse(&command(name, json!(sent))).is_some(),
                "{name} {choice}"
            );
        }
    }
    for amount in [1, 100] {
        let sent = json!([number("cantidad", amount), person(MEMBER)]);
        assert!(parse(&command("limpiar", sent)).is_some(), "{amount}");
    }
    let longest = json!({"name": "motivo", "type": 3, "value": "ñ".repeat(300)});
    assert!(parse(&command("expulsar", json!([longest, person(MEMBER)]))).is_some());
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
    assert!(!outranks(&guild, (owner, &high), (owner, &[])));
    // Un rol desconocido puede ser el más alto. No alcanza con ignorarlo.
    let unknown = [RoleId::new(10), RoleId::new(999)];
    assert!(!outranks(&guild, (a, &high), (b, &unknown)));
    assert!(!outranks(&guild, (a, &unknown), (b, &[])));
    assert!(outranks(&guild, (owner, &[]), (b, &unknown)));
}

#[test]
fn discord_orders_roles_in_the_same_position_by_id() {
    let answer = fake::guild(&[role("42", 0, 0), role("10", 3, 0), role("20", 3, 0)]);
    let guild: PartialGuild = serde_json::from_value(answer).unwrap();
    let (older, newer) = ([RoleId::new(10)], [RoleId::new(20)]);
    let (a, b) = (UserId::new(104), UserId::new(300));
    assert!(outranks(&guild, (a, &older), (b, &newer)));
    assert!(!outranks(&guild, (a, &newer), (b, &older)));
}

/// Registro activo en una carpeta propia.
async fn recording(dir: &fake::TestDir) -> HistoryStore {
    use bot_application::history::Rules;
    let store = HistoryStore::open(dir, GUILD, [7; 32]).unwrap();
    let change = store.change(|h| {
        h.configure(Rules {
            enabled: true,
            ..Rules::default()
        })
    });
    change.await.unwrap().unwrap();
    store
}

async fn recorded(
    respond: impl Respond,
    store: &HistoryStore,
    command: &CommandInteraction,
) -> (String, Vec<String>) {
    let discord = Discord::start(respond).await;
    let text = super::run(&discord.http, command, GUILD, Some(store)).await;
    (text.unwrap(), discord.changes())
}

async fn outcomes(store: &HistoryStore) -> Vec<Outcome> {
    let all = |h: &bot_application::history::History| {
        h.entries().1.iter().map(|case| case.outcome).collect()
    };
    store.read(all).await
}

#[tokio::test]
async fn every_result_is_recorded_once() {
    let dir = fake::TestDir::new("sanciones");
    let store = recording(&dir).await;
    let mut event = 9_000_000_000_000_000_000_u64;
    let mut order = |name: &str, target: &str| {
        let mut command = command(name, json!([person(target)]));
        event += 1;
        command.id = event.into();
        command
    };
    let ban = order("banear", MEMBER);
    let (text, changes) = recorded(respond, &store, &ban).await;
    assert!(
        text.contains("Baneaste") && text.contains("Caso `1`"),
        "{text}"
    );
    assert_eq!(changes.len(), 1);
    // El mismo pedido no vuelve a actuar.
    let (text, changes) = recorded(respond, &store, &ban).await;
    assert!(text.contains("No repetí la acción"), "{text}");
    assert!(changes.is_empty());

    let (text, _) = recorded(respond, &store, &order("expulsar", MEMBER)).await;
    assert!(
        text.contains("no me lo permitió") && text.contains("rechazada"),
        "{text}"
    );
    let (text, _) = recorded(respond, &store, &order("desbanear", ABSENT)).await;
    assert!(
        text.contains("no está baneada") && text.contains("Caso `3`"),
        "{text}"
    );
    // Un error del servidor no dice si la acción ocurrió.
    let lost = |method: &str, path: &str| match method {
        "PUT" => (502, json!({})),
        _ => respond(method, path),
    };
    let (text, _) = recorded(lost, &store, &order("banear", MEMBER)).await;
    assert!(text.contains("/caso rectificar caso:4"), "{text}");
    let expected = [
        Outcome::Done,
        Outcome::Failed,
        Outcome::Failed,
        Outcome::Uncertain,
    ];
    assert_eq!(outcomes(&store).await, expected);

    // Lo que se rechaza antes de llegar a Discord no es una sanción.
    let (_, changes) = recorded(respond, &store, &order("banear", OWNER)).await;
    assert!(changes.is_empty());
    let mut none = order("limpiar", MEMBER);
    none.data.options = command("limpiar", json!([number("cantidad", 5), person(ABSENT)]))
        .data
        .options;
    recorded(respond, &store, &none).await;
    assert_eq!(outcomes(&store).await.len(), 4);
}

#[tokio::test]
async fn a_full_disk_stops_the_action_before_but_not_its_result_after() {
    let dir = fake::TestDir::new("sanciones-disco");
    let store = recording(&dir).await;
    let block = dir.join("historial-42.tmp");
    std::fs::create_dir(&block).unwrap();
    let ban = command("banear", json!([person(MEMBER)]));
    let (text, changes) = recorded(respond, &store, &ban).await;
    assert!(text.starts_with("**No hice la acción"), "{text}");
    assert!(changes.is_empty() && outcomes(&store).await.is_empty());

    // El disco se llena mientras Discord ejecuta la acción.
    std::fs::remove_dir(&block).unwrap();
    let blocked = block.clone();
    let filling = move |method: &str, path: &str| {
        if method == "PUT" {
            std::fs::create_dir(&blocked).unwrap();
        }
        respond(method, path)
    };
    let (text, changes) = recorded(filling, &store, &ban).await;
    assert_eq!(changes.len(), 1);
    assert!(
        text.contains("Baneaste") && text.contains("No repitas"),
        "{text}"
    );
    assert_eq!(outcomes(&store).await, [Outcome::Done]);
    let restarted = HistoryStore::open(&dir, GUILD, [7; 32]).unwrap();
    assert_eq!(outcomes(&restarted).await, [Outcome::Uncertain]);
}

#[tokio::test]
async fn nothing_is_written_while_the_record_is_off() {
    let dir = fake::TestDir::new("sanciones-apagado");
    let store = HistoryStore::open(&dir, GUILD, [7; 32]).unwrap();
    let ban = command("banear", json!([person(MEMBER)]));
    let (text, changes) = recorded(respond, &store, &ban).await;
    assert_eq!(changes.len(), 1);
    assert!(!text.contains("Caso"), "{text}");
    assert_eq!(std::fs::read_dir(&*dir).unwrap().count(), 0);
}

#[tokio::test]
async fn every_ban_carries_a_mark_that_the_reason_cannot_replace() {
    let fake = json!({"name": "motivo", "type": 3, "value": "spam [cum:7]"});
    let (_, changes) = run(command("banear", json!([person(MEMBER), fake]))).await;
    assert!(
        changes[0].ends_with("%5Bcum%3A7%5D%20%5Bcum%3A9000000000000000000%5D"),
        "{changes:?}"
    );
    assert_eq!(marker(&mark("a [cum:7]", 8)), Some(8));
    for reason in [
        "",
        "spam",
        "[cum:7]",
        " [cum:0]",
        " [cum:07]",
        " [cum:+7]",
        " [cum:7] x",
    ] {
        assert_eq!(marker(reason), None, "{reason}");
    }
}

#[tokio::test]
async fn banning_twice_does_not_touch_the_current_ban() {
    let current = json!({"reason": null, "user": {"id": ABSENT, "username": "sample"}});
    let respond = except("/guilds/42/bans/302", 200, current);
    let ban = || command("banear", json!([person(ABSENT)]));
    let (text, changes) = run_against(respond, ban()).await;
    assert!(text.contains("ya está baneada"), "{text}");
    assert!(changes.is_empty(), "{changes:?}");
    // Un 404 con otro código no demuestra que falte el baneo.
    let other = json!({"code": 10004, "message": "x"});
    let respond = except("/guilds/42/bans/302", 404, other);
    let (text, changes) = run_against(respond, ban()).await;
    assert!(text.starts_with("No pude confirmar"), "{text}");
    assert!(changes.is_empty(), "{changes:?}");
}
