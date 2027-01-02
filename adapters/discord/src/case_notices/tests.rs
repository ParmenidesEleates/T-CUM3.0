// SPDX-License-Identifier: AGPL-3.0-only
//! Recorridos con un almacén real y un Discord simulado. Todos los datos son ficticios.
use super::*;
use crate::{
    fake::{self, BOSS, Discord, TestDir},
    translate::tests::GUILD,
};
use bot_application::support::{Actor, Notice, Request};
use serde_json::{Value, json};
use std::fs;

const KEY: [u8; 32] = [7; 32];
const NOW: i64 = 1_800_000_000;
const OWNER: UserId = UserId::new(300);

fn respond(method: &str, path: &str) -> (u16, Value) {
    match (method, path) {
        ("GET", "/guilds/42") => (200, fake::guild(&[fake::role("42", 0, 0)])),
        ("GET", "/guilds/42/members/300") => (200, fake::member("300", "42")),
        ("POST", "/users/@me/channels") => (
            200,
            json!({"id": "700", "type": 1, "recipients": [{"id": "300", "username": "sample"}]}),
        ),
        _ => (200, fake::message()),
    }
}

fn open(dir: &TestDir) -> CaseStore {
    CaseStore::open(dir, GUILD, KEY).unwrap()
}

async fn act(
    store: &CaseStore,
    actor: Actor<'_, UserId>,
    event: u64,
    request: Request<UserId, InteractionId>,
) {
    let result = store.handle(GUILD, actor, event.into(), NOW, request).await;
    assert!(matches!(result, Ok(Ok(_))));
}

fn reply() -> Request<UserId, InteractionId> {
    Request::Reply {
        id: 10.into(),
        text: "Respuesta muy privada".into(),
    }
}

/// Caso con los avisos activos y una respuesta del equipo.
async fn pending(dir: &TestDir) -> CaseStore {
    let store = open(dir);
    act(&store, BOSS, 1, Request::Enable(true)).await;
    act(
        &store,
        Actor::Member(OWNER),
        10,
        Request::Open("Tema muy privado".into()),
    )
    .await;
    act(&store, Actor::Member(OWNER), 11, Request::Alerts(true)).await;
    act(&store, BOSS, 12, reply()).await;
    store
}

async fn notice(store: &CaseStore) -> Notice {
    store.owned(OWNER, NOW).await[0].track.notice
}

async fn run(discord: &Discord, store: &CaseStore) -> Result<(), &'static str> {
    tick(&discord.http, GUILD, store, || NOW, &Dispatches::default()).await
}

#[tokio::test]
async fn r14_distinct_notices_within_one_second() {
    let dir = TestDir::new("aviso");
    let store = pending(&dir).await;
    let discord = Discord::start(respond).await;
    run(&discord, &store).await.unwrap();
    let sent = discord.changes();
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert!(
        sent[1].contains("/channels/700/messages") && sent[1].contains("prueba"),
        "{sent:?}"
    );
    for private in ["privad", "500", "`10`"] {
        assert!(!sent[1].contains(private), "{sent:?}");
    }
    assert!(notice(&store).await == Notice::Sent);
    // Otra respuesta no manda otro mientras no mire el caso. Un reinicio tampoco.
    act(&store, BOSS, 13, reply()).await;
    run(&discord, &store).await.unwrap();
    let store = open(&dir);
    run(&discord, &store).await.unwrap();
    assert!(discord.changes().is_empty());
    let read = Request::Read {
        id: 10.into(),
        page: None,
    };
    act(&store, Actor::Member(OWNER), 14, read).await;
    act(&store, BOSS, 15, reply()).await;
    // En el mismo segundo no es una repetición: Discord descartaría una marca igual.
    let (store, dispatches) = (open(&dir), Dispatches::default());
    let later = || NOW;
    tick(&discord.http, GUILD, &store, later, &dispatches)
        .await
        .unwrap();
    let again = discord.changes();
    let nonce = |sent: &str| {
        let (_, rest) = sent.split_once(r#""nonce":""#).unwrap();
        rest.split_once('"').unwrap().0.to_owned()
    };
    assert_eq!(again.len(), 2);
    assert!(nonce(&again[1]) != nonce(&sent[1]) && nonce(&again[1]).len() <= 25);
}

#[tokio::test]
async fn closed_direct_messages_leave_the_mark_in_the_bot() {
    for (status, blocked, expected, requests) in [
        (403, "/channels/700/messages", Notice::Failed, 2),
        (403, "/users/@me/channels", Notice::Failed, 1),
        (500, "/channels/700/messages", Notice::Unsure, 2),
    ] {
        let dir = TestDir::new("aviso-rechazado");
        let store = pending(&dir).await;
        let discord = Discord::start(move |method: &str, path: &str| match path {
            path if path == blocked => (status, json!({"code": 50007, "message": "x"})),
            _ => respond(method, path),
        })
        .await;
        run(&discord, &store).await.unwrap();
        let sent = discord.changes();
        // Nunca un canal del servidor, ni un segundo intento.
        assert!(sent.len() >= requests, "{sent:?}");
        assert!(
            sent.iter()
                .all(|s| s.contains("/users/@me/channels") || s.contains("/channels/700/"))
        );
        assert!(notice(&store).await == expected, "{blocked}");
        assert!(notice(&open(&dir)).await == expected);
        run(&discord, &store).await.unwrap();
        assert!(discord.changes().is_empty());
    }
}

#[tokio::test]
async fn leaving_or_expiring_cancels_the_notice() {
    let discord = Discord::start(respond).await;
    let dir = TestDir::new("aviso-salida");
    let store = pending(&dir).await;
    store.depart(OWNER).await.unwrap();
    run(&discord, &store).await.unwrap();
    assert!(discord.changes().is_empty());

    let dir = TestDir::new("aviso-vencido");
    let store = pending(&dir).await;
    let later = || NOW + bot_application::support::RETENTION_SECONDS;
    let dispatches = Dispatches::default();
    tick(&discord.http, GUILD, &store, later, &dispatches)
        .await
        .unwrap();
    assert!(discord.changes().is_empty());

    // Se fue mientras el bot no estaba conectado.
    let dir = TestDir::new("aviso-ausente");
    let store = pending(&dir).await;
    let gone = Discord::start(|method: &str, path: &str| match path {
        "/guilds/42/members/300" => (404, json!({"code": 10007, "message": "Unknown Member"})),
        _ => respond(method, path),
    })
    .await;
    run(&gone, &store).await.unwrap();
    assert!(gone.changes().is_empty());
    let track = &store.owned(OWNER, NOW).await[0].track;
    assert!(track.notice == Notice::None && !track.alerts);
}

#[tokio::test]
async fn nothing_is_sent_without_saving_the_reservation() {
    let dir = TestDir::new("aviso-disco");
    let store = pending(&dir).await;
    let discord = Discord::start(respond).await;
    let block = dir.join("soporte-42.tmp");
    fs::create_dir(&block).unwrap();
    assert!(run(&discord, &store).await.is_err());
    assert!(discord.changes().is_empty());
    fs::remove_dir(&block).unwrap();
    // Un corte después de reservarlo: no se sabe si salió y no se repite.
    assert!(store.claim(NOW).await.unwrap().is_some());
    let store = open(&dir);
    assert!(notice(&store).await == Notice::Unsure);
    run(&discord, &store).await.unwrap();
    assert!(discord.changes().is_empty());
    // Durante el cierre no empieza ninguno.
    act(
        &store,
        Actor::Member(OWNER),
        20,
        Request::Read {
            id: 10.into(),
            page: None,
        },
    )
    .await;
    act(&store, BOSS, 21, reply()).await;
    let closing = Dispatches::default();
    closing.drain().await;
    tick(&discord.http, GUILD, &store, || NOW, &closing)
        .await
        .unwrap();
    assert!(discord.changes().is_empty() && store.has_notices().await);
}

#[tokio::test]
async fn r14_pause_invalidates_a_reserved_send() {
    let dir = TestDir::new("pausa");
    let store = pending(&dir).await;
    let (person, case, reservation) = store.claim(NOW).await.unwrap().unwrap();
    act(&store, BOSS, 13, Request::Enable(false)).await;
    let discord = Discord::start(respond).await;
    deliver(
        &discord.http,
        (GUILD, "prueba"),
        &store,
        (person, case),
        reservation,
    )
    .await;
    assert!(
        !discord
            .changes()
            .iter()
            .any(|line| line.contains("/messages"))
    );
}
