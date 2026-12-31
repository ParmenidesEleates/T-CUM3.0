// SPDX-License-Identifier: AGPL-3.0-only
//! Un Discord simulado que recuerda los canales, así que se comprueba cómo quedan.
use super::*;
use crate::{
    fake::{self, Discord, TestDir, member, role},
    gateway::explain,
    translate::tests::GUILD,
};
use bot_application::containment::MAX_MINUTES;
use serde_json::{Value as Json, json};
use std::sync::{Arc, Mutex as Shared, MutexGuard};

pub const NOW: i64 = 1_800_000_000;
pub const HOUR: i64 = 3600;
const ATTACH: u64 = Permissions::ATTACH_FILES.bits();
const SEND: u64 = Permissions::SEND_MESSAGES.bits();
const VIEW: u64 = Permissions::VIEW_CHANNEL.bits();

/// Lo que Discord sabe del servidor.
pub struct Model {
    pub channels: Vec<Json>,
    pub roles: Vec<Json>,
    /// `None` si el bot no puede consultarlos.
    pub hooks: Option<Vec<u64>>,
    pub invites: Json,
    /// Respuestas forzadas: inicio del pedido, estado y si igual tuvo efecto.
    pub forced: Vec<(&'static str, u16, bool)>,
}

pub fn text_channel(id: u64, rules: Json) -> Json {
    json!({
        "id": id.to_string(), "type": 0, "name": format!("canal-{id}"), "position": id,
        "guild_id": "42", "permission_overwrites": rules, "rate_limit_per_user": 0
    })
}

pub fn rule(id: u64, allow: u64, deny: u64) -> Json {
    json!({"id": id.to_string(), "type": 0, "allow": allow.to_string(), "deny": deny.to_string()})
}

impl Model {
    pub fn channel(&mut self, id: u64) -> &mut Json {
        let id = json!(id.to_string());
        let mut all = self.channels.iter_mut();
        all.find(|channel| channel["id"] == id).unwrap()
    }

    /// Permisos generales de un canal, si tiene una regla.
    pub fn general(&mut self, id: u64) -> Option<(u64, u64)> {
        let bits = |value: &Json| value.as_str().unwrap().parse().unwrap();
        let rules = self.channel(id)["permission_overwrites"].as_array();
        let mut rules = rules.unwrap().iter();
        let own = rules.find(|rule| rule["id"] == "42")?;
        Some((bits(&own["allow"]), bits(&own["deny"])))
    }

    fn act(&mut self, method: &str, path: &str, body: &str) -> (u16, Json) {
        let body = || serde_json::from_str::<Json>(body).unwrap();
        let parts: Vec<_> = path.trim_start_matches('/').split('/').collect();
        let unknown = (404, json!({"code": 10003, "message": "x"}));
        match (method, parts.as_slice()) {
            ("GET", ["guilds", "42"]) => {
                let mut guild = fake::guild(&self.roles);
                guild["incidents_data"] = json!({"invites_disabled_until": self.invites});
                (200, guild)
            }
            ("GET", ["guilds", "42", "members", "101"]) => (200, member("101", "30")),
            ("GET", ["guilds", "42", "members", id]) => (200, member(id, "20")),
            ("GET", ["guilds", "42", "channels"]) => (200, json!(self.channels)),
            ("GET", ["guilds", "42", "webhooks"]) => match &self.hooks {
                Some(hooks) => {
                    let hooks = hooks.iter().map(|id| {
                        json!({"id": id.to_string(), "type": 1, "name": "x", "token": "secreto"})
                    });
                    (200, hooks.collect())
                }
                None => (403, json!({"code": 50013, "message": "x"})),
            },
            ("PUT", ["guilds", "42", "incident-actions"]) => {
                self.invites = body()["invites_disabled_until"].clone();
                (200, json!({"invites_disabled_until": self.invites}))
            }
            ("POST", ["channels", _, "messages"]) => (200, fake::message()),
            (_, ["channels", id, rest @ ..]) => {
                let id = json!(id);
                let found = self.channels.iter_mut().find(|one| one["id"] == id);
                let Some(channel) = found else {
                    return unknown;
                };
                match (method, rest) {
                    ("GET", []) => {}
                    ("PATCH", []) => {
                        channel["rate_limit_per_user"] = body()["rate_limit_per_user"].clone();
                    }
                    ("PUT" | "DELETE", ["permissions", "42"]) => {
                        let rules = channel["permission_overwrites"].as_array_mut().unwrap();
                        rules.retain(|rule| rule["id"] != "42");
                        if method == "PUT" {
                            let mut rule = body();
                            rule["id"] = json!("42");
                            rules.push(rule);
                        }
                        return (204, Json::Null);
                    }
                    other => panic!("Pedido inesperado: {other:?}"),
                }
                (200, channel.clone())
            }
            other => panic!("Pedido inesperado: {other:?}"),
        }
    }
}

async fn server(model: Arc<Shared<Model>>) -> Discord {
    Discord::remembering(move |method: &str, path: &str, body: &str| {
        let mut model = model.lock().unwrap();
        let request = format!("{method} {path}");
        let mut forced = model.forced.iter().copied();
        let forced = forced.find(|(start, ..)| request.starts_with(start));
        match forced {
            Some((_, status, effect)) => {
                if effect {
                    model.act(method, path, body);
                }
                (status, json!({"code": 1, "message": "x"}))
            }
            None => model.act(method, path, body),
        }
    })
    .await
}

/// Discord, el almacén y los pedidos de una comunidad.
pub struct World {
    pub discord: Discord,
    pub dir: TestDir,
    pub store: Arc<ContainmentStore>,
    model: Arc<Shared<Model>>,
    pub event: u64,
    pub now: i64,
}

impl World {
    /// El canal 200 no tiene reglas. El 201 tiene una general y otra de un rol. El 299 es del
    /// equipo. Modera el rol 20 y el bot tiene el 30.
    pub async fn new(label: &str) -> Self {
        let base = VIEW | SEND | ATTACH;
        let team = Permissions::MANAGE_CHANNELS | Permissions::MANAGE_ROLES;
        let own = team | WRITING | Permissions::MANAGE_GUILD;
        let model = Model {
            channels: vec![
                text_channel(200, json!([])),
                text_channel(201, json!([rule(42, ATTACH, 0), rule(10, SEND, 0)])),
                text_channel(
                    299,
                    json!([rule(42, 0, VIEW), rule(20, VIEW, 0), rule(30, VIEW, 0)]),
                ),
            ],
            roles: vec![
                role("42", 0, base),
                role("10", 1, 0),
                role("20", 5, (team | Permissions::MANAGE_GUILD).bits()),
                role("30", 6, own.bits()),
            ],
            hooks: Some(Vec::new()),
            invites: Json::Null,
            forced: Vec::new(),
        };
        let model = Arc::new(Shared::new(model));
        let dir = TestDir::new(label);
        Self {
            discord: server(model.clone()).await,
            store: Arc::new(ContainmentStore::open(&dir, GUILD, [7; 32]).unwrap()),
            dir,
            model,
            event: 9_000_000_000_000_000_000,
            now: NOW,
        }
    }

    pub fn model(&self) -> MutexGuard<'_, Model> {
        self.model.lock().unwrap()
    }

    pub fn force(&self, start: &'static str, status: u16, effect: bool) {
        self.model().forced = vec![(start, status, effect)];
    }

    pub fn calm(&self) {
        self.model().forced.clear();
    }

    /// Cambia los permisos generales de un rol.
    pub fn grant(&self, id: &str, permissions: u64) {
        let mut model = self.model();
        let mut roles = model.roles.iter_mut();
        let role = roles.find(|role| role["id"] == id).unwrap();
        role["permissions"] = json!(permissions.to_string());
    }

    pub fn command(&self, name: &str, action: &str, options: Json) -> CommandInteraction {
        let resolved = |id: &str| json!({"id": id, "name": "x", "type": 0, "permissions": "0"});
        let ids = ["200", "201", "202", "203", "204", "299"];
        let channels: serde_json::Map<_, _> =
            ids.iter().map(|id| ((*id).into(), resolved(id))).collect();
        let options = json!([{"name": action, "type": 1, "options": options}]);
        let mut command = fake::command(name, options, json!({"channels": channels}));
        command.id = self.event.into();
        command.channel_id = 200.into();
        command
    }

    pub fn desk<'a>(&'a self, command: &'a CommandInteraction) -> Desk<'a> {
        Desk {
            http: &self.discord.http,
            command,
            guild: GUILD,
            store: &self.store,
            now: self.now,
        }
    }

    /// Envía un pedido nuevo.
    pub async fn send(&mut self, action: &str, options: Json) -> String {
        let command = self.command("canal", action, options);
        self.event += 1;
        run(&self.desk(&command)).await.unwrap_or_else(explain)
    }

    pub async fn tick(&self, now: i64) -> Vec<String> {
        self.discord.changes();
        tick(&self.discord.http, GUILD, &self.store, now).await;
        self.discord.changes()
    }

    pub async fn stage(&self, id: u32) -> Stage {
        let read = self.store.read(|book| book.ledger.find(id).unwrap().stage);
        read.await
    }

    pub async fn count(&self) -> usize {
        self.store.read(|book| book.ledger.entries().1.len()).await
    }

    /// Como al reiniciar el proceso.
    pub fn reopen(&mut self) {
        self.store = Arc::new(ContainmentStore::open(&self.dir, GUILD, [7; 32]).unwrap());
    }

    /// Una carpeta con el nombre de la copia impide guardar.
    pub fn block(&self) -> std::path::PathBuf {
        let path = self.dir.join("contencion-42.tmp");
        std::fs::create_dir(&path).unwrap();
        path
    }

    pub async fn alerts_to(&self, channel: u64) {
        let change = self.store.change(|book| {
            book.raid_alerts = Some(channel);
            book.integrity_alerts = Some(channel);
        });
        change.await.unwrap();
    }
}

pub fn channel(name: &str, id: u64) -> Json {
    json!({"name": name, "type": 7, "value": id.to_string()})
}

pub fn number(name: &str, value: i64) -> Json {
    json!({"name": name, "type": 4, "value": value})
}

pub fn flag(name: &str) -> Json {
    json!({"name": name, "type": 5, "value": true})
}

fn hour() -> Json {
    number("tiempo", 60)
}

#[test]
fn offered_terms_and_paces_are_the_accepted_ones() {
    for (_, minutes) in TERMS {
        assert!((10..=MAX_MINUTES).contains(&i64::from(*minutes)));
    }
    // Seis horas es el máximo de Discord para el modo lento.
    assert!(PACES.iter().all(|(_, pace)| (1..=21_600).contains(pace)));
}

#[tokio::test]
async fn a_lock_returns_to_the_exact_previous_rules_once_even_after_a_restart() {
    let mut world = World::new("cierre").await;
    for (task, id) in [(1, 200), (2, 201)] {
        let before = world.model().channel(id).clone();
        let text = world
            .send("bloquear", json!([hour(), channel("canal", id)]))
            .await;
        assert!(text.contains(&format!(
            "Cerré la escritura en <#{id}> hasta <t:1800003600:f>"
        )));
        assert!(text.contains(&format!("Tarea `{task}`")), "{text}");
        let (allow, deny) = world.model().general(id).unwrap();
        // Solo cambian los permisos de escritura.
        assert_eq!(deny, WRITING.bits());
        assert_eq!(allow, if id == 201 { ATTACH } else { 0 });
        let changes = world.discord.changes();
        assert_eq!(changes.len(), 1, "{changes:?}");
        assert!(changes[0].contains(&format!("104%2C%20tarea%20{task}")));
        assert!(!changes[0].contains("sample"));

        world.reopen();
        assert!(world.tick(NOW + HOUR - 1).await.is_empty());
        assert_eq!(world.tick(NOW + HOUR).await.len(), 1);
        assert_eq!(world.stage(task).await, Stage::Closed(End::Restored));
        let mut after = world.model().channel(id).clone();
        let mut before = before;
        for channel in [&mut before, &mut after] {
            let rules = channel["permission_overwrites"].as_array_mut().unwrap();
            rules.sort_by_key(|rule| rule["id"].to_string());
        }
        assert_eq!(before, after);
        assert!(world.tick(NOW + 9 * HOUR).await.is_empty());
    }
}

#[tokio::test]
async fn a_slow_mode_goes_back_to_the_previous_pace_and_an_equal_one_is_not_repeated() {
    let mut world = World::new("lento").await;
    world.model().channel(200)["rate_limit_per_user"] = json!(5);
    let options = json!([number("espera", 30), hour()]);
    let text = world.send("lento", options).await;
    assert!(
        text.contains("modo lento de 30 segundos en <#200>"),
        "{text}"
    );
    assert_eq!(world.model().channel(200)["rate_limit_per_user"], 30);
    // Un cierre es otra restricción y no la reemplaza.
    let text = world.send("bloquear", json!([hour()])).await;
    assert!(text.contains("Tarea `2`"), "{text}");
    let text = world.send("desbloquear", json!([])).await;
    assert!(
        text.contains("Tarea `1`") && text.contains("Tarea `2`"),
        "{text}"
    );
    assert_eq!(world.model().channel(200)["rate_limit_per_user"], 5);
    assert_eq!(world.model().general(200), None);
    let text = world
        .send("lento", json!([number("espera", 5), hour()]))
        .await;
    assert!(text.contains("ya está así"), "{text}");
    assert_eq!(world.count().await, 2);
}

#[tokio::test]
async fn a_later_change_is_never_overwritten_and_needs_a_person() {
    let mut world = World::new("cambio-ajeno").await;
    world.alerts_to(299).await;
    world
        .send("bloquear", json!([hour(), channel("canal", 200)]))
        .await;
    world
        .send("bloquear", json!([hour(), channel("canal", 201)]))
        .await;
    // En el primero alguien reabre en parte. En el segundo cambia otro permiso.
    world.model().channel(200)["permission_overwrites"] = json!([rule(42, SEND, 0)]);
    let other = Permissions::ADD_REACTIONS.bits();
    world.model().channel(201)["permission_overwrites"] =
        json!([rule(42, ATTACH, WRITING.bits() | other)]);
    let changes = world.tick(NOW + HOUR).await;
    assert_eq!(world.model().general(200), Some((SEND, 0)));
    // Conserva el cambio ajeno y devuelve solo lo propio.
    assert_eq!(world.model().general(201), Some((ATTACH, other)));
    assert_eq!(world.stage(1).await, Stage::Review(Why::Changed));
    assert_eq!(world.stage(2).await, Stage::Closed(End::Restored));
    let notice = changes.last().unwrap();
    assert!(
        notice.starts_with("POST /api/v10/channels/299/messages"),
        "{notice}"
    );
    assert!(
        notice.contains("necesitan una persona") && notice.contains("<#200>"),
        "{notice}"
    );
    assert!(notice.contains("\"parse\":[]"), "{notice}");
    // No insiste ni vuelve a avisar.
    assert!(world.tick(NOW + 2 * HOUR).await.is_empty());

    let text = world.send("revisar", json!([number("tarea", 1)])).await;
    assert!(text.contains("no lo voy a pisar"), "{text}");
    let text = world.send("desbloquear", json!([])).await;
    assert!(text.contains("no lo pisé"), "{text}");
    let text = world
        .send("revisar", json!([number("tarea", 1), flag("aceptar")]))
        .await;
    assert!(text.contains("Dejé el canal como está"), "{text}");
    assert_eq!(world.stage(1).await, Stage::Closed(End::Kept));
    assert_eq!(world.model().general(200), Some((SEND, 0)));
    let text = world.send("revisar", json!([])).await;
    assert!(text.contains("No hay canales restringidos"), "{text}");
    assert!(text.contains("aceptada como quedó"), "{text}");
}

#[tokio::test]
async fn a_lost_answer_is_settled_by_the_state_of_the_channel() {
    for effect in [true, false] {
        let mut world = World::new("sin-respuesta").await;
        world.force("PUT /channels/200", 500, effect);
        let text = world.send("bloquear", json!([hour()])).await;
        assert!(text.contains("no confirmó el cambio"), "{text}");
        assert_eq!(world.stage(1).await, Stage::Unconfirmed);
        world.calm();
        let text = world.send("revisar", json!([number("tarea", 1)])).await;
        assert!(text.contains("sí se aplicó") == effect, "{text}");
        world.tick(NOW + HOUR).await;
        assert_eq!(world.stage(1).await, Stage::Closed(End::Restored));
        assert_eq!(world.model().general(200), None);
    }
}

#[tokio::test]
async fn an_interrupted_restoration_is_repeated_safely() {
    for effect in [true, false] {
        let mut world = World::new("repite").await;
        world.send("bloquear", json!([hour()])).await;
        world.force("DELETE /channels/200", 502, effect);
        world.tick(NOW + HOUR).await;
        assert_eq!(world.stage(1).await, Stage::Active);
        world.calm();
        world.reopen();
        let changes = world.tick(NOW + HOUR + 60).await;
        assert_eq!(changes.len(), usize::from(!effect), "{changes:?}");
        assert_eq!(world.stage(1).await, Stage::Closed(End::Restored));
        assert_eq!(world.model().general(200), None);
    }
}

#[tokio::test]
async fn a_refused_restoration_waits_for_a_person_who_can_finish_it() {
    let mut world = World::new("rechazo").await;
    world.alerts_to(299).await;
    world.send("bloquear", json!([hour()])).await;
    world.force("DELETE /channels/200", 403, false);
    let changes = world.tick(NOW + HOUR).await;
    assert!(changes[1].contains("Revisá mis permisos"), "{changes:?}");
    assert_eq!(world.stage(1).await, Stage::Review(Why::Refused));
    assert!(world.tick(NOW + HOUR + 60).await.is_empty());
    world.calm();
    let text = world.send("desbloquear", json!([])).await;
    assert!(text.contains("volvió a como estaba antes"), "{text}");
    assert_eq!(world.model().general(200), None);
}

#[tokio::test]
async fn a_refused_restriction_leaves_nothing_pending() {
    let mut world = World::new("sin-permiso").await;
    world.force("PUT /channels/200", 403, false);
    let text = world.send("bloquear", json!([hour()])).await;
    assert!(text.contains("no me lo permitió"), "{text}");
    assert_eq!(world.stage(1).await, Stage::Closed(End::Rejected));
    world.calm();
    assert!(world.tick(NOW + HOUR).await.is_empty());
}

#[tokio::test]
async fn the_bot_never_lends_a_permission_that_the_person_lacks_in_that_channel() {
    let manage = Permissions::MANAGE_CHANNELS.bits();
    let roles = Permissions::MANAGE_ROLES.bits();
    let mut world = World::new("jerarquia").await;
    let lock = || json!([hour()]);
    let slow = || json!([number("espera", 30), hour()]);
    // Sin gestionar permisos solo puede poner modo lento.
    world.grant("20", manage);
    let text = world.send("bloquear", lock()).await;
    assert!(text.contains("**Gestionar permisos**"), "{text}");
    // El permiso del servidor no alcanza si el canal se lo quita.
    world.grant("20", manage | roles);
    world.model().channel(200)["permission_overwrites"] = json!([rule(20, 0, manage)]);
    for (action, options) in [("bloquear", lock()), ("lento", slow())] {
        let text = world.send(action, options).await;
        assert!(text.contains("te hacen falta"), "{text}");
    }
    world.model().channel(200)["permission_overwrites"] = json!([]);
    // Al bot le falta algo de lo que tiene que quitar.
    world.grant("30", roles | SEND);
    let text = world.send("bloquear", lock()).await;
    assert!(
        text.contains("me hacen falta") && text.contains("Crear hilos"),
        "{text}"
    );
    let text = world.send("lento", slow()).await;
    assert!(text.contains("me hacen falta"), "{text}");
    assert_eq!(world.count().await, 0);
    assert!(world.discord.changes().is_empty());

    // Deshacer exige lo mismo.
    world.grant("30", Permissions::all().bits());
    world.send("bloquear", lock()).await;
    world.discord.changes();
    world.grant("20", 0);
    for action in ["desbloquear", "revisar"] {
        let options = if action == "revisar" {
            json!([number("tarea", 1), flag("aceptar")])
        } else {
            json!([])
        };
        let text = world.send(action, options).await;
        assert!(text.contains("te hacen falta"), "{text}");
    }
    assert!(world.discord.changes().is_empty());
    assert_eq!(world.stage(1).await, Stage::Active);
}

#[tokio::test]
async fn a_channel_takes_one_lock_and_a_repeated_request_does_nothing() {
    let mut world = World::new("repetido").await;
    world.send("bloquear", json!([hour()])).await;
    world.model().channel(200)["permission_overwrites"] = json!([]);
    let text = world.send("bloquear", json!([hour()])).await;
    assert!(text.contains("ya tiene la tarea `1` abierta"), "{text}");
    world.event -= 2;
    let text = world.send("bloquear", json!([hour()])).await;
    assert!(text.contains("Ese pedido ya creó la tarea `1`"), "{text}");
    assert_eq!(world.discord.changes().len(), 1);
}

#[tokio::test]
async fn a_closed_channel_stays_closed_until_someone_reopens_it() {
    let mut world = World::new("cerrado").await;
    let text = world.send("cerrar", json!([])).await;
    assert!(text.contains("sin fecha de fin"), "{text}");
    assert!(world.tick(NOW + 999 * HOUR).await.is_empty());
    let text = world.send("desbloquear", json!([])).await;
    assert!(text.contains("`/canal reabrir`"), "{text}");
    let text = world.send("reabrir", json!([])).await;
    assert!(text.contains("volvió a como estaba antes"), "{text}");
    assert_eq!(world.model().general(200), None);
    let text = world.send("reabrir", json!([])).await;
    assert!(text.contains("no tiene ninguna restricción"), "{text}");
    world.send("bloquear", json!([hour()])).await;
    let text = world.send("reabrir", json!([])).await;
    assert!(text.contains("`/canal desbloquear`"), "{text}");
}

#[tokio::test]
async fn without_a_place_to_save_nothing_changes_and_the_result_is_retried() {
    let mut world = World::new("disco").await;
    let blocker = world.block();
    let text = world.send("bloquear", json!([hour()])).await;
    assert_eq!(text, crate::containment_store::FAILED);
    assert!(world.discord.changes().is_empty());
    std::fs::remove_dir(&blocker).unwrap();
    world.send("bloquear", json!([hour()])).await;
    let blocker = world.block();
    // Sin poder reservarla, tampoco se deshace.
    assert!(world.tick(NOW + HOUR).await.is_empty());
    std::fs::remove_dir(&blocker).unwrap();
    assert_eq!(world.tick(NOW + HOUR + 60).await.len(), 1);
}

#[tokio::test]
async fn a_deleted_channel_closes_its_task_and_other_places_are_refused() {
    let mut world = World::new("borrado").await;
    world.send("bloquear", json!([hour()])).await;
    world.discord.changes();
    world.model().channels.remove(0);
    let text = world.send("bloquear", json!([hour()])).await;
    assert!(text.contains("ya no existe"), "{text}");
    assert!(world.tick(NOW + HOUR).await.is_empty());
    assert_eq!(world.stage(1).await, Stage::Closed(End::Gone));

    world.model().channel(201)["type"] = json!(5);
    let slow = json!([number("espera", 30), hour(), channel("canal", 201)]);
    let text = world.send("lento", slow).await;
    assert!(text.contains("no admite"), "{text}");
    // Sin sus permisos no se puede saber qué deshacer.
    world.model().channel(201)["permission_overwrites"] = Json::Null;
    let text = world
        .send("bloquear", json!([hour(), channel("canal", 201)]))
        .await;
    assert!(
        text.contains("no es un canal que pueda restringir"),
        "{text}"
    );
    assert!(world.discord.changes().is_empty());
}

#[tokio::test]
async fn altered_requests_are_rejected_without_consulting() {
    let mut world = World::new("invalidos").await;
    let extra = json!({"name": "otra", "type": 5, "value": true});
    for (action, options) in [
        ("bloquear", json!([])),
        ("bloquear", json!([number("tiempo", 11)])),
        ("bloquear", json!([hour(), extra])),
        ("lento", json!([hour()])),
        ("lento", json!([number("espera", 7), hour()])),
        ("lento", json!([number("espera", 65_536 + 5), hour()])),
        ("cerrar", json!([hour()])),
        ("revisar", json!([flag("aceptar")])),
        ("revisar", json!([number("tarea", -1)])),
        ("bloquear", json!([hour(), channel("canal", 999)])),
        ("otra", json!([])),
    ] {
        assert_eq!(world.send(action, options).await, INVALID, "{action}");
    }
    let text = world.send("revisar", json!([number("tarea", 9)])).await;
    assert_eq!(text, UNKNOWN);
    world.now = 0;
    let text = world.send("bloquear", json!([hour()])).await;
    assert!(text.contains("La hora del equipo"), "{text}");
    assert!(world.discord.changes().is_empty());
    assert_eq!(world.count().await, 0);
}

#[tokio::test]
async fn a_failing_connection_stops_the_review_without_losing_anything() {
    let mut world = World::new("sin-red").await;
    for id in 210..216 {
        let new = text_channel(id, json!([]));
        world.model().channels.push(new);
    }
    let command = world.command("canal", "bloquear", json!([]));
    let desk = world.desk(&command);
    let scene = desk.scene().await.unwrap().unwrap();
    let measure = Measure {
        pace: None,
        due: Some(NOW + HOUR),
        grouped: true,
    };
    for id in 210..216 {
        assert!(desk.apply(&scene, ChannelId::new(id), measure).await.done);
    }
    world.force("GET /channels", 503, false);
    assert!(world.tick(NOW + HOUR).await.is_empty());
    let due = world.store.read(|book| book.ledger.due(NOW + HOUR).len());
    assert_eq!(due.await, 6);
    world.calm();
    assert_eq!(world.tick(NOW + HOUR + 60).await.len(), 6);
    let text = world.send("revisar", json!([])).await;
    assert!(
        text.contains("Terminadas hace poco") && text.contains("restaurada"),
        "{text}"
    );
}

#[tokio::test]
async fn staff_destinations_are_protected_and_never_receive_alerts_after_becoming_public() {
    let mut world = World::new("destino").await;
    world.alerts_to(299).await;
    let result = world.send("cerrar", json!([channel("canal", 299)])).await;
    assert!(result.contains("avisos del equipo"), "{result}");
    assert_eq!(world.count().await, 0);
    world.send("bloquear", json!([hour()])).await;
    world.model().channel(299)["permission_overwrites"] = json!([]);
    let changes = world.tick(NOW + HOUR).await;
    assert_eq!(changes.len(), 1);
    assert!(changes[0].starts_with("DELETE "));
    assert_eq!(world.stage(1).await, Stage::Closed(End::Restored));
}

#[tokio::test]
async fn review_pages_reach_every_open_task_and_reject_ambiguous_options() {
    let mut world = World::new("paginas").await;
    let command = world.command("canal", "bloquear", json!([]));
    let desk = world.desk(&command);
    let scene = desk.scene().await.unwrap().unwrap();
    for id in 210..216 {
        world.model().channels.push(text_channel(id, json!([])));
        assert!(
            desk.apply(
                &scene,
                ChannelId::new(id),
                Measure {
                    pace: None,
                    due: Some(NOW + HOUR),
                    grouped: true
                }
            )
            .await
            .done
        );
    }
    let first = world.send("revisar", json!([])).await;
    let last = world.send("revisar", json!([number("pagina", 2)])).await;
    assert!(first.contains("pagina:2") && first.encode_utf16().count() <= 910);
    for id in 210..216 {
        let key = format!("<#{id}>");
        assert_ne!(first.contains(&key), last.contains(&key));
    }
    for opts in [
        json!([number("pagina", 0)]),
        json!([number("tarea", 1), number("pagina", 2)]),
        json!([number("tarea", 0)]),
    ] {
        assert_eq!(world.send("revisar", opts).await, INVALID);
    }
}
