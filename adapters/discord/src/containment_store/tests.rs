// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::fake::TestDir;
use bot_application::containment::STALE;

const GUILD: GuildId = GuildId::new(42);
const KEY: [u8; 32] = [7; 32];
const NOW: i64 = 1_800_000_000;

fn order(channel: u64, before: Value, after: Value) -> Order {
    Order {
        event: 5,
        channel,
        author: 104,
        at: NOW,
        due: Some(NOW + 3600),
        before,
        after,
        grouped: true,
    }
}

fn inventory(at: i64) -> Inventory {
    let role = Role {
        id: 20,
        name: "Equipo ñ 🎂".into(),
        permissions: u64::MAX,
        bot: true,
    };
    let channel = Channel {
        id: 200,
        name: "secreto".into(),
        rules: vec![(42, 1, 2)],
        people: 3,
    };
    Inventory::new(at, vec![role], vec![channel], Some(vec![9, 8])).unwrap()
}

/// Un libro con todo lo que se puede guardar.
fn complete() -> Book {
    let mut book = Book {
        rules: Rules {
            enabled: true,
            joins: 20,
            seconds: 30,
        },
        raid_alerts: Some(299),
        invites: Some(Invites {
            until: NOW + 60,
            by: 104,
        }),
        watching: true,
        integrity_alerts: Some(298),
        ..Book::default()
    };
    let shut = Value::Access {
        allow: 0,
        deny: 2048,
        present: true,
    };
    let free = Value::Access {
        allow: 2048,
        deny: 0,
        present: false,
    };
    for (index, (stage, _)) in STAGES.iter().enumerate() {
        let channel = 200 + index as u64;
        let id = book.ledger.reserve(order(channel, free, shut)).unwrap();
        let path: &[Stage] = match stage {
            Stage::Applying => &[],
            Stage::Active | Stage::Unconfirmed | Stage::Closed(End::Rejected) => &[*stage],
            _ => &[Stage::Active, *stage],
        };
        for next in path {
            assert!(book.ledger.advance(id, *next, None, NOW));
        }
        assert!(book.ledger.find(id).unwrap().stage == *stage);
    }
    book.ledger
        .reserve(order(200, Value::Slow(0), Value::Slow(30)))
        .unwrap();
    book.record.accepted = Some(inventory(NOW));
    book.record.seen = Some(inventory(NOW + 5));
    let (gained, lost) = (1, 1 << 63);
    let (joins, young) = (12, 3);
    let whats = [
        What::RoleAdded,
        What::RoleRemoved,
        What::RolePowers { gained, lost },
        What::BotAdded,
        What::BotRemoved,
        What::ChannelAdded,
        What::ChannelRemoved,
        What::ChannelAccess,
        What::HookAdded,
        What::HookRemoved,
        What::Wave { joins, young },
    ];
    let differences = whats.map(|what| Difference {
        id: 1,
        name: "x".into(),
        what,
    });
    book.record.note(differences, NOW);
    book.record.open(104, NOW).unwrap();
    book.record.close(105, NOW + 1).unwrap();
    book.record.open(104, NOW + 2).unwrap();
    book
}

#[tokio::test]
async fn everything_survives_a_restart_and_what_was_in_progress_is_reviewed() {
    let dir = TestDir::new("contencion");
    let store = ContainmentStore::open(&dir, GUILD, KEY).unwrap();
    assert!(!dir.join("contencion-42.bin").exists());
    store.change(|book| *book = complete()).await.unwrap();
    let store = ContainmentStore::open(&dir, GUILD, KEY).unwrap();
    let mut expected = complete();
    // Las reservas de un proceso que terminó quedan sin confirmar.
    let (last, entries) = expected.ledger.entries();
    expected.ledger = Ledger::restore(last, entries.to_vec()).ok().unwrap();
    assert!(store.read(|book| *book == expected).await);
    let data = std::fs::read(dir.join("contencion-42.bin")).unwrap();
    for hidden in ["secreto", "Equipo", "\"entries\""] {
        let hidden = hidden.as_bytes();
        assert!(!data.windows(hidden.len()).any(|part| part == hidden));
    }
}

#[tokio::test]
async fn another_key_guild_or_altered_file_is_refused_and_kept() {
    let dir = TestDir::new("contencion-ajena");
    let store = ContainmentStore::open(&dir, GUILD, KEY).unwrap();
    store.change(|book| *book = complete()).await.unwrap();
    let path = dir.join("contencion-42.bin");
    let original = std::fs::read(&path).unwrap();
    assert!(ContainmentStore::open(&dir, GUILD, [8; 32]).is_err());
    std::fs::copy(&path, dir.join("contencion-43.bin")).unwrap();
    assert!(ContainmentStore::open(&dir, GuildId::new(43), KEY).is_err());
    let mut altered = original.clone();
    *altered.last_mut().unwrap() ^= 1;
    std::fs::write(&path, &altered).unwrap();
    assert!(ContainmentStore::open(&dir, GUILD, KEY).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), altered);
}

#[test]
fn inconsistent_content_is_refused_even_if_it_was_encrypted() {
    let valid: serde_json::Value = serde_json::from_slice(&encode(&complete()).unwrap()).unwrap();
    let same = serde_json::to_vec(&valid).unwrap();
    assert!(decode(&same).is_some());
    let edits: [fn(&mut serde_json::Value); 14] = [
        |v| v["invites"]["until"] = 0.into(),
        |v| v["invites"]["by"] = 0.into(),
        |v| v["entries"][0]["by"] = 0.into(),
        |v| v["entries"][0]["event"] = 0.into(),
        |v| v["entries"][0]["before"]["access"]["allow"] = 8.into(),
        |v| v["raid"]["joins"] = 2.into(),
        |v| v["raid_alerts"] = 0.into(),
        |v| v["entries"][0]["channel"] = 0.into(),
        |v| v["entries"][0]["stage"] = "otra".into(),
        |v| v["entries"][0]["due"] = 1.into(),
        |v| v["last"] = 1.into(),
        |v| v["incidents"][0]["id"] = 99.into(),
        |v| v["accepted"]["roles"] = serde_json::json!([]),
        |v| v["extra"] = 1.into(),
    ];
    for (index, edit) in edits.into_iter().enumerate() {
        let mut value = valid.clone();
        edit(&mut value);
        let data = serde_json::to_vec(&value).unwrap();
        assert!(decode(&data).is_none(), "{index}");
    }
}

#[tokio::test]
async fn upkeep_only_writes_when_something_expired() {
    let dir = TestDir::new("contencion-plazos");
    let store = ContainmentStore::open(&dir, GUILD, KEY).unwrap();
    store.maintain(NOW).await.unwrap();
    assert!(!dir.join("contencion-42.bin").exists());
    store.change(|book| *book = complete()).await.unwrap();
    assert!(store.read(|book| book.invites.is_some()).await);
    store.maintain(NOW + 60).await.unwrap();
    assert!(store.read(|book| book.invites.is_none()).await);
    store.maintain(NOW + STALE + 1).await.unwrap();
    // Un disco sin lugar no cambia lo que ya pasó, y se vuelve a intentar.
    let blocker = dir.join("contencion-42.tmp");
    std::fs::create_dir(&blocker).unwrap();
    assert!(store.maintain(NOW + STALE + 2).await.is_ok());
    let forced = store.force(|book| std::mem::take(&mut book.watching));
    assert!(forced.await.is_err());
    assert!(store.change(|book| book.raid_alerts = None).await.is_err());
    assert!(
        store
            .read(|book| !book.watching && book.raid_alerts.is_some())
            .await
    );
    std::fs::remove_dir(&blocker).unwrap();
    store.maintain(NOW + STALE + 3).await.unwrap();
    let again = ContainmentStore::open(&dir, GUILD, KEY).unwrap();
    assert!(again.read(|book| !book.watching).await);
}
