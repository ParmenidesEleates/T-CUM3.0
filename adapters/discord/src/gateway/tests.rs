// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::{
    fake::{self, BOSS, Discord, TestDir, role},
    settings::Notice,
    translate::tests::{GUILD, event_options, listed, page_count, page_option, payload},
};
use bot_application::modules::Modules;
use futures_util::{FutureExt, SinkExt, StreamExt};
use serde_json::{Value, json};
use serenity::all::{ChannelId, Permissions, RoleId};
use tokio::net::TcpListener;
use tokio_tungstenite::{
    accept_async,
    tungstenite::{Message, protocol::CloseFrame},
};

const ROLE: &str = "PUT /api/v10/guilds/42/members/300/roles/10";
const POST: &str = "POST /api/v10/channels/200/messages";

fn respond(method: &str, path: &str) -> (u16, Value) {
    match (method, path) {
        ("GET", "/guilds/42") => (
            200,
            fake::guild(&[
                role("42", 0, 0),
                role("10", 1, 0),
                role("11", 2, Permissions::BAN_MEMBERS.bits()),
                role("12", 3, Permissions::MANAGE_GUILD.bits()),
            ]),
        ),
        ("GET", "/guilds/42/members/900") => (200, fake::member("900", "12")),
        // Una persona cualquiera, sin más roles que el de todos.
        ("GET", "/guilds/42/members/104") => (200, fake::member("104", "42")),
        ("GET", "/guilds/42/members/105") => (200, fake::member("105", "42")),
        ("GET", "/guilds/42/members/300") => (200, fake::member("300", "42")),
        ("PUT" | "DELETE", _) => (204, Value::Null),
        ("POST", path) if path.ends_with("/test-only/callback") => (204, Value::Null),
        _ => (200, fake::message()),
    }
}

fn configured(auto_role: u64) -> Settings {
    let notice = |text: &str| Some(Notice::new(ChannelId::new(200), text.into()));
    Settings {
        modules: Default::default(),
        reminders: Default::default(),
        welcome: notice("Hola {persona}, esto es {servidor} @everyone"),
        farewell: notice("Chau {persona}"),
        auto_role: Some(RoleId::new(auto_role)),
        birthdays: None,
        antispam: Default::default(),
        automod: Default::default(),
    }
}

fn gateway(auto_role: u64) -> Gateway {
    Gateway {
        app: Arc::default(),
        activity: Arc::default(),
        ready: Arc::default(),
        guild: GUILD,
        mode: Mode::Public("https://example.org/fuentes.zip".parse().unwrap()),
        store: Store::fixed(configured(auto_role)),
        vault: None,
        cases: None,
        grants: None,
        history: None,
        inbox: None,
        jobs: None,
        containment: None,
        entry: None,
        community: None,
        attention: None,
        sees_members: true,
        screening: Mutex::default(),
        safety: Safety::default(),
    }
}

fn person(id: &str, bot: bool, pending: bool) -> Value {
    json!({
        "user": {"id": id, "username": "una_persona", "global_name": "@everyone", "bot": bot},
        "guild_id": "42", "roles": [], "joined_at": "2026-01-01T00:00:00Z",
        "deaf": false, "mute": false, "flags": 0, "pending": pending
    })
}

fn joining(bot: bool, pending: bool) -> Member {
    serde_json::from_value(person("300", bot, pending)).unwrap()
}

fn updated(pending: bool) -> GuildMemberUpdateEvent {
    serde_json::from_value(person("300", false, pending)).unwrap()
}

#[tokio::test]
async fn a_new_person_gets_the_role_and_a_single_mention() {
    let discord = Discord::start(respond).await;
    gateway(10)
        .on_join(&discord.http, &joining(false, false))
        .await;
    let changes = discord.changes();
    assert_eq!(changes.len(), 2, "{changes:?}");
    assert!(changes[0].starts_with(ROLE), "{changes:?}");
    assert!(changes[1].starts_with(POST), "{changes:?}");
    assert!(changes[1].contains("Hola <@300>, esto es prueba @everyone"));
    assert!(
        changes[1].contains("\"allowed_mentions\":{\"parse\":[],\"users\":[\"300\"]"),
        "{changes:?}"
    );
}

#[tokio::test]
async fn the_role_waits_until_the_rules_are_accepted() {
    let discord = Discord::start(respond).await;
    let gateway = gateway(10);
    // Sin un ingreso pendiente, un cambio de perfil no da roles.
    gateway.on_update(&discord.http, &updated(false)).await;
    assert!(discord.changes().is_empty());

    gateway.on_join(&discord.http, &joining(false, true)).await;
    let changes = discord.changes();
    assert!(
        changes.len() == 1 && changes[0].starts_with(POST),
        "{changes:?}"
    );
    gateway.on_update(&discord.http, &updated(true)).await;
    assert!(discord.changes().is_empty());
    gateway.on_update(&discord.http, &updated(false)).await;
    let changes = discord.changes();
    assert!(
        changes.len() == 1 && changes[0].starts_with(ROLE),
        "{changes:?}"
    );
    // Solo una vez, para no devolver un rol quitado a mano.
    gateway.on_update(&discord.http, &updated(false)).await;
    assert!(discord.changes().is_empty());

    gateway.on_join(&discord.http, &joining(false, true)).await;
    let user = joining(false, true).user;
    gateway.on_leave(&discord.http, GUILD, &user).await;
    assert!(gateway.screening.lock().await.is_empty());
}

#[tokio::test]
async fn leaving_the_server_deletes_the_birthday() {
    let discord = Discord::start(respond).await;
    let dir = TestDir::new("salida");
    let vault = Arc::new(Vault::open(&dir, GUILD, [7; 32]).unwrap());
    let user = joining(false, false).user;
    let date = crate::vault::Birthday { day: 5, month: 3 };
    vault.set(user.id, date).await.unwrap();
    let mut gateway = gateway(10);
    gateway.vault = Some(vault.clone());
    // Salir de otro servidor no afecta la fecha guardada para este.
    gateway
        .on_leave(&discord.http, GuildId::new(43), &user)
        .await;
    assert_eq!(vault.get(user.id).await, Some(date));
    gateway.on_leave(&discord.http, GUILD, &user).await;
    let reopened = Vault::open(&dir, GUILD, [7; 32]).unwrap();
    assert_eq!(reopened.get(user.id).await, None);
}

#[tokio::test]
async fn a_role_that_became_powerful_is_not_given() {
    let discord = Discord::start(respond).await;
    let gateway = gateway(11);
    gateway.on_join(&discord.http, &joining(false, false)).await;
    let changes = discord.changes();
    assert!(
        changes.len() == 1 && changes[0].starts_with(POST),
        "{changes:?}"
    );

    gateway
        .on_button(&discord.http, &button("rol:11", &[]))
        .await;
    let changes = discord.changes();
    assert!(
        changes.iter().all(|change| !change.starts_with("PUT")),
        "{changes:?}"
    );
}

#[tokio::test]
async fn goodbye_uses_the_username_and_mentions_nobody() {
    let discord = Discord::start(respond).await;
    let user = joining(false, false).user;
    gateway(10).on_leave(&discord.http, GUILD, &user).await;
    let changes = discord.changes();
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert!(
        changes[0].contains(r"Chau **una\\_persona**"),
        "{changes:?}"
    );
    assert!(
        changes[0].contains("\"allowed_mentions\":{\"parse\":[],\"users\":[]"),
        "{changes:?}"
    );
}

#[tokio::test]
async fn bots_other_servers_and_private_mode_are_ignored() {
    let discord = Discord::start(respond).await;
    let mut gateway = gateway(10);
    gateway.on_join(&discord.http, &joining(true, false)).await;
    let mut other = joining(false, false);
    other.guild_id = GuildId::new(43);
    gateway.on_join(&discord.http, &other).await;
    gateway.mode = Mode::Private(UserId::new(1));
    gateway.on_join(&discord.http, &joining(false, false)).await;
    let user = joining(false, false).user;
    gateway.on_leave(&discord.http, GUILD, &user).await;
    assert!(discord.changes().is_empty());
}

fn button(custom_id: &str, roles: &[&str]) -> ComponentInteraction {
    let mut member = person("300", false, false);
    member["roles"] = json!(roles);
    member["permissions"] = json!("0");
    serde_json::from_value(json!({
        "type": 3, "id": "100", "application_id": "101", "guild_id": "42", "channel_id": "102",
        "data": {"custom_id": custom_id, "component_type": 2}, "member": member,
        "message": fake::message(),
        "app_permissions": "8", "token": "test-only", "version": 1, "locale": "es-ES",
        "entitlements": [], "attachment_size_limit": 10485760
    }))
    .unwrap()
}

#[tokio::test]
async fn a_button_gives_or_removes_only_its_role() {
    let discord = Discord::start(respond).await;
    discord.http.set_application_id(101.into());
    let gateway = gateway(10);
    for (roles, method, answer) in [
        (&[][..], "PUT", "Te di el rol <@&10>."),
        (&["10"][..], "DELETE", "Te quité el rol <@&10>."),
    ] {
        gateway
            .on_button(&discord.http, &button("rol:10", roles))
            .await;
        let changes = discord.changes();
        assert_eq!(changes.len(), 3, "{changes:?}");
        let expected = format!("{method} /api/v10/guilds/42/members/300/roles/10");
        assert!(changes[1].starts_with(&expected), "{changes:?}");
        assert!(changes[2].contains(answer), "{changes:?}");
    }
    for unknown in ["rol:", "rol:0", "rol:x", "otro:10"] {
        gateway
            .on_button(&discord.http, &button(unknown, &[]))
            .await;
    }
    let mut foreign = button("rol:10", &[]);
    foreign.guild_id = Some(GuildId::new(43));
    gateway.on_button(&discord.http, &foreign).await;
    assert!(discord.changes().is_empty());
}

type Socket = tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>;

/// Acepta una conexión al Gateway simulado y devuelve los permisos que pide.
async fn identified(listener: &TcpListener) -> (Socket, u64) {
    let (stream, _) = listener.accept().await.unwrap();
    let mut socket = accept_async(stream).await.unwrap();
    let hello = json!({"op": 10, "d": {"heartbeat_interval": 40000}});
    socket.send(Message::Text(hello.to_string())).await.unwrap();
    loop {
        let message = socket.next().await.unwrap().unwrap();
        let Ok(message) = serde_json::from_slice::<Value>(&message.into_data()) else {
            continue;
        };
        if message["op"] == 2 {
            return (socket, message["d"]["intents"].as_u64().unwrap());
        }
    }
}

async fn dispatch(socket: &mut Socket, sequence: u64, event: &str, data: Value) {
    let event = json!({"op": 0, "s": sequence, "t": event, "d": data});
    socket.send(Message::Text(event.to_string())).await.unwrap();
}

async fn start_session(socket: &mut Socket) {
    let ready = json!({
        "v": 10, "guilds": [], "session_id": "sesion", "resume_gateway_url": "wss://localhost",
        "user": {
            "id": "101", "username": "bot", "discriminator": "0000", "avatar": null,
            "bot": true, "mfa_enabled": false, "verified": true
        },
        "application": {"id": "101", "flags": 0}
    });
    dispatch(socket, 1, "READY", ready).await;
}

async fn hang_up(mut socket: Socket, code: u16) {
    let frame = CloseFrame {
        code: code.into(),
        reason: "".into(),
    };
    socket.close(Some(frame)).await.unwrap();
    while let Some(Ok(_)) = socket.next().await {}
}

/// Discord simulado que además anuncia un Gateway local.
async fn online() -> (Discord, TcpListener) {
    online_with(respond).await
}

async fn online_with(respond: impl fake::Respond) -> (Discord, TcpListener) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let discord = Discord::start(move |method: &str, path: &str| {
        if !path.starts_with("/gateway") {
            return respond(method, path);
        }
        let limit = json!({"total": 9, "remaining": 9, "reset_after": 0, "max_concurrency": 1});
        (
            200,
            json!({"url": url, "shards": 1, "session_start_limit": limit}),
        )
    })
    .await;
    (discord, listener)
}

fn public() -> Mode {
    Mode::Public("https://example.org/fuentes.zip".parse().unwrap())
}

/// Espera a que el bot pida algo a Discord.
async fn next_changes(discord: &Discord) -> Vec<String> {
    loop {
        let changes = discord.changes();
        if !changes.is_empty() {
            return changes;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// Avisos de mensajes. No incluye el permiso para leer su contenido.
const MESSAGES: u64 = 1 << 9;

const PATIENCE: Duration = Duration::from_secs(10);

fn rejected(result: &serenity::Result<()>) -> bool {
    matches!(
        result,
        Err(serenity::Error::Gateway(
            GatewayError::InvalidAuthentication
        ))
    )
}

#[tokio::test]
async fn retrying_without_the_members_intent_keeps_the_same_instance() {
    let (discord, listener) = online().await;
    // 4014 indica un permiso desactivado. 4004 rechaza el token y termina la prueba.
    let server = async {
        let (mut socket, first) = identified(&listener).await;
        start_session(&mut socket).await;
        dispatch(&mut socket, 2, "INTERACTION_CREATE", payload("ping")).await;
        assert!(next_changes(&discord).await[0].contains("Pong"));
        hang_up(socket, 4014).await;

        let (mut socket, second) = identified(&listener).await;
        start_session(&mut socket).await;
        let mut status = payload("estado");
        status["member"]["permissions"] = json!("32");
        // Cada evento se atiende por separado. La consulta puede adelantarse a la sesión.
        for asked in 1.. {
            dispatch(&mut socket, 1 + asked, "INTERACTION_CREATE", status.clone()).await;
            let answer = next_changes(&discord).await.remove(0);
            let counts = format!("aceptadas: {} · denegadas: 0", 1 + asked);
            assert!(answer.contains(&counts), "{answer}");
            if answer.contains("Sesiones: 2") {
                break;
            }
        }
        let mut protection = payload("proteccion");
        protection["member"]["permissions"] = json!("32");
        dispatch(&mut socket, 90, "INTERACTION_CREATE", protection).await;
        let mut report = String::new();
        while !report.contains("Ingresos ·") {
            report = next_changes(&discord).await.concat();
        }
        // Sin los avisos de ingresos no se informa un cero engañoso.
        assert!(report.contains("sin datos de ingresos"), "{report}");
        hang_up(socket, 4004).await;
        [first, second]
    };
    let (mode, store) = (public(), Store::fixed(Settings::default()));
    let stop = std::future::pending();
    let connection = stay_connected(
        || discord.client(),
        GUILD,
        &mode,
        &store,
        Private::default(),
        stop,
    );
    let both = async { tokio::join!(connection, server) };
    let (result, intents) = timeout(PATIENCE, both).await.unwrap();
    assert!(rejected(&result));
    assert_eq!(intents, [2 | MESSAGES, MESSAGES]);
}

fn only(vault: Arc<Vault>) -> Private {
    Private {
        grants: None,
        history: None,
        inbox: None,
        jobs: None,
        containment: None,
        entry: None,
        community: None,
        attention: None,
        vault: Some(vault),
        cases: None,
    }
}

/// Un almacén con una baja que el disco rechazó y ya se podría guardar.
async fn pending_departure(dir: &TestDir) -> Arc<Vault> {
    let vault = Vault::open(dir, GUILD, [7; 32]).unwrap();
    let date = crate::vault::Birthday { day: 5, month: 3 };
    vault.set(UserId::new(300), date).await.unwrap();
    // Una carpeta con el nombre de la copia impide guardar.
    let blocker = dir.join("cumples-42.tmp");
    std::fs::create_dir(&blocker).unwrap();
    assert!(vault.remove_departed(UserId::new(300)).await.is_err());
    std::fs::remove_dir(&blocker).unwrap();
    assert!(saved_birthday(dir).await);
    Arc::new(vault)
}

async fn saved_birthday(dir: &TestDir) -> bool {
    let vault = Vault::open(dir, GUILD, [7; 32]).unwrap();
    vault.get(UserId::new(300)).await.is_some()
}

#[tokio::test]
async fn an_error_exit_saves_departures_and_keeps_the_error() {
    let (discord, listener) = online().await;
    let dir = TestDir::new("error");
    let vault = pending_departure(&dir).await;
    let server = async {
        let (socket, _) = identified(&listener).await;
        hang_up(socket, 4004).await;
    };
    let (mode, store) = (public(), Store::fixed(Settings::default()));
    let stop = std::future::pending();
    let connection = stay_connected(|| discord.client(), GUILD, &mode, &store, only(vault), stop);
    let both = async { tokio::join!(connection, server) };
    let (result, ()) = timeout(PATIENCE, both).await.unwrap();
    assert!(rejected(&result));
    assert!(!saved_birthday(&dir).await);
}

#[tokio::test]
async fn a_requested_stop_says_goodbye_and_saves_departures() {
    let (discord, listener) = online().await;
    let dir = TestDir::new("detener");
    let vault = pending_departure(&dir).await;
    let (request, requested) = tokio::sync::oneshot::channel();
    let server = async {
        let (mut socket, _) = identified(&listener).await;
        start_session(&mut socket).await;
        dispatch(&mut socket, 2, "INTERACTION_CREATE", payload("ping")).await;
        next_changes(&discord).await;
        request.send(()).unwrap();
        let mut closed = false;
        while let Some(Ok(message)) = socket.next().await {
            closed |= message.is_close();
        }
        closed
    };
    let (mode, store) = (public(), Store::fixed(Settings::default()));
    let stop = async {
        requested.await.unwrap();
        Ok(())
    };
    let connection = stay_connected(|| discord.client(), GUILD, &mode, &store, only(vault), stop);
    let both = async { tokio::join!(connection, server) };
    let (result, closed) = timeout(PATIENCE, both).await.unwrap();
    assert!(result.is_ok());
    assert!(closed);
    assert!(!saved_birthday(&dir).await);
}

#[tokio::test]
async fn a_failed_signal_handler_ends_with_its_error() {
    let (discord, _listener) = online().await;
    let (mode, store) = (public(), Store::fixed(Settings::default()));
    let stop = async { Err(io::Error::other("sin señales")) };
    let connection = stay_connected(
        || discord.client(),
        GUILD,
        &mode,
        &store,
        Private::default(),
        stop,
    );
    let result = timeout(PATIENCE, connection).await.unwrap();
    assert!(matches!(result, Err(serenity::Error::Io(_))));
}

#[tokio::test]
async fn the_system_signals_can_be_heard() {
    let stop = stop_requested();
    tokio::pin!(stop);
    // Registrar los avisos no falla ni pide un cierre por su cuenta.
    assert!(stop.as_mut().now_or_never().is_none());
    #[cfg(unix)]
    {
        let id = std::process::id().to_string();
        let sent = std::process::Command::new("kill")
            .args(["-TERM", &id])
            .status();
        assert!(sent.unwrap().success());
        timeout(PATIENCE, stop).await.unwrap().unwrap();
    }
}

fn command(name: &str, permissions: &str, data: Value) -> CommandInteraction {
    let mut input = payload(name);
    input["member"]["permissions"] = json!(permissions);
    for (key, value) in data.as_object().unwrap() {
        input["data"][key] = value.clone();
    }
    serde_json::from_value(input).unwrap()
}

async fn answer(gateway: &Gateway, discord: &Discord, name: &str, permissions: &str) -> String {
    immediate(gateway, discord, &command(name, permissions, json!({}))).await
}

/// Reúne todas las páginas de la ayuda. Cada una es un pedido.
async fn whole_help(gateway: &Gateway, discord: &Discord, permissions: &str) -> String {
    let mut text = answer(gateway, discord, "ayuda", permissions).await;
    for page in 2..=page_count(&text) {
        let data = json!({"options": page_option(page)});
        let command = command("ayuda", permissions, data);
        text.push('\n');
        text.push_str(&immediate(gateway, discord, &command).await);
    }
    text
}

/// Ejecuta un comando y devuelve el contenido de su única respuesta inmediata.
async fn immediate(gateway: &Gateway, discord: &Discord, command: &CommandInteraction) -> String {
    gateway.on_command(&discord.http, command).await;
    let changes = discord.changes();
    assert_eq!(changes.len(), 1, "{changes:?}");
    let body = changes[0]
        .strip_prefix("POST /api/v10/interactions/100/test-only/callback ")
        .unwrap();
    let body: Value = serde_json::from_str(body).unwrap();
    assert_eq!(body["type"], 4);
    assert_eq!(body["data"]["flags"], 64);
    assert_eq!(body["data"]["allowed_mentions"]["parse"], json!([]));
    body["data"]["content"].as_str().unwrap().to_owned()
}

fn saved_in(dir: &TestDir) -> Store {
    Store::at(Some(dir), GUILD).unwrap()
}

async fn activate_greetings(store: &Store) {
    let greeting = settings::Greeting {
        channel: ChannelId::new(200),
        text: "{personas}".into(),
        hour: 9,
        offset: -3,
        greeted: None,
    };
    let change = |settings: &mut Settings| settings.birthdays = Some(greeting);
    store.change(change).await.unwrap();
}

#[tokio::test]
async fn help_follows_the_vault_and_the_saved_greetings() {
    let discord = Discord::start(respond).await;
    let dir = TestDir::new("vault");
    let mut gateway = gateway(10);
    gateway.store = saved_in(&dir);
    gateway.vault = Some(Arc::new(Vault::open(&dir, GUILD, [7; 32]).unwrap()));
    gateway.cases = Some(cases_in(&dir));
    gateway.history = Some(history_in(&dir));
    gateway.inbox = Some(inbox_in(&dir));
    gateway.jobs = Some(jobs_in(&dir));
    gateway.containment = Some(containment_in(&dir));
    gateway.entry = Some(Arc::new(EntryStore::open(&dir, GUILD, [7; 32]).unwrap()));
    gateway.community = Some(community_in(&dir));
    gateway.attention = Some(attention_in(&dir));
    let text = whole_help(&gateway, &discord, "0").await;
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
            "utilidad",
            "dado",
            "moneda",
            "elegir",
            "equipos",
            "ticket",
            "formulario",
            "faq"
        ]
    );
    assert!(text.contains("activar antes los saludos"), "{text}");

    activate_greetings(&gateway.store).await;
    let text = whole_help(&gateway, &discord, "8").await;
    assert_eq!(listed(&text).len(), translate::definitions().count());
    assert!(!text.contains("activar antes los saludos"), "{text}");
    assert!(!text.contains('⚠'), "{text}");

    // Al reiniciar sin la clave, solo queda desactivar.
    gateway.vault = None;
    let text = whole_help(&gateway, &discord, "32").await;
    assert!(text.contains(birthdays::UNAVAILABLE), "{text}");
    assert!(
        text.contains("`/cumple-avisos` solo podés desactivar"),
        "{text}"
    );
    assert!(listed(&text).contains(&"bienvenida"));

    let off = json!({"options": [{"name": "desactivar", "type": 1, "options": []}]});
    let denied = command("cumple-avisos", "0", off.clone());
    let text = immediate(&gateway, &discord, &denied).await;
    assert!(text.contains("No tenés el permiso"), "{text}");
    assert!(saved_in(&dir).status().greets);

    let text = edited(&gateway, "cumple-avisos", off).await;
    assert!(text.starts_with("Saludos desactivados."), "{text}");
    gateway.store = saved_in(&dir);
    assert!(!gateway.store.status().greets);
    let text = whole_help(&gateway, &discord, "32").await;
    assert!(!text.contains("/cumple-avisos"), "{text}");
    assert!(text.contains(birthdays::UNAVAILABLE), "{text}");
}

#[tokio::test]
async fn help_without_storage_omits_settings_that_need_saving() {
    let discord = Discord::start(respond).await;
    let gateway = gateway(10);
    let text = whole_help(&gateway, &discord, "8").await;
    let names = listed(&text);
    for name in [
        "bienvenida",
        "despedida",
        "rol-automatico",
        "cumple-avisos",
        "recordatorio",
        "agenda",
    ] {
        assert!(!names.contains(&name), "{text}");
    }
    for name in ["ajustes", "panel-roles", "banear", "estado"] {
        assert!(names.contains(&name), "{text}");
    }
    assert!(text.contains(settings::UNSAVED), "{text}");
    assert!(!text.contains('⚠'), "{text}");
}

#[tokio::test]
async fn help_explains_what_member_events_need() {
    let discord = Discord::start(respond).await;
    let dir = TestDir::new("intent");
    let mut gateway = gateway(10);
    gateway.store = saved_in(&dir);
    gateway.sees_members = false;
    let text = whole_help(&gateway, &discord, "32").await;
    assert!(text.contains("`/bienvenida` ⚠️"), "{text}");
    assert!(text.contains("Server Members Intent"), "{text}");
    // Quien no configura mensajes ni roles no necesita el aviso.
    let text = whole_help(&gateway, &discord, "4").await;
    assert!(!text.contains('⚠'), "{text}");
}

#[tokio::test]
async fn private_help_omits_birthdays_and_links_and_counts_once() {
    let discord = Discord::start(respond).await;
    let dir = TestDir::new("privado");
    let mut gateway = gateway(10);
    gateway.store = saved_in(&dir);
    gateway.mode = Mode::Private(UserId::new(104));
    let text = whole_help(&gateway, &discord, "8").await;
    let names = listed(&text);
    assert!(names.contains(&"silenciar") && names.contains(&"panel-roles"));
    assert!(!text.contains("`/cumple"), "{text}");
    assert!(!names.contains(&"agenda") && !names.contains(&"recordatorio"));
    assert!(names.contains(&"sorteo") && names.contains(&"equipos"));
    assert!(text.contains("Los cumpleaños no funcionan"), "{text}");
    assert!(text.contains(translate::PRIVATE_AGENDA), "{text}");
    assert!(
        text.contains("no actúo cuando entra o sale gente"),
        "{text}"
    );
    assert!(text.contains("Prueba privada · AGPL-3.0-only") && !text.contains("https://"));
    // Cada página es un pedido y se cuenta una sola vez.
    let accepted = page_count(&text) + 1;
    let text = answer(&gateway, &discord, "estado", "32").await;
    assert!(
        text.contains(&format!("aceptadas: {accepted} · denegadas: 0")),
        "{text}"
    );
}

#[tokio::test]
async fn immediate_answers_do_not_wait_for_the_settings() {
    let discord = Discord::start(respond).await;
    let dir = TestDir::new("espera");
    let mut gateway = gateway(10);
    gateway.store = saved_in(&dir);
    let (started, busy) = std::sync::mpsc::channel();
    let (release, wait) = std::sync::mpsc::channel::<()>();
    let store = gateway.store.clone();
    // Un guardado lento retiene los ajustes hasta que se suelta `release`.
    let saving = std::thread::spawn(move || {
        let change = store.change(|settings| {
            settings.modules.set(Module::Moderation, false);
            started.send(()).unwrap();
            let _ = wait.recv();
        });
        change.now_or_never().unwrap().unwrap();
    });
    busy.recv().unwrap();
    let answers = async {
        for (name, permissions, expected) in [
            ("ping", "0", "Pong"),
            // Sin opciones explican el error, también al instante.
            ("fecha", "0", "Revisá los datos"),
            ("cuenta-atras", "0", "Revisá los datos"),
            ("fuente", "0", "Descargá"),
            ("estado", "32", "Estado de la instancia"),
            ("banear", "0", "No tenés el permiso"),
            // Todavía no se guardó la pausa.
            ("ayuda", "8", "`/banear`"),
        ] {
            let text = answer(&gateway, &discord, name, permissions).await;
            assert!(text.contains(expected), "{text}");
        }
    };
    let result = timeout(Duration::from_secs(5), answers).await;
    drop(release);
    saving.join().unwrap();
    result.expect("Las respuestas esperaron a los ajustes");
    let text = whole_help(&gateway, &discord, "8").await;
    assert!(!listed(&text).contains(&"banear"), "{text}");
}

#[tokio::test]
async fn help_pages_and_event_times_are_a_single_private_answer() {
    let discord = Discord::start(respond).await;
    let mut gateway = gateway(10);
    for private in [false, true] {
        if private {
            gateway.mode = Mode::Private(UserId::new(104));
            gateway.app = Arc::default();
        }
        // `immediate` comprueba que haya una sola respuesta, privada y sin menciones.
        let ask = async |name: &str, options: Value| {
            let command = command(name, "0", json!({"options": options}));
            immediate(&gateway, &discord, &command).await
        };
        let text = ask("ayuda", page_option(0)).await;
        assert!(text.starts_with("Esa página no es válida."), "{text}");
        let text = ask("ayuda", page_option(99)).await;
        assert!(text.starts_with("Esa página no existe."), "{text}");
        for name in ["fecha", "cuenta-atras"] {
            let text = ask(name, event_options("2028-02-29", "20:30", "-03:00")).await;
            assert!(text.contains("<t:1835479800:F>"), "{text}");
        }
        // El reloj es el real. Estos horarios quedan siempre a cada lado de la consulta.
        let text = ask("cuenta-atras", event_options("9999-12-31", "23:59", "Z")).await;
        assert!(text.contains("faltaban"), "{text}");
        let text = ask("cuenta-atras", event_options("1970-01-01", "00:00", "Z")).await;
        assert!(text.contains("transcurrido"), "{text}");
        let text = answer(&gateway, &discord, "estado", "32").await;
        assert!(text.contains("aceptadas: 7 · denegadas: 0"), "{text}");
    }
}

#[tokio::test]
async fn every_help_page_follows_the_current_permissions_and_pauses() {
    let discord = Discord::start(respond).await;
    let dir = TestDir::new("paginas");
    let mut gateway = gateway(10);
    gateway.mode = Mode::Public(long_source());
    gateway.store = saved_in(&dir);
    let page = async |number: usize, permissions: &str| {
        let data = json!({"options": page_option(number)});
        immediate(&gateway, &discord, &command("ayuda", permissions, data)).await
    };
    let paused = [
        "antispam",
        "advertencias",
        "silenciar",
        "desilenciar",
        "expulsar",
        "banear",
        "desbanear",
        "limpiar",
        "purga",
    ];
    let shows_paused = |text: &str| listed(text).iter().any(|name| paused.contains(name));

    // Las dos primeras páginas ofrecen moderación.
    let before = whole_help(&gateway, &discord, "8").await;
    let first = page(1, "8").await;
    assert!(shows_paused(&first) && shows_paused(&page(2, "8").await));

    // La pausa llega entre la primera página y las siguientes.
    module(&gateway, "desactivar", "moderacion").await;
    let second = page(2, "8").await;
    assert!(!listed(&second).is_empty(), "{second}");
    let after = whole_help(&gateway, &discord, "8").await;
    assert!(!shows_paused(&second) && !shows_paused(&after), "{after}");
    // Al volver a empezar está todo lo que sigue disponible.
    let mut current = listed(&before);
    current.retain(|name| !paused.contains(name));
    assert_eq!(listed(&after), current);
    assert!(after.starts_with(&page(1, "8").await));

    // Quien pierde sus permisos tampoco conserva la oferta anterior.
    let member = whole_help(&gateway, &discord, "0").await;
    for name in ["estado", "modulos", "encuesta", "sorteo"] {
        assert!(current.contains(&name) && !listed(&member).contains(&name));
    }
    for number in 1..=page_count(&first) {
        let text = page(number, "0").await;
        let allowed = listed(&member);
        assert!(listed(&text).iter().all(|name| allowed.contains(name)));
        assert!(member.contains(&text) || text.starts_with("Esa página no existe."));
    }

    module(&gateway, "activar", "moderacion").await;
    assert_eq!(page(1, "8").await, first);
}

const LIMIT: usize = 2000;

fn long_source() -> url::Url {
    let base = "https://example.org/";
    let source = format!("{base}{}", "a".repeat(1024 - base.len()));
    source.parse().unwrap()
}

fn footer(source: &url::Url) -> String {
    format!("\nCódigo fuente · AGPL-3.0-only · <{source}>")
}

async fn edited(gateway: &Gateway, name: &str, data: Value) -> String {
    deferred(gateway, &command(name, "32", data)).await.0
}

/// Atiende un comando con demora. Devuelve el contenido editado y lo que pidió antes a Discord.
async fn deferred(gateway: &Gateway, command: &CommandInteraction) -> (String, Vec<String>) {
    let discord = Discord::start(|method: &str, path: &str| match (method, path) {
        ("GET", "/guilds/42") => {
            let admin = Permissions::ADMINISTRATOR.bits();
            let manager = role("12", 2, Permissions::MANAGE_GUILD.bits());
            (
                200,
                fake::guild(&[
                    role("42", 0, 0),
                    manager,
                    role("15", 1, 0),
                    role("30", 3, admin),
                ]),
            )
        }
        ("GET", "/guilds/42/members/101") => (200, fake::member("101", "30")),
        ("GET", "/channels/200") => (
            200,
            json!({
                "id": "200", "type": 0, "name": "canal", "position": 0,
                "guild_id": "42", "permission_overwrites": []
            }),
        ),
        _ => respond(method, path),
    })
    .await;
    discord.http.set_application_id(101.into());
    gateway.on_command(&discord.http, command).await;
    let mut changes = discord.changes();
    let last = changes.pop().unwrap();
    // La demora se anuncia primero y en privado.
    let callback = format!("/interactions/{}/test-only/callback", command.id);
    assert!(changes[0].contains(&callback), "{changes:?}");
    assert!(changes[0].contains("\"flags\":64"), "{changes:?}");
    let (_, body) = last.split_once(' ').unwrap();
    let (path, body) = body.split_once(' ').unwrap();
    assert!(path.ends_with("/messages/@original"), "{last}");
    let body: Value = serde_json::from_str(body).unwrap();
    assert_eq!(body["allowed_mentions"]["parse"], json!([]));
    let content = body["content"].as_str().unwrap().to_owned();
    assert!(content.contains("AGPL-3.0-only"), "{content}");
    (content, changes.split_off(1))
}

#[tokio::test]
async fn long_settings_keep_headings_warning_and_source() {
    let source = long_source();
    for text in [
        "🎂".repeat(400),
        "👩‍🚀 ¡Hola!\n".repeat(36),
        "**Negrita**\n".repeat(33),
        "palabra ".repeat(50),
    ] {
        let notice = Some(Notice::new(ChannelId::new(200), text.clone()));
        let mut gateway = gateway(10);
        gateway.sees_members = false;
        gateway.mode = Mode::Public(source.clone());
        gateway.store = Store::fixed(Settings {
            modules: Default::default(),
            reminders: Default::default(),
            welcome: notice.clone(),
            farewell: notice,
            auto_role: Some(RoleId::new(10)),
            birthdays: Some(settings::Greeting {
                channel: ChannelId::new(200),
                text,
                hour: 9,
                offset: -3,
                greeted: None,
            }),
            antispam: Default::default(),
            automod: Default::default(),
        });
        let answer = edited(&gateway, "ajustes", json!({})).await;
        assert!(answer.encode_utf16().count() <= LIMIT, "{answer}");
        assert!(answer.ends_with(&footer(&source)), "{answer}");
        for line in [
            "**Bienvenida** en <#200>\n",
            "**Rol automático** <@&10>\n",
            NEEDS_INTENT,
            translate::SHORTENED,
        ] {
            assert!(answer.contains(line), "{line}: {answer}");
        }
        // Con muchos renglones que parecen títulos solo se aseguran el inicio y el final.
        if !answer.contains("Negrita") {
            assert!(answer.contains("**Despedida** en <#200>\n"), "{answer}");
            assert!(answer.contains("a las 9 h (UTC-3)\n"), "{answer}");
        }
        assert!(answer.contains('…'), "{answer}");
        assert!(
            !answer.contains("👩…") && !answer.contains("\u{200d}…"),
            "{answer}"
        );
    }
}

#[tokio::test]
async fn a_long_confirmation_keeps_the_result_and_the_saved_text() {
    let source = long_source();
    let dir = TestDir::new("recorte");
    let mut gateway = gateway(10);
    gateway.sees_members = false;
    gateway.mode = Mode::Public(source.clone());
    gateway.store = saved_in(&dir);
    let text = "🎂".repeat(1000);
    let channel = json!({"id": "200", "type": 0, "name": "canal", "permissions": "0"});
    let data = json!({
        "resolved": {"channels": {"200": channel}},
        "options": [{"name": "activar", "type": 1, "options": [
            {"name": "canal", "type": 7, "value": "200"},
            {"name": "texto", "type": 3, "value": text}
        ]}]
    });
    let answer = edited(&gateway, "bienvenida", data).await;
    assert!(answer.encode_utf16().count() <= LIMIT, "{answer}");
    assert!(answer.starts_with("Listo. Voy a publicar en <#200>:\n🎂"));
    assert!(answer.contains(NEEDS_INTENT) && answer.contains(translate::SHORTENED));
    assert!(answer.ends_with(&footer(&source)), "{answer}");
    let saved = saved_in(&dir).get().await.welcome.unwrap();
    assert_eq!(saved.text, text);
}

#[tokio::test]
async fn short_settings_are_not_changed() {
    let answer = edited(&gateway(10), "ajustes", json!({})).await;
    assert_eq!(
        answer,
        "**Bienvenida** en <#200>\nHola {persona}, esto es {servidor} @everyone\n\
         **Despedida** en <#200>\nChau {persona}\n**Cumpleaños** desactivados\n\
         **Rol automático** <@&10>\n\
         Código fuente · AGPL-3.0-only · <https://example.org/fuentes.zip>"
    );
}

const PAUSED_REPLY: &str = "pausó esta función";
const MODULES: [&str; 7] = [
    "moderacion",
    "avisos",
    "roles",
    "encuestas",
    "utilidades",
    "sorteos",
    "recordatorios",
];

async fn module(gateway: &Gateway, action: &str, key: &str) -> String {
    let option = json!({"name": "modulo", "type": 3, "value": key});
    let data = json!({"options": [{"name": action, "type": 1, "options": [option]}]});
    edited(gateway, "modulos", data).await
}

#[tokio::test]
async fn pausing_a_module_survives_a_restart_and_keeps_its_settings() {
    let discord = Discord::start(respond).await;
    let dir = TestDir::new("pausa");
    let mut gateway = gateway(10);
    gateway.store = saved_in(&dir);
    let configure = |settings: &mut Settings| *settings = configured(10);
    gateway.store.change(configure).await.unwrap();
    for (key, commands) in [
        (
            "moderacion",
            &[
                "silenciar",
                "expulsar",
                "banear",
                "limpiar",
                "antispam",
                "advertencias",
            ][..],
        ),
        ("avisos", &["bienvenida", "despedida"]),
        ("roles", &["rol-automatico", "panel-roles"]),
        ("encuestas", &["encuesta"]),
        ("utilidades", &["dado", "moneda", "elegir"]),
        ("sorteos", &["sorteo", "equipos"]),
        ("recordatorios", &["recordatorio"]),
    ] {
        let text = module(&gateway, "desactivar", key).await;
        assert!(text.contains("en pausa"), "{text}");
        gateway.store = saved_in(&dir);
        let help = whole_help(&gateway, &discord, "8").await;
        gateway.app = Arc::default();
        for name in commands {
            // Una sola respuesta inmediata y ningún otro pedido a Discord.
            let text = answer(&gateway, &discord, name, "8").await;
            assert!(text.contains(PAUSED_REPLY), "{name}: {text}");
            assert!(!listed(&help).contains(name), "{help}");
        }
        let text = answer(&gateway, &discord, "estado", "8").await;
        let counts = format!("aceptadas: 1 · denegadas: {}", commands.len());
        assert!(text.contains(&counts), "{text}");

        let text = module(&gateway, "activar", key).await;
        assert!(text.contains("activo"), "{text}");
        gateway.store = saved_in(&dir);
        let help = whole_help(&gateway, &discord, "8").await;
        for name in commands {
            assert!(listed(&help).contains(name), "{help}");
        }
        assert_eq!(gateway.store.get().await, configured(10));
    }
}

#[tokio::test]
async fn with_everything_paused_the_essential_actions_still_work() {
    let discord = Discord::start(respond).await;
    let dir = TestDir::new("esencial");
    let mut gateway = gateway(10);
    gateway.store = saved_in(&dir);
    let configure = |settings: &mut Settings| *settings = configured(10);
    gateway.store.change(configure).await.unwrap();
    gateway.vault = Some(Arc::new(Vault::open(&dir, GUILD, [7; 32]).unwrap()));
    let date = crate::vault::Birthday { day: 5, month: 3 };
    gateway
        .vault
        .as_ref()
        .unwrap()
        .set(UserId::new(104), date)
        .await
        .unwrap();
    activate_greetings(&gateway.store).await;
    for key in MODULES {
        module(&gateway, "desactivar", key).await;
    }
    for (name, expected) in [("ayuda", "Comandos"), ("fuente", "Descargá")] {
        let text = answer(&gateway, &discord, name, "0").await;
        assert!(text.contains(expected), "{text}");
    }
    let text = edited(&gateway, "ajustes", json!({})).await;
    assert!(text.contains("Hola {persona}"), "{text}");
    assert!(text.contains("están en pausa"), "{text}");
    let choose = |name: &str| json!({"options": [{"name": name, "type": 1, "options": []}]});
    let text = edited(&gateway, "cumple", choose("borrar")).await;
    assert!(text.contains("No queda ninguna fecha"), "{text}");
    let text = edited(&gateway, "cumple-avisos", choose("desactivar")).await;
    assert!(text.contains("Saludos desactivados"), "{text}");
    let text = edited(&gateway, "modulos", choose("ver")).await;
    assert_eq!(text.matches("en pausa").count(), MODULES.len(), "{text}");
}

#[tokio::test]
async fn without_storage_modules_can_be_read_but_not_changed() {
    let discord = Discord::start(respond).await;
    let gateway = gateway(10);
    let help = whole_help(&gateway, &discord, "32").await;
    assert!(listed(&help).contains(&"modulos"), "{help}");
    assert!(help.contains(settings::UNSAVED), "{help}");
    let show = json!({"options": [{"name": "ver", "type": 1, "options": []}]});
    let text = edited(&gateway, "modulos", show).await;
    assert!(text.contains("Moderación · activo"), "{text}");
    assert!(text.contains(settings::UNSAVED), "{text}");
    let text = module(&gateway, "desactivar", "roles").await;
    assert!(text.contains(settings::UNSAVED), "{text}");
    assert_eq!(gateway.store.status(), settings::Status::default());
}

#[tokio::test]
async fn community_administration_needs_permission() {
    let discord = Discord::start(respond).await;
    let gateway = gateway(10);
    for name in [
        "modulos",
        "proteccion",
        "encuesta",
        "recordatorio",
        "agenda",
        "sorteo",
        "soporte",
    ] {
        // Moderar no alcanza para administrar la comunidad.
        for permissions in ["0", "8192", "268435456"] {
            let text = answer(&gateway, &discord, name, permissions).await;
            assert!(text.contains("No tenés el permiso"), "{name}: {text}");
        }
    }
}

fn paused(key: Module) -> Gateway {
    let mut settings = configured(10);
    settings.modules.set(key, false);
    let mut gateway = gateway(10);
    gateway.store = Store::fixed(settings);
    gateway
}

#[tokio::test]
async fn paused_notices_publish_nothing_but_keep_roles_and_departures() {
    let discord = Discord::start(respond).await;
    let dir = TestDir::new("avisos");
    let mut gateway = paused(Module::Notices);
    let vault = Arc::new(Vault::open(&dir, GUILD, [7; 32]).unwrap());
    gateway.vault = Some(vault.clone());
    let member = joining(false, false);
    let date = crate::vault::Birthday { day: 5, month: 3 };
    vault.set(member.user.id, date).await.unwrap();
    gateway.on_join(&discord.http, &member).await;
    let changes = discord.changes();
    assert!(
        changes.len() == 1 && changes[0].starts_with(ROLE),
        "{changes:?}"
    );
    gateway.on_leave(&discord.http, GUILD, &member.user).await;
    assert!(discord.changes().is_empty());
    assert_eq!(vault.get(member.user.id).await, None);
}

#[tokio::test]
async fn paused_roles_are_not_given_by_events_or_existing_panels() {
    let discord = Discord::start(respond).await;
    let gateway = paused(Module::Roles);
    gateway.on_join(&discord.http, &joining(false, false)).await;
    let changes = discord.changes();
    assert!(
        changes.len() == 1 && changes[0].starts_with(POST),
        "{changes:?}"
    );
    // Un botón publicado antes de la pausa responde sin tocar los roles.
    for roles in [&[][..], &["10"][..]] {
        gateway
            .on_button(&discord.http, &button("rol:10", roles))
            .await;
        let changes = discord.changes();
        assert_eq!(changes.len(), 1, "{changes:?}");
        assert!(changes[0].contains(PAUSED_REPLY), "{changes:?}");
        assert!(changes[0].contains("\"flags\":64"), "{changes:?}");
        assert!(changes[0].contains("\"parse\":[]"), "{changes:?}");
    }
    // Lo que no es un panel de esta comunidad no llega a contarse.
    let mut foreign = button("rol:10", &[]);
    foreign.guild_id = Some(GuildId::new(43));
    for ignored in [foreign, button("otro:10", &[])] {
        gateway.on_button(&discord.http, &ignored).await;
    }
    assert!(discord.changes().is_empty());
    let text = answer(&gateway, &discord, "estado", "32").await;
    assert!(text.contains("aceptadas: 1 · denegadas: 2"), "{text}");
}

#[tokio::test]
async fn accepting_the_rules_during_a_pause_gives_no_role() {
    let discord = Discord::start(respond).await;
    let dir = TestDir::new("reglas");
    let mut gateway = gateway(10);
    gateway.store = saved_in(&dir);
    let configure = |settings: &mut Settings| *settings = configured(10);
    gateway.store.change(configure).await.unwrap();
    gateway.on_join(&discord.http, &joining(false, true)).await;
    discord.changes();
    module(&gateway, "desactivar", "roles").await;
    gateway.on_update(&discord.http, &updated(false)).await;
    assert!(discord.changes().is_empty());
}

#[tokio::test]
async fn protection_counts_only_this_community() {
    let discord = Discord::start(respond).await;
    let mut gateway = gateway(10);
    let mut foreign = joining(false, false);
    foreign.guild_id = GuildId::new(43);
    for member in [joining(false, false), joining(true, false), foreign] {
        gateway.on_join(&discord.http, &member).await;
    }
    discord.changes();
    answer(&gateway, &discord, "ping", "0").await;
    answer(&gateway, &discord, "banear", "0").await;
    // Un pedido desconocido, de otra comunidad o con datos de más no se atiende ni se cuenta.
    let mut other = command("ping", "0", json!({}));
    other.guild_id = Some(GuildId::new(43));
    let extra = json!({"options": [{"name": "extra", "type": 3, "value": "x"}]});
    for ignored in [
        other,
        command("otro", "8", json!({})),
        command("proteccion", "32", extra),
    ] {
        gateway.on_command(&discord.http, &ignored).await;
        assert!(discord.changes().is_empty());
    }
    let text = edited(&gateway, "proteccion", json!({})).await;
    assert!(text.contains("Comandos · 3 en"), "{text}");
    assert!(text.contains("Ingresos · 1 en"), "{text}");

    gateway.sees_members = false;
    let text = edited(&gateway, "proteccion", json!({})).await;
    assert!(text.contains("sin datos de ingresos"), "{text}");
    gateway.sees_members = true;
    gateway.mode = Mode::Private(UserId::new(104));
    gateway.on_join(&discord.http, &joining(false, false)).await;
    assert_eq!(gateway.activity.snapshot().joins, 1);
    let text = edited(&gateway, "proteccion", json!({})).await;
    assert!(text.contains("sin datos de ingresos"), "{text}");
}

#[tokio::test]
async fn a_burst_is_reported_without_sanctions() {
    let discord = Discord::start(respond).await;
    let mut gateway = gateway(10);
    gateway.store = Store::fixed(Settings::default());
    for _ in 0..bot_application::activity::JOIN_THRESHOLD {
        gateway.on_join(&discord.http, &joining(false, false)).await;
    }
    assert!(discord.changes().is_empty());
    let text = edited(&gateway, "proteccion", json!({})).await;
    assert!(text.contains("ráfaga detectada"), "{text}");
}

#[tokio::test]
async fn members_can_play_and_only_the_administration_publishes_polls() {
    let discord = Discord::start(respond).await;
    let gateway = gateway(10);
    let text = |name: &str, value: &str| json!({"name": name, "type": 3, "value": value});
    let options = text("opciones", "@everyone | <@&10>");
    for (name, data, expected) in [
        ("dado", json!({}), "Dado de 6 caras"),
        ("moneda", json!({}), "Salió"),
        ("elegir", json!({"options": [options]}), "Entre 2 opciones"),
    ] {
        let (answer, changes) = deferred(&gateway, &command(name, "0", data)).await;
        assert!(answer.contains(expected), "{answer}");
        assert!(changes.is_empty(), "{changes:?}");
    }
    let data = json!({"options": [text("pregunta", "¿Jugamos?"), text("opciones", "Sí | No")]});
    let denied = command("encuesta", "0", data.clone());
    let answer = immediate(&gateway, &discord, &denied).await;
    assert!(answer.contains("No tenés el permiso"), "{answer}");
    let (answer, changes) = deferred(&gateway, &command("encuesta", "32", data)).await;
    assert!(answer.contains("Publiqué la encuesta"), "{answer}");
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert!(changes[0].starts_with("POST /api/v10/channels/102/messages"));
    assert!(changes[0].contains("¿Jugamos?"), "{changes:?}");
}

#[tokio::test]
async fn another_server_does_not_consume_the_wait_for_the_rules() {
    let discord = Discord::start(respond).await;
    let gateway = gateway(10);
    gateway.on_join(&discord.http, &joining(false, true)).await;
    discord.changes();
    let mut foreign = updated(false);
    foreign.guild_id = GuildId::new(43);
    gateway.on_update(&discord.http, &foreign).await;
    assert!(discord.changes().is_empty());
    gateway.on_update(&discord.http, &updated(false)).await;
    let changes = discord.changes();
    assert!(
        changes.len() == 1 && changes[0].starts_with(ROLE),
        "{changes:?}"
    );
    gateway.on_update(&discord.http, &updated(false)).await;
    assert!(discord.changes().is_empty());
}

#[tokio::test]
async fn closing_saves_departures_that_could_not_be_written() {
    let discord = Discord::start(respond).await;
    let dir = TestDir::new("cierre");
    let open = || Vault::open(&dir, GUILD, [7; 32]).unwrap();
    let mut gateway = gateway(10);
    let vault = Arc::new(open());
    gateway.vault = Some(vault.clone());
    let user = joining(false, false).user;
    let date = crate::vault::Birthday { day: 5, month: 3 };
    vault.set(user.id, date).await.unwrap();
    // Una carpeta con el nombre de la copia impide guardar.
    let blocker = dir.join("cumples-42.tmp");
    std::fs::create_dir(&blocker).unwrap();
    gateway.on_leave(&discord.http, GUILD, &user).await;
    save_pending(&only(vault.clone())).await;
    assert_eq!(open().get(user.id).await, Some(date));

    std::fs::remove_dir(&blocker).unwrap();
    save_pending(&only(vault.clone())).await;
    assert_eq!(open().get(user.id).await, None);
}

fn plan(id: &str, due_in: i64) -> crate::agenda::Agenda {
    let now = serenity::all::Timestamp::now().unix_timestamp();
    let mut agenda = crate::agenda::Agenda::default();
    agenda
        .restore(bot_application::schedule::Reminder {
            id: id.parse().unwrap(),
            channel: ChannelId::new(200),
            due: now + due_in,
            text: "Reunión".into(),
        })
        .unwrap();
    agenda
}

async fn with_reminder(dir: &TestDir, id: &str, due_in: i64) -> Store {
    let store = saved_in(dir);
    let agenda = Arc::new(plan(id, due_in));
    let change = |settings: &mut Settings| settings.reminders = agenda;
    store.change(change).await.unwrap();
    store
}

fn reminder(text: &str) -> Value {
    json!({"options": [
        {"name": "minutos", "type": 4, "value": 60},
        {"name": "texto", "type": 3, "value": text}
    ]})
}

fn agenda(action: &str, options: Value) -> Value {
    json!({"options": [{"name": action, "type": 1, "options": options}]})
}

#[tokio::test]
async fn a_paused_agenda_can_still_be_read_and_cancelled() {
    let discord = Discord::start(respond).await;
    let dir = TestDir::new("agenda");
    let mut gateway = gateway(10);
    gateway.store = saved_in(&dir);
    let (text, changes) = deferred(
        &gateway,
        &command("recordatorio", "32", reminder("Reunión")),
    )
    .await;
    // El ID del aviso es el de la interacción. Guardarlo no publica nada.
    assert!(text.contains("100"), "{text}");
    assert!(changes.is_empty(), "{changes:?}");
    module(&gateway, "desactivar", "recordatorios").await;
    gateway.store = saved_in(&dir);
    let denied = command("recordatorio", "32", reminder("Otra"));
    let text = immediate(&gateway, &discord, &denied).await;
    assert!(text.contains(PAUSED_REPLY), "{text}");
    let text = edited(&gateway, "agenda", agenda("ver", json!([]))).await;
    assert!(text.contains("100") && text.contains("Reunión"), "{text}");
    let id = json!([{"name": "id", "type": 3, "value": "100"}]);
    edited(&gateway, "agenda", agenda("cancelar", id)).await;
    assert!(saved_in(&dir).get().await.reminders.entries().is_empty());
}

#[tokio::test]
async fn the_agenda_needs_public_mode_and_storage() {
    let dir = TestDir::new("agenda-privada");
    let mut gateway = gateway(10);
    let requests = [
        ("recordatorio", reminder("Nuevo")),
        ("agenda", agenda("ver", json!([]))),
        (
            "agenda",
            agenda("cancelar", json!([{"name": "id", "type": 3, "value": "7"}])),
        ),
    ];
    for (name, data) in requests.clone() {
        let text = edited(&gateway, name, data).await;
        assert!(text.contains(settings::UNSAVED), "{text}");
    }
    gateway.store = with_reminder(&dir, "7", 3600).await;
    let before = gateway.store.get().await;
    gateway.mode = Mode::Private(UserId::new(104));
    for (name, data) in requests {
        let text = edited(&gateway, name, data).await;
        assert!(text.contains(translate::PRIVATE_AGENDA), "{text}");
        assert!(!text.contains("Reunión"), "{text}");
    }
    assert_eq!(gateway.store.get().await, before);
}

/// Inicia una sesión con un aviso vencido y devuelve lo que se publicó.
async fn delivered(mode: Mode, dir: &TestDir) -> Vec<String> {
    let (discord, listener) = online().await;
    let store = with_reminder(dir, "7", -1).await;
    let server = async {
        let (mut socket, _) = identified(&listener).await;
        // Sin una sesión no se retira ningún aviso.
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(discord.changes().is_empty());
        assert_eq!(saved_in(dir).get().await.reminders.entries().len(), 1);
        start_session(&mut socket).await;
        let changes = timeout(Duration::from_millis(500), next_changes(&discord)).await;
        hang_up(socket, 4004).await;
        changes.unwrap_or_default()
    };
    let stop = std::future::pending();
    let connection = stay_connected(
        || discord.client(),
        GUILD,
        &mode,
        &store,
        Private::default(),
        stop,
    );
    let both = async { tokio::join!(connection, server) };
    timeout(PATIENCE, both).await.unwrap().1
}

#[tokio::test]
async fn due_reminders_are_published_only_after_a_public_session_starts() {
    let dir = TestDir::new("entrega");
    let changes = delivered(public(), &dir).await;
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert!(changes[0].starts_with(POST), "{changes:?}");
    assert!(changes[0].contains("Reunión"), "{changes:?}");
    assert!(saved_in(&dir).get().await.reminders.entries().is_empty());

    let dir = TestDir::new("entrega-privada");
    let changes = delivered(Mode::Private(UserId::new(104)), &dir).await;
    assert!(changes.is_empty(), "{changes:?}");
    assert_eq!(saved_in(&dir).get().await.reminders.entries().len(), 1);
}

#[tokio::test]
async fn a_raffle_publishes_once_and_teams_stay_private() {
    let discord = Discord::start(respond).await;
    let gateway = gateway(10);
    let people = json!({"name": "participantes", "type": 3, "value": "Ana | Beto | Caro"});
    let raffle = json!({"options": [people]});
    let denied = command("sorteo", "0", raffle.clone());
    let text = immediate(&gateway, &discord, &denied).await;
    assert!(text.contains("No tenés el permiso"), "{text}");
    let (_, changes) = deferred(&gateway, &command("sorteo", "32", raffle)).await;
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert!(changes[0].starts_with("POST /api/v10/channels/102/messages"));
    assert!(changes[0].contains("\"parse\":[]"), "{changes:?}");

    let amount = json!({"name": "cantidad", "type": 4, "value": 3});
    let teams = command("equipos", "0", json!({"options": [people, amount]}));
    let (text, changes) = deferred(&gateway, &teams).await;
    assert!(changes.is_empty(), "{changes:?}");
    for name in ["Ana", "Beto", "Caro"] {
        assert_eq!(text.matches(name).count(), 1, "{text}");
    }
    let text = answer(&gateway, &discord, "estado", "32").await;
    assert!(text.contains("aceptadas: 3 · denegadas: 1"), "{text}");
}

fn cases_in(dir: &TestDir) -> Arc<CaseStore> {
    Arc::new(CaseStore::open(dir, GUILD, [7; 32]).unwrap())
}

fn history_in(dir: &TestDir) -> Arc<HistoryStore> {
    Arc::new(HistoryStore::open(dir, GUILD, [7; 32]).unwrap())
}

fn supported(dir: &TestDir) -> Gateway {
    let mut gateway = gateway(10);
    gateway.cases = Some(cases_in(dir));
    gateway
}

/// Pedido de una persona. Cada interacción tiene su propio identificador.
fn asks(person: u64, event: u64, name: &str, action: &str, options: Value) -> CommandInteraction {
    let permissions = if name == "soporte" { "32" } else { "0" };
    let mut command = command(name, permissions, agenda(action, options));
    command.id = event.into();
    command.user.id = person.into();
    command
}

/// Atiende un pedido de soporte. Nunca publica ni envía nada además de la respuesta privada.
async fn support(gateway: &Gateway, command: &CommandInteraction) -> String {
    let (text, changes) = deferred(gateway, command).await;
    assert!(changes.is_empty(), "{changes:?}");
    text
}

fn typed(name: &str, value: &str) -> Value {
    json!({"name": name, "type": 3, "value": value})
}

const OWNER: u64 = 104;
const STRANGER: u64 = 105;
const HELPER: u64 = 900;

#[tokio::test]
async fn a_case_is_opened_answered_and_closed_only_by_those_involved() {
    let discord = Discord::start(respond).await;
    let dir = TestDir::new("soporte");
    let mut gateway = supported(&dir);
    let open = json!([typed("mensaje", "No puedo entrar")]);
    let id = || typed("id", "200");
    let first = asks(OWNER, 200, "ticket", "abrir", open.clone());
    // Un almacén nuevo está en pausa.
    let text = support(&gateway, &first).await;
    assert!(text.contains("no recibe mensajes"), "{text}");
    let mut denied = asks(OWNER, 100, "soporte", "activar", json!([]));
    denied.member.as_mut().unwrap().permissions = Some(Permissions::MANAGE_MESSAGES);
    let text = immediate(&gateway, &discord, &denied).await;
    assert!(text.contains("No tenés el permiso"), "{text}");
    let enable = asks(HELPER, 191, "soporte", "activar", json!([]));
    let text = support(&gateway, &enable).await;
    assert!(text.contains("Soporte activado"), "{text}");

    let text = support(&gateway, &first).await;
    assert!(text.contains("`200`"), "{text}");
    let pending = asks(HELPER, 201, "soporte", "pendientes", json!([]));
    let text = support(&gateway, &pending).await;
    assert!(text.contains("`200`") && !text.contains("entrar"), "{text}");
    let read = asks(HELPER, 202, "soporte", "ver", json!([id()]));
    let text = support(&gateway, &read).await;
    assert!(text.contains("No puedo entrar"), "{text}");
    let reply = json!([id(), typed("mensaje", "Ya podés probar")]);
    support(
        &gateway,
        &asks(HELPER, 203, "soporte", "responder", reply.clone()),
    )
    .await;
    let mine = asks(OWNER, 204, "ticket", "ver", json!([id()]));
    let text = support(&gateway, &mine).await;
    assert!(text.contains("Ya podés probar"), "{text}");

    // Un caso ajeno recibe la misma respuesta que un número inexistente.
    let unknown = asks(STRANGER, 205, "ticket", "ver", json!([typed("id", "999")]));
    let missing = support(&gateway, &unknown).await;
    let confirmed = json!([id(), {"name": "confirmar", "type": 5, "value": true}]);
    for (event, action, options) in [
        (206, "ver", json!([id()])),
        (207, "responder", reply.clone()),
        (208, "cerrar", json!([id()])),
        (209, "borrar", confirmed.clone()),
    ] {
        let foreign = asks(STRANGER, event, "ticket", action, options);
        assert_eq!(support(&gateway, &foreign).await, missing, "{action}");
    }

    // La pausa sigue después de reiniciar. Impide responder, no leer, cerrar ni borrar.
    support(
        &gateway,
        &asks(HELPER, 210, "soporte", "desactivar", json!([])),
    )
    .await;
    gateway.cases = Some(cases_in(&dir));
    let help = whole_help(&gateway, &discord, "32").await;
    assert!(listed(&help).contains(&"ticket") && listed(&help).contains(&"soporte"));
    let answer = asks(OWNER, 211, "ticket", "responder", reply);
    let text = support(&gateway, &answer).await;
    assert!(text.contains("no recibe mensajes"), "{text}");
    assert!(support(&gateway, &mine).await.contains("Ya podés probar"));
    let close = asks(OWNER, 212, "ticket", "cerrar", json!([id()]));
    let text = support(&gateway, &close).await;
    assert!(text.contains("Cerraste el caso"), "{text}");
    gateway.cases = Some(cases_in(&dir));
    let text = support(&gateway, &mine).await;
    assert!(text.contains("cerrado"), "{text}");
    let delete = asks(OWNER, 213, "ticket", "borrar", confirmed);
    let text = support(&gateway, &delete).await;
    assert!(text.contains("Borraste el caso"), "{text}");
    gateway.cases = Some(cases_in(&dir));
    assert_eq!(support(&gateway, &mine).await, missing);
}

#[tokio::test]
async fn support_needs_public_mode_and_its_own_storage() {
    let discord = Discord::start(respond).await;
    let dir = TestDir::new("sin-soporte");
    let open = json!([typed("mensaje", "Hola")]);
    let requests = [
        asks(OWNER, 200, "ticket", "abrir", open),
        asks(HELPER, 201, "soporte", "activar", json!([])),
    ];
    let mut gateway = gateway(10);
    // Los cumpleaños no dependen del soporte.
    gateway.vault = Some(Arc::new(Vault::open(&dir, GUILD, [7; 32]).unwrap()));
    for private in [false, true] {
        if private {
            gateway.mode = Mode::Private(UserId::new(OWNER));
            gateway.cases = Some(cases_in(&dir));
        }
        let reason = translate::without_support(&gateway.mode);
        for request in &requests {
            let text = support(&gateway, request).await;
            assert!(text.contains(reason), "{text}");
        }
        let help = whole_help(&gateway, &discord, "32").await;
        let names = listed(&help);
        assert!(!names.contains(&"ticket") && !names.contains(&"soporte"));
        assert!(names.contains(&"cumple") && help.contains(reason), "{help}");
    }
    assert!(!dir.join("soporte-42.bin").exists());
}

type Asked = bot_application::support::Request<UserId, serenity::all::InteractionId>;

/// Abre un caso por persona a la hora indicada.
async fn with_cases(cases: &CaseStore, people: &[u64], at: i64) {
    use bot_application::support::Actor;
    let run = async |actor, event: u64, request: Asked| {
        let result = cases.handle(GUILD, actor, event.into(), at, request).await;
        assert!(matches!(result, Ok(Ok(_))));
    };
    run(BOSS, 1, Asked::Enable(true)).await;
    for person in people {
        let owner = Actor::Member(UserId::new(*person));
        run(owner, 1000 + person, Asked::Open("Consulta".into())).await;
    }
}

/// Casos en el disco, vistos a la hora indicada para que la consulta no los venza.
async fn saved_cases(dir: &TestDir, at: i64) -> usize {
    use bot_application::support::Response;
    let cases = cases_in(dir);
    let listed = cases.handle(GUILD, BOSS, 1.into(), at, Asked::List(1));
    match listed.await {
        Ok(Ok(Response::Listed { items, .. })) => items.len(),
        _ => panic!("Se esperaba una lista"),
    }
}

#[tokio::test]
async fn leaving_the_server_deletes_only_the_cases_of_that_person() {
    let discord = Discord::start(respond).await;
    let dir = TestDir::new("salida-soporte");
    let gateway = supported(&dir);
    with_cases(gateway.desk().unwrap(), &[300, 301], now()).await;
    let user = joining(false, false).user;
    gateway
        .on_leave(&discord.http, GuildId::new(43), &user)
        .await;
    assert_eq!(saved_cases(&dir, now()).await, 2);
    gateway.on_leave(&discord.http, GUILD, &user).await;
    assert_eq!(saved_cases(&dir, now()).await, 1);
}

#[tokio::test]
async fn expired_cases_are_removed_at_the_start_and_departures_at_the_end() {
    let (discord, listener) = online().await;
    let dir = TestDir::new("limpieza");
    let old = now() - bot_application::support::RETENTION_SECONDS - 10;
    with_cases(&cases_in(&dir), &[300], old).await;
    assert_eq!(saved_cases(&dir, old).await, 1);
    let cases = cases_in(&dir);
    let private = Private {
        grants: None,
        history: None,
        inbox: None,
        jobs: None,
        containment: None,
        entry: None,
        community: None,
        attention: None,
        vault: None,
        cases: Some(cases.clone()),
    };
    let server = async {
        // Todavía no hay una sesión.
        while saved_cases(&dir, old).await > 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let (socket, _) = identified(&listener).await;
        with_cases(&cases, &[301], now()).await;
        // Una carpeta con el nombre de la copia impide guardar.
        let blocker = dir.join("soporte-42.tmp");
        std::fs::create_dir(&blocker).unwrap();
        assert!(cases.depart(UserId::new(301)).await.is_err());
        std::fs::remove_dir(&blocker).unwrap();
        assert_eq!(saved_cases(&dir, now()).await, 1);
        hang_up(socket, 4004).await;
    };
    let (mode, store) = (public(), Store::fixed(Settings::default()));
    let stop = std::future::pending();
    let connection = stay_connected(|| discord.client(), GUILD, &mode, &store, private, stop);
    let both = async { tokio::join!(connection, server) };
    let (result, ()) = timeout(PATIENCE, both).await.unwrap();
    assert!(rejected(&result));
    assert_eq!(saved_cases(&dir, now()).await, 0);
}

/// Discord que retiene la publicación de los avisos hasta que se suelta el segundo canal.
/// El primero informa que llegó una.
async fn slow() -> (
    (Discord, TcpListener),
    tokio::sync::mpsc::UnboundedReceiver<()>,
    std::sync::mpsc::Sender<()>,
) {
    let (arrived, arrivals) = tokio::sync::mpsc::unbounded_channel();
    let (release, held) = std::sync::mpsc::channel();
    let held = std::sync::Mutex::new(held);
    let simulated = online_with(move |method: &str, path: &str| {
        if method == "POST" && path.starts_with("/channels/200/") {
            let _ = arrived.send(());
            // Sin quien pueda soltarlo, contesta.
            let _ = tokio::task::block_in_place(|| held.lock().unwrap().recv());
        }
        respond(method, path)
    })
    .await;
    (simulated, arrivals, release)
}

async fn with_two_reminders(dir: &TestDir) -> Store {
    let store = with_reminder(dir, "7", -2).await;
    let second = plan("8", -1).entries()[0].clone();
    let change = |settings: &mut Settings| {
        Arc::make_mut(&mut settings.reminders)
            .restore(second)
            .unwrap();
    };
    store.change(change).await.unwrap();
    store
}

async fn waiting(dir: &TestDir) -> Vec<u64> {
    let settings = saved_in(dir).get().await;
    let entries = settings.reminders.entries().iter();
    entries.map(|reminder| reminder.id.get()).collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn every_final_exit_finishes_the_current_send_and_starts_no_other() {
    for signal in [true, false] {
        let ((discord, listener), mut arrivals, release) = slow().await;
        let dir = TestDir::new("envio");
        let store = with_two_reminders(&dir).await;
        let (request, requested) = tokio::sync::oneshot::channel();
        let server = async {
            let (mut socket, _) = identified(&listener).await;
            start_session(&mut socket).await;
            arrivals.recv().await.unwrap();
            if signal {
                request.send(()).unwrap();
                while let Some(Ok(_)) = socket.next().await {}
            } else {
                hang_up(socket, 4004).await;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
            let released = std::time::Instant::now();
            drop(release);
            released
        };
        let mode = public();
        let stop = async {
            match requested.await {
                Ok(()) => Ok(()),
                Err(_) => std::future::pending().await,
            }
        };
        let connection = async {
            let private = Private::default();
            let result =
                stay_connected(|| discord.client(), GUILD, &mode, &store, private, stop).await;
            (result, std::time::Instant::now())
        };
        let both = async { tokio::join!(connection, server) };
        let ((result, ended), released) = timeout(PATIENCE, both).await.unwrap();
        // El resultado es el que motivó la salida.
        assert_eq!((result.is_ok(), rejected(&result)), (signal, !signal));
        assert!(ended > released, "La salida no esperó el envío");
        // El envío avanza durante el cierre. Si no, se agotaría el plazo.
        let waited = ended - released;
        assert!(waited < CLOSING / 2, "{waited:?}");
        let changes = discord.changes();
        assert_eq!(changes.len(), 1, "{changes:?}");
        assert!(changes[0].starts_with(POST), "{changes:?}");
        assert_eq!(waiting(&dir).await, [8]);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn a_send_without_an_answer_does_not_hold_the_exit_forever() {
    let ((discord, listener), mut arrivals, release) = slow().await;
    let dir = TestDir::new("envio-colgado");
    let store = with_two_reminders(&dir).await;
    let vault = pending_departure(&dir).await;
    let (request, requested) = tokio::sync::oneshot::channel();
    let server = async {
        let (mut socket, _) = identified(&listener).await;
        start_session(&mut socket).await;
        arrivals.recv().await.unwrap();
        let asked = std::time::Instant::now();
        request.send(()).unwrap();
        while let Some(Ok(_)) = socket.next().await {}
        asked
    };
    let mode = public();
    let stop = async {
        requested.await.unwrap();
        Ok(())
    };
    let connection = async {
        let private = only(vault);
        let result = stay_connected(|| discord.client(), GUILD, &mode, &store, private, stop).await;
        (result, std::time::Instant::now())
    };
    let both = async { tokio::join!(connection, server) };
    let ((result, ended), asked) = timeout(PATIENCE, both).await.unwrap();
    drop(release);
    assert!(result.is_ok());
    let waited = ended - asked;
    assert!(waited >= CLOSING, "{waited:?}");
    assert!(waited < CLOSING + Duration::from_secs(2), "{waited:?}");
    // Los cambios pendientes se guardan igual y el segundo aviso queda para otra sesión.
    assert!(!saved_birthday(&dir).await);
    assert_eq!(waiting(&dir).await, [8]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn retrying_without_the_intent_keeps_the_current_send_and_the_next_ones() {
    let ((discord, listener), mut arrivals, release) = slow().await;
    let dir = TestDir::new("envio-reintento");
    let store = with_two_reminders(&dir).await;
    let server = async {
        let (mut socket, _) = identified(&listener).await;
        start_session(&mut socket).await;
        arrivals.recv().await.unwrap();
        hang_up(socket, 4014).await;
        drop(release);
        let (socket, intents) = identified(&listener).await;
        assert_eq!(intents, MESSAGES);
        arrivals.recv().await.unwrap();
        while !waiting(&dir).await.is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        hang_up(socket, 4004).await;
    };
    let (mode, stop) = (public(), std::future::pending());
    let private = Private::default();
    let connection = stay_connected(|| discord.client(), GUILD, &mode, &store, private, stop);
    let both = async { tokio::join!(connection, server) };
    let (result, ()) = timeout(PATIENCE, both).await.unwrap();
    assert!(rejected(&result));
    let changes = discord.changes();
    assert_eq!(changes.len(), 2, "{changes:?}");
}

/// Quien modera es 104, con el rol 30, igual que el bot. La persona 300 tiene el rol 20.
fn moderated(method: &str, path: &str) -> (u16, Value) {
    match (method, path) {
        ("GET", "/guilds/42") => {
            let admin = Permissions::ADMINISTRATOR.bits();
            (
                200,
                fake::guild(&[role("42", 0, 0), role("20", 1, 0), role("30", 3, admin)]),
            )
        }
        ("GET", "/channels/102") => (
            200,
            json!({
                "id": "102", "type": 0, "name": "canal", "position": 0,
                "guild_id": "42", "permission_overwrites": []
            }),
        ),
        ("GET", "/guilds/42/members/300") => (200, fake::member("300", "20")),
        ("GET", "/guilds/42/members/101") => (200, fake::member("101", "30")),
        ("GET", "/guilds/42/members/104") => (200, fake::member("104", "30")),
        _ => respond(method, path),
    }
}

/// Pedido de quien modera, con todos los permisos.
fn moderator(id: u64, name: &str, action: &str, options: Value) -> Value {
    let mut input = payload(name);
    input["id"] = json!(id.to_string());
    input["member"]["permissions"] = json!("8");
    input["data"]["options"] = json!([{"name": action, "type": 1, "options": options}]);
    input["data"]["resolved"] = json!({"users": {"300": {"id": "300", "username": "sample"}}});
    input
}

fn warn(id: u64) -> Value {
    let user = json!({"name": "usuario", "type": 6, "value": "300"});
    moderator(
        id,
        "advertencias",
        "agregar",
        json!([user, typed("motivo", "spam")]),
    )
}

fn own_warnings(person: &str) -> Value {
    let mut input = payload("mis-avisos");
    input["id"] = json!("290");
    input["member"]["user"]["id"] = json!(person);
    input
}

fn confirmation() -> Value {
    json!([{"name": "confirmar", "type": 5, "value": true}])
}

fn posted(id: u64) -> Value {
    let mut message = fake::message();
    message["id"] = json!(id.to_string());
    message["guild_id"] = json!("42");
    message["author"] = json!({"id": "300", "username": "sample"});
    message
}

/// Envía un comando por el Gateway y espera su respuesta editada.
async fn asked(discord: &Discord, socket: &mut Socket, sequence: u64, command: Value) -> String {
    dispatch(socket, sequence, "INTERACTION_CREATE", command).await;
    loop {
        let changes = next_changes(discord).await;
        let edited = changes.iter().find(|change| change.starts_with("PATCH"));
        if let Some(answer) = edited {
            return answer.clone();
        }
    }
}

#[tokio::test]
async fn retrying_without_members_keeps_the_protection_and_the_warnings() {
    let (discord, listener) = online_with(moderated).await;
    let server = async {
        let (mut socket, first) = identified(&listener).await;
        start_session(&mut socket).await;
        let observe = moderator(200, "antispam", "observar", json!([]));
        let text = asked(&discord, &mut socket, 2, observe).await;
        assert!(text.contains("Observación activada"), "{text}");
        let protect = moderator(201, "antispam", "proteger", confirmation());
        let text = asked(&discord, &mut socket, 3, protect).await;
        assert!(text.contains("Protección activada"), "{text}");
        let text = asked(&discord, &mut socket, 4, warn(202)).await;
        assert!(text.contains("`202`"), "{text}");
        for step in 0..8 {
            dispatch(&mut socket, 5 + step, "MESSAGE_CREATE", posted(1000 + step)).await;
        }
        for attempt in 0.. {
            let status = moderator(203 + attempt, "antispam", "estado", json!([]));
            let text = asked(&discord, &mut socket, 13 + attempt, status).await;
            if text.contains("medidos · 8") {
                break;
            }
        }
        hang_up(socket, 4014).await;

        let (mut socket, second) = identified(&listener).await;
        start_session(&mut socket).await;
        dispatch(&mut socket, 2, "MESSAGE_CREATE", posted(1008)).await;
        let changes = next_changes(&discord).await;
        assert_eq!(changes.len(), 1, "{changes:?}");
        let deleted = "DELETE /api/v10/channels/102/messages/1008 ";
        assert!(changes[0].starts_with(deleted), "{changes:?}");
        let text = asked(&discord, &mut socket, 3, own_warnings("300")).await;
        assert!(text.contains("`202`"), "{text}");
        hang_up(socket, 4004).await;
        [first, second]
    };
    let (mode, store) = (public(), Store::fixed(Settings::default()));
    let (private, stop) = (Private::default(), std::future::pending());
    let connection = stay_connected(|| discord.client(), GUILD, &mode, &store, private, stop);
    let both = async { tokio::join!(connection, server) };
    let (result, intents) = timeout(PATIENCE, both).await.unwrap();
    assert!(rejected(&result));
    assert_eq!(intents, [2 | MESSAGES, MESSAGES]);
}

#[test]
fn only_the_public_mode_asks_for_messages_and_never_for_their_text() {
    let private = Mode::Private(UserId::new(104));
    for (mode, members, expected) in [
        (&public(), true, 2 | MESSAGES),
        (&public(), false, MESSAGES),
        (&private, true, 2),
        (&private, false, 0),
    ] {
        let intents = intents(mode, members);
        assert_eq!(intents.bits(), expected);
        assert!(!intents.contains(GatewayIntents::MESSAGE_CONTENT));
    }
}

#[tokio::test]
async fn private_mode_does_not_touch_the_moderation_state() {
    let discord = Discord::start(moderated).await;
    discord.http.set_application_id(101.into());
    let mut gateway = gateway(10);
    gateway.mode = Mode::Private(UserId::new(104));
    for input in [
        moderator(200, "antispam", "observar", json!([])),
        moderator(201, "antispam", "proteger", confirmation()),
        warn(202),
        own_warnings("300"),
    ] {
        let command = serde_json::from_value(input).unwrap();
        let (text, changes) = deferred(&gateway, &command).await;
        assert!(text.contains(PRIVATE_SAFETY), "{text}");
        assert!(changes.is_empty(), "{changes:?}");
    }
    crate::antispam::tests::arm(&gateway.safety.antispam);
    for step in 0..12 {
        let message = serde_json::from_value(posted(1000 + step)).unwrap();
        gateway.on_message(&discord.http, &message).await;
    }
    assert!(discord.changes().is_empty());

    gateway.mode = public();
    let status = moderator(203, "antispam", "estado", json!([]));
    let (text, _) = deferred(&gateway, &serde_json::from_value(status).unwrap()).await;
    assert!(text.contains("medidos · 0"), "{text}");
    let own = serde_json::from_value(own_warnings("300")).unwrap();
    let (text, _) = deferred(&gateway, &own).await;
    assert!(text.contains("No tenés advertencias"), "{text}");
}

#[tokio::test]
async fn new_commands_need_their_permissions_and_respect_the_pause() {
    let discord = Discord::start(moderated).await;
    let open = gateway(10);
    // Gestionar servidor o gestionar mensajes por separado no alcanzan para el antispam.
    for (name, permissions) in [
        ("antispam", "32"),
        ("antispam", "8192"),
        ("advertencias", "8224"),
    ] {
        let text = answer(&open, &discord, name, permissions).await;
        assert!(text.contains("No tenés el permiso"), "{name}: {text}");
    }
    let paused = paused(Module::Moderation);
    for name in ["antispam", "advertencias"] {
        let text = answer(&paused, &discord, name, "8").await;
        assert!(text.contains(PAUSED_REPLY), "{name}: {text}");
    }
    let own = serde_json::from_value(own_warnings("300")).unwrap();
    let (text, _) = deferred(&paused, &own).await;
    assert!(text.contains("No tenés advertencias"), "{text}");
}

#[tokio::test]
async fn leaving_the_server_forgets_messages_and_warnings_of_this_community() {
    let discord = Discord::start(moderated).await;
    discord.http.set_application_id(101.into());
    let mut gateway = gateway(10);
    gateway.store = Store::fixed(Settings::default());
    crate::antispam::tests::arm(&gateway.safety.antispam);
    let command = serde_json::from_value(warn(202)).unwrap();
    gateway.on_command(&discord.http, &command).await;
    for step in 0..8 {
        let message = serde_json::from_value(posted(1000 + step)).unwrap();
        gateway.on_message(&discord.http, &message).await;
    }
    discord.changes();
    let own: CommandInteraction = serde_json::from_value(own_warnings("300")).unwrap();
    let user = joining(false, false).user;
    gateway
        .on_leave(&discord.http, GuildId::new(43), &user)
        .await;
    let (text, _) = deferred(&gateway, &own).await;
    assert!(text.contains("`202`"), "{text}");
    gateway.on_leave(&discord.http, GUILD, &user).await;
    let (text, _) = deferred(&gateway, &own).await;
    assert!(text.contains("No tenés advertencias"), "{text}");
    let message = serde_json::from_value(posted(1008)).unwrap();
    gateway.on_message(&discord.http, &message).await;
    assert!(discord.changes().is_empty());
}

#[tokio::test]
async fn expired_messages_are_removed_without_a_session() {
    use crate::antispam::tests::{arm, fill, is_clean, timed};
    let discord = Discord::start(moderated).await;
    let (antispam, time) = timed();
    let safety = Safety {
        departures: Arc::default(),
        drafts: Arc::default(),
        antispam: Arc::new(antispam),
        warnings: Arc::default(),
        watch: Arc::default(),
        purges: Arc::default(),
        rules: Arc::default(),
    };
    arm(&safety.antispam);
    fill(&safety.antispam, &discord.http).await;
    time.store(20_000, std::sync::atomic::Ordering::SeqCst);
    let upkeep = safety.tidy(Duration::from_millis(5));
    assert!(
        timeout(Duration::from_millis(100), upkeep).await.is_err(),
        "La limpieza no debe terminar"
    );
    assert!(is_clean(&safety.antispam, &discord.http).await);
}

#[tokio::test]
async fn expired_warnings_are_removed_without_a_session() {
    use std::sync::atomic::Ordering;
    let discord = Discord::start(moderated).await;
    let mut gateway = gateway(10);
    gateway.store = Store::fixed(Settings::default());
    let (warnings, seconds) = crate::warnings::tests::controlled();
    gateway.safety.warnings = warnings;
    let command = serde_json::from_value(warn(202)).unwrap();
    gateway.on_command(&discord.http, &command).await;
    let own: CommandInteraction = serde_json::from_value(own_warnings("300")).unwrap();
    let (text, _) = deferred(&gateway, &own).await;
    assert!(text.contains("`202`"), "{text}");
    seconds.store(24 * 60 * 60, Ordering::SeqCst);
    let upkeep = gateway.safety.tidy(Duration::from_millis(5));
    assert!(
        timeout(Duration::from_millis(100), upkeep).await.is_err(),
        "La limpieza no debe terminar"
    );
    // Con la hora anterior volvería a verse si todavía estuviera en memoria.
    seconds.store(0, Ordering::SeqCst);
    let (text, _) = deferred(&gateway, &own).await;
    assert!(text.contains("No tenés advertencias"), "{text}");
}

/// Diagnostica con un Discord que cuenta las escrituras. Devuelve la única respuesta final.
async fn diagnose(
    gateway: &Gateway,
    name: &str,
    bot_position: u16,
    actor: Permissions,
    options: Value,
) -> String {
    let discord = Discord::start(move |method: &str, path: &str| match (method, path) {
        ("GET", "/guilds/42") => {
            let bot = Permissions::MANAGE_ROLES | Permissions::SEND_MESSAGES;
            let seen = Permissions::VIEW_CHANNEL.bits();
            let roles = [
                role("42", 0, seen),
                role("10", 5, 0),
                role("20", 8, actor.bits()),
                role("30", bot_position, bot.bits()),
            ];
            (200, fake::guild(&roles))
        }
        ("GET", "/guilds/42/members/101") => (200, fake::member("101", "30")),
        ("GET", "/guilds/42/members/104") => (200, fake::member("104", "20")),
        ("GET", "/channels/102") => (
            200,
            json!({
                "id": "102", "type": 0, "name": "canal", "position": 0,
                "guild_id": "42", "permission_overwrites": []
            }),
        ),
        _ => respond(method, path),
    })
    .await;
    discord.http.set_application_id(101.into());
    // Discord envía el rol elegido junto al pedido.
    let resolved = json!({"roles": {"10": role("10", 5, 0)}});
    let data = json!({"options": options, "resolved": resolved});
    let command = command(name, "268435488", data);
    gateway.on_command(&discord.http, &command).await;
    let changes = discord.changes();
    // Solo la demora y la respuesta. Un diagnóstico no cambia nada en el servidor.
    assert_eq!(changes.len(), 2, "{changes:?}");
    assert!(changes[0].contains("/callback") && changes[0].contains("\"flags\":64"));
    assert!(changes[1].contains("/messages/@original"), "{changes:?}");
    let body = changes[1].splitn(3, ' ').nth(2).unwrap();
    let body: Value = serde_json::from_str(body.trim_end()).unwrap();
    assert_eq!(body["allowed_mentions"]["parse"], json!([]));
    body["content"].as_str().unwrap().to_owned()
}

fn panel_review() -> Value {
    let options = json!([
        {"name": "funcion", "type": 3, "value": "panel-roles"},
        {"name": "rol", "type": 8, "value": "10"}
    ]);
    json!([{"name": "permisos", "type": 1, "options": options}])
}

const MANAGER: Permissions = Permissions::MANAGE_GUILD.union(Permissions::MANAGE_ROLES);

#[tokio::test]
async fn a_failing_role_panel_is_explained_and_counted_once() {
    let mut gateway = gateway(10);
    let text = diagnose(&gateway, "diagnostico", 5, MANAGER, panel_review()).await;
    assert!(text.contains("1 problema"), "{text}");
    assert!(text.contains("El rol del bot no supera a <@&10>"), "{text}");
    let text = diagnose(&gateway, "diagnostico", 6, MANAGER, panel_review()).await;
    assert!(text.contains("No encontré problemas en"), "{text}");
    assert!(!text.contains("Sin verificar"), "{text}");

    // El diagnóstico funciona aunque el módulo investigado esté en pausa.
    let mut settings = configured(10);
    settings.modules.set(Module::Roles, false);
    gateway.store = Store::fixed(settings);
    let text = diagnose(&gateway, "diagnostico", 6, MANAGER, panel_review()).await;
    assert!(text.contains("está en pausa"), "{text}");

    let access = gateway.access(
        Capabilities {
            inspect_runtime: true,
            ..Capabilities::default()
        },
        Granted::NONE,
    );
    let Reply::Diagnostics(stats) = gateway.app.execute(Operation::ReadDiagnostics, access) else {
        panic!("Se esperaba el diagnóstico de la instancia");
    };
    assert_eq!((stats.accepted, stats.denied), (4, 0));
}

#[tokio::test]
async fn a_role_revoked_during_the_review_hides_the_result() {
    let gateway = gateway(10);
    let none = Permissions::empty();
    let text = diagnose(&gateway, "diagnostico", 5, none, panel_review()).await;
    assert!(text.contains("permisos actuales"), "{text}");
    assert!(
        !text.contains("<@&10>") && !text.contains("jerarquía"),
        "{text}"
    );
    // Con acceso al servidor pero no a los roles, solo se nombra el permiso propio.
    let only_guild = Permissions::MANAGE_GUILD;
    let text = diagnose(&gateway, "diagnostico", 5, only_guild, panel_review()).await;
    assert!(text.contains("No tenés permiso"), "{text}");
    assert!(!text.contains("<@&10>"), "{text}");
}

#[tokio::test]
async fn diagnostics_need_permission_and_a_public_gateway() {
    let discord = Discord::start(respond).await;
    let mut gateway = gateway(10);
    let data = json!({"options": panel_review(), "resolved": {}});
    let text = immediate(&gateway, &discord, &command("diagnostico", "0", data)).await;
    assert!(text.contains("No tenés el permiso"), "{text}");

    let own = json!([{"name": "comprobar", "type": 1, "options": []}]);
    let text = diagnose(&gateway, "acceso", 6, MANAGER, own.clone()).await;
    assert!(text.contains("`/panel-roles`") && text.contains("No comprueba al bot"));

    gateway.mode = Mode::Private(UserId::new(104));
    for (name, options) in [("diagnostico", panel_review()), ("acceso", own)] {
        let text = diagnose(&gateway, name, 6, MANAGER, options).await;
        assert!(text.contains(PRIVATE_DIAGNOSTICS), "{text}");
    }
}

/// Pide algo sin permisos de gestión. Devuelve la respuesta, sea inmediata o demorada.
async fn request_as(gateway: &Gateway, name: &str, permissions: &str, options: Value) -> String {
    let discord = Discord::start(respond).await;
    discord.http.set_application_id(101.into());
    let resolved = json!({
        "roles": {"20": role("20", 1, 0)},
        "users": {"300": {"id": "300", "username": "ana"}}
    });
    let data = json!({"options": options, "resolved": resolved});
    gateway
        .on_command(&discord.http, &command(name, permissions, data))
        .await;
    discord.changes().join("\n")
}

fn action(name: &str, options: Value) -> Value {
    json!([{"name": name, "type": 1, "options": options}])
}

#[tokio::test]
async fn a_granted_function_works_until_it_is_removed() {
    let dir = TestDir::new("accesos-gateway");
    let mut gateway = gateway(10);
    let grants = Arc::new(AccessStore::open(&dir, GUILD, [7; 32]).unwrap());
    gateway.grants = Some(grants.clone());
    gateway.cases = Some(Arc::new(CaseStore::open(&dir, GUILD, [7; 32]).unwrap()));
    let refused = "No tenés el permiso";
    let pending = action("pendientes", json!([]));
    let give = json!([
        {"name": "funcion", "type": 3, "value": "soporte"},
        {"name": "rol", "type": 8, "value": "20"}
    ]);
    // Gestionar el servidor no alcanza para conceder.
    for permissions in ["0", "32"] {
        let text = request_as(
            &gateway,
            "acceso",
            permissions,
            action("asignar", give.clone()),
        )
        .await;
        assert!(text.contains(refused), "{text}");
    }
    assert!(grants.current().entries().is_empty());
    let text = request_as(&gateway, "acceso", "8", action("asignar", give.clone())).await;
    assert!(text.contains("Acceso concedido"), "{text}");

    // Quien hace el pedido no tiene roles. Una persona se delega aparte.
    let text = request_as(&gateway, "soporte", "0", pending.clone()).await;
    assert!(text.contains(refused), "{text}");
    let holder = Holder::Person(104);
    let given = grants.give(1.into(), holder, Function::Support, None, Some(1), now());
    assert!(given.await.unwrap().is_ok());
    let text = request_as(&gateway, "soporte", "0", pending.clone()).await;
    assert!(text.contains("No hay casos abiertos"), "{text}");
    // Atender no permite abrir el servicio, configurar ni usar otras funciones.
    for (name, options) in [
        ("soporte", action("activar", json!([]))),
        ("agenda", action("ver", json!([]))),
        ("modulos", action("ver", json!([]))),
        ("acceso", action("listar", json!([]))),
        ("configurar", action("revisar", json!([]))),
    ] {
        let text = request_as(&gateway, name, "0", options).await;
        assert!(text.contains(refused), "{name} {text}");
    }
    grants.take(holder, None).await.unwrap();
    let text = request_as(&gateway, "soporte", "0", pending).await;
    assert!(text.contains(refused), "{text}");
}

#[tokio::test]
async fn leaving_the_server_removes_the_delegations() {
    let dir = TestDir::new("accesos-salida");
    let discord = Discord::start(respond).await;
    let mut gateway = gateway(10);
    let grants = Arc::new(AccessStore::open(&dir, GUILD, [7; 32]).unwrap());
    gateway.grants = Some(grants.clone());
    for holder in [Holder::Person(300), Holder::Role(300)] {
        let given = grants.give(1.into(), holder, Function::Polls, None, Some(1), now());
        assert!(given.await.unwrap().is_ok());
    }
    let user = joining(false, false).user;
    gateway.on_leave(&discord.http, GUILD, &user).await;
    // Un rol con el mismo número no se toca.
    let left = grants.current();
    assert!(left.entries().len() == 1 && left.entries()[0].holder == Holder::Role(300));
}

#[tokio::test]
async fn personal_data_is_only_attached_when_requested() {
    let gateway = gateway(10);
    let text = request_as(&gateway, "privacidad", "0", action("exportar", json!([]))).await;
    assert!(text.contains("mis-datos.json"), "{text}");
    assert!(text.contains("\"cuenta\": \"104\""), "{text}");
    let text = request_as(&gateway, "privacidad", "0", action("resumen", json!([]))).await;
    assert!(text.contains("no disponible en esta instalación"), "{text}");
    assert!(!text.contains("mis-datos.json"), "{text}");
    let text = request_as(&gateway, "info", "0", action("bot", json!([]))).await;
    assert!(text.contains("T-CUM3.0"), "{text}");
}

#[tokio::test]
async fn a_sanction_leaves_a_case_that_only_the_team_can_read() {
    let discord = Discord::start(|method, path| match (method, path) {
        ("GET", "/guilds/42") => (
            200,
            fake::guild(&[role("42", 0, 0), role("10", 1, 0), role("20", 5, 0)]),
        ),
        ("GET", "/guilds/42/members/300") => (200, fake::member("300", "10")),
        ("GET", path) if path.starts_with("/guilds/42/members/") => {
            (200, fake::member("104", "20"))
        }
        ("PATCH", "/webhooks/101/token/messages/@original") => (200, fake::message()),
        _ => (204, Value::Null),
    })
    .await;
    discord.http.set_application_id(101.into());
    let dir = TestDir::new("sancion");
    let mut gateway = gateway(10);
    gateway.history = Some(history_in(&dir));
    let send = async |name: &str, permissions: &str, options: Value| {
        let users = json!({"users": {"300": {"id": "300", "username": "ana"}}});
        let mut command = fake::command(name, options, users);
        let bits = Permissions::from_bits_truncate(permissions.parse().unwrap());
        command.member.as_mut().unwrap().permissions = Some(bits);
        gateway.on_command(&discord.http, &command).await;
        discord.changes().join("\n")
    };
    let on = json!([{"name": "activar", "type": 1,
        "options": [{"name": "confirmar", "type": 5, "value": true}]}]);
    let search = || json!([{"name": "buscar", "type": 1, "options": []}]);
    let denied = send("registro", "1099511627776", on.clone()).await;
    assert!(denied.contains("No tenés el permiso"), "{denied}");
    let active = send("registro", "32", on).await;
    assert!(active.contains("Registro activo"), "{active}");
    let ban = json!([{"name": "persona", "type": 6, "value": "300"}]);
    let banned = send("banear", "4", ban).await;
    assert!(banned.contains("Caso `1`"), "{banned}");
    // Poder banear o gestionar el servidor no alcanza para leer el historial.
    for permissions in ["0", "4", "32"] {
        let denied = send("caso", permissions, search()).await;
        assert!(denied.contains("No tenés el permiso"), "{denied}");
    }
    let found = send("caso", "1099511627776", search()).await;
    assert!(found.contains("Casos encontrados: 1"), "{found}");

    // La prueba privada no lo usa, aunque exista el archivo.
    gateway.mode = Mode::Private(UserId::new(104));
    let mut command = fake::command("caso", search(), json!({}));
    command.member.as_mut().unwrap().permissions = Some(Permissions::ADMINISTRATOR);
    gateway.on_command(&discord.http, &command).await;
    let answer = discord.changes().join("\n");
    assert!(answer.contains(PRIVATE_DATA), "{answer}");
}

fn inbox_in(dir: &TestDir) -> Arc<Inbox> {
    Arc::new(Inbox::open(dir, GUILD, [7; 32]).unwrap())
}

fn jobs_in(dir: &TestDir) -> Arc<Jobs> {
    Arc::new(Jobs::open(dir, GUILD, [7; 32]).unwrap())
}

/// Una comunidad con el registro activo y todos los almacenes de esta función.
async fn reviewed(dir: &TestDir) -> Gateway {
    let mut gateway = gateway(10);
    gateway.history = Some(history_in(dir));
    gateway.inbox = Some(inbox_in(dir));
    gateway.jobs = Some(jobs_in(dir));
    let confirm = json!([{"name": "confirmar", "type": 5, "value": true}]);
    let text = request_as(&gateway, "registro", "32", action("activar", confirm)).await;
    assert!(text.contains("Registro activo"), "{text}");
    gateway
}

const REFUSED: &str = "No tenés el permiso";

fn community_in(dir: &TestDir) -> Arc<CommunityStore> {
    Arc::new(CommunityStore::open(dir, GUILD, [7; 32]).unwrap())
}

fn containment_in(dir: &TestDir) -> Arc<ContainmentStore> {
    Arc::new(ContainmentStore::open(dir, GUILD, [7; 32]).unwrap())
}

#[tokio::test]
async fn containment_needs_public_storage_and_the_callers_permissions() {
    let dir = TestDir::new("contencion-gateway");
    let mut gateway = gateway(10);
    let commands = [
        ("canal", "revisar", "16", "32"),
        ("antiraid", "estado", "32", "16"),
        ("antiraid", "contener", "48", "32"),
        ("antiraid", "contener", "48", "16"),
        ("integridad", "cambios", "8", "48"),
    ];
    assert!(!gateway.features().containment);
    for (name, option, allowed, denied) in commands {
        let options = action(option, json!([]));
        let refusal = request_as(&gateway, name, denied, options.clone()).await;
        assert!(refusal.contains(REFUSED), "{refusal}");
        let missing = request_as(&gateway, name, allowed, options).await;
        assert!(missing.contains(NO_CONTAINMENT), "{missing}");
    }
    gateway.containment = Some(containment_in(&dir));
    assert!(gateway.features().containment);
    gateway.mode = Mode::Private(UserId::new(104));
    assert!(!gateway.features().containment);
    for (name, option, allowed, _) in commands {
        let text = request_as(&gateway, name, allowed, action(option, json!([]))).await;
        assert!(text.contains(PRIVATE_DATA), "{text}");
    }
}

#[tokio::test]
async fn purges_and_native_rules_need_the_public_mode_and_their_permissions() {
    let mut gateway = gateway(10);
    let commands = [
        ("purga", "ejecutar", "8192", "32"),
        ("automod", "listar", "32", "8192"),
    ];
    for (name, option, allowed, denied) in commands {
        let options = action(option, json!([]));
        let refusal = request_as(&gateway, name, denied, options.clone()).await;
        assert!(refusal.contains(REFUSED), "{refusal}");
        let text = request_as(&gateway, name, allowed, options).await;
        assert!(
            !text.contains(REFUSED) && !text.contains(PRIVATE_DATA),
            "{text}"
        );
    }
    gateway.mode = Mode::Private(UserId::new(104));
    for (name, option, allowed, _) in commands {
        let text = request_as(&gateway, name, allowed, action(option, json!([]))).await;
        assert!(text.contains(PRIVATE_DATA), "{text}");
    }
}

#[tokio::test]
async fn containment_only_observes_people_of_this_community_and_keeps_counts_on_retry() {
    let dir = TestDir::new("contencion-ingresos");
    let mut gateway = gateway(10);
    gateway.store = Store::fixed(Settings::default());
    gateway.containment = Some(containment_in(&dir));
    let discord = Discord::start(respond).await;
    let mut person = joining(false, false);
    person.joined_at = Some(Timestamp::from_unix_timestamp(now() - 1).unwrap());
    gateway.on_join(&discord.http, &person).await;
    gateway.on_join(&discord.http, &person).await;
    person.joined_at = None;
    person.guild_id = GuildId::new(43);
    gateway.on_join(&discord.http, &person).await;
    person.guild_id = GUILD;
    person.user.bot = true;
    gateway.on_join(&discord.http, &person).await;
    person.user.bot = false;
    gateway.mode = Mode::Private(UserId::new(104));
    gateway.on_join(&discord.http, &person).await;
    assert!(discord.changes().is_empty());

    let mut retry = self::gateway(10);
    retry.safety = gateway.safety.clone();
    retry.containment = gateway.containment.clone();
    retry.sees_members = false;
    let text = request_as(&retry, "antiraid", "32", action("estado", json!([]))).await;
    assert!(text.contains("Última hora: 1 ·"), "{text}");
    assert!(!text.contains("ingresos llegaron sin hora"), "{text}");
    assert!(text.contains("Server Members Intent"), "{text}");
}

#[tokio::test]
async fn containment_restores_an_overdue_lock_after_reopening_public_storage() {
    use crate::channels::tests::{World, channel, number};
    use bot_application::containment::{End, Stage};

    let mut world = World::new("restauracion-gateway").await;
    world.now = now() - 7200;
    let options = json!([number("tiempo", 60), channel("canal", 200)]);
    let text = Box::pin(world.send("bloquear", options)).await;
    assert!(text.contains("Cerré la escritura"), "{text}");
    assert!(world.model().general(200).is_some());
    world.reopen();
    let private = Private {
        containment: Some(world.store.clone()),
        ..Private::default()
    };
    let dispatches = Dispatches::default();
    let http = &world.discord.http;
    let mode = Mode::Private(UserId::new(104));
    assert!(
        restore(http, GUILD, &mode, &private, &dispatches)
            .now_or_never()
            .is_none()
    );
    assert!(world.model().general(200).is_some());
    let mode = public();
    let restored = async {
        while world.stage(1).await != Stage::Closed(End::Restored) {
            sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::select! {
        never = restore(http, GUILD, &mode, &private, &dispatches) => match never {},
        result = timeout(PATIENCE, restored) => result.unwrap(),
    }
    assert!(world.model().general(200).is_none());
}

#[tokio::test]
async fn containment_pause_keeps_recovery_and_inventory_available() {
    let dir = TestDir::new("contencion-pausa");
    let mut gateway = gateway(10);
    gateway.containment = Some(containment_in(&dir));
    let mut modules = Modules::ALL_ENABLED;
    modules.set(Module::Moderation, false);
    gateway.store = Store::fixed(Settings {
        modules,
        ..Settings::default()
    });
    for (name, option, permissions, answer) in [
        ("canal", "lento", "16", PAUSED_REPLY),
        ("canal", "bloquear", "16", PAUSED_REPLY),
        ("canal", "cerrar", "16", PAUSED_REPLY),
        ("antiraid", "contener", "48", PAUSED_REPLY),
        ("antiraid", "contener", "32", REFUSED),
        ("canal", "revisar", "16", "No hay canales restringidos"),
        ("antiraid", "levantar", "32", "No hay ninguna contención"),
        ("integridad", "cambios", "8", "No hay cambios anotados"),
    ] {
        let text = request_as(&gateway, name, permissions, action(option, json!([]))).await;
        assert!(text.contains(answer), "{name} {option} {text}");
    }
    for (name, option) in [
        ("canal", "revisar"),
        ("antiraid", "estado"),
        ("integridad", "cambios"),
    ] {
        let bad = action(
            option,
            json!([{"name":"extra","type":3,"value":"@everyone"}]),
        );
        let text = request_as(&gateway, name, "8", bad).await;
        assert!(
            text.contains(crate::args::INVALID) && !text.contains("@everyone"),
            "{text}"
        );
    }
}

#[tokio::test]
async fn members_report_and_only_the_team_reviews() {
    let dir = TestDir::new("denuncias-gateway");
    let gateway = reviewed(&dir).await;
    let new = json!([
        {"name": "persona", "type": 6, "value": "300"},
        {"name": "categoria", "type": 3, "value": "spam"}
    ]);
    let text = request_as(&gateway, "denuncia", "0", action("crear", new)).await;
    assert!(text.contains("Denuncia 1 recibida"), "{text}");
    let queue = || action("revisar", json!([]));
    // Banear o gestionar el servidor no alcanza para revisar.
    for permissions in ["0", "4", "32"] {
        let text = request_as(&gateway, "denuncia", permissions, queue()).await;
        assert!(!text.contains("<@300>"), "{text}");
        assert!(text.contains("equipo de moderación"), "{text}");
    }
    // Otra persona del equipo la encuentra, sin saber quién denunció.
    let users = json!({"options": queue()});
    let mut staff = command("denuncia", "1099511627776", users);
    staff.user.id = 900.into();
    let (text, changes) = deferred(&gateway, &staff).await;
    assert!(changes.is_empty(), "{changes:?}");
    assert!(text.contains("<@300>") && !text.contains("104"), "{text}");
    // Pausar la moderación no impide consultar lo propio ni apelar.
    let mut modules = Modules::ALL_ENABLED;
    modules.set(Module::Moderation, false);
    let mut paused = gateway;
    paused.store = Store::fixed(Settings {
        modules,
        ..Settings::default()
    });
    let text = request_as(&paused, "denuncia", "0", action("estado", json!([]))).await;
    assert!(text.contains("Tus denuncias"), "{text}");
    let text = request_as(&paused, "apelacion", "0", action("ver", json!([]))).await;
    assert!(text.contains("No hay apelaciones"), "{text}");
}

#[tokio::test]
async fn reviews_and_penalties_need_public_mode_and_every_store() {
    let dir = TestDir::new("sin-revisiones");
    let mut gateway = reviewed(&dir).await;
    let commands = [
        ("denuncia", "estado", NO_REVIEWS),
        ("apelacion", "ver", NO_REVIEWS),
        ("moderacion", "pendientes", NO_PENALTIES),
    ];
    for (name, option, unavailable) in commands {
        let text = request_as(&gateway, name, "8", action(option, json!([]))).await;
        assert!(!text.contains(unavailable), "{text}");
    }
    // El historial falta aunque estén los otros dos almacenes.
    let history = gateway.history.take();
    for (name, option, unavailable) in commands {
        let text = request_as(&gateway, name, "8", action(option, json!([]))).await;
        assert!(text.contains(unavailable), "{text}");
    }
    let features = gateway.features();
    assert!(!features.reviews && !features.penalties);
    gateway.history = history;
    assert!(gateway.features().reviews && gateway.features().penalties);
    gateway.mode = Mode::Private(UserId::new(104));
    for (name, option, _) in commands {
        let text = request_as(&gateway, name, "8", action(option, json!([]))).await;
        assert!(text.contains(PRIVATE_DATA), "{text}");
    }
    assert!(!gateway.features().reviews && !gateway.features().penalties);
}

#[tokio::test]
async fn a_pause_refuses_new_penalties_but_lists_the_pending_ones() {
    let dir = TestDir::new("penas-pausa");
    let mut gateway = reviewed(&dir).await;
    let mut modules = Modules::ALL_ENABLED;
    modules.set(Module::Moderation, false);
    gateway.store = Store::fixed(Settings {
        modules,
        ..Settings::default()
    });
    let new = json!([
        {"name": "persona", "type": 6, "value": "300"},
        {"name": "tiempo", "type": 4, "value": 60}
    ]);
    for option in ["ban-temporal", "programar"] {
        let text = request_as(&gateway, "moderacion", "4", action(option, new.clone())).await;
        assert!(text.contains(PAUSED_REPLY), "{text}");
    }
    let text = request_as(&gateway, "moderacion", "4", action("pendientes", json!([]))).await;
    assert!(text.contains("No hay vencimientos pendientes"), "{text}");
    let text = request_as(
        &gateway,
        "moderacion",
        "32",
        action("pendientes", json!([])),
    )
    .await;
    assert!(text.contains(REFUSED), "{text}");
}

/// Banea por una hora y después atrasa el vencimiento, para no esperar.
async fn overdue_ban(dir: &TestDir) -> (Arc<HistoryStore>, Arc<Jobs>) {
    let gateway = reviewed(dir).await;
    let (history, jobs) = (gateway.history.unwrap(), gateway.jobs.unwrap());
    let discord = Discord::start(|method, path| match (method, path) {
        ("GET", "/guilds/42") => {
            let ban = Permissions::BAN_MEMBERS.bits();
            (200, fake::guild(&[role("42", 0, 0), role("20", 5, ban)]))
        }
        ("GET", "/guilds/42/members/104") => (200, fake::member("104", "20")),
        ("GET", path) if path.starts_with("/guilds/42/members/300") => {
            (404, json!({"code": 10007, "message": "Unknown Member"}))
        }
        ("GET", "/guilds/42/bans/300") => (404, json!({"code": 10026, "message": "Unknown Ban"})),
        _ => (204, Value::Null),
    })
    .await;
    let options = json!([
        {"name": "persona", "type": 6, "value": "300"},
        {"name": "tiempo", "type": 4, "value": 60}
    ]);
    let users = json!({"users": {"300": {"id": "300", "username": "ana"}}});
    let command = fake::command("moderacion", action("ban-temporal", options), users);
    let earlier = now() - 7200;
    let text = sanctions::run(&discord.http, &command, GUILD, &jobs, &history, earlier).await;
    let text = text.unwrap();
    assert!(text.contains("Baneaste a <@300>"), "{text}");
    (history, jobs)
}

/// Inicia una sesión y devuelve los pedidos que hizo el bot.
async fn enforced(dir: &TestDir, modules: Modules, mode: Mode) -> Vec<String> {
    let (history, jobs) = overdue_ban(dir).await;
    let (discord, listener) = online_with(|method, path| match (method, path) {
        ("GET", "/guilds/42/bans/300") => (
            200,
            json!({"reason": crate::moderation::mark("prueba", 9_000_000_000_000_000_000),
                "user": {"id": "300", "username": "ana"}}),
        ),
        _ => respond(method, path),
    })
    .await;
    let server = async {
        let (mut socket, _) = identified(&listener).await;
        // Sin una sesión no se levanta nada.
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(discord.changes().is_empty());
        start_session(&mut socket).await;
        let changes = timeout(Duration::from_millis(500), next_changes(&discord)).await;
        hang_up(socket, 4004).await;
        changes.unwrap_or_default()
    };
    let store = Store::fixed(Settings {
        modules,
        ..Settings::default()
    });
    let private = Private {
        history: Some(history),
        jobs: Some(jobs),
        ..Private::default()
    };
    let stop = std::future::pending();
    let connection = stay_connected(|| discord.client(), GUILD, &mode, &store, private, stop);
    let both = async { tokio::join!(connection, server) };
    timeout(PATIENCE, both).await.unwrap().1
}

#[tokio::test]
async fn an_overdue_ban_is_lifted_only_after_a_public_session_and_without_a_pause() {
    let dir = TestDir::new("vencimiento");
    let changes = enforced(&dir, Modules::ALL_ENABLED, public()).await;
    assert_eq!(changes.len(), 1, "{changes:?}");
    let lifted = "DELETE /api/v10/guilds/42/bans/300";
    assert!(changes[0].starts_with(lifted), "{changes:?}");

    let mut paused = Modules::ALL_ENABLED;
    paused.set(Module::Moderation, false);
    let private = Mode::Private(UserId::new(104));
    for (label, modules, mode) in [
        ("vencimiento-pausa", paused, public()),
        ("vencimiento-privado", Modules::ALL_ENABLED, private),
    ] {
        let dir = TestDir::new(label);
        let changes = enforced(&dir, modules, mode).await;
        assert!(changes.is_empty(), "{changes:?}");
    }
}

#[tokio::test]
async fn expired_reports_and_penalties_are_removed_without_a_session_during_a_pause() {
    let dir = TestDir::new("limpieza-revisiones");
    let gateway = reviewed(&dir).await;
    let (inbox, history) = (gateway.inbox.unwrap(), gateway.history.unwrap());
    let old = now() - 400 * 86_400;
    let new = json!([
        {"name": "persona", "type": 6, "value": "300"},
        {"name": "categoria", "type": 3, "value": "spam"}
    ]);
    let users = json!({"users": {"300": {"id": "300", "username": "ana"}}});
    let report = fake::command("denuncia", action("crear", new), users);
    let text = appeals::run(&report, &inbox, &history, false, old).await;
    assert!(text.contains("recibida"), "{text}");
    // Una tarea ya cancelada, que solo falta retirar.
    let discord = Discord::start(respond).await;
    let other = TestDir::new("limpieza-penas");
    let (_, banned) = overdue_ban(&other).await;
    let cancel = action(
        "cancelar",
        json!([{"name": "tarea", "type": 4, "value": 1}]),
    );
    let cancel = fake::command("moderacion", cancel, json!({}));
    let text = sanctions::run(&discord.http, &cancel, GUILD, &banned, &history, old).await;
    assert!(text.unwrap().contains("Cancelé la tarea"));
    let left = async |at: i64| {
        let list = fake::command("moderacion", action("historial", json!([])), json!({}));
        let text = sanctions::run(&discord.http, &list, GUILD, &banned, &history, at).await;
        (
            inbox.owned(UserId::new(104), old).0.len(),
            text.unwrap().contains("<@300>"),
        )
    };
    assert_eq!(left(old).await, (1, true));
    let mut modules = Modules::ALL_ENABLED;
    modules.set(Module::Moderation, false);
    let store = Store::fixed(Settings {
        modules,
        ..Settings::default()
    });
    let private = Private {
        history: Some(history.clone()),
        inbox: Some(inbox.clone()),
        jobs: Some(banned.clone()),
        ..Private::default()
    };
    let (online, _listener) = online().await;
    // Nadie atiende la conexión, así que nunca hay una sesión.
    let removed = async {
        while left(old).await != (0, false) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        Ok(())
    };
    let mode = public();
    let connection = stay_connected(|| online.client(), GUILD, &mode, &store, private, removed);
    timeout(PATIENCE, connection).await.unwrap().unwrap();
    assert!(inbox_in(&dir).owned(UserId::new(104), old).0.is_empty());
}

#[test]
fn an_unreadable_existing_history_does_not_silently_disable_recording() {
    let dir = crate::fake::TestDir::new("historial-inaccesible");
    assert!(!missing_history_blocks(None, GUILD));
    assert!(!missing_history_blocks(Some(&dir), GUILD));
    std::fs::write(dir.join(format!("historial-{GUILD}.bin")), b"invalid").unwrap();
    assert!(missing_history_blocks(Some(&dir), GUILD));
    assert!(!missing_history_blocks(Some(&dir), GuildId::new(999)));
}

mod entry {
    //! Verificación y roles, desde que llega el aviso de Discord.
    use super::*;
    use crate::member_roles::tests::{World, button as pressing, some_roles};
    use bot_application::loans::{End, Stage};

    /// Una comunidad con un panel, verificación directa y el reloj real.
    async fn community(label: &str) -> (World, Gateway) {
        let mut world = World::new(label).await;
        world.discord.http.set_application_id(101.into());
        world.now = now();
        for person in world.model().people.values_mut() {
            person.joined = 1_700_000_000;
        }
        world.panel("panel", &[10, 11]).await;
        let rules = json!([
            {"name": "texto", "type": 3, "value": "No molestar."},
            {"name": "rol", "type": 8, "value": "12"}
        ]);
        world.send("verificacion", "reglas", rules).await;
        world.send("verificacion", "panel", json!([])).await;
        let mut gateway = gateway(10);
        gateway.store = Store::fixed(Settings::default());
        gateway.entry = Some(world.store.clone());
        (world, gateway)
    }

    async fn press(world: &World, gateway: &Gateway, id: &str, message: u64) -> String {
        world.discord.changes();
        let button = pressing(300, id, None, message);
        gateway.on_button(&world.discord.http, &button).await;
        world.discord.changes().join("\n")
    }

    fn departed(id: u64) -> User {
        serde_json::from_value(json!({"id": id.to_string(), "username": "x"})).unwrap()
    }

    #[tokio::test]
    async fn leaving_this_community_erases_the_request_and_the_personal_tasks() {
        let (mut world, gateway) = community("entrada-salida").await;
        // Sin el almacén de contención, todo pedido espera al equipo.
        for user in [300, 301] {
            let text = world.send_as(user, "verificacion", "aceptar", json!([]));
            assert!(text.await.contains("revisar tu pedido"));
            world.lend(user, 10).await;
        }
        let http = &world.discord.http;
        let kept = async |world: &World| {
            let read = world.store.read(|book| {
                [300, 301].map(|id| {
                    let waits = book.admissions.waiting(id).is_some();
                    (waits, book.loans.of(id).count())
                })
            });
            read.await
        };
        gateway
            .on_leave(http, GuildId::new(43), &departed(300))
            .await;
        assert_eq!(kept(&world).await, [(true, 1), (true, 1)]);
        gateway.on_leave(http, GUILD, &departed(300)).await;
        assert_eq!(kept(&world).await, [(false, 0), (true, 1)]);
        world.reopen();
        assert_eq!(kept(&world).await, [(false, 0), (true, 1)]);
    }

    #[tokio::test]
    async fn buttons_reach_the_store_and_a_pause_stops_only_new_roles() {
        let (mut world, mut gateway) = community("entrada-pausa").await;
        let dir = TestDir::new("entrada-pausa-canales");
        gateway.containment = Some(containment_in(&dir));
        let text = press(&world, &gateway, "ver:1", 501).await;
        assert!(text.contains("Aceptaste las reglas. Te di"), "{text}");
        let text = press(&world, &gateway, "rp:1:1:10", 500).await;
        assert!(text.contains("Te di el rol <@&10>"), "{text}");
        world.lend(301, 10).await;

        let mut modules = Modules::ALL_ENABLED;
        modules.set(Module::Roles, false);
        gateway.store = Store::fixed(Settings {
            modules,
            ..Settings::default()
        });
        for id in ["ver:1", "rp:1:1:11", "rol:11"] {
            let text = press(&world, &gateway, id, 500).await;
            assert!(text.contains(PAUSED_REPLY), "{text}");
        }
        assert_eq!(world.held(300), [10, 12]);
        // Los vencimientos siguen, también después de reiniciar.
        let expire = world.store.change(|book| book.loans.hasten(1, now() - 1));
        expire.await.unwrap();
        world.reopen();
        let private = Private {
            entry: Some(world.store.clone()),
            ..Private::default()
        };
        let (dispatches, mode) = (Dispatches::default(), public());
        let done = async {
            while world.stage(1).await != Stage::Closed(End::Taken) {
                sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::select! {
            never = return_roles(&world.discord.http, GUILD, &mode, &private, &dispatches) => match never {},
            result = timeout(PATIENCE, done) => result.unwrap(),
        }
        assert_eq!(world.held(301), [0; 0]);
    }

    #[tokio::test]
    async fn without_the_store_only_an_old_panel_works_unless_its_rules_are_unreadable() {
        let (world, mut gateway) = community("entrada-cerrada").await;
        gateway.entry = None;
        let text = press(&world, &gateway, "rol:10", 7).await;
        assert!(text.contains("Te di el rol <@&10>"), "{text}");
        for id in ["ver:1", "rp:1:1:11"] {
            let text = press(&world, &gateway, id, 500).await;
            assert!(text.contains(NO_ENTRY), "{text}");
        }
        assert!(gateway.missing_entry(Some(&world.dir)));
        let empty = TestDir::new("entrada-vacia");
        assert!(!gateway.missing_entry(Some(&empty)) && !gateway.missing_entry(None));
        for (name, action_name, permissions) in [
            ("roles", "vencer", "268435456"),
            ("verificacion", "estado", "0"),
        ] {
            let options = action(action_name, json!([]));
            let text = request_as(&gateway, name, permissions, options).await;
            assert!(text.contains(NO_ENTRY), "{text}");
        }
        gateway.entry = Some(world.store.clone());
        gateway.mode = Mode::Private(UserId::new(104));
        let options = action("vencer", json!([]));
        let text = request_as(&gateway, "roles", "268435456", options).await;
        assert!(text.contains(PRIVATE_DATA), "{text}");
    }

    #[tokio::test]
    async fn the_automatic_role_never_joins_an_incompatible_one() {
        let (mut world, mut gateway) = community("entrada-automatico").await;
        let group = json!(some_roles(&[10, 11]));
        world.send("roles", "exclusivos", group).await;
        gateway.store = Store::fixed(Settings {
            auto_role: Some(RoleId::new(10)),
            ..Settings::default()
        });
        let http = &world.discord.http;
        world.model().people.get_mut(&300).unwrap().roles = vec![11];
        gateway.on_join(http, &joining(false, false)).await;
        assert_eq!(world.held(300), [11]);
        world.model().people.get_mut(&300).unwrap().roles.clear();
        gateway.on_join(http, &joining(false, false)).await;
        assert_eq!(world.held(300), [10]);
    }

    #[tokio::test]
    async fn a_removal_seen_by_discord_cancels_the_task() {
        let (mut world, gateway) = community("entrada-quitado").await;
        world.lend(300, 10).await;
        world.model().people.get_mut(&300).unwrap().roles.clear();
        let http = &world.discord.http;
        let mut foreign = updated(false);
        foreign.guild_id = GuildId::new(43);
        gateway.on_update(http, &foreign).await;
        assert_eq!(world.stage(1).await, Stage::Active);
        gateway.on_update(http, &updated(false)).await;
        assert_eq!(world.stage(1).await, Stage::Closed(End::Removed));
    }
}

mod shared {
    use super::*;

    fn mark(person: u64, at: i64) -> bot_application::absences::Absence {
        bot_application::absences::Absence {
            person,
            at,
            until: at + 3600,
            reason: String::new(),
        }
    }

    async fn absent(gateway: &Gateway) -> Vec<u64> {
        let store = gateway.community().unwrap();
        let people = store.read(|book| {
            let entries = book.absences.entries().iter();
            entries.map(|absence| absence.person).collect()
        });
        people.await
    }

    #[tokio::test]
    async fn leaving_or_joining_again_forgets_the_absence() {
        let dir = TestDir::new("compartido-salida");
        let mut gateway = gateway(10);
        gateway.store = Store::fixed(Settings::default());
        gateway.community = Some(community_in(&dir));
        let store = gateway.community.clone().unwrap();
        let mark = async |person| {
            let marked = store.change(|book| book.absences.mark(mark(person, now())));
            assert!(marked.await.unwrap().is_ok());
        };
        mark(300).await;
        mark(301).await;
        let discord = Discord::start(respond).await;
        let user: User = serde_json::from_value(json!({"id": "300", "username": "x"})).unwrap();
        let other = GuildId::new(43);
        gateway.on_leave(&discord.http, other, &user).await;
        assert_eq!(absent(&gateway).await, [300, 301]);
        gateway.on_leave(&discord.http, GUILD, &user).await;
        assert_eq!(absent(&gateway).await, [301]);
        gateway.community = Some(community_in(&dir));
        assert_eq!(absent(&gateway).await, [301]);

        // Se perdió el aviso de salida y volvió a entrar.
        let mut back = joining(false, false);
        back.user.id = UserId::new(301);
        back.joined_at = Some(Timestamp::from_unix_timestamp(now() + 60).unwrap());
        gateway.on_join(&discord.http, &back).await;
        assert!(absent(&gateway).await.is_empty());
    }

    #[tokio::test]
    async fn the_longest_welcome_keeps_its_only_mention() {
        let server = "ñ🎂".repeat(33);
        let discord = Discord::start(move |method, path| {
            if method == "GET" && path.starts_with("/guilds/42") {
                let mut guild = fake::guild(&[role("42", 0, 0)]);
                guild["name"] = json!(server);
                guild["approximate_member_count"] = json!(1234);
                return (200, guild);
            }
            respond(method, path)
        })
        .await;
        let dir = TestDir::new("compartido-bienvenida");
        for text in [
            "{servidor}".repeat(98) + " {persona}",
            "{persona} <@1> <@&2> @everyone {cantidad} ".to_owned() + &"{servidor}".repeat(95),
        ] {
            assert!(text.len() <= 1000);
            let mut notice = Notice::new(200.into(), text);
            notice.guide = true;
            notice.image = Some("https://a.example/x.png".into());
            let mut gateway = gateway(10);
            gateway.store = Store::fixed(Settings {
                welcome: Some(notice),
                ..Settings::default()
            });
            gateway.community = Some(community_in(&dir));
            gateway.on_join(&discord.http, &joining(false, false)).await;
            let changes = discord.changes();
            assert_eq!(changes.len(), 1, "{changes:?}");
            let (_, body) = changes[0].split_once(" {").unwrap();
            let body: Value = serde_json::from_str(&format!("{{{}", body.trim())).unwrap();
            let content = body["content"].as_str().unwrap();
            assert!(content.contains("<@300>") && !content.contains("{cantidad}"));
            assert!(content.encode_utf16().count() <= 2000);
            assert_eq!(body["allowed_mentions"]["parse"], json!([]));
            assert_eq!(body["allowed_mentions"]["users"], json!(["300"]));
            assert_eq!(body["embeds"][0]["image"]["url"], "https://a.example/x.png");
            assert_eq!(
                body["components"][0]["components"][0]["custom_id"],
                "dir:guia"
            );
            // Sin el directorio, el botón no abriría nada.
            gateway.community = None;
            gateway.on_join(&discord.http, &joining(false, false)).await;
            assert!(!discord.changes()[0].contains("dir:guia"));
        }
    }

    #[tokio::test]
    async fn the_preview_reaches_discord_with_its_image_and_button() {
        let mut gateway = gateway(10);
        let mut settings = configured(10);
        let welcome = settings.welcome.as_mut().unwrap();
        welcome.guide = true;
        welcome.image = Some("https://a.example/x.png".into());
        gateway.store = Store::fixed(settings);
        let sent = request_as(&gateway, "bienvenida", "32", action("probar", json!([]))).await;
        assert!(
            sent.contains("Persona de ejemplo") && !sent.contains("/channels/"),
            "{sent}"
        );
        assert!(
            sent.contains("dir:guia") && sent.contains("x.png"),
            "{sent}"
        );
    }

    #[tokio::test]
    async fn community_commands_need_public_mode_storage_and_their_permissions() {
        let dir = TestDir::new("compartido-modo");
        let mut gateway = gateway(10);
        for (name, step) in [
            ("directorio", "reglas"),
            ("invitaciones", "listar"),
            ("ausente", "estado"),
        ] {
            let text = request_as(&gateway, name, "32", action(step, json!([]))).await;
            assert!(text.contains("El directorio, las invitaciones"), "{text}");
        }
        gateway.community = Some(community_in(&dir));
        let text = request_as(&gateway, "invitaciones", "0", action("listar", json!([]))).await;
        assert!(text.contains("No tenés el permiso"), "{text}");
        let text = request_as(&gateway, "ausente", "0", action("estado", json!([]))).await;
        assert!(text.contains("No figurás ausente"), "{text}");
        gateway.mode = Mode::Private(UserId::new(104));
        for (name, step) in [
            ("directorio", "reglas"),
            ("invitaciones", "listar"),
            ("ausente", "estado"),
        ] {
            let text = request_as(&gateway, name, "32", action(step, json!([]))).await;
            assert!(text.contains(PRIVATE_DATA), "{text}");
        }
    }

    #[tokio::test]
    async fn the_guide_button_answers_in_private_only_in_this_community() {
        let dir = TestDir::new("compartido-guia");
        let mut gateway = gateway(10);
        gateway.community = Some(community_in(&dir));
        let store = gateway.community.clone().unwrap();
        let rules = store.change(|book| book.directory.rules = "Respeto".into());
        rules.await.unwrap();
        let discord = Discord::start(respond).await;
        discord.http.set_application_id(101.into());
        let mut button = crate::member_roles::tests::button(300, "dir:guia", None, 500);
        gateway.on_button(&discord.http, &button).await;
        let changes = discord.changes();
        assert!(changes[0].contains("\"flags\":64"), "{changes:?}");
        assert!(changes[1].contains("/directorio reglas"), "{changes:?}");
        button.guild_id = Some(GuildId::new(43));
        gateway.on_button(&discord.http, &button).await;
        assert!(discord.changes().is_empty());
    }
}

fn attention_in(dir: &TestDir) -> Arc<AttentionStore> {
    Arc::new(AttentionStore::open(dir, GUILD, [7; 32]).unwrap())
}

#[tokio::test]
async fn a_role_of_an_area_attends_only_its_cases_and_only_while_it_has_them() {
    let dir = TestDir::new("area");
    let gateway = supported(&dir);
    let discord = Discord::start(respond).await;
    support(
        &gateway,
        &asks(HELPER, 191, "soporte", "activar", json!([])),
    )
    .await;
    let area = json!([
        typed("accion", "agregar"), typed("area", "Pagos"),
        {"name": "rol", "type": 8, "value": "15"}
    ]);
    let mut add = asks(HELPER, 192, "soporte", "colas", area);
    add.data.resolved.roles = serde_json::from_value(json!({"15": role("15", 1, 0)})).unwrap();
    let text = support(&gateway, &add).await;
    assert!(text.starts_with("Listo"), "{text}");
    for (person, event) in [(OWNER, 200), (STRANGER, 201)] {
        let open = json!([typed("mensaje", "No puedo pagar")]);
        support(&gateway, &asks(person, event, "ticket", "abrir", open)).await;
    }
    let choose = json!([typed("area", "pagos")]);
    let text = support(&gateway, &asks(OWNER, 202, "ticket", "categoria", choose)).await;
    assert!(text.contains("Pagos"), "{text}");

    // Sin Gestionar servidor ni un acceso delegado, pero con el rol del área.
    let mut pending = asks(301, 100, "soporte", "pendientes", json!([]));
    pending.member.as_mut().unwrap().permissions = Some(Permissions::empty());
    pending.member.as_mut().unwrap().roles.clear();
    let text = immediate(&gateway, &discord, &pending).await;
    assert!(text.contains("No tenés el permiso"), "{text}");
    pending.member.as_mut().unwrap().roles = vec![RoleId::new(15)];
    // El pedido dice que tiene el rol, pero Discord ya no.
    let text = support(&gateway, &pending).await;
    assert!(!text.contains("`200`") && !text.contains("`201`"), "{text}");
    // Tampoco activa el servicio.
    let mut enable = pending.clone();
    enable.data.options = asks(301, 204, "soporte", "activar", json!([])).data.options;
    let text = immediate(&gateway, &discord, &enable).await;
    assert!(text.contains("No tenés el permiso"), "{text}");

    let current = Discord::start(|method: &str, path: &str| match (method, path) {
        ("GET", "/guilds/42") => (200, fake::guild(&[role("42", 0, 0), role("15", 1, 0)])),
        ("GET", "/guilds/42/members/301") => (200, fake::member("301", "15")),
        _ => respond(method, path),
    })
    .await;
    current.http.set_application_id(101.into());
    gateway.on_command(&current.http, &pending).await;
    let answer = current.changes().pop().unwrap();
    assert!(
        answer.contains("`200`") && !answer.contains("`201`"),
        "{answer}"
    );
}

fn modal(custom_id: &str, answers: &[&str]) -> ModalInteraction {
    let mut input = json!(button(custom_id, &[]));
    let rows = answers.iter().enumerate().map(|(index, text)| {
        let field = json!({"type": 4, "custom_id": index.to_string(), "value": text});
        json!({"type": 1, "components": [field]})
    });
    input["type"] = json!(5);
    input["token"] = json!("test-only");
    input["data"] = json!({"custom_id": custom_id, "components": rows.collect::<Vec<_>>()});
    serde_json::from_value(input).unwrap()
}

#[tokio::test]
async fn r14_departure_invalidates_pending_interactions() {
    use bot_application::{forms::Field, support::Actor};
    let dir = TestDir::new("formulario-ventana");
    let mut gateway = supported(&dir);
    let store = attention_in(&dir);
    gateway.attention = Some(store.clone());
    let publish = store.change(|book| {
        book.forms.create(1, "Equipo", "Sumate", 20, 10)?;
        let field = Field {
            name: "Motivo".into(),
            max: 50,
            required: true,
        };
        book.forms.set_field("Equipo", field, now())?;
        book.forms
            .publish("Equipo")
            .map(|form| (form.id, form.version))
    });
    let (id, version) = publish.await.unwrap().unwrap();
    let custom_id = format!("fo:{id}:{version}");
    let discord = Discord::start(respond).await;
    discord.http.set_application_id(101.into());
    gateway
        .on_button(&discord.http, &button(&custom_id, &[]))
        .await;
    let window = discord.changes();
    assert!(
        window.len() == 1 && window[0].contains(r#""type":9"#),
        "{window:?}"
    );
    assert!(window[0].contains("Motivo"), "{window:?}");
    gateway
        .on_modal(&discord.http, &modal(&custom_id, &["Porque sí"]))
        .await;
    let sent = discord.changes();
    assert!(
        sent[0].contains(r#""flags":64"#) && sent[1].contains("Guardé"),
        "{sent:?}"
    );
    // Una ventana vieja, ajena o con otros campos no guarda nada.
    for (custom_id, answers) in [
        ("fo:1:99", &["x"][..]),
        (&custom_id, &["x", "y"]),
        (&custom_id, &[" "]),
    ] {
        gateway
            .on_modal(&discord.http, &modal(custom_id, answers))
            .await;
        assert!(
            !discord
                .changes()
                .iter()
                .any(|sent| sent.contains("Guardé") || sent.contains("Reemplacé"))
        );
    }
    let mut foreign = modal(&custom_id, &["x"]);
    foreign.guild_id = Some(GuildId::new(43));
    gateway.on_modal(&discord.http, &foreign).await;
    assert!(discord.changes().is_empty());
    let suggest = store.change(|book| book.faq.suggest(300, "¿Cómo entro?", None, now()));
    suggest.await.unwrap().unwrap();

    // Al irse también suelta los casos que atendía.
    let cases = gateway.cases.clone().unwrap();
    with_cases(&cases, &[OWNER], now()).await;
    let person = UserId::new(300);
    let helper = Actor::Staff(bot_application::support::Agent {
        person,
        manages: true,
        general: false,
        roles: &[],
    });
    let case = (1000 + OWNER).into();
    let take = Asked::Take {
        id: case,
        lapsed: None,
    };
    let taken = cases.handle(GUILD, helper, 2.into(), now(), take).await;
    assert!(matches!(taken, Ok(Ok(_))));
    gateway
        .on_leave(&discord.http, GUILD, &joining(false, false).user)
        .await;
    let left = attention_in(&dir);
    let left = left.read(|book| {
        let replies = book.forms.named("Equipo").unwrap().replies.len();
        (replies, book.faq.suggestions().len())
    });
    assert_eq!(left.await, (0, 0));
    assert!(cases_in(&dir).holder(case).await.is_none());

    gateway
        .on_modal(&discord.http, &modal(&custom_id, &["Tarde"]))
        .await;
    let open = asks(
        300,
        600,
        "ticket",
        "abrir",
        json!([typed("mensaje", "Tarde")]),
    );
    let suggest = asks(
        300,
        601,
        "faq",
        "sugerir",
        json!([typed("pregunta", "Tarde")]),
    );
    gateway.on_command(&discord.http, &open).await;
    gateway.on_command(&discord.http, &suggest).await;
    let counts = store
        .read(|b| {
            (
                b.forms.named("Equipo").unwrap().replies.len(),
                b.faq.suggestions().len(),
            )
        })
        .await;
    assert_eq!(
        (counts, cases.owned(person, now()).await.len()),
        ((0, 0), 0)
    );

    // Al volver, el mismo usuario puede enviar pedidos nuevos.
    let fresh = (instance_report::millis(Timestamp::now()) as u64 + 1 - 1_420_070_400_000) << 22;
    let mut later = modal(&custom_id, &["Nueva"]);
    later.id = fresh.into();
    gateway.on_modal(&discord.http, &later).await;
    for (mut request, id) in [(open, fresh + 1), (suggest, fresh + 2)] {
        request.id = id.into();
        gateway.on_command(&discord.http, &request).await;
    }
    let counts = store
        .read(|b| {
            (
                b.forms.named("Equipo").unwrap().replies.len(),
                b.faq.suggestions().len(),
            )
        })
        .await;
    assert_eq!(
        (counts, cases.owned(person, now()).await.len()),
        ((1, 1), 1)
    );

    // La prueba privada no abre formularios.
    discord.changes();
    gateway.mode = Mode::Private(person);
    gateway
        .on_button(&discord.http, &button(&custom_id, &[]))
        .await;
    let refused = discord.changes();
    assert!(
        refused.len() == 1 && !refused[0].contains(r#""type":9"#),
        "{refused:?}"
    );
}
