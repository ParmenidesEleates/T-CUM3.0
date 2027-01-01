// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::{
    fake::{self, Discord, TestDir, command as invoke, member, role},
    translate::tests::GUILD,
};
use serde_json::{Value, json};
use serenity::all::Permissions;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

struct Bench {
    discord: Discord,
    _dir: TestDir,
    store: Store,
    drafts: Drafts,
    now: Arc<AtomicU64>,
}

impl Bench {
    /// El bot no puede escribir en el canal 201. El rol 30 está por encima de todos.
    async fn new() -> Self {
        let discord = Discord::start(|_, path| {
            let write = Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES;
            let channel = |id: &str, deny: u64| {
                json!({"id": id, "type": 0, "name": "c", "position": 0, "guild_id": "42",
                    "permission_overwrites": [{"id": "42", "type": 0, "allow": "0", "deny": deny.to_string()}]})
            };
            match path {
                "/guilds/42" => (
                    200,
                    fake::guild(&[
                        role("42", 0, write.bits()),
                        role("10", 1, 0),
                        role("20", 5, 0),
                        role("50", 6, 0),
                        role("30", 9, 0),
                    ]),
                ),
                "/guilds/42/members/101" => (200, member("101", "50")),
                "/guilds/42/members/104" => (200, member("104", "20")),
                "/channels/200" => (200, channel("200", 0)),
                "/channels/201" => (200, channel("201", 2048)),
                _ => (500, json!({})),
            }
        })
        .await;
        let dir = TestDir::new("borrador");
        let store = Store::at(Some(&dir), GUILD).unwrap();
        let now = Arc::new(AtomicU64::new(0));
        let clock = now.clone();
        let drafts = Drafts::with_clock(move || Duration::from_secs(clock.load(Ordering::Relaxed)));
        Self {
            discord,
            _dir: dir,
            store,
            drafts,
            now,
        }
    }

    async fn ask_as(&self, user: u64, roles: bool, action: &str, options: Value) -> String {
        let channel = |id: &str| json!({"id": id, "type": 0, "name": "c", "permissions": "1024"});
        let resolved = json!({
            "channels": {"200": channel("200"), "201": channel("201")},
            "roles": {"10": role("10", 1, 0), "30": role("30", 9, 0)}
        });
        let options = json!([{"name": action, "type": 1, "options": options}]);
        let mut command = invoke("configurar", options, resolved);
        command.user.id = UserId::new(user);
        let http = &self.discord.http;
        let run = self
            .drafts
            .run(http, &command, GUILD, &self.store, roles, "");
        let text = run.await.unwrap();
        assert!(self.discord.changes().is_empty());
        assert!(text.encode_utf16().count() < 1500, "{text}");
        text
    }

    async fn ask(&self, action: &str, options: Value) -> String {
        self.ask_as(104, true, action, options).await
    }

    async fn current(&self) -> Config {
        Config::from(&self.store.get().await)
    }
}

fn channel(name: &str, id: &str) -> Value {
    json!({"name": name, "type": 7, "value": id})
}

fn words(name: &str, value: &str) -> Value {
    json!({"name": name, "type": 3, "value": value})
}

fn auto(id: &str) -> Value {
    json!({"name": "rol-automatico", "type": 8, "value": id})
}

#[tokio::test]
async fn nothing_changes_until_it_is_applied_and_it_can_be_undone() {
    let bench = Bench::new().await;
    let options = json!([channel("bienvenida", "200"), auto("10")]);
    let text = bench.ask("iniciar", options).await;
    assert!(
        text.contains("desactivada → <#200>") && text.contains("<@&10>"),
        "{text}"
    );
    assert!(bench.ask("revisar", json!([])).await.contains("<#200>"));
    let tested = bench.ask("probar", json!([])).await;
    assert!(tested.starts_with("**No encontré problemas"), "{tested}");
    assert_eq!(bench.current().await, Config::default());

    let text = bench.ask("aplicar", json!([])).await;
    assert!(text.starts_with("**Listo."), "{text}");
    let applied = bench.current().await;
    assert_eq!(applied.welcome.unwrap().text, WELCOME);
    assert_eq!(applied.auto_role, Some(RoleId::new(10)));
    // Un borrador se aplica una sola vez.
    assert_eq!(bench.ask("aplicar", json!([])).await, NONE);

    // Sin permiso para gestionar roles tampoco se revierte uno.
    let text = bench.ask_as(104, false, "revertir", json!([])).await;
    assert_eq!(text, NEEDS_ROLES);
    let text = bench.ask("revertir", json!([])).await;
    assert!(text.starts_with("**Listo."), "{text}");
    assert_eq!(bench.current().await, Config::default());
    assert_eq!(bench.ask("revertir", json!([])).await, NOTHING);
}

#[tokio::test]
async fn another_change_invalidates_the_draft_and_the_undo() {
    let bench = Bench::new().await;
    let start = json!([channel("despedida", "200")]);
    bench.ask("iniciar", start.clone()).await;
    let change = |role| {
        bench
            .store
            .change(move |settings| settings.auto_role = Some(RoleId::new(role)))
    };
    change(7).await.unwrap();
    assert_eq!(bench.ask("revisar", json!([])).await, CONFLICT);
    assert_eq!(bench.ask("aplicar", json!([])).await, CONFLICT);
    assert!(bench.current().await.farewell.is_none());

    bench.ask("iniciar", start).await;
    bench.ask("aplicar", json!([])).await;
    change(8).await.unwrap();
    assert_eq!(bench.ask("revertir", json!([])).await, CHANGED);
    assert!(bench.current().await.farewell.is_some());
}

#[tokio::test]
async fn a_draft_that_would_fail_is_not_applied() {
    let bench = Bench::new().await;
    for options in [json!([channel("bienvenida", "201")]), json!([auto("30")])] {
        bench.ask("iniciar", options).await;
        let tested = bench.ask("probar", json!([])).await;
        assert!(tested.contains("tiene problemas"), "{tested}");
        let applied = bench.ask("aplicar", json!([])).await;
        assert!(applied.starts_with("**No apliqué"), "{applied}");
        assert_eq!(bench.current().await, Config::default());
        // Se conserva para volver a intentarlo.
        assert_ne!(bench.ask("revisar", json!([])).await, NONE);
    }
}

#[tokio::test]
async fn drafts_are_personal_and_expire() {
    let bench = Bench::new().await;
    bench
        .ask("iniciar", json!([channel("bienvenida", "200")]))
        .await;
    assert_eq!(bench.ask_as(105, true, "aplicar", json!([])).await, NONE);
    bench.now.store(LIFETIME.as_secs() - 1, Ordering::Relaxed);
    assert_ne!(bench.ask("revisar", json!([])).await, NONE);
    bench.now.store(LIFETIME.as_secs(), Ordering::Relaxed);
    assert_eq!(bench.ask("aplicar", json!([])).await, NONE);
    assert_eq!(bench.current().await, Config::default());
}

#[tokio::test]
async fn contradictory_or_incomplete_requests_create_nothing() {
    let bench = Bench::new().await;
    let off = |name: &str| words("desactivar", name);
    for options in [
        json!([]),
        json!([off("bienvenida")]),
        json!([off("bienvenida"), channel("bienvenida", "200")]),
        json!([off("otra")]),
        json!([words("texto-bienvenida", "Hola")]),
        json!([channel("bienvenida", "999")]),
        json!([channel("bienvenida", "200"), channel("bienvenida", "200")]),
        json!([channel("bienvenida", "200"), words("texto-bienvenida", " ")]),
    ] {
        bench.ask("iniciar", options.clone()).await;
        assert_eq!(bench.ask("revisar", json!([])).await, NONE, "{options}");
    }
    let roles = bench
        .ask_as(104, false, "iniciar", json!([auto("10")]))
        .await;
    assert_eq!(roles, NEEDS_ROLES);
    let bare = Store::fixed(Settings::default());
    let options = json!([{"name": "iniciar", "type": 1, "options": []}]);
    let command = invoke("configurar", options, json!({}));
    let run = bench
        .drafts
        .run(&bench.discord.http, &command, GUILD, &bare, true, "");
    assert_eq!(run.await.unwrap(), UNSAVED);
}

#[tokio::test]
async fn a_paused_module_blocks_only_its_own_changes() {
    let bench = Bench::new().await;
    let pause = async |module: Module, enabled: bool| {
        let change = bench.store.change(|s| s.modules.set(module, enabled));
        change.await.unwrap();
    };
    pause(Module::Notices, false).await;
    let welcome = || json!([channel("bienvenida", "200")]);
    assert!(bench.ask("iniciar", welcome()).await.contains("en pausa"));
    let text = bench.ask("iniciar", json!([auto("10")])).await;
    assert!(text.starts_with("**Borrador listo"), "{text}");

    // La pausa puede llegar después de preparar el borrador o de aplicarlo.
    pause(Module::Notices, true).await;
    bench.ask("iniciar", welcome()).await;
    pause(Module::Notices, false).await;
    assert!(bench.ask("aplicar", json!([])).await.contains("en pausa"));
    assert_eq!(bench.current().await, Config::default());
    pause(Module::Notices, true).await;
    assert!(
        bench
            .ask("aplicar", json!([]))
            .await
            .starts_with("**Listo.")
    );
    pause(Module::Notices, false).await;
    assert!(bench.ask("revertir", json!([])).await.contains("en pausa"));
    assert!(bench.current().await.welcome.is_some());
}

#[tokio::test]
async fn a_draft_keeps_the_image_and_checks_that_it_can_be_shown() {
    let bench = Bench::new().await;
    let mut notice = Notice::new(ChannelId::new(7), "Hola".into());
    notice.image = Some("https://a.example/x.png".into());
    let saved = bench
        .store
        .change(|settings| settings.welcome = Some(notice.clone()));
    saved.await.unwrap();
    // El bot simulado puede escribir en ese canal, pero no insertar enlaces.
    bench
        .ask("iniciar", json!([channel("bienvenida", "200")]))
        .await;
    let applied = bench.ask("aplicar", json!([])).await;
    assert!(applied.contains("Insertar enlaces"), "{applied}");
    assert!(bench.current().await.welcome == Some(notice));
}
