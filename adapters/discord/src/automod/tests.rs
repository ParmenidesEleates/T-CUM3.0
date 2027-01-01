// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::{
    fake::{self, Discord, TestDir, role},
    settings::Settings,
    translate::tests::GUILD,
};
use std::sync::{Arc, Mutex, MutexGuard};

const NOW: u64 = 9_000_000_000_000_000_000;
const STAFF: &str = "200";
const OPEN: &str = "201";

/// Reglas de un servidor simulado, con el comportamiento documentado.
struct Model {
    rules: Vec<Value>,
    next: u64,
    actor: Permissions,
    bot: Permissions,
    /// Respuesta de error a los próximos cambios. Con 500 el cambio se hace igual.
    status: Option<u16>,
}

struct World {
    dir: TestDir,
    model: Arc<Mutex<Model>>,
    discord: Discord,
    store: Store,
    board: Board,
    event: u64,
}

fn rule(id: &str, creator: &str, name: &str, kind: u8, metadata: Value) -> Value {
    json!({
        "id": id, "guild_id": "42", "name": name, "creator_id": creator, "event_type": 1,
        "trigger_type": kind, "trigger_metadata": metadata,
        "actions": [{"type": 1, "metadata": {}}], "enabled": true,
        "exempt_roles": [], "exempt_channels": []
    })
}

fn channel(id: &str) -> Value {
    // `@everyone` ve el servidor, salvo el canal del equipo.
    let deny = if id == STAFF { "1024" } else { "0" };
    json!({
        "id": id, "type": 0, "name": "canal", "position": 0, "guild_id": "42",
        "permission_overwrites": [
            {"id": "42", "type": 0, "allow": "0", "deny": deny},
            {"id": "20", "type": 0, "allow": "1024", "deny": "0"},
            {"id": "30", "type": 0, "allow": "3072", "deny": "0"}
        ]
    })
}

fn answer(model: &mut Model, method: &str, path: &str, body: &str) -> (u16, Value) {
    let rules = "/guilds/42/auto-moderation/rules";
    if let Some(status) = model.status
        && method != "GET"
        && status < 500
    {
        return (status, json!({"code": 0, "message": "error"}));
    }
    let done = match (method, path) {
        ("GET", "/guilds/42") => {
            let everyone = Permissions::VIEW_CHANNEL.bits();
            let roles = [
                role("42", 0, everyone),
                role("20", 1, model.actor.bits()),
                role("30", 2, model.bot.bits()),
            ];
            return (200, fake::guild(&roles));
        }
        ("GET", "/guilds/42/members/101") => return (200, fake::member("101", "30")),
        ("GET", "/guilds/42/members/104") => return (200, fake::member("104", "20")),
        ("GET", "/channels/200") => return (200, channel(STAFF)),
        ("GET", "/channels/201") => return (200, channel(OPEN)),
        ("GET", path) if path == rules => return (200, json!(model.rules)),
        ("POST", path) if path == rules => {
            let mut rule: Value = serde_json::from_str(body).unwrap();
            model.next += 1;
            rule["id"] = json!(model.next.to_string());
            rule["guild_id"] = json!("42");
            rule["creator_id"] = json!("101");
            model.rules.push(rule.clone());
            rule
        }
        ("PATCH", path) => {
            let id = path.rsplit('/').next().unwrap();
            let change: Value = serde_json::from_str(body).unwrap();
            let rule = model.rules.iter_mut().find(|rule| rule["id"] == id);
            let rule = rule.unwrap();
            for (key, value) in change.as_object().unwrap() {
                rule[key] = value.clone();
            }
            rule.clone()
        }
        _ => return (404, json!({"code": 0, "message": "error"})),
    };
    match model.status {
        Some(status) => (status, json!({"code": 0, "message": "error"})),
        None => (200, done),
    }
}

fn text(name: &str, value: &str) -> Value {
    json!({"type": 3, "name": name, "value": value})
}

fn place(name: &str, value: &str) -> Value {
    json!({"type": 7, "name": name, "value": value})
}

impl World {
    async fn new(name: &str) -> Self {
        let model = Arc::new(Mutex::new(Model {
            rules: Vec::new(),
            next: 900,
            actor: Permissions::MANAGE_GUILD,
            bot: Permissions::MANAGE_GUILD,
            status: None,
        }));
        let shared = model.clone();
        let respond = move |method: &str, path: &str, body: &str| {
            answer(&mut shared.lock().unwrap(), method, path, body)
        };
        let dir = TestDir::new(name);
        let store = Store::at(Some(&dir), GUILD).unwrap();
        Self {
            dir,
            model,
            discord: Discord::remembering(respond).await,
            store,
            board: Board::default(),
            event: NOW,
        }
    }

    fn model(&self) -> MutexGuard<'_, Model> {
        self.model.lock().unwrap()
    }

    async fn send_at(&self, event: u64, action: &str, options: Value) -> String {
        let options = json!([{"type": 1, "name": action, "options": options}]);
        let known = |id: &str| json!({"id": id, "type": 0, "name": "canal", "permissions": "0"});
        let resolved = json!({
            "roles": {"20": role("20", 1, 0), "42": role("42", 0, 0)},
            "channels": {STAFF: known(STAFF), OPEN: known(OPEN)}
        });
        let mut command = fake::command("automod", options, resolved);
        command.id = event.into();
        command.user.id = UserId::new(104);
        let desk = Desk {
            http: &self.discord.http,
            command: &command,
            guild: GUILD,
            store: &self.store,
            board: &self.board,
        };
        let answer = run(&desk).await.unwrap_or_else(crate::gateway::explain);
        assert!(answer.encode_utf16().count() < 2000, "{answer}");
        answer
    }

    async fn send(&mut self, action: &str, options: Value) -> String {
        self.event += 1;
        self.send_at(self.event, action, options).await
    }

    async fn create(&mut self, kind: &str, more: &[Value]) -> String {
        let mut options = vec![text("tipo", kind), place("avisos", STAFF)];
        options.extend_from_slice(more);
        self.send("regla", json!(options)).await
    }

    async fn activate(&mut self, id: &str, mode: &str) -> String {
        let options = json!([text("regla", id), text("modo", mode)]);
        self.send("activar", options).await
    }

    fn live(&self, id: &str) -> Value {
        let model = self.model();
        let rule = model.rules.iter().find(|rule| rule["id"] == id);
        rule.unwrap().clone()
    }

    fn edit(&self, id: &str, key: &str, value: Value) {
        let mut model = self.model();
        let rule = model.rules.iter_mut().find(|rule| rule["id"] == id);
        rule.unwrap()[key] = value;
    }

    async fn saved(&self) -> Vec<Saved> {
        self.store.get().await.automod.to_vec()
    }
}

#[tokio::test]
async fn a_rule_is_created_off_then_observes_protects_and_goes_back() {
    let mut world = World::new("ciclo").await;
    let words = text("palabras", "Malo, *peor*");
    let answer = world.create("palabras", &[words]).await;
    assert!(
        answer.contains("creada y apagada") && answer.contains("`901`"),
        "{answer}"
    );
    let rule = world.live("901");
    assert_eq!(rule["enabled"], false);
    assert_eq!(rule["trigger_type"], 1);
    assert_eq!(
        rule["trigger_metadata"]["keyword_filter"],
        json!(["malo", "*peor*"])
    );
    // Si alguien la enciende a mano, solo avisa.
    let alert = json!([{"type": 2, "metadata": {"channel_id": STAFF}}]);
    assert_eq!(rule["actions"], alert);
    world.discord.changes();

    let answer = world.activate("901", "proteger").await;
    assert!(answer.contains("Antes de bloquear"), "{answer}");
    assert!(world.discord.changes().is_empty());
    let answer = world.activate("901", "observar").await;
    assert!(answer.contains("activa: observa"), "{answer}");
    let rule = world.live("901");
    assert_eq!((&rule["enabled"], &rule["actions"]), (&json!(true), &alert));
    let answer = world.activate("901", "proteger").await;
    assert!(answer.contains("activa: bloquea"), "{answer}");
    let kinds: Vec<_> = world.live("901")["actions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|action| action["type"].as_u64().unwrap())
        .collect();
    assert_eq!(kinds, [1, 2]);
    // El estado guardado sobrevive a un reinicio.
    world.store = Store::at(Some(&world.dir), GUILD).unwrap();
    assert_eq!(world.saved().await[0].rule.stage(), Stage::Protecting);
    let answer = world.activate("901", "observar").await;
    assert!(answer.contains("activa: observa"), "{answer}");
    let answer = world
        .send("desactivar", json!([text("regla", "901")]))
        .await;
    assert!(answer.contains("apagada"), "{answer}");
    assert_eq!(world.live("901")["enabled"], false);
    let answer = world.send("sincronizar", json!([])).await;
    assert!(answer.contains("coincide con Discord"), "{answer}");
}

#[tokio::test]
async fn a_manual_rule_with_the_same_name_is_never_touched() {
    let mut world = World::new("ajena").await;
    let name = "T-CUM3.0 · Palabras";
    let manual = rule("500", "1", name, 1, json!({"keyword_filter": ["malo"]}));
    world.model().rules.push(manual.clone());
    world.create("palabras", &[text("palabras", "malo")]).await;
    let answer = world.send("listar", json!([])).await;
    let (own, foreign) = answer.split_once("**Reglas de otras personas").unwrap();
    assert!(own.contains("`901`") && !own.contains("`500`"), "{answer}");
    assert!(
        foreign.contains("`500`") && foreign.contains("antispam"),
        "{answer}"
    );
    world.discord.changes();
    for (action, options) in [
        (
            "activar",
            json!([text("regla", "500"), text("modo", "observar")]),
        ),
        ("desactivar", json!([text("regla", "500")])),
        (
            "excepcion",
            json!([text("regla", "500"), text("accion", "agregar"),
                {"type": 8, "name": "rol", "value": "20"}]),
        ),
    ] {
        assert_eq!(world.send(action, options).await, FOREIGN);
    }
    let answer = world.send("sincronizar", json!([])).await;
    assert!(answer.contains("coincide con Discord"), "{answer}");
    assert!(world.discord.changes().is_empty());
    assert_eq!(world.live("500"), manual);
    let answer = world.activate("77", "observar").await;
    assert_eq!(answer, MISSING);
}

#[tokio::test]
async fn a_manual_edit_is_shown_and_only_changes_after_confirming() {
    let mut world = World::new("editada").await;
    world.create("menciones", &[]).await;
    world.activate("901", "observar").await;
    world.discord.changes();
    let original = world.live("901");
    let changed = json!({"mention_total_limit": 10, "mention_raid_protection_enabled": true});
    world.edit("901", "trigger_metadata", changed.clone());
    world.edit("901", "name", json!("@everyone **otra**"));
    // Nada la pisa mientras haya una diferencia.
    assert_eq!(world.activate("901", "proteger").await, DRIFTED);
    let answer = world.send("listar", json!([])).await;
    assert!(answer.contains("cambió en Discord"), "{answer}");
    let choose = |choice: &str| json!([text("accion", choice)]);
    assert_eq!(
        world.send("sincronizar", choose("adoptar")).await,
        NO_PREVIEW
    );
    let answer = world.send("sincronizar", json!([])).await;
    assert!(answer.contains("nombre, qué reconoce"), "{answer}");
    assert!(!answer.contains('@'), "{answer}");
    // Otro cambio entre la vista y la confirmación.
    world.edit("901", "exempt_roles", json!(["20"]));
    assert_eq!(world.send("sincronizar", choose("restaurar")).await, MOVED);
    assert!(world.discord.changes().is_empty());
    world.send("sincronizar", json!([])).await;
    world.board.gaps.expire();
    assert_eq!(
        world.send("sincronizar", choose("restaurar")).await,
        NO_PREVIEW
    );
    world.send("sincronizar", json!([])).await;
    let answer = world.send("sincronizar", choose("restaurar")).await;
    assert!(answer.contains("restaurada · observa"), "{answer}");
    let rule = world.live("901");
    for key in [
        "name",
        "trigger_metadata",
        "actions",
        "enabled",
        "exempt_roles",
    ] {
        assert_eq!(rule[key], original[key], "{key}");
    }

    world.discord.changes();
    world.edit("901", "trigger_metadata", changed.clone());
    world.send("sincronizar", json!([])).await;
    let answer = world.send("sincronizar", choose("adoptar")).await;
    assert!(answer.contains("Guardé 1"), "{answer}");
    assert!(world.discord.changes().is_empty());
    assert_eq!(world.live("901")["trigger_metadata"], changed);
    let answer = world.send("sincronizar", json!([])).await;
    assert!(answer.contains("coincide con Discord"), "{answer}");
}

#[tokio::test]
async fn deleted_and_unknown_rules_are_reconciled() {
    let mut world = World::new("borrada").await;
    world.create("enlaces", &[]).await;
    world.activate("901", "observar").await;
    world.activate("901", "proteger").await;
    let mut unknown = rule("800", "101", "vieja", 3, json!({}));
    unknown["actions"] = json!([{"type": 3, "metadata": {"duration_seconds": 60}}]);
    {
        let mut model = world.model();
        model.rules.clear();
        model.rules.push(unknown.clone());
    }
    let answer = world.send("sincronizar", json!([])).await;
    assert!(answer.contains("ya no está en Discord"), "{answer}");
    assert!(answer.contains("no la tengo guardada"), "{answer}");
    let choice = json!([text("accion", "restaurar")]);
    let answer = world.send("sincronizar", choice).await;
    assert!(answer.contains("`902` · restaurada · apagada"), "{answer}");
    assert_eq!(world.live("902")["enabled"], false);
    assert_eq!(world.live("800"), unknown);
    // La nueva vuelve a empezar por la observación.
    let answer = world.activate("902", "proteger").await;
    assert!(answer.contains("Antes de bloquear"), "{answer}");
    // Una sanción puesta a mano no se adopta, pero se puede apagar.
    world.send("sincronizar", json!([])).await;
    let answer = world
        .send("sincronizar", json!([text("accion", "adoptar")]))
        .await;
    assert!(answer.contains("No adopté `800`"), "{answer}");
    world
        .send("desactivar", json!([text("regla", "800")]))
        .await;
    assert_eq!(world.live("800")["enabled"], false);
}

#[tokio::test]
async fn only_the_differences_that_were_shown_are_resolved() {
    let mut world = World::new("muchas").await;
    for id in 800..806 {
        let words = json!({"keyword_filter": ["malo"]});
        let rule = rule(&id.to_string(), "101", &"*".repeat(100), 1, words);
        world.model().rules.push(rule);
    }
    for (rest, saved) in [(Some("Hay 2 más"), 4), (None, 6)] {
        let answer = world.send("sincronizar", json!([])).await;
        assert_eq!(answer.contains("más. Las vas a ver"), rest.is_some());
        assert!(answer.contains(rest.unwrap_or("`805`")), "{answer}");
        world
            .send("sincronizar", json!([text("accion", "adoptar")]))
            .await;
        assert_eq!(world.saved().await.len(), saved);
    }
}

#[tokio::test]
async fn a_pause_stops_new_changes_and_still_allows_turning_off() {
    let mut world = World::new("pausa").await;
    world.create("spam", &[]).await;
    world.activate("901", "observar").await;
    let pause = |settings: &mut Settings| settings.modules.set(Module::Moderation, false);
    world.store.change(pause).await.unwrap();
    world.discord.changes();
    assert_eq!(world.create("enlaces", &[]).await, PAUSED);
    assert_eq!(world.activate("901", "proteger").await, PAUSED);
    let options = json!([text("regla", "901"), text("accion", "agregar"),
        {"type": 8, "name": "rol", "value": "20"}]);
    assert_eq!(world.send("excepcion", options).await, PAUSED);
    assert!(world.discord.changes().is_empty());
    let answer = world.send("probar", json!([text("frase", "hola")])).await;
    assert!(answer.contains("Discord decide qué es spam"), "{answer}");
    let answer = world
        .send("desactivar", json!([text("regla", "901")]))
        .await;
    assert!(answer.contains("apagada"), "{answer}");
}

#[tokio::test]
async fn the_limits_of_discord_are_respected() {
    let mut world = World::new("topes").await;
    {
        let mut model = world.model();
        let words = json!({"keyword_filter": ["a"]});
        for id in 500..505 {
            model
                .rules
                .push(rule(&id.to_string(), "1", "x", 1, words.clone()));
        }
        model
            .rules
            .push(rule("510", "1", "x", 5, json!({"mention_total_limit": 5})));
        model.rules.push(rule("511", "1", "x", 6, Value::Null));
        model.rules.push(rule(
            "512",
            "1",
            "x",
            4,
            json!({"presets": [1], "allow_list": null}),
        ));
    }
    let answer = world.create("menciones", &[]).await;
    assert!(answer.contains("Discord admite 1"), "{answer}");
    let answer = world.create("invitaciones", &[]).await;
    assert!(answer.contains("creada"), "{answer}");
    let answer = world.create("invitaciones", &[]).await;
    assert!(
        answer.contains("ya tiene una regla de ese tipo"),
        "{answer}"
    );
    let answer = world.create("enlaces", &[]).await;
    assert!(answer.contains("Discord admite 6"), "{answer}");
    let answer = world.send("listar", json!([])).await;
    for part in ["Perfiles", "Listas de Discord", "más de 5 menciones"] {
        assert!(answer.contains(part), "{answer}");
    }
}

#[tokio::test]
async fn permissions_and_the_alert_channel_are_checked_before_any_change() {
    let mut world = World::new("permisos").await;
    let options = json!([text("tipo", "spam"), place("avisos", OPEN)]);
    let answer = world.send("regla", options).await;
    assert!(answer.contains("lo puede ver cualquiera"), "{answer}");
    world.model().actor = Permissions::MANAGE_MESSAGES;
    assert_eq!(world.create("spam", &[]).await, NOT_ALLOWED);
    world.model().actor = Permissions::MANAGE_GUILD;
    world.model().bot = Permissions::empty();
    assert_eq!(world.create("spam", &[]).await, BOT_LACKS);
    assert_eq!(world.send("listar", json!([])).await, BOT_LACKS);
    assert!(world.discord.changes().is_empty());
}

#[tokio::test]
async fn rejected_uncertain_and_repeated_requests_are_told_apart() {
    let mut world = World::new("incierto").await;
    world.model().status = Some(403);
    let answer = world.create("spam", &[]).await;
    assert!(answer.contains("rechazó el cambio"), "{answer}");
    assert!(world.saved().await.is_empty());
    world.model().status = Some(500);
    let answer = world.create("spam", &[]).await;
    assert!(answer.contains("no confirmó"), "{answer}");
    world.model().status = None;
    // Quedó creada en Discord. No se crea otra y se puede adoptar.
    let options = json!([text("tipo", "spam"), place("avisos", STAFF)]);
    assert_eq!(world.send_at(world.event, "regla", options).await, STALE);
    let answer = world.create("spam", &[]).await;
    assert!(answer.contains("ya tiene una regla"), "{answer}");
    world.send("sincronizar", json!([])).await;
    world
        .send("sincronizar", json!([text("accion", "adoptar")]))
        .await;
    assert_eq!(world.saved().await.len(), 1);
    // Un disco que falla no oculta que Discord sí cambió.
    let blocker = world.dir.join("ajustes-42.tmp");
    std::fs::create_dir(&blocker).unwrap();
    let answer = world.activate("901", "observar").await;
    assert!(answer.contains("no pude guardarlo"), "{answer}");
    assert_eq!(world.live("901")["enabled"], true);
    std::fs::remove_dir(&blocker).unwrap();
    let answer = world.send("sincronizar", json!([])).await;
    assert!(answer.contains("encendido"), "{answer}");
}

#[tokio::test]
async fn exceptions_are_added_and_removed_without_touching_the_rest() {
    let mut world = World::new("excepciones").await;
    world.create("invitaciones", &[]).await;
    let before = world.live("901");
    for (action, roles, channels) in [
        ("agregar", json!(["20"]), json!([OPEN])),
        ("quitar", json!([]), json!([])),
    ] {
        let options = json!([text("regla", "901"), text("accion", action),
            {"type": 8, "name": "rol", "value": "20"}, place("canal", OPEN)]);
        let answer = world.send("excepcion", options).await;
        assert!(answer.contains("actualizadas"), "{answer}");
        let rule = world.live("901");
        assert_eq!(
            (&rule["exempt_roles"], &rule["exempt_channels"]),
            (&roles, &channels)
        );
        assert_eq!(rule["trigger_metadata"], before["trigger_metadata"]);
        assert_eq!(rule["enabled"], false);
    }
    let options = json!([text("regla", "901"), text("accion", "agregar"),
        {"type": 8, "name": "rol", "value": "42"}]);
    let answer = world.send("excepcion", options).await;
    assert!(answer.contains("todas las personas"), "{answer}");
}

#[tokio::test]
async fn a_phrase_is_compared_without_repeating_it_and_doubts_are_admitted() {
    let mut world = World::new("probar").await;
    world.create("palabras", &[text("palabras", "malo")]).await;
    let words = |data: Value| rule("700", "101", "x", 1, data);
    world.model().rules.push(words(json!({
        "keyword_filter": ["bueno"], "regex_patterns": ["b.+"], "allow_list": []
    })));
    let mut ask = async |phrase: &str| {
        let answer = world.send("probar", json!([text("frase", phrase)])).await;
        assert!(!answer.contains(phrase), "{answer}");
        let lines: Vec<_> = answer.lines().map(str::to_owned).collect();
        (lines[2].clone(), lines[1].clone())
    };
    let (own, other) = ask("algo MALO acá").await;
    assert!(own.ends_with("· coincide"), "{own}");
    assert!(other.contains("expresiones que no evalúo"), "{other}");
    let (own, _) = ask("algo ¡malo!").await;
    assert!(own.contains("signo pegado"), "{own}");
    let (own, other) = ask("algo bueno acá").await;
    assert!(own.ends_with("· no coincide") && other.ends_with("· coincide"));
    assert!(world.saved().await.len() == 1);
}

#[tokio::test]
async fn unexpected_data_has_no_effect() {
    let mut world = World::new("datos").await;
    for (action, options) in [
        ("otra", json!([])),
        ("listar", json!([text("regla", "1")])),
        (
            "regla",
            json!([text("tipo", "otro"), place("avisos", STAFF)]),
        ),
        ("regla", json!([text("tipo", "spam")])),
        (
            "activar",
            json!([text("regla", "901"), text("modo", "otro")]),
        ),
        ("sincronizar", json!([text("accion", "otra")])),
        ("probar", json!([])),
    ] {
        assert_eq!(world.send(action, options).await, INVALID, "{action}");
    }
    for more in [
        vec![],
        vec![text("palabras", "a")],
        vec![text("palabras", "ho*la")],
    ] {
        let answer = world.create("palabras", &more).await;
        assert!(answer.contains("No creé nada"), "{answer}");
    }
    let answer = world.create("spam", &[text("palabras", "hola")]).await;
    assert!(answer.contains("No creé nada"), "{answer}");
    assert_eq!(world.activate("0", "observar").await, MISSING);
    assert_eq!(world.activate("@everyone", "observar").await, MISSING);
    assert!(world.discord.changes().is_empty());
}

#[tokio::test]
async fn previews_are_forgotten_on_departure() {
    let mut world = World::new("salida").await;
    world.create("spam", &[]).await;
    world.edit("901", "name", json!("otra"));
    world.send("sincronizar", json!([])).await;
    assert_eq!(world.board.gaps.len(), 1);
    world.board.tidy(None);
    assert_eq!(world.board.gaps.len(), 1);
    world.board.tidy(Some(UserId::new(104)));
    assert_eq!(world.board.gaps.len(), 0);
}
