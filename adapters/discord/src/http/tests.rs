// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::translate::{
    definitions,
    tests::{GUILD, event_options, listed, page_count, page_option, payload},
};
use ed25519_dalek::{Signer, SigningKey};

const NOW: u64 = 1_800_000_000;

fn key() -> SigningKey {
    SigningKey::from_bytes(&[7; 32])
}

fn endpoint() -> Endpoint {
    Endpoint::new(
        Verifier::try_new(key().verifying_key().to_bytes()).unwrap(),
        GUILD,
        url::Url::parse("https://example.org/source.zip").unwrap(),
    )
}

fn sign(timestamp: &str, body: &[u8]) -> String {
    let signature = key().sign(&[timestamp.as_bytes(), body].concat());
    signature
        .to_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn send(endpoint: &Endpoint, body: &Value, signed_at: u64) -> Result<Value, StatusCode> {
    let (time, body) = (signed_at.to_string(), body.to_string());
    endpoint.answer(&sign(&time, body.as_bytes()), &time, body.as_bytes(), NOW)
}

#[test]
fn signed_ping_and_commands_get_an_inline_answer() {
    let endpoint = endpoint();
    let ping = json!({"type": 1, "id": "1", "application_id": "101", "token": "t", "version": 1});
    assert_eq!(send(&endpoint, &ping, NOW), Ok(json!({"type": 1})));
    let answer = send(&endpoint, &payload("ping"), NOW).unwrap();
    assert_eq!(answer["type"], 4);
    assert_eq!(answer["data"]["flags"], 64);
    assert!(answer["data"]["content"].as_str().unwrap().contains("Pong"));
}

#[test]
fn altered_or_unsigned_requests_are_rejected() {
    let endpoint = endpoint();
    let (time, body) = (NOW.to_string(), payload("ping").to_string());
    let valid = sign(&time, body.as_bytes());
    let altered = body.replace("\"104\"", "\"105\"");
    let later = (NOW + 1).to_string();
    for (signature, time, body) in [
        ("", &time, &body),
        ("zz", &time, &body),
        (valid.as_str(), &time, &altered),
        (valid.as_str(), &later, &body),
        (&"0".repeat(128), &time, &body),
    ] {
        assert_eq!(
            endpoint.answer(signature, time, body.as_bytes(), NOW),
            Err(StatusCode::UNAUTHORIZED)
        );
    }
}

#[test]
fn expired_and_repeated_requests_are_rejected() {
    let endpoint = endpoint();
    for signed_at in [NOW - WINDOW - 1, NOW + WINDOW + 1] {
        assert_eq!(
            send(&endpoint, &payload("ping"), signed_at),
            Err(StatusCode::UNAUTHORIZED)
        );
    }
    let (time, body) = ((NOW - WINDOW).to_string(), payload("ping").to_string());
    let signature = sign(&time, body.as_bytes());
    assert!(
        endpoint
            .answer(&signature, &time, body.as_bytes(), NOW)
            .is_ok()
    );
    // La misma firma escrita de otra forma también cuenta como repetida.
    for copy in [signature.clone(), signature.to_uppercase()] {
        assert_eq!(
            endpoint.answer(&copy, &time, body.as_bytes(), NOW),
            Err(StatusCode::UNAUTHORIZED)
        );
    }
}

#[test]
fn remembered_ids_are_dropped_after_the_window() {
    let endpoint = endpoint();
    assert!(endpoint.is_first(1, NOW, NOW));
    assert!(endpoint.is_first(2, NOW + WINDOW + 1, NOW + WINDOW + 1));
    assert_eq!(endpoint.seen.lock().unwrap().len(), 1);
}

#[test]
fn signed_requests_outside_the_catalog_or_server_are_rejected() {
    let endpoint = endpoint();
    let mut foreign = payload("ping");
    foreign["guild_id"] = json!("43");
    foreign["id"] = json!("200");
    for body in [payload("otro"), foreign, json!({"type": 99}), json!([])] {
        assert_eq!(
            send(&endpoint, &body, NOW),
            Err(StatusCode::BAD_REQUEST),
            "{body}"
        );
    }
}

#[test]
fn diagnostics_keep_permissions_and_omit_gateway_sessions() {
    let endpoint = endpoint();
    let mut input = payload("estado");
    let denied = send(&endpoint, &input, NOW).unwrap().to_string();
    assert!(denied.contains("No tenés el permiso"));
    input["id"] = json!("201");
    input["member"]["permissions"] = json!("32");
    let allowed = send(&endpoint, &input, NOW).unwrap().to_string();
    assert!(allowed.contains("aceptadas: 1 · denegadas: 1"));
    assert!(!allowed.contains("Sesiones"));
    let mut ban = payload("banear");
    ban["id"] = json!("202");
    ban["member"]["permissions"] = json!("4");
    let unavailable = send(&endpoint, &ban, NOW).unwrap().to_string();
    assert!(unavailable.contains("necesita una instalación con token"));
}

#[test]
fn containment_has_no_side_effects_or_data_over_signed_http() {
    for (name, action) in [
        ("canal", "cerrar"),
        ("antiraid", "contener"),
        ("integridad", "inventario"),
        ("verificacion", "aprobar"),
        ("roles", "panel"),
        ("automod", "activar"),
        ("purga", "ejecutar"),
        ("invitaciones", "crear"),
    ] {
        let mut input = payload(name);
        input["data"]["options"] = json!([{"name": action, "type": 1, "options": []}]);
        for (permission, expected) in [
            ("0", "No tenés el permiso"),
            ("8", "necesita una instalación con token"),
        ] {
            input["member"]["permissions"] = json!(permission);
            let answer = send(&endpoint(), &input, NOW).unwrap();
            assert_eq!(answer["data"]["flags"], 64);
            assert!(
                answer["data"]["content"]
                    .as_str()
                    .unwrap()
                    .contains(expected),
                "{answer}"
            );
        }
        input["data"]["guild_id"] = json!("43");
        assert_eq!(send(&endpoint(), &input, NOW), Err(StatusCode::BAD_REQUEST));
    }
}

#[test]
fn help_lists_exactly_what_works_without_a_token() {
    let endpoint = endpoint();
    let mut id = 300;
    let mut run = |name: &str, permissions: &str| {
        let mut input = payload(name);
        id += 1;
        input["id"] = json!(id.to_string());
        input["member"]["permissions"] = json!(permissions);
        let answer = send(&endpoint, &input, NOW).unwrap();
        assert_eq!(answer["data"]["flags"], 64);
        answer["data"]["content"].as_str().unwrap().to_owned()
    };
    for permissions in ["0", "8192", "32", "8"] {
        let help = run("ayuda", permissions);
        assert_eq!(page_count(&help), 1, "{help}");
        assert!(help.contains("funciona sin token"), "{help}");
        assert!(help.contains("https://example.org/source.zip"), "{help}");
        for name in [
            "modulos",
            "proteccion",
            "encuesta",
            "dado",
            "moneda",
            "elegir",
            "recordatorio",
            "agenda",
            "sorteo",
            "equipos",
            "ticket",
            "soporte",
            "denuncia",
            "apelacion",
            "moderacion",
            "canal",
            "antiraid",
            "integridad",
            "verificacion",
            "roles",
            "automod",
            "purga",
            "directorio",
            "invitaciones",
            "ausente",
            "utilidad",
        ] {
            assert!(!listed(&help).contains(&name), "{help}");
        }
        for definition in definitions() {
            let definition = serde_json::to_value(definition).unwrap();
            let name = definition["name"].as_str().unwrap();
            let answer = run(name, permissions);
            let works = !answer.contains("necesita una instalación con token")
                && !answer.contains("No tenés");
            // La propia ayuda menciona el límite de esta instalación.
            let works = works || name == "ayuda";
            assert_eq!(listed(&help).contains(&name), works, "{name} {permissions}");
        }
    }
}

#[test]
fn help_pages_and_event_times_are_answered_inline() {
    let endpoint = endpoint();
    let mut id = 400;
    let mut ask = |name: &str, options: Value| {
        let mut input = payload(name);
        id += 1;
        input["id"] = json!(id.to_string());
        input["data"]["options"] = options;
        let answer = send(&endpoint, &input, NOW).unwrap();
        assert_eq!(answer["type"], 4);
        assert_eq!(answer["data"]["flags"], 64);
        assert_eq!(answer["data"]["allowed_mentions"]["parse"], json!([]));
        answer["data"]["content"].as_str().unwrap().to_owned()
    };
    let help = ask("ayuda", json!([]));
    assert!(listed(&help).contains(&"fecha") && listed(&help).contains(&"cuenta-atras"));
    assert_eq!(ask("ayuda", page_option(1)), help);
    assert!(ask("ayuda", page_option(0)).starts_with("Esa página no es válida."));
    assert!(ask("ayuda", page_option(2)).starts_with("Esa página no existe."));

    // NOW equivale a 2027-01-15 08:00 UTC.
    let date = ask("fecha", event_options("2027-01-15", "05:00", "-03:00"));
    assert!(date.contains("<t:1800000000:F>"), "{date}");
    // La cuenta usa la hora con la que se atiende el pedido.
    for (clock, expected) in [
        ("08:00", "Es ahora"),
        ("09:01", "faltaban: 1 hora y 1 minuto"),
        ("07:59", "transcurrido al consultar: 1 minuto"),
    ] {
        let text = ask("cuenta-atras", event_options("2027-01-15", clock, "Z"));
        assert!(text.contains(expected), "{text}");
    }
    let invalid = ask("fecha", event_options("2027-02-29", "05:00", "Z"));
    assert!(!invalid.contains("<t:"), "{invalid}");

    let mut input = payload("estado");
    input["member"]["permissions"] = json!("32");
    let status = send(&endpoint, &input, NOW).unwrap().to_string();
    assert!(status.contains("aceptadas: 10 · denegadas: 0"), "{status}");
}

#[test]
fn help_and_diagnostics_count_once_each() {
    let endpoint = endpoint();
    send(&endpoint, &payload("ayuda"), NOW).unwrap();
    let mut input = payload("estado");
    input["id"] = json!("201");
    input["member"]["permissions"] = json!("32");
    let answer = send(&endpoint, &input, NOW).unwrap().to_string();
    assert!(answer.contains("aceptadas: 2 · denegadas: 0"), "{answer}");
}
