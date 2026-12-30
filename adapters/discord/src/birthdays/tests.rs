// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::{
    fake::{self, Discord, member, role},
    settings::Settings,
    translate::tests::GUILD,
};
use serde_json::{Value, json};
use serenity::all::ChannelId;

const GONE: u64 = 302;

fn respond(method: &str, path: &str) -> (u16, Value) {
    match (method, path) {
        ("GET", "/guilds/42") => (200, fake::guild(&[role("42", 0, 0)])),
        ("GET", "/guilds/42/members/302") => (404, json!({"code": 10007, "message": "x"})),
        ("GET", "/guilds/42/members/303") => (500, Value::Null),
        ("GET", _) => (200, member("300", "42")),
        ("POST", "/channels/201/messages") => (403, json!({"code": 50013, "message": "x"})),
        ("POST", "/channels/202/messages") => (200, json!({"id": "500"})),
        _ => (200, fake::message()),
    }
}

/// Archivos propios de cada prueba. Se borran al terminar.
struct Data {
    folder: std::path::PathBuf,
    store: Store,
    vault: Vault,
}

impl Data {
    async fn new(name: &str, people: &[(u64, u8, u8)]) -> Self {
        let folder = std::env::temp_dir().join(format!("bot-{name}-{}", std::process::id()));
        let vault = Vault::open(&folder, GUILD, [7; 32]).unwrap();
        for (id, day, month) in people {
            let (day, month) = (*day, *month);
            vault
                .set(UserId::new(*id), Birthday { day, month })
                .await
                .unwrap();
        }
        let store = Store::at(Some(&folder), GUILD).unwrap();
        let data = Self {
            folder,
            store,
            vault,
        };
        data.configure(200).await;
        data
    }

    async fn configure(&self, channel: u64) {
        let greeting = Greeting {
            channel: ChannelId::new(channel),
            text: "Feliz día, {personas}, de {servidor} @everyone".into(),
            hour: 9,
            offset: -3,
            greeted: None,
        };
        let change = |settings: &mut Settings| settings.birthdays = Some(greeting);
        self.store.change(change).await.unwrap();
    }

    async fn greet(&self, discord: &Discord, time: &str) -> serenity::Result<Vec<String>> {
        let time = Timestamp::parse(time).unwrap();
        greet(&discord.http, GUILD, &self.store, &self.vault, time).await?;
        Ok(discord.changes())
    }
}

impl Drop for Data {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

#[tokio::test]
async fn greets_once_a_day_from_the_chosen_hour_in_the_server_zone() {
    let discord = Discord::start(respond).await;
    let data = Data::new("diario", &[(300, 31, 12), (301, 31, 12), (304, 1, 1)]).await;
    // Todavía son las 8:59 en UTC-3.
    let early = data.greet(&discord, "2026-12-31T11:59:59Z").await.unwrap();
    assert!(early.is_empty(), "{early:?}");
    let changes = data.greet(&discord, "2026-12-31T12:00:00Z").await.unwrap();
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert!(changes[0].starts_with("POST /api/v10/channels/200/messages"));
    for expected in [
        "Feliz día, <@300> y <@301>, de prueba @everyone",
        "\"allowed_mentions\":{\"parse\":[],\"users\":[\"300\",\"301\"]",
        "\"nonce\":\"cumple-2026-12-31-0\"",
        "\"enforce_nonce\":true",
    ] {
        assert!(changes[0].contains(expected), "{expected}: {changes:?}");
    }
    // En UTC ya es 1 de enero, pero en el servidor todavía no.
    let again = data.greet(&discord, "2027-01-01T02:59:00Z").await.unwrap();
    assert!(again.is_empty(), "{again:?}");
    // Un arranque tardío saluda igual si sigue siendo el mismo día.
    let late = data.greet(&discord, "2027-01-02T02:59:00Z").await.unwrap();
    assert!(late.len() == 1 && late[0].contains("Feliz día, <@304>, de"));
}

#[tokio::test]
async fn people_who_left_are_deleted_and_not_mentioned() {
    let discord = Discord::start(respond).await;
    let data = Data::new("ausentes", &[(300, 5, 3), (GONE, 5, 3)]).await;
    let changes = data.greet(&discord, "2027-03-05T15:00:00Z").await.unwrap();
    assert!(
        changes.len() == 1 && !changes[0].contains("302"),
        "{changes:?}"
    );
    assert_eq!(data.vault.get(UserId::new(GONE)).await, None);
    assert!(data.vault.get(UserId::new(300)).await.is_some());
}

#[tokio::test]
async fn a_failed_greeting_is_pending_and_deletes_nobody() {
    let discord = Discord::start(respond).await;
    let data = Data::new("fallas", &[(303, 5, 3)]).await;
    assert!(data.greet(&discord, "2027-03-05T15:00:00Z").await.is_err());
    assert!(data.vault.get(UserId::new(303)).await.is_some());

    let data = Data::new("rechazo", &[(300, 5, 3)]).await;
    data.configure(201).await;
    assert!(data.greet(&discord, "2027-03-05T15:00:00Z").await.is_err());
    discord.changes();
    data.configure(200).await;
    let changes = data.greet(&discord, "2027-03-05T15:01:00Z").await.unwrap();
    assert_eq!(changes.len(), 1);

    // Una respuesta ilegible llega después de publicar. No se debe repetir el saludo.
    data.configure(202).await;
    for sent in [1, 0] {
        let changes = data.greet(&discord, "2027-03-05T15:02:00Z").await.unwrap();
        assert_eq!(changes.len(), sent, "{changes:?}");
    }
}

#[test]
fn leap_day_birthdays_move_only_in_common_years() {
    let leap_day = Birthday::new(29, 2).unwrap();
    for (time, expected) in [
        ("2027-02-28T12:00:00Z", true),
        ("2027-03-01T12:00:00Z", false),
        ("2028-02-28T12:00:00Z", false),
        ("2028-02-29T12:00:00Z", true),
        ("2100-02-28T12:00:00Z", true),
    ] {
        let now = Local::at(Timestamp::parse(time).unwrap(), 0).unwrap();
        assert_eq!(now.celebrates(leap_day), expected, "{time}");
    }
}

#[test]
fn many_people_fit_in_a_message() {
    let people = [UserId::new(u64::MAX - 1); PER_MESSAGE];
    let text = render(
        &format!("{}{{personas}}", "x".repeat(990)),
        &people,
        "prueba",
    );
    assert!(text.chars().count() < 2000);
    assert_eq!(text.matches("<@").count(), PER_MESSAGE);
}

fn command(action: &str, options: Value) -> CommandInteraction {
    let options = json!([{"name": action, "type": 1, "options": options}]);
    fake::command("cumple", options, json!({}))
}

fn date(day: i64, month: i64) -> Value {
    json!([{"name": "dia", "type": 4, "value": day}, {"name": "mes", "type": 4, "value": month}])
}

#[tokio::test]
async fn each_person_manages_only_their_own_date() {
    let data = Data::new("propia", &[(300, 5, 3)]).await;
    let run = |action, options| {
        let command = command(action, options);
        let data = &data;
        async move { run(&command, &data.store, Some(&data.vault)).await }
    };
    assert!(run("ver", json!([])).await.contains("No tenés"));
    let text = run("guardar", date(29, 2)).await;
    assert!(
        text.starts_with("Guardé tu cumpleaños, 29 de febrero."),
        "{text}"
    );
    assert!(text.contains("<#200>") && text.contains("/cumple borrar"));
    run("guardar", date(1, 8)).await;
    assert!(run("ver", json!([])).await.contains("1 de agosto"));
    run("borrar", json!([])).await;
    assert_eq!(data.vault.get(UserId::new(104)).await, None);
    assert!(data.vault.get(UserId::new(300)).await.is_some());

    for (day, month) in [(30, 2), (31, 4), (0, 1), (32, 1), (1, 0), (1, 13), (-1, 1)] {
        let text = run("guardar", date(day, month)).await;
        assert!(text.contains("no existe"), "{day}/{month}: {text}");
    }
    data.store
        .change(|settings| settings.birthdays = None)
        .await
        .unwrap();
    let text = run("guardar", date(1, 8)).await;
    assert!(text.contains("No guardé nada"), "{text}");
    assert_eq!(data.vault.get(UserId::new(104)).await, None);
}

#[tokio::test]
async fn saving_after_todays_greeting_announces_next_year() {
    let data = Data::new("tarde", &[]).await;
    let now = Local::at(Timestamp::now(), -3).unwrap();
    let options = date(now.today.day.into(), now.today.month.into());
    let save = command("guardar", options);
    let text = run(&save, &data.store, Some(&data.vault)).await;
    assert!(!text.contains("año que viene"), "{text}");
    let greeted = Some(now.id());
    data.store
        .change(|settings| settings.birthdays.as_mut().unwrap().greeted = greeted)
        .await
        .unwrap();
    let text = run(&save, &data.store, Some(&data.vault)).await;
    assert!(text.contains("año que viene"), "{text}");
    assert_eq!(run(&save, &data.store, None).await, UNAVAILABLE);
}
