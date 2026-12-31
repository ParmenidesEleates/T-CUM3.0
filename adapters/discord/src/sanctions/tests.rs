// SPDX-License-Identifier: AGPL-3.0-only
//! Cada caso usa un Discord simulado que recuerda el baneo vigente.
use super::*;
use crate::{
    fake::{self, Discord, TestDir, member, role},
    translate::tests::GUILD,
};
use bot_application::history::Rules;
use serde_json::{Value, json};
use std::sync::{
    Arc, Mutex as Shared,
    atomic::{AtomicU16, Ordering},
};

const NOW: i64 = 1_800_000_000;
const HOUR: i64 = 3600;
const EVENT: u64 = 9_000_000_000_000_000_000;
const BAN: u64 = 4;

fn person(id: &str) -> Value {
    json!({"name": "persona", "type": 6, "value": id})
}

fn number(name: &str, value: i64) -> Value {
    json!({"name": name, "type": 4, "value": value})
}

fn lifting() -> Value {
    json!({"name": "levantar", "type": 5, "value": true})
}

fn hour() -> Value {
    json!([person("300"), number("tiempo", 60)])
}

fn mark(event: u64) -> Option<String> {
    Some(moderation::mark("sample (104): spam", event))
}

/// Discord, los almacenes y los pedidos de una comunidad.
struct World {
    discord: Discord,
    dir: TestDir,
    jobs: Jobs,
    history: HistoryStore,
    /// Motivo del baneo vigente, si existe.
    ban: Arc<Shared<Option<String>>>,
    /// Respuestas forzadas a cada método. Cero deja la normal.
    get: Arc<AtomicU16>,
    put: Arc<AtomicU16>,
    delete: Arc<AtomicU16>,
    powers: Arc<Shared<u64>>,
    event: u64,
    /// El mismo pedido, para que el baneo simulado lleve su marca.
    sent: Arc<Shared<u64>>,
}

impl World {
    async fn new(label: &str) -> Self {
        let ban = Arc::new(Shared::new(None));
        let (get, put, delete) = <(Arc<AtomicU16>, Arc<AtomicU16>, Arc<AtomicU16>)>::default();
        let powers = Arc::new(Shared::new(BAN));
        let sent = Arc::new(Shared::new(EVENT));
        let discord = {
            let (ban, powers, sent) = (ban.clone(), powers.clone(), sent.clone());
            let (get, put, delete) = (get.clone(), put.clone(), delete.clone());
            Discord::start(move |method: &str, path: &str| {
                let forced = |status: &AtomicU16| match status.load(Ordering::SeqCst) {
                    0 => None,
                    status => Some((status, json!({"code": 1, "message": "x"}))),
                };
                let unknown = (404, json!({"code": 10026, "message": "x"}));
                let mut ban = ban.lock().unwrap();
                match (method, path) {
                    ("GET", "/guilds/42") => {
                        let team = role("20", 5, *powers.lock().unwrap());
                        let roles = [role("42", 0, 0), role("10", 1, 0), team];
                        (200, fake::guild(&roles))
                    }
                    ("GET", "/guilds/42/members/104") => (200, member("104", "20")),
                    ("GET", "/guilds/42/members/301") => (200, member("301", "20")),
                    ("GET", "/guilds/42/members/300") if ban.is_none() => {
                        (200, member("300", "10"))
                    }
                    ("GET", path) if path.contains("/members/") => {
                        (404, json!({"code": 10007, "message": "x"}))
                    }
                    ("GET", path) if path.contains("/bans/") => forced(&get).unwrap_or_else(|| {
                        ban.as_ref().map_or(unknown, |reason| {
                            let user = json!({"id": "300", "username": "sample"});
                            (200, json!({"reason": reason, "user": user}))
                        })
                    }),
                    ("PUT", _) => forced(&put).unwrap_or_else(|| {
                        *ban = mark(*sent.lock().unwrap());
                        (204, Value::Null)
                    }),
                    ("DELETE", _) => forced(&delete).unwrap_or_else(|| match ban.take() {
                        Some(_) => (204, Value::Null),
                        None => unknown,
                    }),
                    _ => (204, Value::Null),
                }
            })
            .await
        };
        let dir = TestDir::new(label);
        let history = HistoryStore::open(&dir, GUILD, [7; 32]).unwrap();
        let world = Self {
            discord,
            jobs: Jobs::open(&dir, GUILD, [7; 32]).unwrap(),
            dir,
            history,
            ban,
            get,
            put,
            delete,
            powers,
            event: EVENT,
            sent,
        };
        world.record(true).await;
        world
    }

    async fn record(&self, enabled: bool) {
        let rules = Rules {
            enabled,
            ..Rules::default()
        };
        let change = self.history.change(|h| h.configure(rules));
        change.await.unwrap().unwrap();
    }

    /// Envía un pedido nuevo, salvo que se repita el identificador.
    async fn send(&mut self, action: &str, options: Value) -> String {
        let text = self.repeat(action, options).await;
        self.event += 1;
        text
    }

    async fn repeat(&self, action: &str, options: Value) -> String {
        let ids = ["1", "104", "300", "301", "101"];
        let users: serde_json::Map<String, Value> = ids
            .iter()
            .map(|id| ((*id).into(), json!({"id": id, "username": "sample"})))
            .collect();
        let options = json!([{"name": action, "type": 1, "options": options}]);
        let mut command = fake::command("moderacion", options, json!({"users": users}));
        command.id = self.event.into();
        *self.sent.lock().unwrap() = self.event;
        let http = &self.discord.http;
        let text = run(http, &command, GUILD, &self.jobs, &self.history, NOW).await;
        text.unwrap_or_else(explain)
    }

    async fn tick(&self, now: i64) -> Vec<String> {
        self.discord.changes();
        tick(&self.discord.http, GUILD, &self.jobs, &self.history, now).await;
        self.discord.changes()
    }

    async fn stage(&self, id: u32) -> Stage {
        self.jobs.read(|a| a.find(id).unwrap().stage).await
    }

    async fn cases(&self) -> Vec<(Kind, Outcome)> {
        let look = |h: &history::History| {
            let cases = h.entries().1.iter();
            cases.map(|case| (case.act.kind, case.outcome)).collect()
        };
        self.history.read(look).await
    }

    fn reopen(&mut self) {
        self.jobs = Jobs::open(&self.dir, GUILD, [7; 32]).unwrap();
    }

    fn block(&self, file: &str) -> std::path::PathBuf {
        let path = self.dir.join(format!("{file}-42.tmp"));
        std::fs::create_dir(&path).unwrap();
        path
    }
}

#[tokio::test]
async fn a_temporary_ban_is_lifted_once_when_it_expires_even_after_a_restart() {
    let mut world = World::new("temporal").await;
    let text = world.send("ban-temporal", hour()).await;
    assert!(
        text.contains("Baneaste a <@300> hasta <t:1800003600:f>")
            && text.contains("Tarea `1`. Caso `1`."),
        "{text}"
    );
    let changes = world.discord.changes();
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert!(
        changes[0]
            .contains("sample%20%28104%29%3A%20sin%20motivo%20%5Bcum%3A9000000000000000000%5D")
    );

    world.reopen();
    assert!(world.tick(NOW + HOUR - 1).await.is_empty());
    let changes = world.tick(NOW + HOUR).await;
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert!(changes[0].starts_with("DELETE /api/v10/guilds/42/bans/300"));
    assert_eq!(world.stage(1).await, Stage::Closed(End::Lifted));
    assert!(world.tick(NOW + 2 * HOUR).await.is_empty());
    assert_eq!(
        world.cases().await,
        [(Kind::Ban, Outcome::Done), (Kind::Unban, Outcome::Done)]
    );
    let text = world.send("historial", json!([person("300")])).await;
    assert!(text.contains("baneo levantado"), "{text}");
}

#[tokio::test]
async fn another_ban_is_never_lifted() {
    for reason in [None, Some("sample (104): otro".into()), mark(7)] {
        let mut world = World::new("otro-baneo").await;
        world.send("ban-temporal", hour()).await;
        // Alguien levantó el baneo y aplicó uno nuevo a mano.
        *world.ban.lock().unwrap() = Some(reason.unwrap_or_default());
        assert!(world.tick(NOW + HOUR).await.is_empty());
        assert_eq!(world.stage(1).await, Stage::Review(Why::Changed));
        assert!(world.tick(NOW + 2 * HOUR).await.is_empty());
        // Tampoco con una orden manual.
        let options = json!([number("tarea", 1), lifting()]);
        let text = world.send("revisar", options).await;
        assert!(text.contains("no es el de esta tarea"), "{text}");
        assert!(world.discord.changes().is_empty());
        let text = world.send("pendientes", json!([])).await;
        assert!(text.contains("hay otro baneo"), "{text}");
    }
}

#[tokio::test]
async fn a_lost_answer_is_not_repeated_until_someone_reviews_it() {
    let mut world = World::new("respuesta-perdida").await;
    world.send("ban-temporal", hour()).await;
    world.delete.store(502, Ordering::SeqCst);
    assert_eq!(world.tick(NOW + HOUR).await.len(), 1);
    assert_eq!(world.stage(1).await, Stage::Review(Why::Doubtful));
    assert_eq!(world.cases().await[1], (Kind::Unban, Outcome::Uncertain));
    world.delete.store(0, Ordering::SeqCst);
    assert!(world.tick(NOW + 2 * HOUR).await.is_empty());

    let text = world.send("revisar", json!([number("tarea", 1)])).await;
    assert!(text.contains("sigue vigente"), "{text}");
    assert!(world.discord.changes().is_empty());
    let options = json!([number("tarea", 1), lifting()]);
    let text = world.send("revisar", options).await;
    assert!(
        text.contains("Levanté el baneo") && text.contains("Caso `3`"),
        "{text}"
    );
    assert_eq!(world.stage(1).await, Stage::Closed(End::Lifted));
}

#[tokio::test]
async fn a_refusal_waits_for_a_person_and_a_failed_check_is_tried_again() {
    let mut world = World::new("rechazo").await;
    world.send("ban-temporal", hour()).await;
    for status in [500, 404] {
        world.get.store(status, Ordering::SeqCst);
        assert!(world.tick(NOW + HOUR).await.is_empty(), "{status}");
        assert_eq!(world.stage(1).await, Stage::Scheduled, "{status}");
    }
    world.get.store(0, Ordering::SeqCst);
    world.delete.store(403, Ordering::SeqCst);
    world.tick(NOW + HOUR).await;
    assert_eq!(world.stage(1).await, Stage::Review(Why::Refused));
    assert_eq!(world.cases().await[1], (Kind::Unban, Outcome::Failed));
}

#[tokio::test]
async fn an_uncertain_ban_expires_only_if_its_mark_is_found() {
    for happened in [true, false] {
        let mut world = World::new("ban-dudoso").await;
        world.put.store(502, Ordering::SeqCst);
        let text = world.send("ban-temporal", hour()).await;
        assert!(text.starts_with("No pude confirmar"), "{text}");
        assert_eq!(world.discord.changes().len(), 1);
        assert_eq!(world.stage(1).await, Stage::Unconfirmed);
        if happened {
            *world.ban.lock().unwrap() = mark(EVENT);
        }
        let changes = world.tick(NOW + HOUR).await;
        assert_eq!(changes.len(), usize::from(happened), "{changes:?}");
        let end = if happened { End::Lifted } else { End::Gone };
        assert_eq!(world.stage(1).await, Stage::Closed(end));
    }
    let mut world = World::new("ban-rechazado").await;
    world.put.store(403, Ordering::SeqCst);
    let text = world.send("ban-temporal", hour()).await;
    assert!(text.starts_with("Discord no me lo permitió"), "{text}");
    assert_eq!(world.stage(1).await, Stage::Closed(End::Rejected));
    assert_eq!(world.cases().await, [(Kind::Ban, Outcome::Failed)]);
}

#[tokio::test]
async fn an_existing_ban_can_be_scheduled_and_cancelled() {
    let mut world = World::new("programar").await;
    let text = world.send("programar", hour()).await;
    assert!(text.contains("no está baneada"), "{text}");
    for reason in ["", "spam", "spam [cum:0]"] {
        *world.ban.lock().unwrap() = Some(reason.into());
        let text = world.send("programar", hour()).await;
        assert!(text.contains("no tiene la marca"), "{text}");
    }
    *world.ban.lock().unwrap() = mark(77);
    let text = world.send("programar", hour()).await;
    assert!(text.contains("Tarea `1`"), "{text}");
    let text = world.send("programar", hour()).await;
    assert!(text.contains("ya tiene la tarea `1`"), "{text}");
    let text = world.send("cancelar", json!([number("tarea", 1)])).await;
    assert!(text.contains("Cancelé"), "{text}");
    assert!(world.tick(NOW + HOUR).await.is_empty());
    // Volver a programar el mismo baneo crea otra tarea, que sí vence.
    let text = world.send("programar", hour()).await;
    assert!(text.contains("Tarea `2`"), "{text}");
    assert_eq!(world.tick(NOW + HOUR).await.len(), 1);
    let text = world.send("cancelar", json!([number("tarea", 2)])).await;
    assert!(
        text.contains("ya había terminado: baneo levantado"),
        "{text}"
    );
}

#[tokio::test]
async fn current_permissions_and_hierarchy_are_checked() {
    let mut world = World::new("jerarquia").await;
    for target in ["1", "101", "104", "301"] {
        let options = json!([person(target), number("tiempo", 60)]);
        let text = world.send("ban-temporal", options).await;
        assert!(text.starts_with("No podés moderar"), "{target}: {text}");
    }
    world.send("ban-temporal", hour()).await;
    world.discord.changes();
    // El comando todavía trae el permiso, pero la persona ya lo perdió.
    *world.powers.lock().unwrap() = 0;
    let options = json!([number("tarea", 1), lifting()]);
    let text = world.send("revisar", options).await;
    assert!(text.starts_with("No podés moderar"), "{text}");
    *world.ban.lock().unwrap() = None;
    let text = world.send("ban-temporal", hour()).await;
    assert!(text.starts_with("No podés moderar"), "{text}");
    assert!(world.discord.changes().is_empty());
}

#[tokio::test]
async fn a_paused_record_stops_new_orders_but_not_the_pending_ones() {
    let mut world = World::new("registro-pausado").await;
    world.send("ban-temporal", hour()).await;
    world.record(false).await;
    world.discord.changes();
    for action in ["ban-temporal", "programar"] {
        let text = world.send(action, hour()).await;
        assert!(text.contains("/registro activar"), "{text}");
    }
    assert!(world.discord.changes().is_empty());
    let text = world.send("pendientes", json!([])).await;
    assert!(text.contains("Vencimientos pendientes: 1"), "{text}");
    // El vencimiento ya acordado se cumple, sin guardar otro caso.
    assert_eq!(world.tick(NOW + HOUR).await.len(), 1);
    assert_eq!(world.cases().await.len(), 1);
}

#[tokio::test]
async fn a_repeated_order_does_not_act_twice() {
    let mut world = World::new("repetido").await;
    world.repeat("ban-temporal", hour()).await;
    *world.ban.lock().unwrap() = None;
    world.discord.changes();
    let text = world.repeat("ban-temporal", hour()).await;
    assert!(text.contains("No repetí la acción"), "{text}");
    assert!(world.discord.changes().is_empty());
    // Sin el baneo anterior, un pedido nuevo reemplaza su tarea.
    world.event += 1;
    let text = world.send("ban-temporal", hour()).await;
    assert!(text.contains("Tarea `2`"), "{text}");
    assert_eq!(world.stage(1).await, Stage::Closed(End::Gone));
}

#[tokio::test]
async fn nothing_reaches_discord_if_it_cannot_be_reserved() {
    let mut world = World::new("disco").await;
    for file in ["sanciones", "historial"] {
        let block = world.block(file);
        let text = world.send("ban-temporal", hour()).await;
        assert!(text.contains("No hice la acción"), "{file}: {text}");
        assert!(world.discord.changes().is_empty(), "{file}");
        std::fs::remove_dir(block).unwrap();
    }
    assert!(world.cases().await.is_empty());
    world.send("ban-temporal", hour()).await;
    for file in ["sanciones", "historial"] {
        let block = world.block(file);
        assert!(world.tick(NOW + HOUR).await.is_empty(), "{file}");
        std::fs::remove_dir(block).unwrap();
    }
    // Con espacio otra vez, el vencimiento se cumple.
    assert_eq!(world.tick(NOW + HOUR).await.len(), 1);
}

#[tokio::test]
async fn an_interrupted_lift_waits_for_a_person_after_a_restart() {
    let mut world = World::new("corte").await;
    world.send("ban-temporal", hour()).await;
    let claim = |a: &mut Agenda| a.advance(1, Stage::Lifting, None, NOW + HOUR);
    assert!(world.jobs.change(claim).await.unwrap());
    let text = world.send("cancelar", json!([number("tarea", 1)])).await;
    assert!(text.contains("ya no se puede cancelar"), "{text}");
    world.reopen();
    assert!(world.tick(NOW + HOUR).await.is_empty());
    assert_eq!(world.stage(1).await, Stage::Review(Why::Doubtful));
}

#[tokio::test]
async fn the_file_is_encrypted_and_never_replaced_if_unreadable() {
    let mut world = World::new("cifrado").await;
    let path = world.dir.join("sanciones-42.bin");
    assert!(!path.exists());
    world.send("ban-temporal", hour()).await;
    let saved = std::fs::read(&path).unwrap();
    assert!(!saved.windows(6).any(|bytes| bytes == b"target"));
    assert!(Jobs::open(&world.dir, GUILD, [8; 32]).is_err());
    let mut future = saved.clone();
    future[0] = 2;
    std::fs::write(&path, &future).unwrap();
    assert!(Jobs::open(&world.dir, GUILD, [7; 32]).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), future);
    // Al cumplirse el plazo se borra también del disco.
    std::fs::write(&path, &saved).unwrap();
    world.reopen();
    world.tick(NOW + HOUR).await;
    world.tick(NOW + HOUR + 30 * 86_400).await;
    world.reopen();
    assert!(world.jobs.read(|a| a.entries().1.is_empty()).await);
}

#[tokio::test]
async fn upkeep_saves_and_cleans_without_contacting_discord() {
    let mut world = World::new("mantenimiento").await;
    world.send("ban-temporal", hour()).await;
    world.discord.changes();
    let block = world.block("sanciones");
    let close = |a: &mut Agenda| a.advance(1, Stage::Closed(End::Gone), None, NOW);
    assert!(world.jobs.force(close).await.is_err());
    assert!(world.jobs.maintain(&world.history, NOW).await.is_err());
    std::fs::remove_dir(block).unwrap();
    world.jobs.maintain(&world.history, NOW).await.unwrap();
    world.reopen();
    assert_eq!(world.stage(1).await, Stage::Closed(End::Gone));
    let end = NOW + 30 * 86_400;
    world.jobs.maintain(&world.history, end).await.unwrap();
    world.reopen();
    assert!(world.jobs.read(|a| a.entries().1.is_empty()).await);
    assert!(world.discord.changes().is_empty());
}

#[tokio::test]
async fn every_stage_survives_a_save() {
    for (index, (stage, key)) in STAGES.iter().enumerate() {
        assert!(!STAGES[..index].iter().any(|(s, k)| s == stage || k == key));
        let job = Job {
            id: 1,
            order: Order {
                event: 1,
                target: 2,
                author: 3,
                channel: 4,
                marker: 5,
                at: NOW,
                due: NOW + HOUR,
            },
            stage: *stage,
            changed: NOW,
            by: None,
        };
        let restored = Agenda::restore(1, vec![job]).ok().unwrap();
        let again = decode(&encode(&restored).unwrap()).unwrap();
        assert!(again == restored, "{key}");
    }
}

#[tokio::test]
async fn invalid_orders_never_reach_discord() {
    let mut world = World::new("invalidos").await;
    let long = json!({"name": "motivo", "type": 3, "value": "x".repeat(301)});
    for (action, options) in [
        ("ban-temporal", json!([person("300")])),
        ("ban-temporal", json!([person("300"), number("tiempo", 61)])),
        ("ban-temporal", json!([person("999"), number("tiempo", 60)])),
        (
            "ban-temporal",
            json!([person("300"), number("tiempo", 60), long]),
        ),
        (
            "ban-temporal",
            json!([person("300"), number("tiempo", 60), number("borrar", 2)]),
        ),
        (
            "programar",
            json!([person("300"), number("tiempo", 60), lifting()]),
        ),
        ("cancelar", json!([])),
        ("cancelar", json!([number("tarea", -1)])),
        ("revisar", json!([number("tarea", 1), number("tarea", 1)])),
        ("historial", json!([number("pagina", -1)])),
        ("otra", json!([])),
    ] {
        let text = world.send(action, options.clone()).await;
        assert_eq!(text, INVALID, "{action} {options}");
    }
    assert!(world.discord.changes().is_empty());
    let text = world.send("cancelar", json!([number("tarea", 9)])).await;
    assert_eq!(text, UNKNOWN);
}

#[test]
fn the_longest_page_fits_in_a_message() {
    let job = Job {
        id: u32::MAX,
        order: Order {
            event: 1,
            target: u64::MAX,
            author: 3,
            channel: 4,
            marker: 5,
            at: NOW,
            due: NOW + HOUR,
        },
        stage: Stage::Review(Why::Unrecorded),
        changed: NOW,
        by: None,
    };
    let text = listed("Vencimientos pendientes", "", &vec![job; MAX_JOBS], 200);
    assert!(text.contains("Página 200 de 200"), "{text}");
    assert!(text.encode_utf16().count() <= 2000);
    assert_eq!(json!(options()).as_array().unwrap().len(), 6);
}
