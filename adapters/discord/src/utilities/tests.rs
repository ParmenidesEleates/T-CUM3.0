// SPDX-License-Identifier: AGPL-3.0-only
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::*;
use crate::{
    fake::command,
    visibility::{
        tests::{HIDDEN_CHANNEL, OPEN, World},
        units as length,
    },
};

const GUILD: GuildId = GuildId::new(42);
/// 2027-01-15 08:00 UTC.
const NOW: i64 = 1_800_000_000;

fn text(name: &str, value: &str) -> Value {
    json!({"name": name, "type": 3, "value": value})
}

async fn ask(http: &Http, action: &str, options: Value) -> String {
    let channel =
        |id: u64| json!({"id": id.to_string(), "name": "x", "type": 0, "permissions": "0"});
    let resolved = json!({"channels": {"200": channel(OPEN), "201": channel(HIDDEN_CHANNEL)}});
    let options = json!([{"name": action, "type": 1, "options": options}]);
    let command = command("utilidad", options, resolved);
    let answer = run(http, GUILD, &command, NOW).await;
    assert!(length(&answer) < 950, "{answer}");
    answer
}

#[tokio::test]
async fn each_action_answers_without_the_network() {
    let http = Http::new("prueba");
    let convert = |value: f64, from: &str, to: &str| json!([{"name": "valor", "type": 10, "value": value}, text("de", from), text("a", to)]);
    for (action, options, expected) in [
        (
            "calcular",
            json!([text("expresion", "2 + 3 * (4 - 1)")]),
            "**11**",
        ),
        (
            "calcular",
            json!([text("expresion", "1/3")]),
            "≈ **0,333333333333333**",
        ),
        (
            "calcular",
            json!([text("expresion", "0,1 + 0,2")]),
            "= **0,3**",
        ),
        ("convertir", convert(1.0, "m", "ft"), "≈ **3,280839895**"),
        (
            "calcular",
            json!([text("expresion", "1/0")]),
            "dividir por cero",
        ),
        (
            "calcular",
            json!([text("expresion", "2 + @everyone")]),
            "No entendí el carácter 5",
        ),
        ("convertir", convert(1.5, "km", "m"), "**1500**"),
        (
            "convertir",
            convert(1.0, "km", "kg"),
            "miden cosas distintas",
        ),
        (
            "hora",
            json!([text("zona", "Japón")]),
            "2027-01-15 17:00 (UTC+09:00)",
        ),
        (
            "hora",
            json!([text("zona", "Narnia")]),
            "No conozco esa zona",
        ),
        (
            "color",
            json!([text("color", "#1E90FF")]),
            "RGB: 30, 144, 255",
        ),
        (
            "color",
            json!([text("color", "azulado")]),
            "No entendí el color",
        ),
    ] {
        let answer = ask(&http, action, options.clone()).await;
        assert!(answer.contains(expected), "{options}: {answer}");
    }
    assert_eq!(ask(&http, "hora", json!([])).await, INVALID);
}

#[tokio::test]
async fn clock_changes_are_explained() {
    let http = Http::new("prueba");
    let ask = async |date: &str, clock: &str, from: &str| {
        let options = json!([
            text("fecha", date),
            text("hora", clock),
            text("de", from),
            text("a", "+00:00")
        ]);
        ask(&http, "zona", options).await
    };
    let plain = ask("2027-06-10", "20:00", "argentina").await;
    assert!(
        plain.contains("**2027-06-10 23:00 (UTC+00:00)**"),
        "{plain}"
    );
    let missing = ask("2027-03-28", "02:30", "madrid").await;
    assert!(missing.contains("no existió ni va a existir"), "{missing}");
    let twice = ask("2027-10-31", "02:30", "madrid").await;
    assert!(
        twice.contains("2027-10-31 00:30") && twice.contains("2027-10-31 01:30"),
        "{twice}"
    );
    let unreviewed = ask("2035-01-01", "10:00", "madrid").await;
    assert!(unreviewed.contains("2024 a 2028"), "{unreviewed}");
}

#[tokio::test]
async fn hostile_expressions_answer_at_once() {
    let http = Http::new("prueba");
    let start = Instant::now();
    for hostile in [
        "(".repeat(200),
        "-".repeat(200),
        "9^".repeat(99) + "9",
        "9".repeat(200),
        "9".repeat(100_000),
        "(".repeat(100_000),
        "1/3".repeat(60),
        "🎂".repeat(100),
        "0^0 - 1e999 NaN inf".into(),
    ] {
        ask(&http, "calcular", json!([text("expresion", &hostile)])).await;
    }
    assert!(start.elapsed() < Duration::from_secs(2));
}

#[test]
fn random_numbers_respect_their_range() {
    let mut fixed = || Some(0);
    assert_eq!(
        random(-3, 4, 2, &mut fixed).unwrap(),
        "🎲 De -3 a 4: **-3, -3**"
    );
    for (min, max, count) in [
        (-MAX_RANDOM - 1, 1, 1),
        (1, MAX_RANDOM + 1, 1),
        (i64::MIN, i64::MAX, 1),
        (1, 2, 0),
        (1, 2, 21),
    ] {
        assert_eq!(random(min, max, count, &mut fixed).unwrap(), INVALID);
    }
    assert!(
        random(2, 1, 1, &mut fixed)
            .unwrap()
            .contains("no puede ser mayor")
    );
    assert!(random(-MAX_RANDOM, MAX_RANDOM, 20, &mut system_random()).is_some());
    assert_eq!(random(1, 2, 1, &mut || None), None);
}

#[tokio::test]
async fn a_link_is_only_given_for_a_message_the_person_can_see() {
    let world = World::new(Permissions::empty()).await;
    let http = &world.discord.http;
    let place = |id: u64| json!({"name": "canal", "type": 7, "value": id.to_string()});
    let link = |server: u64, channel: u64, message: u64| {
        let url = format!("https://discord.com/channels/{server}/{channel}/{message}");
        text("mensaje", &url)
    };
    let found = "https://discord.com/channels/42/200/500";
    for options in [
        json!([text("mensaje", "500"), place(OPEN)]),
        json!([link(42, OPEN, 500)]),
    ] {
        assert_eq!(ask(http, "enlace", options).await, found);
    }
    // Todos los rechazos son iguales. Ninguno revela si el mensaje existe.
    for options in [
        json!([text("mensaje", "500"), place(HIDDEN_CHANNEL)]),
        json!([link(42, HIDDEN_CHANNEL, 500)]),
        json!([link(42, HIDDEN_CHANNEL, 501)]),
        json!([link(42, OPEN, 501)]),
        json!([link(42, 999, 500)]),
        json!([link(43, OPEN, 500)]),
        json!([link(42, OPEN, 500), place(HIDDEN_CHANNEL)]),
        json!([text("mensaje", "https://a.example/channels/42/200/500")]),
        json!([text("mensaje", "hola")]),
    ] {
        let answer = ask(http, "enlace", options.clone()).await;
        assert_eq!(answer, NO_MESSAGE, "{options}");
    }
    world.edit(|model| model.actor = Permissions::ADMINISTRATOR);
    let answer = ask(http, "enlace", json!([link(42, HIDDEN_CHANNEL, 500)])).await;
    assert_eq!(answer, "https://discord.com/channels/42/201/500");
}
