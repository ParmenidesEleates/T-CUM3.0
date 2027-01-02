// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::fake::{BOSS, TestDir};
use bot_application::support::{
    Agent, AreaEdit, Colleague, Error, MAX_CASES, MAX_NOTES, MAX_TEXT, RETENTION_SECONDS,
};
use std::{fs, sync::Arc};

const GUILD: GuildId = GuildId::new(42);
const KEY: [u8; 32] = [7; 32];
const NOW: i64 = 1_800_000_000;
const ANA: UserId = UserId::new(123_456_789);
const LUZ: UserId = UserId::new(987_654_321);
const SECRET: &str = "consulta muy privada";

type Outcome = Result<Result<Response<UserId, InteractionId>, Error>, &'static str>;

fn id(value: u64) -> InteractionId {
    InteractionId::new(value)
}

fn open(dir: &TestDir) -> CaseStore {
    CaseStore::open(dir, GUILD, KEY).unwrap()
}

fn file(dir: &TestDir) -> PathBuf {
    dir.join("soporte-42.bin")
}

async fn act(
    store: &CaseStore,
    actor: Actor<'_, UserId>,
    event: u64,
    request: Request<UserId, InteractionId>,
) -> Outcome {
    store.handle(GUILD, actor, id(event), NOW, request).await
}

async fn enable(store: &CaseStore, on: bool) {
    let result = act(store, BOSS, 1, Request::Enable(on)).await;
    assert!(result.unwrap() == Ok(Response::Enabled(on)));
}

async fn ask(store: &CaseStore, owner: UserId, event: u64) -> Outcome {
    let request = Request::Open(SECRET.into());
    act(store, Actor::Member(owner), event, request).await
}

async fn reply(store: &CaseStore, actor: Actor<'_, UserId>, event: u64, case: u64) -> Outcome {
    let request = Request::Reply {
        id: id(case),
        text: format!("respuesta {event}"),
    };
    act(store, actor, event, request).await
}

/// Mensajes de un caso, o el motivo por el que no se puede leer.
async fn read(
    store: &CaseStore,
    actor: Actor<'_, UserId>,
    case: u64,
) -> Result<Vec<String>, Error> {
    let mut texts = Vec::new();
    loop {
        let page = Some(texts.len() + 1);
        let request = Request::Read { id: id(case), page };
        match act(store, actor, 999, request).await.unwrap()? {
            Response::Read { case, note, .. } => {
                texts.push(note.text.to_string());
                if texts.len() == case.count {
                    return Ok(texts);
                }
            }
            _ => panic!("Se esperaba un mensaje"),
        }
    }
}

/// Una carpeta con el nombre de la copia impide guardar.
struct Blocked(PathBuf);

impl Blocked {
    fn new(dir: &TestDir) -> Self {
        let path = dir.join("soporte-42.tmp");
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn release(self) {
        fs::remove_dir(self.0).unwrap();
    }
}

#[tokio::test]
async fn a_new_store_is_off_and_writes_nothing_until_it_changes() {
    let dir = TestDir::new("soporte-nuevo");
    let store = open(&dir);
    assert!(ask(&store, ANA, 10).await.unwrap() == Err(Error::Disabled));
    let list = act(&store, BOSS, 11, Request::List(1)).await;
    assert!(list.unwrap().is_ok());
    store.maintain(NOW).await.unwrap();
    store.depart(ANA).await.unwrap();
    assert_eq!(fs::read_dir(&*dir).unwrap().count(), 0);
}

#[tokio::test]
async fn cases_survive_a_restart_without_readable_data() {
    let dir = TestDir::new("soporte-reinicio");
    let store = open(&dir);
    enable(&store, true).await;
    assert!(ask(&store, ANA, 10).await.unwrap() == Ok(Response::Opened(id(10))));
    let first = fs::read(file(&dir)).unwrap();
    assert!(reply(&store, BOSS, 11, 10).await.unwrap() == Ok(Response::Replied));
    let close = Request::Close(id(10));
    let closed = act(&store, Actor::Member(ANA), 12, close).await;
    assert!(closed.unwrap() == Ok(Response::Closed));
    let data = fs::read(file(&dir)).unwrap();
    // Cada escritura usa un valor aleatorio distinto.
    assert_ne!(first[1..=NONCE_LEN], data[1..=NONCE_LEN]);
    let visible = String::from_utf8_lossy(&data);
    for private in ["privada", "respuesta", "123456789", "owner", "enabled"] {
        assert!(!visible.contains(private), "{private}");
    }

    let store = open(&dir);
    for actor in [BOSS, Actor::Member(ANA)] {
        let texts = read(&store, actor, 10).await;
        assert_eq!(texts.unwrap(), [SECRET, "respuesta 11"]);
    }
    assert_eq!(
        read(&store, Actor::Member(LUZ), 10).await,
        Err(Error::NotFound)
    );
    // El caso sigue cerrado y un pedido repetido no agrega otro mensaje.
    assert!(reply(&store, BOSS, 13, 10).await.unwrap() == Err(Error::Closed));
    assert!(ask(&store, ANA, 10).await.unwrap() == Err(Error::Duplicate));
    assert!(ask(&store, ANA, 14).await.unwrap().is_ok());
    enable(&store, false).await;
    let store = open(&dir);
    assert!(ask(&store, LUZ, 15).await.unwrap() == Err(Error::Disabled));
}

#[tokio::test]
async fn the_file_only_opens_with_its_key_use_and_server() {
    let dir = TestDir::new("soporte-clave");
    let store = open(&dir);
    enable(&store, true).await;
    ask(&store, ANA, 10).await.unwrap().ok().unwrap();
    let data = fs::read(file(&dir)).unwrap();
    assert!(CaseStore::open(&dir, GUILD, [8; 32]).is_err());
    fs::copy(file(&dir), dir.join("soporte-43.bin")).unwrap();
    assert!(CaseStore::open(&dir, GuildId::new(43), KEY).is_err());

    // La clave original no descifra los casos, ni siquiera con el contexto correcto.
    let original = LessSafeKey::new(UnboundKey::new(&CHACHA20_POLY1305, &KEY).unwrap());
    let opens = |key: &LessSafeKey| {
        let mut data = data.clone();
        let (nonce, content) = data[1..].split_at_mut(NONCE_LEN);
        let nonce = Nonce::try_assume_unique_for_key(nonce).unwrap();
        key.open_in_place(nonce, store.context(FIRST), content)
            .is_ok()
    };
    assert!(opens(&store.key) && !opens(&original));

    // Los almacenes no aceptan el archivo del otro.
    let vault = crate::vault::Vault::open(&dir, GUILD, KEY).unwrap();
    let date = crate::vault::Birthday { day: 5, month: 3 };
    vault.set(ANA, date).await.unwrap();
    let birthdays = fs::read(dir.join("cumples-42.bin")).unwrap();
    fs::write(dir.join("cumples-42.bin"), &data).unwrap();
    assert!(crate::vault::Vault::open(&dir, GUILD, KEY).is_err());
    fs::write(file(&dir), &birthdays).unwrap();
    assert!(CaseStore::open(&dir, GUILD, KEY).is_err());
    assert_eq!(fs::read(file(&dir)).unwrap(), birthdays);
}

#[tokio::test]
async fn damaged_or_impossible_files_are_rejected_and_kept() {
    let dir = TestDir::new("soporte-roto");
    let store = open(&dir);
    enable(&store, true).await;
    ask(&store, ANA, 10).await.unwrap().ok().unwrap();
    let data = fs::read(file(&dir)).unwrap();
    let mut other_version = data.clone();
    other_version[0] = 2;
    let mut changed = data.clone();
    *changed.last_mut().unwrap() ^= 1;
    let mut damaged = vec![other_version, changed, data[..data.len() - 1].to_vec()];
    damaged.extend([data[..5].to_vec(), Vec::new()]);

    // Contenido con la clave correcta que no respeta las reglas o el formato.
    let note = r#"{"id":"10","at":1800000000,"staff":false,"text":"x"}"#;
    let case = |notes: &str| format!(r#"{{"owner":"1","closed":false,"notes":[{notes}]}}"#);
    let file_with = |cases: &str| format!(r#"{{"enabled":true,"cases":[{cases}]}}"#);
    let seal = |content: String| {
        let mut content = content.into_bytes();
        let nonce = Nonce::assume_unique_for_key([9; NONCE_LEN]);
        let context = store.context(FIRST);
        store
            .key
            .seal_in_place_append_tag(nonce, context, &mut content)
            .unwrap();
        [&[FIRST], &[9; NONCE_LEN][..], &content].concat()
    };
    let valid = seal(file_with(&case(note)));
    for content in [
        String::new(),
        "[]".into(),
        file_with(&case("")),
        file_with(&case(&note.replace("10", "0"))),
        file_with(&case(&note.replace("false", "true"))),
        file_with(&case(&note.replace("\"x\"", "\" \""))),
        file_with(&case(&format!("{note},{note}"))),
        file_with(&format!(
            "{},{}",
            case(note),
            case(&note.replace("10", "11"))
        )),
        file_with(&case(note)).replace("true", "true,\"nuevo\":1"),
    ] {
        damaged.push(seal(content));
    }
    for bytes in damaged {
        fs::write(file(&dir), &bytes).unwrap();
        let error = CaseStore::open(&dir, GUILD, KEY).err();
        assert_eq!(error, Some(UNREADABLE));
        assert_eq!(fs::read(file(&dir)).unwrap(), bytes);
    }
    fs::write(file(&dir), valid).unwrap();
    assert_eq!(read(&open(&dir), BOSS, 10).await.unwrap(), ["x"]);
}

#[tokio::test]
async fn another_server_cannot_operate_the_store() {
    let dir = TestDir::new("soporte-ajeno");
    let store = open(&dir);
    enable(&store, true).await;
    ask(&store, ANA, 10).await.unwrap().ok().unwrap();
    let before = fs::read(file(&dir)).unwrap();
    for request in [
        Request::Enable(false),
        Request::List(1),
        Request::Close(id(10)),
    ] {
        let other = GuildId::new(43);
        // Tampoco vence casos con el reloj de un pedido ajeno.
        let now = NOW + 2 * RETENTION_SECONDS;
        let result = store.handle(other, BOSS, id(20), now, request);
        assert!(result.await.is_err());
    }
    assert_eq!(fs::read(file(&dir)).unwrap(), before);
    assert_eq!(read(&store, BOSS, 10).await.unwrap(), [SECRET]);
}

#[tokio::test]
async fn a_failed_save_confirms_nothing() {
    let dir = TestDir::new("soporte-disco");
    let store = open(&dir);
    enable(&store, true).await;
    ask(&store, ANA, 10).await.unwrap().ok().unwrap();
    let before = fs::read(file(&dir)).unwrap();
    let blocked = Blocked::new(&dir);
    assert!(ask(&store, LUZ, 11).await == Err(FAILED));
    assert!(reply(&store, BOSS, 12, 10).await == Err(FAILED));
    for (actor, request) in [
        (BOSS, Request::Enable(false)),
        (BOSS, Request::Close(id(10))),
        (
            Actor::Member(ANA),
            Request::Delete {
                id: id(10),
                confirmed: true,
            },
        ),
    ] {
        assert!(act(&store, actor, 13, request).await == Err(FAILED));
    }
    // Leer no necesita el disco.
    assert_eq!(
        read(&store, Actor::Member(ANA), 10).await.unwrap(),
        [SECRET]
    );
    assert_eq!(fs::read(file(&dir)).unwrap(), before);
    blocked.release();
    // Ninguna falla dejó trabajo pendiente y el mismo pedido se puede repetir.
    store.maintain(NOW).await.unwrap();
    assert_eq!(fs::read(file(&dir)).unwrap(), before);
    assert!(reply(&store, BOSS, 12, 10).await.unwrap() == Ok(Response::Replied));
}

#[tokio::test]
async fn departures_apply_at_once_and_are_never_restored_by_later_saves() {
    let dir = TestDir::new("soporte-salida");
    let store = open(&dir);
    enable(&store, true).await;
    ask(&store, ANA, 10).await.unwrap().ok().unwrap();
    ask(&store, LUZ, 11).await.unwrap().ok().unwrap();
    let blocked = Blocked::new(&dir);
    assert_eq!(store.depart(ANA).await, Err(PENDING));
    assert_eq!(read(&store, BOSS, 10).await, Err(Error::NotFound));
    // Un cambio que falla no recupera el caso ni da la baja por guardada.
    assert!(reply(&store, BOSS, 12, 11).await == Err(FAILED));
    assert_eq!(read(&store, BOSS, 10).await, Err(Error::NotFound));
    assert_eq!(store.maintain(NOW).await, Err(PENDING));
    // Hasta poder escribir, el archivo conserva la versión anterior.
    assert!(read(&open(&dir), BOSS, 10).await.is_ok());
    blocked.release();
    store.maintain(NOW).await.unwrap();
    let reopened = open(&dir);
    assert_eq!(read(&reopened, BOSS, 10).await, Err(Error::NotFound));
    assert!(read(&reopened, BOSS, 11).await.is_ok());

    // También alcanza con el próximo cambio que se guarde.
    let blocked = Blocked::new(&dir);
    assert_eq!(store.depart(LUZ).await, Err(PENDING));
    blocked.release();
    assert!(ask(&store, ANA, 20).await.unwrap().is_ok());
    let reopened = open(&dir);
    assert_eq!(read(&reopened, BOSS, 11).await, Err(Error::NotFound));
    assert!(read(&reopened, BOSS, 20).await.is_ok());
    let before = fs::read(file(&dir)).unwrap();
    store.maintain(NOW).await.unwrap();
    store.depart(LUZ).await.unwrap();
    assert_eq!(fs::read(file(&dir)).unwrap(), before);
}

#[tokio::test]
async fn expired_cases_disappear_even_if_the_disk_fails() {
    let dir = TestDir::new("soporte-vencido");
    let store = open(&dir);
    enable(&store, true).await;
    ask(&store, ANA, 10).await.unwrap().ok().unwrap();
    let later = NOW + RETENTION_SECONDS;
    store.maintain(later - 1).await.unwrap();
    store.maintain(0).await.unwrap();
    assert!(read(&store, BOSS, 10).await.is_ok());

    let blocked = Blocked::new(&dir);
    let open_new = || Request::Open("otra".into());
    let failed = store.handle(GUILD, Actor::Member(LUZ), id(11), later, open_new());
    assert!(failed.await == Err(FAILED));
    // `read` usa un reloj anterior. El caso ya no está en memoria.
    assert_eq!(read(&store, BOSS, 10).await, Err(Error::NotFound));
    assert_eq!(store.maintain(later).await, Err(PENDING));
    blocked.release();
    store.maintain(later).await.unwrap();
    assert_eq!(read(&open(&dir), BOSS, 10).await, Err(Error::NotFound));

    // Una consulta también vence, sin escribir. La limpieza lo lleva al disco.
    ask(&store, ANA, 12).await.unwrap().ok().unwrap();
    let before = fs::read(file(&dir)).unwrap();
    let list = store.handle(GUILD, BOSS, id(13), later, Request::List(1));
    assert!(matches!(list.await, Ok(Ok(Response::Listed { items, .. })) if items.is_empty()));
    assert_eq!(fs::read(file(&dir)).unwrap(), before);
    store.maintain(NOW).await.unwrap();
    assert_eq!(read(&open(&dir), BOSS, 12).await, Err(Error::NotFound));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn simultaneous_requests_lose_nothing_and_never_repeat() {
    let dir = TestDir::new("soporte-concurrente");
    let store = Arc::new(open(&dir));
    enable(&store, true).await;
    ask(&store, ANA, 10).await.unwrap().ok().unwrap();
    let mut tasks = Vec::new();
    for event in 100..110 {
        // Cada pedido llega dos veces.
        for _ in 0..2 {
            let store = store.clone();
            tasks.push(tokio::spawn(async move {
                reply(&store, BOSS, event, 10).await.unwrap().is_ok()
            }));
        }
        let store = store.clone();
        tasks.push(tokio::spawn(async move {
            let owner = UserId::new(event);
            ask(&store, owner, 1000 + event).await.unwrap().is_ok()
        }));
    }
    let mut accepted = 0;
    for task in tasks {
        accepted += usize::from(task.await.unwrap());
    }
    assert_eq!(accepted, 20);
    let reopened = open(&dir);
    let mut texts = read(&reopened, BOSS, 10).await.unwrap();
    texts.sort();
    let mut expected: Vec<_> = (100..110)
        .map(|event| format!("respuesta {event}"))
        .collect();
    expected.insert(0, SECRET.into());
    assert_eq!(texts, expected);
    for event in 100..110 {
        let owner = Actor::Member(UserId::new(event));
        assert!(read(&reopened, owner, 1000 + event).await.is_ok());
    }
}

#[tokio::test]
async fn a_full_store_can_be_saved_and_read_again() {
    let dir = TestDir::new("soporte-lleno");
    let store = open(&dir);
    // El carácter que más ocupa por unidad UTF-16, con algo para escapar.
    let text: Arc<str> = format!("\"\\{}", "€".repeat(MAX_TEXT - 2)).into();
    let note = |event: usize| Note {
        id: id(event as u64 + 1),
        at: NOW,
        from: Scope::Personal,
        text: text.clone(),
    };
    let cases = (0..MAX_CASES).map(|case| Case {
        owner: UserId::new(case as u64 + 1),
        closed: false,
        track: Track::default(),
        notes: (0..MAX_NOTES).map(|n| note(case * MAX_NOTES + n)).collect(),
    });
    let desk = Desk::restore(true, Service::default(), cases.collect())
        .ok()
        .unwrap();
    assert!(store.save(&desk).is_some());
    let reopened = open(&dir);
    assert!(reopened.state.lock().await.desk.cases() == desk.cases());
    assert!(ask(&reopened, ANA, 9999).await.unwrap() == Err(Error::Full));
}

/// Persona con el rol 10, que atiende un área.
fn helper(person: u64, roles: &[u64]) -> Actor<'_, UserId> {
    Actor::Staff(Agent {
        person: UserId::new(person),
        manages: false,
        general: false,
        roles,
    })
}

async fn done(
    store: &CaseStore,
    actor: Actor<'_, UserId>,
    event: u64,
    request: Request<UserId, InteractionId>,
) {
    assert!(act(store, actor, event, request).await.unwrap().is_ok());
}

/// Caso 10 de Ana, en un área que atiende el rol 10.
async fn with_area(dir: &TestDir) -> CaseStore {
    let store = open(dir);
    enable(&store, true).await;
    let add = AreaEdit::Add {
        name: "Pagos".into(),
        role: Some(10),
    };
    done(&store, BOSS, 2, Request::EditArea(add)).await;
    ask(&store, ANA, 10).await.unwrap().ok().unwrap();
    done(
        &store,
        Actor::Member(ANA),
        11,
        Request::Categorize("pagos".into(), None),
    )
    .await;
    store
}

fn take(case: u64) -> Request<UserId, InteractionId> {
    Request::Take {
        id: id(case),
        lapsed: None,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_claims_at_once_leave_one_person_in_charge() {
    let dir = TestDir::new("soporte-tomar");
    let store = Arc::new(with_area(&dir).await);
    let mut tasks = Vec::new();
    for person in [600, 601] {
        let store = store.clone();
        tasks.push(tokio::spawn(async move {
            let taken = act(&store, helper(person, &[10]), person, take(10)).await;
            (person, taken.unwrap().err())
        }));
    }
    let mut results = Vec::new();
    for task in tasks {
        results.push(task.await.unwrap());
    }
    let (winners, losers): (Vec<_>, Vec<_>) = results.into_iter().partition(|(_, e)| e.is_none());
    assert!(winners.len() == 1 && losers[0].1 == Some(Error::Held));
    let holder = open(&dir).holder(id(10)).await.unwrap().person;
    assert_eq!(holder, UserId::new(winners[0].0));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nobody_reads_or_answers_after_losing_the_role_during_a_transfer() {
    let dir = TestDir::new("soporte-transferir");
    let store = Arc::new(with_area(&dir).await);
    done(&store, helper(600, &[10]), 20, take(10)).await;
    let transfer = Request::Transfer {
        id: id(10),
        to: Some(Colleague {
            person: UserId::new(601),
            manages: false,
            general: false,
            roles: vec![10],
        }),
        area: None,
    };
    let remove = Request::EditArea(AreaEdit::RemoveRole {
        name: "Pagos".into(),
        role: 10,
    });
    let moving = {
        let store = store.clone();
        tokio::spawn(async move {
            act(&store, helper(600, &[10]), 21, transfer)
                .await
                .unwrap()
                .is_ok()
        })
    };
    let removing = {
        let store = store.clone();
        tokio::spawn(async move { done(&store, BOSS, 22, remove).await })
    };
    let reading = {
        let store = store.clone();
        tokio::spawn(async move {
            // Mientras tuvo el rol lee. Apenas lo pierde, el caso no existe.
            let mut lost = false;
            for _ in 0..200 {
                match read(&store, helper(601, &[10]), 10).await {
                    Ok(_) => assert!(!lost),
                    Err(error) => {
                        assert_eq!(error, Error::NotFound);
                        lost = true;
                    }
                }
                tokio::task::yield_now().await;
            }
        })
    };
    moving.await.unwrap();
    removing.await.unwrap();
    reading.await.unwrap();
    for person in [600, 601] {
        let agent = helper(person, &[10]);
        assert_eq!(read(&store, agent, 10).await, Err(Error::NotFound));
        let answer = reply(&store, agent, 30 + person, 10).await.unwrap();
        assert!(answer == Err(Error::NotFound));
    }
    assert_eq!(
        read(&store, Actor::Member(ANA), 10).await.unwrap(),
        [SECRET]
    );
}

/// Archivos creados con el formato de la 0.8.0 y la 0.13.0, que son el mismo.
#[tokio::test]
async fn a_file_from_a_previous_version_keeps_its_dates_and_changes_only_with_something_new() {
    let dir = TestDir::new("soporte-anterior");
    let content = r#"{"enabled":true,"cases":[{"owner":"123456789","closed":false,"notes":[{"id":"10","at":1800000000,"staff":false,"text":"vieja"},{"id":"11","at":1800000100,"staff":true,"text":"hola"}]},{"owner":"987654321","closed":true,"notes":[{"id":"12","at":1799999000,"staff":false,"text":"cerrada"}]}]}"#;
    let nonce = [9; NONCE_LEN];
    let mut sealed = content.as_bytes().to_vec();
    let context = Aad::from("T-CUM3.0 soporte 1 42".to_owned());
    derive(&KEY, b"soporte")
        .unwrap()
        .seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), context, &mut sealed)
        .unwrap();
    let data = [&[1], &nonce[..], &sealed].concat();
    fs::write(file(&dir), &data).unwrap();
    // Con otra clave queda intacto.
    assert!(CaseStore::open(&dir, GUILD, [8; 32]).is_err());
    let store = open(&dir);
    store.maintain(NOW).await.unwrap();
    assert_eq!(fs::read(file(&dir)).unwrap(), data);
    assert_eq!(read(&store, BOSS, 10).await.unwrap(), ["vieja", "hola"]);
    // Responder no agrega nada nuevo: una versión anterior lo sigue leyendo.
    let late = Request::Reply {
        id: id(10),
        text: "otra".into(),
    };
    assert!(
        store
            .handle(GUILD, BOSS, id(13), NOW + 200, late)
            .await
            .unwrap()
            .is_ok()
    );
    assert_eq!(fs::read(file(&dir)).unwrap()[0], FIRST);
    assert!(!dir.join("soporte-42.lugar").exists());
    done(&store, Actor::Member(ANA), 14, Request::Alerts(true)).await;
    assert_eq!(fs::read(file(&dir)).unwrap()[0], VERSION);
    let store = open(&dir);
    assert!(store.owned(ANA, NOW).await[0].track.alerts);
    // Los vencimientos son los de la apertura.
    let end = NOW + RETENTION_SECONDS;
    assert_eq!(store.owned(LUZ, end - 1001).await.len(), 1);
    assert_eq!(store.owned(LUZ, end - 1000).await.len(), 0);
    assert_eq!(store.owned(ANA, end - 1).await.len(), 1);
    assert_eq!(store.owned(ANA, end).await.len(), 0);

    let mut future = fs::read(file(&dir)).unwrap();
    future[0] = VERSION + 1;
    fs::write(file(&dir), &future).unwrap();
    assert!(CaseStore::open(&dir, GUILD, KEY).is_err());
    assert_eq!(fs::read(file(&dir)).unwrap(), future);
}

#[tokio::test]
async fn a_copy_does_not_bring_back_access_assignments_or_notices() {
    let dir = TestDir::new("soporte-copia");
    let store = with_area(&dir).await;
    done(&store, Actor::Member(ANA), 12, Request::Alerts(true)).await;
    done(&store, helper(600, &[10]), 13, take(10)).await;
    assert!(
        reply(&store, helper(600, &[10]), 14, 10)
            .await
            .unwrap()
            .is_ok()
    );
    let data = fs::read(file(&dir)).unwrap();
    // En la misma carpeta se conserva todo.
    let same = open(&dir);
    assert!(same.holder(id(10)).await.is_some() && same.has_notices().await);
    assert!(same.attends([10]) && !same.attends([11]));

    let other = TestDir::new("soporte-copia-destino");
    fs::write(file(&other), &data).unwrap();
    let restored = open(&other);
    // Abrir no escribe: así también se verifica una copia.
    assert_eq!(fs::read(file(&other)).unwrap(), data);
    assert_eq!(fs::read_dir(&*other).unwrap().count(), 1);
    assert!(restored.holder(id(10)).await.is_none() && !restored.has_notices().await);
    assert!(!restored.attends([10]));
    assert_eq!(
        read(&restored, helper(600, &[10]), 10).await,
        Err(Error::NotFound)
    );
    assert_eq!(
        read(&restored, BOSS, 10).await.unwrap(),
        [SECRET, "respuesta 14"]
    );
    restored.maintain(NOW).await.unwrap();
    let settled = open(&other);
    assert!(settled.owned(ANA, NOW).await[0].track.area.is_some());
    // Desde ahora es una instalación como cualquiera.
    let add = AreaEdit::Add {
        name: "Pagos".into(),
        role: Some(10),
    };
    done(&settled, BOSS, 15, Request::EditArea(add)).await;
    assert!(open(&other).attends([10]));
}

#[tokio::test]
async fn a_failed_save_leaves_no_answer_and_no_notice() {
    let dir = TestDir::new("soporte-aviso-disco");
    let store = with_area(&dir).await;
    done(&store, Actor::Member(ANA), 12, Request::Alerts(true)).await;
    let blocked = Blocked::new(&dir);
    assert!(reply(&store, BOSS, 13, 10).await == Err(FAILED));
    assert!(act(&store, BOSS, 14, take(10)).await == Err(FAILED));
    assert!(!store.has_notices().await && store.holder(id(10)).await.is_none());
    blocked.release();
    done(&store, BOSS, 14, take(10)).await;
    // Irse del equipo suelta los casos sin borrarlos.
    store.depart(UserId::new(500)).await.unwrap();
    let store = open(&dir);
    assert!(store.holder(id(10)).await.is_none());
    assert!(store.attended(UserId::new(500), NOW).await.is_empty());
    assert_eq!(store.owned(ANA, NOW).await[0].track.moves.len(), 2);
}
