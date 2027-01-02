// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::fake::{self, Discord, TestDir};
use crate::translate::tests::GUILD;
use serde_json::{Value, json};
use serenity::all::Permissions;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

const NOW: i64 = 1_800_000_000;
const TEAM: u64 = 300;
const MEMBER: u64 = 301;

fn respond(reads: &AtomicBool, method: &str, path: &str) -> (u16, Value) {
    let manage = Permissions::MANAGE_GUILD | Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES;
    match (method, path) {
        ("GET", "/guilds/42") => (
            200,
            fake::guild(&[
                fake::role("42", 0, 0),
                fake::role("10", 1, manage.bits()),
                fake::role("20", 2, 0),
                fake::role("30", 3, 0),
            ]),
        ),
        ("GET", "/guilds/42/channels") => (
            200,
            json!([{"id": "200", "type": 0, "name": "general", "position": 0, "permission_overwrites": []}]),
        ),
        // Quien recibe las respuestas no gestiona el servidor.
        ("GET", "/guilds/42/members/302") => {
            let role = if reads.load(Ordering::SeqCst) {
                "20"
            } else {
                "30"
            };
            (200, fake::member("302", role))
        }
        ("GET", "/guilds/42/members/301") => (200, fake::member("301", "30")),
        ("GET", path) if path.starts_with("/guilds/42/members/") => {
            let id = path.rsplit('/').next().unwrap();
            (200, fake::member(id, "10"))
        }
        _ => (200, fake::message()),
    }
}

struct Office {
    discord: Discord,
    store: AttentionStore,
    reads: Arc<AtomicBool>,
    _dir: TestDir,
}

impl Office {
    async fn new(label: &str) -> Self {
        let dir = TestDir::new(label);
        let reads = Arc::new(AtomicBool::new(true));
        let answer = reads.clone();
        Self {
            discord: Discord::start(move |method: &str, path: &str| respond(&answer, method, path))
                .await,
            store: AttentionStore::open(&dir, GUILD, [7; 32]).unwrap(),
            reads,
            _dir: dir,
        }
    }

    async fn ask(&self, person: u64, action: &str, options: Value) -> (String, Value) {
        let resolved =
            json!({"roles": {"20": fake::role("20", 2, 0), "42": fake::role("42", 0, 0)}});
        let options = json!([{"name": action, "type": 1, "options": options}]);
        let mut command = fake::command("formulario", options, resolved);
        command.user.id = person.into();
        command.channel_id = 200.into();
        let desk = Desk {
            departures: &Default::default(),
            http: &self.discord.http,
            command: &command,
            guild: GUILD,
            store: &self.store,
            now: NOW,
        };
        let shown = desk.run().await;
        (shown.text, json!(shown.embed))
    }

    async fn ready(label: &str) -> Self {
        let office = Self::new(label).await;
        let (text, _) = office.ask(TEAM, "crear", create("20")).await;
        assert!(text.contains("Creé") && text.contains("<@&20>"), "{text}");
        let field = json!([
            text_option("formulario", "equipo"),
            text_option("nombre", "¿Por qué?")
        ]);
        let (text, sheet) = office.ask(TEAM, "campo", field).await;
        assert!(
            text.starts_with("Listo") && sheet.to_string().contains("obligatorio"),
            "{text}"
        );
        let (text, _) = office
            .ask(
                TEAM,
                "publicar",
                json!([text_option("formulario", "Equipo")]),
            )
            .await;
        assert!(text.starts_with("Publiqué"), "{text}");
        office
    }

    async fn revision(&self) -> (u64, u32) {
        let form = self.store.read(|book| book.forms.named("equipo").cloned());
        let f = form.await.unwrap();
        (f.id, f.version)
    }
}

fn text_option(name: &str, value: &str) -> Value {
    json!({"name": name, "type": 3, "value": value})
}

fn number(name: &str, value: impl Into<Value>) -> Value {
    json!({"name": name, "type": 4, "value": value.into()})
}

fn flag(name: &str, value: bool) -> Value {
    json!({"name": name, "type": 5, "value": value})
}

fn create(role: &str) -> Value {
    json!([
        text_option("nombre", "Equipo"), text_option("descripcion", "Sumate @everyone"),
        {"name": "rol", "type": 8, "value": role}, number("dias", 10)
    ])
}

fn form() -> Value {
    text_option("formulario", "Equipo")
}

#[tokio::test]
async fn whoever_answers_sees_first_who_reads_it() {
    let office = Office::ready("formulario-lectura").await;
    let posted = office.discord.changes();
    assert_eq!(posted.len(), 1);
    assert!(
        posted[0].contains("<@&20>") && posted[0].contains(r#""allowed_mentions":{"parse":[],"#),
        "{posted:?}"
    );
    let (id, v) = office.revision().await;
    let code = format!("{id}:{v}");
    assert!(posted[0].contains(&format!("fo:{code}")), "{posted:?}");

    let (text, _) = office.ask(MEMBER, "enviar", json!([])).await;
    assert!(text.contains("Equipo"), "{text}");
    // Sin la revisión que se muestra junto con el rol, no se envía.
    let blind = json!([form(), text_option("respuesta1", "Porque sí")]);
    let (text, _) = office.ask(MEMBER, "enviar", blind).await;
    assert!(text.starts_with("Antes mirá"), "{text}");
    let (text, sheet) = office.ask(MEMBER, "enviar", json!([form()])).await;
    assert!(
        text.contains("<@&20>") && text.contains(&format!("revision:{code}")),
        "{text}"
    );
    assert!(sheet.to_string().contains("Por qué"), "{sheet}");
    let answer = |text: &str| {
        json!([
            form(),
            text_option("revision", &code),
            text_option("respuesta1", text)
        ])
    };
    let (text, _) = office.ask(MEMBER, "enviar", answer("Porque sí")).await;
    assert!(text.starts_with("Guardé"), "{text}");
    let (text, _) = office.ask(MEMBER, "enviar", answer("Mejor esto")).await;
    assert!(text.starts_with("Reemplacé"), "{text}");
    let extra = json!([
        form(),
        text_option("revision", &code),
        text_option("respuesta2", "x")
    ]);
    let (text, _) = office.ask(MEMBER, "enviar", extra).await;
    assert!(text.contains("tiene 1 campos"), "{text}");

    let (text, embed) = office.ask(302, "respuestas", json!([form()])).await;
    assert!(
        text.contains("Respuesta 1 de 1") && text.contains("<@301>"),
        "{text}"
    );
    assert!(embed.to_string().contains("Mejor esto") && !embed.to_string().contains("Porque sí"));
    let (text, _) = office.ask(302, "respuestas", json!([])).await;
    assert!(text.contains("1 respuestas"), "{text}");
    // Gestionar el servidor no alcanza, y perder el rol corta el acceso.
    for person in [TEAM, MEMBER] {
        let (text, _) = office.ask(person, "respuestas", json!([form()])).await;
        assert_eq!(text, UNREADABLE);
    }
    office.reads.store(false, Ordering::SeqCst);
    let (text, embed) = office.ask(302, "respuestas", json!([form()])).await;
    assert!(text == UNREADABLE && embed.is_null());

    let (text, _) = office
        .ask(MEMBER, "enviar", json!([form(), flag("quitar", true)]))
        .await;
    assert!(text.starts_with("Borré"), "{text}");
    office.reads.store(true, Ordering::SeqCst);
    let (text, _) = office.ask(302, "respuestas", json!([form()])).await;
    assert!(text.contains("no tiene respuestas"), "{text}");
    assert!(office.discord.changes().is_empty());
}

#[tokio::test]
async fn an_old_window_is_rejected_after_an_edit_or_a_close() {
    let office = Office::ready("formulario-viejo").await;
    let seen = office.revision().await;
    assert!(window(&office.store, seen).is_ok());
    let field = json!([
        form(),
        text_option("nombre", "Horario"),
        flag("obligatorio", false)
    ]);
    office.ask(TEAM, "campo", field).await;
    let text = submit(
        &office.store,
        seen,
        MEMBER,
        vec!["a".into()],
        NOW,
        (&Default::default(), 1.into()),
    )
    .await;
    assert_eq!(text, CHANGED);
    assert!(window(&office.store, seen).is_err());
    office.ask(TEAM, "publicar", json!([form()])).await;
    let now = office.revision().await;
    let Ok(CreateInteractionResponse::Modal(modal)) = window(&office.store, now) else {
        panic!("Se esperaba una ventana");
    };
    let modal = json!(modal);
    assert_eq!(modal["components"].as_array().unwrap().len(), 2, "{modal}");
    assert_eq!(modal["components"][1]["components"][0]["required"], false);
    office.ask(TEAM, "cerrar", json!([form()])).await;
    let text = submit(
        &office.store,
        now,
        MEMBER,
        vec!["a".into(), String::new()],
        NOW,
        (&Default::default(), 1.into()),
    )
    .await;
    assert!(text.contains("cerrado"), "{text}");
    let (text, _) = office
        .ask(TEAM, "borrar", json!([form(), flag("confirmar", false)]))
        .await;
    assert!(text.starts_with("No borré"), "{text}");
    let (text, _) = office
        .ask(TEAM, "borrar", json!([form(), flag("confirmar", true)]))
        .await;
    assert!(text.starts_with("Borré"), "{text}");
    assert!(
        window(&office.store, now)
            .err()
            .unwrap()
            .contains("ya se borró")
    );
}

#[tokio::test]
async fn management_needs_the_current_permission_and_safe_fields() {
    let office = Office::new("formulario-permiso").await;
    // El comando llegó con permiso, pero ya no lo tiene.
    let (text, _) = office.ask(MEMBER, "crear", create("20")).await;
    assert!(text.contains("Ya no tenés"), "{text}");
    let (text, _) = office.ask(TEAM, "crear", create("42")).await;
    assert!(text.contains("@everyone"), "{text}");
    office.ask(TEAM, "crear", create("20")).await;
    let (text, _) = office.ask(TEAM, "publicar", json!([form()])).await;
    assert!(text.contains("al menos un campo"), "{text}");
    let secret = json!([form(), text_option("nombre", "Tu contraseña")]);
    let (text, _) = office.ask(TEAM, "campo", secret).await;
    assert!(text.contains("No agrego campos"), "{text}");
    // Uno sin publicar no se anuncia ni se responde.
    let (text, _) = office.ask(MEMBER, "enviar", json!([form()])).await;
    assert_eq!(text, explain(Error::NotFound));
    for options in [
        json!([flag("quitar", true)]),
        json!([form(), form()]),
        json!([form(), flag("otra", true)]),
    ] {
        let (text, _) = office.ask(MEMBER, "enviar", options).await;
        assert_eq!(text, INVALID);
    }
    assert!(office.discord.changes().is_empty());
}

#[tokio::test]
async fn a_refused_button_leaves_the_form_usable_by_command() {
    let dir = TestDir::new("formulario-rechazo");
    let reads = AtomicBool::new(true);
    let discord = Discord::start(move |method: &str, path: &str| match method {
        "POST" => (
            403,
            json!({"code": 50013, "message": "Missing Permissions"}),
        ),
        _ => respond(&reads, method, path),
    })
    .await;
    let office = Office {
        discord,
        store: AttentionStore::open(&dir, GUILD, [7; 32]).unwrap(),
        reads: Arc::default(),
        _dir: dir,
    };
    office.ask(TEAM, "crear", create("20")).await;
    office
        .ask(
            TEAM,
            "campo",
            json!([form(), text_option("nombre", "Motivo")]),
        )
        .await;
    let (text, _) = office.ask(TEAM, "publicar", json!([form()])).await;
    assert!(text.contains("no me dejó publicar"), "{text}");
    let (text, _) = office.ask(MEMBER, "enviar", json!([form()])).await;
    assert!(text.contains("revision:"), "{text}");
}

#[test]
fn only_its_own_buttons_are_recognized() {
    assert_eq!(seen("fo:1:2"), Some((1, 2)));
    for id in ["fo:1", "fo:1:2:3", "fo:a:2", "rp:1:2", "fo:-1:2"] {
        assert!(seen(id).is_none(), "{id}");
    }
}

#[test]
fn the_longest_answer_fits_in_a_field() {
    for text in ["`".repeat(usize::from(MAX_ANSWER)), "🎲".repeat(200)] {
        assert!(quote(&text).encode_utf16().count() <= 1024);
    }
}

#[tokio::test]
async fn r14_revision_cannot_cross_installations() {
    let old = Office::ready("anterior").await;
    let new = Office::ready("nueva").await;
    let preview = old.ask(MEMBER, "enviar", json!([form()])).await.0;
    let code = preview
        .split("revision:")
        .nth(1)
        .unwrap()
        .split('`')
        .next()
        .unwrap();
    let answer = json!([
        form(),
        text_option("revision", code),
        text_option("respuesta1", "privado")
    ]);
    let result = new.ask(MEMBER, "enviar", answer).await.0;
    assert!(!result.contains("Guardé"), "{result}");
    let old_revision = old.revision().await;
    assert!(window(&new.store, old_revision).is_err());
    let late = submit(
        &new.store,
        old_revision,
        MEMBER,
        vec!["privado".into()],
        NOW,
        (&Default::default(), 1.into()),
    )
    .await;
    assert!(!late.contains("Guardé"), "{late}");
    assert!(
        new.store
            .read(|book| book.forms.named("Equipo").unwrap().replies.is_empty())
            .await
    );
}

#[tokio::test]
async fn r14_publish_rechecks_management() {
    let mut office = Office::new("revocado").await;
    office.ask(TEAM, "crear", create("20")).await;
    office
        .ask(
            TEAM,
            "campo",
            json!([form(), text_option("nombre", "Horario")]),
        )
        .await;
    let first = AtomicBool::new(true);
    office.discord = Discord::start(move |method: &str, path: &str| {
        if path == "/guilds/42/members/300" && !first.swap(false, Ordering::SeqCst) {
            return (200, fake::member("300", "20"));
        }
        let (status, mut body) = respond(&first, method, path);
        if path == "/guilds/42" {
            body["roles"][2] = fake::role(
                "20",
                2,
                (Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES).bits(),
            );
        }
        (status, body)
    })
    .await;
    let text = office.ask(TEAM, "publicar", json!([form()])).await.0;
    assert!(office.discord.changes().is_empty(), "{text}");
    assert!(
        office
            .store
            .read(|b| b.forms.named("Equipo").unwrap().stage == Stage::Draft)
            .await
    );
}
