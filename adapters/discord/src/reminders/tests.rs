// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::{
    Mode,
    fake::{self, Discord, TestDir},
    settings::Settings,
    translate::{tests::GUILD, with_footer},
};
use bot_application::schedule::{MAX_PENDING, Schedule};
use serde_json::{Value, json};
use std::{
    cell::Cell,
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};
use tokio::{net::TcpListener, task::unconstrained};

const NOW: i64 = 1_800_000_000;
/// El canal de los pedidos simulados.
const HERE: ChannelId = ChannelId::new(102);
const OTHER: ChannelId = ChannelId::new(103);

fn accept(_: &str, _: &str) -> (u16, Value) {
    (200, fake::message())
}

fn store(dir: &TestDir) -> Store {
    Store::at(Some(dir), GUILD).unwrap()
}

/// Una carpeta con el nombre de la copia impide guardar.
fn block(dir: &TestDir) -> std::path::PathBuf {
    let path = dir.join("ajustes-42.tmp");
    std::fs::create_dir(&path).unwrap();
    path
}

fn saved(dir: &TestDir) -> Vec<u8> {
    std::fs::read(dir.join("ajustes-42.json")).unwrap()
}

fn integer(name: &str, value: impl Into<Value>) -> Value {
    json!({"name": name, "type": 4, "value": value.into()})
}

fn string(name: &str, value: &str) -> Value {
    json!({"name": name, "type": 3, "value": value})
}

fn sub(name: &str, options: Value) -> Value {
    json!([{"name": name, "type": 1, "options": options}])
}

fn command(name: &str, id: u64, options: Value) -> CommandInteraction {
    let mut command = fake::command(name, options, json!({}));
    command.id = InteractionId::new(id);
    command
}

async fn create(store: &Store, id: u64, minutes: i64, text: &str) -> String {
    let options = json!([integer("minutos", minutes), string("texto", text)]);
    let command = command("recordatorio", id, options);
    respond(&command, ScheduleAction::Create, store, NOW).await
}

async fn agenda(store: &Store, options: Value) -> String {
    let command = command("agenda", 900, options);
    respond(&command, ScheduleAction::Agenda, store, NOW).await
}

/// Agrega avisos sin pasar por el comando. Cada uno es (ID, canal, vencimiento).
async fn fill(store: &Store, items: &[(u64, ChannelId, i64)]) {
    let change = |settings: &mut Settings| {
        let list = Arc::make_mut(&mut settings.reminders);
        for (id, channel, due) in items {
            list.restore(Reminder {
                id: InteractionId::new(*id),
                channel: *channel,
                due: *due,
                text: format!("aviso {id}"),
            })
            .unwrap();
        }
    };
    store.change(change).await.unwrap();
}

async fn pause(store: &Store, paused: bool) {
    let change = |settings: &mut Settings| settings.modules.set(Module::Reminders, !paused);
    store.change(change).await.unwrap();
}

async fn ids(store: &Store) -> Vec<u64> {
    let settings = store.get().await;
    let entries = settings.reminders.entries().iter();
    entries.map(|item| item.id.get()).collect()
}

async fn at(discord: &Discord, store: &Store, now: i64) -> Result<Vec<String>, &'static str> {
    round(&discord.http, store, || now, &Dispatches::default()).await?;
    Ok(discord.changes())
}

fn body(request: &str) -> Value {
    let end = request.rfind('}').unwrap();
    serde_json::from_str(&request[request.find('{').unwrap()..=end]).unwrap()
}

#[test]
fn the_registered_options_match_the_contract() {
    let create = serde_json::to_value(options(ScheduleAction::Create)).unwrap();
    assert_eq!(create[0]["name"], "minutos");
    assert_eq!(create[0]["type"], 4);
    assert_eq!(create[0]["min_value"], 1);
    assert_eq!(create[0]["max_value"], 43_200);
    assert_eq!(create[1]["name"], "texto");
    assert_eq!(create[1]["type"], 3);
    assert_eq!(create[1]["max_length"], 400);
    assert!([0, 1].iter().all(|i| create[*i]["required"] == true));
    let agenda = serde_json::to_value(options(ScheduleAction::Agenda)).unwrap();
    assert_eq!(agenda[0]["name"], "ver");
    assert_eq!(agenda[0]["options"][0]["name"], "pagina");
    assert_eq!(agenda[0]["options"][0]["required"], false);
    assert_eq!(agenda[1]["name"], "cancelar");
    // Un número de JSON perdería cifras del identificador.
    assert_eq!(agenda[1]["options"][0]["type"], 3);
    assert_eq!(agenda[1]["options"][0]["required"], true);
}

#[tokio::test]
async fn a_reminder_is_saved_for_the_current_channel_and_survives_a_restart() {
    let dir = TestDir::new("aviso");
    let first = store(&dir);
    let text = create(&first, u64::MAX, 90, "  Torneo @everyone ").await;
    let due = NOW + 90 * 60;
    for expected in [
        u64::MAX.to_string(),
        format!("<t:{due}:F>"),
        "<#102>".into(),
    ] {
        assert!(text.contains(&expected), "{text}");
    }
    let reopened = store(&dir).get().await;
    let expected = Reminder {
        id: InteractionId::new(u64::MAX),
        channel: HERE,
        due,
        text: "Torneo @everyone".into(),
    };
    assert_eq!(reopened.reminders.entries(), [expected]);
}

#[tokio::test]
async fn invalid_requests_write_nothing() {
    let dir = TestDir::new("invalidos");
    let store = store(&dir);
    fill(&store, &[(1, HERE, NOW + 60)]).await;
    let before = saved(&dir);
    let (minutes, text) = (integer("minutos", 5), string("texto", "Hola"));
    let long = "🎂".repeat(201);
    for options in [
        json!([]),
        json!([minutes]),
        json!([text]),
        json!([minutes, text, minutes]),
        json!([minutes, text, text]),
        json!([minutes, text, string("canal", "103")]),
        json!([string("minutos", "5"), text]),
        json!([minutes, integer("texto", 5)]),
        json!([integer("minutos", 0), text]),
        json!([integer("minutos", -5), text]),
        json!([integer("minutos", 43_201), text]),
        json!([integer("minutos", i64::MAX), text]),
        json!([minutes, string("texto", " \n ")]),
        json!([minutes, string("texto", &long)]),
        sub("ver", json!([])),
    ] {
        let command = command("recordatorio", 2, options.clone());
        let text = respond(&command, ScheduleAction::Create, &store, NOW).await;
        assert!(!text.contains("Listo"), "{options}: {text}");
    }
    let id = string("id", "1");
    for options in [
        json!([]),
        json!([id]),
        sub("otra", json!([])),
        sub("ver", json!([integer("pagina", 0)])),
        sub("ver", json!([integer("pagina", -1)])),
        sub("ver", json!([integer("pagina", 11)])),
        sub("ver", json!([integer("pagina", i64::MAX)])),
        sub("ver", json!([string("pagina", "1")])),
        sub("ver", json!([integer("pagina", 1), integer("pagina", 1)])),
        sub("ver", json!([id])),
        sub("cancelar", json!([])),
        sub("cancelar", json!([id, id])),
        sub("cancelar", json!([integer("id", 1)])),
        sub("cancelar", json!([string("ID", "1")])),
        json!([sub("ver", json!([]))[0], sub("cancelar", json!([id]))[0]]),
    ] {
        let text = agenda(&store, options.clone()).await;
        assert_eq!(text, INVALID, "{options}");
    }
    for id in [
        "",
        "0",
        "+1",
        "01",
        "1.0",
        "x",
        "-1",
        "18446744073709551616",
    ] {
        let text = agenda(&store, sub("cancelar", json!([string("id", id)]))).await;
        assert_eq!(text, INVALID, "{id}");
    }
    assert_eq!(saved(&dir), before);
    assert_eq!(ids(&store).await, [1]);
}

#[tokio::test]
async fn limits_are_accepted_exactly_and_the_queue_never_overflows() {
    let dir = TestDir::new("limites");
    let store = store(&dir);
    let longest = "🎂".repeat(200);
    assert!(create(&store, 1, 43_200, &longest).await.contains("Listo"));
    assert!(create(&store, 2, 1, "x").await.contains("Listo"));
    // Discord puede entregar dos veces el mismo pedido.
    let before = saved(&dir);
    assert!(!create(&store, 2, 9, "x").await.contains("Listo"));
    assert_eq!(saved(&dir), before);
    let rest: Vec<_> = (3..=MAX_PENDING as u64)
        .map(|id| (id, OTHER, NOW + 600))
        .collect();
    fill(&store, &rest).await;
    let before = saved(&dir);
    let text = create(&store, 99, 1, "x").await;
    assert!(text.contains("50"), "{text}");
    assert_eq!(saved(&dir), before);
    // Los avisos que ya no se van a publicar no ocupan lugar.
    let later = NOW + 60 + schedule::GRACE_SECONDS + 1;
    let options = json!([integer("minutos", 5), string("texto", "x")]);
    let command = command("recordatorio", 99, options);
    let text = respond(&command, ScheduleAction::Create, &store, later).await;
    assert!(text.contains("Listo"), "{text}");
}

#[tokio::test]
async fn a_failed_save_is_reported_and_keeps_the_agenda() {
    let dir = TestDir::new("sin-disco");
    let store = store(&dir);
    fill(&store, &[(1, HERE, NOW + 60)]).await;
    let blocked = block(&dir);
    assert!(create(&store, 2, 5, "x").await.contains("No pude guardar"));
    let cancel = || sub("cancelar", json!([string("id", "1")]));
    let text = agenda(&store, cancel()).await;
    assert!(text.contains("No pude guardar"), "{text}");
    assert_eq!(ids(&store).await, [1]);
    std::fs::remove_dir(blocked).unwrap();
    assert!(agenda(&store, cancel()).await.contains("Cancelé"));
    assert!(ids(&self::store(&dir)).await.is_empty());

    let nowhere = Store::fixed(Settings::default());
    let text = create(&nowhere, 1, 5, "x").await;
    assert_eq!(text, crate::settings::UNSAVED);
}

#[tokio::test]
async fn a_channel_where_the_bot_cannot_write_is_refused() {
    use serenity::all::Permissions as P;
    let dir = TestDir::new("permiso");
    let store = store(&dir);
    let options = json!([integer("minutos", 5), string("texto", "x")]);
    let mut command = command("recordatorio", 1, options);
    // Sin el dato no se puede asegurar que el aviso salga.
    command.app_permissions = None;
    let text = respond(&command, ScheduleAction::Create, &store, NOW).await;
    assert!(text.contains("No pude comprobar"), "{text}");
    assert!(!dir.join("ajustes-42.json").exists());
    for granted in [P::empty(), P::SEND_MESSAGES, P::VIEW_CHANNEL] {
        command.app_permissions = Some(granted);
        let text = respond(&command, ScheduleAction::Create, &store, NOW).await;
        assert!(text.contains("No puedo escribir"), "{granted}: {text}");
    }
    assert!(ids(&store).await.is_empty());
    command.app_permissions = Some(P::VIEW_CHANNEL | P::SEND_MESSAGES);
    let text = respond(&command, ScheduleAction::Create, &store, NOW).await;
    assert!(text.contains("Listo"), "{text}");

    // Los hilos tienen un permiso propio.
    let thread = json!({"id": "102", "name": "hilo", "type": 11, "permissions": "0"});
    command.channel = Some(serde_json::from_value(thread).unwrap());
    command.id = InteractionId::new(2);
    let text = respond(&command, ScheduleAction::Create, &store, NOW).await;
    assert!(text.contains("No puedo escribir"), "{text}");
    command.app_permissions = Some(P::VIEW_CHANNEL | P::SEND_MESSAGES_IN_THREADS);
    let text = respond(&command, ScheduleAction::Create, &store, NOW).await;
    assert!(text.contains("Listo"), "{text}");
}

#[tokio::test]
async fn a_pause_saved_after_the_authorization_prevents_new_reminders() {
    let dir = TestDir::new("pausa-previa");
    let store = store(&dir);
    fill(&store, &[(1, HERE, NOW + 60), (2, HERE, NOW + 90)]).await;
    pause(&store, true).await;
    let before = saved(&dir);
    let text = create(&store, 3, 5, "x").await;
    assert!(text.contains("en pausa"), "{text}");
    assert_eq!(saved(&dir), before);
    assert_eq!(ids(&store).await, [1, 2]);
    // Lo pendiente se puede consultar y cancelar.
    let text = agenda(&store, sub("ver", json!([]))).await;
    assert!(text.contains("`1`") && text.contains("`2`"), "{text}");
    let text = agenda(&store, sub("cancelar", json!([string("id", "1")]))).await;
    assert!(text.contains("Cancelé"), "{text}");
    pause(&store, false).await;
    assert!(create(&store, 3, 5, "x").await.contains("Listo"));
}

#[tokio::test]
async fn the_agenda_hides_what_will_not_be_published() {
    let dir = TestDir::new("vencidos");
    let store = store(&dir);
    let edge = NOW - schedule::GRACE_SECONDS;
    fill(&store, &[(1, HERE, edge - 1), (2, HERE, edge)]).await;
    let text = agenda(&store, sub("ver", json!([]))).await;
    assert!(text.contains("`2`") && !text.contains("`1`"), "{text}");
}

#[tokio::test]
async fn the_agenda_lists_only_this_channel_in_order_and_by_pages() {
    let dir = TestDir::new("paginas");
    let store = store(&dir);
    let empty = agenda(&store, sub("ver", json!([]))).await;
    assert!(empty.contains("No hay avisos pendientes"), "{empty}");
    // Se cargan en orden inverso y con avisos de otro canal en el medio.
    let mut items: Vec<_> = (0..12)
        .rev()
        .map(|n| (u64::MAX - 1 - n, HERE, NOW + 60 * (n as i64 + 1)))
        .collect();
    items.push((77, OTHER, NOW + 90));
    fill(&store, &items).await;
    let page = |number: i64| sub("ver", json!([integer("pagina", number)]));
    let mut seen = Vec::new();
    for (number, count) in [(1, 5), (2, 5), (3, 2)] {
        let text = agenda(&store, page(number)).await;
        assert!(text.contains(&format!("{number} de 3")), "{text}");
        assert!(!text.contains("`77`"), "{text}");
        let found: Vec<u64> = text
            .lines()
            .filter_map(|line| line.strip_prefix('`')?.split_once('`')?.0.parse().ok())
            .collect();
        assert_eq!(found.len(), count, "{text}");
        seen.extend(found);
    }
    let ordered: Vec<_> = (0..12).map(|n| u64::MAX - 1 - n).collect();
    assert_eq!(seen, ordered);
    assert_eq!(
        agenda(&store, sub("ver", json!([]))).await,
        agenda(&store, page(1)).await
    );
    for number in [4, 10] {
        let text = agenda(&store, page(number)).await;
        assert!(text.contains("3 páginas"), "{text}");
    }
}

#[tokio::test]
async fn a_full_page_fits_with_the_longest_footer_and_keeps_every_id() {
    let dir = TestDir::new("pagina-larga");
    let store = store(&dir);
    pause(&store, true).await;
    for text in [
        "```".repeat(133),
        "🎂".repeat(200),
        "a\n> **b** ".repeat(40),
    ] {
        let change = |settings: &mut Settings| {
            let mut list = Schedule::default();
            for n in 0..MAX_PENDING as u64 {
                list.restore(Reminder {
                    id: InteractionId::new(u64::MAX - n),
                    channel: HERE,
                    due: NOW + 60 + n as i64,
                    text: text.clone(),
                })
                .unwrap();
            }
            settings.reminders = Arc::new(list);
        };
        store.change(change).await.unwrap();
        let url = format!("https://example.org/{}", "x".repeat(1024 - 20));
        let mode = Mode::Public(url.parse().unwrap());
        let page = sub("ver", json!([integer("pagina", 10)]));
        let text = agenda(&store, page).await;
        assert!(text.contains("en pausa"), "{text}");
        let complete = with_footer(text.clone(), &mode);
        assert!(complete.starts_with(&text), "{complete}");
        assert!(complete.encode_utf16().count() <= 2000);
        for n in 45..50 {
            let line = format!("\n`{}` · <t:", u64::MAX - n);
            assert_eq!(text.matches(&line).count(), 1, "{text}");
        }
        // Un texto con formato abierto ocultaría los avisos siguientes.
        assert!(!text.replace("\\`", "").contains("``"), "{text}");
    }
}

#[tokio::test]
async fn cancelling_needs_the_same_channel_and_gives_nothing_away() {
    let dir = TestDir::new("cancelar");
    let store = store(&dir);
    fill(&store, &[(1, HERE, NOW + 60), (2, OTHER, NOW + 60)]).await;
    pause(&store, true).await;
    let cancel = |id: &str| sub("cancelar", json!([string("id", id)]));
    let before = saved(&dir);
    let foreign = agenda(&store, cancel("2")).await;
    assert_eq!(foreign, agenda(&store, cancel("3")).await);
    assert_eq!(saved(&dir), before);
    let done = agenda(&store, cancel("1")).await;
    assert!(done.contains("Cancelé") && done.contains("`1`"), "{done}");
    assert_eq!(agenda(&store, cancel("1")).await, foreign);
    assert_eq!(ids(&self::store(&dir)).await, [2]);
}

#[tokio::test]
async fn due_reminders_go_once_to_their_own_channel_without_mentions() {
    let discord = Discord::start(accept).await;
    let dir = TestDir::new("entrega");
    let store = store(&dir);
    create(&store, u64::MAX, 1, "Hola @everyone <@5> <@&6>").await;
    fill(&store, &[(7, OTHER, NOW + 61), (8, HERE, NOW + 600)]).await;
    let early = at(&discord, &store, NOW + 59).await.unwrap();
    assert!(early.is_empty(), "{early:?}");
    let sent = at(&discord, &store, NOW + 61).await.unwrap();
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert!(sent[0].starts_with("POST /api/v10/channels/102/messages"));
    assert!(sent[1].starts_with("POST /api/v10/channels/103/messages"));
    let first = body(&sent[0]);
    let content = first["content"].as_str().unwrap();
    assert!(content.ends_with("\nHola @everyone <@5> <@&6>"));
    let mentions = &first["allowed_mentions"];
    assert_eq!(mentions["parse"], json!([]));
    assert!(mentions["users"].as_array().is_none_or(Vec::is_empty));
    assert!(mentions["roles"].as_array().is_none_or(Vec::is_empty));
    assert_eq!(first["nonce"], u64::MAX.to_string());
    assert_eq!(first["enforce_nonce"], true);

    // Tampoco se repite después de reiniciar.
    assert!(at(&discord, &store, NOW + 62).await.unwrap().is_empty());
    let reopened = self::store(&dir);
    assert_eq!(ids(&reopened).await, [8]);
    assert!(at(&discord, &reopened, NOW + 62).await.unwrap().is_empty());
}

#[tokio::test]
async fn nothing_is_published_until_the_withdrawal_is_saved() {
    let discord = Discord::start(accept).await;
    let dir = TestDir::new("retiro");
    let store = store(&dir);
    fill(&store, &[(1, HERE, NOW)]).await;
    let blocked = block(&dir);
    assert!(at(&discord, &store, NOW).await.is_err());
    assert!(discord.changes().is_empty());
    assert_eq!(ids(&store).await, [1]);
    std::fs::remove_dir(blocked).unwrap();
    assert_eq!(at(&discord, &store, NOW + 15).await.unwrap().len(), 1);
}

#[tokio::test]
async fn the_withdrawal_is_on_disk_before_the_message_leaves() {
    let dir = TestDir::new("orden");
    let store = store(&dir);
    fill(&store, &[(1, HERE, NOW), (2, OTHER, NOW)]).await;
    let file = dir.join("ajustes-42.json");
    let left = Arc::new(Mutex::new(Vec::new()));
    let (seen, shared) = (left.clone(), store.clone());
    let discord = Discord::start(move |_: &str, _: &str| {
        let data: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        let count = data["reminders"].as_array().unwrap().len();
        // Otro comando puede usar los ajustes durante el envío.
        let free = futures_util::FutureExt::now_or_never(unconstrained(shared.get()));
        seen.lock().unwrap().push((count, free.is_some()));
        accept("", "")
    })
    .await;
    assert_eq!(at(&discord, &store, NOW).await.unwrap().len(), 2);
    assert_eq!(*left.lock().unwrap(), [(1, true), (0, true)]);
}

#[tokio::test]
async fn failed_or_uncertain_messages_are_not_repeated_nor_block_the_rest() {
    for status in [403, 429, 500] {
        let sent = AtomicUsize::new(0);
        let discord = Discord::start(move |_: &str, _: &str| {
            match sent.fetch_add(1, Ordering::SeqCst) {
                0 => (status, json!({"code": 0, "message": "x"})),
                // Discord publicó, aunque la respuesta no se entienda.
                1 => (200, json!({"id": "500"})),
                _ => accept("", ""),
            }
        })
        .await;
        let dir = TestDir::new("errores");
        let store = store(&dir);
        fill(&store, &[(1, HERE, NOW), (2, HERE, NOW), (3, HERE, NOW)]).await;
        let sent = at(&discord, &store, NOW).await.unwrap();
        assert_eq!(sent.len(), 3, "{status}");
        assert!(ids(&store).await.is_empty());
        assert!(at(&discord, &store, NOW + 15).await.unwrap().is_empty());
    }
}

#[tokio::test]
async fn a_silent_server_does_not_hold_the_queue_forever() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let http = serenity::all::HttpBuilder::new("prueba")
        .proxy(format!("http://{}", listener.local_addr().unwrap()))
        .ratelimiter_disabled(true)
        .build();
    let item = Reminder {
        id: InteractionId::new(1),
        channel: HERE,
        due: NOW,
        text: "x".into(),
    };
    // El servidor acepta la conexión y nunca responde.
    let short = Duration::from_millis(50);
    let sending = publish(&http, item, short);
    assert!(timeout(Duration::from_secs(5), sending).await.is_ok());
}

#[tokio::test]
async fn a_pause_stops_messages_but_not_expiration() {
    let discord = Discord::start(accept).await;
    let dir = TestDir::new("pausa");
    let store = store(&dir);
    let grace = schedule::GRACE_SECONDS;
    fill(&store, &[(1, HERE, NOW), (2, HERE, NOW + 100)]).await;
    pause(&store, true).await;
    let before = saved(&dir);
    // Durante la hora de margen no hay nada que guardar.
    let blocked = block(&dir);
    for now in [NOW, NOW + grace] {
        assert!(at(&discord, &store, now).await.unwrap().is_empty());
    }
    std::fs::remove_dir(blocked).unwrap();
    assert_eq!(saved(&dir), before);
    assert_eq!(ids(&store).await, [1, 2]);

    assert!(
        at(&discord, &store, NOW + grace + 1)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(ids(&self::store(&dir)).await, [2]);
    // En el último segundo del margen todavía sale.
    pause(&store, false).await;
    let sent = at(&discord, &store, NOW + 100 + grace).await.unwrap();
    assert_eq!(sent.len(), 1);
    assert_eq!(body(&sent[0])["nonce"], "2");
}

#[tokio::test]
async fn reminders_more_than_an_hour_late_are_dropped_after_a_restart() {
    let discord = Discord::start(accept).await;
    let dir = TestDir::new("atraso");
    fill(&store(&dir), &[(1, HERE, NOW), (2, HERE, NOW + 1)]).await;
    let reopened = store(&dir);
    let now = NOW + 1 + schedule::GRACE_SECONDS;
    let sent = at(&discord, &reopened, now).await.unwrap();
    assert_eq!(sent.len(), 1);
    assert_eq!(body(&sent[0])["nonce"], "2");
    assert!(ids(&store(&dir)).await.is_empty());
}

#[tokio::test]
async fn each_message_uses_the_current_time_and_module() {
    let dir = TestDir::new("reloj");
    let store = store(&dir);
    let late = NOW + schedule::GRACE_SECONDS;
    fill(
        &store,
        &[(1, HERE, NOW), (2, HERE, NOW), (3, HERE, NOW + 10)],
    )
    .await;
    // El primer envío demora y el segundo aviso pasa su margen.
    let discord = Discord::start(accept).await;
    let calls = Cell::new(0);
    let clock = || {
        calls.set(calls.get() + 1);
        if calls.get() == 1 { late } else { late + 1 }
    };
    round(&discord.http, &store, clock, &Dispatches::default())
        .await
        .unwrap();
    let nonces: Vec<_> = discord
        .changes()
        .iter()
        .map(|sent| body(sent)["nonce"].clone())
        .collect();
    assert_eq!(nonces, ["1", "3"]);

    // Una pausa durante un envío detiene los siguientes.
    fill(&store, &[(4, HERE, NOW), (5, HERE, NOW)]).await;
    let shared = store.clone();
    let discord = Discord::start(move |_: &str, _: &str| {
        let paused = unconstrained(pause(&shared, true));
        futures_util::FutureExt::now_or_never(paused).unwrap();
        accept("", "")
    })
    .await;
    assert_eq!(at(&discord, &store, NOW).await.unwrap().len(), 1);
    assert_eq!(ids(&store).await, [5]);
}

#[tokio::test]
async fn closing_while_sending_keeps_the_rest_on_disk() {
    let dir = TestDir::new("cierre");
    let store = store(&dir);
    fill(&store, &[(1, HERE, NOW), (2, HERE, NOW)]).await;
    let dispatches = Arc::new(Dispatches::default());
    let (shared, waited) = (dispatches.clone(), Arc::new(AtomicUsize::new(0)));
    let count = waited.clone();
    let discord = Discord::start(move |_: &str, _: &str| {
        // El cierre tiene que esperar el envío en curso.
        if futures_util::FutureExt::now_or_never(shared.drain()).is_none() {
            count.fetch_add(1, Ordering::SeqCst);
        }
        accept("", "")
    })
    .await;
    for sent in [1, 0] {
        let clock = || NOW;
        round(&discord.http, &store, clock, &dispatches)
            .await
            .unwrap();
        assert_eq!(discord.changes().len(), sent);
    }
    assert_eq!(waited.load(Ordering::SeqCst), 1);
    let reopened = self::store(&dir);
    assert_eq!(ids(&reopened).await, [2]);
    let sent = at(&discord, &reopened, NOW + 60).await.unwrap();
    assert_eq!(sent.len(), 1);
    assert_eq!(body(&sent[0])["nonce"], "2");
}

#[tokio::test]
async fn waiting_for_the_next_review_does_not_delay_the_close() {
    let discord = Discord::start(accept).await;
    let dir = TestDir::new("espera");
    let store = store(&dir);
    fill(&store, &[(1, HERE, now()), (2, HERE, now() + 600)]).await;
    let dispatches = Dispatches::default();
    let close = async {
        while ids(&store).await != [2] || discord.changes().is_empty() {
            sleep(Duration::from_millis(5)).await;
        }
        // Espera a lo sumo el final del envío, no los 15 segundos de la próxima revisión.
        timeout(Duration::from_secs(5), dispatches.drain())
            .await
            .unwrap();
    };
    tokio::select! {
        never = deliver(&discord.http, &store, &dispatches) => match never {},
        () = close => {}
    }
    assert_eq!(ids(&store).await, [2]);
}

#[tokio::test]
async fn idle_rounds_neither_write_nor_copy() {
    let discord = Discord::start(accept).await;
    let dir = TestDir::new("reposo");
    let store = store(&dir);
    fill(&store, &[(1, HERE, NOW + 60)]).await;
    let before = store.get().await.reminders;
    let blocked = block(&dir);
    assert!(at(&discord, &store, NOW).await.unwrap().is_empty());
    assert!(Arc::ptr_eq(&before, &store.get().await.reminders));
    std::fs::remove_dir(blocked).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancelling_while_delivering_has_a_single_winner() {
    let discord = Discord::start(accept).await;
    let dispatches = Dispatches::default();
    for _ in 0..20 {
        let dir = TestDir::new("carrera");
        let store = store(&dir);
        fill(&store, &[(1, HERE, NOW)]).await;
        let other = store.clone();
        let cancel = tokio::spawn(async move {
            agenda(&other, sub("cancelar", json!([string("id", "1")]))).await
        });
        let (first, second) = tokio::join!(
            round(&discord.http, &store, || NOW, &dispatches),
            round(&discord.http, &store, || NOW, &dispatches)
        );
        first.and(second).unwrap();
        let cancelled = cancel.await.unwrap().contains("Cancelé");
        assert_eq!(discord.changes().len(), usize::from(!cancelled));
        assert!(ids(&self::store(&dir)).await.is_empty());
    }
}
