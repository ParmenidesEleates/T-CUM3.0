// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use bot_application::{
    Access, Application, SessionEvent,
    access::Granted,
    modules::{Module, Modules},
};
use serde_json::{Value, json};
use serenity::all::{Interaction, UserId};
use url::Url;

pub const GUILD: GuildId = GuildId::new(42);
const NOW: u64 = 1_800_000_000;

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

/// Total de páginas que anuncia una ayuda. Con una sola no lo menciona.
pub fn page_count(text: &str) -> usize {
    text.lines()
        .find_map(|line| line.strip_prefix("Página "))
        .map_or(1, |rest| {
            let total = rest.split(" · ").next().unwrap();
            total.split_once(" de ").unwrap().1.parse().unwrap()
        })
}

pub fn page_option(page: usize) -> Value {
    json!([{"name": "pagina", "type": 4, "value": page}])
}

pub fn event_options(date: &str, clock: &str, offset: &str) -> Value {
    json!([
        {"name": "zona", "type": 3, "value": offset},
        {"name": "fecha", "type": 3, "value": date},
        {"name": "hora", "type": 3, "value": clock}
    ])
}

/// Acceso con todos los módulos activos.
fn everywhere(capabilities: Capabilities) -> Access {
    Access {
        capabilities,
        granted: Granted::NONE,
        modules: Modules::ALL_ENABLED,
    }
}

fn parsed(value: Value) -> CommandInteraction {
    let Interaction::Command(cmd) = serde_json::from_value(value).unwrap() else {
        panic!("Se esperaba una interacción de comando");
    };
    cmd
}

fn translate(value: Value) -> Option<(Operation, Capabilities)> {
    request(&parsed(value), GUILD)
}

/// Contenido de la respuesta a un pedido. Comprueba que sea privada y no mencione a nadie.
fn content(
    app: &Application,
    input: Value,
    modules: Modules,
    mode: &Mode,
    features: &Features,
) -> String {
    let command = parsed(input);
    let (op, capabilities) = request(&command, GUILD).unwrap();
    let access = Access {
        capabilities,
        granted: Granted::NONE,
        modules,
    };
    let reply = response(&command, app.execute(op, access), mode, features, NOW);
    let message = serde_json::to_value(reply).unwrap();
    assert_eq!(message["type"], 4);
    assert_eq!(message["data"]["flags"], 64);
    assert_eq!(message["data"]["allowed_mentions"]["parse"], json!([]));
    message["data"]["content"].as_str().unwrap().to_owned()
}

fn source_for(mode: &Mode) -> String {
    let (app, features) = (Application::default(), Features::default());
    content(
        &app,
        payload("fuente"),
        Modules::ALL_ENABLED,
        mode,
        &features,
    )
}

#[test]
fn catalog_matches_gateway_requests_and_default_permissions() {
    let guild = Some("32");
    let expected = [
        ("acceso", None),
        ("advertencias", Some("1099511627776")),
        ("agenda", guild),
        ("ajustes", guild),
        ("antiraid", guild),
        ("antispam", Some("8224")),
        ("apelacion", None),
        ("ausente", None),
        ("automod", guild),
        ("ayuda", None),
        ("banear", Some("4")),
        ("bienvenida", guild),
        ("canal", Some("16")),
        ("caso", Some("1099511627776")),
        ("configurar", guild),
        ("cuenta-atras", None),
        ("cumple", None),
        ("cumple-avisos", guild),
        ("dado", None),
        ("denuncia", None),
        ("desbanear", Some("4")),
        ("desilenciar", Some("1099511627776")),
        ("despedida", guild),
        ("diagnostico", guild),
        ("directorio", None),
        ("elegir", None),
        ("encuesta", guild),
        ("equipos", None),
        ("estado", guild),
        ("expulsar", Some("2")),
        ("faq", None),
        ("fecha", None),
        ("formulario", None),
        ("fuente", None),
        ("info", None),
        ("integridad", Some("8")),
        ("invitaciones", guild),
        ("limpiar", Some("8192")),
        ("mis-avisos", None),
        ("moderacion", Some("4")),
        ("modulos", guild),
        ("moneda", None),
        ("panel-roles", Some("268435456")),
        ("ping", None),
        ("privacidad", None),
        ("proteccion", guild),
        ("purga", Some("8192")),
        ("recordatorio", guild),
        ("registro", guild),
        ("rol-automatico", Some("268435456")),
        ("roles", Some("268435456")),
        ("silenciar", Some("1099511627776")),
        ("soporte", guild),
        ("sorteo", guild),
        ("ticket", None),
        ("utilidad", None),
        ("verificacion", None),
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
        ("diagnostico", true),
        ("acceso", true),
        ("info", true),
        ("privacidad", true),
        ("configurar", true),
        ("antispam", true),
        ("advertencias", true),
        ("mis-avisos", false),
        ("ping", false),
        ("fuente", false),
        ("ayuda", true),
        ("fecha", true),
        ("cuenta-atras", true),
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
        ("denuncia", true),
        ("apelacion", true),
        ("moderacion", true),
        ("canal", true),
        ("antiraid", true),
        ("integridad", true),
        ("verificacion", true),
        ("roles", true),
        ("purga", true),
        ("automod", true),
        ("directorio", true),
        ("invitaciones", true),
        ("ausente", true),
        ("utilidad", true),
        ("formulario", true),
        ("faq", true),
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
        let mode = Mode::Public(source.clone());
        let modules = Modules::ALL_ENABLED;
        let text = content(&app, payload(name), modules, &mode, &Features::default());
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
        let modules = Modules::ALL_ENABLED;
        let text = content(&app, input, modules, &mode, &Features::default());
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
    let text = source_for(&mode);
    assert!(text.contains("Prueba privada"));
    assert!(text.contains("/blob/main/PRIVACY.md"));
    assert!(text.contains("/blob/main/TERMS.md"));
    assert!(!text.contains("Descargá"));
}

#[test]
fn public_source_includes_the_release_and_both_policies() {
    let source = Url::parse("https://example.org/test.zip").unwrap();
    let text = source_for(&Mode::Public(source.clone()));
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
    history: true,
    reviews: true,
    penalties: true,
    containment: true,
    entry: true,
    community: true,
    attention: true,
    greetings: true,
    warning: "",
};

fn help_for(permissions: Value, mode: &Mode, features: &Features) -> String {
    help_with(permissions, Modules::ALL_ENABLED, mode, features)
}

/// Todas las páginas juntas.
fn help_with(permissions: Value, modules: Modules, mode: &Mode, features: &Features) -> String {
    help_pages(permissions, modules, mode, features).join("\n")
}

/// Recorre la ayuda como lo haría una persona, a partir de la primera página.
fn help_pages(
    permissions: Value,
    modules: Modules,
    mode: &Mode,
    features: &Features,
) -> Vec<String> {
    let app = Application::default();
    let ask = |options: Value| {
        let mut input = payload("ayuda");
        input["member"]["permissions"] = permissions.clone();
        input["data"]["options"] = options;
        content(&app, input, modules, mode, features)
    };
    let first = ask(json!([]));
    let total = page_count(&first);
    let pages: Vec<_> = (1..=total).map(|page| ask(page_option(page))).collect();
    // Sin elegir una página se muestra la primera.
    assert_eq!(pages[0], first);
    let beyond = ask(page_option(total + 1));
    assert!(beyond.starts_with("Esa página no existe."), "{beyond}");
    assert!(listed(&beyond).is_empty(), "{beyond}");
    pages
}

#[test]
fn help_lists_what_each_person_can_run() {
    let mode = Mode::Public("https://example.org/source.zip".parse().unwrap());
    let everyone = [
        "ayuda",
        "fuente",
        "ping",
        "fecha",
        "cuenta-atras",
        "cumple",
        "dado",
        "moneda",
        "elegir",
        "equipos",
        "ticket",
        "mis-avisos",
        "acceso",
        "info",
        "privacidad",
        "denuncia",
        "apelacion",
        "verificacion",
        "directorio",
        "ausente",
        "formulario",
        "faq",
        "utilidad",
    ];
    let manager = [
        "antiraid",
        "automod",
        "configurar",
        "registro",
        "diagnostico",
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
        "invitaciones",
    ];
    let every: Vec<_> = COMMANDS.iter().map(|command| command.name).collect();
    for (permissions, extra) in [
        (Value::Null, &[][..]),
        (json!("0"), &[]),
        (json!("8192"), &["limpiar", "purga"]),
        (json!("16"), &["canal"]),
        (
            json!("1099511627776"),
            &["silenciar", "desilenciar", "advertencias", "caso"],
        ),
        (json!("4"), &["banear", "desbanear", "moderacion"]),
        (
            json!("268435456"),
            &["rol-automatico", "panel-roles", "roles"],
        ),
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
        for command in COMMANDS {
            let row = format!("`/{}` · {}", command.name, command.description);
            let shown = text.lines().any(|line| line == row);
            assert_eq!(shown, names.contains(&command.name), "{text}");
        }
        // Solo quien administra el servidor necesita más de una página.
        assert_eq!(page_count(&text) > 1, names.contains(&"ajustes"));
        assert!(text.contains("AGPL-3.0-only"), "{text}");
        assert!(!text.contains('@'), "{text}");
    }
}

#[test]
fn help_fits_with_the_longest_link_in_every_installation() {
    let base = "https://example.org/";
    let source = format!("{base}{}", "a".repeat(1024 - base.len()));
    let long = Mode::Public(source.parse().unwrap());
    let short = Mode::Public(base.parse().unwrap());
    for flags in 0..128 {
        let on = |bit: u8| flags & (1 << bit) != 0;
        let features = Features {
            acts: on(0),
            saves: on(1),
            birthdays: on(2),
            agenda: on(5),
            support: on(6),
            history: on(6),
            reviews: on(6),
            penalties: on(6),
            containment: on(6),
            entry: on(6),
            community: on(6),
            attention: on(6),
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
            let pages = help_pages(json!(permissions), modules, &long, &features);
            for (index, text) in pages.iter().enumerate() {
                assert!(!text.contains(SHORTENED), "{flags} {text}");
                assert!(text.encode_utf16().count() <= 2000, "{flags} {text}");
                assert!(text.starts_with("**Comandos que podés usar**\n"));
                assert!(text.ends_with(&footer(&long)), "{text}");
                if pages.len() > 1 {
                    let position = format!("\nPágina {} de {}", index + 1, pages.len());
                    assert!(text.contains(&position), "{text}");
                }
                let next = format!("/ayuda pagina:{}", index + 2);
                assert_eq!(text.contains(&next), index + 1 < pages.len(), "{text}");
            }
            // El largo del enlace cambia el reparto, nunca lo que se muestra.
            let long_rows = rows(&pages);
            let short_pages = help_pages(json!(permissions), modules, &short, &features);
            assert_eq!(long_rows, rows(&short_pages), "{flags}");
            let mut unique = long_rows.clone();
            unique.sort_unstable();
            unique.dedup();
            assert_eq!(unique.len(), long_rows.len(), "{long_rows:?}");
        }
    }
    let every = help_pages(json!("8"), Modules::ALL_ENABLED, &long, &COMPLETE);
    assert!(every.len() > 2);
    let every = every.join("\n");
    let names: Vec<_> = COMMANDS.iter().map(|command| command.name).collect();
    assert_eq!(listed(&every), names);
}

/// Comandos y avisos de la ayuda, en orden y sin lo que se repite en cada página.
fn rows(pages: &[String]) -> Vec<&str> {
    let repeated = ["**Comandos", "Página ", "Código fuente"];
    pages
        .iter()
        .flat_map(|page| page.lines())
        .filter(|line| !repeated.iter().any(|start| line.starts_with(start)))
        .collect()
}

#[test]
fn invalid_help_pages_get_a_brief_private_answer() {
    let app = Application::default();
    let mode = Mode::Public("https://example.org/source.zip".parse().unwrap());
    let integer = |value: i64| json!({"name": "pagina", "type": 4, "value": value});
    let ask = |options: Value| {
        let mut input = payload("ayuda");
        input["data"]["options"] = options;
        content(&app, input, Modules::ALL_ENABLED, &mode, &COMPLETE)
    };
    for options in [
        json!([integer(0)]),
        json!([integer(-1)]),
        json!([integer(i64::MIN)]),
        json!([integer(1), integer(1)]),
        json!([{"name": "pagina", "type": 3, "value": "@everyone"}]),
        json!([{"name": "pagina", "type": 10, "value": 1.5}]),
        json!([{"name": "@everyone", "type": 4, "value": 1}]),
    ] {
        let text = ask(options.clone());
        assert!(text.starts_with("Esa página no es válida."), "{options}");
        assert!(listed(&text).is_empty() && !text.contains('@'), "{text}");
    }
    let text = ask(json!([integer(i64::MAX)]));
    assert!(text.starts_with("Esa página no existe."), "{text}");
    // Cada pedido cuenta una vez, aunque la página no sirva.
    let mut status = payload("estado");
    status["member"]["permissions"] = json!("32");
    let text = content(&app, status, Modules::ALL_ENABLED, &mode, &COMPLETE);
    assert!(text.contains("aceptadas: 9 · denegadas: 0"), "{text}");
}

#[test]
fn registered_options_of_help_and_event_times() {
    let options = |name: &str| {
        let mut all = definitions().map(|definition| serde_json::to_value(definition).unwrap());
        all.find(|entry| entry["name"] == name).unwrap()["options"].take()
    };
    let page = options("ayuda");
    assert_eq!(page.as_array().unwrap().len(), 1);
    assert_eq!(
        (&page[0]["name"], &page[0]["type"]),
        (&json!("pagina"), &json!(4))
    );
    assert_eq!(page[0]["min_value"], 1);
    assert_ne!(page[0]["required"], true);
    for name in ["fecha", "cuenta-atras"] {
        let fields = options(name);
        let fields = fields.as_array().unwrap();
        let names: Vec<_> = fields.iter().map(|field| &field["name"]).collect();
        assert_eq!(names, ["fecha", "hora", "zona"]);
        for field in fields {
            assert_eq!(
                (&field["type"], &field["required"]),
                (&json!(3), &json!(true))
            );
        }
    }
}

#[test]
fn event_times_answer_everyone_even_with_everything_paused() {
    let mut paused = Modules::ALL_ENABLED;
    for module in Module::ALL {
        paused.set(module, false);
    }
    let base = "https://example.org/";
    let source = format!("{base}{}", "a".repeat(1024 - base.len()));
    let app = Application::default();
    for mode in [
        Mode::Public(source.parse().unwrap()),
        Mode::Private(UserId::new(104)),
    ] {
        for name in ["fecha", "cuenta-atras"] {
            for features in [&COMPLETE, &Features::default()] {
                let mut input = payload(name);
                input["data"]["options"] = event_options("2028-02-29", "20:30", "-03:00");
                let text = content(&app, input, paused, &mode, features);
                assert!(text.contains("<t:1835479800:F>"), "{text}");
                assert!(text.ends_with(&footer(&mode)), "{text}");
                assert!(length(&text) <= 2000 && !text.contains(SHORTENED), "{text}");
            }
            // Un dato inválido no vuelve en la respuesta.
            let mut input = payload(name);
            input["data"]["options"] = event_options("@everyone", "20:30", "-03:00");
            let text = content(&app, input, paused, &mode, &COMPLETE);
            assert!(!text.contains('@') && !text.contains("<t:"), "{text}");
        }
    }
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
        "fecha",
        "cuenta-atras",
        "dado",
        "moneda",
        "elegir",
        "equipos",
        "mis-avisos",
        "acceso",
        "info",
        "privacidad",
        "utilidad",
    ];
    for (permissions, extra, explained) in [
        ("0", &[][..], false),
        ("4", &["banear", "desbanear"], false),
        (
            "32",
            &[
                "diagnostico",
                "estado",
                "ajustes",
                "modulos",
                "proteccion",
                "encuesta",
                "sorteo",
                // Consultar, probar y apagar no necesitan guardar.
                "automod",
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
        "fecha",
        "cuenta-atras",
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
        // Sirven para entender una pausa.
        "diagnostico",
        "acceso",
        // Los datos propios y la configuración siguen disponibles.
        "privacidad",
        "info",
        "configurar",
        "registro",
        "caso",
        // Una pausa no impide denunciar, apelar ni cancelar lo pendiente.
        "denuncia",
        "apelacion",
        "moderacion",
        "canal",
        "antiraid",
        "integridad",
        // Consultar y terminar un plazo tampoco depende del módulo.
        "verificacion",
        "roles",
        // Las reglas nativas siguen activas y hay que poder apagarlas.
        "automod",
        // Lo que ya se cargó sigue a la vista y una invitación se puede caducar.
        "directorio",
        "invitaciones",
        "ausente",
        // Responder, retirar lo propio y cerrar no dependen de un módulo.
        "formulario",
        "faq",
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
        [
            "mis-avisos",
            "ayuda",
            "fuente",
            "ping",
            "fecha",
            "cuenta-atras",
            "acceso",
            "privacidad",
            "info",
            "denuncia",
            "apelacion",
            "cumple",
            "verificacion",
            "directorio",
            "ausente",
            "ticket",
            "formulario",
            "faq"
        ]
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
        for name in [
            "antispam",
            "advertencias",
            "mis-avisos",
            "diagnostico",
            "acceso",
        ] {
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
                history: false,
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

#[test]
fn verification_and_roles_ask_for_the_permission_and_pause_of_each_action() {
    let staff = "1099511627776";
    let admin = "268435488";
    let text = json!({"name": "texto", "type": 3, "value": "x"});
    let off = json!({"name": "apagar", "type": 5, "value": true});
    let extra = json!({"name": "extra", "type": 3, "value": "x"});
    let page = json!({"name": "pagina", "type": 4, "value": 1});
    for (name, action, options, needed, paused) in [
        ("verificacion", "estado", json!([]), "0", false),
        ("verificacion", "aceptar", json!([]), "0", true),
        ("verificacion", "revisar", json!([]), staff, false),
        ("verificacion", "rechazar", json!([]), staff, false),
        ("verificacion", "aprobar", json!([]), staff, true),
        ("verificacion", "reglas", json!([]), admin, false),
        ("verificacion", "reglas", json!([text]), admin, true),
        ("verificacion", "panel", json!([off]), admin, false),
        ("verificacion", "panel", json!([]), admin, true),
        ("verificacion", "otra", json!([]), admin, true),
        ("roles", "panel", json!([]), "268435456", true),
        ("roles", "menu", json!([]), "268435456", true),
        ("roles", "editar", json!([]), "268435456", true),
        ("roles", "eliminar", json!([]), "268435456", false),
        ("roles", "exclusivos", json!([page]), "268435456", false),
        ("roles", "exclusivos", json!([extra]), "268435456", true),
        ("roles", "requisitos", json!([]), "268435456", false),
        ("roles", "maximo", json!([]), "268435456", true),
        ("roles", "temporal", json!([]), "268435456", true),
        ("roles", "renovar", json!([]), "268435456", true),
        ("roles", "vencer", json!([]), "268435456", false),
        ("roles", "lote", json!([]), "268435456", true),
        ("roles", "otra", json!([]), "268435456", true),
    ] {
        let mut input = payload(name);
        input["data"]["options"] = json!([{"name": action, "type": 1, "options": options}]);
        for permissions in ["0", staff, "32", "268435456", admin] {
            input["member"]["permissions"] = json!(permissions);
            let (op, caps) = translate(input.clone()).unwrap();
            assert_eq!(
                op.module(),
                paused.then_some(Module::Roles),
                "{name} {action}"
            );
            let bits = |text: &str| text.parse::<u64>().unwrap();
            let expected = bits(permissions) & bits(needed) == bits(needed);
            let allowed = everywhere(caps).check(op).is_ok();
            assert_eq!(allowed, expected, "{name} {action} {permissions}");
        }
    }
}

#[test]
fn containment_checks_the_action_and_community_before_dispatch() {
    for (name, start, manage) in [
        (
            "canal",
            &["lento", "bloquear", "cerrar"][..],
            &["desbloquear", "reabrir", "revisar"][..],
        ),
        (
            "antiraid",
            &["contener"],
            &["observar", "umbrales", "alertas", "estado", "levantar"],
        ),
        (
            "integridad",
            &[],
            &[
                "inventario",
                "vigilar",
                "cambios",
                "alertas",
                "incidente",
                "comparar",
            ],
        ),
        (
            "automod",
            &["regla", "excepcion", "activar"],
            &["listar", "probar", "desactivar", "sincronizar"],
        ),
        (
            "purga",
            &[
                "prever",
                "bots",
                "enlaces",
                "adjuntos",
                "autor",
                "intervalo",
                "ejecutar",
            ],
            &[],
        ),
    ] {
        let mut all = definitions().map(|definition| serde_json::to_value(definition).unwrap());
        let definition = all.find(|entry| entry["name"] == name).unwrap();
        let options = definition["options"].as_array().unwrap();
        let mut registered = Vec::new();
        for option in options {
            assert_eq!(option["type"], 1);
            let action = option["name"].as_str().unwrap();
            registered.push(action);
            let mut input = payload(name);
            input["data"]["options"] = json!([{"name": action, "type": 1, "options": []}]);
            let (op, _) = translate(input.clone()).unwrap();
            assert_eq!(
                op.module(),
                start.contains(&action).then_some(Module::Moderation)
            );
            let mut foreign = input.clone();
            foreign["guild_id"] = json!("43");
            assert!(translate(foreign).is_none());
            input["data"]["guild_id"] = json!("43");
            assert!(translate(input).is_none());
        }
        registered.sort_unstable();
        let mut expected = [start, manage].concat();
        expected.sort_unstable();
        assert_eq!(registered, expected);
    }
    for options in [
        json!([{"name":"revisar","type":1,"options":[]}]),
        json!([{"name":"estado","type":3,"value":"contener"}]),
        json!([{"name":"estado","type":1,"options":[]},{"name":"contener","type":1,"options":[]}]),
    ] {
        let mut input = payload("antiraid");
        input["data"]["options"] = options;
        assert_eq!(
            translate(input).unwrap().0,
            Operation::AntiRaid(Containment::Start)
        );
    }
    // Resolver las diferencias cambia reglas. Compararlas, no.
    let mut input = payload("automod");
    let choice = json!([{"name":"accion","type":3,"value":"adoptar"}]);
    input["data"]["options"] = json!([{"name":"sincronizar","type":1,"options":choice}]);
    assert_eq!(
        translate(input).unwrap().0,
        Operation::AutoMod(Containment::Start)
    );
}

#[test]
fn a_pause_says_that_native_rules_keep_working() {
    let app = Application::default();
    let mut paused = Modules::ALL_ENABLED;
    paused.set(Module::Moderation, false);
    let mode = Mode::Public("https://example.org/source.zip".parse().unwrap());
    let ask = |name: &str, action: &str, permissions: &str| {
        let mut input = payload(name);
        input["member"]["permissions"] = json!(permissions);
        input["data"]["options"] = json!([{"name": action, "type": 1, "options": []}]);
        content(&app, input, paused, &mode, &COMPLETE)
    };
    let text = ask("automod", "activar", "32");
    assert!(text.contains("siguen funcionando en Discord"), "{text}");
    assert!(text.contains("`/automod desactivar`"), "{text}");
    let text = ask("automod", "activar", "0");
    assert!(!text.contains("siguen funcionando"), "{text}");
    let text = ask("purga", "ejecutar", "8192");
    assert!(text.contains(PAUSED) && !text.contains("AutoMod"), "{text}");
}

#[test]
fn only_known_consultations_of_penalties_survive_a_pause() {
    let option = |name: &str| json!([{"name": name, "type": 1, "options": []}]);
    for (options, expected) in [
        (option("ban-temporal"), PenaltyAction::Create),
        (option("programar"), PenaltyAction::Create),
        (option("cancelar"), PenaltyAction::Manage),
        (option("pendientes"), PenaltyAction::Manage),
        (option("revisar"), PenaltyAction::Manage),
        (option("historial"), PenaltyAction::Manage),
        // Lo desconocido se trata como un alta.
        (option("otra"), PenaltyAction::Create),
        (json!([]), PenaltyAction::Create),
    ] {
        let mut input = payload("moderacion");
        input["data"]["options"] = options.clone();
        let (operation, _) = translate(input).unwrap();
        assert_eq!(operation, Operation::Penalties(expected), "{options}");
    }
    // Todo lo registrado tiene que estar clasificado arriba.
    let mut all = definitions().map(|definition| serde_json::to_value(definition).unwrap());
    let entry = all.find(|entry| entry["name"] == "moderacion").unwrap();
    let names: Vec<_> = entry["options"].as_array().unwrap().iter().collect();
    let mut names: Vec<_> = names.iter().map(|o| o["name"].as_str().unwrap()).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "ban-temporal",
            "cancelar",
            "historial",
            "pendientes",
            "programar",
            "revisar"
        ]
    );
}

#[test]
fn reviews_and_penalties_are_offered_independently() {
    let mode = Mode::Public("https://example.org/source.zip".parse().unwrap());
    for (reviews, penalties) in [(false, false), (true, false), (false, true)] {
        let features = Features {
            reviews,
            penalties,
            ..COMPLETE
        };
        let text = help_for(json!("8"), &mode, &features);
        let names = listed(&text);
        assert_eq!(names.contains(&"denuncia"), reviews, "{text}");
        assert_eq!(names.contains(&"apelacion"), reviews, "{text}");
        assert_eq!(names.contains(&"moderacion"), penalties, "{text}");
    }
}

#[test]
fn only_loading_the_directory_needs_permission() {
    let option = json!({"name": "texto", "type": 3, "value": "Hola"});
    let page = json!({"name": "pagina", "type": 4, "value": 2});
    for (action, options, needs) in [
        ("reglas", json!([]), false),
        ("canales", json!([page]), false),
        ("reglas", json!([option]), true),
        ("canales", json!([page, option]), true),
        // Un dato de otro tipo no se toma por una consulta.
        (
            "canales",
            json!([{"name": "pagina", "type": 3, "value": "2"}]),
            true,
        ),
    ] {
        let mut input = payload("directorio");
        input["data"]["options"] = json!([{"name": action, "type": 1, "options": options}]);
        for (permissions, allowed) in [("0", !needs), ("32", true)] {
            input["member"]["permissions"] = json!(permissions);
            let (operation, capabilities) = translate(input.clone()).unwrap();
            let access = everywhere(capabilities);
            assert_eq!(access.check(operation).is_ok(), allowed, "{input}");
        }
    }
}
