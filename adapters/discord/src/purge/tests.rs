// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::{
    fake::{self, Discord, role},
    settings::Settings,
    translate::tests::GUILD,
};
use serde_json::json;
use std::sync::{Arc, Mutex};

/// Posterior a todos los mensajes simulados.
const NOW: u64 = 9_000_000_000_000_000_000;
const NEEDED: Permissions = Permissions::VIEW_CHANNEL
    .union(Permissions::READ_MESSAGE_HISTORY)
    .union(Permissions::MANAGE_MESSAGES);

struct Model {
    messages: Vec<Value>,
    actor: Permissions,
    bot: Permissions,
    kind: u8,
    flags: Value,
    deletion: u16,
    /// Direcciones consultadas.
    seen: Vec<String>,
}

struct World {
    model: Arc<Mutex<Model>>,
    discord: Discord,
    plans: Plans,
    store: Store,
    history: Option<HistoryStore>,
    next: u64,
}

fn seconds(age: i64) -> String {
    let at = Timestamp::now().unix_timestamp() - age;
    Timestamp::from_unix_timestamp(at).unwrap().to_string()
}

/// Un mensaje de la persona 300, con la antigüedad en segundos.
fn message(id: u64, age: i64) -> Value {
    let mut message = fake::message();
    message["id"] = json!(id.to_string());
    message["author"] = json!({"id": "300", "username": "sample"});
    message["timestamp"] = json!(seconds(age));
    message["content"] = json!("hola");
    message
}

fn with(mut message: Value, key: &str, value: Value) -> Value {
    message[key] = value;
    message
}

fn answer(model: &mut Model, method: &str, path: &str) -> (u16, Value) {
    model.seen.push(format!("{method} {path}"));
    if method != "GET" {
        return (model.deletion, json!({"code": 0, "message": "error"}));
    }
    if let Some(query) = path.strip_prefix("/channels/102/messages?") {
        let before: u64 = query
            .split('&')
            .find_map(|part| part.strip_prefix("before="))
            .unwrap()
            .parse()
            .unwrap();
        let mut page: Vec<_> = model.messages.clone();
        let id = |message: &Value| message["id"].as_str().unwrap().parse::<u64>().unwrap();
        page.retain(|message| id(message) < before);
        page.sort_by_key(|message| std::cmp::Reverse(id(message)));
        page.truncate(100);
        return (200, json!(page));
    }
    match path {
        "/channels/102" => (
            200,
            json!({
                "id": "102", "type": model.kind, "name": "canal", "position": 0,
                "guild_id": "42", "permission_overwrites": []
            }),
        ),
        "/guilds/42" => (
            200,
            fake::guild(&[
                role("42", 0, 0),
                role("20", 1, model.actor.bits()),
                role("30", 2, model.bot.bits()),
            ]),
        ),
        "/oauth2/applications/@me" => (200, json!({"id": "101", "flags": model.flags})),
        "/guilds/42/members/101" => (200, fake::member("101", "30")),
        _ if path.starts_with("/guilds/42/members/") => {
            let id = path.rsplit('/').next().unwrap();
            (200, fake::member(id, "20"))
        }
        _ => (404, json!({"code": 0, "message": "error"})),
    }
}

impl World {
    async fn new(messages: Vec<Value>) -> Self {
        let model = Arc::new(Mutex::new(Model {
            messages,
            actor: NEEDED,
            bot: NEEDED,
            kind: 0,
            flags: json!(MESSAGE_CONTENT_LIMITED),
            deletion: 204,
            seen: Vec::new(),
        }));
        let shared = model.clone();
        let respond =
            move |method: &str, path: &str| answer(&mut shared.lock().unwrap(), method, path);
        Self {
            model,
            discord: Discord::start(respond).await,
            plans: Plans::default(),
            store: Store::fixed(Settings::default()),
            history: None,
            next: NOW,
        }
    }

    fn model(&self) -> std::sync::MutexGuard<'_, Model> {
        self.model.lock().unwrap()
    }

    async fn send_as(
        &self,
        id: u64,
        user: u64,
        channel: u64,
        action: &str,
        options: Value,
    ) -> String {
        let options = json!([{"type": 1, "name": action, "options": options}]);
        let resolved = json!({"users": {"300": {"id": "300", "username": "ana"}}});
        let mut command = fake::command("purga", options, resolved);
        command.id = id.into();
        command.user.id = UserId::new(user);
        command.channel_id = ChannelId::new(channel);
        let desk = Desk {
            http: &self.discord.http,
            command: &command,
            guild: GUILD,
            store: &self.store,
            history: self.history.as_ref(),
            plans: &self.plans,
        };
        run(&desk).await.unwrap_or_else(crate::gateway::explain)
    }

    async fn send(&mut self, action: &str, options: Value) -> String {
        self.next += 1;
        self.send_as(self.next, 104, 102, action, options).await
    }

    /// Mensajes de cada borrado confirmado.
    fn deleted(&self) -> Vec<String> {
        self.discord.changes()
    }
}

fn number(name: &str, value: i64) -> Value {
    json!({"type": 4, "name": name, "value": value})
}

fn flag(name: &str) -> Value {
    json!({"type": 5, "name": name, "value": true})
}

fn person() -> Value {
    json!({"type": 6, "name": "persona", "value": "300"})
}

fn ids(body: &str) -> Vec<u64> {
    let start = body.find('{').unwrap();
    let end = body.rfind('}').unwrap();
    let body: Value = serde_json::from_str(&body[start..=end]).unwrap();
    let ids = body["messages"].as_array().unwrap().iter();
    ids.map(|id| id.as_str().unwrap().parse().unwrap())
        .collect()
}

#[tokio::test]
async fn only_the_reviewed_set_is_deleted_and_only_once() {
    let mut world = World::new(vec![message(10, 60), message(11, 50), message(12, 40)]).await;
    let text = world.send("prever", json!([])).await;
    assert!(text.contains("Borraría · 3 mensajes"), "{text}");
    assert!(world.deleted().is_empty());
    // Lo que llega después de la vista previa no entra.
    world.model().messages.push(message(13, 0));
    let text = world.send("ejecutar", json!([])).await;
    assert!(text.contains("Borraste 3 mensajes"), "{text}");
    let deleted = world.deleted();
    assert_eq!(deleted.len(), 1);
    assert_eq!(ids(&deleted[0]), [12, 11, 10]);
    let text = world.send("ejecutar", json!([])).await;
    assert_eq!(text, NO_PREVIEW);
    assert!(world.deleted().is_empty());
}

#[tokio::test]
async fn an_expired_late_or_foreign_confirmation_deletes_nothing() {
    let world = World::new(vec![message(10, 60), message(11, 50)]).await;
    let preview = async |id| world.send_as(id, 104, 102, "prever", json!([])).await;
    let execute = async |id, user, channel| {
        world
            .send_as(id, user, channel, "ejecutar", json!([]))
            .await
    };
    preview(NOW + 10).await;
    // Repetido o anterior a la vista, de otra persona y en otro canal.
    for (id, user, channel) in [
        (NOW + 10, 104, 102),
        (NOW + 9, 104, 102),
        (NOW + 11, 105, 102),
        (NOW + 11, 104, 103),
    ] {
        assert_eq!(execute(id, user, channel).await, NO_PREVIEW);
    }
    // Una vista previa atrasada no reemplaza a la vigente.
    let text = preview(NOW + 8).await;
    assert!(text.contains("anterior o repetido"), "{text}");
    world.plans.expire();
    assert_eq!(execute(NOW + 12, 104, 102).await, NO_PREVIEW);
    assert!(world.deleted().is_empty());
    // Una consulta nueva que falla también deja sin efecto la anterior.
    preview(NOW + 20).await;
    let text = world
        .send_as(NOW + 21, 104, 102, "autor", json!([person()]))
        .await;
    assert!(text.contains("de <@300>"), "{text}");
    world.model().actor = Permissions::VIEW_CHANNEL;
    assert_eq!(preview(NOW + 22).await, NOT_ALLOWED);
    world.model().actor = NEEDED;
    assert_eq!(execute(NOW + 23, 104, 102).await, NO_PREVIEW);
    assert!(world.deleted().is_empty());
}

#[tokio::test]
async fn permissions_and_the_pause_are_checked_again_before_deleting() {
    for lost in [
        Permissions::VIEW_CHANNEL,
        Permissions::READ_MESSAGE_HISTORY,
        Permissions::MANAGE_MESSAGES,
    ] {
        for (from_bot, reason) in [(false, NOT_ALLOWED), (true, BOT_LACKS)] {
            let mut world = World::new(vec![message(10, 60)]).await;
            world.send("prever", json!([])).await;
            let rest = NEEDED - lost;
            if from_bot {
                world.model().bot = rest;
            } else {
                world.model().actor = rest;
            }
            assert_eq!(world.send("ejecutar", json!([])).await, reason);
            assert_eq!(world.send("prever", json!([])).await, reason);
            assert!(world.deleted().is_empty());
        }
    }
    let mut world = World::new(vec![message(10, 60)]).await;
    world.send("prever", json!([])).await;
    let mut settings = Settings::default();
    settings.modules.set(Module::Moderation, false);
    world.store = Store::fixed(settings);
    assert_eq!(world.send("ejecutar", json!([])).await, PAUSED);
    world.model().kind = 13;
    assert_eq!(world.send("prever", json!([])).await, NOT_HERE);
    assert!(world.deleted().is_empty());
}

#[tokio::test]
async fn without_message_content_only_two_filters_stop_working() {
    let link = with(
        message(10, 60),
        "content",
        json!("mirá HTTPS://example.org"),
    );
    let file = with(
        message(11, 50),
        "attachments",
        json!([{
            "id": "1", "filename": "a.txt", "size": 1, "url": "https://example.org/a",
            "proxy_url": "https://example.org/a"
        }]),
    );
    let mut world = World::new(vec![link, file, message(12, 40)]).await;
    for (flags, reason) in [(json!(0), NO_CONTENT), (Value::Null, UNKNOWN_CONTENT)] {
        world.model().flags = flags;
        for (action, options) in [
            ("enlaces", json!([])),
            ("adjuntos", json!([])),
            ("prever", json!([flag("enlaces"), person()])),
        ] {
            world.model().seen.clear();
            assert_eq!(world.send(action, options).await, reason);
            let looked = world
                .model()
                .seen
                .iter()
                .any(|path| path.contains("/messages"));
            assert!(!looked);
        }
        for (action, options) in [
            ("autor", json!([person()])),
            ("intervalo", json!([number("desde", 5)])),
            ("prever", json!([])),
        ] {
            let text = world.send(action, options).await;
            assert!(text.contains("Borraría · 3 mensajes"), "{text}");
        }
        let text = world.send("bots", json!([])).await;
        assert!(text.contains("Borraría · ninguno"), "{text}");
    }
    for flags in [MESSAGE_CONTENT, MESSAGE_CONTENT_LIMITED] {
        world.model().flags = json!(flags);
        for (action, id) in [("enlaces", 10), ("adjuntos", 11)] {
            let text = world.send(action, json!([])).await;
            assert!(text.contains("Borraría · 1 mensaje,"), "{text}");
            // El contenido no aparece en la respuesta.
            assert!(!text.contains("example"), "{text}");
            world.send("ejecutar", json!([])).await;
            let deleted = world.deleted();
            assert!(
                deleted[0].contains(&format!("/messages/{id} ")),
                "{deleted:?}"
            );
        }
    }
}

#[tokio::test]
async fn every_discard_has_a_reason() {
    let old = 14 * 24 * 60 * 60 - 60;
    let bot = with(
        message(14, 40),
        "author",
        json!({"id": "9", "username": "b", "bot": true}),
    );
    let hook = with(message(15, 40), "webhook_id", json!("7"));
    let messages = vec![
        message(8, old),
        with(message(11, 60), "pinned", json!(true)),
        with(message(12, 50), "type", json!(21)),
        with(message(13, 45), "content", json!("")),
        bot,
        hook,
    ];
    let mut world = World::new(messages).await;
    let text = world.send("prever", json!([])).await;
    for part in [
        "Borraría · 3 mensajes",
        "1 fijados",
        "1 con casi 14 días",
        "1 de sistema",
    ] {
        assert!(text.contains(part), "{text}");
    }
    assert!(!text.contains("sin datos"), "{text}");
    let text = world.send("enlaces", json!([])).await;
    assert!(
        text.contains("1 sin datos para comprobar el filtro"),
        "{text}"
    );
    world.send("bots", json!([])).await;
    world.send("ejecutar", json!([])).await;
    assert_eq!(ids(&world.deleted()[0]), [15, 14]);
}

#[tokio::test]
async fn the_search_is_limited_and_filters_can_be_combined() {
    // Solo los más viejos son de la persona buscada.
    let messages = (0..700_u64).map(|step| {
        let author = if step < 250 { "300" } else { "301" };
        let author = json!({"id": author, "username": "sample"});
        with(message(1000 + step, 7000 - step as i64), "author", author)
    });
    let mut world = World::new(messages.collect()).await;
    let text = world.send("autor", json!([person()])).await;
    assert!(text.contains("Revisé · 500 mensajes"), "{text}");
    assert!(text.contains("Llegué al máximo de 500"), "{text}");
    assert!(text.contains("Borraría · 50 mensajes"), "{text}");
    let pages = |world: &World| {
        let model = world.model();
        model
            .seen
            .iter()
            .filter(|path| path.contains("/messages?"))
            .count()
    };
    assert_eq!(pages(&world), 5);
    world.model().seen.clear();
    let text = world.send("prever", json!([])).await;
    assert!(text.contains("Borraría · 100 mensajes"), "{text}");
    assert!(text.contains("Puede haber más"), "{text}");
    assert_eq!(pages(&world), 1);
    let span = json!([
        person(),
        number("desde", 200),
        number("hasta", 113),
        number("cantidad", 7)
    ]);
    let text = world.send("prever", span).await;
    assert!(text.contains("Borraría · 7 mensajes"), "{text}");
    world.send("ejecutar", json!([])).await;
    let deleted = ids(&world.deleted()[0]);
    // Ninguno es más reciente que hace 113 minutos, o 6780 segundos.
    assert!(deleted.iter().all(|id| *id <= 1221), "{deleted:?}");
    assert_eq!(deleted.len(), 7);
}

#[tokio::test]
async fn unexpected_data_has_no_effect() {
    let mut world = World::new(vec![message(10, 60)]).await;
    for (action, options) in [
        ("otra", json!([])),
        ("autor", json!([])),
        ("bots", json!([person()])),
        ("bots", json!([number("cantidad", 0)])),
        ("bots", json!([number("cantidad", 101)])),
        ("intervalo", json!([number("desde", 0)])),
        ("intervalo", json!([number("desde", 20161)])),
        (
            "intervalo",
            json!([number("desde", 9), number("hasta", -1)]),
        ),
        ("ejecutar", json!([number("cantidad", 5)])),
        ("prever", json!([flag("bots"), flag("bots")])),
    ] {
        assert_eq!(world.send(action, options).await, INVALID, "{action}");
    }
    for options in [
        json!([number("hasta", 5)]),
        json!([number("desde", 5), number("hasta", 5)]),
    ] {
        let text = world.send("intervalo", options).await;
        assert!(text.contains("No borré nada"), "{text}");
    }
    assert!(world.model().seen.is_empty());
}

#[tokio::test]
async fn an_uncertain_or_rejected_deletion_is_not_repeated() {
    for (status, expected) in [
        (403, "Discord no me lo permitió"),
        (500, "No pude confirmar la acción"),
    ] {
        let mut world = World::new(vec![message(10, 60), message(11, 50)]).await;
        world.send("prever", json!([])).await;
        world.model().deletion = status;
        let text = world.send("ejecutar", json!([])).await;
        assert!(text.contains(expected), "{text}");
        world.deleted();
        assert_eq!(world.send("ejecutar", json!([])).await, NO_PREVIEW);
        assert!(world.deleted().is_empty());
    }
}

#[tokio::test]
async fn a_purge_is_recorded_like_any_other_action() {
    use bot_application::history::{Kind, Outcome};
    let dir = fake::TestDir::new("purga-historial");
    let mut world = World::new(vec![message(10, 60), message(11, 50)]).await;
    let history = HistoryStore::open(&dir, GUILD, [7; 32]).unwrap();
    let enabled = history.change(|history| {
        let mut rules = history.rules().clone();
        rules.enabled = true;
        history.configure(rules)
    });
    enabled.await.unwrap().unwrap();
    world.history = Some(history);
    for (status, outcome) in [
        (204, Outcome::Done),
        (403, Outcome::Failed),
        (500, Outcome::Uncertain),
    ] {
        world.send("autor", json!([person()])).await;
        world.model().deletion = status;
        let text = world.send("ejecutar", json!([])).await;
        assert!(text.contains("Caso `"), "{text}");
        let history = world.history.as_ref().unwrap();
        let (kind, target, last) = history
            .read(|history| {
                let case = history.entries().1.last().unwrap();
                (case.act.kind, case.act.target, case.outcome)
            })
            .await;
        assert_eq!((kind, target, last), (Kind::Purge, Some(300), outcome));
    }
}
