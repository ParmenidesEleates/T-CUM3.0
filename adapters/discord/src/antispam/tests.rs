// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::{
    fake::{self, Discord, role},
    settings::Settings,
    translate::tests::GUILD,
};
use bot_application::antispam::{ALLOWED, Counts};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

const CHANNEL: ChannelId = ChannelId::new(102);
const AUTHOR: u64 = 300;
/// Los números de los pedidos y de los mensajes siguen el orden de Discord.
const START: u64 = 1 << 40;
/// Permisos de quien administra el antispam.
const MANAGER: Permissions = Permissions::VIEW_CHANNEL
    .union(Permissions::READ_MESSAGE_HISTORY)
    .union(Permissions::MANAGE_MESSAGES)
    .union(Permissions::MANAGE_GUILD);
const DELETE: &str = "DELETE /api/v10/channels/102/messages/";

/// Lo que responde Discord. Cada prueba cambia solo lo que le interesa.
#[derive(Clone)]
struct World {
    owner: &'static str,
    author_roles: Value,
    /// Permisos del rol 20.
    author_role: Permissions,
    /// Permisos del rol 30, que tiene el bot.
    bot_role: Permissions,
    overwrites: Value,
    kind: u8,
    guild: &'static str,
    /// Dirección que falla.
    broken: &'static str,
    deletion: u16,
}

impl Default for World {
    fn default() -> Self {
        Self {
            owner: "1",
            author_roles: json!(["20"]),
            author_role: Permissions::SEND_MESSAGES,
            bot_role: Permissions::VIEW_CHANNEL | Permissions::MANAGE_MESSAGES,
            overwrites: json!([]),
            kind: 0,
            guild: "42",
            broken: "ninguna",
            deletion: 204,
        }
    }
}

impl World {
    fn answer(&self, method: &str, path: &str) -> (u16, Value) {
        if path == self.broken {
            return (500, json!({"code": 0, "message": "error"}));
        }
        match (method, path) {
            ("DELETE", _) => (self.deletion, json!({"code": 10008, "message": "error"})),
            ("GET", "/channels/102") => (
                200,
                json!({
                    "id": "102", "type": self.kind, "name": "canal", "position": 0,
                    "guild_id": self.guild, "permission_overwrites": self.overwrites
                }),
            ),
            ("GET", "/guilds/42") => {
                let mut guild = fake::guild(&[
                    role("42", 0, 0),
                    role("20", 1, self.author_role.bits()),
                    role("30", 2, self.bot_role.bits()),
                    role("40", 3, MANAGER.bits()),
                ]);
                guild["owner_id"] = json!(self.owner);
                (200, guild)
            }
            ("GET", "/guilds/42/members/101") => (200, fake::member("101", "30")),
            ("GET", "/guilds/42/members/300") => {
                let mut member = fake::member("300", "20");
                member["roles"] = self.author_roles.clone();
                (200, member)
            }
            // Quien da las órdenes.
            ("GET", "/guilds/42/members/104") => (200, fake::member("104", "40")),
            // Otra persona, sin roles.
            ("GET", "/guilds/42/members/301") => {
                let mut member = fake::member("301", "20");
                member["roles"] = json!([]);
                (200, member)
            }
            _ => (404, json!({"code": 10007, "message": "error"})),
        }
    }

    async fn start(self) -> Discord {
        online(move |method: &str, path: &str| self.answer(method, path)).await
    }
}

async fn online(respond: impl fake::Respond) -> Discord {
    let discord = Discord::start(respond).await;
    discord.http.set_application_id(101.into());
    discord
}

/// Plazo corto para vencer sin demorar la suite.
pub const SHORT: Duration = Duration::from_millis(50);
/// Plazo que nunca debería vencer. Delata si se usó el equivocado.
const LONG: Duration = Duration::from_secs(3600);
/// Solo se agota si una consulta colgada no tiene su propio plazo.
pub const PATIENCE: Duration = Duration::from_secs(10);

/// No contesta los pedidos que empiezan así hasta que se suelta el canal. Necesita un entorno
/// de varios hilos.
pub fn stuck(
    method: &'static str,
    path: &'static str,
    respond: impl fake::Respond,
) -> (impl fake::Respond, std::sync::mpsc::Sender<()>) {
    let (release, held) = std::sync::mpsc::channel();
    let held = Mutex::new(held);
    let respond = move |requested: &str, target: &str| {
        if requested == method && target.starts_with(path) {
            let _ = tokio::task::block_in_place(|| held.lock().unwrap().recv());
        }
        respond(requested, target)
    };
    (respond, release)
}

fn store(moderation: bool) -> Store {
    let mut settings = Settings::default();
    settings.modules.set(Module::Moderation, moderation);
    Store::fixed(settings)
}

/// Antispam con un reloj que solo avanza a pedido, en milisegundos.
pub fn timed() -> (AntiSpam, Arc<AtomicU64>) {
    let time = Arc::new(AtomicU64::new(0));
    let clock = time.clone();
    let read = move || Duration::from_millis(clock.load(Ordering::SeqCst));
    (AntiSpam::with_clock(Box::new(read)), time)
}

fn order(id: u64, action: &str, options: Value) -> CommandInteraction {
    let options = json!([{"type": 1, "name": action, "options": options}]);
    let mut command = fake::command("antispam", options, json!({}));
    command.id = id.into();
    command
}

fn confirm(id: u64, value: bool) -> CommandInteraction {
    let option = json!([{"type": 5, "name": "confirmar", "value": value}]);
    order(id, "proteger", option)
}

async fn ask(antispam: &AntiSpam, http: &Http, command: &CommandInteraction) -> String {
    let result = antispam.run(http, command, GUILD, &store(true)).await;
    result.unwrap()
}

/// Canal protegido sin pasar por los comandos.
fn protected() -> AntiSpam {
    let (antispam, _) = timed();
    arm(&antispam);
    antispam
}

pub fn arm(antispam: &AntiSpam) {
    let (mut state, now) = antispam.lock();
    state.observe(CHANNEL, 1, now).unwrap();
    state.protect(CHANNEL, 2, now).unwrap();
}

fn message(id: u64) -> Value {
    let mut message = fake::message();
    message["id"] = json!(id.to_string());
    message["guild_id"] = json!("42");
    message["author"] = json!({"id": AUTHOR.to_string(), "username": "sample"});
    message
}

fn from(author: &str, id: u64) -> Value {
    let mut message = message(id);
    message["author"]["id"] = json!(author);
    message
}

pub async fn deliver(antispam: &AntiSpam, http: &Http, message: Value) {
    let message = serde_json::from_value(message).unwrap();
    antispam.receive(http, &message, GUILD, &store(true)).await;
}

/// Indica si una limpieza ya olvidó a quien envió los mensajes de `fill`. Uno repetido sigue
/// sin contarse.
pub async fn is_clean(antispam: &AntiSpam, http: &Http) -> bool {
    let before = counts(antispam).messages;
    deliver(antispam, http, message(START)).await;
    assert_eq!(counts(antispam).messages, before);
    antispam.lock().0.people(CHANNEL) == 0
}

/// Los mensajes que todavía se admiten. No consultan a Discord.
pub async fn fill(antispam: &AntiSpam, http: &Http) {
    for step in 0..ALLOWED as u64 {
        deliver(antispam, http, message(START + step)).await;
    }
}

fn counts(antispam: &AntiSpam) -> Counts {
    let (state, now) = antispam.lock();
    state.report(CHANNEL, now).unwrap().counts
}

#[tokio::test]
async fn only_the_new_message_over_the_limit_is_deleted() {
    let discord = World::default().start().await;
    let antispam = protected();
    fill(&antispam, &discord.http).await;
    assert!(discord.changes().is_empty());
    let excess = START + 8;
    for _ in 0..2 {
        deliver(&antispam, &discord.http, message(excess)).await;
    }
    let changes = discord.changes();
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert!(
        changes[0].starts_with(&format!("{DELETE}{excess} ")),
        "{changes:?}"
    );
    // El motivo de auditoría no nombra a nadie.
    assert!(!changes[0].contains("300"), "{changes:?}");
    let counts = counts(&antispam);
    assert_eq!((counts.messages, counts.excess), (9, 1));
    assert_eq!((counts.deleted, counts.kept), (1, 0));
}

#[tokio::test]
async fn anything_that_is_not_a_common_message_is_ignored() {
    let discord = World::default().start().await;
    let antispam = protected();
    fill(&antispam, &discord.http).await;
    let changed = |key: &str, value: Value| {
        let mut message = message(START + 20);
        message[key] = value;
        message
    };
    for ignored in [
        changed("guild_id", json!("43")),
        changed("guild_id", Value::Null),
        changed("webhook_id", json!("9")),
        changed("type", json!(7)),
        changed(
            "author",
            json!({"id": "300", "username": "sample", "bot": true}),
        ),
        changed(
            "author",
            json!({"id": "300", "username": "sample", "system": true}),
        ),
        changed("channel_id", json!("103")),
    ] {
        deliver(&antispam, &discord.http, ignored).await;
    }
    assert!(discord.changes().is_empty());
    assert_eq!(counts(&antispam).messages, 8);
    // Una respuesta a otro mensaje sí cuenta.
    deliver(&antispam, &discord.http, changed("type", json!(19))).await;
    assert_eq!(discord.changes().len(), 1);
}

#[tokio::test]
async fn staff_and_any_doubt_keep_the_message() {
    let staff = |permission| World {
        author_role: permission,
        ..World::default()
    };
    let overwrite = |id: &str, kind: u8, allow: Permissions, deny: Permissions| json!([{"id": id, "type": kind, "allow": allow.bits().to_string(), "deny": deny.bits().to_string()}]);
    let none = Permissions::empty();
    let manage = Permissions::MANAGE_MESSAGES;
    let mut cases = vec![
        World {
            owner: "300",
            ..World::default()
        },
        // Un permiso que solo rige en este canal, y uno que el canal niega.
        World {
            overwrites: overwrite("300", 1, manage, none),
            ..World::default()
        },
        World {
            author_role: manage,
            overwrites: overwrite("20", 0, none, manage),
            ..World::default()
        },
        // Un rol que el servidor no informó.
        World {
            author_roles: json!(["20", "99"]),
            ..World::default()
        },
        World {
            bot_role: Permissions::VIEW_CHANNEL,
            ..World::default()
        },
        World {
            bot_role: manage,
            ..World::default()
        },
        World {
            overwrites: overwrite("101", 1, none, manage),
            ..World::default()
        },
        World {
            kind: 11,
            ..World::default()
        },
        World {
            guild: "43",
            ..World::default()
        },
    ];
    cases.extend(STAFF.iter().map(staff));
    for broken in [
        "/channels/102",
        "/guilds/42",
        "/guilds/42/members/300",
        "/guilds/42/members/101",
    ] {
        cases.push(World {
            broken,
            ..World::default()
        });
    }
    for (index, world) in cases.into_iter().enumerate() {
        let discord = world.start().await;
        let antispam = protected();
        fill(&antispam, &discord.http).await;
        deliver(&antispam, &discord.http, message(START + 8)).await;
        assert!(discord.changes().is_empty(), "{index}");
        let counts = counts(&antispam);
        assert_eq!((counts.deleted, counts.kept), (0, 1), "{index}");
    }
}

#[tokio::test]
async fn without_the_identity_of_the_bot_nothing_is_deleted() {
    let world = World::default();
    let discord = Discord::start(move |method: &str, path: &str| world.answer(method, path)).await;
    let antispam = protected();
    fill(&antispam, &discord.http).await;
    deliver(&antispam, &discord.http, message(START + 8)).await;
    assert!(discord.changes().is_empty());
    assert_eq!(counts(&antispam).kept, 1);
}

#[tokio::test]
async fn a_deletion_that_discord_rejects_is_not_reported_as_done() {
    for deletion in [403, 404] {
        let world = World {
            deletion,
            ..World::default()
        };
        let discord = world.start().await;
        let antispam = protected();
        fill(&antispam, &discord.http).await;
        deliver(&antispam, &discord.http, message(START + 8)).await;
        assert_eq!(discord.changes().len(), 1);
        let counts = counts(&antispam);
        assert_eq!((counts.deleted, counts.kept), (0, 1));
    }
}

/// Cambia algo durante la última consulta, después de que el mensaje excedió el límite.
async fn changed_meanwhile(change: impl Fn(&AntiSpam, &AtomicU64, &AtomicBool)) {
    let (antispam, time) = timed();
    let antispam = Arc::new(antispam);
    arm(&antispam);
    let paused = Arc::new(AtomicBool::new(false));
    let (reached, arrivals) = std::sync::mpsc::channel();
    let (release, held) = std::sync::mpsc::channel::<()>();
    let held = Mutex::new(held);
    let world = World::default();
    let discord = online(move |method: &str, path: &str| {
        if path == "/guilds/42/members/101" {
            reached.send(()).unwrap();
            tokio::task::block_in_place(|| held.lock().unwrap().recv()).unwrap();
        }
        world.answer(method, path)
    })
    .await;
    fill(&antispam, &discord.http).await;
    let message: Message = serde_json::from_value(message(START + 8)).unwrap();
    let removal = async {
        let verdict = {
            let (mut state, now) = antispam.lock();
            let sequence = message.id.get();
            let sent = sent_at(sequence);
            state.receive(
                CHANNEL,
                message.author.id,
                Arrival { sequence, sent },
                Limit::default(),
                now,
            )
        };
        let Verdict::Remove(ticket) = verdict else {
            panic!("Se esperaba un exceso");
        };
        let active = || !paused.load(Ordering::SeqCst);
        antispam
            .remove(
                &discord.http,
                &message,
                (GUILD, &Policy::default()),
                &ticket,
                active,
            )
            .await
    };
    let interference = async {
        while arrivals.try_recv().is_err() {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        change(&antispam, &time, &paused);
        release.send(()).unwrap();
    };
    let (deleted, ()) = tokio::join!(removal, interference);
    assert!(!deleted);
    assert!(discord.changes().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn a_change_during_the_checks_prevents_the_deletion() {
    changed_meanwhile(|_, _, paused| paused.store(true, Ordering::SeqCst)).await;
    let end = PROTECTION.as_millis() as u64;
    changed_meanwhile(|_, time, _| time.store(end, Ordering::SeqCst)).await;
    changed_meanwhile(|antispam, _, _| {
        let (mut state, now) = antispam.lock();
        assert_eq!(state.disable(CHANNEL, START + 50, now), Ok(true));
    })
    .await;
    changed_meanwhile(|antispam, _, _| {
        let (mut state, now) = antispam.lock();
        state.observe(CHANNEL, START + 50, now).unwrap();
    })
    .await;
}

#[tokio::test]
async fn a_pause_stops_the_measurement() {
    let discord = World::default().start().await;
    let antispam = protected();
    for step in 0..20 {
        let message = serde_json::from_value(message(START + step)).unwrap();
        let paused = store(false);
        antispam
            .receive(&discord.http, &message, GUILD, &paused)
            .await;
    }
    assert!(discord.changes().is_empty());
    assert_eq!(counts(&antispam), Counts::default());
}

#[tokio::test]
async fn simultaneous_checks_are_limited_without_waiting() {
    let discord = World::default().start().await;
    let antispam = protected();
    fill(&antispam, &discord.http).await;
    let busy = antispam
        .checks
        .try_acquire_many(MAX_CONCURRENT as u32)
        .unwrap();
    deliver(&antispam, &discord.http, message(START + 8)).await;
    assert!(discord.changes().is_empty());
    assert_eq!(counts(&antispam).kept, 1);
    drop(busy);
    deliver(&antispam, &discord.http, message(START + 9)).await;
    assert_eq!(discord.changes().len(), 1);
    assert_eq!(antispam.checks.available_permits(), MAX_CONCURRENT);
}

#[tokio::test]
async fn protection_needs_observation_and_confirmation_and_expires() {
    let discord = World::default().start().await;
    let (antispam, time) = timed();
    let http = &discord.http;
    let text = ask(&antispam, http, &order(1, "estado", json!([]))).await;
    assert!(text.contains("inactivo"), "{text}");
    let text = ask(&antispam, http, &confirm(2, true)).await;
    assert_eq!(text, NOT_OBSERVED);
    let text = ask(&antispam, http, &order(3, "observar", json!([]))).await;
    assert!(text.starts_with("Observación activada"), "{text}");
    let text = ask(&antispam, http, &confirm(4, false)).await;
    assert!(text.contains("No hice ningún cambio"), "{text}");
    let text = ask(&antispam, http, &order(5, "estado", json!([]))).await;
    assert!(text.contains("observación, sin borrar"), "{text}");
    let text = ask(&antispam, http, &confirm(6, true)).await;
    assert!(text.contains("por 15 minutos"), "{text}");
    assert_eq!(ask(&antispam, http, &confirm(6, true)).await, STALE);
    let text = ask(&antispam, http, &order(7, "estado", json!([]))).await;
    assert!(text.contains("vuelve a observación en 15 min"), "{text}");
    time.store(PROTECTION.as_millis() as u64, Ordering::SeqCst);
    let text = ask(&antispam, http, &order(8, "estado", json!([]))).await;
    assert!(text.contains("observación, sin borrar"), "{text}");
    let off = order(9, "desactivar", json!([]));
    assert!(ask(&antispam, http, &off).await.contains("desactivado"));
    assert_eq!(ask(&antispam, http, &off).await, STALE);
    // Los pedidos anteriores repetidos no reactivan nada.
    let observe = order(3, "observar", json!([]));
    assert_eq!(ask(&antispam, http, &observe).await, STALE);
    assert_eq!(ask(&antispam, http, &confirm(6, true)).await, NOT_OBSERVED);
    let again = order(10, "desactivar", json!([]));
    assert!(ask(&antispam, http, &again).await.contains("ya estaba"));
    // Ningún comando modifica algo en Discord.
    assert!(discord.changes().is_empty());
}

#[tokio::test]
async fn the_status_only_describes_the_channel() {
    let discord = World::default().start().await;
    let antispam = protected();
    fill(&antispam, &discord.http).await;
    deliver(&antispam, &discord.http, message(START + 8)).await;
    let status = order(START + 9, "estado", json!([]));
    let text = ask(&antispam, &discord.http, &status).await;
    for line in [
        "medidos · 9",
        "Excesos · 1",
        "Borrados · 1",
        "protección · 0",
    ] {
        assert!(text.contains(line), "{text}");
    }
    assert!(!text.contains("<@") && !text.contains("300"), "{text}");
    let mut other = status;
    other.channel_id = ChannelId::new(103);
    let text = ask(&antispam, &discord.http, &other).await;
    assert!(text.contains("inactivo"), "{text}");
}

#[tokio::test]
async fn commands_check_the_channel_the_bot_and_the_pause() {
    let bot = |bot_role| World {
        bot_role,
        ..World::default()
    };
    let thread = World {
        kind: 11,
        ..World::default()
    };
    let foreign = World {
        guild: "43",
        ..World::default()
    };
    for (world, observes, reason) in [
        (thread, false, "Los hilos no están incluidos"),
        (foreign, false, "Los hilos no están incluidos"),
        (bot(Permissions::MANAGE_MESSAGES), false, "**Ver canal**"),
        (
            bot(Permissions::VIEW_CHANNEL),
            true,
            "**Gestionar mensajes**",
        ),
    ] {
        let discord = world.start().await;
        let (antispam, _) = timed();
        let text = ask(&antispam, &discord.http, &order(3, "observar", json!([]))).await;
        assert_eq!(text.starts_with("Observación activada"), observes, "{text}");
        assert_eq!(antispam.lock().0.watches(CHANNEL), observes);
        if !observes {
            assert!(text.contains(reason), "{text}");
            continue;
        }
        let text = ask(&antispam, &discord.http, &confirm(4, true)).await;
        assert!(text.contains(reason), "{text}");
        let text = ask(&antispam, &discord.http, &order(5, "estado", json!([]))).await;
        assert!(text.contains("observación, sin borrar"), "{text}");
    }

    let discord = World::default().start().await;
    let (antispam, _) = timed();
    let observe = order(3, "observar", json!([]));
    let paused = store(false);
    let answer = antispam.run(&discord.http, &observe, GUILD, &paused).await;
    assert_eq!(answer.unwrap(), PAUSED);
    assert!(!antispam.lock().0.watches(CHANNEL));

    let broken = World {
        broken: "/guilds/42/members/101",
        ..World::default()
    };
    let discord = broken.start().await;
    let open = store(true);
    let answer = antispam.run(&discord.http, &observe, GUILD, &open).await;
    assert!(answer.is_err());
    assert!(!antispam.lock().0.watches(CHANNEL));
}

#[tokio::test]
async fn unexpected_data_has_no_effect() {
    let discord = World::default().start().await;
    let antispam = protected();
    let yes = json!({"type": 5, "name": "confirmar", "value": true});
    let mut empty = order(START, "estado", json!([]));
    empty.data.options.clear();
    let mut twice = order(START, "desactivar", json!([]));
    twice.data.options.push(twice.data.options[0].clone());
    for command in [
        empty,
        twice,
        order(START, "otra", json!([])),
        order(START, "desactivar", json!([yes])),
        order(START, "proteger", json!([])),
        order(START, "proteger", json!([yes, yes])),
        order(
            START,
            "proteger",
            json!([{"type": 3, "name": "confirmar", "value": "true"}]),
        ),
        order(
            START,
            "proteger",
            json!([{"type": 5, "name": "otra", "value": true}]),
        ),
    ] {
        assert_eq!(ask(&antispam, &discord.http, &command).await, INVALID);
    }
    assert!(antispam.lock().0.watches(CHANNEL));
}

#[test]
fn the_menu_matches_what_is_accepted() {
    let menu = json!(options());
    let (first, rest) = menu.as_array().unwrap().split_at(4);
    let rest: Vec<_> = rest.iter().map(|action| &action["name"]).collect();
    assert_eq!(rest, manage::ACTIONS);
    let names: Vec<_> = first
        .iter()
        .map(|action| action["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["observar", "estado", "proteger", "desactivar"]);
    for name in names {
        let options = match name {
            "proteger" => json!([{"type": 5, "name": "confirmar", "value": true}]),
            _ => json!([]),
        };
        assert!(parse(&order(3, name, options)).is_some(), "{name}");
    }
    let confirmation = &menu[2]["options"][0];
    assert_eq!(confirmation["name"], "confirmar");
    assert_eq!(confirmation["required"], true);
}

#[tokio::test]
async fn departures_and_cleanup_forget_identities() {
    let discord = World::default().start().await;
    let antispam = protected();
    fill(&antispam, &discord.http).await;
    antispam.depart(UserId::new(AUTHOR));
    // Sin los mensajes anteriores ya no hay exceso.
    deliver(&antispam, &discord.http, message(START + 8)).await;
    assert_eq!(counts(&antispam).excess, 0);
    assert!(discord.changes().is_empty());

    let (antispam, time) = timed();
    arm(&antispam);
    fill(&antispam, &discord.http).await;
    time.store(9_999, Ordering::SeqCst);
    antispam.cleanup();
    assert!(!is_clean(&antispam, &discord.http).await);
    time.store(20_000, Ordering::SeqCst);
    antispam.cleanup();
    assert!(is_clean(&antispam, &discord.http).await);
}

/// Atiende `slow` y, mientras consulta a Discord, `quick`. Devuelve la respuesta a `slow`.
async fn overtaken(
    antispam: &AntiSpam,
    slow: &CommandInteraction,
    quick: &CommandInteraction,
) -> String {
    let (reached, arrivals) = std::sync::mpsc::channel();
    let (release, held) = std::sync::mpsc::channel::<()>();
    let held = Mutex::new(held);
    let world = World::default();
    let discord = online(move |method: &str, path: &str| {
        if path == "/guilds/42/members/101" {
            reached.send(()).unwrap();
            tokio::task::block_in_place(|| held.lock().unwrap().recv()).unwrap();
        }
        world.answer(method, path)
    })
    .await;
    let interference = async {
        while arrivals.try_recv().is_err() {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        ask(antispam, &discord.http, quick).await;
        release.send(()).unwrap();
    };
    let (answer, ()) = tokio::join!(ask(antispam, &discord.http, slow), interference);
    answer
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn a_deactivation_wins_over_requests_still_being_checked() {
    // Observar un canal que todavía no se medía.
    let (antispam, _) = timed();
    let off = order(5, "desactivar", json!([]));
    let observe = order(4, "observar", json!([]));
    assert_eq!(overtaken(&antispam, &observe, &off).await, STALE);
    assert!(!antispam.lock().0.watches(CHANNEL));

    let antispam = protected();
    let answer = overtaken(&antispam, &confirm(4, true), &off).await;
    assert_eq!(answer, NOT_OBSERVED);
    assert!(!antispam.lock().0.watches(CHANNEL));
}

#[tokio::test]
async fn messages_delivered_out_of_order_are_kept() {
    let discord = World::default().start().await;
    let antispam = protected();
    for step in 1..=8 {
        deliver(&antispam, &discord.http, message(START + step)).await;
    }
    deliver(&antispam, &discord.http, message(START)).await;
    assert!(discord.changes().is_empty());
    assert_eq!(counts(&antispam).excess, 0);
    deliver(&antispam, &discord.http, message(START + 9)).await;
    assert_eq!(discord.changes().len(), 1);
}

/// Una persona exenta excede el límite `excess` veces.
async fn exempt_burst(antispam: &AntiSpam, http: &Http, excess: u64) {
    for step in 0..ALLOWED as u64 + excess {
        deliver(antispam, http, message(START + step)).await;
    }
}

#[tokio::test]
async fn an_exempt_burst_does_not_use_up_the_deletions() {
    let world = World {
        author_role: Permissions::MANAGE_MESSAGES,
        ..World::default()
    };
    let discord = world.start().await;
    let antispam = protected();
    exempt_burst(&antispam, &discord.http, 20).await;
    assert!(discord.changes().is_empty());
    for step in 0..9 {
        deliver(&antispam, &discord.http, from("301", START + 100 + step)).await;
    }
    let changes = discord.changes();
    assert_eq!(changes.len(), 1, "{changes:?}");
    let ninth = format!("{DELETE}{} ", START + 108);
    assert!(changes[0].starts_with(&ninth), "{changes:?}");
    let counts = counts(&antispam);
    assert_eq!((counts.deleted, counts.kept), (1, 20));
}

/// Reservas que todavía admite el canal: consultas e intentos de borrado.
fn available(antispam: &AntiSpam) -> (usize, usize) {
    let (mut state, now) = antispam.lock();
    let sequence = START + 1_000_000;
    let sent = sent_at(sequence);
    let mut ticket = None;
    for step in 0..9 {
        let sequence = sequence + step;
        let arrival = Arrival { sequence, sent };
        if let Verdict::Remove(found) =
            state.receive(CHANNEL, UserId::new(999), arrival, Limit::default(), now)
        {
            ticket = Some(found);
        }
    }
    let ticket = ticket.unwrap();
    let checks = (0..100).filter(|_| state.reserve_check(&ticket, now));
    let checks = checks.count();
    let deletions = (0..100).filter(|_| state.reserve_deletion(&ticket, now));
    (checks, deletions.count())
}

#[tokio::test]
async fn only_what_was_really_requested_uses_a_limit() {
    let failing = World {
        broken: "/guilds/42/members/300",
        ..World::default()
    };
    let rejected = World {
        deletion: 403,
        ..World::default()
    };
    for (world, busy, expected) in [
        // Un error de permisos gasta una consulta. Un rechazo de Discord, también el intento.
        (failing, false, (MAX_CHECKS - 1, MAX_ATTEMPTS)),
        (rejected, false, (MAX_CHECKS - 1, MAX_ATTEMPTS - 1)),
        // Sin plaza no se consultó nada.
        (World::default(), true, (MAX_CHECKS, MAX_ATTEMPTS)),
    ] {
        let discord = world.start().await;
        let antispam = protected();
        fill(&antispam, &discord.http).await;
        let slots = if busy { MAX_CONCURRENT as u32 } else { 0 };
        let slots = antispam.checks.try_acquire_many(slots).unwrap();
        deliver(&antispam, &discord.http, message(START + 8)).await;
        drop(slots);
        assert_eq!(counts(&antispam).kept, 1);
        assert_eq!(available(&antispam), expected);
    }
}

#[tokio::test]
async fn permission_checks_are_limited_per_minute() {
    let requests = Arc::new(AtomicU64::new(0));
    let world = World {
        author_role: Permissions::MANAGE_MESSAGES,
        ..World::default()
    };
    let seen = requests.clone();
    let discord = online(move |method: &str, path: &str| {
        if path == "/channels/102" {
            seen.fetch_add(1, Ordering::SeqCst);
        }
        world.answer(method, path)
    })
    .await;
    let antispam = protected();
    exempt_burst(&antispam, &discord.http, 60).await;
    assert_eq!(requests.load(Ordering::SeqCst), MAX_CHECKS as u64);
    assert_eq!(counts(&antispam).kept, 60);
    assert!(discord.changes().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn simultaneous_checks_share_the_last_deletion() {
    let discord = World::default().start().await;
    let antispam = protected();
    fill(&antispam, &discord.http).await;
    {
        let (mut state, now) = antispam.lock();
        let sequence = START + 8;
        let sent = sent_at(sequence);
        let arrival = Arrival { sequence, sent };
        let Verdict::Remove(ticket) =
            state.receive(CHANNEL, UserId::new(AUTHOR), arrival, Limit::default(), now)
        else {
            panic!("Se esperaba un exceso");
        };
        for _ in 1..MAX_ATTEMPTS {
            assert!(state.reserve_deletion(&ticket, now));
        }
    }
    let send = |step| deliver(&antispam, &discord.http, message(START + step));
    // Las cuatro empiezan a consultar antes de que alguna pueda borrar.
    tokio::join!(send(9), send(10), send(11), send(12));
    let changes = discord.changes();
    assert_eq!(changes.len(), 1, "{changes:?}");
    let counts = counts(&antispam);
    assert_eq!((counts.deleted, counts.kept), (1, 3));
    let (state, _) = antispam.lock();
    assert_eq!(state.people(CHANNEL), 1);
}

#[tokio::test]
async fn a_departure_does_not_hide_messages_from_others() {
    let discord = World::default().start().await;
    let antispam = protected();
    deliver(&antispam, &discord.http, message(START + 100)).await;
    antispam.depart(UserId::new(AUTHOR));
    for step in 0..9 {
        deliver(&antispam, &discord.http, from("301", START + step)).await;
    }
    assert_eq!(discord.changes().len(), 1);
    deliver(&antispam, &discord.http, message(START + 100)).await;
    assert_eq!(counts(&antispam).messages, 10);
}

#[test]
fn network_limits_are_the_announced_ones() {
    let antispam = AntiSpam::default();
    assert_eq!(antispam.check_timeout, Duration::from_secs(5));
    assert_eq!(antispam.delete_timeout, Duration::from_secs(2));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn a_request_without_an_answer_keeps_the_message_and_frees_its_place() {
    for (method, path, check, delete, attempts) in [
        // Colgada en los permisos, no llega a pedir el borrado.
        ("GET", "/channels/102", SHORT, LONG, 0),
        ("DELETE", "/channels/102/messages/", LONG, SHORT, 1),
    ] {
        let world = World::default();
        let answer = move |method: &str, path: &str| world.answer(method, path);
        let (respond, release) = stuck(method, path, answer);
        let discord = online(respond).await;
        let mut antispam = protected();
        (antispam.check_timeout, antispam.delete_timeout) = (check, delete);
        fill(&antispam, &discord.http).await;
        let delivery = deliver(&antispam, &discord.http, message(START + 8));
        let ended = tokio::time::timeout(PATIENCE, delivery).await;
        assert!(ended.is_ok(), "{method} no tiene plazo");
        assert_eq!(antispam.checks.available_permits(), MAX_CONCURRENT);
        // Sin una confirmación no se informa como borrado.
        let counted = counts(&antispam);
        assert_eq!((counted.deleted, counted.kept), (0, 1), "{method}");
        assert!(discord.changes().is_empty(), "{method}");
        drop(release);

        // Con Discord disponible, el siguiente exceso se borra.
        (antispam.check_timeout, antispam.delete_timeout) = (LONG, LONG);
        let discord = World::default().start().await;
        deliver(&antispam, &discord.http, message(START + 9)).await;
        assert_eq!(discord.changes().len(), 1, "{method}");
        let left = (MAX_CHECKS - 2, MAX_ATTEMPTS - 1 - attempts);
        assert_eq!(available(&antispam), left, "{method}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn a_command_without_an_answer_from_discord_changes_nothing() {
    let world = World::default();
    let answer = move |method: &str, path: &str| world.answer(method, path);
    let (respond, release) = stuck("GET", "/channels/102", answer);
    let discord = online(respond).await;
    let (mut antispam, _) = timed();
    (antispam.check_timeout, antispam.delete_timeout) = (SHORT, LONG);
    let open = store(true);
    for (command, before) in [
        (order(3, "observar", json!([])), None),
        (confirm(4, true), Some(Mode::Observing)),
    ] {
        if before.is_some() {
            let (mut state, now) = antispam.lock();
            state.observe(CHANNEL, 1, now).unwrap();
        }
        let request = antispam.run(&discord.http, &command, GUILD, &open);
        let ended = tokio::time::timeout(PATIENCE, request).await;
        let error = ended.expect("La consulta no tiene plazo").unwrap_err();
        assert!(error.to_string().contains("plazo"), "{error}");
        let (state, now) = antispam.lock();
        assert_eq!(state.report(CHANNEL, now).map(|r| r.mode), before);
    }
    drop(release);
}

/// Ajustes que se pueden guardar.
fn saving(name: &str) -> (fake::TestDir, Store) {
    let dir = fake::TestDir::new(name);
    let store = Store::at(Some(&dir), GUILD).unwrap();
    (dir, store)
}

fn number(name: &str, value: u64) -> Value {
    json!({"type": 4, "name": name, "value": value})
}

fn pace(messages: u64, seconds: u64) -> Value {
    json!([number("mensajes", messages), number("segundos", seconds)])
}

fn exclusion(action: &str, role: Option<&str>, channel: Option<&str>) -> Value {
    let mut options = vec![json!({"type": 3, "name": "accion", "value": action})];
    options.extend(role.map(|id| json!({"type": 8, "name": "rol", "value": id})));
    options.extend(channel.map(|id| json!({"type": 7, "name": "canal", "value": id})));
    json!(options)
}

/// Orden con un rol y un canal que Discord informó.
fn managed(id: u64, action: &str, options: Value) -> CommandInteraction {
    let options = json!([{"type": 1, "name": action, "options": options}]);
    let resolved = json!({
        "roles": {"20": role("20", 1, 0), "42": role("42", 0, 0)},
        "channels": {"102": {"id": "102", "type": 0, "name": "canal", "permissions": "0"}}
    });
    let mut command = fake::command("antispam", options, resolved);
    command.id = id.into();
    command
}

async fn manage(
    antispam: &AntiSpam,
    http: &Http,
    store: &Store,
    (id, action, options): (u64, &str, Value),
) -> String {
    let command = managed(id, action, options);
    let result = antispam.run(http, &command, GUILD, store).await;
    result.unwrap_or_else(crate::gateway::explain)
}

async fn arrive(antispam: &AntiSpam, http: &Http, store: &Store, message: Value) {
    let message = serde_json::from_value(message).unwrap();
    antispam.receive(http, &message, GUILD, store).await;
}

#[tokio::test]
async fn an_exempt_role_keeps_its_ninth_message_and_others_lose_only_the_excess() {
    let discord = World::default().start().await;
    let (_dir, store) = saving("r7");
    let (antispam, _) = timed();
    let options = exclusion("agregar", Some("20"), None);
    let text = manage(&antispam, &discord.http, &store, (3, "excluir", options)).await;
    assert!(text.contains("<@&20>"), "{text}");
    {
        let (mut state, now) = antispam.lock();
        state.observe(CHANNEL, 4, now).unwrap();
        state.protect(CHANNEL, 5, now).unwrap();
    }
    for step in 0..9 {
        arrive(&antispam, &discord.http, &store, message(START + step)).await;
    }
    // Con los roles en el mensaje, ni siquiera gasta una consulta.
    let mut known = message(START + 9);
    known["member"] = json!({"roles": ["20"], "deaf": false, "mute": false});
    arrive(&antispam, &discord.http, &store, known).await;
    assert!(discord.changes().is_empty());
    for step in 100..109 {
        arrive(&antispam, &discord.http, &store, from("301", START + step)).await;
    }
    let changes = discord.changes();
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert!(changes[0].starts_with(&format!("{DELETE}{} ", START + 108)));
    let counts = counts(&antispam);
    assert_eq!((counts.deleted, counts.kept), (1, 2));
    assert_eq!(available(&antispam), (MAX_CHECKS - 2, MAX_ATTEMPTS - 1));
}

#[tokio::test]
async fn a_new_limit_applies_after_observing_and_survives_a_restart() {
    let discord = World::default().start().await;
    let (dir, store) = saving("limite");
    let antispam = protected();
    fill(&antispam, &discord.http).await;
    deliver(&antispam, &discord.http, message(START + 8)).await;
    assert_eq!(discord.changes().len(), 1);
    let id = START + 20;
    let order = (id, "configurar", pace(3, 30));
    let text = manage(&antispam, &discord.http, &store, order).await;
    assert!(
        text.contains("más de 3 mensajes") && text.contains("observación"),
        "{text}"
    );
    assert_eq!(counts(&antispam), Counts::default());
    for step in 30..34 {
        arrive(&antispam, &discord.http, &store, message(START + step)).await;
    }
    // Solo observa. La protección anterior terminó.
    assert_eq!(counts(&antispam).excess, 1);
    assert!(discord.changes().is_empty());
    // Una orden repetida o anterior no cambia nada.
    for (id, options) in [(id, pace(4, 30)), (START, pace(4, 30))] {
        let text = manage(
            &antispam,
            &discord.http,
            &store,
            (id, "configurar", options),
        )
        .await;
        assert_eq!(text, STALE);
    }
    let reopened = Store::at(Some(&dir), GUILD).unwrap();
    assert_eq!(reopened.policy().limit(CHANNEL), Limit::new(3, 30).unwrap());
    // La vigilancia no se guarda.
    let (fresh, _) = timed();
    let text = manage(&fresh, &discord.http, &reopened, (id, "estado", json!([]))).await;
    assert!(
        text.contains("inactivo") && text.contains("más de 3 mensajes"),
        "{text}"
    );

    let reset = (START + 40, "restablecer", json!([]));
    let text = manage(&antispam, &discord.http, &store, reset).await;
    assert!(text.contains("más de 8 mensajes"), "{text}");
    assert_eq!(*store.policy(), Policy::default());
    antispam
        .lock()
        .0
        .protect(CHANNEL, START + 41, Duration::ZERO)
        .unwrap();
    // Los cupos anteriores siguen contando.
    assert_eq!(available(&antispam), (MAX_CHECKS - 1, MAX_ATTEMPTS - 1));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn a_policy_change_during_the_checks_keeps_the_message() {
    let (dir, store) = saving("cambio");
    let (reached, arrivals) = std::sync::mpsc::channel();
    let (release, held) = std::sync::mpsc::channel::<()>();
    let held = Mutex::new(held);
    let world = World::default();
    let discord = online(move |method: &str, path: &str| {
        if path == "/guilds/42/members/300" {
            reached.send(()).unwrap();
            tokio::task::block_in_place(|| held.lock().unwrap().recv()).unwrap();
        }
        world.answer(method, path)
    })
    .await;
    let antispam = protected();
    for step in 0..8 {
        arrive(&antispam, &discord.http, &store, message(START + step)).await;
    }
    let change = async {
        while arrivals.try_recv().is_err() {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        let policy = Policy {
            channels: vec![ChannelId::new(999)],
            ..Policy::default()
        };
        let changed = store.change(|settings| settings.antispam = policy.into());
        changed.await.unwrap();
        release.send(()).unwrap();
    };
    tokio::join!(
        arrive(&antispam, &discord.http, &store, message(START + 8)),
        change
    );
    assert!(discord.changes().is_empty());
    assert_eq!(counts(&antispam).kept, 1);
    assert_eq!(available(&antispam), (MAX_CHECKS - 1, MAX_ATTEMPTS));
    drop(dir);
}

#[tokio::test]
async fn an_excluded_channel_is_not_measured_or_protected() {
    let discord = World::default().start().await;
    let (_dir, store) = saving("canal");
    let antispam = protected();
    let options = exclusion("agregar", None, Some("102"));
    let text = manage(&antispam, &discord.http, &store, (3, "excluir", options)).await;
    assert!(text.contains("Dejé de medir <#102>"), "{text}");
    assert!(!antispam.lock().0.watches(CHANNEL));
    for (id, action, options) in [(4, "observar", json!([])), (5, "estado", json!([]))] {
        let text = manage(&antispam, &discord.http, &store, (id, action, options)).await;
        assert_eq!(text, SKIPPED);
    }
    let options = exclusion("quitar", None, Some("102"));
    let text = manage(&antispam, &discord.http, &store, (6, "excluir", options)).await;
    assert!(text.contains("volver a observar"), "{text}");
    let text = manage(&antispam, &discord.http, &store, (7, "observar", json!([]))).await;
    assert!(text.starts_with("Observación activada"), "{text}");
}

/// La exclusión se guarda y rige aunque otra orden posterior se haya adelantado. Al quitarla, nadie
/// confirmó volver a proteger.
#[tokio::test]
async fn an_overtaken_exclusion_still_ends_the_protection() {
    let discord = World::default().start().await;
    let (_dir, store) = saving("adelantada");
    let antispam = protected();
    for action in ["agregar", "quitar"] {
        // `protected` ya recibió las órdenes 1 y 2.
        let options = exclusion(action, None, Some("102"));
        manage(&antispam, &discord.http, &store, (1, "excluir", options)).await;
        assert!(!antispam.lock().0.watches(CHANNEL), "{action}");
    }
}

#[tokio::test]
async fn a_full_list_of_limits_does_not_interrupt_the_protection() {
    let discord = World::default().start().await;
    let (_dir, store) = saving("lleno");
    let limit = Limit::new(3, 30).unwrap();
    store
        .change(|settings| {
            let mut policy = Policy::clone(&settings.antispam);
            for id in 1..=50 {
                assert!(policy.set_limit(ChannelId::new(900 + id), limit));
            }
            settings.antispam = policy.into();
        })
        .await
        .unwrap();
    let antispam = protected();
    let text = manage(
        &antispam,
        &discord.http,
        &store,
        (3, "configurar", pace(3, 30)),
    )
    .await;
    assert!(text.contains("Ya hay 50 canales"), "{text}");
    let (state, now) = antispam.lock();
    assert_ne!(state.report(CHANNEL, now).unwrap().mode, Mode::Observing);
}

#[tokio::test]
async fn removing_an_exempt_role_returns_every_channel_to_observation() {
    let discord = World::default().start().await;
    let (_dir, store) = saving("rol");
    let antispam = protected();
    let everyone = exclusion("agregar", Some("42"), None);
    let text = manage(&antispam, &discord.http, &store, (3, "excluir", everyone)).await;
    assert!(text.contains("todas las personas"), "{text}");
    for (id, action, protects) in [(4, "agregar", true), (5, "quitar", false)] {
        let options = exclusion(action, Some("20"), None);
        manage(&antispam, &discord.http, &store, (id, "excluir", options)).await;
        let (state, now) = antispam.lock();
        let mode = state.report(CHANNEL, now).unwrap().mode;
        assert_eq!(mode != Mode::Observing, protects, "{action}");
    }
}

#[tokio::test]
async fn a_simulation_only_uses_dates_and_authors() {
    let world = World::default();
    let discord = online(move |method: &str, path: &str| {
        if !path.starts_with("/channels/102/messages?") {
            return world.answer(method, path);
        }
        let mut sent: Vec<_> = (0..5).map(|step| message(START + step)).collect();
        sent.push(from("301", START + 5));
        let mut bot = message(START + 6);
        bot["author"]["bot"] = json!(true);
        sent.push(bot);
        sent.reverse();
        (200, json!(sent))
    })
    .await;
    let (_dir, store) = saving("simular");
    let (antispam, _) = timed();
    let ask = async |options| {
        manage(
            &antispam,
            &discord.http,
            &store,
            (START + 90, "simular", options),
        )
        .await
    };
    let text = ask(json!([])).await;
    assert!(text.contains("Leer el historial"), "{text}");
    let world = World {
        bot_role: MANAGER,
        ..World::default()
    };
    let discord = online(move |method: &str, path: &str| {
        if !path.starts_with("/channels/102/messages?") {
            return world.answer(method, path);
        }
        let mut sent: Vec<_> = (0..5).map(|step| message(START + step)).collect();
        sent.push(from("301", START + 5));
        let mut bot = message(START + 6);
        bot["author"]["bot"] = json!(true);
        sent.push(bot);
        sent.reverse();
        (200, json!(sent))
    })
    .await;
    let ask = async |options| {
        manage(
            &antispam,
            &discord.http,
            &store,
            (START + 90, "simular", options),
        )
        .await
    };
    let text = ask(json!([])).await;
    assert!(text.contains("0 mensajes de 0 personas"), "{text}");
    let text = ask(json!([number("mensajes", 3)])).await;
    assert!(text.contains("Mensajes de personas · 6"), "{text}");
    assert!(text.contains("2 mensajes de 1 personas"), "{text}");
    assert!(!text.contains("300") && !text.contains("<@"), "{text}");
    assert_eq!(ask(json!([number("mensajes", 2)])).await, INVALID);
    assert!(discord.changes().is_empty());
    assert_eq!(*store.policy(), Policy::default());
}

#[tokio::test]
async fn the_summary_omits_channels_the_person_cannot_see() {
    let hidden = json!([{"id": "104", "type": 1, "allow": "0", "deny": "1024"}]);
    let channel = move |id: &str, rules: Value| {
        json!({"id": id, "type": 0, "name": "canal", "position": 0, "guild_id": "42",
            "permission_overwrites": rules})
    };
    let world = World::default();
    let discord = online(move |method: &str, path: &str| match path {
        "/guilds/42/channels" => {
            let all = [channel("102", json!([])), channel("103", hidden.clone())];
            (200, json!(all))
        }
        _ => world.answer(method, path),
    })
    .await;
    let antispam = protected();
    antispam
        .lock()
        .0
        .observe(ChannelId::new(103), 3, Duration::ZERO)
        .unwrap();
    let open = store(true);
    let text = manage(&antispam, &discord.http, &open, (4, "metricas", json!([]))).await;
    assert!(text.contains("<#102> · protege · 8/10 s"), "{text}");
    assert!(!text.contains("103"), "{text}");
}

#[tokio::test]
async fn management_checks_current_permissions_the_pause_and_the_disk() {
    let discord = World::default().start().await;
    let antispam = protected();
    let protects = || {
        let (state, now) = antispam.lock();
        state.report(CHANNEL, now).unwrap().mode != Mode::Observing
    };
    // Sin una carpeta de datos no hay dónde guardar.
    let text = manage(
        &antispam,
        &discord.http,
        &store(true),
        (3, "configurar", pace(5, 5)),
    )
    .await;
    assert_eq!(text, crate::settings::UNSAVED);
    let paused = store(false);
    for (action, options) in [
        ("configurar", pace(5, 5)),
        ("excluir", exclusion("agregar", Some("20"), None)),
        ("restablecer", json!([])),
    ] {
        let text = manage(&antispam, &discord.http, &paused, (3, action, options)).await;
        assert_eq!(text, PAUSED, "{action}");
    }
    let denied = World {
        overwrites: json!([{"id": "104", "type": 1, "allow": "0", "deny": "8192"}]),
        ..World::default()
    };
    let discord = denied.start().await;
    let (_dir, open) = saving("permisos");
    for (action, options) in [
        ("configurar", pace(5, 5)),
        ("excluir", exclusion("agregar", Some("20"), None)),
        ("simular", json!([])),
        ("restablecer", json!([])),
    ] {
        let text = manage(&antispam, &discord.http, &open, (3, action, options)).await;
        assert!(text.contains("En este canal necesitás"), "{text}");
    }
    assert!(protects());
    assert_eq!(*open.policy(), Policy::default());
}
