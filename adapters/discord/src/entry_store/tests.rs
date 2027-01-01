// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::{fake::TestDir, translate::tests::GUILD};

pub const KEY: [u8; 32] = [7; 32];
const NOW: i64 = 1_800_000_000;

fn order(event: u64, person: u64, role: u64) -> Order {
    Order {
        event,
        person,
        role,
        author: 104,
        at: NOW,
        due: NOW + 3600,
    }
}

/// Un archivo con todo lo que se puede guardar.
fn complete() -> Book {
    let mut book = Book {
        rules: Rules {
            enabled: true,
            mode: Mode::Review,
            role: Some(10),
            text: "reglas secretas".into(),
            version: 3,
            panel: Some((200, 500)),
        },
        ..Book::default()
    };
    let refused = book.admissions.ask(300, NOW).unwrap();
    book.admissions.refuse(refused, NOW);
    book.admissions.ask(301, NOW).unwrap();
    book.admissions.deliver(302, NOW);
    for look in [Look::Buttons, Look::Menu] {
        let add = book
            .catalog
            .add(look, 200, "panel secreto".into(), vec![10, 11, 12]);
        add.unwrap();
    }
    book.catalog.published(1, 501);
    book.catalog.limit(1, Some(2)).unwrap();
    book.catalog.group(vec![10, 11]).unwrap();
    book.catalog.require(12, 10).unwrap();
    for (index, (stage, _)) in STAGES.iter().enumerate() {
        let index = index as u64;
        let id = book.loans.reserve(order(900 + index, 400 + index, 10));
        let id = id.unwrap();
        // El camino hasta cada estado, con pasos que el núcleo admite.
        let path: &[Stage] = match stage {
            Stage::Giving => &[],
            Stage::Taking | Stage::Closed(End::Removed | End::Kept) => &[Stage::Active, *stage],
            Stage::Review(Why::Doubtful) => &[Stage::Unconfirmed, *stage],
            Stage::Review(Why::Refused) | Stage::Closed(End::Taken) => {
                &[Stage::Active, Stage::Taking, *stage]
            }
            _ => &[*stage],
        };
        for step in path {
            assert!(book.loans.advance(id, *step, NOW), "{stage:?}");
        }
        assert!(book.loans.find(id).unwrap().stage == *stage, "{stage:?}");
    }
    book
}

#[tokio::test]
async fn everything_survives_a_restart_and_what_was_in_progress_is_checked_again() {
    let dir = TestDir::new("ingreso");
    let store = EntryStore::open(&dir, GUILD, KEY).unwrap();
    store.maintain(NOW).await.unwrap();
    assert!(!dir.join("ingreso-42.bin").exists());
    store.change(|book| *book = complete()).await.unwrap();
    let store = EntryStore::open(&dir, GUILD, KEY).unwrap();
    let mut expected = complete();
    let (last, loans) = expected.loans.entries();
    expected.loans = Loans::restore(last, loans.to_vec()).ok().unwrap();
    assert!(store.read(|book| *book == expected).await);
    let data = std::fs::read(dir.join(file_name(GUILD))).unwrap();
    for hidden in ["secret", "\"loans\""] {
        let hidden = hidden.as_bytes();
        assert!(!data.windows(hidden.len()).any(|part| part == hidden));
    }
}

#[tokio::test]
async fn another_key_guild_or_a_future_format_is_refused_and_kept() {
    let dir = TestDir::new("ingreso-ajeno");
    let store = EntryStore::open(&dir, GUILD, KEY).unwrap();
    store.change(|book| *book = complete()).await.unwrap();
    let path = dir.join("ingreso-42.bin");
    let original = std::fs::read(&path).unwrap();
    assert!(EntryStore::open(&dir, GUILD, [8; 32]).is_err());
    std::fs::copy(&path, dir.join("ingreso-43.bin")).unwrap();
    assert!(EntryStore::open(&dir, GuildId::new(43), KEY).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), original);

    // Descifrado, pero de una versión posterior.
    let mut value: serde_json::Value =
        serde_json::from_slice(&encode(&complete()).unwrap()).unwrap();
    value["nuevo"] = 1.into();
    let sealed = Sealed::new(&dir, PURPOSE, GUILD, &KEY).unwrap();
    sealed.write(serde_json::to_vec(&value).unwrap()).unwrap();
    let future = std::fs::read(&path).unwrap();
    assert!(EntryStore::open(&dir, GUILD, KEY).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), future);
}

#[test]
fn inconsistent_content_is_refused_even_if_it_was_encrypted() {
    let valid: serde_json::Value = serde_json::from_slice(&encode(&complete()).unwrap()).unwrap();
    assert!(decode(&serde_json::to_vec(&valid).unwrap()).is_some());
    let edits: [fn(&mut serde_json::Value); 14] = [
        |v| v["rules"]["role"] = serde_json::Value::Null,
        |v| v["rules"]["role"] = 0.into(),
        |v| v["rules"]["panel"] = serde_json::Value::Null,
        |v| v["rules"]["version"] = 0.into(),
        |v| v["rules"]["text"] = "x".repeat(MAX_RULES + 1).into(),
        |v| v["rules"]["mode"] = "otro".into(),
        |v| v["last_case"] = 1.into(),
        |v| v["waiting"][0]["person"] = 0.into(),
        |v| v["refused"][0][1] = 0.into(),
        |v| v["panels"][0]["roles"] = serde_json::json!([]),
        |v| v["panels"][0]["text"] = "x".repeat(1001).into(),
        |v| v["needs"] = serde_json::json!([[10, 11]]),
        |v| v["loans"][0]["stage"] = "otra".into(),
        |v| v["loans"][0]["event"] = 901.into(),
    ];
    for (index, edit) in edits.into_iter().enumerate() {
        let mut value = valid.clone();
        edit(&mut value);
        let data = serde_json::to_vec(&value).unwrap();
        assert!(decode(&data).is_none(), "{index}");
    }
}

#[tokio::test]
async fn a_full_disk_refuses_changes_and_retries_what_already_happened() {
    let dir = TestDir::new("ingreso-lleno");
    let store = EntryStore::open(&dir, GUILD, KEY).unwrap();
    store.change(|book| *book = complete()).await.unwrap();
    let blocker = dir.join("ingreso-42.tmp");
    std::fs::create_dir(&blocker).unwrap();
    assert!(store.change(|b| b.rules.enabled = false).await.is_err());
    assert!(store.read(|book| book.rules.enabled).await);
    assert!(store.force(|book| book.depart(301, NOW)).await.is_err());
    assert!(store.read(|b| b.admissions.waiting(301).is_none()).await);
    assert!(store.maintain(NOW).await.is_err());
    std::fs::remove_dir(&blocker).unwrap();
    store.maintain(NOW).await.unwrap();
    let again = EntryStore::open(&dir, GUILD, KEY).unwrap();
    assert!(again.read(|b| b.admissions.waiting(301).is_none()).await);
}

#[tokio::test]
async fn each_person_has_one_operation_at_a_time_and_a_lost_one_lingers() {
    let dir = TestDir::new("ingreso-turnos");
    let store = EntryStore::open(&dir, GUILD, KEY).unwrap();
    let (ana, beto) = (UserId::new(300), UserId::new(301));
    let mut turn = store.turn(ana).unwrap();
    assert!(store.turn(ana).is_none() && store.turn(beto).is_some());
    turn.linger();
    drop(turn);
    assert!(store.turn(ana).is_none());
    let past = Some(Instant::now());
    store.busy.lock().unwrap().insert(ana, past);
    drop(store.turn(ana).unwrap());
    assert!(store.patient_turn(ana).await.is_some());
}
