// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use bot_application::{
    Access, Application, SessionEvent,
    modules::{Module, Modules},
};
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

/// Comandos que nombra una ayuda.
pub fn listed(text: &str) -> Vec<&str> {
    text.split("`/")
        .skip(1)
        .filter_map(|rest| rest.split_once('`'))
        .map(|(name, _)| name)
        .collect()
}

/// Acceso con todos los módulos activos.
fn everywhere(capabilities: Capabilities) -> Access {
    Access {
        capabilities,
        modules: Modules::ALL_ENABLED,
    }
}

fn translate(value: Value) -> Option<(Operation, Capabilities)> {
    let Interaction::Command(cmd) = serde_json::from_value(value).unwrap() else {
        panic!("Se esperaba una interacción de comando");
    };
    request(&cmd, GUILD)
}

#[test]
fn catalog_matches_gateway_requests_and_default_permissions() {
    let guild = Some("32");
    let expected = [
        ("advertencias", Some("1099511627776")),
        ("agenda", guild),
        ("ajustes", guild),
        ("antispam", Some("8224")),
        ("ayuda", None),
        ("banear", Some("4")),
        ("bienvenida", guild),
        ("cumple", None),
        ("cumple-avisos", guild),
        ("dado", None),
        ("desbanear", Some("4")),
        ("desilenciar", Some("1099511627776")),
        ("despedida", guild),
        ("elegir", None),
        ("encuesta", guild),
        ("equipos", None),
        ("estado", guild),
        ("expulsar", Some("2")),
        ("fuente", None),
        ("limpiar", Some("8192")),
        ("mis-avisos", None),
        ("modulos", guild),
        ("moneda", None),
        ("panel-roles", Some("268435456")),
        ("ping", None),
        ("proteccion", guild),
        ("recordatorio", guild),
        ("rol-automatico", Some("268435456")),
        ("silenciar", Some("1099511627776")),
        ("soporte", guild),
        ("sorteo", guild),
        ("ticket", None),
    ];
    let mut registered = Vec::new();
    for definition in definitions() {
        let definition = serde_json::to_value(definition).unwrap();
        let name = definition["name"].as_str().unwrap().to_owned();
        let permissions = &definition["default_member_permissions"];
        let permissions = permissions.as_str().map(ToOwned::to_owned);
        // El permiso que oculta el comando es el mismo que se comprueba al recibirlo.
        for granted in ["0", permissions.as_deref().unwrap_or("0")] {
            let mut input = payload(&name);
            input["member"]["permissions"] = json!(granted);
            let (op, caps) = translate(input).unwrap();
            let denied = everywhere(caps).check(op) == Err(Denial::Forbidden);
            assert_eq!(denied, permissions.as_deref().is_some_and(|p| p != granted));
        }
        registered.push((name, permissions));
    }
    registered.sort();
    let expected = expected.map(|(name, permissions)| (name.into(), permissions.map(Into::into)));
    assert_eq!(registered, expected);
}

#[test]
fn only_actions_with_data_accept_options() {
    for (name, accepted) in [
        ("proteccion", false),
        ("antispam", true),
        ("advertencias", true),
        ("mis-avisos", false),
        ("ayuda", false),
        ("modulos", true),
        ("encuesta", true),
        ("dado", true),
        ("elegir", true),
        ("recordatorio", true),
        ("agenda", true),
        ("sorteo", true),
        ("equipos", true),
        ("ticket", true),
        ("soporte", true),
    ] {
        let mut input = payload(name);
        input["data"]["options"] = json!([{"name": "extra", "type": 3, "value": "abc"}]);
        assert_eq!(translate(input).is_some(), accepted, "{name}");
    }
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
        let reply = app.execute(op, everywhere(caps));
        assert_eq!(matches!(reply, Reply::Diagnostics(_)), expected);
    }
    let mut absent = payload("estado");
    absent["member"] = Value::Null;
    let (op, caps) = translate(absent).unwrap();
    assert_eq!(
        app.execute(op, everywhere(caps)),
        Reply::Denied(Denial::Forbidden)
    );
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
        let reply = response(
            app.execute(op, everywhere(caps)),
            &Mode::Public(source.clone()),
            &Features::default(),
        );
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
        let reply = response(
            app.execute(op, everywhere(caps)),
            &mode,
            &Features::default(),
        );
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
    let msg = serde_json::to_value(response(Reply::Source, &mode, &Features::default())).unwrap();
    let text = msg["data"]["content"].as_str().unwrap();
    assert!(text.contains("Prueba privada"));
    assert!(text.contains("/blob/main/PRIVACY.md"));
    assert!(text.contains("/blob/main/TERMS.md"));
    assert!(!text.contains("Descargá"));
}

#[test]
fn public_source_includes_the_release_and_both_policies() {
    let source = Url::parse("https://example.org/test.zip").unwrap();
    let mode = Mode::Public(source.clone());
    let msg = serde_json::to_value(response(Reply::Source, &mode, &Features::default())).unwrap();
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

const COMPLETE: Features = Features {
    acts: true,
    saves: true,
    birthdays: true,
    agenda: true,
    support: true,
    greetings: true,
    warning: "",
};

fn help_for(permissions: Value, mode: &Mode, features: &Features) -> String {
    help_with(permissions, Modules::ALL_ENABLED, mode, features)
}

fn help_with(permissions: Value, modules: Modules, mode: &Mode, features: &Features) -> String {
    let mut input = payload("ayuda");
    input["member"]["permissions"] = permissions;
    let (op, caps) = translate(input).unwrap();
    let access = Access {
        capabilities: caps,
        modules,
    };
    let reply = response(Application::default().execute(op, access), mode, features);
    let message = serde_json::to_value(reply).unwrap();
    let body = &message["data"];
    assert_eq!(body["flags"], 64);
    assert_eq!(body["allowed_mentions"]["parse"], json!([]));
    body["content"].as_str().unwrap().to_owned()
}

#[test]
fn help_lists_what_each_person_can_run() {
    let mode = Mode::Public("https://example.org/source.zip".parse().unwrap());
    let everyone = [
        "ayuda",
        "fuente",
        "ping",
        "cumple",
        "dado",
        "moneda",
        "elegir",
        "equipos",
        "ticket",
        "mis-avisos",
    ];
    let manager = [
        "estado",
        "bienvenida",
        "despedida",
        "cumple-avisos",
        "ajustes",
        "modulos",
        "proteccion",
        "encuesta",
        "recordatorio",
        "agenda",
        "sorteo",
        "soporte",
    ];
    let every: Vec<_> = COMMANDS.iter().map(|command| command.name).collect();
    for (permissions, extra) in [
        (Value::Null, &[][..]),
        (json!("0"), &[]),
        (json!("8192"), &["limpiar"]),
        (
            json!("1099511627776"),
            &["silenciar", "desilenciar", "advertencias"],
        ),
        (json!("4"), &["banear", "desbanear"]),
        (json!("268435456"), &["rol-automatico", "panel-roles"]),
        (json!("32"), &manager),
        (json!("8"), &every),
    ] {
        let text = help_for(permissions.clone(), &mode, &COMPLETE);
        let mut expected: Vec<_> = everyone.iter().chain(extra).copied().collect();
        let mut names = listed(&text);
        expected.sort_unstable();
        expected.dedup();
        names.sort_unstable();
        assert_eq!(names, expected, "{permissions}");
        // Quien no modera no recibe explicaciones sobre moderación.
        let moderates = ["limpiar", "silenciar", "banear"]
            .iter()
            .any(|name| names.contains(name));
        assert_eq!(text.contains("Para moderar"), moderates, "{text}");
        // La lista completa no entra con descripciones. Discord las muestra al escribir.
        let described = text.contains("Comprobá si el bot responde.");
        assert_eq!(described, names.len() < COMMANDS.len(), "{text}");
        assert!(text.contains("AGPL-3.0-only"), "{text}");
        assert!(!text.contains('@'), "{text}");
    }
}

#[test]
fn help_fits_with_the_longest_link_in_every_installation() {
    let base = "https://example.org/";
    let source = format!("{base}{}", "a".repeat(1024 - base.len()));
    let long = Mode::Public(source.parse().unwrap());
    for flags in 0..128 {
        let on = |bit: u8| flags & (1 << bit) != 0;
        let features = Features {
            acts: on(0),
            saves: on(1),
            birthdays: on(2),
            agenda: on(5),
            support: on(6),
            greetings: on(3),
            warning: if on(4) {
                crate::gateway::NEEDS_INTENT
            } else {
                ""
            },
        };
        let mut paused = Modules::ALL_ENABLED;
        paused.set(Module::Utilities, false);
        for (permissions, modules) in [
            ("0", Modules::ALL_ENABLED),
            ("32", Modules::ALL_ENABLED),
            ("268435456", Modules::ALL_ENABLED),
            ("8", Modules::ALL_ENABLED),
            ("8", paused),
        ] {
            let text = help_with(json!(permissions), modules, &long, &features);
            assert!(!text.contains(SHORTENED), "{flags} {text}");
            assert!(text.encode_utf16().count() <= 2000, "{flags} {text}");
            assert!(text.contains(&source));
            let mut names = listed(&text);
            names.sort_unstable();
            let total = names.len();
            names.dedup();
            assert_eq!(names.len(), total, "{text}");
        }
    }
    let every = help_for(json!("8"), &long, &COMPLETE);
    assert_eq!(listed(&every).len(), COMMANDS.len());
    // Con pocos comandos se conservan las descripciones.
    assert!(help_for(json!("0"), &long, &COMPLETE).contains("Comprobá si el bot responde."));
}

#[test]
fn help_without_storage_keeps_only_what_works() {
    let mode = Mode::Public("https://example.org/source.zip".parse().unwrap());
    let features = Features {
        acts: true,
        ..Features::default()
    };
    let everyone = [
        "ayuda",
        "fuente",
        "ping",
        "dado",
        "moneda",
        "elegir",
        "equipos",
        "mis-avisos",
    ];
    for (permissions, extra, explained) in [
        ("0", &[][..], false),
        ("4", &["banear", "desbanear"], false),
        (
            "32",
            &[
                "estado",
                "ajustes",
                "modulos",
                "proteccion",
                "encuesta",
                "sorteo",
            ],
            true,
        ),
        ("268435456", &["panel-roles"], true),
    ] {
        let text = help_for(json!(permissions), &mode, &features);
        let mut names = listed(&text);
        let mut expected: Vec<_> = everyone.iter().chain(extra).copied().collect();
        names.sort_unstable();
        expected.sort_unstable();
        assert_eq!(names, expected, "{permissions}");
        assert_eq!(
            text.contains("no puede guardar ajustes"),
            explained,
            "{text}"
        );
    }
}

#[test]
fn help_without_a_vault_only_offers_to_turn_greetings_off() {
    let mode = Mode::Public("https://example.org/source.zip".parse().unwrap());
    let private = Mode::Private(UserId::new(104));
    for (mode, permissions, saves, greetings, offered) in [
        (&mode, "32", true, true, true),
        (&private, "32", true, true, true),
        // Sin saludos activos no hay nada para desactivar.
        (&mode, "32", true, false, false),
        // Sin almacenamiento tampoco se puede guardar la baja.
        (&mode, "32", false, true, false),
        // Quien no gestiona los mensajes no recibe el aviso.
        (&mode, "0", true, true, false),
        (&mode, "268435456", true, true, false),
    ] {
        let features = Features {
            saves,
            greetings,
            birthdays: false,
            ..COMPLETE
        };
        let text = help_for(json!(permissions), mode, &features);
        let only_off = text.contains("Con `/cumple-avisos` solo podés desactivar");
        assert_eq!(only_off, offered, "{text}");
        assert_eq!(listed(&text).contains(&"cumple-avisos"), offered, "{text}");
        assert!(!listed(&text).contains(&"cumple"), "{text}");
        assert!(!text.contains("Configurá el saludo"), "{text}");
        assert!(!text.contains("activar antes"), "{text}");
    }
}

#[test]
fn only_content_that_does_not_fit_is_shortened() {
    for mode in [
        Mode::Private(UserId::new(104)),
        Mode::Public("https://example.org/source.zip".parse().unwrap()),
    ] {
        let footer = with_footer(String::new(), &mode);
        let room = 2000 - length(&footer);
        for text in ["a".repeat(room), "🎂".repeat(room / 2)] {
            assert_eq!(with_footer(text.clone(), &mode), format!("{text}{footer}"));
        }
        for text in [
            "a".repeat(room + 1),
            "🎂".repeat(room),
            "\n".repeat(room + 1),
            "**a**\n".repeat(room),
            format!("Listo.\n{}\nAviso", "a b\n".repeat(room)),
        ] {
            let answer = with_footer(text, &mode);
            assert!(length(&answer) <= 2000);
            assert!(answer.contains(SHORTENED) && answer.ends_with(&footer));
        }
    }
}

#[test]
fn shortening_keeps_whole_words_and_emoji_sequences() {
    assert_eq!(shorten("corto", 5), "corto");
    assert_eq!(
        shorten("hola a todas las personas", 20),
        "hola a todas las…"
    );
    assert_eq!(shorten("mirá <#123456789012345678>", 20), "mirá…");
    // Cada secuencia ocupa varias unidades y se muestra como un solo símbolo.
    for emoji in ["👩‍🚀", "👍🏽", "❤️", "🇦🇷"] {
        let text = emoji.repeat(6);
        for max in 1..length(&text) {
            let short = shorten(&text, max);
            assert!(length(&short) <= max);
            let kept = short.strip_suffix('…').unwrap();
            assert!(kept.replace(emoji, "").is_empty(), "{max}: {short}");
        }
    }
}

#[test]
fn help_hides_paused_modules_and_tells_only_the_administration() {
    let mode = Mode::Public("https://example.org/source.zip".parse().unwrap());
    let always = [
        "ayuda",
        "fuente",
        "ping",
        "estado",
        "cumple",
        "cumple-avisos",
        "ajustes",
        "modulos",
        "proteccion",
        // La agenda permite cancelar avisos durante la pausa.
        "agenda",
        // El soporte tiene su propia pausa.
        "ticket",
        "soporte",
        "mis-avisos",
    ];
    let mut modules = Modules::ALL_ENABLED;
    for module in Module::ALL {
        modules.set(module, false);
    }
    let text = help_with(json!("8"), modules, &mode, &COMPLETE);
    let mut names = listed(&text);
    names.sort_unstable();
    let mut expected = always.to_vec();
    expected.sort_unstable();
    assert_eq!(names, expected);
    assert!(text.contains("módulos en pausa"), "{text}");
    let text = help_with(json!("0"), modules, &mode, &COMPLETE);
    assert_eq!(
        listed(&text),
        ["mis-avisos", "ayuda", "fuente", "ping", "cumple", "ticket"]
    );
    assert!(!text.contains("en pausa"), "{text}");
}

#[test]
fn protection_needs_both_permissions_and_only_appears_in_public_gateway_help() {
    let public = Mode::Public("https://example.org/source.zip".parse().unwrap());
    let private = Mode::Private(UserId::new(104));
    for (permission, allowed) in [("32", false), ("8192", false), ("8224", true), ("8", true)] {
        let text = help_for(json!(permission), &public, &COMPLETE);
        assert_eq!(listed(&text).contains(&"antispam"), allowed);
    }
    for text in [
        help_for(json!("8"), &private, &COMPLETE),
        help_for(json!("8"), &public, &Features::default()),
    ] {
        for name in ["antispam", "advertencias", "mis-avisos"] {
            assert!(!listed(&text).contains(&name));
        }
    }
}

#[test]
fn help_tells_who_reads_support_cases_or_why_there_are_none() {
    let public = Mode::Public("https://example.org/source.zip".parse().unwrap());
    let private = Mode::Private(UserId::new(104));
    for permissions in ["0", "32"] {
        let text = help_for(json!(permissions), &public, &COMPLETE);
        assert!(listed(&text).contains(&"ticket"), "{text}");
        assert_eq!(listed(&text).contains(&"soporte"), permissions == "32");
        for reader in ["**Gestionar servidor**", "quien controla el equipo del bot"] {
            assert!(text.contains(reader), "{text}");
        }
        assert!(text.contains("tiene que estar activado"), "{text}");
        for mode in [&public, &private] {
            let features = Features {
                support: false,
                ..COMPLETE
            };
            let text = help_for(json!(permissions), mode, &features);
            let names = listed(&text);
            assert!(!names.contains(&"ticket") && !names.contains(&"soporte"));
            assert!(text.contains(without_support(mode)), "{text}");
            assert!(!text.contains("quien controla"), "{text}");
        }
    }
    assert_ne!(without_support(&public), without_support(&private));
}
