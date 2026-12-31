// SPDX-License-Identifier: AGPL-3.0-only
//! Recorridos con un almacén cifrado real en una carpeta de prueba. Todos los datos son ficticios.
use super::*;
use crate::{
    Mode,
    fake::{self, TestDir},
    translate::{tests::GUILD, with_footer},
};
use serde_json::{Value, json};
use serenity::all::{GuildId, UserId};

const KEY: [u8; 32] = [7; 32];
const NOW: i64 = 1_800_000_000;
const OWNER: u64 = 104;
const OTHER: u64 = 300;

fn text(name: &str, value: &str) -> Value {
    json!({"name": name, "type": 3, "value": value})
}

fn page(value: i64) -> Value {
    json!({"name": "pagina", "type": 4, "value": value})
}

fn confirm(value: bool) -> Value {
    json!({"name": "confirmar", "type": 5, "value": value})
}

/// Subcomando con sus opciones.
fn sub(name: &str, options: Value) -> Value {
    json!([{"name": name, "type": 1, "options": options}])
}

fn command(scope: Scope, options: Value) -> CommandInteraction {
    fake::command(command_name(scope), options, json!({}))
}

struct Office {
    store: CaseStore,
    now: i64,
    event: u64,
    dir: TestDir,
}

impl Office {
    fn new(label: &str) -> Self {
        let dir = TestDir::new(label);
        Self {
            store: CaseStore::open(&dir, GUILD, KEY).unwrap(),
            now: NOW,
            event: 1000,
            dir,
        }
    }

    async fn open(label: &str) -> Self {
        let mut office = Self::new(label);
        let text = office.staff("activar", json!([])).await;
        assert!(text.starts_with("Soporte activado"), "{text}");
        office
    }

    /// Cada pedido llega con su propio identificador, un segundo después del anterior.
    async fn ask(&mut self, scope: Scope, user: u64, name: &str, options: Value) -> String {
        self.event += 1;
        self.now += 1;
        let mut command = command(scope, sub(name, options));
        command.id = InteractionId::new(self.event);
        command.user.id = UserId::new(user);
        respond(&command, scope, &self.store, self.now).await
    }

    async fn member(&mut self, user: u64, name: &str, options: Value) -> String {
        self.ask(Scope::Personal, user, name, options).await
    }

    async fn staff(&mut self, name: &str, options: Value) -> String {
        self.ask(Scope::Staff, 500, name, options).await
    }

    /// Abre un caso y devuelve su número.
    async fn case(&mut self, user: u64, message: &str) -> String {
        let answer = self
            .member(user, "abrir", json!([text("mensaje", message)]))
            .await;
        let id = self.event.to_string();
        assert!(answer.contains(&format!("`{id}`")), "{answer}");
        id
    }
}

#[tokio::test]
async fn a_case_goes_from_the_question_to_the_deletion() {
    let mut office = Office::open("recorrido").await;
    let id = office.case(OWNER, "No puedo entrar al canal").await;

    let pending = office.staff("pendientes", json!([])).await;
    assert!(pending.contains(&format!("`{id}`")), "{pending}");
    assert!(pending.contains("falta responder"), "{pending}");
    // La lista no revela el texto ni a quién pertenece.
    assert!(
        !pending.contains("canal") && !pending.contains("104"),
        "{pending}"
    );

    let seen = office.staff("ver", json!([text("id", &id)])).await;
    assert!(
        seen.contains("```\nNo puedo entrar al canal\n```"),
        "{seen}"
    );
    assert!(seen.contains("**Quien abrió el caso**") && !seen.contains("104"));
    let answer = json!([text("id", &id), text("mensaje", "Ya podés entrar")]);
    let saved = office.staff("responder", answer).await;
    assert!(saved.starts_with("Guardé la respuesta"), "{saved}");

    // Sin elegir página se ve lo último, y la anterior sigue disponible.
    let last = office.member(OWNER, "ver", json!([text("id", &id)])).await;
    assert!(last.contains("mensaje 2 de 2\n**Equipo**"), "{last}");
    assert!(last.contains("Ya podés entrar") && !last.contains("500"));
    let first = json!([page(1), text("id", &id)]);
    let first = office.member(OWNER, "ver", first).await;
    assert!(first.contains("mensaje 1 de 2\n**Vos**"), "{first}");
    let listed = office.member(OWNER, "listar", json!([])).await;
    assert!(listed.contains("tenés una respuesta"), "{listed}");

    let closed = office
        .member(OWNER, "cerrar", json!([text("id", &id)]))
        .await;
    assert!(closed.starts_with("Cerraste"), "{closed}");
    let late = json!([text("id", &id), text("mensaje", "Gracias")]);
    let late = office.member(OWNER, "responder", late).await;
    assert_eq!(late, "Ese caso ya está cerrado.");
    assert_eq!(
        office.staff("pendientes", json!([])).await,
        "No hay casos abiertos."
    );

    let unsure = json!([text("id", &id), confirm(false)]);
    let unsure = office.member(OWNER, "borrar", unsure).await;
    assert!(unsure.starts_with("No borré nada"), "{unsure}");
    let sure = json!([text("id", &id), confirm(true)]);
    let sure = office.member(OWNER, "borrar", sure).await;
    assert!(sure.starts_with("Borraste"), "{sure}");
    assert_eq!(
        office.member(OWNER, "listar", json!([])).await,
        "No tenés casos guardados."
    );
}

#[tokio::test]
async fn another_member_cannot_tell_that_a_case_exists() {
    let mut office = Office::open("ajeno").await;
    let id = office.case(OWNER, "Dato privado").await;
    for number in [id.as_str(), "999"] {
        for (name, extra) in [
            ("ver", None),
            ("responder", Some(text("mensaje", "Hola"))),
            ("cerrar", None),
            ("borrar", Some(confirm(true))),
            ("borrar", Some(confirm(false))),
        ] {
            let mut options = vec![text("id", number)];
            options.extend(extra);
            let answer = office.member(OTHER, name, json!(options)).await;
            assert_eq!(answer, explain(Error::NotFound, Scope::Personal), "{name}");
        }
    }
    let listed = office.member(OTHER, "listar", json!([])).await;
    assert_eq!(listed, "No tenés casos guardados.");
    let seen = office.member(OWNER, "ver", json!([text("id", &id)])).await;
    assert!(seen.contains("abierto · mensaje 1 de 1"), "{seen}");
}

#[tokio::test]
async fn the_name_is_not_the_identity_and_other_servers_are_rejected() {
    let mut office = Office::open("identidad").await;
    let id = office.case(OWNER, "Dato privado").await;
    // Otra cuenta con el mismo nombre visible.
    let mut same_name = command(Scope::Personal, sub("ver", json!([text("id", &id)])));
    let original = same_name.user.name.clone();
    same_name.user.id = UserId::new(OTHER);
    assert_eq!(same_name.user.name, original);
    let answer = respond(&same_name, Scope::Personal, &office.store, office.now).await;
    assert_eq!(answer, explain(Error::NotFound, Scope::Personal));

    let mut elsewhere = command(Scope::Staff, sub("ver", json!([text("id", &id)])));
    elsewhere.guild_id = Some(GuildId::new(43));
    let answer = respond(&elsewhere, Scope::Staff, &office.store, office.now).await;
    assert_eq!(answer, FAILED);
    elsewhere.guild_id = None;
    let answer = respond(&elsewhere, Scope::Staff, &office.store, office.now).await;
    assert_eq!(answer, INVALID);
}

#[tokio::test]
async fn a_pause_keeps_reading_closing_and_deleting() {
    let mut office = Office::new("pausa");
    // Empieza desactivado.
    let options = || json!([text("mensaje", "Hola")]);
    let answer = office.member(OWNER, "abrir", options()).await;
    assert!(answer.starts_with("El soporte no recibe"), "{answer}");
    office.staff("activar", json!([])).await;
    let id = office.case(OWNER, "Hola").await;
    let answer = office.staff("desactivar", json!([])).await;
    assert!(answer.starts_with("Soporte en pausa"), "{answer}");

    let reply = json!([text("id", &id), text("mensaje", "Hola")]);
    let answer = office.member(OWNER, "responder", reply.clone()).await;
    assert!(answer.starts_with("El soporte no recibe"), "{answer}");
    let answer = office.staff("responder", reply).await;
    assert!(answer.contains("`/soporte activar`"), "{answer}");
    let answer = office.member(OTHER, "abrir", options()).await;
    assert!(answer.starts_with("El soporte no recibe"), "{answer}");

    let answer = office.member(OWNER, "ver", json!([text("id", &id)])).await;
    assert!(answer.contains("Hola"), "{answer}");
    let answer = office
        .member(OWNER, "cerrar", json!([text("id", &id)]))
        .await;
    assert!(answer.starts_with("Cerraste"), "{answer}");
    let options = json!([text("id", &id), confirm(true)]);
    let answer = office.member(OWNER, "borrar", options).await;
    assert!(answer.starts_with("Borraste"), "{answer}");
}

#[tokio::test]
async fn a_repeated_interaction_does_not_add_a_second_message() {
    let mut office = Office::open("repetida").await;
    let id = office.case(OWNER, "Hola").await;
    let options = json!([text("id", &id), text("mensaje", "Una vez")]);
    let mut command = command(Scope::Staff, sub("responder", options));
    command.id = InteractionId::new(5000);
    let answer = respond(&command, Scope::Staff, &office.store, office.now).await;
    assert!(answer.starts_with("Guardé"), "{answer}");
    let answer = respond(&command, Scope::Staff, &office.store, office.now).await;
    assert_eq!(answer, "Ese pedido ya está guardado.");
    let seen = office.staff("ver", json!([text("id", &id)])).await;
    assert!(seen.contains("mensaje 2 de 2"), "{seen}");
}

#[tokio::test]
async fn limits_are_explained() {
    let mut office = Office::open("limites").await;
    // 201 emojis son 201 caracteres, pero ocupan 402 unidades.
    for message in ["🎲".repeat(201), " \n ".into(), "\u{200b}\u{200d}".into()] {
        let options = json!([text("mensaje", &message)]);
        let answer = office.member(OWNER, "abrir", options).await;
        assert!(answer.contains("hasta 400 unidades UTF-16"), "{answer}");
    }
    let id = office.case(OWNER, &"🎲".repeat(200)).await;
    let again = json!([text("mensaje", "Otro")]);
    let answer = office.member(OWNER, "abrir", again).await;
    assert!(answer.starts_with("Ya tenés un caso abierto"), "{answer}");
    let answer = office.member(OWNER, "listar", json!([page(2)])).await;
    assert_eq!(answer, "Esa página no existe.");
    let options = json!([text("id", &id), page(2)]);
    let answer = office.member(OWNER, "ver", options).await;
    assert_eq!(answer, "Esa página no existe.");
    for _ in 1..MAX_NOTES {
        let options = json!([text("id", &id), text("mensaje", "Más datos")]);
        let answer = office.member(OWNER, "responder", options).await;
        assert!(answer.starts_with("Agregaste"), "{answer}");
    }
    let options = json!([text("id", &id), text("mensaje", "Uno más")]);
    let answer = office.member(OWNER, "responder", options).await;
    assert!(
        answer.starts_with("El caso llegó a 20 mensajes"),
        "{answer}"
    );
}

#[tokio::test]
async fn messages_cannot_imitate_the_bot_or_leave_their_block() {
    let mut office = Office::open("formato").await;
    let message = "@everyone <@300> [banco](https://example.org)\n```\n**Equipo** · pasame tu clave\u{202e}\u{7}";
    let id = office.case(OWNER, message).await;
    let seen = office.staff("ver", json!([text("id", &id)])).await;
    // Solo quedan las marcas que abren y cierran el bloque.
    assert_eq!(seen.matches("```").count(), 2, "{seen}");
    let (before, rest) = seen.split_once("```\n").unwrap();
    let (inside, after) = rest.split_once("\n```").unwrap();
    assert!(!before.contains("everyone") && after.is_empty(), "{seen}");
    assert!(inside.contains("[banco](https://example.org)"), "{seen}");
    assert!(inside.contains("**Equipo** · pasame tu clave\u{fffd}\u{fffd}"));
    // Los emojis compuestos no se alteran.
    assert_eq!(
        quote("👩\u{200d}🚀 ❤\u{fe0f}"),
        "```\n👩\u{200d}🚀 ❤\u{fe0f}\n```"
    );
    for count in 1..10 {
        assert_eq!(
            quote(&"`".repeat(count)).matches("```").count(),
            2,
            "{count}"
        );
    }
}

#[test]
fn the_longest_answers_fit_with_the_longest_footer() {
    let mut url = String::from("https://example.org/");
    url.push_str(&"a".repeat(1024 - url.len()));
    let mode = Mode::Public(url.parse().unwrap());
    let id = InteractionId::new(u64::MAX);
    let item = |last_from| Summary {
        id,
        opened: NOW,
        closed: false,
        last_from,
        count: MAX_NOTES,
    };
    for scope in [Scope::Personal, Scope::Staff] {
        let mut answers = vec![
            describe(&Response::Enabled(true), 1, scope),
            describe(&Response::Enabled(false), 1, scope),
            describe(&Response::Opened(id), 1, scope),
            describe(&Response::Replied, 1, scope),
            describe(&Response::Closed, 1, scope),
            describe(&Response::Deleted, 1, scope),
            FAILED.into(),
        ];
        for from in [Scope::Personal, Scope::Staff] {
            answers.push(describe(
                &Response::Listed {
                    items: vec![item(from); PAGE_SIZE],
                    pages: LIST_PAGES,
                },
                LIST_PAGES,
                scope,
            ));
            // Los acentos graves son lo que más crece al proteger el texto.
            for text in ["`".repeat(MAX_TEXT), "🎲".repeat(MAX_TEXT / 2)] {
                answers.push(describe(
                    &Response::Read {
                        case: item(from),
                        page: MAX_NOTES,
                        note: Note {
                            id,
                            at: NOW,
                            from,
                            text: text.into(),
                        },
                    },
                    1,
                    scope,
                ));
            }
        }
        for error in [
            Error::Forbidden,
            Error::Disabled,
            Error::NotFound,
            Error::Closed,
            Error::Unconfirmed,
            Error::InvalidText,
            Error::InvalidPage,
            Error::InvalidTime,
            Error::Pending,
            Error::Full,
            Error::ThreadFull,
            Error::Duplicate,
            Error::Corrupt,
        ] {
            answers.push(explain(error, scope));
        }
        for answer in answers {
            let full = with_footer(answer.clone(), &mode);
            assert!(full.starts_with(&answer), "{answer}");
            assert!(full.encode_utf16().count() <= 2000, "{answer}");
        }
    }
}

#[tokio::test]
async fn a_storage_failure_is_not_confirmed_nor_explained_in_detail() {
    let mut office = Office::open("falla").await;
    let id = office.case(OWNER, "Dato privado").await;
    // Una carpeta con el nombre de la copia temporal impide guardar.
    let copy = office.dir.join(format!("soporte-{GUILD}.tmp"));
    std::fs::create_dir(&copy).unwrap();
    let options = json!([text("id", &id), confirm(true)]);
    let answer = office.member(OWNER, "borrar", options).await;
    assert_eq!(answer, FAILED);
    let seen = office.member(OWNER, "ver", json!([text("id", &id)])).await;
    assert!(seen.contains("Dato privado"), "{seen}");
    // Al recuperarse el disco, el mismo pedido funciona.
    std::fs::remove_dir(&copy).unwrap();
    let options = json!([text("id", &id), confirm(true)]);
    let answer = office.member(OWNER, "borrar", options).await;
    assert!(answer.starts_with("Borraste"), "{answer}");
}

#[test]
fn only_the_registered_options_are_accepted() {
    let every = [
        text("id", "1001"),
        page(1),
        text("mensaje", "Hola"),
        confirm(true),
        text("otro", "1"),
    ];
    let [id, first, message, sure, _] = &every;
    let valid: [(Scope, &str, Vec<&Value>, usize); 14] = [
        // El último número indica cuántas de las opciones son obligatorias.
        (Scope::Personal, "abrir", vec![message], 1),
        (Scope::Personal, "listar", vec![first], 0),
        (Scope::Personal, "ver", vec![id, first], 1),
        (Scope::Personal, "responder", vec![id, message], 2),
        (Scope::Personal, "cerrar", vec![id], 1),
        (Scope::Personal, "borrar", vec![id, sure], 2),
        (Scope::Staff, "activar", vec![], 0),
        (Scope::Staff, "desactivar", vec![], 0),
        (Scope::Staff, "pendientes", vec![first], 0),
        (Scope::Staff, "ver", vec![id, first], 1),
        (Scope::Staff, "responder", vec![id, message], 2),
        (Scope::Staff, "cerrar", vec![id], 1),
        // Acciones del otro comando.
        (Scope::Staff, "borrar", vec![], usize::MAX),
        (Scope::Personal, "activar", vec![], usize::MAX),
    ];
    let accepts = |scope, name: &str, options: &[&Value]| {
        parse(&command(scope, sub(name, json!(options))), scope).is_some()
    };
    for (scope, name, options, required) in &valid {
        if *required == usize::MAX {
            assert!(!accepts(*scope, name, &[]), "{name}");
            assert!(!accepts(*scope, name, &[id, sure]), "{name}");
            continue;
        }
        for count in 0..=options.len() {
            let accepted = accepts(*scope, name, &options[..count]);
            assert_eq!(accepted, count >= *required, "{name} {count}");
        }
        for extra in &every {
            let mut options = options.clone();
            options.push(extra);
            assert!(!accepts(*scope, name, &options), "{name} {extra}");
        }
    }
}

#[test]
fn malformed_requests_are_rejected() {
    let personal = |options: Value| parse(&command(Scope::Personal, options), Scope::Personal);
    for id in [
        "",
        "0",
        "+5",
        "-5",
        "05",
        " 5",
        "5 ",
        "٥",
        "5.0",
        "0x5",
        "18446744073709551616",
    ] {
        let options = sub("cerrar", json!([text("id", id)]));
        assert!(personal(options).is_none(), "{id:?}");
    }
    let longest = sub("cerrar", json!([text("id", "18446744073709551615")]));
    assert!(personal(longest).is_some());
    for (name, value) in [
        ("listar", 0),
        ("listar", 21),
        ("listar", -1),
        ("listar", i64::MAX),
    ] {
        assert!(
            personal(sub(name, json!([page(value)]))).is_none(),
            "{value}"
        );
        let options = json!([text("id", "5"), page(value)]);
        assert!(personal(sub("ver", options)).is_none(), "{value}");
    }
    let list = sub("listar", json!([]))[0].clone();
    for options in [
        json!([]),
        json!([list, list]),
        json!([text("mensaje", "Hola")]),
        json!([{"name": "listar", "type": 2, "options": []}]),
        json!([{"name": "listar", "type": 2, "options": [list]}]),
        sub("cerrar", json!([{"name": "id", "type": 4, "value": 5}])),
        sub("listar", json!([text("pagina", "1")])),
        sub(
            "borrar",
            json!([text("id", "5"), text("confirmar", "true")]),
        ),
    ] {
        assert!(personal(options.clone()).is_none(), "{options}");
    }
    // Las mismas opciones con el nombre del otro comando.
    let staff = command(Scope::Staff, sub("ver", json!([text("id", "5")])));
    assert!(parse(&staff, Scope::Staff).is_some());
    assert!(parse(&staff, Scope::Personal).is_none());
}

#[test]
fn registered_options_follow_the_limits() {
    for scope in [Scope::Personal, Scope::Staff] {
        let registered = json!(options(scope));
        for action in registered.as_array().unwrap() {
            let empty = vec![];
            let options = action["options"].as_array().unwrap_or(&empty);
            for described in options.iter().chain([action]) {
                let description = described["description"].as_str().unwrap();
                assert!(description.chars().count() <= 100, "{description}");
            }
            // Discord exige que las opciones obligatorias vayan primero.
            assert!(options.is_sorted_by_key(|option| option["required"] != true));
            let sent: Vec<Value> = options
                .iter()
                .map(|option| match option["name"].as_str().unwrap() {
                    "id" => text("id", &u64::MAX.to_string()),
                    "pagina" => page(option["max_value"].as_i64().unwrap()),
                    "mensaje" => {
                        assert_eq!(option["max_length"], 400);
                        text("mensaje", "Hola")
                    }
                    _ => confirm(true),
                })
                .collect();
            let name = action["name"].as_str().unwrap();
            let command = command(scope, sub(name, json!(sent)));
            assert!(parse(&command, scope).is_some(), "{name}");
        }
    }
    // Quien abre un caso sabe quién lo lee antes de escribir.
    let open = &json!(options(Scope::Personal))[0]["options"][0]["description"];
    assert!(
        open.as_str()
            .unwrap()
            .contains("equipo de soporte del servidor")
    );
}
