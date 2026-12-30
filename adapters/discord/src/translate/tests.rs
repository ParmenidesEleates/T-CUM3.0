// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use bot_application::{Application, SessionEvent};
use serde_json::{Value, json};
use serenity::all::{Interaction, UserId};
use url::Url;

pub const GUILD: GuildId = GuildId::new(42);

pub fn payload(name: &str) -> Value {
    json!({
        "type": 2, "id": "100", "application_id": "101",
        "guild_id": "42", "channel_id": "102", "context": 0,
        "data": { "type": 1, "id": "103", "name": name, "guild_id": "42" },
        "member": {
            "user": { "id": "104", "username": "sample" },
            "roles": [], "mute": false, "deaf": false, "flags": 0
        },
        "app_permissions": "8", "token": "test-only", "version": 1,
        "locale": "es-ES", "entitlements": [], "attachment_size_limit": 10485760
    })
}

fn translate(value: Value) -> Option<(Operation, Capabilities)> {
    let Interaction::Command(cmd) = serde_json::from_value(value).unwrap() else {
        panic!("Se esperaba una interacción de comando");
    };
    request(&cmd, GUILD)
}

#[test]
fn catalog_matches_gateway_requests_and_default_permissions() {
    let mut names = Vec::new();
    for definition in definitions() {
        let definition = serde_json::to_value(definition).unwrap();
        let name = definition["name"].as_str().unwrap();
        let (op, _) = translate(payload(name)).unwrap();
        let required = match op {
            Operation::ReadDiagnostics => json!("32"),
            Operation::Moderate(action) => json!(permission(action)),
            Operation::Configure(setting) => json!(setting_permission(setting)),
            Operation::CheckHealth
            | Operation::GetSource
            | Operation::ChooseRole
            | Operation::OwnBirthday => Value::Null,
        };
        assert_eq!(definition["default_member_permissions"], required);
        names.push(name.to_owned());
    }
    names.sort();
    assert_eq!(
        names,
        [
            "ajustes",
            "banear",
            "bienvenida",
            "cumple",
            "cumple-avisos",
            "desbanear",
            "desilenciar",
            "despedida",
            "estado",
            "expulsar",
            "fuente",
            "limpiar",
            "panel-roles",
            "ping",
            "rol-automatico",
            "silenciar"
        ]
    );
}

#[test]
fn only_effective_member_permissions_can_grant_access() {
    let app = Application::default();
    for (permission, expected) in [
        (Value::Null, false),
        (json!("0"), false),
        (json!("16"), false),
        (json!("8"), true),
        (json!("32"), true),
        (json!("48"), true),
    ] {
        let mut input = payload("estado");
        input["member"]["permissions"] = permission;
        let (op, caps) = translate(input).unwrap();
        assert_eq!(op, Operation::ReadDiagnostics);
        let reply = app.execute(op, caps);
        assert_eq!(matches!(reply, Reply::Diagnostics(_)), expected);
    }
    let mut absent = payload("estado");
    absent["member"] = Value::Null;
    let (op, caps) = translate(absent).unwrap();
    assert_eq!(app.execute(op, caps), Reply::Forbidden);
}

#[test]
fn reject_unsupported_commands_and_other_contexts() {
    assert_eq!(translate(payload("otro")), None);
    for (key, value) in [
        ("guild_id", json!("12")),
        ("guild_id", Value::Null),
        ("context", json!(1)),
    ] {
        let mut input = payload("ping");
        input[key] = value;
        assert_eq!(translate(input), None);
    }
    for (key, value) in [
        ("type", json!(2)),
        ("guild_id", json!("43")),
        ("guild_id", Value::Null),
        (
            "options",
            json!([{"name": "extra", "type": 3, "value": "abc"}]),
        ),
    ] {
        let mut input = payload("ping");
        input["data"][key] = value;
        assert_eq!(translate(input), None);
    }
}

#[test]
fn anonymous_diagnostics_are_private_and_all_replies_offer_source() {
    let app = Application::default();
    let source = Url::parse("https://example.org/source.zip").unwrap();
    for (name, expected) in [
        ("ping", "Pong"),
        ("fuente", "Descargá"),
        ("estado", "No tenés el permiso"),
        ("banear", "No tenés el permiso"),
    ] {
        let (op, caps) = translate(payload(name)).unwrap();
        let reply = response(app.execute(op, caps), &Mode::Public(source.clone()));
        let message = serde_json::to_value(reply).unwrap();
        let body = &message["data"];
        assert_eq!(message["type"], 4);
        assert_eq!(body["flags"], 64);
        assert_eq!(body["allowed_mentions"]["parse"], json!([]));
        let text = body["content"].as_str().unwrap();
        assert!(text.contains(expected));
        assert!(text.contains(source.as_str()));
        assert!(!text.contains("test-only"));
        assert!(!text.contains("Sesiones:"));
    }
}

#[test]
fn private_session_counts_the_current_request_and_keeps_replies_ephemeral() {
    let app = Application::default();
    app.observe(SessionEvent::Started);
    let mode = Mode::Private(UserId::new(104));
    for (name, expected) in [
        ("ping", "Pong"),
        ("estado", "Solicitudes aceptadas: 2 · denegadas: 0"),
        ("fuente", "Código local"),
        ("estado", "Solicitudes aceptadas: 4 · denegadas: 0"),
    ] {
        let mut input = payload(name);
        input["member"]["permissions"] = json!("32");
        let (op, caps) = translate(input).unwrap();
        let reply = response(app.execute(op, caps), &mode);
        let message = serde_json::to_value(reply).unwrap();
        let body = &message["data"];
        assert_eq!(body["flags"], 64);
        let text = body["content"].as_str().unwrap();
        assert!(text.contains(expected), "{name}: {text}");
        assert!(text.contains("Prueba privada"));
        if name == "estado" {
            assert!(text.contains("Sesiones: 1 · reanudaciones: 0"));
        }
    }
}

#[test]
fn private_mode_restricts_the_caller_and_does_not_offer_an_invalid_link() {
    let mode = Mode::Private(UserId::new(104));
    assert!(mode.allows(UserId::new(104)));
    assert!(!mode.allows(UserId::new(105)));
    let msg = serde_json::to_value(response(Reply::Source, &mode)).unwrap();
    let text = msg["data"]["content"].as_str().unwrap();
    assert!(text.contains("Prueba privada"));
    assert!(text.contains("/blob/main/PRIVACY.md"));
    assert!(text.contains("/blob/main/TERMS.md"));
    assert!(!text.contains("Descargá"));
}

#[test]
fn public_source_includes_the_release_and_both_policies() {
    let source = Url::parse("https://example.org/test.zip").unwrap();
    let msg = serde_json::to_value(response(Reply::Source, &Mode::Public(source.clone()))).unwrap();
    let text = msg["data"]["content"].as_str().unwrap();
    for link in [
        source.as_str(),
        "/blob/main/PRIVACY.md",
        "/blob/main/TERMS.md",
    ] {
        assert!(text.contains(link));
    }
    assert!(text.chars().count() < 2000);
}
