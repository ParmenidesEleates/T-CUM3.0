// SPDX-License-Identifier: AGPL-3.0-only
//! Las advertencias se prueban contra un Discord simulado y con un reloj controlado.
use std::{
    collections::HashSet,
    sync::{
        Arc,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
};

use super::*;
use crate::{
    antispam::tests::{PATIENCE, SHORT, stuck},
    fake::{self, Discord, Respond, TestDir, member, role},
    settings::Settings,
    translate::tests::GUILD,
};
use bot_application::warnings::{MAX_ACTIVE, MAX_PENDING, MAX_REMEMBERED, REPLAY_WINDOW};
use serde_json::{Value, json};
use serenity::all::Permissions;

const OWNER: &str = "1";
const BOT: &str = "101";
const MODERATOR: &str = "104";
const MEMBER: &str = "300";
const PEER: &str = "301";
const MISSING: &str = "302";
const OTHER_BOT: &str = "303";
const NEIGHBOR: &str = "304";

const TIMEOUT: u64 = Permissions::MODERATE_MEMBERS.bits();
const DAY: u64 = 24 * 60 * 60;

fn respond(method: &str, path: &str) -> (u16, Value) {
    let absent = json!({"code": 10007, "message": "x"});
    let answer = match (method, path) {
        ("GET", "/guilds/42") => {
            let roles = [role("42", 0, 0), role("10", 1, 0), role("20", 5, TIMEOUT)];
            fake::guild(&roles)
        }
        ("GET", "/guilds/42/members/104") => member(MODERATOR, "20"),
        ("GET", "/guilds/42/members/1") => member(OWNER, "42"),
        ("GET", "/guilds/42/members/300") => member(MEMBER, "10"),
        ("GET", "/guilds/42/members/301") => member(PEER, "20"),
        ("GET", "/guilds/42/members/304") => member(NEIGHBOR, "10"),
        _ => return (404, absent),
    };
    (200, answer)
}

/// Cambia una sola respuesta del servidor simulado.
fn except(path: &'static str, status: u16, answer: Value) -> impl Respond {
    move |method, requested| {
        if requested == path {
            (status, answer.clone())
        } else {
            respond(method, requested)
        }
    }
}

fn text(name: &str, value: &str) -> Value {
    json!({"name": name, "type": 3, "value": value})
}

fn person(id: &str) -> Value {
    json!({"name": "usuario", "type": 6, "value": id})
}

fn subcommand(name: &str, options: Value) -> Value {
    json!([{"name": name, "type": 1, "options": options}])
}

fn command(id: u64, options: Value) -> CommandInteraction {
    let people = [OWNER, BOT, MODERATOR, MEMBER, PEER, MISSING, NEIGHBOR];
    let mut users: serde_json::Map<String, Value> = people
        .iter()
        .map(|id| ((*id).to_owned(), json!({"id": id, "username": "sample"})))
        .collect();
    let bot = json!({"id": OTHER_BOT, "username": "sample", "bot": true});
    users.insert(OTHER_BOT.into(), bot);
    let mut command = fake::command("advertencias", options, json!({ "users": users }));
    command.id = InteractionId::new(id);
    command
}

fn add(id: u64, user: &str) -> CommandInteraction {
    let options = json!([person(user), text("motivo", "spam")]);
    command(id, subcommand("agregar", options))
}

fn view(user: &str) -> CommandInteraction {
    command(1, subcommand("ver", json!([person(user)])))
}

fn retire(user: &str, id: u64) -> CommandInteraction {
    let options = json!([person(user), text("id", &id.to_string())]);
    command(2, subcommand("retirar", options))
}

fn own(user: &str) -> CommandInteraction {
    let mut command = fake::command("mis-avisos", json!([]), json!({}));
    command.user.id = user.parse().unwrap();
    command
}

/// Un servidor simulado, su registro y un reloj que solo avanza cuando la prueba lo pide.
struct Scene {
    discord: Discord,
    warnings: Arc<Warnings>,
    store: Store,
    seconds: Arc<AtomicU64>,
}

pub fn controlled() -> (Arc<Warnings>, Arc<AtomicU64>) {
    let seconds = Arc::new(AtomicU64::new(0));
    let clock = seconds.clone();
    let clock = move || Duration::from_secs(clock.load(Ordering::SeqCst));
    (Arc::new(Warnings::with_clock(Box::new(clock))), seconds)
}

impl Scene {
    async fn new() -> Self {
        Self::with(respond).await
    }

    async fn with(respond: impl Respond) -> Self {
        let (warnings, seconds) = controlled();
        Self {
            discord: Discord::start(respond).await,
            warnings,
            store: Store::fixed(Settings::default()),
            seconds,
        }
    }

    /// Conserva las advertencias y cambia las respuestas de Discord.
    async fn answering(self, respond: impl Respond) -> Self {
        Self {
            discord: Discord::start(respond).await,
            ..self
        }
    }

    async fn try_run(&self, command: CommandInteraction) -> serenity::Result<String> {
        let http = &self.discord.http;
        let result = self.warnings.run(http, &command, GUILD, &self.store).await;
        // Nunca se publica, se escribe a nadie ni se sanciona.
        assert!(self.discord.changes().is_empty());
        result
    }

    async fn run(&self, command: CommandInteraction) -> String {
        let text = self.try_run(command).await.unwrap();
        assert!(!text.contains("<@") && !text.contains("sample"), "{text}");
        text
    }

    /// Cantidad vigente, sin pasar por Discord.
    fn count(&self, user: &str) -> usize {
        let (mut book, now) = self.warnings.book();
        book.list(now, user.parse().unwrap()).len()
    }
}

impl Scene {
    /// Ocupa todas las plazas de la instancia, con una advertencia por persona desde la 10001.
    fn fill(&self) {
        let (mut book, now) = self.warnings.book();
        for n in 1..=u64::try_from(MAX_ACTIVE).unwrap() {
            let id = InteractionId::new(100_000 + n);
            let ticket = book.begin(UserId::new(10_000 + n)).unwrap();
            book.commit(now, ticket, id, Reason::Other).unwrap();
        }
    }
}

fn repeated(text: &str) -> bool {
    text.starts_with("Ya había recibido")
}

/// Espera una tarea desde el servidor simulado, que responde de forma síncrona.
fn wait(task: impl Future<Output = ()> + Send) {
    std::thread::scope(|scope| {
        scope.spawn(|| {
            tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap()
                .block_on(task);
        });
    });
}

#[tokio::test]
async fn a_warning_can_be_added_consulted_and_retired() {
    let scene = Scene::new().await;
    let text = scene.run(add(900, MEMBER)).await;
    assert!(text.contains("`900`") && text.contains("Vence en 24 h."));
    assert!(text.contains("1 de 5"), "{text}");
    scene.seconds.store(90 * 60 + 1, Ordering::SeqCst);
    let line = "\n• `900` · Spam · vence en 22 h 30 min";
    let text = scene.run(view(MEMBER)).await;
    assert_eq!(text, format!("**Advertencias vigentes: 1 de 5**{line}"));
    let text = scene.run(own(MEMBER)).await;
    assert_eq!(text, format!("**Tus advertencias vigentes**{line}"));
    let text = scene.run(retire(MEMBER, 900)).await;
    assert_eq!(text, "Retiré la advertencia `900`.");
    let text = scene.run(view(MEMBER)).await;
    assert_eq!(text, "Esa persona no tiene advertencias vigentes.");
    let text = scene.run(own(MEMBER)).await;
    assert_eq!(text, "No tenés advertencias vigentes.");
}

#[tokio::test]
async fn warnings_expire_after_a_day() {
    let scene = Scene::new().await;
    scene.run(add(900, MEMBER)).await;
    scene.seconds.store(DAY - 1, Ordering::SeqCst);
    assert!(scene.run(own(MEMBER)).await.contains("vence en 1 min"));
    scene.seconds.store(DAY, Ordering::SeqCst);
    let text = scene.run(retire(MEMBER, 900)).await;
    assert!(text.contains("no tiene una advertencia vigente"));
    assert!(scene.run(own(MEMBER)).await.starts_with("No tenés"));
}

#[tokio::test]
async fn cleanup_and_departure_erase_without_a_consultation() {
    let scene = Scene::new().await;
    scene.run(add(900, MEMBER)).await;
    scene.run(add(901, NEIGHBOR)).await;
    scene.warnings.depart(UserId::new(300)).await;
    assert_eq!((scene.count(MEMBER), scene.count(NEIGHBOR)), (0, 1));
    scene.seconds.store(DAY, Ordering::SeqCst);
    scene.warnings.cleanup().await;
    // Con la hora anterior volvería a verse si todavía estuviera en memoria.
    scene.seconds.store(0, Ordering::SeqCst);
    assert_eq!(scene.count(NEIGHBOR), 0);
    assert_eq!(Scene::new().await.count(NEIGHBOR), 0);
}

#[tokio::test]
async fn protected_people_are_refused_for_every_action() {
    let scene = Scene::new().await;
    for (target, expected) in [
        (OWNER, REFUSED),
        (MODERATOR, REFUSED),
        (PEER, REFUSED),
        (MISSING, ABSENT),
        (BOT, NO_BOTS),
        (OTHER_BOT, NO_BOTS),
    ] {
        for command in [add(900, target), view(target), retire(target, 900)] {
            assert_eq!(scene.run(command).await, expected, "{target}");
        }
        assert_eq!(scene.count(target), 0, "{target}");
    }
}

#[tokio::test]
async fn a_bot_reported_only_by_the_member_query_is_refused() {
    let mut bot = member(MEMBER, "10");
    bot["user"]["bot"] = json!(true);
    let scene = Scene::with(except("/guilds/42/members/300", 200, bot)).await;
    assert_eq!(scene.run(add(900, MEMBER)).await, NO_BOTS);
    assert_eq!(scene.count(MEMBER), 0);
}

/// Con una advertencia previa, ninguna acción muestra ni cambia nada.
async fn assert_blocked(scene: &Scene, expected: &str) {
    for command in [add(901, MEMBER), view(MEMBER), retire(MEMBER, 900)] {
        assert_eq!(scene.run(command).await, expected);
        assert_eq!(scene.count(MEMBER), 1);
    }
}

#[tokio::test]
async fn permissions_and_hierarchy_are_read_again_from_discord() {
    let scene = Scene::new().await;
    scene.run(add(900, MEMBER)).await;

    // El comando todavía dice que tiene el rol 20.
    let path = "/guilds/42/members/104";
    let scene = scene
        .answering(except(path, 200, member(MODERATOR, "10")))
        .await;
    assert_blocked(&scene, NO_PERMISSION).await;

    let roles = [role("42", 0, 0), role("10", 1, 0), role("20", 5, 0)];
    let powerless = except("/guilds/42", 200, fake::guild(&roles));
    let scene = scene.answering(powerless).await;
    assert_blocked(&scene, NO_PERMISSION).await;

    let mut silenced = member(MODERATOR, "20");
    silenced["communication_disabled_until"] = json!("2999-01-01T00:00:00Z");
    let scene = scene.answering(except(path, 200, silenced)).await;
    assert_blocked(&scene, NO_PERMISSION).await;

    // La persona subió al mismo rol, o tiene uno que Discord no describió.
    for role in ["20", "999"] {
        let target = except("/guilds/42/members/300", 200, member(MEMBER, role));
        let scene = Scene::new().await;
        scene.run(add(900, MEMBER)).await;
        assert_blocked(&scene.answering(target).await, REFUSED).await;
    }
}

#[tokio::test]
async fn everyone_administrators_and_the_owner_keep_their_authority() {
    let administrator = Permissions::ADMINISTRATOR.bits();
    let past = "2020-01-01T00:00:00Z";
    let future = "2999-01-01T00:00:00Z";
    for (everyone, own, silenced) in [
        (TIMEOUT, 0, None),
        (0, administrator, None),
        (0, administrator, Some(future)),
        (0, TIMEOUT, Some(past)),
    ] {
        let respond = move |method: &str, path: &str| match path {
            "/guilds/42" => {
                let roles = [
                    role("42", 0, everyone),
                    role("10", 1, 0),
                    role("20", 5, own),
                ];
                (200, fake::guild(&roles))
            }
            "/guilds/42/members/104" => {
                let mut moderator = member(MODERATOR, "20");
                moderator["communication_disabled_until"] = json!(silenced);
                (200, moderator)
            }
            _ => respond(method, path),
        };
        let scene = Scene::with(respond).await;
        scene.run(add(900, MEMBER)).await;
        assert_eq!(scene.count(MEMBER), 1, "{everyone} {own} {silenced:?}");
    }
    let scene = Scene::new().await;
    let mut command = add(900, PEER);
    command.user.id = UserId::new(1);
    scene.run(command).await;
    assert_eq!(scene.count(PEER), 1);
}

#[tokio::test]
async fn a_failed_consultation_changes_nothing() {
    let absent = json!({"code": 10007, "message": "x"});
    let failures = [
        ("/guilds/42", 500, Value::Null),
        ("/guilds/42", 403, json!({"code": 50001, "message": "x"})),
        // Quien modera ya no está.
        ("/guilds/42/members/104", 404, absent.clone()),
        ("/guilds/42/members/104", 500, Value::Null),
        ("/guilds/42/members/300", 500, absent.clone()),
        // Solo el código de miembro desconocido confirma la ausencia.
        (
            "/guilds/42/members/300",
            404,
            json!({"code": 10004, "message": "x"}),
        ),
    ];
    for (path, status, answer) in failures {
        let scene = Scene::new().await;
        scene.run(add(900, MEMBER)).await;
        let scene = scene.answering(except(path, status, answer)).await;
        for command in [add(901, MEMBER), view(MEMBER), retire(MEMBER, 900)] {
            assert!(scene.try_run(command).await.is_err(), "{path} {status}");
            assert_eq!(scene.count(MEMBER), 1, "{path} {status}");
        }
        // El pedido fallido no queda reservado.
        let scene = scene.answering(respond).await;
        scene.run(add(901, MEMBER)).await;
        assert_eq!(scene.count(MEMBER), 2, "{path} {status}");
    }
}

#[tokio::test]
async fn a_confirmed_absence_erases_the_history() {
    let scene = Scene::new().await;
    scene.run(add(900, MEMBER)).await;
    let absent = json!({"code": 10007, "message": "x"});
    let path = "/guilds/42/members/300";
    let scene = scene.answering(except(path, 404, absent)).await;
    assert_eq!(scene.run(view(MEMBER)).await, ABSENT);
    assert_eq!(scene.count(MEMBER), 0);
}

#[tokio::test]
async fn a_pause_during_the_consultation_stops_every_action() {
    let folder = TestDir::new("advertencias");
    for command in [add(901, MEMBER), view(MEMBER), retire(MEMBER, 900)] {
        let store = Store::at(Some(&folder), GUILD).unwrap();
        let enable = |on| move |s: &mut Settings| s.modules.set(Module::Moderation, on);
        store.change(enable(true)).await.unwrap();
        let mut scene = Scene::new().await;
        scene.store = store.clone();
        scene.run(add(900, MEMBER)).await;
        let pause = move |method: &str, path: &str| {
            if path == "/guilds/42/members/300" {
                wait(async { store.change(enable(false)).await.unwrap() });
            }
            respond(method, path)
        };
        let scene = scene.answering(pause).await;
        assert_eq!(scene.run(command).await, PAUSED);
        assert_eq!(scene.count(MEMBER), 1);
        // La pausa llegó antes de evaluar el pedido, que no queda recordado.
        {
            let (mut book, now) = scene.warnings.book();
            let ticket = book.begin(UserId::new(304)).unwrap();
            let evaluated = book.commit(now, ticket, InteractionId::new(901), Reason::Other);
            assert_eq!(evaluated, Ok(1));
        }
        // Lo propio se puede consultar durante la pausa.
        assert!(scene.run(own(MEMBER)).await.contains("`900`"));
    }
}

#[tokio::test]
async fn leaving_during_the_consultation_cancels_the_warning() {
    let (warnings, seconds) = controlled();
    let leaving = warnings.clone();
    let respond = move |method: &str, path: &str| {
        let answer = respond(method, path);
        if path == "/guilds/42/members/300" {
            wait(leaving.depart(UserId::new(300)));
        }
        answer
    };
    let scene = Scene {
        discord: Discord::start(respond).await,
        warnings,
        store: Store::fixed(Settings::default()),
        seconds,
    };
    let text = scene.run(add(900, MEMBER)).await;
    assert!(text.starts_with("Esa persona salió"), "{text}");
    assert_eq!(scene.count(MEMBER), 0);
}

#[tokio::test]
async fn a_repeated_interaction_adds_once_even_after_the_retirement() {
    let scene = Scene::new().await;
    let results = tokio::join!(
        scene.try_run(add(900, MEMBER)),
        scene.try_run(add(900, MEMBER))
    );
    let results = [results.0.unwrap(), results.1.unwrap()];
    assert_eq!(results.iter().filter(|text| repeated(text)).count(), 1);
    assert_eq!(scene.count(MEMBER), 1);
    scene.run(retire(MEMBER, 900)).await;
    scene
        .seconds
        .store(REPLAY_WINDOW.as_secs() - 1, Ordering::SeqCst);
    assert!(repeated(&scene.run(add(900, MEMBER)).await));
    assert_eq!(scene.count(MEMBER), 0);
}

#[tokio::test]
async fn concurrent_requests_respect_the_limit_per_person() {
    let scene = Arc::new(Scene::new().await);
    let tasks: Vec<_> = (900..912)
        .map(|id| {
            let scene = scene.clone();
            tokio::spawn(async move { scene.try_run(add(id, MEMBER)).await.unwrap() })
        })
        .collect();
    let mut added = 0;
    for task in tasks {
        let text = task.await.unwrap();
        if text.starts_with("Agregué") {
            added += 1;
        } else {
            assert!(text.contains("ya tiene 5 advertencias"), "{text}");
        }
    }
    assert_eq!((added, scene.count(MEMBER)), (5, 5));
}

#[tokio::test]
async fn the_instance_limit_is_reported_without_erasing_anyone() {
    let scene = Scene::new().await;
    scene.fill();
    let text = scene.run(add(5000, MEMBER)).await;
    assert!(text.starts_with("Llegué al límite"), "{text}");
    assert_eq!((scene.count(MEMBER), scene.count("10001")), (0, 1));
}

#[tokio::test]
async fn three_active_warnings_suggest_a_human_review() {
    let scene = Scene::new().await;
    for (id, suggested) in [(900, false), (901, false), (902, true), (903, true)] {
        for text in [
            scene.run(add(id, MEMBER)).await,
            scene.run(view(MEMBER)).await,
        ] {
            assert_eq!(text.contains("revise la situación"), suggested, "{text}");
        }
    }
    scene.run(retire(MEMBER, 900)).await;
    scene.run(retire(MEMBER, 901)).await;
    assert!(!scene.run(view(MEMBER)).await.contains("revise"));
}

#[tokio::test]
async fn nobody_reads_or_retires_through_another_person() {
    let scene = Scene::new().await;
    scene.run(add(900, MEMBER)).await;
    let missing = scene.run(retire(NEIGHBOR, 999)).await;
    assert_eq!(scene.run(retire(NEIGHBOR, 900)).await, missing);
    assert_eq!(scene.count(MEMBER), 1);
    // La identidad sale de la interacción.
    assert!(scene.run(own(NEIGHBOR)).await.starts_with("No tenés"));
    let mut forged = own(NEIGHBOR);
    forged.data.options = view(MEMBER).data.options;
    assert_eq!(scene.run(forged).await, INVALID);
}

#[tokio::test]
async fn invalid_options_are_rejected_before_contacting_discord() {
    let (user, reason) = (person(MEMBER), text("motivo", "spam"));
    let id = text("id", "900");
    let mut cases = vec![
        json!([]),
        json!([user]),
        subcommand("otro", json!([user])),
        json!([{"name": "ver", "type": 2, "options": [
            {"name": "ver", "type": 1, "options": [user]}
        ]}]),
        json!([
            subcommand("ver", json!([user]))[0],
            subcommand("ver", json!([user]))[0]
        ]),
    ];
    for (name, options) in [
        ("agregar", json!([user])),
        ("agregar", json!([reason])),
        ("agregar", json!([user, reason, reason])),
        ("agregar", json!([user, user, reason])),
        ("agregar", json!([user, reason, id])),
        ("agregar", json!([user, text("motivo", "Spam")])),
        ("agregar", json!([user, text("motivo", "texto libre")])),
        (
            "agregar",
            json!([user, {"name": "motivo", "type": 4, "value": 1}]),
        ),
        ("agregar", json!([person("999"), reason])),
        ("ver", json!([])),
        ("ver", json!([user, reason])),
        ("ver", json!([user, id])),
        ("ver", json!([text("usuario", MEMBER)])),
        (
            "ver",
            json!([{"name": "usuario", "type": 9, "value": MEMBER}]),
        ),
        ("retirar", json!([user])),
        ("retirar", json!([id])),
        ("retirar", json!([user, id, id])),
        ("retirar", json!([user, id, reason])),
        (
            "retirar",
            json!([user, {"name": "id", "type": 4, "value": 900}]),
        ),
    ] {
        cases.push(subcommand(name, options));
    }
    for bad in [
        "",
        "0",
        "0900",
        "+900",
        "-900",
        " 900",
        "900 ",
        "9x",
        "٩",
        "18446744073709551616",
        "111111111111111111111",
    ] {
        cases.push(subcommand("retirar", json!([user, text("id", bad)])));
    }
    let requests = Arc::new(AtomicUsize::new(0));
    let counter = requests.clone();
    let scene = Scene::with(move |method: &str, path: &str| {
        counter.fetch_add(1, Ordering::SeqCst);
        respond(method, path)
    })
    .await;
    for options in cases {
        let text = scene.run(command(900, options.clone())).await;
        assert_eq!(text, INVALID, "{options}");
    }
    assert_eq!(requests.load(Ordering::SeqCst), 0);
    assert_eq!(scene.count(MEMBER), 0);
}

#[test]
fn everything_registered_is_accepted() {
    let registered = json!(options());
    let named = |list: &Value, name: &str| {
        let found = list.as_array().unwrap().iter().find(|o| o["name"] == name);
        found.cloned().unwrap()
    };
    let names: Vec<_> = registered
        .as_array()
        .unwrap()
        .iter()
        .map(|option| option["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["agregar", "ver", "retirar"]);
    for name in &names {
        for option in named(&registered, name)["options"].as_array().unwrap() {
            assert_eq!(option["required"], true, "{name} {option}");
        }
    }
    let reason = named(&named(&registered, "agregar")["options"], "motivo");
    let mut kinds = HashSet::new();
    for choice in reason["choices"].as_array().unwrap() {
        let sent = json!([
            person(MEMBER),
            text("motivo", choice["value"].as_str().unwrap())
        ]);
        let parsed = parse(&command(900, subcommand("agregar", sent)));
        let Some((_, Action::Add(reason))) = parsed else {
            panic!("No se aceptó {choice}");
        };
        kinds.insert(format!("{reason:?}"));
    }
    assert_eq!(kinds.len(), 4);
    let id = named(&named(&registered, "retirar")["options"], "id");
    assert_eq!(id["max_length"], u64::MAX.to_string().len());
    assert!(parse_id(&u64::MAX.to_string()).is_some());
}

#[test]
fn remaining_time_is_rounded_up() {
    for (seconds, expected) in [
        (1, "1 min"),
        (60, "1 min"),
        (61, "2 min"),
        (3600, "1 h"),
        (3601, "1 h 1 min"),
        (DAY - 1, "24 h"),
        (DAY, "24 h"),
    ] {
        assert_eq!(time_left(Duration::from_secs(seconds)), expected);
    }
}

/// Sin rol suficiente, sin permiso, y el resultado esperado de cada caso.
fn denials() -> [(&'static str, Value, &'static str); 2] {
    [
        ("/guilds/42/members/300", member(MEMBER, "20"), REFUSED),
        (
            "/guilds/42/members/104",
            member(MODERATOR, "10"),
            NO_PERMISSION,
        ),
    ]
}

#[tokio::test]
async fn a_denied_request_reveals_neither_repetitions_nor_limits() {
    for (path, answer, expected) in denials() {
        // Un pedido repetido, vigente o ya retirado.
        let scene = Scene::new().await;
        scene.run(add(900, MEMBER)).await;
        scene.run(add(901, MEMBER)).await;
        scene.run(retire(MEMBER, 901)).await;
        let scene = scene.answering(except(path, 200, answer.clone())).await;
        for id in [900, 901, 902] {
            assert_eq!(scene.run(add(id, MEMBER)).await, expected, "{id}");
        }
        assert_eq!(scene.count(MEMBER), 1);
        // Dos copias simultáneas del mismo pedido.
        let (first, second) = tokio::join!(
            scene.try_run(add(903, MEMBER)),
            scene.try_run(add(903, MEMBER))
        );
        assert_eq!([first.unwrap(), second.unwrap()], [expected; 2]);
        // Una denegación no se recuerda.
        let scene = scene.answering(respond).await;
        let text = scene.run(add(903, MEMBER)).await;
        assert!(text.starts_with("Agregué"), "{text}");

        // El límite por persona y después el de la instancia.
        for id in 904..907 {
            scene.run(add(id, MEMBER)).await;
        }
        assert_eq!(scene.count(MEMBER), 5);
        let scene = scene.answering(except(path, 200, answer.clone())).await;
        assert_eq!(scene.run(add(907, MEMBER)).await, expected);
        scene.warnings.depart(UserId::new(300)).await;
        scene.fill();
        assert_eq!(scene.run(add(908, MEMBER)).await, expected);
        assert_eq!(scene.count(MEMBER), 0);
    }
}

#[tokio::test]
async fn a_request_refused_by_the_personal_limit_needs_a_new_interaction() {
    let scene = Scene::new().await;
    for id in 900..905 {
        scene.run(add(id, MEMBER)).await;
    }
    let text = scene.run(add(905, MEMBER)).await;
    assert!(text.contains("ya tiene 5 advertencias"), "{text}");
    scene.run(retire(MEMBER, 900)).await;
    assert!(repeated(&scene.run(add(905, MEMBER)).await));
    assert_eq!(scene.count(MEMBER), 4);
    let text = scene.run(add(906, MEMBER)).await;
    assert!(text.starts_with("Agregué"), "{text}");
    scene.run(retire(MEMBER, 906)).await;
    let window = REPLAY_WINDOW.as_secs();
    scene.seconds.store(window - 1, Ordering::SeqCst);
    assert!(repeated(&scene.run(add(905, MEMBER)).await));
    scene.seconds.store(window, Ordering::SeqCst);
    scene.run(add(905, MEMBER)).await;
    assert_eq!(scene.count(MEMBER), 5);
}

#[tokio::test]
async fn a_request_refused_by_the_instance_limit_needs_a_new_interaction() {
    let scene = Scene::new().await;
    scene.fill();
    let text = scene.run(add(5000, MEMBER)).await;
    assert!(text.starts_with("Llegué al límite"), "{text}");
    scene.warnings.depart(UserId::new(10_001)).await;
    assert!(repeated(&scene.run(add(5000, MEMBER)).await));
    assert_eq!(scene.count(MEMBER), 0);
    scene.run(add(5001, MEMBER)).await;
    assert_eq!(scene.count(MEMBER), 1);
}

#[tokio::test]
async fn a_full_memory_is_reported_only_to_authorized_people() {
    let scene = Scene::new().await;
    {
        let (mut book, now) = scene.warnings.book();
        let user = UserId::new(10_001);
        for n in 1..=u64::try_from(MAX_REMEMBERED).unwrap() {
            let ticket = book.begin(user).unwrap();
            let id = InteractionId::new(n);
            book.commit(now, ticket, id, Reason::Other).unwrap();
            book.retire(now, user, id).unwrap();
        }
    }
    let text = scene.run(add(5000, MEMBER)).await;
    assert!(text.starts_with("Recibí demasiados pedidos"), "{text}");
    assert_eq!(scene.count(MEMBER), 0);
    let mut scene = scene;
    for (path, answer, expected) in denials() {
        scene = scene.answering(except(path, 200, answer)).await;
        for id in [1, 5000] {
            assert_eq!(scene.run(add(id, MEMBER)).await, expected);
        }
    }
}

#[tokio::test]
async fn a_cancelled_task_releases_its_place_and_is_not_remembered() {
    let scene = Scene::new().await;
    {
        let (mut book, _) = scene.warnings.book();
        for _ in 1..MAX_PENDING {
            book.begin(UserId::new(10_001)).unwrap();
        }
    }
    let first = add(900, MEMBER);
    let http = &scene.discord.http;
    let mut task = Box::pin(scene.warnings.run(http, &first, GUILD, &scene.store));
    // Avanza hasta la primera consulta. Desde ahí el registro está libre y sin plazas.
    let waiting = std::future::poll_fn(|context| {
        std::task::Poll::Ready(task.as_mut().poll(context).is_pending())
    });
    assert!(waiting.await);
    let text = scene.run(add(901, MEMBER)).await;
    assert!(text.starts_with("Estoy comprobando demasiados"), "{text}");
    drop(task);
    // La conexión cortada deja sin servicio al servidor simulado anterior.
    let scene = scene.answering(respond).await;
    let text = scene.run(add(900, MEMBER)).await;
    assert!(text.starts_with("Agregué"), "{text}");
    assert_eq!(scene.count(MEMBER), 1);
}

#[tokio::test]
async fn a_moderator_without_permission_does_not_learn_about_an_absence() {
    let scene = Scene::new().await;
    scene.run(add(900, MEMBER)).await;
    // Otro pedido sobre la misma persona, todavía en comprobación.
    let pending = scene.warnings.book().0.begin(UserId::new(300)).unwrap();
    // `respond` contesta 404 con el código 10007 a quien no conoce.
    let scene = scene
        .answering(|method: &str, path: &str| match path {
            "/guilds/42/members/104" => (200, member(MODERATOR, "10")),
            "/guilds/42/members/300" => respond(method, "/guilds/42/members/302"),
            _ => respond(method, path),
        })
        .await;
    assert_blocked(&scene, NO_PERMISSION).await;
    let (mut book, now) = scene.warnings.book();
    let finished = book.commit(now, pending, InteractionId::new(902), Reason::Other);
    assert_eq!(finished, Ok(2));
}

#[test]
fn the_consultation_limit_is_ten_seconds() {
    let limit = Warnings::default().consult_timeout;
    assert_eq!(limit, Duration::from_secs(10));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn a_consultation_without_an_answer_keeps_the_history_and_frees_its_place() {
    let mut scene = Scene::new().await;
    scene.run(add(900, MEMBER)).await;
    {
        // Queda una sola plaza. Si un pedido no la devuelve, el siguiente no llega a consultar.
        let (mut book, _) = scene.warnings.book();
        for _ in 1..MAX_PENDING {
            book.begin(UserId::new(10_001)).unwrap();
        }
    }
    let limit = |scene: &mut Scene, limit| {
        Arc::get_mut(&mut scene.warnings).unwrap().consult_timeout = limit;
    };
    limit(&mut scene, SHORT);
    let (silent, release) = stuck("GET", "/guilds/42", respond);
    let mut scene = scene.answering(silent).await;
    for command in [add(901, MEMBER), view(MEMBER), retire(MEMBER, 900)] {
        let ended = timeout(PATIENCE, scene.try_run(command)).await;
        let error = ended.expect("La consulta no tiene plazo").unwrap_err();
        assert!(error.to_string().contains("plazo"), "{error}");
        assert_eq!(scene.count(MEMBER), 1);
    }
    drop(release);
    limit(&mut scene, CONSULT);
    let scene = scene.answering(respond).await;
    let text = scene.run(add(901, MEMBER)).await;
    assert!(text.starts_with("Agregué"), "{text}");
}
