// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::{
    fake::{self, Discord, TestDir, member, role},
    settings::{Greeting, Settings},
    translate::tests::GUILD,
};
use futures_util::FutureExt;
use serde_json::{Value, json};
use serenity::all::{ChannelId, HttpBuilder};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    task::unconstrained,
};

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

fn greeting(channel: u64) -> Greeting {
    Greeting {
        channel: ChannelId::new(channel),
        text: "Feliz día, {personas}, de {servidor} @everyone".into(),
        hour: 9,
        offset: -3,
        greeted: None,
    }
}

/// Atiende los envíos según su orden y el resto como siempre.
fn on_post(
    answer: impl Fn(usize) -> u16 + Send + Sync + 'static,
) -> impl Fn(&str, &str) -> (u16, Value) + Send + Sync + 'static {
    let sent = AtomicUsize::new(0);
    move |method, path| {
        if method != "POST" {
            return respond(method, path);
        }
        match answer(sent.fetch_add(1, Ordering::SeqCst)) {
            200 => (200, fake::message()),
            status => (status, json!({"code": 0, "message": "x"})),
        }
    }
}

/// Completa un cambio dentro del simulador, que no es asíncrono. Los archivos están libres
/// porque nadie espera con ellos tomados. Sin `unconstrained`, Tokio puede ceder el turno.
fn at_once<T>(change: impl Future<Output = T>) -> T {
    unconstrained(change).now_or_never().unwrap()
}

#[tokio::test]
async fn immediate_changes_ignore_the_task_budget() {
    let data = tokio::sync::Mutex::new(());
    let ready = (0..1000).take_while(|_| data.lock().now_or_never().is_some());
    assert!(ready.count() < 1000);
    drop(at_once(data.lock()));
}

/// Más personas de las que entran en un mensaje.
fn crowd() -> Vec<(u64, u8, u8)> {
    (0..=PER_MESSAGE as u64).map(|n| (400 + n, 5, 3)).collect()
}

fn nonce(request: &str) -> &str {
    let (_, rest) = request.split_once("\"nonce\":\"").unwrap();
    rest.split_once('"').unwrap().0
}

/// Busca el identificador completo. El valor aleatorio puede contener las mismas cifras.
fn names(request: &str, user: u64) -> bool {
    request.contains(&format!("<@{user}>")) || request.contains(&format!("\"{user}\""))
}

/// Archivos propios de cada prueba. Se borran al terminar.
struct Data {
    folder: TestDir,
    store: Store,
    vault: Arc<Vault>,
}

impl Data {
    async fn new(name: &str, people: &[(u64, u8, u8)]) -> Self {
        let folder = TestDir::new(name);
        let vault = Arc::new(Vault::open(&folder, GUILD, [7; 32]).unwrap());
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
        let change = |settings: &mut Settings| settings.birthdays = Some(greeting(channel));
        self.store.change(change).await.unwrap();
    }

    async fn greeted(&self) -> Option<String> {
        self.store.get().await.birthdays?.greeted
    }

    /// Vuelve a leer los archivos, como un reinicio del bot.
    fn restart(&mut self) {
        self.store = Store::at(Some(&self.folder), GUILD).unwrap();
        self.vault = Arc::new(Vault::open(&self.folder, GUILD, [7; 32]).unwrap());
    }

    async fn greet_until(
        &self,
        discord: &Discord,
        time: &str,
        dispatches: &Dispatches,
    ) -> serenity::Result<()> {
        let time = Timestamp::parse(time).unwrap();
        let (http, store, vault) = (&discord.http, &self.store, &self.vault);
        super::greet(http, GUILD, store, vault, time, dispatches).await
    }

    async fn greet(&self, discord: &Discord, time: &str) -> serenity::Result<Vec<String>> {
        self.greet_until(discord, time, &Dispatches::default())
            .await?;
        Ok(discord.changes())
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
        "\"nonce\":\"cumple-",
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
        changes.len() == 1 && !names(&changes[0], 302),
        "{changes:?}"
    );
    assert_eq!(data.vault.get(UserId::new(GONE)).await, None);
    assert!(data.vault.get(UserId::new(300)).await.is_some());
}

#[tokio::test]
async fn only_an_unknown_member_loses_the_date() {
    let code = |code: u16| json!({"code": code, "message": "x"});
    for (status, body) in [
        // Servidor desconocido, error general y una respuesta que no es de Discord.
        (404, code(10004)),
        (404, code(0)),
        (404, Value::Null),
        // El código solo vale junto con el estado 404.
        (403, code(10007)),
        (500, code(10007)),
    ] {
        let answer = body.clone();
        let discord = Discord::start(move |method: &str, path: &str| match path {
            "/guilds/42/members/300" => (status, answer.clone()),
            _ => respond(method, path),
        })
        .await;
        let data = Data::new("otro-404", &[(300, 5, 3), (301, 5, 3)]).await;
        let result = data.greet(&discord, "2027-03-05T15:00:00Z").await;
        assert!(result.is_err(), "{status} {body}");
        assert!(discord.changes().is_empty());
        let kept = data.vault.matching(|_| true).await;
        assert_eq!(kept, [300, 301].map(UserId::new), "{status} {body}");
        // El día sigue abierto y el saludo sale cuando Discord se recupera.
        assert_eq!(data.greeted().await, None);
        let discord = Discord::start(respond).await;
        let changes = data.greet(&discord, "2027-03-05T16:00:00Z").await.unwrap();
        assert!(changes[0].contains("<@300> y <@301>"), "{changes:?}");
    }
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
    let data = Data::new("ilegible", &[(300, 5, 3)]).await;
    data.configure(202).await;
    for sent in [1, 0] {
        let changes = data.greet(&discord, "2027-03-05T15:02:00Z").await.unwrap();
        assert_eq!(changes.len(), sent, "{changes:?}");
    }
}

#[tokio::test]
async fn a_marker_that_cannot_be_saved_does_not_repeat_the_greeting() {
    let discord = Discord::start(respond).await;
    let mut data = Data::new("marcador", &[(300, 5, 3)]).await;
    // Sin carpeta, los ajustes se leen pero nunca se guardan.
    data.store = Store::fixed(Settings {
        birthdays: Some(greeting(200)),
        ..Settings::default()
    });
    for (time, sent) in [("15:00:00", 1), ("15:01:00", 0), ("23:00:00", 0)] {
        let changes = data.greet(&discord, &format!("2027-03-05T{time}Z")).await;
        assert_eq!(changes.unwrap().len(), sent, "{time}");
    }
    assert_eq!(data.greeted().await, None);
    // Después de reiniciar tampoco se repite y el día queda cerrado.
    data.restart();
    let changes = data.greet(&discord, "2027-03-05T23:30:00Z").await.unwrap();
    assert!(changes.is_empty(), "{changes:?}");
    assert_eq!(data.greeted().await.as_deref(), Some("2027-03-05"));
    // El año siguiente recibe su saludo.
    let changes = data.greet(&discord, "2028-03-05T15:00:00Z").await.unwrap();
    assert_eq!(changes.len(), 1);
}

#[tokio::test]
async fn without_saving_the_claim_nothing_is_published() {
    let discord = Discord::start(respond).await;
    let data = Data::new("reserva-disco", &[(300, 5, 3)]).await;
    let block = data.folder.join("cumples-42.tmp");
    std::fs::create_dir(&block).unwrap();
    let changes = data.greet(&discord, "2027-03-05T15:00:00Z").await.unwrap();
    assert!(changes.is_empty(), "{changes:?}");
    assert_eq!(data.greeted().await, None);
    std::fs::remove_dir(&block).unwrap();
    let changes = data.greet(&discord, "2027-03-05T15:01:00Z").await.unwrap();
    assert_eq!(changes.len(), 1);
}

#[tokio::test]
async fn a_rejected_batch_is_retried_without_repeating_the_previous_ones() {
    let discord = Discord::start(on_post(|sent| if sent == 1 { 403 } else { 200 })).await;
    let mut data = Data::new("lotes", &crowd()).await;
    assert!(data.greet(&discord, "2027-03-05T15:00:00Z").await.is_err());
    let first = discord.changes();
    assert_eq!(first.len(), 2);
    assert!(first[0].contains("<@400>") && first[1].contains("<@430>"));
    assert_eq!(data.greeted().await, None);

    data.restart();
    let retry = data.greet(&discord, "2027-03-05T16:00:00Z").await.unwrap();
    assert_eq!(retry.len(), 1);
    assert!(retry[0].contains("Feliz día, <@430>, de"), "{retry:?}");
    // Si se repitiera un valor anterior, Discord descartaría el mensaje nuevo.
    assert!(!first.iter().any(|sent| nonce(sent) == nonce(&retry[0])));
    assert!(nonce(&retry[0]).len() <= 25);
    assert_eq!(data.greeted().await.as_deref(), Some("2027-03-05"));
}

#[tokio::test]
async fn an_uncertain_result_is_retried_at_once_and_never_later() {
    let discord = Discord::start(on_post(|sent| if sent == 0 { 500 } else { 200 })).await;
    let data = Data::new("dudoso", &[(300, 5, 3)]).await;
    let changes = data.greet(&discord, "2027-03-05T15:00:00Z").await.unwrap();
    // Con el mismo valor, Discord descarta la copia si el primero había llegado.
    assert_eq!(changes.len(), 2);
    assert_eq!(nonce(&changes[0]), nonce(&changes[1]));

    let discord = Discord::start(on_post(|_| 500)).await;
    let data = Data::new("sin-confirmar", &[(300, 5, 3)]).await;
    assert!(data.greet(&discord, "2027-03-05T15:00:00Z").await.is_err());
    assert_eq!(discord.changes().len(), 2);
    let changes = data.greet(&discord, "2027-03-05T15:10:00Z").await.unwrap();
    assert!(changes.is_empty(), "{changes:?}");
}

#[tokio::test]
async fn a_retry_leaves_out_whoever_withdrew() {
    let data = Data::new("baja-reintento", &[(300, 5, 3), (301, 5, 3)]).await;
    let vault = data.vault.clone();
    let discord = Discord::start(on_post(move |sent| {
        if sent > 0 {
            return 200;
        }
        let removal = vault.remove(UserId::new(301));
        at_once(removal).unwrap();
        500
    }))
    .await;
    let changes = data.greet(&discord, "2027-03-05T15:00:00Z").await.unwrap();
    assert_eq!(changes.len(), 2);
    assert!(changes[1].contains("Feliz día, <@300>, de") && !names(&changes[1], 301));
    // Si el primero había llegado, Discord no publica el segundo.
    assert_eq!(nonce(&changes[0]), nonce(&changes[1]));
}

#[tokio::test]
async fn a_retry_needs_the_same_settings_and_someone_to_greet() {
    type Change = fn(&Data);
    let off = |data: &Data| {
        let change = |settings: &mut Settings| settings.birthdays = None;
        at_once(data.store.change(change)).unwrap();
    };
    let moved = |data: &Data| at_once(data.configure(203));
    let removed = |data: &Data| {
        let removal = data.vault.remove(UserId::new(300));
        at_once(removal).unwrap();
    };
    let cases: [(&str, Change); 3] = [("apagar", off), ("mover", moved), ("borrar", removed)];
    for (name, change) in cases {
        let data = Arc::new(Data::new(name, &[(300, 5, 3)]).await);
        let shared = data.clone();
        let discord = Discord::start(on_post(move |_| {
            change(&shared);
            500
        }))
        .await;
        for time in ["2027-03-05T15:00:00Z", "2027-03-05T15:01:00Z"] {
            let _ = data
                .greet_until(&discord, time, &Dispatches::default())
                .await;
        }
        assert_eq!(discord.changes().len(), 1, "{name}");
    }
}

/// Recibe un envío completo sin responderlo.
async fn receive(listener: &TcpListener) -> (TcpStream, String) {
    let (mut stream, _) = listener.accept().await.unwrap();
    let mut text = String::new();
    while !text.contains("\"enforce_nonce\":true") {
        let mut chunk = [0; 4096];
        let read = stream.read(&mut chunk).await.unwrap();
        assert!(read > 0, "Pedido incompleto");
        text.push_str(&String::from_utf8_lossy(&chunk[..read]));
    }
    (stream, text)
}

/// Serenity también espera y reenvía por su cuenta cuando Discord limita los pedidos.
#[tokio::test]
async fn withdrawing_during_a_slow_request_abandons_it() {
    let data = Data::new("demora", &[(300, 5, 3), (301, 5, 3)]).await;
    let (users, day) = ([300, 301].map(UserId::new), "2027-03-05");
    data.vault.claim(&users, day, |_| true).await.unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let http = HttpBuilder::new("prueba")
        .proxy(format!("http://{}", listener.local_addr().unwrap()))
        .ratelimiter_disabled(true)
        .build();
    let server = async {
        let (waiting, first) = receive(&listener).await;
        data.vault.remove(users[1]).await.unwrap();
        // El primer envío sigue sin respuesta cuando llega el segundo.
        let (mut stream, second) = receive(&listener).await;
        let answer = b"HTTP/1.1 200 x\r\nConnection: close\r\nContent-Length: 2\r\n\r\n{}";
        stream.write_all(answer).await.unwrap();
        drop(waiting);
        (first, second)
    };
    let round = Round {
        http: &http,
        store: &data.store,
        vault: &data.vault,
        greeting: &greeting(200),
        now: &local(Timestamp::parse("2027-03-05T15:00:00Z").unwrap(), -3).unwrap(),
        day,
        server: "prueba",
    };
    let sending = round.publish(&users, "cumple-x");
    let both = async { tokio::join!(sending, server) };
    let (result, (first, second)) = timeout(Duration::from_secs(10), both).await.unwrap();
    result.unwrap();
    assert!(names(&first, 301) && names(&second, 300) && !names(&second, 301));
    assert_eq!(nonce(&first), nonce(&second));
}

#[tokio::test]
async fn different_recipients_never_share_a_nonce() {
    let discord = Discord::start(respond).await;
    let data = Data::new("valores", &crowd()).await;
    // El reloj puede retroceder y repetir el mismo segundo.
    let time = "2027-03-05T15:00:00Z";
    let mut sent = data.greet(&discord, time).await.unwrap();
    data.configure(200).await;
    let date = Birthday { day: 5, month: 3 };
    data.vault.set(UserId::new(300), date).await.unwrap();
    sent.extend(data.greet(&discord, time).await.unwrap());
    assert_eq!(sent.len(), 3);
    let nonces: std::collections::HashSet<_> = sent.iter().map(|sent| nonce(sent)).collect();
    assert_eq!(nonces.len(), 3, "{nonces:?}");
    // Discord admite hasta 25 caracteres.
    assert!(nonces.iter().all(|nonce| nonce.len() <= 25));
}

#[tokio::test]
async fn a_message_that_never_left_is_pending_again() {
    let data = Data::new("sin-red", &[(300, 5, 3)]).await;
    let (user, day) = ([UserId::new(300)], "2027-03-05");
    data.vault.claim(&user, day, |_| true).await.unwrap();
    let discord = Discord::start(respond).await;
    let http = discord.client();
    drop(discord);
    tokio::task::yield_now().await;
    let round = Round {
        http: &http,
        store: &data.store,
        vault: &data.vault,
        greeting: &greeting(200),
        now: &local(Timestamp::parse("2027-03-05T15:00:00Z").unwrap(), -3).unwrap(),
        day,
        server: "prueba",
    };
    assert!(round.publish(&user, "cumple-x").await.is_err());
    assert_eq!(data.vault.pending(day, |_| true).await, user);
}

#[tokio::test]
async fn a_change_while_sending_stops_the_rest_and_keeps_the_new_settings() {
    let data = Data::new("cambio", &crowd()).await;
    let store = data.store.clone();
    let discord = Discord::start(on_post(move |sent| {
        if sent == 0 {
            let change = |settings: &mut Settings| settings.birthdays = Some(greeting(203));
            at_once(store.change(change)).unwrap();
        }
        200
    }))
    .await;
    let changes = data.greet(&discord, "2027-03-05T15:00:00Z").await.unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(data.store.get().await.birthdays, Some(greeting(203)));
    // El resto sale una sola vez, con la configuración nueva.
    let changes = data.greet(&discord, "2027-03-05T15:01:00Z").await.unwrap();
    assert_eq!(changes.len(), 1);
    assert!(changes[0].contains("/channels/203/") && changes[0].contains("día, <@430>, de"));
    assert_eq!(data.greeted().await.as_deref(), Some("2027-03-05"));
}

#[tokio::test]
async fn a_change_during_the_last_message_does_not_receive_its_marker() {
    let data = Data::new("ultimo", &[(300, 5, 3)]).await;
    let store = data.store.clone();
    let discord = Discord::start(on_post(move |_| {
        let change = |settings: &mut Settings| settings.birthdays = Some(greeting(203));
        at_once(store.change(change)).unwrap();
        200
    }))
    .await;
    let changes = data.greet(&discord, "2027-03-05T15:00:00Z").await.unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(data.store.get().await.birthdays, Some(greeting(203)));
    // Quien ya recibió su saludo no recibe otro en el canal nuevo.
    let changes = data.greet(&discord, "2027-03-05T15:01:00Z").await.unwrap();
    assert!(changes.is_empty(), "{changes:?}");
}

#[tokio::test]
async fn closing_while_sending_leaves_the_rest_for_the_next_session() {
    let mut data = Data::new("cierre", &crowd()).await;
    let dispatches = Arc::new(Dispatches::default());
    let shared = dispatches.clone();
    let waited = Arc::new(AtomicUsize::new(0));
    let count = waited.clone();
    let discord = Discord::start(on_post(move |_| {
        // El cierre tiene que esperar el envío en curso.
        if shared.drain().now_or_never().is_none() {
            count.fetch_add(1, Ordering::SeqCst);
        }
        200
    }))
    .await;
    let time = "2027-03-05T15:00:00Z";
    data.greet_until(&discord, time, &dispatches).await.unwrap();
    assert_eq!(discord.changes().len(), 1);
    assert_eq!(waited.load(Ordering::SeqCst), 1);
    dispatches.drain().now_or_never().unwrap();
    // Con el cierre iniciado no se reserva a nadie más.
    data.greet_until(&discord, time, &dispatches).await.unwrap();
    assert!(discord.changes().is_empty());
    assert_eq!(data.greeted().await, None);

    data.restart();
    let discord = Discord::start(respond).await;
    let changes = data.greet(&discord, "2027-03-05T15:01:00Z").await.unwrap();
    assert_eq!(changes.len(), 1);
    assert!(changes[0].contains("día, <@430>, de"));
    assert_eq!(data.greeted().await.as_deref(), Some("2027-03-05"));
}

#[tokio::test]
async fn waiting_for_the_next_review_does_not_delay_the_close() {
    let discord = Discord::start(respond).await;
    let data = Data::new("espera", &[(300, 5, 3)]).await;
    let dispatches = Dispatches::default();
    let (store, vault) = (&data.store, Some(&*data.vault));
    let mut greetings = pin!(greet_daily(&discord.http, GUILD, store, vault, &dispatches));
    assert!(greetings.as_mut().now_or_never().is_none());
    dispatches.drain().now_or_never().unwrap();
}

#[tokio::test]
async fn turning_greetings_off_while_sending_stops_the_rest() {
    let data = Data::new("apagado", &crowd()).await;
    let store = data.store.clone();
    let discord = Discord::start(on_post(move |_| {
        let change = |settings: &mut Settings| settings.birthdays = None;
        at_once(store.change(change)).unwrap();
        200
    }))
    .await;
    let changes = data.greet(&discord, "2027-03-05T15:00:00Z").await.unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(data.store.get().await.birthdays, None);
}

#[tokio::test]
async fn deleting_the_date_while_sending_prevents_the_mention() {
    let data = Data::new("baja", &crowd()).await;
    let vault = data.vault.clone();
    let discord = Discord::start(on_post(move |_| {
        let removal = vault.remove(UserId::new(430));
        at_once(removal).unwrap();
        200
    }))
    .await;
    let changes = data.greet(&discord, "2027-03-05T15:00:00Z").await.unwrap();
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert!(!names(&changes[0], 430));
}

#[tokio::test]
async fn an_impossible_stored_date_is_kept_and_affects_nobody_else() {
    let people = [(104, 0, 0), (301, 31, 13), (300, 5, 3), (302, 40, 3)];
    let mut data = Data::new("invalida", &people).await;
    data.restart();
    let show = command("ver", json!([]));
    let text = run(&show, &data.store, Some(&data.vault)).await;
    assert!(text.contains("no es válida"), "{text}");
    let discord = Discord::start(respond).await;
    let changes = data.greet(&discord, "2027-03-05T15:00:00Z").await.unwrap();
    assert!(changes.len() == 1 && changes[0].contains("Feliz día, <@300>, de"));
    data.restart();
    for (id, day, month) in people {
        let kept = data.vault.get(UserId::new(id)).await;
        assert_eq!(kept, Some(Birthday { day, month }));
    }
}

#[test]
fn the_offset_moves_the_day_and_the_hour() {
    let at = |time, offset| local(Timestamp::parse(time).unwrap(), offset).unwrap();
    let now = at("2027-01-01T02:59:00Z", -3);
    assert_eq!((now.day_id().as_str(), now.hour()), ("2026-12-31", 23));
    let now = at("2028-02-28T11:00:00Z", 13);
    assert_eq!((now.day_id().as_str(), now.hour()), ("2028-02-29", 0));
}

/// Contenido y personas que Discord puede notificar.
fn published(request: &str) -> (String, Vec<u64>) {
    let body = &request[request.find('{').unwrap()..=request.rfind('}').unwrap()];
    let body: Value = serde_json::from_str(body).unwrap();
    let users = body["allowed_mentions"]["users"].as_array().unwrap();
    let users = users.iter().map(|id| id.as_str().unwrap().parse().unwrap());
    assert_eq!(body["allowed_mentions"]["parse"], json!([]));
    assert_eq!(body["allowed_mentions"]["roles"], json!([]));
    (body["content"].as_str().unwrap().into(), users.collect())
}

#[tokio::test]
async fn a_long_server_name_never_hides_the_people_greeted() {
    let ids: Vec<_> = (0..PER_MESSAGE as u64).map(|n| u64::MAX - 1 - n).collect();
    let people: Vec<_> = ids.iter().map(|id| (*id, 5, 3)).collect();
    let repeated = "{servidor}".repeat(99);
    // Nombres de 100 caracteres, el máximo de Discord.
    for name in [
        "🎂".repeat(100),
        "x".repeat(100),
        format!("{{personas}}{{servidor}}<@999>{}", "ñ".repeat(74)),
    ] {
        for text in [
            format!("{repeated}{{personas}}"),
            format!("{{personas}}{repeated}"),
            format!("{0}{{personas}}{0}", "{servidor}".repeat(49)),
        ] {
            assert!(text.chars().count() <= 1000);
            let server = name.clone();
            let discord = Discord::start(move |method: &str, path: &str| {
                let (status, mut answer) = respond(method, path);
                if path == "/guilds/42" {
                    answer["name"] = json!(server);
                }
                (status, answer)
            })
            .await;
            let data = Data::new("plantilla", &people).await;
            let mut greeting = greeting(200);
            greeting.text = text;
            let change = |settings: &mut Settings| settings.birthdays = Some(greeting);
            data.store.change(change).await.unwrap();
            let changes = data.greet(&discord, "2027-03-05T15:00:00Z").await.unwrap();
            assert_eq!(changes.len(), 1);
            let (content, notified) = published(&changes[0]);
            assert!(content.encode_utf16().count() <= 2000);
            assert_eq!(notified, ids);
            for id in &ids {
                assert_eq!(content.matches(&format!("<@{id}>")).count(), 1, "{content}");
            }
        }
    }
}

#[tokio::test]
async fn a_template_without_one_place_for_people_keeps_the_day_open() {
    let discord = Discord::start(respond).await;
    let data = Data::new("sin-marca", &[(300, 5, 3)]).await;
    for text in ["", "Feliz día", "{personas} {personas}"] {
        let change =
            |settings: &mut Settings| settings.birthdays.as_mut().unwrap().text = text.into();
        data.store.change(change).await.unwrap();
        let changes = data.greet(&discord, "2027-03-05T15:00:00Z").await.unwrap();
        assert!(changes.is_empty(), "{text}: {changes:?}");
        assert_eq!(data.greeted().await, None);
        assert!(!data.vault.greeted(UserId::new(300), "2027-03-05").await);
    }
    // Al corregir el texto, el saludo sale el mismo día.
    data.configure(200).await;
    let changes = data.greet(&discord, "2027-03-05T16:00:00Z").await.unwrap();
    assert_eq!(changes.len(), 1);
}

#[tokio::test]
async fn an_unsaved_departure_is_retried_even_with_greetings_off_or_paused() {
    let discord = Discord::start(respond).await;
    let mut data = Data::new("baja-pendiente", &[(GONE, 5, 3)]).await;
    let block = data.folder.join("cumples-42.tmp");
    std::fs::create_dir(&block).unwrap();
    // Discord confirma la ausencia, pero no se puede escribir.
    let changes = data.greet(&discord, "2027-03-05T15:00:00Z").await.unwrap();
    assert!(changes.is_empty(), "{changes:?}");
    assert_eq!(data.vault.get(UserId::new(GONE)).await, None);
    std::fs::remove_dir(&block).unwrap();

    data.store
        .change(|settings| settings.birthdays = None)
        .await
        .unwrap();
    let paused = Instant::now() + Duration::from_secs(3600);
    let mut resume = paused;
    let time = Timestamp::parse("2027-03-05T15:01:00Z").unwrap();
    daily(
        &discord.http,
        GUILD,
        &data.store,
        &data.vault,
        time,
        &mut resume,
        &Dispatches::default(),
    )
    .await;
    assert_eq!(resume, paused);
    data.restart();
    assert_eq!(data.vault.get(UserId::new(GONE)).await, None);
}

#[tokio::test]
async fn a_rejection_pauses_the_greetings_for_an_hour() {
    let discord = Discord::start(respond).await;
    let data = Data::new("pausa", &[(300, 5, 3)]).await;
    data.configure(201).await;
    let mut resume = Instant::now();
    let dispatches = Dispatches::default();
    for sent in [1, 0] {
        let time = Timestamp::parse("2027-03-05T15:00:00Z").unwrap();
        let (http, store, vault) = (&discord.http, &data.store, &data.vault);
        daily(http, GUILD, store, vault, time, &mut resume, &dispatches).await;
        assert_eq!(discord.changes().len(), sent);
    }
    assert!(resume > Instant::now() + Duration::from_secs(3500));
}

#[tokio::test]
async fn enrolling_during_the_membership_check_keeps_the_new_date() {
    let data = Data::new("regreso", &[(GONE, 5, 3)]).await;
    let vault = data.vault.clone();
    let discord = Discord::start(move |method: &str, path: &str| {
        if path == "/guilds/42/members/302" {
            let date = Birthday { day: 5, month: 3 };
            at_once(vault.set(UserId::new(GONE), date)).unwrap();
        }
        respond(method, path)
    })
    .await;
    let changes = data.greet(&discord, "2027-03-05T15:00:00Z").await.unwrap();
    assert!(changes.is_empty(), "{changes:?}");
    assert!(data.vault.get(UserId::new(GONE)).await.is_some());
    // La próxima revisión vuelve a consultar.
    assert_eq!(data.greeted().await, None);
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

/// Estos pedidos no consultan a Discord.
async fn run(command: &CommandInteraction, store: &Store, vault: Option<&Vault>) -> String {
    let http = Http::new("prueba");
    super::run(&http, GUILD, command, store, vault, Timestamp::now()).await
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
async fn repeated_options_change_nothing() {
    let data = Data::new("dobles", &[(104, 1, 8)]).await;
    let day = |value: i64| json!({"name": "dia", "type": 4, "value": value});
    let month = |value: i64| json!({"name": "mes", "type": 4, "value": value});
    for options in [
        json!([day(5), day(6), month(3)]),
        json!([day(5), month(3), month(4)]),
        json!([day(5), month(3), day(5)]),
    ] {
        let save = command("guardar", options.clone());
        let text = run(&save, &data.store, Some(&data.vault)).await;
        assert!(text.contains("Revisá el día y el mes"), "{options}: {text}");
        let kept = data.vault.get(UserId::new(104)).await;
        assert_eq!(kept, Some(Birthday { day: 1, month: 8 }), "{options}");
    }
}

#[tokio::test]
async fn saving_after_todays_greeting_announces_next_year() {
    let data = Data::new("tarde", &[]).await;
    let now = local(Timestamp::now(), -3).unwrap();
    let options = date(now.today().day().into(), now.today().month().into());
    let save = command("guardar", options);
    let text = run(&save, &data.store, Some(&data.vault)).await;
    assert!(!text.contains("año que viene"), "{text}");
    let greeted = Some(now.day_id());
    data.store
        .change(|settings| settings.birthdays.as_mut().unwrap().greeted = greeted)
        .await
        .unwrap();
    let text = run(&save, &data.store, Some(&data.vault)).await;
    assert!(text.contains("año que viene"), "{text}");
    assert_eq!(run(&save, &data.store, None).await, UNAVAILABLE);

    // También si el saludo salió, pero el día quedó sin cerrar.
    data.configure(200).await;
    let user = UserId::new(104);
    let claimed = data.vault.claim(&[user], &now.day_id(), |_| true).await;
    assert_eq!(claimed.unwrap(), [user]);
    let text = run(&save, &data.store, Some(&data.vault)).await;
    assert!(text.contains("año que viene"), "{text}");
}

async fn ask(discord: &Discord, data: &Data, time: &str, action: &str, options: Value) -> String {
    let (command, time) = (command(action, options), Timestamp::parse(time).unwrap());
    let vault = Some(&*data.vault);
    super::run(&discord.http, GUILD, &command, &data.store, vault, time).await
}

fn choice(name: &str, value: bool) -> Value {
    json!([{"name": name, "type": 5, "value": value}])
}

#[tokio::test]
async fn the_calendar_and_the_greeting_are_accepted_separately() {
    const MORNING: &str = "2027-03-05T15:00:00Z";
    let data = Data::new("permisos", &[(104, 5, 3), (300, 5, 3)]).await;
    let discord = Discord::start(respond).await;
    let march = json!([{"name": "mes", "type": 4, "value": 3}]);
    let ask = async |action: &str, options: Value| {
        super::tests::ask(&discord, &data, MORNING, action, options).await
    };
    // Con el saludo activo nadie aparece hasta aceptarlo.
    for (action, options) in [("proximos", json!([])), ("calendario", march.clone())] {
        let text = ask(action, options).await;
        assert!(text.contains("Nadie que haya aceptado"), "{text}");
    }
    assert!(
        ask("visibilidad", choice("mostrar", true))
            .await
            .starts_with("Listo")
    );
    for (action, options) in [("proximos", json!([])), ("calendario", march)] {
        let text = ask(action, options).await;
        assert!(text.contains("5 de marzo · sample"), "{text}");
        assert_eq!(text.matches("sample").count(), 1, "{text}");
        assert!(!text.contains("<@") && !text.contains("2027"), "{text}");
    }
    // Apagar el saludo no quita del calendario.
    ask("saludo", choice("activar", false)).await;
    let state = ask("ver", json!([])).await;
    assert!(state.contains("aparecés, con tu nombre") && state.contains("Saludo: apagado"));
    let text = ask("guardar", date(5, 3)).await;
    assert!(text.contains("sigue apagado"), "{text}");
    let changes = data.greet(&discord, MORNING).await.unwrap();
    assert!(changes.len() == 1 && names(&changes[0], 300), "{changes:?}");
    assert!(!names(&changes[0], 104), "{changes:?}");
    ask("borrar", json!([])).await;
    assert_eq!(ask("visibilidad", choice("mostrar", true)).await, NO_DATE);
}

#[tokio::test]
async fn the_next_birthdays_follow_the_leap_rule_and_forget_who_left() {
    let data = Data::new("proximos", &[(104, 29, 2), (300, 1, 3), (GONE, 27, 2)]).await;
    for id in [104, 300, GONE] {
        let shown = data.vault.choose(UserId::new(id), |c| c.calendar = true);
        assert!(shown.await.unwrap());
    }
    let people = data.vault.calendar().await;
    let days = |time: &str| -> Vec<u64> {
        let found = upcoming(&people, Timestamp::parse(time).unwrap(), 0);
        found.iter().map(|(id, _)| id.get()).collect()
    };
    assert_eq!(days("2027-02-28T12:00:00Z"), [104, 300]);
    assert_eq!(days("2028-02-28T12:00:00Z"), [104, 300]);
    assert_eq!(days("2027-03-01T12:00:00Z"), [300]);
    assert_eq!(days("2027-01-29T12:00:00Z"), [GONE]);
    let discord = Discord::start(respond).await;
    let text = ask(
        &discord,
        &data,
        "2027-02-20T12:00:00Z",
        "proximos",
        json!([]),
    )
    .await;
    assert!(
        text.contains("29 de febrero") && !text.contains("27 de"),
        "{text}"
    );
    assert_eq!(data.vault.get(UserId::new(GONE)).await, None);
}
