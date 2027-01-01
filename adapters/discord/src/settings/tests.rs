// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::fake::TestDir;
use bot_application::modules::Module;
use serde_json::Value;
use std::fs;

#[tokio::test]
async fn changes_survive_a_restart_and_damaged_files_are_kept() {
    let guild = GuildId::new(42);
    let dir = TestDir::new("ajustes");
    let store = Store::at(Some(&dir), guild).unwrap();
    assert_eq!(store.get().await, Settings::default());
    for role in [7, 8] {
        store
            .change(|settings| settings.auto_role = Some(RoleId::new(role)))
            .await
            .unwrap();
    }
    let reopened = Store::at(Some(&dir), guild).unwrap().get().await;
    let other = Store::at(Some(&dir), GuildId::new(43)).unwrap().get().await;
    let path = dir.join("ajustes-42.json");
    fs::write(&path, "{").unwrap();
    let damaged = Store::at(Some(&dir), guild).err();
    let content = fs::read_to_string(&path).unwrap();
    assert_eq!(reopened.auto_role, Some(RoleId::new(8)));
    assert_eq!(other, Settings::default());
    assert!(damaged.is_some_and(|text| text.contains("dañado")));
    assert_eq!(content, "{");
}

#[tokio::test]
async fn the_store_tells_whether_it_can_save_and_whether_greetings_are_on() {
    let dir = TestDir::new("capacidad");
    assert!(Store::at(Some(&dir), GuildId::new(42)).unwrap().can_save());
    assert_eq!(
        Store::fixed(Settings::default()).status(),
        Status::default()
    );
    let greeting = Greeting {
        channel: ChannelId::new(200),
        text: "{personas}".into(),
        hour: 9,
        offset: -3,
        greeted: None,
    };
    let store = Store::fixed(Settings {
        birthdays: Some(greeting),
        ..Settings::default()
    });
    assert!(store.status().greets);
}

#[tokio::test]
async fn the_status_only_reflects_saved_changes() {
    let dir = TestDir::new("estado");
    let store = Store::at(Some(&dir), GuildId::new(42)).unwrap();
    let other = store.clone();
    let pause = |settings: &mut Settings| settings.modules.set(Module::Roles, false);
    // Una carpeta con el nombre de la copia impide guardar.
    let blocker = dir.join("ajustes-42.tmp");
    fs::create_dir(&blocker).unwrap();
    assert!(store.change(pause).await.is_err());
    assert_eq!(other.status(), Status::default());
    fs::remove_dir(&blocker).unwrap();
    store.change(pause).await.unwrap();
    assert!(!other.status().modules.enabled(Module::Roles));
    let reopened = Store::at(Some(&dir), GuildId::new(42)).unwrap();
    assert_eq!(reopened.status(), other.status());
}

#[tokio::test]
async fn a_failed_save_changes_nothing() {
    let store = Store::at(None, GuildId::new(42)).unwrap();
    assert!(!store.can_save());
    let result = store
        .change(|settings| settings.auto_role = Some(RoleId::new(7)))
        .await;
    assert!(result.is_err());
    assert_eq!(store.get().await, Settings::default());
}

#[tokio::test]
async fn an_update_only_writes_when_there_is_something_new() {
    let dir = TestDir::new("condicional");
    let store = Store::at(Some(&dir), GuildId::new(42)).unwrap();
    let blocker = dir.join("ajustes-42.tmp");
    fs::create_dir(&blocker).unwrap();
    // Una consulta no necesita el disco.
    assert_eq!(store.update(|_| (None, 1)).await, Ok(1));
    let pause = |settings: &Settings| {
        let mut next = settings.clone();
        next.modules.set(Module::Roles, false);
        (Some(next), 2)
    };
    assert!(store.update(pause).await.is_err());
    assert_eq!(store.get().await, Settings::default());
    assert_eq!(store.status(), Status::default());
    fs::remove_dir(&blocker).unwrap();
    assert_eq!(store.update(pause).await, Ok(2));
    assert!(!store.status().modules.enabled(Module::Roles));
    let reopened = Store::at(Some(&dir), GuildId::new(42)).unwrap();
    assert_eq!(reopened.get().await, store.get().await);
    let nowhere = Store::fixed(Settings::default());
    assert_eq!(nowhere.update(|_| (None, 3)).await, Ok(3));
    assert_eq!(nowhere.update(pause).await, Err(UNSAVED));
}

/// Un archivo como los que escribía la versión 0.5.0, con todos sus campos.
const LEGACY: &str = r#"{
  "disabled_modules": ["roles", "sorteos"],
  "reminders": [{"id": "1", "channel": "7", "due": 100, "text": "Torneo"}],
  "welcome": {"channel": "200", "text": "Hola"},
  "farewell": {"channel": "201", "text": "Chau"},
  "auto_role": "77",
  "birthdays": {"channel": "202", "text": "{personas}", "hour": 9, "offset": -3, "greeted": "2026-12-29"}
}"#;

fn json(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

#[tokio::test]
async fn legacy_settings_are_only_rewritten_by_a_change_and_keep_every_field() {
    let dir = TestDir::new("anterior");
    let file = dir.join("ajustes-42.json");
    fs::write(&file, LEGACY).unwrap();
    let store = Store::at(Some(&dir), GuildId::new(42)).unwrap();
    let before = store.get().await;
    assert_eq!(store.update(|_| (None, ())).await, Ok(()));
    assert_eq!(fs::read_to_string(&file).unwrap(), LEGACY);
    store
        .change(|settings| settings.auto_role = Some(RoleId::new(78)))
        .await
        .unwrap();
    let mut expected: Value = serde_json::from_str(LEGACY).unwrap();
    expected["version"] = 1.into();
    expected["guild"] = "42".into();
    expected["auto_role"] = "78".into();
    assert_eq!(json(&file), expected);
    let reopened = Store::at(Some(&dir), GuildId::new(42)).unwrap();
    let after = Settings {
        auto_role: Some(RoleId::new(78)),
        ..before
    };
    assert_eq!(reopened.get().await, after);
}

#[tokio::test]
async fn a_failed_first_rewrite_keeps_the_legacy_file_and_can_be_retried() {
    let dir = TestDir::new("reintento");
    let file = dir.join("ajustes-42.json");
    fs::write(&file, LEGACY).unwrap();
    let store = Store::at(Some(&dir), GuildId::new(42)).unwrap();
    let before = store.get().await;
    let pause = |settings: &mut Settings| settings.modules.set(Module::Polls, false);
    let blocker = dir.join("ajustes-42.tmp");
    fs::create_dir(&blocker).unwrap();
    assert!(store.change(pause).await.is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), LEGACY);
    assert_eq!(store.get().await, before);
    fs::remove_dir(&blocker).unwrap();
    store.change(pause).await.unwrap();
    assert_eq!(json(&file)["version"], 1);
    let reopened = Store::at(Some(&dir), GuildId::new(42)).unwrap();
    assert_eq!(reopened.get().await, store.get().await);
}

#[test]
fn settings_that_cannot_be_kept_whole_are_refused_untouched() {
    let dir = TestDir::new("rechazos");
    let file = dir.join("ajustes-42.json");
    let damaged = [
        // Metadatos parciales o con otro tipo.
        r#"{"version":1}"#,
        r#"{"guild":"42"}"#,
        r#"{"version":null}"#,
        r#"{"version":null,"guild":null}"#,
        r#"{"version":1,"guild":null}"#,
        r#"{"version":"1","guild":"42"}"#,
        r#"{"version":1,"guild":"0"}"#,
        // Claves repetidas.
        r#"{"version":1,"version":1,"guild":"42"}"#,
        r#"{"version":1,"guild":"42","guild":"42"}"#,
        r#"{"auto_role":"7","auto_role":"8"}"#,
        r#"{"welcome":{"channel":"1","text":"a","text":"b"}}"#,
        r#"{"reminders":[{"id":"1","channel":"7","due":1,"due":2,"text":"a"}]}"#,
        // Datos que una reescritura borraría.
        r#"{"dato-privado":1}"#,
        r#"{"version":1,"guild":"42","dato-privado":1}"#,
        r#"{"welcome":{"channel":"1","text":"a","dato-privado":1}}"#,
        r#"{"birthdays":{"channel":"1","text":"a","hour":9,"offset":0,"dato-privado":1}}"#,
        r#"{"reminders":[{"id":"1","channel":"7","due":1,"text":"a","dato-privado":1}]}"#,
        r#"{"version":1,"guild":"42","disabled_modules":["dato-privado"]}"#,
        // Lo que solo existe desde el formato 2, o fuera de sus márgenes.
        r#"{"version":1,"guild":"42","antispam":{"roles":["7"]}}"#,
        r#"{"antispam":{"roles":["7"]}}"#,
        r#"{"version":2,"guild":"42","dato-privado":1}"#,
        r#"{"version":2,"guild":"42","antispam":{"dato-privado":1}}"#,
        r#"{"version":2,"guild":"42","antispam":{"roles":["7","7"]}}"#,
        r#"{"version":2,"guild":"42","antispam":{"limits":[{"channel":"1","messages":0,"seconds":10}]}}"#,
        r#"{"version":2,"guild":"42","antispam":{"limits":[{"channel":"1","messages":5,"seconds":5},{"channel":"1","messages":6,"seconds":5}]}}"#,
        r#"{"version":2,"guild":"42","automod":[{"observed":true}]}"#,
        // Lo que solo existe desde el formato 3, o que el bot nunca guardaría.
        r#"{"version":2,"guild":"42","welcome":{"channel":"1","text":"a","guide":true}}"#,
        r#"{"version":1,"guild":"42","farewell":{"channel":"1","text":"{cantidad}","counts":true}}"#,
        r#"{"version":3,"guild":"42","welcome":{"channel":"1","text":"a","counts":true}}"#,
        r#"{"version":3,"guild":"42","welcome":{"channel":"1","text":"a","image":"http://a.example/"}}"#,
        r#"{"version":3,"guild":"42","farewell":{"channel":"1","text":"a","guide":true}}"#,
        // La raíz tiene que ser un único objeto.
        "",
        "null",
        "[]",
        r#"[1,"42"]"#,
        "{} {}",
    ];
    let cases = damaged.map(|data| (data, DAMAGED)).into_iter().chain([
        (r#"{"version":0,"guild":"42"}"#, VERSIONED),
        (r#"{"version":4,"guild":"42","dato-privado":1}"#, VERSIONED),
        (r#"{"version":1,"guild":"43"}"#, FOREIGN),
    ]);
    for (data, reason) in cases {
        fs::write(&file, data).unwrap();
        let error = Store::at(Some(&dir), GuildId::new(42)).err();
        assert_eq!(error, Some(reason), "{data}");
        assert_eq!(fs::read_to_string(&file).unwrap(), data);
        assert_eq!(fs::read_dir(&*dir).unwrap().count(), 1, "{data}");
    }
}

#[tokio::test]
async fn a_copy_under_another_name_is_refused_once_it_has_an_identity() {
    let dir = TestDir::new("identidad");
    let store = Store::at(Some(&dir), GuildId::new(42)).unwrap();
    store
        .change(|settings| settings.auto_role = Some(RoleId::new(7)))
        .await
        .unwrap();
    fs::copy(dir.join("ajustes-42.json"), dir.join("ajustes-43.json")).unwrap();
    let error = Store::at(Some(&dir), GuildId::new(43)).err();
    assert_eq!(error, Some(FOREIGN));
}

/// Un archivo como los que escribe la versión 0.11.0.
const ELEVEN: &str = r#"{"version":1,"guild":"42","disabled_modules":[],"reminders":[],"welcome":null,"farewell":null,"auto_role":"7","birthdays":null}"#;

#[tokio::test]
async fn the_new_format_is_only_used_when_it_has_something_new() {
    let dir = TestDir::new("formato");
    let file = dir.join("ajustes-42.json");
    fs::write(&file, ELEVEN).unwrap();
    let open = || Store::at(Some(&dir), GuildId::new(42)).unwrap();
    let store = open();
    let before = store.get().await;
    assert_eq!(before.auto_role, Some(RoleId::new(7)));
    assert_eq!(fs::read_to_string(&file).unwrap(), ELEVEN);
    // Sin reglas nuevas, la versión anterior todavía puede leerlo.
    let role = |id| move |settings: &mut Settings| settings.auto_role = Some(RoleId::new(id));
    store.change(role(8)).await.unwrap();
    let mut expected: Value = serde_json::from_str(ELEVEN).unwrap();
    expected["auto_role"] = "8".into();
    assert_eq!(json(&file), expected);

    let policy = Policy {
        roles: vec![RoleId::new(20)],
        ..Policy::default()
    };
    let old = store.policy();
    store.change(role(9)).await.unwrap();
    assert!(Arc::ptr_eq(&old, &store.policy()));
    let next = Arc::new(policy);
    store
        .change(|settings| settings.antispam = next.clone())
        .await
        .unwrap();
    assert!(Arc::ptr_eq(&next, &store.policy()));
    assert_eq!(json(&file)["version"], 2);
    let reopened = open();
    assert_eq!(reopened.get().await, store.get().await);
    assert_eq!(*reopened.policy(), *next);
    store
        .change(|settings| settings.antispam = Arc::default())
        .await
        .unwrap();
    assert_eq!(json(&file)["version"], 1);
}

#[tokio::test]
async fn the_third_format_is_only_used_by_an_image_a_button_or_a_count() {
    let dir = TestDir::new("formato-3");
    let file = dir.join("ajustes-42.json");
    // Ese marcador era texto común hasta la versión 0.12.0.
    let old = r#"{"version":1,"guild":"42","disabled_modules":[],"reminders":[],"welcome":{"channel":"1","text":"Hola {cantidad}"},"farewell":null,"auto_role":null,"birthdays":null}"#;
    fs::write(&file, old).unwrap();
    let open = || Store::at(Some(&dir), GuildId::new(42)).unwrap();
    let store = open();
    assert_eq!(fs::read_to_string(&file).unwrap(), old);
    store
        .change(|settings| settings.auto_role = Some(RoleId::new(7)))
        .await
        .unwrap();
    assert_eq!(json(&file)["version"], 1);
    assert!(!store.get().await.welcome.unwrap().counts);

    let edits: [fn(&mut Notice); 3] = [
        |notice| notice.guide = true,
        |notice| notice.image = Some("https://a.example/x.png".into()),
        |notice| *notice = notice.clone().with_text("Somos {cantidad}".into()),
    ];
    for edit in edits {
        let fresh = Notice::new(1.into(), "Hola".into());
        let plain = |settings: &mut Settings| settings.welcome = Some(fresh);
        store.change(plain).await.unwrap();
        assert_eq!(json(&file)["version"], 1);
        store
            .change(|settings| edit(settings.welcome.as_mut().unwrap()))
            .await
            .unwrap();
        assert_eq!(json(&file)["version"], 3);
        assert!(open().get().await == store.get().await);
    }
}
