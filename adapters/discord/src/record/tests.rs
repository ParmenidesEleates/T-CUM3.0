// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::{
    fake::{Discord, TestDir, command as invoke, message},
    translate::tests::GUILD,
};
use bot_application::history::{Act, DAY, Reserved};
use serde_json::{Value, json};

const NOW: i64 = 1_800_000_000;

struct Bench {
    dir: TestDir,
    store: HistoryStore,
}

impl Bench {
    fn new(label: &str) -> Self {
        let dir = TestDir::new(label);
        let store = HistoryStore::open(&dir, GUILD, [7; 32]).unwrap();
        Self { dir, store }
    }

    async fn ask(&self, name: &str, action: &str, options: Value) -> String {
        let options = json!([{"name": action, "type": 1, "options": options}]);
        let resolved = json!({
            "users": {"300": {"id": "300", "username": "ana"}},
            "channels": {"200": {"id": "200", "type": 0, "name": "c", "permissions": "0"}}
        });
        let command = invoke(name, options, resolved);
        let store = Some(&self.store);
        let text = if name == "caso" {
            cases(&command, store, NOW).await
        } else {
            run(&command, store, NOW).await
        };
        assert!(text.encode_utf16().count() < 1900, "{text}");
        text
    }

    async fn rule(&self, action: &str, options: Value) -> String {
        self.ask("registro", action, options).await
    }

    async fn case(&self, action: &str, options: Value) -> String {
        self.ask("caso", action, options).await
    }

    async fn add(&self, event: u64, at: i64) -> Reserved {
        let act = Act {
            event,
            kind: Kind::Ban,
            target: Some(300),
            author: 104,
            channel: 102,
            at,
        };
        let edit = self.store.change(|h| {
            let reserved = h.reserve(act, Reason::Unspecified)?;
            if let Reserved::New(id) = reserved {
                h.settle(id, Outcome::Done);
            }
            Ok(reserved)
        });
        edit.await.unwrap().unwrap()
    }
}

fn flag(name: &str, value: bool) -> Value {
    json!({"name": name, "type": 5, "value": value})
}

fn number(name: &str, value: i64) -> Value {
    json!({"name": name, "type": 4, "value": value})
}

fn word(name: &str, value: &str) -> Value {
    json!({"name": name, "type": 3, "value": value})
}

fn channel() -> Value {
    json!({"name": "canal", "type": 7, "value": "200"})
}

#[tokio::test]
async fn recording_needs_an_explicit_confirmation() {
    let bench = Bench::new("registro");
    let shown = bench.rule("consultar", json!([])).await;
    assert!(
        shown.contains("en pausa") && shown.contains("30 días"),
        "{shown}"
    );
    let text = bench
        .rule("activar", json!([flag("confirmar", false)]))
        .await;
    assert!(text.starts_with("No activé nada"), "{text}");
    assert!(bench.add(1, NOW).await == Reserved::Skipped);
    bench
        .rule("activar", json!([flag("confirmar", true)]))
        .await;
    assert!(bench.add(1, NOW).await == Reserved::New(1));
    bench.rule("pausar", json!([])).await;
    assert!(bench.add(2, NOW).await == Reserved::Skipped);
    // La pausa conserva la consulta.
    let shown = bench.case("ver", json!([number("caso", 1)])).await;
    assert!(shown.contains("Caso 1 · Baneo · abierto"), "{shown}");
}

#[tokio::test]
async fn pausing_works_with_a_full_disk() {
    let bench = Bench::new("registro-disco");
    bench
        .rule("activar", json!([flag("confirmar", true)]))
        .await;
    std::fs::create_dir(bench.dir.join("historial-42.tmp")).unwrap();
    let text = bench.rule("pausar", json!([])).await;
    assert!(text.contains("no pude guardarlo"), "{text}");
    assert!(bench.add(1, NOW).await == Reserved::Skipped);
    let text = bench
        .rule("activar", json!([flag("confirmar", true)]))
        .await;
    assert_eq!(text, keys::FAILED);
}

#[tokio::test]
async fn rules_choose_what_is_kept() {
    let bench = Bench::new("registro-reglas");
    bench
        .rule("activar", json!([flag("confirmar", true)]))
        .await;
    let skip = json!([word("accion", "banear"), flag("guardar", false)]);
    bench.rule("tipos", skip).await;
    assert!(bench.add(1, NOW).await == Reserved::Skipped);
    let keep = json!([word("accion", "banear"), flag("guardar", true)]);
    bench.rule("tipos", keep).await;
    bench.rule("destino", json!([channel()])).await;
    bench
        .rule("excluir", json!([channel(), flag("excluir", true)]))
        .await;
    let shown = bench.rule("consultar", json!([])).await;
    assert_eq!(shown.matches("<#200>").count(), 2, "{shown}");
    bench
        .rule("excluir", json!([channel(), flag("excluir", false)]))
        .await;
    bench.rule("destino", json!([])).await;
    let shown = bench.rule("consultar", json!([])).await;
    assert!(
        !shown.contains("<#200>") && shown.contains("Baneo"),
        "{shown}"
    );
}

#[tokio::test]
async fn a_shorter_term_asks_before_erasing() {
    let bench = Bench::new("registro-plazo");
    bench
        .rule("activar", json!([flag("confirmar", true)]))
        .await;
    bench.add(1, NOW - 10 * DAY).await;
    bench.add(2, NOW).await;
    let text = bench.rule("retencion", json!([number("dias", 7)])).await;
    assert!(text.contains("se borran 1 casos"), "{text}");
    assert!(
        bench
            .case("ver", json!([number("caso", 1)]))
            .await
            .contains("Caso 1")
    );
    let confirmed = json!([number("dias", 7), flag("confirmar", true)]);
    let text = bench.rule("retencion", confirmed).await;
    assert!(
        text.contains("7 días") && text.contains("ahora: 1"),
        "{text}"
    );
    assert_eq!(bench.case("ver", json!([number("caso", 1)])).await, UNKNOWN);
    // Alargarlo no necesita confirmación.
    let text = bench.rule("retencion", json!([number("dias", 90)])).await;
    assert!(text.contains("90 días"), "{text}");
}

#[tokio::test]
async fn a_case_is_completed_resolved_and_corrected_with_a_trace() {
    let bench = Bench::new("caso");
    bench
        .rule("activar", json!([flag("confirmar", true)]))
        .await;
    bench.add(1, NOW).await;
    bench.add(2, NOW).await;
    let one = || number("caso", 1);
    let done = |text: String| assert!(text.contains("/caso ver caso:1"), "{text}");
    done(
        bench
            .case("motivo", json!([one(), word("motivo", "spam")]))
            .await,
    );
    done(
        bench
            .case("nota", json!([one(), word("texto", "@everyone **ojo**")]))
            .await,
    );
    done(
        bench
            .case("relacionar", json!([one(), number("otro", 2)]))
            .await,
    );
    done(bench.case("resolver", json!([one()])).await);
    let text = bench
        .case("nota", json!([one(), word("texto", "tarde")]))
        .await;
    assert!(text.contains("/caso rectificar"), "{text}");
    done(
        bench
            .case("rectificar", json!([one(), word("resultado", "rechazada")]))
            .await,
    );
    let shown = bench.case("ver", json!([one()])).await;
    for part in [
        "resuelto",
        "Spam o publicidad",
        "rechazada por Discord",
        "Relacionado con: `2`",
        "resultado «hecha» · cambió <@104>",
        r"\@everyone \*\*ojo\*\*",
    ] {
        assert!(shown.contains(part), "{part}: {shown}");
    }
    let open = bench.case("buscar", json!([flag("abiertos", true)])).await;
    assert!(
        open.contains("encontrados: 1") && open.contains("`2`"),
        "{open}"
    );
    let person = json!({"name": "persona", "type": 6, "value": "300"});
    let found = bench
        .case("buscar", json!([person, word("accion", "banear")]))
        .await;
    assert!(found.contains("encontrados: 2"), "{found}");
    let none = bench
        .case("buscar", json!([word("accion", "limpiar")]))
        .await;
    assert!(none.starts_with("No hay casos"), "{none}");
    let far = bench.case("buscar", json!([number("pagina", 3)])).await;
    assert_eq!(far, "Esa página no existe. Hay 1.");
}

#[tokio::test]
async fn altered_requests_change_nothing() {
    let bench = Bench::new("caso-invalido");
    bench
        .rule("activar", json!([flag("confirmar", true)]))
        .await;
    bench.add(1, NOW).await;
    let before = bench.store.read(History::clone).await;
    let one = || number("caso", 1);
    for (action, options) in [
        ("ver", json!([])),
        ("ver", json!([one(), one()])),
        ("ver", json!([word("caso", "1")])),
        ("ver", json!([number("caso", -1)])),
        ("motivo", json!([one(), word("motivo", "inventado")])),
        ("nota", json!([one(), word("texto", "  ")])),
        ("rectificar", json!([one(), word("resultado", "en-curso")])),
        ("buscar", json!([flag("ajena", true)])),
        (
            "buscar",
            json!([{"name": "persona", "type": 6, "value": "999"}]),
        ),
        ("borrar", json!([one()])),
    ] {
        let text = bench.case(action, options).await;
        assert_eq!(text, INVALID, "{action}");
    }
    for (action, options) in [
        ("activar", json!([])),
        ("retencion", json!([number("dias", 3)])),
        ("retencion", json!([number("dias", 90_000)])),
        ("tipos", json!([word("accion", "x"), flag("guardar", true)])),
        ("pausar", json!([one()])),
    ] {
        assert_eq!(bench.rule(action, options).await, INVALID, "{action}");
    }
    assert!(bench.store.read(|h| *h == before).await);
}

#[tokio::test]
async fn the_notice_names_nobody() {
    let discord = Discord::start(|_, _| (200, message())).await;
    let bench = Bench::new("registro-aviso");
    bench
        .rule("activar", json!([flag("confirmar", true)]))
        .await;
    bench.add(1, NOW).await;
    announce(&discord.http, &bench.store, 1, NOW).await;
    assert!(discord.changes().is_empty());
    bench.rule("destino", json!([channel()])).await;
    announce(&discord.http, &bench.store, 1, NOW).await;
    let sent = discord.changes();
    assert_eq!(sent.len(), 1);
    assert!(sent[0].contains("/channels/200/messages") && sent[0].contains("Baneo"));
    assert!(
        !sent[0].contains("300") && !sent[0].contains("104"),
        "{sent:?}"
    );
}

#[test]
fn the_registry_offers_only_what_is_understood() {
    for menu in [json!(options()), json!(case_options())] {
        let menu = menu.as_array().unwrap();
        assert_eq!(menu.len(), 7);
        for action in menu {
            let empty = Vec::new();
            let options = action["options"].as_array().unwrap_or(&empty);
            let required: Vec<_> = options.iter().map(|o| o["required"] == true).collect();
            assert!(required.is_sorted_by(|a, b| a >= b), "{action}");
            for option in options.iter().chain([action]) {
                let text = option["description"].as_str().unwrap();
                assert!((1..=100).contains(&text.chars().count()), "{text}");
            }
        }
    }
}

#[tokio::test]
async fn extending_retention_does_not_resurrect_cases_between_sweeps() {
    let bench = Bench::new("plazo-vencido");
    bench
        .rule("activar", json!([flag("confirmar", true)]))
        .await;
    bench.add(1, NOW - 31 * DAY).await;
    let text = bench.rule("retencion", json!([number("dias", 90)])).await;
    assert!(text.contains("90 días"), "{text}");
    assert_eq!(bench.case("ver", json!([number("caso", 1)])).await, UNKNOWN);
    let reopened = HistoryStore::open(&bench.dir, GUILD, [7; 32]).unwrap();
    assert_eq!(reopened.read(|h| h.entries().1.len()).await, 0);
}

#[tokio::test]
async fn every_long_note_is_reachable_even_with_the_largest_footer() {
    let bench = Bench::new("caso-extenso");
    bench
        .rule("activar", json!([flag("confirmar", true)]))
        .await;
    bench.add(1, NOW).await;
    for i in 0..10 {
        let text = format!("n{i}{}", "*".repeat(298));
        bench
            .case("nota", json!([number("caso", 1), word("texto", &text)]))
            .await;
    }
    let mut all = String::new();
    for page in 1..=11 {
        let text = bench
            .case("ver", json!([number("caso", 1), number("pagina", page)]))
            .await;
        assert!(text.encode_utf16().count() < 930);
        all.push_str(&text);
    }
    for i in 0..10 {
        assert_eq!(
            all.matches(&format!("n{i}{}", r"\*".repeat(298))).count(),
            1
        );
    }
}
