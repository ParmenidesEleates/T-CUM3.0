// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::fake::TestDir;
use bot_application::history::{Correction, DAY, Filter, Reserved};
use std::fs;

const GUILD: GuildId = GuildId::new(42);
const KEY: [u8; 32] = [7; 32];
const NOW: i64 = 1_800_000_000;

fn open(dir: &Path) -> HistoryStore {
    HistoryStore::open(dir, GUILD, KEY).unwrap()
}

fn act(event: u64) -> Act {
    Act {
        event,
        kind: Kind::Ban,
        target: Some(123_456_789),
        author: 104,
        channel: 102,
        at: NOW,
    }
}

async fn activate(store: &HistoryStore) {
    let change = store.change(|history| {
        history.configure(Rules {
            enabled: true,
            ..Rules::default()
        })
    });
    change.await.unwrap().unwrap();
}

async fn reserve(store: &HistoryStore, event: u64) -> Result<u32, &'static str> {
    let reserved = store.change(|h| h.reserve(act(event), Reason::Spam));
    match reserved.await?.unwrap() {
        Reserved::New(id) => Ok(id),
        _ => panic!("sin caso nuevo"),
    }
}

#[tokio::test]
async fn everything_survives_a_restart_encrypted_and_tied_to_its_server() {
    let dir = TestDir::new("historial");
    let store = open(&dir);
    assert!(!store.file.path.exists());
    activate(&store).await;
    for event in 1..=2 {
        let id = reserve(&store, event).await.unwrap();
        store.force(|h| h.settle(id, Outcome::Done)).await.unwrap();
    }
    let edit = store.change(|h| {
        h.annotate(1, 104, "nota-privada", NOW)?;
        h.link(1, 2, NOW)?;
        h.classify(1, 104, Reason::Other, NOW)?;
        h.resolve(1, NOW)?;
        h.rectify(1, 104, Correction::Outcome(Outcome::Failed), NOW)?;
        let mut rules = h.rules().clone();
        rules.ignored = Kind::ALL[..2].to_vec();
        rules.excluded = vec![9];
        rules.destination = Some(8);
        h.configure(rules)
    });
    edit.await.unwrap().unwrap();
    let before = store.read(History::clone).await;
    assert!(open(&dir).read(|h| *h == before).await);

    let data = fs::read(&store.file.path).unwrap();
    let text = String::from_utf8_lossy(&data);
    assert!(!text.contains("nota-privada") && !text.contains("123456789"));
    assert!(HistoryStore::open(&dir, GUILD, [8; 32]).is_err());
    fs::copy(&store.file.path, dir.join("historial-43.bin")).unwrap();
    assert!(HistoryStore::open(&dir, GuildId::new(43), KEY).is_err());
    // Un archivo de otro uso no sirve, aunque sea del mismo servidor y la misma clave.
    let other = Sealed::new(&dir, "accesos", GUILD, &KEY).unwrap();
    other.write(b"[]".to_vec()).unwrap();
    let mut newer = data.clone();
    newer[0] += 1;
    let foreign = fs::read(&other.path).unwrap();
    for damaged in [&data[..data.len() - 1], &data[..5], &[], &newer, &foreign] {
        fs::write(&store.file.path, damaged).unwrap();
        assert!(HistoryStore::open(&dir, GUILD, KEY).is_err());
        assert_eq!(fs::read(&store.file.path).unwrap(), damaged);
    }
}

#[tokio::test]
async fn a_full_disk_reserves_nothing_but_keeps_what_already_happened() {
    let dir = TestDir::new("historial-disco");
    let store = open(&dir);
    activate(&store).await;
    let id = reserve(&store, 1).await.unwrap();
    // Una carpeta con el nombre del archivo temporal impide escribir.
    let block = dir.join("historial-42.tmp");
    fs::create_dir(&block).unwrap();
    assert_eq!(reserve(&store, 2).await, Err(FAILED));
    assert_eq!(store.read(|h| h.entries().1.len()).await, 1);
    let settled = store.force(|h| h.settle(id, Outcome::Done)).await;
    assert_eq!(settled, Err(PENDING));
    let outcome = |h: &History| h.find(id, NOW).unwrap().outcome;
    assert_eq!(store.read(outcome).await, Outcome::Done);
    // Si el proceso termina acá, una persona tiene que revisarlo.
    assert_eq!(open(&dir).read(outcome).await, Outcome::Uncertain);
    fs::remove_dir(&block).unwrap();
    store.maintain(NOW).await.unwrap();
    assert_eq!(open(&dir).read(outcome).await, Outcome::Done);
}

#[tokio::test]
async fn expired_cases_leave_the_disk_without_a_session() {
    let dir = TestDir::new("historial-vencido");
    let store = open(&dir);
    activate(&store).await;
    let id = reserve(&store, 1).await.unwrap();
    store.force(|h| h.settle(id, Outcome::Done)).await.unwrap();
    let before = fs::read(&store.file.path).unwrap();
    store.maintain(NOW + DAY).await.unwrap();
    assert_eq!(fs::read(&store.file.path).unwrap(), before);
    let restarted = open(&dir);
    restarted.maintain(NOW + 30 * DAY).await.unwrap();
    let left = |h: &History| h.search(Filter::default(), NOW).count();
    assert_eq!(open(&dir).read(left).await, 0);
}
