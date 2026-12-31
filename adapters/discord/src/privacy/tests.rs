// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::{
    fake::{TestDir, command as invoke},
    translate::tests::GUILD,
};
use bot_application::{
    access::Function,
    history::{Act, Error, Kind, Reason, Reserved},
    support::{Actor, Request},
};
use std::path::Path;

const NOW: i64 = 1_800_000_000;
const KEY: [u8; 32] = [7; 32];
/// Quien envía los pedidos simulados.
const ANA: UserId = UserId::new(104);
const BETO: UserId = UserId::new(105);

struct Stores {
    vault: Vault,
    cases: CaseStore,
    access: AccessStore,
    history: HistoryStore,
    warnings: Warnings,
}

impl Stores {
    fn open(dir: &Path) -> Self {
        Self {
            vault: Vault::open(dir, GUILD, KEY).unwrap(),
            cases: CaseStore::open(dir, GUILD, KEY).unwrap(),
            access: AccessStore::open(dir, GUILD, KEY).unwrap(),
            history: HistoryStore::open(dir, GUILD, KEY).unwrap(),
            warnings: Warnings::default(),
        }
    }

    fn sources(&self) -> Sources<'_> {
        Sources {
            vault: Some(&self.vault),
            cases: Some(&self.cases),
            access: Some(&self.access),
            history: Some(&self.history),
            warnings: &self.warnings,
        }
    }

    async fn fill(&self) {
        let staff = Actor::Staff;
        let enable = Request::Enable(true);
        let first = InteractionId::new(1);
        let done = self.cases.handle(GUILD, staff, first, NOW, enable).await;
        assert!(matches!(done, Ok(Ok(_))));
        for (user, day, id) in [(ANA, 5, 11), (BETO, 6, 12)] {
            self.vault
                .set(user, Birthday { day, month: 3 })
                .await
                .unwrap();
            let text = format!("secreto de {user}");
            let (actor, id) = (Actor::Member(user), InteractionId::new(id));
            let open = Request::Open(text);
            let done = self.cases.handle(GUILD, actor, id, NOW, open).await;
            assert!(matches!(done, Ok(Ok(_))));
            let holder = Holder::Person(user.get());
            let (admin, polls) = (UserId::new(1), Function::Polls);
            let given = self
                .access
                .give(admin, holder, polls, None, Some(1), NOW)
                .await;
            assert!(given.unwrap().is_ok());
        }
        // Cada persona sancionó a la otra.
        let edit = self.history.change(|h| {
            let mut rules = h.rules().clone();
            rules.enabled = true;
            h.configure(rules)?;
            for (event, target, author) in [(21, ANA, BETO), (22, BETO, ANA)] {
                let act = Act {
                    event,
                    kind: Kind::Timeout,
                    target: Some(target.get()),
                    author: author.get(),
                    channel: 102,
                    at: NOW,
                };
                let Reserved::New(id) = h.reserve(act, Reason::Spam)? else {
                    return Err(Error::Invalid);
                };
                h.annotate(id, author.get(), "nota del equipo", NOW)?;
            }
            Ok(())
        });
        assert!(edit.await.unwrap().is_ok());
    }
}

async fn ask(sources: &Sources<'_>, action: &str, options: Value) -> (String, Option<Value>) {
    let options = json!([{"name": action, "type": 1, "options": options}]);
    let command = invoke("privacidad", options, json!({}));
    let (text, file) = run(&command, GUILD, sources, NOW).await;
    assert!(text.encode_utf16().count() < 1500, "{text}");
    let file = file.map(|file| {
        assert_eq!(file.filename, FILE);
        serde_json::from_slice(&file.data).unwrap()
    });
    (text, file)
}

fn confirm(value: bool) -> Value {
    json!([{"name": "confirmar", "type": 5, "value": value}])
}

#[tokio::test]
async fn an_export_has_everything_of_one_person_and_nothing_of_another() {
    let dir = TestDir::new("exportar");
    let stores = Stores::open(&dir);
    stores.fill().await;
    let (_, file) = ask(&stores.sources(), "exportar", json!([])).await;
    let file = file.unwrap();
    assert_eq!(file["cuenta"], "104");
    assert_eq!(file["cumpleanos"]["dia"], 5);
    assert_eq!(file["soporte"].as_array().unwrap().len(), 1);
    assert_eq!(file["soporte"][0]["mensajes"][0]["texto"], "secreto de 104");
    assert_eq!(file["accesos"][0]["funcion"], "encuestas");
    assert_eq!(file["no_disponible"], json!([]));
    let record = file["moderacion"].as_array().unwrap();
    assert_eq!(record.len(), 1);
    assert_eq!(record[0]["accion"], "silenciar");
    assert_eq!(record[0]["motivo"], "spam");
    assert!(!file.to_string().contains("nota del equipo"));
    assert!(!file.to_string().contains("105"), "{file}");
    let (text, file) = ask(&stores.sources(), "resumen", json!([])).await;
    assert!(
        text.contains("Cumpleaños: guardado") && file.is_none(),
        "{text}"
    );
    assert!(!text.contains("secreto"), "{text}");
}

#[tokio::test]
async fn deleting_needs_confirmation_and_only_affects_whoever_asks() {
    let dir = TestDir::new("borrar");
    let stores = Stores::open(&dir);
    stores.fill().await;
    for options in [confirm(false), json!([])] {
        let (text, _) = ask(&stores.sources(), "borrar", options).await;
        assert!(!text.contains("Listo"), "{text}");
        assert!(stores.vault.get(ANA).await.is_some());
    }
    let (text, _) = ask(&stores.sources(), "borrar", confirm(true)).await;
    assert!(text.starts_with("**Listo."), "{text}");
    let reopened = Stores::open(&dir);
    assert!(reopened.vault.get(ANA).await.is_none());
    assert!(reopened.cases.owned(ANA, NOW).await.is_empty());
    assert!(reopened.vault.get(BETO).await.is_some());
    assert_eq!(reopened.cases.owned(BETO, NOW).await.len(), 1);
    assert_eq!(reopened.access.current().entries().len(), 1);
    // Una persona sancionada no borra su historial.
    assert_eq!(reopened.history.read(|h| h.entries().1.len()).await, 2);
    assert!(text.contains("no se borran a pedido"), "{text}");
    assert!(
        text.contains("denuncias, apelaciones y tareas de moderación"),
        "{text}"
    );
}

#[tokio::test]
async fn a_closed_store_or_a_full_disk_is_not_reported_as_deleted() {
    let dir = TestDir::new("borrar-fallo");
    let stores = Stores::open(&dir);
    stores.fill().await;
    let partial = Sources {
        vault: None,
        ..stores.sources()
    };
    let (text, _) = ask(&partial, "borrar", confirm(true)).await;
    assert!(text.starts_with("**No pude borrar todo.**"), "{text}");
    assert!(text.contains(&format!("Cumpleaños: {CLOSED}")), "{text}");
    let (_, file) = ask(&partial, "exportar", json!([])).await;
    assert_eq!(file.unwrap()["no_disponible"], json!(["cumpleanos"]));

    std::fs::create_dir(dir.join("cumples-42.tmp")).unwrap();
    let (text, _) = ask(&stores.sources(), "borrar", confirm(true)).await;
    assert!(text.contains("Cumpleaños: No pude guardar"), "{text}");
    assert!(stores.vault.get(ANA).await.is_some());
}
