// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::fake::TestDir;
use std::fs;

const GUILD: GuildId = GuildId::new(42);
const KEY: [u8; 32] = [7; 32];
const NOW: i64 = 1_800_000_000;
const FILE: &str = "atencion-42.bin";

fn open(dir: &TestDir) -> AttentionStore {
    AttentionStore::open(dir, GUILD, KEY).unwrap()
}

/// Formulario con una respuesta de 7 y una sugerencia de 8.
async fn filled(dir: &TestDir) -> AttentionStore {
    let store = open(dir);
    let field = Field {
        name: "Motivo".into(),
        max: 50,
        required: true,
    };
    let edit = |book: &mut Book| {
        book.forms.create(1, "Equipo", "Sumate", 20, 10)?;
        book.forms.set_field("Equipo", field, NOW)?;
        let form = book.forms.publish("Equipo")?;
        let answers = ["respuesta muy privada".into()];
        book.forms.submit((form.id, form.version), 7, &answers, NOW)
    };
    store.change(edit).await.unwrap().unwrap();
    let suggest = |book: &mut Book| book.faq.suggest(8, "¿Cómo entro?", None, NOW);
    store.change(suggest).await.unwrap().unwrap();
    store
}

#[tokio::test]
async fn everything_is_encrypted_and_survives_a_restart() {
    let dir = TestDir::new("atencion");
    open(&dir).maintain(NOW).await.unwrap();
    assert!(!dir.join(FILE).exists());
    let store = filled(&dir).await;
    let data = fs::read(dir.join(FILE)).unwrap();
    let visible = String::from_utf8_lossy(&data);
    assert!(!visible.contains("privada") && !visible.contains("Equipo"));
    let book = store.read(Book::clone).await;
    assert!(open(&dir).read(Book::clone).await == book);

    // Otra clave, otro servidor, otra versión o un cambio dejan el archivo intacto.
    assert!(AttentionStore::open(&dir, GUILD, [8; 32]).is_err());
    fs::copy(dir.join(FILE), dir.join("atencion-43.bin")).unwrap();
    assert!(AttentionStore::open(&dir, GuildId::new(43), KEY).is_err());
    for index in [0, data.len() - 1] {
        let mut changed = data.clone();
        changed[index] = changed[index].wrapping_add(1);
        fs::write(dir.join(FILE), &changed).unwrap();
        assert!(AttentionStore::open(&dir, GUILD, KEY).is_err());
        assert_eq!(fs::read(dir.join(FILE)).unwrap(), changed);
    }
}

#[tokio::test]
async fn a_full_disk_confirms_nothing_but_a_departure_is_applied_at_once() {
    let dir = TestDir::new("atencion-disco");
    let store = filled(&dir).await;
    let block = dir.join("atencion-42.tmp");
    fs::create_dir(&block).unwrap();
    assert!(store.change(|book| book.forms.close("Equipo")).await == Err(FAILED));
    let stage = |book: &Book| book.forms.named("Equipo").unwrap().stage;
    assert_eq!(store.read(stage).await, Stage::Open);
    let snapshot = store.definition(1).unwrap();
    assert_eq!(snapshot.stage, Stage::Open);
    assert!(snapshot.replies.is_empty());
    assert!(store.force(|book| book.depart(7, NOW)).await.is_err());
    let replies = |book: &Book| book.forms.named("Equipo").unwrap().replies.len();
    assert_eq!(store.read(replies).await, 0);
    assert_eq!(open(&dir).read(replies).await, 1);
    fs::remove_dir(&block).unwrap();
    store.maintain(NOW).await.unwrap();
    assert_eq!(open(&dir).read(replies).await, 0);
    // Vencer también llega al disco.
    store
        .maintain(NOW + bot_application::faq::TERM)
        .await
        .unwrap();
    assert!(
        open(&dir)
            .read(|book| book.faq.suggestions().is_empty())
            .await
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_simultaneous_answers_leave_only_one() {
    let dir = TestDir::new("atencion-doble");
    let store = std::sync::Arc::new(filled(&dir).await);
    let form = store.read(|book| book.forms.named("Equipo").cloned()).await;
    let form = form.unwrap();
    let mut tasks = Vec::new();
    for text in ["uno", "dos"] {
        let (store, seen) = (store.clone(), (form.id, form.version));
        tasks.push(tokio::spawn(async move {
            crate::forms::submit(
                &store,
                seen,
                9,
                vec![text.into()],
                NOW,
                (&Default::default(), 1.into()),
            )
            .await
        }));
    }
    let mut saved = Vec::new();
    for task in tasks {
        saved.push(task.await.unwrap());
    }
    saved.sort();
    assert!(
        saved[0].starts_with("Guardé") && saved[1].starts_with("Reemplacé"),
        "{saved:?}"
    );
    let form = open(&dir)
        .read(|book| book.forms.named("Equipo").cloned())
        .await
        .unwrap();
    assert_eq!(
        form.replies
            .iter()
            .filter(|reply| reply.person == 9)
            .count(),
        1
    );
}

#[tokio::test]
async fn r14_window_does_not_wait_for_writer() {
    let dir = TestDir::new("ventana");
    let store = filled(&dir).await;
    let writer = store.state.lock().await;
    let form = writer.book.forms.named("Equipo").unwrap();
    let window = crate::forms::window(&store, (form.id, form.version));
    assert!(window.is_ok());
}
