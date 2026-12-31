// SPDX-License-Identifier: AGPL-3.0-only
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use bot_application::{access::Granted, modules::Modules};
use serde_json::{Value, json};
use serenity::all::GuildId;

use super::*;
use crate::{Mode, fake, gateway::NEEDS_INTENT, settings::Store, translate::SHORTENED};

const ALL_CHECKS: [Check; 9] = [
    Check::Active,
    Check::Dependency,
    Check::Configured,
    Check::ChannelKind,
    Check::ChannelVisible,
    Check::BotPermission,
    Check::RoleAllowed,
    Check::BotRank,
    Check::ActorRank,
];
/// Los identificadores más largos que Discord puede enviar.
const CHANNEL: ChannelId = ChannelId::new(u64::MAX - 1);
const ROLE: RoleId = RoleId::new(u64::MAX - 2);
const COMPLETE: Installation = Installation {
    saves: true,
    sees_members: true,
    birthdays: true,
};
const BARE: Installation = Installation {
    saves: false,
    sees_members: false,
    birthdays: false,
};

fn invoke(name: &str, action: &str, arguments: Value) -> CommandInteraction {
    let options = json!([{"type": 1, "name": action, "options": arguments}]);
    raw(name, options)
}

fn raw(name: &str, options: Value) -> CommandInteraction {
    let resolved = json!({
        "channels": {
            "200": {"id": "200", "type": 0, "name": "texto", "permissions": "0"},
            "201": {"id": "201", "type": 5, "name": "anuncios", "permissions": "0"},
            "202": {"id": "202", "type": 2, "name": "voz", "permissions": "0"}
        },
        "roles": {"10": fake::role("10", 1, 0)}
    });
    fake::command(name, options, resolved)
}

fn function(key: &str) -> Value {
    json!({"type": 3, "name": "funcion", "value": key})
}

fn place(id: &str) -> Value {
    json!({"type": 7, "name": "canal", "value": id})
}

fn rank(id: &str) -> Value {
    json!({"type": 8, "name": "rol", "value": id})
}

fn found(feature: Feature, problems: &[Check], unverified: &[Check]) -> Finding {
    Finding {
        feature,
        outcome: Outcome::Checked {
            problems: problems.to_vec(),
            unverified: unverified.to_vec(),
        },
        missing: Permissions::empty(),
        channel: Some(CHANNEL),
        role: None,
    }
}

/// Comprueba que la respuesta entre entera con el enlace más largo que se admite.
fn assert_fits(text: &str) {
    let base = "https://example.org/";
    let source = format!("{base}{}", "a".repeat(1024 - base.len()));
    let mode = Mode::Public(source.parse().unwrap());
    let answer = translate::with_footer(text.into(), &mode);
    assert!(
        !answer.contains(SHORTENED) && answer.starts_with(text),
        "{} {text}",
        text.encode_utf16().count()
    );
    assert!(answer.encode_utf16().count() <= 2000);
}

/// El recorte depende solo del largo, así que alcanza con probar el texto más largo.
fn keep_longest(longest: &mut String, text: String) {
    if text.encode_utf16().count() > longest.encode_utf16().count() {
        *longest = text;
    }
}

/// Los textos no exponen detalles internos ni números sueltos.
fn assert_clean(text: &str) {
    assert!(!text.is_empty());
    for hidden in [
        "HTTP",
        "Some(",
        "None",
        "Check",
        "Rejection",
        "Finding",
        "@everyone",
    ] {
        assert!(!text.contains(hidden), "{hidden}: {text}");
    }
    let bare = text
        .replace(&format!("<#{CHANNEL}>"), "")
        .replace(&format!("<@&{ROLE}>"), "");
    let digits = bare.split(|c: char| !c.is_ascii_digit());
    assert!(digits.map(str::len).max() <= Some(2), "{text}");
}

#[test]
fn registered_options_match_the_contract() {
    let menu = json!(options());
    let names = |options: &Value| -> Vec<String> {
        let options = options.as_array().unwrap().iter();
        options
            .map(|option| option["name"].as_str().unwrap().into())
            .collect()
    };
    assert_eq!(
        names(&menu),
        [
            "permisos",
            "canal",
            "modulos",
            "servidor",
            "latencia",
            "almacenamiento"
        ]
    );
    let review = &menu[0]["options"];
    assert_eq!(names(review), ["funcion", "canal", "rol"]);
    assert_eq!(review[0]["required"], true);
    for option in [&review[1], &review[2], &menu[1]["options"][0]] {
        assert_ne!(option["required"], true);
    }
    for option in [&review[1], &menu[1]["options"][0]] {
        assert_eq!(option["type"], 7);
        assert_eq!(option["channel_types"], json!([0, 5]));
    }
    assert_eq!(review[2]["type"], 8);
    assert!(menu[2]["options"].as_array().is_none_or(Vec::is_empty));
    let access = json!(access_options());
    assert_eq!(names(&access), ["comprobar"]);
    assert_ne!(access[0]["options"][0]["required"], true);
    assert_eq!(access[0]["options"][0]["choices"], review[0]["choices"]);
    for option in [&menu[0], &menu[1], &menu[2], &access[0]] {
        assert_eq!(option["type"], 1);
    }
}

#[test]
fn every_registered_choice_round_trips() {
    let menu = json!(options());
    let choices = menu[0]["options"][0]["choices"].as_array().unwrap();
    assert_eq!(choices.len(), Feature::ALL.len());
    for (choice, feature) in choices.iter().zip(Feature::ALL) {
        let key = choice["value"].as_str().unwrap();
        assert_eq!(key, feature.command());
        let alone = invoke("diagnostico", "permisos", json!([function(key)]));
        assert_eq!(parse(&alone), Ok(Request::Feature(feature, None, None)));
        // Discord puede enviar las opciones en otro orden.
        let placed = json!([place("201"), function(key)]);
        let placed = invoke("diagnostico", "permisos", placed);
        let channel = Some(ChannelId::new(201));
        assert_eq!(parse(&placed), Ok(Request::Feature(feature, channel, None)));
        let own = invoke("acceso", "comprobar", json!([function(key)]));
        assert_eq!(parse_access(&own), Some(Some(feature)));
    }
    let full = json!([function("panel-roles"), place("200"), rank("10")]);
    assert_eq!(
        parse(&invoke("diagnostico", "permisos", full)),
        Ok(Request::Feature(
            Feature::RolePanel,
            Some(ChannelId::new(200)),
            Some(RoleId::new(10))
        ))
    );
    for (arguments, channel) in [
        (json!([]), None),
        (json!([place("200")]), Some(ChannelId::new(200))),
    ] {
        let command = invoke("diagnostico", "canal", arguments);
        assert_eq!(parse(&command), Ok(Request::Channel(channel)));
    }
    let modules = invoke("diagnostico", "modulos", json!([]));
    assert_eq!(parse(&modules), Ok(Request::Modules));
    let all = invoke("acceso", "comprobar", json!([]));
    assert_eq!(parse_access(&all), Some(None));
}

#[tokio::test]
async fn invalid_requests_are_rejected_without_asking_discord() {
    let queries = Arc::new(AtomicUsize::new(0));
    let seen = queries.clone();
    let discord = fake::Discord::start(move |_, _| {
        seen.fetch_add(1, Ordering::SeqCst);
        (500, json!({}))
    })
    .await;
    let store = Store::at(None, GuildId::new(42)).unwrap();
    let instance = Instance {
        store: &store,
        sees_members: true,
        birthdays: true,
        cases: true,
        history: true,
        grants: Some(0),
    };
    let panel = || function("panel-roles");
    let sub = |name: &str| json!({"type": 1, "name": name, "options": []});
    let permissions = |arguments| invoke("diagnostico", "permisos", arguments);
    let cases = [
        permissions(json!([])),
        permissions(json!([place("200")])),
        permissions(json!([panel(), panel()])),
        permissions(json!([panel(), place("200"), place("201")])),
        permissions(json!([panel(), rank("10"), rank("10")])),
        permissions(json!([panel(), {"type": 3, "name": "otra", "value": "x"}])),
        permissions(json!([function("dado")])),
        permissions(json!([function("Panel-roles")])),
        permissions(json!([{"type": 4, "name": "funcion", "value": 1}])),
        permissions(json!([panel(), {"type": 3, "name": "canal", "value": "200"}])),
        permissions(json!([panel(), {"type": 3, "name": "rol", "value": "10"}])),
        // Un canal de voz o un recurso que Discord no acompañó no salen del menú.
        permissions(json!([panel(), place("202")])),
        permissions(json!([panel(), place("999")])),
        permissions(json!([panel(), rank("999")])),
        invoke("diagnostico", "canal", json!([panel()])),
        invoke("diagnostico", "canal", json!([rank("10")])),
        invoke("diagnostico", "canal", json!([place("200"), place("200")])),
        invoke("diagnostico", "canal", json!([place("202")])),
        invoke("diagnostico", "modulos", json!([panel()])),
        invoke("diagnostico", "otro", json!([])),
        invoke("diagnostico", "comprobar", json!([])),
        raw("diagnostico", json!([])),
        raw("diagnostico", json!([sub("modulos"), sub("modulos")])),
        raw("diagnostico", json!([panel()])),
        invoke("acceso", "modulos", json!([])),
    ];
    for command in &cases {
        let answer = run(&discord.http, command, GuildId::new(42), &instance, 0).await;
        assert_eq!(answer, INVALID, "{:?}", command.data.options);
    }
    // El rol solo tiene sentido en los paneles. Se explica en lugar de ignorarlo.
    for feature in Feature::ALL {
        if feature == Feature::RolePanel {
            continue;
        }
        let command = permissions(json!([function(feature.command()), rank("10")]));
        let answer = run(&discord.http, &command, GuildId::new(42), &instance, 0).await;
        assert!(answer.contains("`rol`") && answer.contains("`panel-roles`"));
    }
    assert_eq!(queries.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn valid_requests_reach_the_checks_and_hide_their_failures() {
    let queries = Arc::new(AtomicUsize::new(0));
    let seen = queries.clone();
    let discord = fake::Discord::start(move |_, _| {
        seen.fetch_add(1, Ordering::SeqCst);
        (500, json!({"message": "fallo interno", "code": 0}))
    })
    .await;
    let store = Store::at(None, GuildId::new(42)).unwrap();
    let instance = Instance {
        store: &store,
        sees_members: true,
        birthdays: true,
        cases: true,
        history: true,
        grants: Some(0),
    };
    let ask = async |action, arguments| {
        let command = invoke("diagnostico", action, arguments);
        run(&discord.http, &command, GuildId::new(42), &instance, 0).await
    };
    let modules = ask("modulos", json!([])).await;
    assert!(modules.contains("Moderación · listo"), "{modules}");
    assert!(modules.contains(UNSAVED), "{modules}");
    assert_eq!(queries.load(Ordering::SeqCst), 0);
    let generic = describe_rejection(Rejection::Unconfirmed);
    assert_eq!(ask("canal", json!([])).await, generic);
    let after_channel = queries.load(Ordering::SeqCst);
    assert!(after_channel > 0);
    let panel = json!([function("panel-roles")]);
    assert_eq!(ask("permisos", panel).await, generic);
    assert!(queries.load(Ordering::SeqCst) > after_channel);
    // Un canal que esta persona no ve se rechaza sin nombrarlo.
    let hidden = ask("canal", json!([place("200")])).await;
    assert_eq!(hidden, describe_rejection(Rejection::Channel));
    assert!(discord.changes().is_empty());
}

#[test]
fn invalid_access_requests_are_rejected() {
    let all = Access {
        capabilities: translate::capabilities(Permissions::ADMINISTRATOR),
        granted: Granted::NONE,
        modules: Modules::ALL_ENABLED,
    };
    let ban = || function("banear");
    for command in [
        raw("acceso", json!([])),
        raw("acceso", json!([ban()])),
        invoke("acceso", "permisos", json!([])),
        invoke("diagnostico", "comprobar", json!([])),
        invoke("acceso", "comprobar", json!([ban(), ban()])),
        invoke("acceso", "comprobar", json!([function("ping")])),
        invoke("acceso", "comprobar", json!([place("200")])),
        invoke("acceso", "comprobar", json!([ban(), place("200")])),
        invoke(
            "acceso",
            "comprobar",
            json!([{"type": 5, "name": "funcion", "value": true}]),
        ),
    ] {
        assert_eq!(own_access(&command, all), INVALID);
    }
}

#[test]
fn a_clean_result_is_only_shown_when_everything_was_checked() {
    let clean = describe_feature(&found(Feature::Welcome, &[], &[]), COMPLETE);
    assert!(clean.starts_with("**No encontré problemas en `/bienvenida`.**\n"));
    assert!(!clean.contains("verificar"), "{clean}");
    for feature in Feature::ALL {
        for check in ALL_CHECKS {
            let text = describe_feature(&found(feature, &[], &[check]), COMPLETE);
            let first = text.lines().next().unwrap();
            assert!(
                first.ends_with("pero quedó algo sin verificar.**"),
                "{text}"
            );
            assert!(text.contains("\n**Sin verificar**\n- "), "{text}");
            assert!(!text.contains("\n1. "), "{text}");
            assert_clean(&text);
        }
    }
}

#[test]
fn each_problem_brings_its_own_correction() {
    let text = |feature, check| {
        let mut finding = found(feature, &[check], &[]);
        finding.role = matches!(feature, Feature::RolePanel | Feature::AutoRole).then_some(ROLE);
        let text = describe_feature(&finding, COMPLETE);
        assert!(
            text.contains("tiene 1 problema por resolver.**\n"),
            "{text}"
        );
        assert!(text.contains("\n1. ") && !text.contains("\n2. "), "{text}");
        assert_clean(&text);
        text
    };
    let paused = text(Feature::RolePanel, Check::Active);
    assert!(paused.contains("`/modulos activar`"));
    assert!(paused.contains("**Roles automáticos y paneles**"));
    for (feature, command) in [
        (Feature::Welcome, "`/bienvenida activar`"),
        (Feature::Farewell, "`/despedida activar`"),
        (Feature::AutoRole, "`/rol-automatico activar`"),
        (Feature::Birthdays, "`/cumple-avisos activar`"),
    ] {
        let setup = text(feature, Check::Configured);
        // También ocurre si se borró lo que estaba guardado.
        assert!(
            setup.contains("válido") && setup.contains(command),
            "{setup}"
        );
    }
    let hidden = text(Feature::Welcome, Check::ChannelVisible);
    assert!(hidden.contains(&format!("El bot no ve <#{CHANNEL}>")));
    assert!(hidden.contains("**Ver canal**"));
    let sensitive = text(Feature::RolePanel, Check::RoleAllowed);
    assert!(sensitive.contains(&format!("<@&{ROLE}>")));
    let bot = text(Feature::RolePanel, Check::BotRank);
    let person = text(Feature::RolePanel, Check::ActorRank);
    assert!(bot.contains("El rol del bot") && !bot.contains("Tu rol"));
    assert!(person.contains("Tu rol") && !person.contains("rol del bot"));
    for feature in Feature::ALL {
        for check in ALL_CHECKS {
            text(feature, check);
        }
    }
}

#[test]
fn problems_keep_their_order_and_stay_apart_from_the_unverified() {
    let mut finding = found(
        Feature::RolePanel,
        &[Check::Active, Check::BotPermission, Check::BotRank],
        &[Check::Configured, Check::ActorRank],
    );
    finding.missing = Permissions::MANAGE_ROLES | Permissions::SEND_MESSAGES;
    finding.role = Some(ROLE);
    let text = describe_feature(&finding, COMPLETE);
    let position = |part: &str| text.find(part).unwrap_or_else(|| panic!("{part}: {text}"));
    let parts = [
        "tiene 4 problemas por resolver",
        "1. El módulo",
        "2. Al bot le falta **Gestionar roles**",
        "3. Al bot le falta **Enviar mensajes** en <#",
        "4. El rol del bot",
        "**Sin verificar**",
        "la configuración",
        "si tu rol",
    ];
    assert!(parts.windows(2).all(|p| position(p[0]) < position(p[1])));
    assert!(text.contains("**Ajustes del servidor → Roles**"));
    assert!(!text.contains("Administrador"), "{text}");
}

#[test]
fn permissions_use_their_spanish_names() {
    for (permission, name) in [
        (Permissions::VIEW_CHANNEL, "Ver canal"),
        (Permissions::SEND_MESSAGES, "Enviar mensajes"),
        (Permissions::SEND_POLLS, "Crear encuestas"),
        (
            Permissions::READ_MESSAGE_HISTORY,
            "Leer el historial de mensajes",
        ),
        (Permissions::MANAGE_MESSAGES, "Gestionar mensajes"),
        (Permissions::MANAGE_ROLES, "Gestionar roles"),
        (Permissions::MANAGE_GUILD, "Gestionar servidor"),
        (
            Permissions::MODERATE_MEMBERS,
            "Aislar temporalmente a miembros",
        ),
        (Permissions::KICK_MEMBERS, "Expulsar miembros"),
        (Permissions::BAN_MEMBERS, "Banear miembros"),
    ] {
        let mut finding = found(Feature::Purge, &[Check::BotPermission], &[]);
        finding.missing = permission;
        let text = describe_feature(&finding, COMPLETE);
        assert!(text.contains(&format!("le falta **{name}**")), "{text}");
    }
    // Un permiso sin nombre conocido no oculta el problema ni sugiere dar todos.
    for missing in [Permissions::USE_SOUNDBOARD, Permissions::ADMINISTRATOR] {
        let mut finding = found(Feature::Purge, &[Check::BotPermission], &[]);
        finding.missing = missing;
        let text = describe_feature(&finding, COMPLETE);
        assert!(text.contains("1. Al bot le falta un permiso"), "{text}");
        assert!(!text.contains("Administrador"), "{text}");
    }
}

#[test]
fn a_hidden_channel_is_not_reported_twice() {
    let both = [Check::ChannelVisible, Check::BotPermission];
    let mut finding = found(Feature::Reminder, &both, &[]);
    finding.missing = Permissions::VIEW_CHANNEL;
    let text = describe_feature(&finding, COMPLETE);
    assert_eq!(text.matches("Ver canal").count(), 1, "{text}");
    assert!(text.contains("1 problema por resolver"), "{text}");
    finding.missing |= Permissions::SEND_MESSAGES;
    let text = describe_feature(&finding, COMPLETE);
    assert_eq!(text.matches("Ver canal").count(), 1, "{text}");
    assert!(text.contains("2. Al bot le falta **Enviar mensajes**"));
}

#[test]
fn a_missing_dependency_names_what_the_installation_lacks() {
    let text = |feature, installation| {
        describe_feature(&found(feature, &[Check::Dependency], &[]), installation)
    };
    let no_intent = Installation {
        sees_members: false,
        ..COMPLETE
    };
    for feature in [Feature::Welcome, Feature::Farewell, Feature::AutoRole] {
        let intent = text(feature, no_intent);
        assert!(intent.contains(NEEDS_INTENT.trim_start()), "{intent}");
        assert!(!intent.contains(UNSAVED));
        let both = text(feature, BARE);
        assert!(
            both.contains(UNSAVED) && both.contains("2 problemas"),
            "{both}"
        );
    }
    let no_vault = Installation {
        birthdays: false,
        ..COMPLETE
    };
    assert!(text(Feature::Birthdays, no_vault).contains(birthdays::UNAVAILABLE));
    // Cada función menciona solo lo que ella necesita.
    let reminder = text(Feature::Reminder, BARE);
    assert!(reminder.contains(UNSAVED));
    assert!(!reminder.contains("Intent") && !reminder.contains("cumpleaños"));
    assert!(text(Feature::Poll, BARE).contains("1. A esta instalación"));
}

#[test]
fn hierarchy_hints_depend_on_the_function() {
    let ranks = [Check::RoleAllowed, Check::BotRank, Check::ActorRank];
    for unverified in [&ranks[..], &[]] {
        let mut finding = found(Feature::RolePanel, &[], unverified);
        let text = describe_feature(&finding, COMPLETE);
        assert!(text.contains("opción `rol`"), "{text}");
        assert_eq!(text.matches("\n- ").count(), 1, "{text}");
        assert!(text.contains("quedó algo sin verificar"), "{text}");
        // Reintentar no cambia nada si falta elegir el rol.
        assert!(!text.contains("Probá de nuevo"), "{text}");
        finding.role = Some(ROLE);
        assert!(!describe_feature(&finding, COMPLETE).contains("opción `rol`"));
    }
    for feature in [Feature::Timeout, Feature::Kick, Feature::Ban] {
        for unverified in [&ranks[1..], &[]] {
            let text = describe_feature(&found(feature, &[], unverified), COMPLETE);
            assert!(text.contains("depende de la persona elegida"), "{text}");
            assert_eq!(text.matches("\n- ").count(), 1, "{text}");
        }
    }
    let purge = describe_feature(&found(Feature::Purge, &[], &[]), COMPLETE);
    assert!(!purge.contains("depende de la persona"), "{purge}");
}

#[test]
fn a_person_without_permission_learns_only_which_one_they_need() {
    for feature in Feature::ALL {
        let mut finding = found(feature, &[], &[]);
        finding.outcome = Outcome::Forbidden;
        let plain = describe_feature(&finding, COMPLETE);
        assert!(plain.starts_with("**No tenés permiso"), "{plain}");
        assert!(plain.contains(&format!("`/{}`", feature.command())));
        // Aunque la revisión trajera más datos, no se muestran.
        finding.missing = Permissions::SEND_MESSAGES;
        finding.role = Some(ROLE);
        assert_eq!(describe_feature(&finding, BARE), plain);
        for leak in ["pausa", "bot", "<#", "<@&", "verificar"] {
            assert!(!plain.contains(leak), "{leak}: {plain}");
        }
        assert_clean(&plain);
    }
    let mut finding = found(Feature::AntiSpam, &[], &[]);
    finding.outcome = Outcome::Forbidden;
    let text = describe_feature(&finding, COMPLETE);
    assert!(text.contains("**Gestionar servidor** y **Gestionar mensajes**"));
}

#[test]
fn an_unconfirmed_access_and_every_rejection_stay_generic() {
    let mut finding = found(Feature::RolePanel, &[], &[]);
    finding.outcome = Outcome::Unconfirmed;
    finding.missing = Permissions::SEND_MESSAGES;
    finding.role = Some(ROLE);
    let unconfirmed = describe_feature(&finding, BARE);
    assert_eq!(unconfirmed, describe_rejection(Rejection::Unconfirmed));
    for rejection in [
        Rejection::Channel,
        Rejection::Role,
        Rejection::Access,
        Rejection::Unconfirmed,
    ] {
        let text = describe_rejection(rejection);
        assert_clean(text);
        for leak in [
            "<#",
            "<@&",
            "existe",
            "borr",
            "ajeno",
            "otro servidor",
            "pausa",
        ] {
            assert!(!text.contains(leak), "{leak}: {text}");
        }
    }
}

fn reviewed(visible: Fact, granted: Option<Permissions>) -> String {
    reviewed_in(visible, granted, false)
}

fn reviewed_in(visible: Fact, granted: Option<Permissions>, thread: bool) -> String {
    let finding = ChannelFinding {
        channel: CHANNEL,
        visible,
        granted,
    };
    let text = describe_channel(&finding, thread);
    assert!(
        text.lines()
            .next()
            .unwrap()
            .contains(&format!("<#{CHANNEL}>"))
    );
    assert_clean(&text);
    text
}

#[test]
fn a_channel_lists_what_the_bot_has_and_what_each_gap_affects() {
    let base = Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES;
    let text = reviewed(Fact::Yes, Some(base));
    assert!(text.contains("**El bot ve <#"), "{text}");
    assert!(text.contains("Tiene: Enviar mensajes"), "{text}");
    for (name, command) in [
        ("**Crear encuestas**", "`/encuesta`"),
        ("**Leer el historial de mensajes**", "`/limpiar`"),
        ("**Gestionar mensajes**", "`/antispam`"),
    ] {
        let line = text.lines().find(|line| line.contains(name)).unwrap();
        assert!(line.contains(command), "{line}");
    }
    // No es un error si la comunidad no usa esas funciones.
    assert!(text.contains("Solo hace falta si usás"), "{text}");
    assert!(!text.contains("problema"), "{text}");
    for granted in [
        Permissions::ADMINISTRATOR,
        base | Permissions::SEND_POLLS
            | Permissions::READ_MESSAGE_HISTORY
            | Permissions::MANAGE_MESSAGES,
    ] {
        let complete = reviewed(Fact::Yes, Some(granted));
        assert!(!complete.contains("Le falta"), "{complete}");
        assert!(complete.contains("Gestionar mensajes"), "{complete}");
        assert!(!complete.contains("Administrador"), "{complete}");
    }
}

#[test]
fn a_channel_tells_apart_hidden_from_unknown() {
    let hidden = reviewed(Fact::No, Some(Permissions::empty()));
    assert!(hidden.contains("**El bot no ve <#"));
    assert!(hidden.contains("**Ver canal**"), "{hidden}");
    // Sin ver el canal ningún permiso rige, y no se sabe cuáles están otorgados.
    assert!(!hidden.contains("Le falta"), "{hidden}");
    assert!(hidden.contains("**Sin verificar**\n- los demás permisos"));
    let unknown = reviewed(Fact::Unknown, None);
    assert!(unknown.starts_with("**No pude comprobar si el bot ve <#"));
    assert!(unknown.contains("**Sin verificar**"), "{unknown}");
    assert!(!unknown.contains("no ve ") && !unknown.contains("falta"));
    let partial = reviewed(Fact::Yes, None);
    assert!(partial.contains("**Sin verificar**"), "{partial}");
    assert!(!partial.contains("Le falta") && !partial.contains("Tiene"));
}

#[test]
fn a_thread_uses_its_own_permission_and_functions() {
    let base = Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES;
    let muted = reviewed_in(Fact::Yes, Some(base), true);
    let line = |name: &str| muted.lines().find(|line| line.contains(name));
    let writing = line("- **Enviar mensajes en hilos**").unwrap();
    assert!(writing.contains("`/recordatorio`"), "{muted}");
    // Los avisos y el antispam no funcionan en hilos.
    for command in ["bienvenida", "despedida", "cumple-avisos", "antispam"] {
        assert!(!muted.contains(command), "{command}: {muted}");
    }
    assert!(
        line("**Gestionar mensajes**")
            .unwrap()
            .contains("`/limpiar`")
    );
    let writes = base | Permissions::SEND_MESSAGES_IN_THREADS;
    let writes = reviewed_in(Fact::Yes, Some(writes), true);
    assert!(
        writes.contains("Tiene: Enviar mensajes en hilos."),
        "{writes}"
    );
    let mut command = invoke("diagnostico", "canal", json!([]));
    assert!(!in_thread(&command));
    for (kind, thread) in [(0, false), (5, false), (10, true), (11, true), (12, true)] {
        let mut input = json!({"id": "102", "type": kind, "name": "acá", "permissions": "0"});
        if thread {
            input["parent_id"] = json!("200");
            input["thread_metadata"] = json!({
                "archived": false, "auto_archive_duration": 60, "locked": false,
                "archive_timestamp": "2026-01-01T00:00:00Z"
            });
        }
        command.channel = Some(serde_json::from_value(input).unwrap());
        assert_eq!(in_thread(&command), thread, "{kind}");
    }
}

#[test]
fn module_names_match_the_ones_in_the_menu() {
    let menu = json!(crate::admin::options());
    let labels: Vec<_> = menu[1]["options"][0]["choices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|choice| choice["name"].as_str().unwrap())
        .collect();
    assert_eq!(Module::ALL.map(module_name).to_vec(), labels);
}

fn states(state: ModuleState) -> Vec<ModuleFinding> {
    let all = Module::ALL.into_iter();
    all.map(|module| ModuleFinding { module, state }).collect()
}

#[test]
fn each_module_state_has_its_next_step() {
    let ready = describe_modules(&states(ModuleState::Ready), COMPLETE);
    assert!(ready.starts_with("**Los 7 módulos están listos.**\n"));
    // La vista no consulta a Discord y lo aclara incluso si no hay problemas.
    assert!(ready.contains("**Sin verificar**") && ready.contains("permisos del bot"));
    assert!(ready.contains("si todavía existen"));
    let paused = describe_modules(&states(ModuleState::Paused), COMPLETE);
    assert!(paused.starts_with("**0 de 7 módulos listos.**\n"));
    assert_eq!(paused.matches("en pausa").count(), 7, "{paused}");
    assert!(paused.contains("`/modulos activar`"));
    let setup = describe_modules(&states(ModuleState::Unconfigured), COMPLETE);
    assert!(setup.contains("`/bienvenida activar`"));
    assert!(setup.contains("`/rol-automatico activar`"));
    let lacking = describe_modules(&states(ModuleState::MissingDependency), BARE);
    assert_eq!(lacking.matches(UNSAVED).count(), 1, "{lacking}");
    assert_eq!(lacking.matches(NEEDS_INTENT.trim_start()).count(), 1);
    // Sin causa conocida no se inventa una.
    let unknown = describe_modules(&states(ModuleState::MissingDependency), COMPLETE);
    assert!(!unknown.contains("Intent") && !unknown.contains(UNSAVED));
    // Los paneles funcionan aunque falte lo que usa el rol automático.
    assert!(unknown.contains("paneles · falta algo en la instalación para el rol automático"));
    let mut mixed = states(ModuleState::Ready);
    mixed[2].state = ModuleState::Paused;
    let mixed = describe_modules(&mixed, COMPLETE);
    assert!(mixed.starts_with("**6 de 7 módulos listos.**\n"));
    assert!(mixed.contains("Roles automáticos y paneles · en pausa"));
    let empty = describe_modules(&[], COMPLETE);
    assert!(empty.starts_with("No pude consultar"), "{empty}");
    for text in [ready, paused, setup, lacking, mixed, empty] {
        assert_clean(&text);
    }
}

fn access(permissions: Permissions, paused: &[Module]) -> Access {
    let mut modules = Modules::ALL_ENABLED;
    for module in paused {
        modules.set(*module, false);
    }
    Access {
        capabilities: translate::capabilities(permissions),
        granted: Granted::NONE,
        modules,
    }
}

#[test]
fn own_access_shows_a_pause_only_to_whoever_has_permission() {
    let ask = |feature: Feature, access| {
        let argument = json!([function(feature.command())]);
        own_access(&invoke("acceso", "comprobar", argument), access)
    };
    for feature in Feature::ALL {
        let name = format!("`/{}`", feature.command());
        let needed = translate::required(translate::operation(feature.command()).unwrap());
        let allowed = ask(feature, access(needed.unwrap(), &[]));
        assert!(allowed.starts_with(&format!("**Podés usar {name}")));
        let denied = ask(feature, access(Permissions::empty(), &[]));
        assert!(denied.starts_with(&format!("**No tenés permiso para usar {name}")));
        assert!(denied.contains("Necesitás **"), "{denied}");
        let hidden = ask(feature, access(Permissions::empty(), &Module::ALL));
        assert_eq!(hidden, denied);
        let paused = ask(feature, access(needed.unwrap(), &Module::ALL));
        // Los saludos no pertenecen a un módulo.
        assert_eq!(paused.contains("en pausa"), feature != Feature::Birthdays);
        for text in [allowed, denied, paused] {
            assert!(text.contains("en este canal"), "{text}");
            assert!(text.contains("No comprueba al bot"), "{text}");
            assert_clean(&text);
        }
    }
}

#[test]
fn own_access_without_a_function_groups_all_of_them() {
    let ask = |access| own_access(&invoke("acceso", "comprobar", json!([])), access);
    let everything = ask(access(Permissions::ADMINISTRATOR, &[]));
    assert!(everything.starts_with("**Podés usar 13 de 13 funciones"));
    let mixed = ask(access(
        Permissions::MANAGE_GUILD,
        &[Module::Polls, Module::Moderation],
    ));
    let line = |start: &str| {
        let mut lines = mixed.lines();
        lines.find(|line| line.starts_with(start)).unwrap_or("")
    };
    assert!(line("Disponibles").contains("`/bienvenida`"), "{mixed}");
    // Moderación también está en pausa, pero esta persona no tiene esos permisos.
    assert_eq!(line("En pausa"), "En pausa: `/encuesta`");
    assert!(mixed.contains("**Banear miembros**: `/banear`"), "{mixed}");
    let none = ask(access(Permissions::empty(), &[]));
    assert!(none.starts_with("**No podés usar ninguna"), "{none}");
    assert_eq!(ask(access(Permissions::empty(), &Module::ALL)), none);
    for text in [&everything, &mixed, &none] {
        assert!(text.contains("No comprueba al bot"));
        for feature in Feature::ALL {
            let name = format!("`/{}`", feature.command());
            assert_eq!(text.matches(&name).count(), 1, "{name}: {text}");
        }
    }
}

/// Permisos del bot que podrían faltar en cada función.
fn needed(feature: Feature) -> Permissions {
    let writes = Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES;
    match feature {
        Feature::RolePanel => writes | Permissions::MANAGE_ROLES,
        Feature::AutoRole => Permissions::MANAGE_ROLES,
        Feature::Poll => writes | Permissions::SEND_POLLS,
        Feature::Purge | Feature::AntiSpam => {
            Permissions::VIEW_CHANNEL
                | Permissions::READ_MESSAGE_HISTORY
                | Permissions::MANAGE_MESSAGES
        }
        Feature::Timeout => Permissions::MODERATE_MEMBERS,
        Feature::Kick => Permissions::KICK_MEMBERS,
        Feature::Ban => Permissions::BAN_MEMBERS,
        _ => writes,
    }
}

#[test]
fn the_longest_function_review_is_not_shortened() {
    let mut longest = String::new();
    for feature in Feature::ALL {
        // Cada condición puede estar bien, mal o sin verificar.
        for mix in 0..3_usize.pow(ALL_CHECKS.len() as u32) {
            let state = |index: usize| mix / 3_usize.pow(index as u32) % 3;
            // Las tres primeras solo suman renglones: si están bien, el texto es más corto.
            if (0..3).any(|index| state(index) == 0) {
                continue;
            }
            // En un canal que la función no admite, no se revisan los permisos. Eso siempre se sabe.
            if state(3) == 2 || (state(3) == 1 && (state(4), state(5)) != (0, 0)) {
                continue;
            }
            let with = |wanted: usize| -> Vec<Check> {
                let all = ALL_CHECKS.into_iter().enumerate();
                all.filter(|(index, _)| state(*index) == wanted)
                    .map(|(_, check)| check)
                    .collect()
            };
            let mut finding = found(feature, &with(1), &with(2));
            finding.missing = needed(feature);
            for role in [None, Some(ROLE)] {
                finding.role = role;
                keep_longest(&mut longest, describe_feature(&finding, BARE));
            }
        }
    }
    assert_fits(&longest);
}

#[test]
fn the_longest_of_the_other_views_is_not_shortened() {
    for bits in 0..1_u8 << 5 {
        let mut granted = Permissions::empty();
        for (index, permission) in [
            Permissions::VIEW_CHANNEL,
            Permissions::SEND_MESSAGES,
            Permissions::SEND_POLLS,
            Permissions::READ_MESSAGE_HISTORY,
            Permissions::MANAGE_MESSAGES,
        ]
        .into_iter()
        .enumerate()
        {
            granted.set(permission, bits & (1 << index) != 0);
        }
        for visible in [Fact::Yes, Fact::No, Fact::Unknown] {
            for thread in [false, true] {
                assert_fits(&reviewed_in(visible, Some(granted), thread));
                assert_fits(&reviewed_in(visible, None, thread));
            }
        }
    }
    let kinds = [
        ModuleState::Ready,
        ModuleState::Paused,
        ModuleState::MissingDependency,
        ModuleState::Unconfigured,
    ];
    let mut longest = String::new();
    for mix in 0..4_usize.pow(7) {
        let mut findings = states(ModuleState::Ready);
        for (index, finding) in findings.iter_mut().enumerate() {
            finding.state = kinds[mix / 4_usize.pow(index as u32) % 4];
        }
        keep_longest(&mut longest, describe_modules(&findings, BARE));
    }
    assert_fits(&longest);
    let relevant = [
        Permissions::MANAGE_GUILD,
        Permissions::MANAGE_ROLES,
        Permissions::MANAGE_MESSAGES,
        Permissions::MODERATE_MEMBERS,
        Permissions::KICK_MEMBERS,
        Permissions::BAN_MEMBERS,
    ];
    for bits in 0..1_u8 << relevant.len() {
        let mut granted = Permissions::empty();
        for (index, permission) in relevant.into_iter().enumerate() {
            granted.set(permission, bits & (1 << index) != 0);
        }
        for paused in [&Module::ALL[..], &[Module::Polls], &[]] {
            let own = access(granted, paused);
            assert_fits(&own_access(&invoke("acceso", "comprobar", json!([])), own));
        }
    }
    for rejection in [
        Rejection::Channel,
        Rejection::Role,
        Rejection::Access,
        Rejection::Unconfirmed,
    ] {
        assert_fits(describe_rejection(rejection));
    }
}
