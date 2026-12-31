// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::{
    fake::{TestDir, command as invoke},
    translate::tests::GUILD,
};
use bot_application::history::{Act, DAY, Kind, Outcome, Reserved, Rules};
use serde_json::{Value, json};
use std::{
    fs,
    sync::atomic::{AtomicU64, Ordering},
};

const NOW: i64 = 1_800_000_000;
const KEY: [u8; 32] = [7; 32];
const URL: &str = "https://discord.com/channels/42/200/500";
/// Cuentas. Todas moderan, salvo la primera y `BANNED`.
const VICTIM: u64 = 301;
const BANNED: u64 = 302;
const AUTHOR: u64 = 303;
const REVIEWER: u64 = 304;

struct Bench {
    dir: TestDir,
    inbox: Inbox,
    history: HistoryStore,
    event: AtomicU64,
}

impl Bench {
    async fn new(label: &str) -> Self {
        let dir = TestDir::new(label);
        let bench = Self {
            inbox: Inbox::open(&dir, GUILD, KEY).unwrap(),
            history: HistoryStore::open(&dir, GUILD, KEY).unwrap(),
            dir,
            event: AtomicU64::new(1),
        };
        bench.record(true).await;
        bench
    }

    async fn record(&self, enabled: bool) {
        let change = self.history.change(|h| {
            h.configure(Rules {
                enabled,
                ..Rules::default()
            })
        });
        change.await.unwrap().unwrap();
    }

    /// Baneo de `BANNED` hecho por `AUTHOR`.
    async fn sanction(&self, event: u64) -> u32 {
        let act = Act {
            event,
            kind: Kind::Ban,
            target: Some(BANNED),
            author: AUTHOR,
            channel: 102,
            at: NOW,
        };
        let change = self.history.change(|h| {
            let Reserved::New(id) = h.reserve(act, Reason::Spam)? else {
                panic!("sin caso nuevo");
            };
            h.settle(id, Outcome::Done);
            Ok(id)
        });
        change.await.unwrap().unwrap()
    }

    fn command(&self, user: u64, name: &str, action: &str, options: Value) -> CommandInteraction {
        let person = |id: u64| json!({"id": id.to_string(), "username": "sample"});
        let member = |permissions: &str| {
            json!({
                "roles": [], "joined_at": "2026-01-01T00:00:00Z", "deaf": false, "mute": false,
                "flags": 0, "permissions": permissions
            })
        };
        let users: serde_json::Map<_, _> = [VICTIM, BANNED, AUTHOR, REVIEWER]
            .into_iter()
            .map(|id| (id.to_string(), person(id)))
            .collect();
        // 1 << 40 es aislar temporalmente a miembros.
        let resolved = json!({
            "users": users,
            "members": {
                "301": member("0"), "303": member("1099511627776"), "304": member("1099511627776")
            }
        });
        let options = json!([{"name": action, "type": 1, "options": options}]);
        let mut command = invoke(name, options, resolved);
        command.id = self.event.fetch_add(1, Ordering::Relaxed).into();
        command.user.id = user.into();
        command
    }

    async fn send(&self, command: &CommandInteraction, now: i64) -> String {
        let staff = [AUTHOR, REVIEWER].contains(&command.user.id.get());
        let text = run(command, &self.inbox, &self.history, staff, now).await;
        assert!(text.encode_utf16().count() < 1900, "{text}");
        text
    }

    async fn report(&self, user: u64, action: &str, options: Value) -> String {
        let command = self.command(user, "denuncia", action, options);
        self.send(&command, NOW).await
    }

    async fn appeal(&self, user: u64, action: &str, options: Value) -> String {
        let command = self.command(user, "apelacion", action, options);
        self.send(&command, NOW).await
    }

    fn state(&self) -> Reviews {
        self.inbox.read(Reviews::clone)
    }
}

fn number(name: &str, value: i64) -> Value {
    json!({"name": name, "type": 4, "value": value})
}

fn word(name: &str, value: &str) -> Value {
    json!({"name": name, "type": 3, "value": value})
}

fn person(id: u64) -> Value {
    json!({"name": "persona", "type": 6, "value": id.to_string()})
}

fn take() -> Value {
    json!({"name": "tomar", "type": 5, "value": true})
}

fn against(target: u64) -> Value {
    json!([
        person(target),
        word("categoria", "acoso"),
        word("mensaje", URL)
    ])
}

fn contest(case: u32) -> Value {
    json!([number("caso", case.into()), word("motivo", "contexto")])
}

#[tokio::test]
async fn a_report_never_reveals_who_made_it() {
    let bench = Bench::new("denuncia").await;
    let id = || number("denuncia", 1);
    let text = bench.report(VICTIM, "crear", against(AUTHOR)).await;
    assert!(text.contains("Denuncia 1 recibida"), "{text}");
    let more = "https://ptb.discord.com/channels/42/200/501";
    let text = bench
        .report(VICTIM, "ampliar", json!([id(), word("mensaje", more)]))
        .await;
    assert!(text.contains("Agregué"), "{text}");

    // El equipo la ve sin la identidad. La persona denunciada, que modera, no ve nada.
    let list = bench.report(REVIEWER, "revisar", json!([])).await;
    let shown = bench
        .report(REVIEWER, "revisar", json!([id(), take()]))
        .await;
    for text in [&list, &shown] {
        assert!(text.contains("<@303>") && !text.contains("301"), "{text}");
    }
    assert!(shown.contains(URL) && shown.contains("/501"), "{shown}");
    assert!(shown.contains("a cargo de <@304>"), "{shown}");
    let hidden = bench.report(AUTHOR, "revisar", json!([])).await;
    assert!(hidden.starts_with("No hay denuncias"), "{hidden}");
    let missing = json!([number("denuncia", 99)]);
    assert_eq!(
        bench.report(AUTHOR, "revisar", json!([id()])).await,
        bench.report(AUTHOR, "revisar", missing).await
    );

    let done = json!([id(), word("resultado", "con-medidas")]);
    let denied = bench.report(VICTIM, "resolver", done.clone()).await;
    assert!(denied.contains("solo lo puede hacer el equipo"), "{denied}");
    let text = bench.report(REVIEWER, "resolver", done).await;
    assert!(text.contains("No apliqué ninguna sanción"), "{text}");
    // Quien denunció no ve la conclusión ni quién revisó.
    let own = bench.report(VICTIM, "estado", json!([])).await;
    assert!(own.contains("revisada y cerrada"), "{own}");
    assert!(!own.contains("medidas\n") && !own.contains("304"), "{own}");
    let foreign = bench.report(BANNED, "estado", json!([id()])).await;
    assert!(foreign.starts_with("No tenés"), "{foreign}");
}

#[tokio::test]
async fn a_linked_case_must_be_about_the_same_person() {
    let bench = Bench::new("denuncia-caso").await;
    let case = bench.sanction(900).await;
    bench.report(VICTIM, "crear", against(AUTHOR)).await;
    bench.report(VICTIM, "crear", against(BANNED)).await;
    let resolve = |id: i64, case: i64, finding: &str| {
        json!([
            number("denuncia", id),
            word("resultado", finding),
            number("caso", case)
        ])
    };
    for id in 1..=2 {
        let options = json!([number("denuncia", id), take()]);
        bench.report(REVIEWER, "revisar", options).await;
    }
    let case = i64::from(case);
    let wrong = resolve(1, case, "con-medidas");
    let text = bench.report(REVIEWER, "resolver", wrong).await;
    assert_eq!(text, explain(Error::Mismatch));
    let missing = resolve(2, 99, "con-medidas");
    assert_eq!(bench.report(REVIEWER, "resolver", missing).await, NO_CASE);
    let odd = resolve(2, case, "sin-medidas");
    let text = bench.report(REVIEWER, "resolver", odd).await;
    assert!(text.contains("cuando se tomaron medidas"), "{text}");
    let right = resolve(2, case, "con-medidas");
    let text = bench.report(REVIEWER, "resolver", right).await;
    assert!(text.contains("`2` resuelta"), "{text}");
}

#[tokio::test]
async fn an_appeal_is_decided_by_someone_else_and_changes_no_sanction() {
    let bench = Bench::new("apelacion").await;
    let case = bench.sanction(900).await;
    let before = bench.history.read(|h| h.clone()).await;
    let id = || number("apelacion", 1);
    let list = bench.appeal(BANNED, "ver", json!([])).await;
    assert!(list.contains("Caso `1` · Baneo"), "{list}");
    assert!(list.contains("hasta <t:"), "{list}");
    let foreign = bench.appeal(VICTIM, "abrir", contest(case)).await;
    let missing = bench.appeal(VICTIM, "abrir", contest(99)).await;
    assert!(foreign == NOT_YOURS && missing == NOT_YOURS);

    let text = bench.appeal(BANNED, "abrir", contest(case)).await;
    assert!(text.contains("Apelación 1 abierta"), "{text}");
    let list = bench.appeal(BANNED, "ver", json!([])).await;
    assert!(
        list.contains("Pendiente") && !list.contains("podés apelar"),
        "{list}"
    );
    let conflict = explain(Error::Conflict);
    assert_eq!(
        bench.appeal(AUTHOR, "asignar", json!([id()])).await,
        conflict
    );
    let other = json!([id(), person(AUTHOR)]);
    assert_eq!(bench.appeal(REVIEWER, "asignar", other).await, conflict);
    let outsider = json!([id(), person(VICTIM)]);
    let text = bench.appeal(REVIEWER, "asignar", outsider).await;
    assert!(text.starts_with("Esa persona no tiene"), "{text}");
    let text = bench.appeal(REVIEWER, "asignar", json!([id()])).await;
    assert!(text.contains("a cargo de <@304>"), "{text}");

    let ask = json!([id(), word("respuesta", "pedir-enlace")]);
    let text = bench.appeal(BANNED, "responder", ask.clone()).await;
    assert!(text.contains("de la otra parte"), "{text}");
    bench.appeal(REVIEWER, "responder", ask).await;
    let give = json!([
        id(),
        word("respuesta", "aportar-contexto"),
        word("mensaje", URL)
    ]);
    bench.appeal(BANNED, "responder", give).await;
    let own = bench.appeal(BANNED, "ver", json!([id()])).await;
    let staff = bench.appeal(REVIEWER, "ver", json!([id()])).await;
    for text in [&own, &staff] {
        assert!(text.contains("falta el enlace") && text.contains(URL));
    }
    assert!(!own.contains("303") && !own.contains("304"), "{own}");
    assert!(staff.contains("Sancionó: <@303>"), "{staff}");

    let lift = json!([id(), word("decision", "levantar")]);
    let text = bench.appeal(REVIEWER, "decidir", lift).await;
    assert!(text.contains("No cambié la sanción"), "{text}");
    let text = bench.appeal(REVIEWER, "cerrar", json!([id()])).await;
    assert!(text.contains("cerrada"), "{text}");
    assert!(bench.history.read(|h| *h == before).await);
}

#[tokio::test]
async fn staff_can_register_an_appeal_received_elsewhere() {
    let bench = Bench::new("apelacion-externa").await;
    let case = bench.sanction(900).await;
    let with = |id: u64| {
        let mut options = contest(case);
        options.as_array_mut().unwrap().push(person(id));
        options
    };
    let text = bench.appeal(VICTIM, "abrir", with(BANNED)).await;
    assert_eq!(text, explain(Error::Forbidden));
    let text = bench.appeal(REVIEWER, "abrir", with(VICTIM)).await;
    assert_eq!(text, explain(Error::Mismatch));
    let text = bench.appeal(AUTHOR, "abrir", with(BANNED)).await;
    assert_eq!(text, explain(Error::Conflict));
    let text = bench.appeal(REVIEWER, "abrir", with(BANNED)).await;
    assert!(text.contains("Apelación 1 abierta"), "{text}");
    let own = json!([number("apelacion", 1)]);
    let text = bench.appeal(BANNED, "ver", own).await;
    assert!(text.contains("contacto externo") && !text.contains("304"));
}

#[tokio::test]
async fn a_paused_registry_only_stops_what_is_new() {
    let bench = Bench::new("revisiones-pausa").await;
    let case = bench.sanction(900).await;
    let second = bench.sanction(901).await;
    bench.report(VICTIM, "crear", against(AUTHOR)).await;
    bench.appeal(BANNED, "abrir", contest(case)).await;
    bench.record(false).await;
    assert_eq!(bench.report(VICTIM, "crear", against(BANNED)).await, PAUSED);
    let more = json!([number("denuncia", 1), word("mensaje", URL)]);
    assert_eq!(bench.report(VICTIM, "ampliar", more).await, PAUSED);
    assert_eq!(bench.appeal(BANNED, "abrir", contest(second)).await, PAUSED);
    let text = bench.report(VICTIM, "estado", json!([])).await;
    assert!(text.contains("pendiente"), "{text}");
    let id = json!([number("denuncia", 1)]);
    let text = bench.report(VICTIM, "retirar", id).await;
    assert!(text.starts_with("Retiré"), "{text}");
    let id = json!([number("apelacion", 1)]);
    let text = bench.appeal(REVIEWER, "asignar", id.clone()).await;
    assert!(text.contains("a cargo"), "{text}");
    let text = bench.appeal(BANNED, "cerrar", id).await;
    assert!(text.contains("cerrada"), "{text}");
}

#[tokio::test]
async fn repeated_or_altered_requests_change_nothing() {
    let bench = Bench::new("revisiones-invalidas").await;
    let case = bench.sanction(900).await;
    let first = bench.command(VICTIM, "denuncia", "crear", against(AUTHOR));
    let text = bench.send(&first, NOW).await;
    assert_eq!(bench.send(&first, NOW + 1).await, text);
    let opened = bench.command(BANNED, "apelacion", "abrir", contest(case));
    let text = bench.send(&opened, NOW).await;
    assert_eq!(bench.send(&opened, NOW + 1).await, text);
    let before = bench.state();
    assert!(before.reports().1.len() == 1 && before.appeals().1.len() == 1);

    let mut elsewhere = bench.command(VICTIM, "denuncia", "crear", against(BANNED));
    elsewhere.guild_id = Some(GuildId::new(43));
    assert_eq!(bench.send(&elsewhere, NOW).await, INVALID);
    let id = || number("denuncia", 1);
    for (action, options) in [
        ("crear", json!([])),
        (
            "crear",
            json!([person(AUTHOR), word("categoria", "sin-indicar-x")]),
        ),
        ("crear", json!([person(999), word("categoria", "spam")])),
        ("estado", json!([number("denuncia", -1)])),
        ("retirar", json!([id(), id()])),
        ("resolver", json!([id(), word("resultado", "x")])),
        ("revisar", json!([number("pagina", -1)])),
        ("borrar", json!([id()])),
    ] {
        assert_eq!(
            bench.report(REVIEWER, action, options).await,
            INVALID,
            "{action}"
        );
    }
    let id = || number("apelacion", 1);
    for (action, options) in [
        ("abrir", json!([number("caso", 1)])),
        (
            "abrir",
            json!([number("caso", 1 << 40), word("motivo", "otro")]),
        ),
        ("decidir", json!([id(), word("decision", "x")])),
        ("responder", json!([id(), word("respuesta", "x")])),
        ("cerrar", json!([])),
        ("ver", json!([word("apelacion", "1")])),
    ] {
        assert_eq!(
            bench.appeal(REVIEWER, action, options).await,
            INVALID,
            "{action}"
        );
    }
    for link in [
        "https://discord.com/channels/43/200/500",
        "https://discord.com/channels/42/200",
        "https://discord.com/channels/42/200/500/1",
        "https://discord.com/channels/42/200/0",
        "https://discord.com/channels/42/200/+5",
        "https://discord.com/channels/@me/200/500",
        "https://discord.com.example/channels/42/200/500",
        "http://discord.com/channels/42/200/500",
        "@everyone",
    ] {
        let options = json!([
            person(BANNED),
            word("categoria", "spam"),
            word("mensaje", link)
        ]);
        assert_eq!(bench.report(VICTIM, "crear", options).await, LINK, "{link}");
    }
    assert!(bench.state() == before);
}

#[tokio::test]
async fn everything_survives_a_restart_encrypted_and_tied_to_its_server() {
    let bench = Bench::new("revisiones").await;
    let path = &bench.inbox.file.path;
    assert!(!path.exists());
    let case = bench.sanction(900).await;
    bench.report(VICTIM, "crear", against(AUTHOR)).await;
    bench.report(VICTIM, "crear", against(BANNED)).await;
    let id = || number("denuncia", 1);
    bench
        .report(REVIEWER, "revisar", json!([id(), take()]))
        .await;
    let done = json!([id(), word("resultado", "sin-datos")]);
    bench.report(REVIEWER, "resolver", done).await;
    bench
        .report(VICTIM, "retirar", json!([number("denuncia", 2)]))
        .await;
    bench.appeal(BANNED, "abrir", contest(case)).await;
    let id = || number("apelacion", 1);
    bench.appeal(REVIEWER, "asignar", json!([id()])).await;
    let reply = json!([id(), word("respuesta", "negar"), word("mensaje", URL)]);
    bench.appeal(BANNED, "responder", reply).await;
    let decide = json!([id(), word("decision", "reducir")]);
    bench.appeal(REVIEWER, "decidir", decide).await;
    let before = bench.state();
    assert!(before.appeals().1[0].decision == Some(Decision::Reduce));
    let again = Inbox::open(&bench.dir, GUILD, KEY).unwrap();
    assert!(again.read(|r| *r == before));

    let data = fs::read(path).unwrap();
    assert!(!String::from_utf8_lossy(&data).contains("reporter"));
    assert!(Inbox::open(&bench.dir, GUILD, [8; 32]).is_err());
    fs::copy(path, bench.dir.join("revisiones-43.bin")).unwrap();
    assert!(Inbox::open(&bench.dir, GuildId::new(43), KEY).is_err());
    let foreign = fs::read(bench.dir.join("historial-42.bin")).unwrap();
    let mut newer = data.clone();
    newer[0] += 1;
    for damaged in [&data[..data.len() - 1], &[], &newer, &foreign] {
        fs::write(path, damaged).unwrap();
        assert!(Inbox::open(&bench.dir, GUILD, KEY).is_err());
        assert_eq!(fs::read(path).unwrap(), damaged);
    }
}

#[tokio::test]
async fn a_full_disk_confirms_nothing_and_expiry_is_retried() {
    let bench = Bench::new("revisiones-disco").await;
    bench.report(VICTIM, "crear", against(AUTHOR)).await;
    let saved = fs::read(&bench.inbox.file.path).unwrap();
    bench.inbox.maintain(NOW).unwrap();
    assert_eq!(fs::read(&bench.inbox.file.path).unwrap(), saved);
    // Una carpeta con el nombre del archivo temporal impide escribir.
    let block = bench.dir.join("revisiones-42.tmp");
    fs::create_dir(&block).unwrap();
    assert_eq!(bench.report(VICTIM, "crear", against(BANNED)).await, FAILED);
    let withdraw = json!([number("denuncia", 1)]);
    assert_eq!(bench.report(VICTIM, "retirar", withdraw).await, FAILED);
    let (reports, _) = bench.inbox.owned(VICTIM.into(), NOW);
    assert!(reports.len() == 1 && reports[0].open());

    let end = NOW + OPEN_DAYS * DAY;
    assert_eq!(bench.inbox.maintain(end), Err(PENDING));
    assert!(bench.state().reports().1.is_empty());
    fs::remove_dir(&block).unwrap();
    bench.inbox.maintain(end).unwrap();
    let again = Inbox::open(&bench.dir, GUILD, KEY).unwrap();
    assert!(again.read(|r| r.reports() == (1, &[])));
}

#[test]
fn a_long_list_is_split_and_a_missing_page_is_explained() {
    let lines: Vec<_> = (1..=21).map(|id| format!("`{id}`")).collect();
    let text = paged("Denuncias", &lines, 3);
    assert!(text.contains("`21`") && text.ends_with("Página 3 de 3"));
    for page in [0, 4] {
        assert_eq!(
            paged("Denuncias", &lines, page),
            "Esa página no existe. Hay 3."
        );
    }
}

#[test]
fn the_registry_offers_only_what_is_understood() {
    for name in ["denuncia", "apelacion"] {
        let menu = json!(options(name));
        let menu = menu.as_array().unwrap();
        assert_eq!(menu.len(), 6);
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
    assert!(options("otra").is_empty());
}
