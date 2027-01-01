// SPDX-License-Identifier: AGPL-3.0-only
use std::fs;

use super::*;
use crate::fake::TestDir;

const GUILD: GuildId = GuildId::new(42);
const KEY: [u8; 32] = [7; 32];
const NOW: i64 = 1_800_000_000;

fn open(dir: &TestDir) -> CommunityStore {
    CommunityStore::open(dir, GUILD, KEY).unwrap()
}

fn absence(person: u64) -> Absence {
    Absence {
        person,
        at: NOW,
        until: NOW + 600,
        reason: "viaje-privado".into(),
    }
}

async fn fill(store: &CommunityStore) {
    let filled = store.change(|book| {
        book.directory.rules = "reglas-cargadas".into();
        book.directory.languages = vec![("es".into(), "hola".into())];
        book.invites.track(Some(NOW));
        let id = book.invites.add("codigo-vigente".into(), 200, NOW, 600, 5);
        assert!(id == Ok(1) && book.absences.mark(absence(300)).is_ok());
        assert!(book.invites.count(&Origin::Code("codigo-vigente".into())));
    });
    filled.await.unwrap();
}

#[tokio::test]
async fn everything_survives_a_restart_encrypted_for_its_key_and_server() {
    let dir = TestDir::new("comunidad");
    let store = open(&dir);
    store.maintain(NOW).await.unwrap();
    let file = dir.join("comunidad-42.bin");
    assert!(!file.exists());
    fill(&store).await;
    let data = fs::read(&file).unwrap();
    let plain = String::from_utf8_lossy(&data);
    assert!(!plain.contains("viaje") && !plain.contains("codigo") && !plain.contains("reglas"));
    let same = open(&dir).read(Book::clone).await == store.read(Book::clone).await;
    assert!(same);

    assert!(CommunityStore::open(&dir, GUILD, [8; 32]).is_err());
    fs::copy(&file, dir.join("comunidad-43.bin")).unwrap();
    assert!(CommunityStore::open(&dir, GuildId::new(43), KEY).is_err());
    // Otra versión del archivo o un contenido desconocido no se tocan.
    let mut future = data.clone();
    future[0] = 2;
    let sealed = Sealed::new(&dir, PURPOSE, GUILD, &KEY).unwrap();
    let mut value: serde_json::Value =
        serde_json::from_slice(&sealed.read().ok().unwrap().unwrap()).unwrap();
    value["nuevo"] = 1.into();
    sealed.write(serde_json::to_vec(&value).unwrap()).unwrap();
    let unknown = fs::read(&file).unwrap();
    for bytes in [future, unknown, data[..data.len() - 1].to_vec(), Vec::new()] {
        fs::write(&file, &bytes).unwrap();
        assert!(CommunityStore::open(&dir, GUILD, KEY).is_err());
        assert_eq!(fs::read(&file).unwrap(), bytes);
    }
}

#[tokio::test]
async fn a_departure_survives_a_full_disk_and_a_change_does_not_pretend() {
    let dir = TestDir::new("comunidad-disco");
    let store = open(&dir);
    fill(&store).await;
    let blocker = dir.join("comunidad-42.tmp");
    fs::create_dir(&blocker).unwrap();
    let marked = store.change(|book| book.absences.mark(absence(301))).await;
    assert!(marked.is_err());
    let gone = store.force(|book| book.absences.depart(300, NOW)).await;
    assert!(gone.is_err());
    assert_eq!(store.read(|book| book.absences.entries().len()).await, 0);
    // Repetir la baja no la da por guardada.
    assert!(
        store
            .change(|book| book.absences.depart(300, NOW))
            .await
            .is_err()
    );
    assert_eq!(
        open(&dir).read(|book| book.absences.entries().len()).await,
        1
    );
    fs::remove_dir(&blocker).unwrap();
    store.maintain(NOW).await.unwrap();
    assert_eq!(
        open(&dir).read(|book| book.absences.entries().len()).await,
        0
    );
}

#[tokio::test]
async fn an_abandoned_arrival_does_not_block_the_next_ones() {
    let dir = TestDir::new("comunidad-abandono");
    let store = open(&dir);
    drop(store.joining());
    let uses = |now| {
        Snapshot::from([(
            "a".to_owned(),
            bot_application::invites::Uses { now, max: 0 },
        )])
    };
    let survey = store.tracker().survey();
    assert!(store.tracker().surveyed(survey, uses(1)));
    assert!(store.joining().settle(Some(uses(2))) == Origin::Code("a".into()));
}
