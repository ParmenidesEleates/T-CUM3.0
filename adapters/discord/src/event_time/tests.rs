// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::{Mode, fake, translate::with_footer};
use serde_json::{Value, json};

const ACTIONS: [(TimeAction, &str); 2] = [
    (TimeAction::Date, "fecha"),
    (TimeAction::Countdown, "cuenta-atras"),
];
/// 2028-02-29 23:30 UTC.
const EVENT: u64 = 1_835_479_800;
const LAST: u64 = 253_402_300_799;

fn text(name: &str, value: &str) -> Value {
    json!({"name": name, "type": 3, "value": value})
}

fn fields(date: &str, clock: &str, offset: &str) -> Value {
    json!([
        text("fecha", date),
        text("hora", clock),
        text("zona", offset)
    ])
}

fn ask(name: &str, action: TimeAction, options: Value, now: u64) -> String {
    render(&fake::command(name, options, json!({})), action, now)
}

fn countdown(now: u64) -> String {
    let options = fields("2028-02-29", "20:30", "-03:00");
    ask("cuenta-atras", TimeAction::Countdown, options, now)
}

#[test]
fn a_date_shows_the_local_time_the_utc_reference_and_a_code_to_copy() {
    let expected = "🗓️ **Horario del evento**\nEn tu hora local: <t:1835479800:F>\nReferencia: 2028-02-29 23:30 UTC\nPara compartirlo, copiá este código en el canal: `<t:1835479800:F>`";
    let options = fields("2028-02-29", "20:30", "-03:00");
    // El reloj no influye en la conversión.
    for now in [0, EVENT, u64::MAX] {
        assert_eq!(
            ask("fecha", TimeAction::Date, options.clone(), now),
            expected
        );
    }
    let mut reversed = options;
    reversed.as_array_mut().unwrap().reverse();
    assert_eq!(ask("fecha", TimeAction::Date, reversed, 0), expected);
}

#[test]
fn a_countdown_describes_the_future_the_present_and_the_past() {
    for (now, expected) in [
        (EVENT - 1, "Al consultar faltaban: 1 segundo"),
        (
            EVENT - 93_784,
            "Al consultar faltaban: 1 día, 2 horas, 3 minutos y 4 segundos",
        ),
        (EVENT, "¡Es ahora!"),
        (
            EVENT + 3_660,
            "Tiempo transcurrido al consultar: 1 hora y 1 minuto",
        ),
    ] {
        assert_eq!(
            countdown(now),
            format!(
                "⏳ **Cuenta atrás**\n{expected}\nEn tu hora local: <t:{EVENT}:F>\nReferencia: 2028-02-29 23:30 UTC\nPara compartirlo, copiá este código en el canal: `<t:{EVENT}:F>`"
            )
        );
    }
}

#[test]
fn durations_use_spanish_units_and_skip_zeros() {
    for (seconds, expected) in [
        (0, "0 segundos"),
        (1, "1 segundo"),
        (59, "59 segundos"),
        (60, "1 minuto"),
        (3_599, "59 minutos y 59 segundos"),
        (3_600, "1 hora"),
        (86_399, "23 horas, 59 minutos y 59 segundos"),
        (86_400, "1 día"),
        (86_401, "1 día y 1 segundo"),
        (172_800, "2 días"),
        (u64::MAX, "213503982334601 días, 7 horas y 15 segundos"),
    ] {
        assert_eq!(duration(seconds), expected, "{seconds}");
    }
}

#[test]
fn the_limits_of_the_calendar_and_the_clock_are_accepted() {
    for (date, clock, offset, unix, utc) in [
        ("1970-01-01", "00:00", "Z", 0, "1970-01-01 00:00 UTC"),
        ("1970-01-01", "14:00", "+14:00", 0, "1970-01-01 00:00 UTC"),
        (
            "9999-12-31",
            "23:59",
            "+00:00",
            LAST - 59,
            "9999-12-31 23:59 UTC",
        ),
    ] {
        for (action, name) in ACTIONS {
            for now in [0, u64::MAX] {
                let answer = ask(name, action, fields(date, clock, offset), now);
                assert!(answer.contains(&format!(": <t:{unix}:F>\n")), "{answer}");
                assert!(answer.ends_with(&format!("`<t:{unix}:F>`")), "{answer}");
                assert!(answer.contains(utc), "{answer}");
            }
        }
    }
}

#[test]
fn each_invalid_field_has_its_own_explanation() {
    for (date, clock, offset, expected) in [
        ("2027-02-29", "20:30", "Z", "Esa fecha"),
        ("1969-12-31", "20:30", "Z", "Esa fecha"),
        ("@everyone", "20:30", "Z", "Esa fecha"),
        ("2028-02-29", "24:00", "Z", "Esa hora"),
        ("2028-02-29", "<@1>", "Z", "Esa hora"),
        ("2028-02-29", "20:30", "-00:00", "Esa zona"),
        ("2028-02-29", "20:30", "+14:01", "Esa zona"),
        ("2028-02-29", "20:30", "`@here", "Esa zona"),
        ("1970-01-01", "00:00", "+00:01", "Ese horario"),
        ("9999-12-31", "23:59", "-00:01", "Ese horario"),
    ] {
        for (action, name) in ACTIONS {
            let answer = ask(name, action, fields(date, clock, offset), 0);
            assert!(answer.starts_with(expected), "{date} {clock} {offset}");
            // Lo que escribió la persona no vuelve en la respuesta.
            assert!(!answer.contains('@') && !answer.contains("<t:"), "{answer}");
        }
    }
}

#[test]
fn manipulated_commands_are_rejected() {
    let (date, clock, offset) = (
        text("fecha", "2028-02-29"),
        text("hora", "20:30"),
        text("zona", "Z"),
    );
    let mut cases = vec![
        json!([]),
        json!([date, clock]),
        json!([date, offset]),
        json!([clock, offset]),
        json!([date, clock, {"name": "zona", "type": 4, "value": 0}]),
        json!([date, clock, {"name": "zona", "type": 5, "value": true}]),
        json!([date, clock, {"name": "zona", "type": 3, "value": "Z", "focused": true}]),
        json!([{"name": "ver", "type": 1, "options": [date, clock, offset]}]),
        json!([date, clock, text("Zona", "Z")]),
    ];
    for extra in [&date, &clock, &offset, &text("otra", "@everyone")] {
        cases.push(json!([date, clock, offset, extra]));
    }
    for (action, name) in ACTIONS {
        for options in &cases {
            assert_eq!(ask(name, action, options.clone(), 0), INVALID, "{options}");
        }
    }
    // El nombre del comando tiene que corresponder a la acción autorizada.
    let valid = json!([date, clock, offset]);
    for (action, name) in [
        (TimeAction::Countdown, "fecha"),
        (TimeAction::Date, "cuenta-atras"),
        (TimeAction::Date, "ping"),
    ] {
        assert_eq!(ask(name, action, valid.clone(), 0), INVALID, "{name}");
    }
}

#[test]
fn the_longest_answer_fits_with_the_longest_footer() {
    let mut url = String::from("https://example.org/");
    url.push_str(&"a".repeat(1024 - url.len()));
    let answer = countdown(u64::MAX);
    let full = with_footer(answer.clone(), &Mode::Public(url.parse().unwrap()));
    assert!(full.starts_with(&answer), "{full}");
    assert!(full.encode_utf16().count() <= 2000);
}

#[test]
fn registered_options_are_required_texts_with_exact_limits() {
    let registered = json!(options());
    let registered = registered.as_array().unwrap();
    let expected = [("fecha", 10, 10), ("hora", 5, 5), ("zona", 1, 6)];
    assert_eq!(registered.len(), expected.len());
    for (option, (name, min, max)) in registered.iter().zip(expected) {
        assert_eq!(option["name"], name);
        assert_eq!(option["type"], 3);
        assert_eq!(option["required"], true);
        assert_eq!(option["min_length"], min);
        assert_eq!(option["max_length"], max);
        let description = option["description"].as_str().unwrap();
        assert!(description.chars().count() <= 100, "{description}");
    }
}
