// SPDX-License-Identifier: AGPL-3.0-only
//! Un Discord simulado que recuerda los roles de cada persona, así que se comprueba cómo quedan.
use super::*;
use crate::{
    args::INVALID,
    entry_store::tests::KEY,
    fake::{self, Discord, TestDir, role},
    gateway::explain,
    role_admin,
    translate::tests::GUILD,
    verification,
};
use serde_json::{Value as Json, json};
use serenity::all::Permissions;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, MutexGuard},
};

pub const HOUR: i64 = 3600;
pub const MODERATE: u64 = Permissions::MODERATE_MEMBERS.bits();

pub struct Person {
    pub roles: Vec<u64>,
    pub pending: bool,
    pub bot: bool,
    pub joined: i64,
}

/// Lo que Discord sabe del servidor.
pub struct Model {
    pub roles: Vec<Json>,
    pub people: BTreeMap<u64, Person>,
    /// Mensajes publicados por el bot, con su cuerpo.
    pub messages: BTreeMap<u64, Json>,
    pub lists_members: bool,
    /// Respuestas forzadas: inicio del pedido, estado y si igual tuvo efecto.
    pub forced: Vec<(String, u16, bool)>,
    /// Cambia el rol 10 al quitar otro, para simular a alguien que edita en el medio.
    pub sabotage: Option<u64>,
}

impl Model {
    fn member(&self, id: u64) -> Option<Json> {
        let person = self.people.get(&id)?;
        let joined = serenity::all::Timestamp::from_unix_timestamp(person.joined).unwrap();
        let roles: Vec<_> = person.roles.iter().map(ToString::to_string).collect();
        Some(json!({
            "user": {"id": id.to_string(), "username": "sample", "bot": person.bot},
            "roles": roles, "joined_at": joined.to_string(), "deaf": false, "mute": false,
            "flags": 0, "pending": person.pending
        }))
    }

    pub fn grant(&mut self, id: u64, permissions: u64) {
        let id = json!(id.to_string());
        let role = self.roles.iter_mut().find(|role| role["id"] == id).unwrap();
        role["permissions"] = json!(permissions.to_string());
    }

    pub fn raise(&mut self, id: u64, position: u16) {
        let id = json!(id.to_string());
        let role = self.roles.iter_mut().find(|role| role["id"] == id).unwrap();
        role["position"] = json!(position);
    }

    fn act(&mut self, method: &str, path: &str, body: &str) -> (u16, Json) {
        let (path, query) = path.split_once('?').unwrap_or((path, ""));
        let parts: Vec<_> = path.trim_start_matches('/').split('/').collect();
        let number = |text: &str| text.parse::<u64>().unwrap();
        let gone = |code: u32| (404, json!({"code": code, "message": "x"}));
        match (method, parts.as_slice()) {
            ("GET", ["guilds", "42"]) => (200, fake::guild(&self.roles)),
            ("GET", ["guilds", "42", "members"]) if !self.lists_members => {
                (403, json!({"code": 50001, "message": "x"}))
            }
            ("GET", ["guilds", "42", "members"]) => {
                let after = query.split('&').find_map(|q| q.strip_prefix("after="));
                let after = after.map_or(0, number);
                let ids = self.people.range(after + 1..).map(|(id, _)| *id);
                let page: Vec<_> = ids.take(1000).filter_map(|id| self.member(id)).collect();
                (200, json!(page))
            }
            ("GET", ["guilds", "42", "members", id]) => match self.member(number(id)) {
                Some(member) => (200, member),
                None => gone(10007),
            },
            (_, ["guilds", "42", "members", id, "roles", role]) => {
                let role = number(role);
                let Some(person) = self.people.get_mut(&number(id)) else {
                    return gone(10007);
                };
                person.roles.retain(|own| *own != role);
                if method == "PUT" {
                    person.roles.push(role);
                } else if let Some(permissions) = self.sabotage.take() {
                    self.grant(10, permissions);
                }
                (204, Json::Null)
            }
            ("GET", ["channels", id]) => (
                200,
                json!({
                    "id": id, "type": 0, "name": "roles", "position": 1, "guild_id": "42",
                    "permission_overwrites": [], "rate_limit_per_user": 0
                }),
            ),
            ("POST", ["channels", _, "messages"]) => {
                let id = 500 + self.messages.len() as u64;
                self.messages
                    .insert(id, serde_json::from_str(body).unwrap());
                let mut message = fake::message();
                message["id"] = json!(id.to_string());
                (200, message)
            }
            ("PATCH", ["channels", _, "messages", id]) => {
                if !self.messages.contains_key(&number(id)) {
                    return gone(10008);
                }
                self.messages
                    .insert(number(id), serde_json::from_str(body).unwrap());
                (200, fake::message())
            }
            ("DELETE", ["channels", _, "messages", id]) => {
                match self.messages.remove(&number(id)) {
                    Some(_) => (204, Json::Null),
                    None => gone(10008),
                }
            }
            // Respuestas a la interacción.
            ("POST", ["interactions", ..]) => (204, Json::Null),
            ("PATCH", ["webhooks", ..]) => (200, fake::message()),
            other => panic!("Pedido inesperado: {other:?}"),
        }
    }
}

/// Discord, el almacén y los pedidos de una comunidad.
pub struct World {
    pub discord: Discord,
    pub dir: TestDir,
    pub store: Arc<EntryStore>,
    model: Arc<Mutex<Model>>,
    pub event: u64,
    pub now: i64,
}

pub fn person(roles: &[u64]) -> Person {
    Person {
        roles: roles.to_vec(),
        pending: false,
        bot: false,
        joined: NOW - 30 * 24 * HOUR,
    }
}

pub const NOW: i64 = 1_800_000_000;

impl World {
    /// Los roles 10 a 13 se pueden repartir. Administra el rol 20 y el bot tiene el 30.
    pub async fn new(label: &str) -> Self {
        let write = Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES;
        let team =
            Permissions::MANAGE_ROLES | Permissions::MANAGE_GUILD | Permissions::MODERATE_MEMBERS;
        let mut roles = vec![
            role("42", 0, write.bits()),
            role("20", 5, team.bits()),
            role("30", 6, Permissions::MANAGE_ROLES.bits()),
        ];
        roles.extend(["10", "11", "12", "13"].map(|id| role(id, 1, 0)));
        let mut people = BTreeMap::new();
        people.insert(101, person(&[30]));
        people.insert(104, person(&[20]));
        for id in [300, 301, 302] {
            people.insert(id, person(&[]));
        }
        let model = Arc::new(Mutex::new(Model {
            roles,
            people,
            messages: BTreeMap::new(),
            lists_members: true,
            forced: Vec::new(),
            sabotage: None,
        }));
        let shared = model.clone();
        let discord = Discord::remembering(move |method: &str, path: &str, body: &str| {
            let mut model = shared.lock().unwrap();
            let request = format!("{method} {path}");
            let forced = model.forced.iter().find(|f| request.starts_with(&f.0));
            match forced.map(|(_, status, effect)| (*status, *effect)) {
                Some((status, effect)) => {
                    if effect {
                        model.act(method, path, body);
                    }
                    (status, json!({"code": 1, "message": "x"}))
                }
                None => model.act(method, path, body),
            }
        })
        .await;
        let dir = TestDir::new(label);
        let store = Arc::new(EntryStore::open(&dir, GUILD, KEY).unwrap());
        Self {
            discord,
            dir,
            store,
            model,
            event: 1000,
            now: NOW,
        }
    }

    pub fn model(&self) -> MutexGuard<'_, Model> {
        self.model.lock().unwrap()
    }

    pub fn force(&self, request: &str, status: u16, effect: bool) {
        self.model().forced = vec![(request.into(), status, effect)];
    }

    pub fn calm(&self) {
        self.model().forced.clear();
    }

    pub fn held(&self, id: u64) -> Vec<u64> {
        let mut roles = self.model().people[&id].roles.clone();
        roles.sort_unstable();
        roles
    }

    /// Un reinicio: solo queda lo que llegó al disco.
    pub fn reopen(&mut self) {
        self.store = Arc::new(EntryStore::open(&self.dir, GUILD, KEY).unwrap());
    }

    pub fn block_disk(&self) -> std::path::PathBuf {
        let path = self.dir.join("ingreso-42.tmp");
        std::fs::create_dir(&path).unwrap();
        path
    }

    pub fn place(&self) -> Place<'_> {
        Place {
            http: &self.discord.http,
            guild: GUILD,
            store: &self.store,
            own: UserId::new(101),
            now: self.now,
        }
    }

    pub async fn send(&mut self, name: &str, action: &str, options: Json) -> String {
        self.send_as(104, name, action, options).await
    }

    pub async fn send_as(&mut self, user: u64, name: &str, action: &str, options: Json) -> String {
        self.event += 1;
        let mut users = serde_json::Map::new();
        let mut roles = serde_json::Map::new();
        for option in options.as_array().unwrap() {
            let id = option["value"].as_str().unwrap_or_default().to_owned();
            match option["type"].as_u64() {
                Some(6) => {
                    users.insert(id.clone(), json!({"id": id, "username": "sample"}));
                }
                Some(8) => {
                    roles.insert(id.clone(), role(&id, 1, 0));
                }
                _ => {}
            }
        }
        let order = json!([{"name": action, "type": 1, "options": options}]);
        let resolved = json!({"users": users, "roles": roles});
        let mut command = fake::command(name, order, resolved);
        command.id = self.event.into();
        command.user.id = UserId::new(user);
        command.channel_id = 200.into();
        let held = self.model().people.get(&user).map(|p| p.roles.clone());
        let held = held.unwrap_or_default().into_iter().map(RoleId::new);
        command.member.as_mut().unwrap().roles = held.collect();
        let http = &self.discord.http;
        let (store, now) = (&*self.store, self.now);
        let result = if name == "roles" {
            let desk = role_admin::Desk {
                http,
                command: &command,
                guild: GUILD,
                store,
                now,
            };
            Box::pin(role_admin::run(&desk)).await
        } else {
            let desk = verification::Desk {
                http,
                command: &command,
                guild: GUILD,
                store,
                containment: None,
                now,
            };
            Box::pin(verification::run(&desk)).await
        };
        let text = result.unwrap_or_else(explain);
        assert!(text.encode_utf16().count() <= 910, "{text}");
        assert!(!text.contains(INVALID), "{action}");
        text
    }

    /// Panel de botones con esos roles. Devuelve su número.
    pub async fn panel(&mut self, kind: &str, roles: &[u64]) -> u32 {
        let mut options = vec![text("texto", "Elegí")];
        options.extend(some_roles(roles));
        let answer = self.send("roles", kind, json!(options)).await;
        assert!(answer.contains("Publiqué el panel"), "{answer}");
        self.store.read(|book| book.catalog.parts().last).await
    }

    /// Pulsa lo que muestra ahora el mensaje de un panel.
    pub async fn press(&self, user: u64, panel: u32, role: u64) -> String {
        let read = self.store.read(|book| {
            let panel = book.catalog.panel(panel).unwrap();
            let id = pick_id(panel, RoleId::new(role));
            (id, panel.message.unwrap_or(500))
        });
        let (id, message) = read.await;
        self.click(&button(user, &id, None, message)).await
    }

    pub async fn click(&self, button: &ComponentInteraction) -> String {
        let place = self.place();
        let result = match pressed(button).unwrap() {
            Press::Old(role) => place.pick(button, None, role).await,
            Press::Pick {
                panel,
                version,
                role,
            } => {
                place
                    .pick(button, Some((panel, version)), role.unwrap())
                    .await
            }
            Press::Clear { panel, version } => place.clear(button, (panel, version)).await,
            Press::Accept { .. } => panic!("Eso lo prueba la verificación"),
        };
        result.unwrap_or_else(explain)
    }

    pub async fn stage(&self, id: u32) -> Stage {
        self.store
            .read(|book| book.loans.find(id).unwrap().stage)
            .await
    }

    pub async fn tick(&self) {
        Box::pin(tick(&self.discord.http, GUILD, &self.store, self.now)).await;
    }

    pub async fn lend(&mut self, user: u64, role: u64) -> String {
        let options = json!([
            user_option(user),
            role_option("rol", role),
            number("tiempo", 60)
        ]);
        self.send("roles", "temporal", options).await
    }
}

pub fn text(name: &str, value: &str) -> Json {
    json!({"name": name, "type": 3, "value": value})
}

pub fn number(name: &str, value: i64) -> Json {
    json!({"name": name, "type": 4, "value": value})
}

pub fn flag(name: &str, value: bool) -> Json {
    json!({"name": name, "type": 5, "value": value})
}

pub fn user_option(id: u64) -> Json {
    json!({"name": "persona", "type": 6, "value": id.to_string()})
}

pub fn role_option(name: &str, id: u64) -> Json {
    json!({"name": name, "type": 8, "value": id.to_string()})
}

pub fn some_roles(roles: &[u64]) -> Vec<Json> {
    let all = roles.iter().enumerate();
    all.map(|(index, id)| role_option(&format!("rol{}", index + 1), *id))
        .collect()
}

/// Pulsación de una persona. Con `values` es una lista.
pub fn button(user: u64, id: &str, values: Option<Json>, message: u64) -> ComponentInteraction {
    let mut data = json!({"custom_id": id, "component_type": 2});
    if let Some(values) = values {
        data = json!({"custom_id": id, "component_type": 3, "values": values});
    }
    let mut member = fake::member(&user.to_string(), "42");
    member["roles"] = json!([]);
    member["permissions"] = json!("0");
    let mut shown = fake::message();
    shown["id"] = json!(message.to_string());
    serde_json::from_value(json!({
        "type": 3, "id": "9000000000000000001", "application_id": "101", "guild_id": "42",
        "channel_id": "200", "data": data, "member": member, "message": shown,
        "app_permissions": "8", "token": "test-only", "version": 1, "locale": "es-ES",
        "entitlements": [], "attachment_size_limit": 10485760
    }))
    .unwrap()
}

#[test]
fn only_known_components_are_understood() {
    let parse = |id: &str, values| pressed(&button(300, id, values, 500));
    assert_eq!(parse("rol:10", None), Some(Press::Old(RoleId::new(10))));
    let pick = |role: Option<u64>| Press::Pick {
        panel: 1,
        version: 2,
        role: role.map(RoleId::new),
    };
    assert_eq!(parse("rp:1:2:10", None), Some(pick(Some(10))));
    assert_eq!(parse("rm:1:2", Some(json!(["10"]))), Some(pick(Some(10))));
    assert_eq!(parse("rm:1:2", Some(json!([]))), Some(pick(None)));
    assert_eq!(parse("ver:3", None), Some(Press::Accept { version: 3 }));
    for (id, values) in [
        ("rol:0", None),
        ("rol:10", Some(json!(["10"]))),
        ("rp:1:2:0", None),
        ("rp:1:2", None),
        ("rp:-1:2:10", None),
        ("rm:1:2", None),
        ("rm:1:2", Some(json!(["10", "11"]))),
        ("rm:1:2", Some(json!(["x"]))),
        ("ver:", None),
        ("otro:1", None),
    ] {
        assert_eq!(parse(id, values), None, "{id}");
    }
}

#[tokio::test]
async fn simultaneous_presses_never_exceed_the_maximum_nor_leave_two_incompatible_roles() {
    let mut world = World::new("simultaneas").await;
    let panel = world.panel("panel", &[10, 11, 12]).await;
    let one = json!([number("panel", 1), number("cantidad", 1)]);
    world.send("roles", "maximo", one).await;
    let (a, b) = tokio::join!(world.press(300, panel, 10), world.press(300, panel, 12));
    assert_eq!(world.held(300).len(), 1, "{a} {b}");
    assert!([&a, &b].iter().any(|text| text.contains(BUSY)), "{a} {b}");

    let none = json!([number("panel", 1), number("cantidad", 0)]);
    world.send("roles", "maximo", none).await;
    let group = json!(some_roles(&[10, 11]));
    world.send("roles", "exclusivos", group).await;
    let (a, b) = tokio::join!(world.press(301, panel, 10), world.press(301, panel, 11));
    assert_eq!(world.held(301).len(), 1, "{a} {b}");
    // Otra persona no espera.
    let (a, b) = tokio::join!(world.press(301, panel, 12), world.press(302, panel, 12));
    assert!(a.contains("Te di") && b.contains("Te di"), "{a} {b}");
}

#[tokio::test]
async fn a_replacement_removes_first_and_stops_at_any_failure() {
    let mut world = World::new("reemplazo").await;
    let panel = world.panel("panel", &[10, 11]).await;
    let group = json!(some_roles(&[10, 11]));
    world.send("roles", "exclusivos", group).await;
    world.press(300, panel, 11).await;
    world.discord.changes();
    let text = world.press(300, panel, 10).await;
    assert!(
        text.contains("Te di el rol <@&10>. Quité <@&11>."),
        "{text}"
    );
    let changes = world.discord.changes();
    assert!(changes[0].starts_with("DELETE") && changes[1].starts_with("PUT"));

    // Discord no deja quitar: no se entrega nada.
    world.force("DELETE", 403, false);
    let text = world.press(300, panel, 11).await;
    assert!(text.contains("no me dejó quitar"), "{text}");
    assert_eq!(world.held(300), [10]);
    // Quita, pero no deja entregar: se dice lo que pasó.
    world.force("PUT", 403, false);
    let text = world.press(300, panel, 11).await;
    assert!(
        text.contains("no me dejó entregar") && text.contains("Quité <@&10>"),
        "{text}"
    );
    assert_eq!(world.held(300), [0; 0]);
    world.calm();

    // El rol recibió permisos entre los dos pasos.
    world.press(301, panel, 11).await;
    world.model().sabotage = Some(MODERATE);
    let text = world.press(301, panel, 10).await;
    assert!(text.contains("permisos de moderación"), "{text}");
    assert_eq!(world.held(301), [0; 0]);
}

#[tokio::test]
async fn an_uncertain_answer_keeps_the_person_waiting() {
    let mut world = World::new("incierta").await;
    let panel = world.panel("panel", &[10, 11]).await;
    world.force("PUT", 500, true);
    let text = world.press(300, panel, 10).await;
    assert!(text.contains("no confirmó"), "{text}");
    world.calm();
    let text = world.press(300, panel, 11).await;
    assert!(text.contains(BUSY), "{text}");
    assert_eq!(world.held(300), [10]);
}

#[tokio::test]
async fn a_role_that_became_powerful_or_rose_is_blocked_when_pressed() {
    let mut world = World::new("escalado").await;
    let panel = world.panel("panel", &[10, 11]).await;
    world.model().grant(10, MODERATE);
    world.model().raise(11, 9);
    world.discord.changes();
    let text = world.press(300, panel, 10).await;
    assert!(text.contains("permisos de moderación"), "{text}");
    let text = world.press(300, panel, 11).await;
    assert!(text.contains("por encima del mío"), "{text}");
    // Un panel anterior a esta versión respeta lo mismo.
    let text = world.click(&button(300, "rol:10", None, 7)).await;
    assert!(text.contains("permisos de moderación"), "{text}");
    assert!(world.discord.changes().is_empty());
    // Sin el permiso general tampoco se intenta.
    world.model().grant(10, 0);
    world.model().grant(30, 0);
    let text = world.press(300, panel, 10).await;
    assert!(text.contains("Gestionar roles"), "{text}");
    assert!(world.discord.changes().is_empty());
}

#[tokio::test]
async fn an_older_panel_still_works_and_follows_the_new_rules() {
    let mut world = World::new("anterior").await;
    let old = |role: u64| button(300, &format!("rol:{role}"), None, 7);
    assert!(world.click(&old(10)).await.contains("Te di el rol <@&10>"));
    assert!(
        world
            .click(&old(10))
            .await
            .contains("Te quité el rol <@&10>")
    );
    let group = json!(some_roles(&[10, 11]));
    world.send("roles", "exclusivos", group).await;
    world.click(&old(10)).await;
    world.click(&old(11)).await;
    assert_eq!(world.held(300), [11]);
}

#[tokio::test]
async fn requirements_screening_and_the_menu_are_respected() {
    let mut world = World::new("lista").await;
    let panel = world.panel("menu", &[10, 11, 12]).await;
    let needs = json!([role_option("rol", 10), role_option("pide", 11)]);
    world.send("roles", "requisitos", needs).await;
    let text = world.press(300, panel, 10).await;
    assert!(text.contains("Falta <@&11>"), "{text}");
    world.model().people.get_mut(&300).unwrap().pending = true;
    let text = world.press(300, panel, 11).await;
    assert_eq!(text, SCREENING);
    world.model().people.get_mut(&300).unwrap().pending = false;
    let menu = button(300, "rm:1:1", Some(json!(["11"])), 500);
    assert!(world.click(&menu).await.contains("Te di"));
    world.press(300, panel, 10).await;
    // Un rol de otro lugar no se toca.
    world.model().people.get_mut(&300).unwrap().roles.push(13);
    let clear = button(300, "rq:1:1", None, 500);
    let text = world.click(&clear).await;
    assert_eq!(text.matches("Te quité").count(), 2, "{text}");
    assert_eq!(world.held(300), [13]);
    // Un rol que nunca estuvo en ese panel no se entrega.
    let text = world.click(&button(300, "rp:1:1:13", None, 500)).await;
    assert_eq!(text, OUTDATED);
}

#[tokio::test]
async fn an_expiration_during_an_outage_is_resolved_once_even_if_the_first_try_is_uncertain() {
    let mut world = World::new("vencimiento").await;
    let text = world.lend(300, 10).await;
    assert!(text.contains("Tarea `1`"), "{text}");
    world.tick().await;
    assert_eq!(world.held(300), [10]);
    // El bot estuvo apagado hasta después del plazo.
    world.now += 5 * HOUR;
    world.reopen();
    world.discord.changes();
    world.force("DELETE", 500, true);
    world.tick().await;
    assert_eq!(world.stage(1).await, Stage::Active);
    world.calm();
    world.reopen();
    // Ya no lo tiene, así que no vuelve a pedirlo.
    world.tick().await;
    assert_eq!(world.stage(1).await, Stage::Closed(End::Removed));
    world.tick().await;
    let changes = world.discord.changes();
    assert_eq!(changes.len(), 1, "{changes:?}");

    // Sin efecto la primera vez, se repite una sola vez.
    world.lend(301, 10).await;
    world.now += 2 * HOUR;
    world.force("DELETE", 500, false);
    world.tick().await;
    world.calm();
    world.reopen();
    world.tick().await;
    assert_eq!(world.stage(2).await, Stage::Closed(End::Taken));
    assert_eq!(world.held(301), [0; 0]);
}

#[tokio::test]
async fn nothing_is_confirmed_or_done_with_a_full_disk() {
    let mut world = World::new("lleno").await;
    let panel = world.panel("panel", &[10]).await;
    world.lend(300, 11).await;
    world.discord.changes();
    let blocker = world.block_disk();
    for text in [
        world.lend(301, 10).await,
        world
            .send("roles", "exclusivos", json!(some_roles(&[10, 11])))
            .await,
        world
            .send(
                "roles",
                "panel",
                json!([text("texto", "x"), role_option("rol1", 10)]),
            )
            .await,
        world
            .send("roles", "eliminar", json!([number("panel", 1)]))
            .await,
        world
            .send("roles", "vencer", json!([number("tarea", 1)]))
            .await,
    ] {
        assert!(text.contains("No pude guardar"), "{text}");
    }
    world.now += 2 * HOUR;
    world.tick().await;
    assert!(world.discord.changes().is_empty());
    assert_eq!(world.held(300), [11]);
    std::fs::remove_dir(blocker).unwrap();
    world.reopen();
    assert!(world.store.read(|b| b.catalog.panel(panel).is_some()).await);
    world.tick().await;
    assert_eq!(world.held(300), [0; 0]);
}

#[tokio::test]
async fn a_known_removal_cancels_the_task_and_a_late_notice_does_not() {
    let mut world = World::new("quitado").await;
    world.lend(300, 10).await;
    let ana = UserId::new(300);
    // Un aviso anterior a la entrega, que llega tarde.
    world.place().watch(ana, &[]).await;
    assert_eq!(world.stage(1).await, Stage::Active);
    world.model().people.get_mut(&300).unwrap().roles.clear();
    world.place().watch(ana, &[]).await;
    assert_eq!(world.stage(1).await, Stage::Closed(End::Removed));
    // Si después lo dan a mano, el bot no lo quita.
    world.model().people.get_mut(&300).unwrap().roles.push(10);
    world.now += 2 * HOUR;
    world.tick().await;
    assert_eq!(world.held(300), [10]);
}

#[tokio::test]
async fn whoever_left_or_came_back_has_no_pending_task() {
    let mut world = World::new("salida").await;
    for user in [300, 301] {
        world.lend(user, 10).await;
    }
    world.now += 2 * HOUR;
    world.model().people.remove(&300);
    // Volvió a entrar y alguien le dio el rol a mano.
    world.model().people.get_mut(&301).unwrap().joined = world.now - 600;
    world.discord.changes();
    world.tick().await;
    assert!(world.store.read(|b| b.loans.entries().1.is_empty()).await);
    assert!(world.discord.changes().is_empty());
    assert_eq!(world.held(301), [10]);
}
