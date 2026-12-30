// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::{
    fake::{self, Discord},
    gateway::explain,
};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

const ACTIONS: [(CommunityAction, &str); 4] = [
    (CommunityAction::Poll, "encuesta"),
    (CommunityAction::Dice, "dado"),
    (CommunityAction::Coin, "moneda"),
    (CommunityAction::Pick, "elegir"),
];

fn command(action: CommunityAction, options: Value) -> CommandInteraction {
    let (_, name) = ACTIONS.iter().find(|(other, _)| *other == action).unwrap();
    fake::command(name, options, json!({}))
}

fn text(name: &str, value: &str) -> Value {
    json!({"name": name, "type": 3, "value": value})
}

fn number(name: &str, value: i64) -> Value {
    json!({"name": name, "type": 4, "value": value})
}

fn flag(value: bool) -> Value {
    json!({"name": "varias", "type": 5, "value": value})
}

/// Siempre entrega el mismo número.
fn constant(value: u32) -> impl FnMut() -> Option<u32> {
    move || Some(value)
}

fn local(action: CommunityAction, options: Value, source: impl FnMut() -> Option<u32>) -> String {
    match parse(&command(action, options), action).unwrap() {
        Request::Local(game) => play(&game, source),
        Request::Poll(_) => panic!("No se esperaba una encuesta"),
    }
}

/// Ejecuta un comando y devuelve el resultado y todos los pedidos que recibió Discord.
async fn run(
    status: u16,
    answer: Value,
    action: CommunityAction,
    options: Value,
) -> (serenity::Result<String>, Vec<String>, usize) {
    let requests = Arc::new(AtomicUsize::new(0));
    let counter = requests.clone();
    let discord = Discord::start(move |_: &str, _: &str| {
        counter.fetch_add(1, Ordering::SeqCst);
        (status, answer.clone())
    })
    .await;
    let result = super::run(&discord.http, &command(action, options), action).await;
    (result, discord.changes(), requests.load(Ordering::SeqCst))
}

fn sent(change: &str) -> Value {
    let body = change
        .strip_prefix("POST /api/v10/channels/102/messages ")
        .unwrap_or_else(|| panic!("{change}"));
    serde_json::from_str(body.trim_end()).unwrap()
}

#[tokio::test]
async fn a_poll_is_published_once_in_the_same_channel_without_mentions() {
    let poll = CommunityAction::Poll;
    let options = json!([
        text("pregunta", " ¿Jugamos \n hoy @everyone? "),
        text("opciones", "Sí | No|Tal   vez"),
        number("duracion", 48),
        flag(true)
    ]);
    let (result, changes, requests) = run(200, fake::message(), poll, options).await;
    let answer = result.unwrap();
    assert!(answer.contains("48 horas"), "{answer}");
    assert_eq!((changes.len(), requests), (1, 1), "{changes:?}");
    let body = sent(&changes[0]);
    assert_eq!(
        body["poll"],
        json!({
            "question": {"text": "¿Jugamos hoy @everyone?"},
            "answers": [
                {"poll_media": {"text": "Sí", "emoji": null}},
                {"poll_media": {"text": "No", "emoji": null}},
                {"poll_media": {"text": "Tal vez", "emoji": null}}
            ],
            "duration": 48, "allow_multiselect": true, "layout_type": null
        })
    );
    assert_eq!(body["allowed_mentions"]["parse"], json!([]));
    // Si Discord entrega dos veces la interacción, publica una sola encuesta.
    assert_eq!(body["nonce"], "9000000000000000000");
    assert_eq!(body["enforce_nonce"], true);
    // El texto de la persona solo aparece en la encuesta.
    assert!(body["content"].is_null(), "{body}");
}

#[tokio::test]
async fn poll_defaults_and_limits_reach_discord() {
    let poll = CommunityAction::Poll;
    let (question, answer) = ("ñ".repeat(300), "ñ".repeat(54));
    let ten: Vec<String> = (0..10).map(|n| format!("{n}{answer}")).collect();
    for (options, hours, count, multiple) in [
        (
            json!([text("opciones", "a|b"), text("pregunta", "¿?")]),
            24,
            2,
            false,
        ),
        (
            json!([
                text("pregunta", &question),
                text("opciones", &ten.join("|")),
                number("duracion", 768),
                flag(false)
            ]),
            768,
            10,
            false,
        ),
        (
            json!([
                text("pregunta", "a"),
                text("opciones", "a|b"),
                number("duracion", 1)
            ]),
            1,
            2,
            false,
        ),
    ] {
        let (result, changes, _) = run(200, fake::message(), poll, options).await;
        let answer = result.unwrap();
        assert_eq!(answer.contains("1 hora."), hours == 1, "{answer}");
        let body = sent(&changes[0]);
        assert_eq!(body["poll"]["duration"], hours);
        assert_eq!(body["poll"]["answers"].as_array().unwrap().len(), count);
        assert_eq!(body["poll"]["allow_multiselect"], multiple);
    }
}

#[tokio::test]
async fn network_failures_are_reported_and_not_retried() {
    for (status, expected) in [
        (400, "No pude confirmar"),
        (403, "Discord no me lo permitió"),
        (500, "No pude confirmar"),
    ] {
        let options = json!([text("pregunta", "a"), text("opciones", "a|b")]);
        let failure = json!({"code": 0, "message": "x"});
        let (result, changes, _) = run(status, failure, CommunityAction::Poll, options).await;
        assert!(
            explain(result.unwrap_err()).starts_with(expected),
            "{status}"
        );
        assert_eq!(changes.len(), 1, "{status}: {changes:?}");
    }
}

#[tokio::test]
async fn games_never_contact_discord() {
    for (action, options, expected) in [
        (CommunityAction::Dice, json!([]), "🎲 Dado de 6 caras: **"),
        (CommunityAction::Coin, json!([]), "🪙 Salió **"),
        (
            CommunityAction::Pick,
            json!([text("opciones", "a|b")]),
            "Entre 2 opciones, ",
        ),
    ] {
        let (result, _, requests) = run(200, fake::message(), action, options).await;
        let answer = result.unwrap();
        assert!(answer.starts_with(expected), "{answer}");
        assert_eq!(requests, 0, "{action:?}");
    }
}

#[test]
fn games_explain_their_result() {
    use CommunityAction::{Coin, Dice, Pick};
    let mut next = 0;
    let counting = || {
        next += 1;
        Some(next)
    };
    let options = json!([number("cantidad", 3), number("caras", 20)]);
    assert_eq!(
        local(Dice, options, counting),
        "🎲 3 dados de 20 caras: 2 + 3 + 4 = **9**"
    );
    let options = json!([number("caras", 1000)]);
    assert_eq!(
        local(Dice, options, constant(999)),
        "🎲 Dado de 1000 caras: **1000**"
    );
    assert_eq!(local(Coin, json!([]), constant(0)), "🪙 Salió **cara**.");
    assert_eq!(local(Coin, json!([]), constant(1)), "🪙 Salió **cruz**.");
    let options = json!([text("opciones", "pizza | empanadas | asado")]);
    assert_eq!(
        local(Pick, options, constant(1)),
        "Entre 3 opciones, salió **empanadas**."
    );
    // La respuesta más larga entra en un mensaje junto con el pie.
    let options = json!([number("cantidad", 20), number("caras", 1000)]);
    assert!(local(Dice, options, constant(999)).chars().count() < 1000);
}

#[test]
fn a_broken_random_source_gives_no_result() {
    for (action, options) in [
        (CommunityAction::Dice, json!([])),
        (CommunityAction::Coin, json!([])),
        (CommunityAction::Pick, json!([text("opciones", "a|b")])),
    ] {
        assert_eq!(local(action, options, || None), NO_RANDOM, "{action:?}");
    }
}

#[tokio::test]
async fn invalid_options_are_rejected_without_contacting_discord() {
    use CommunityAction::{Coin, Dice, Pick, Poll};
    let (question, list) = (text("pregunta", "a"), text("opciones", "a|b"));
    let eleven = "a|b|c|d|e|f|g|h|i|j|k";
    let twenty_one: Vec<String> = (0..21).map(|n| n.to_string()).collect();
    let poll = |list: &str| json!([question, text("opciones", list)]);
    let mut cases = vec![
        // Faltan datos obligatorios.
        (Poll, json!([])),
        (Poll, json!([question])),
        (Poll, json!([list])),
        (Pick, json!([])),
        // Textos vacíos o más largos que lo registrado, aunque se acorten después.
        (Poll, json!([text("pregunta", " \n "), list])),
        (Poll, json!([text("pregunta", &"x".repeat(301)), list])),
        (Poll, json!([text("pregunta", &" ".repeat(301)), list])),
        (
            Pick,
            json!([text("opciones", &format!("a|b{}", " ".repeat(1000)))]),
        ),
        // Listas que no sirven para elegir.
        (Poll, poll("a")),
        (Poll, poll("a|")),
        (Poll, poll("a|A")),
        (Poll, poll("Sí|Sí\u{200d}")),
        (Poll, poll("Sí|No|\u{200d}")),
        (Pick, json!([text("opciones", "Sí|Sí \u{200d}")])),
        (Poll, poll(eleven)),
        (Poll, poll(&format!("a|{}", "x".repeat(56)))),
        (Pick, json!([text("opciones", "a")])),
        (Pick, json!([text("opciones", "a|b|a")])),
        (Pick, json!([text("opciones", &twenty_one.join("|"))])),
        (
            Pick,
            json!([text("opciones", &format!("a|{}", "x".repeat(101)))]),
        ),
        // Un tipo distinto del registrado.
        (Poll, json!([question, number("opciones", 1)])),
        (Poll, json!([question, list, text("duracion", "24")])),
        (Poll, json!([question, list, text("varias", "true")])),
        (Dice, json!([{"name": "caras", "type": 10, "value": 6.0}])),
        (Dice, json!([{"name": "caras", "type": 1, "options": []}])),
    ];
    for hours in [0, -1, 769, 65_536 + 24, i64::MAX] {
        cases.push((Poll, json!([question, list, number("duracion", hours)])));
    }
    for (name, value) in [
        ("caras", 1),
        ("caras", 1001),
        ("cantidad", 0),
        ("cantidad", 21),
    ] {
        cases.push((Dice, json!([number(name, value)])));
    }
    // Opciones repetidas, desconocidas o de otro comando.
    let every = [
        question.clone(),
        list.clone(),
        number("duracion", 24),
        flag(true),
        number("caras", 6),
        number("cantidad", 1),
        number("otro", 1),
    ];
    for (action, valid) in [
        (Poll, &every[..4]),
        (Dice, &every[4..6]),
        (Coin, &every[..0]),
        (Pick, &every[1..2]),
    ] {
        parse(&command(action, json!(valid)), action).unwrap();
        for extra in &every {
            let mut options = valid.to_vec();
            options.push(extra.clone());
            cases.push((action, json!(options)));
        }
    }
    for (action, options) in cases {
        let (result, _, requests) = run(200, fake::message(), action, options.clone()).await;
        let answer = result.unwrap();
        let rejected = ["Revisá", "Escribí", "Hay ", "Cada "];
        assert!(
            rejected.iter().any(|start| answer.starts_with(start)),
            "{action:?} {options}: {answer}"
        );
        assert_eq!(requests, 0, "{action:?} {options}");
    }
}

#[test]
fn unusable_lists_explain_how_to_fix_them() {
    let pick = CommunityAction::Pick;
    let long = format!("a|{}", "x".repeat(101));
    for (list, expected) in [
        ("a||b", "Hay una opción vacía"),
        ("a|A", "Hay opciones repetidas"),
        ("Sí|Sí\u{200d}", "Hay opciones repetidas"),
        ("a|\u{200d}", "Hay una opción vacía"),
        ("a", "Escribí entre 2 y 20 opciones"),
        (long.as_str(), "Cada opción admite hasta 100 caracteres"),
    ] {
        let options = json!([text("opciones", list)]);
        let reason = parse(&command(pick, options), pick).unwrap_err();
        assert!(reason.starts_with(expected), "{list}: {reason}");
    }
}

#[test]
fn registered_options_match_what_is_accepted() {
    for (action, _) in ACTIONS {
        let registered = json!(options(action));
        let registered = registered.as_array().unwrap();
        for option in registered {
            let description = option["description"].as_str().unwrap();
            assert!(description.chars().count() <= 100, "{description}");
        }
        // Discord exige que las opciones obligatorias vayan primero.
        assert!(registered.is_sorted_by_key(|option| option["required"] != true));
        for limit in ["min_value", "max_value"] {
            let sent: Vec<Value> = registered
                .iter()
                .filter_map(|option| {
                    let name = option["name"].as_str().unwrap();
                    match (name, option["type"].as_u64().unwrap()) {
                        ("opciones", _) => Some(text(name, "a|b")),
                        (_, 3) => Some(text(name, "a")),
                        (_, 4) => Some(number(name, option[limit].as_i64().unwrap())),
                        _ => None,
                    }
                })
                .collect();
            assert!(
                parse(&command(action, json!(sent)), action).is_ok(),
                "{sent:?}"
            );
        }
    }
}
