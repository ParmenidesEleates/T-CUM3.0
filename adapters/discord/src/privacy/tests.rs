// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::{
    fake::{BOSS, TestDir, command as invoke},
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
    entry: EntryStore,
    community: CommunityStore,
    attention: AttentionStore,
    warnings: Warnings,
}

impl Stores {
    fn open(dir: &Path) -> Self {
        Self {
            vault: Vault::open(dir, GUILD, KEY).unwrap(),
            cases: CaseStore::open(dir, GUILD, KEY).unwrap(),
            access: AccessStore::open(dir, GUILD, KEY).unwrap(),
            history: HistoryStore::open(dir, GUILD, KEY).unwrap(),
            entry: EntryStore::open(dir, GUILD, KEY).unwrap(),
            community: CommunityStore::open(dir, GUILD, KEY).unwrap(),
            attention: AttentionStore::open(dir, GUILD, KEY).unwrap(),
            warnings: Warnings::default(),
        }
    }

    fn sources(&self) -> Sources<'_> {
        Sources {
            vault: Some(&self.vault),
            cases: Some(&self.cases),
            access: Some(&self.access),
            history: Some(&self.history),
            entry: Some(&self.entry),
            community: Some(&self.community),
            attention: Some(&self.attention),
            warnings: &self.warnings,
        }
    }

    async fn fill(&self) {
        let staff = BOSS;
        let enable = Request::Enable(true);
        let first = InteractionId::new(1);
        let done = self.cases.handle(GUILD, staff, first, NOW, enable).await;
        assert!(matches!(done, Ok(Ok(_))));
        for (user, day, id) in [(ANA, 5, 11), (BETO, 6, 12)] {
            self.vault
                .set(user, Birthday { day, month: 3 })
                .await
                .unwrap();
            let absence = Absence {
                person: user.get(),
                at: NOW,
                until: NOW + 600,
                reason: format!("viaje de {user}"),
            };
            let marked = self.community.change(|book| book.absences.mark(absence));
            assert!(marked.await.unwrap().is_ok());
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
    ask_with_permissions(sources, action, options, 32).await
}

async fn ask_with_permissions(
    sources: &Sources<'_>,
    action: &str,
    options: Value,
    permissions: u64,
) -> (String, Option<Value>) {
    let options = json!([{"name": action, "type": 1, "options": options}]);
    let command = invoke("privacidad", options, json!({}));
    let discord = crate::fake::Discord::start(move |_: &str, path: &str| match path {
        "/guilds/42" => (
            200,
            crate::fake::guild(&[crate::fake::role("42", 0, permissions)]),
        ),
        _ => (200, crate::fake::member("104", "42")),
    })
    .await;
    let (text, file) = run(&discord.http, &command, GUILD, sources, NOW).await;
    assert!(text.encode_utf16().count() < 1500, "{text}");
    let file = file.map(|file| {
        assert_eq!(file.filename, FILE);
        serde_json::from_slice(&file.data).unwrap()
    });
    (text, file)
}

#[tokio::test]
async fn forms_suggestions_and_attended_cases_are_exported_and_erased() {
    use bot_application::{
        forms::Field,
        support::{Agent, Move},
    };
    let dir = TestDir::new("atencion-propia");
    let stores = Stores::open(&dir);
    stores.fill().await;
    let fill = stores.attention.change(|book| {
        book.forms.create(1, "Equipo", "Sumate", 20, 10)?;
        let field = Field {
            name: "Motivo".into(),
            max: 50,
            required: true,
        };
        book.forms.set_field("Equipo", field, NOW)?;
        let form = book.forms.publish("Equipo")?;
        let seen = (form.id, form.version);
        for user in [ANA, BETO] {
            let answers = [format!("motivo de {user}")];
            book.forms.submit(seen, user.get(), &answers, NOW)?;
        }
        Ok::<_, bot_application::forms::Error>(())
    });
    assert!(fill.await.unwrap().is_ok());
    for user in [ANA, BETO] {
        let question = format!("pregunta de {user}");
        let suggest = stores
            .attention
            .change(|book| book.faq.suggest(user.get(), &question, None, NOW));
        suggest.await.unwrap().unwrap();
    }
    // Ana atiende el caso de Beto.
    let helper = Actor::Staff(Agent {
        person: ANA,
        manages: true,
        general: false,
        roles: &[],
    });
    let take = Request::Take {
        id: InteractionId::new(12),
        lapsed: None,
    };
    let taken = stores
        .cases
        .handle(GUILD, helper, InteractionId::new(50), NOW, take)
        .await;
    assert!(matches!(taken, Ok(Ok(_))));
    let (text, _) = ask(&stores.sources(), "resumen", json!([])).await;
    assert!(text.contains("Casos que atendiste: 1"), "{text}");
    assert!(text.contains("Respuestas a formularios: 1"), "{text}");
    let (_, file) = ask(&stores.sources(), "exportar", json!([])).await;
    let file = file.unwrap();
    assert_eq!(
        file["formularios"][0]["respuestas"][0]["texto"],
        "motivo de 104"
    );
    assert_eq!(file["sugerencias"][0]["pregunta"], "pregunta de 104");
    assert_eq!(file["soporte_atendido"][0]["a_cargo"], true);
    assert!(!file.to_string().contains("105"), "{file}");
    ask(&stores.sources(), "borrar", confirm(true)).await;
    let again = Stores::open(&dir);
    let left = again.attention.read(|book| {
        let replies = &book.forms.named("Equipo").unwrap().replies;
        let people: Vec<_> = replies.iter().map(|reply| reply.person).collect();
        (people, book.faq.suggestions().len())
    });
    assert_eq!(left.await, (vec![105], 1));
    let case = &again.cases.owned(BETO, NOW).await[0];
    assert!(case.track.holder.is_none());
    let gone = |one: &Move<UserId>| one.by == bot_application::support::Author::Gone;
    assert!(case.track.moves.iter().all(gone));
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
    assert_eq!(file["cumpleanos"]["en_calendario"], false);
    assert_eq!(file["cumpleanos"]["saludo_activo"], true);
    assert_eq!(file["ausencia"]["motivo"], "viaje de 104");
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
async fn verification_and_temporary_roles_are_shown_and_only_the_finished_part_is_erased() {
    use bot_application::loans::{End, Order, Stage};
    let dir = TestDir::new("ingreso-propio");
    let stores = Stores::open(&dir);
    let fill = stores.entry.change(|book| {
        for (user, event) in [(ANA, 31), (BETO, 41)] {
            book.admissions.ask(user.get(), NOW).unwrap();
            for role in [10, 11] {
                let order = Order {
                    event: event + role,
                    person: user.get(),
                    role,
                    author: 999,
                    at: NOW,
                    due: NOW + 3600,
                };
                let id = book.loans.reserve(order).unwrap();
                book.loans.advance(id, Stage::Active, NOW);
                if role == 11 {
                    book.loans.advance(id, Stage::Closed(End::Removed), NOW);
                }
            }
        }
    });
    fill.await.unwrap();
    let (text, _) = ask(&stores.sources(), "resumen", json!([])).await;
    assert!(text.contains("Verificación: pedido en espera"), "{text}");
    assert!(text.contains("Roles temporales: 2"), "{text}");
    let (_, file) = ask(&stores.sources(), "exportar", json!([])).await;
    let file = file.unwrap();
    let own = &file["ingreso"];
    assert_eq!(own["pedido_unix"], NOW);
    assert_eq!(own["roles_temporales"].as_array().unwrap().len(), 2);
    // Quién entregó el rol es un dato de otra persona.
    assert!(!file.to_string().contains("999"), "{file}");
    let (text, _) = ask(&stores.sources(), "borrar", confirm(true)).await;
    assert!(text.contains("hasta que venzan"), "{text}");
    let again = EntryStore::open(&dir, GUILD, KEY).unwrap();
    let left = again.read(|book| {
        let (_, loans) = book.loans.entries();
        let of = |user: UserId| {
            loans
                .iter()
                .filter(|l| l.order.person == user.get())
                .count()
        };
        let waits = |user: UserId| book.admissions.waiting(user.get()).is_some();
        (of(ANA), of(BETO), waits(ANA), waits(BETO))
    });
    assert_eq!(left.await, (1, 2, false, true));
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

#[tokio::test]
async fn r14_no_team_metadata_or_inaccessible_case_ids() {
    let dir = TestDir::new("acceso");
    let stores = Stores::open(&dir);
    stores.fill().await;
    let helper = Actor::Staff(bot_application::support::Agent {
        person: ANA,
        manages: true,
        general: false,
        roles: &[],
    });
    let take = Request::Take {
        id: 12.into(),
        lapsed: None,
    };
    assert!(matches!(
        stores
            .cases
            .handle(GUILD, helper, 50.into(), NOW, take)
            .await,
        Ok(Ok(_))
    ));
    let (_, file) = ask_with_permissions(&stores.sources(), "exportar", json!([]), 0).await;
    let file = file.unwrap();
    let former = &file["soporte_atendido"][0];
    assert!(
        former.get("caso").is_none() && former.get("a_cargo").is_none(),
        "{former}"
    );
    assert_eq!(former["movimientos"].as_array().unwrap().len(), 1);
    let own = &file["soporte"][0];
    assert!(own.get("prioridad").is_none() && own.get("etiqueta").is_none());
}

#[tokio::test]
async fn r14_privacy_excludes_expired_suggestions() {
    let dir = TestDir::new("vencida");
    let stores = Stores::open(&dir);
    stores
        .attention
        .change(|b| b.faq.suggest(ANA.get(), "Pregunta", None, NOW))
        .await
        .unwrap()
        .unwrap();
    let later = NOW + bot_application::faq::TERM;
    let data = collect(ANA, &stores.sources(), later).await;
    assert_eq!(export(&data, ANA, GUILD, later)["sugerencias"], json!([]));
    assert!(summary(&data).contains("Sugerencias de preguntas: nada guardado"));
}
