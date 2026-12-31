// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::fake::TestDir;
use std::fs;

const GUILD: GuildId = GuildId::new(42);
const KEY: [u8; 32] = [7; 32];
const NOW: i64 = 1_800_000_000;
const ADMIN: UserId = UserId::new(1);
const ANA: Holder = Holder::Person(123_456_789);
const TEAM: Holder = Holder::Role(20);

fn open(dir: &Path) -> AccessStore {
    AccessStore::open(dir, GUILD, KEY).unwrap()
}

async fn give(store: &AccessStore, holder: Holder) -> Result<(), &'static str> {
    let polls = Function::Polls;
    let given = store.give(ADMIN, holder, polls, Some(7), Some(2), NOW);
    given.await.map(|given| assert!(given.is_ok()))
}

#[tokio::test]
async fn grants_survive_a_restart_encrypted_and_tied_to_their_server() {
    let dir = TestDir::new("accesos");
    let store = open(&dir);
    assert!(!store.path.exists());
    give(&store, ANA).await.unwrap();
    give(&store, TEAM).await.unwrap();
    let data = fs::read(&store.path).unwrap();
    assert!(!String::from_utf8_lossy(&data).contains("123456789"));
    assert!(open(&dir).current() == store.current());

    assert!(AccessStore::open(&dir, GUILD, [8; 32]).is_err());
    fs::copy(&store.path, dir.join("accesos-43.bin")).unwrap();
    assert!(AccessStore::open(&dir, GuildId::new(43), KEY).is_err());
    let mut newer = data.clone();
    newer[0] = VERSION + 1;
    for damaged in [&data[..data.len() - 1], &data[..5], &[], &newer] {
        fs::write(&store.path, damaged).unwrap();
        assert!(AccessStore::open(&dir, GUILD, KEY).is_err());
        assert_eq!(fs::read(&store.path).unwrap(), damaged);
    }
}

#[tokio::test]
async fn a_full_disk_never_grants_and_never_delays_a_removal() {
    let dir = TestDir::new("accesos-disco");
    let store = open(&dir);
    give(&store, ANA).await.unwrap();
    // Una carpeta con el nombre del archivo temporal impide escribir.
    let block = dir.join("accesos-42.tmp");
    fs::create_dir(&block).unwrap();
    assert_eq!(give(&store, TEAM).await, Err(FAILED));
    assert_eq!(store.current().entries().len(), 1);
    assert_eq!(store.take(ANA, None).await, Err(PENDING));
    assert!(store.current().entries().is_empty());
    assert_eq!(open(&dir).current().entries().len(), 1);
    fs::remove_dir(&block).unwrap();
    store.maintain(NOW).await.unwrap();
    assert!(open(&dir).current().entries().is_empty());
}

#[tokio::test]
async fn expired_grants_are_removed_from_the_disk() {
    let dir = TestDir::new("accesos-vencidos");
    let store = open(&dir);
    give(&store, ANA).await.unwrap();
    let before = fs::read(&store.path).unwrap();
    store.maintain(NOW + 1).await.unwrap();
    assert_eq!(fs::read(&store.path).unwrap(), before);
    assert_eq!((store.valid(NOW), store.valid(NOW + 3 * 86_400)), (1, 0));
    store.maintain(NOW + 3 * 86_400).await.unwrap();
    assert!(open(&dir).current().entries().is_empty());
}
