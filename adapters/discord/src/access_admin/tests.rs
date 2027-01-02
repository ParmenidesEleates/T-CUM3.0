// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::fake::{TestDir, command as invoke, role};
use serde_json::{Value, json};

const GUILD: GuildId = GuildId::new(42);
const NOW: i64 = 1_800_000_000;

fn ask(action: &str, options: Value) -> CommandInteraction {
    let user = |id: &str, bot: bool| json!({"id": id, "username": "x", "bot": bot});
    let resolved = json!({
        "roles": {"20": role("20", 1, 0), "42": role("42", 0, 0)},
        "users": {"104": user("104", false), "300": user("300", false), "301": user("301", true)},
        "channels": {"102": {"id": "102", "type": 0, "name": "c", "permissions": "1024"}}
    });
    let options = json!([{"name": action, "type": 1, "options": options}]);
    invoke("acceso", options, resolved)
}

fn what(key: &str) -> Value {
    json!({"name": "funcion", "type": 3, "value": key})
}

fn to_role(id: &str) -> Value {
    json!({"name": "rol", "type": 8, "value": id})
}

fn to_person(id: &str) -> Value {
    json!({"name": "persona", "type": 6, "value": id})
}

fn days(days: i64) -> Value {
    json!({"name": "dias", "type": 4, "value": days})
}

fn place() -> Value {
    json!({"name": "canal", "type": 7, "value": "102"})
}

fn open(dir: &TestDir) -> AccessStore {
    AccessStore::open(dir, GUILD, [7; 32]).unwrap()
}

async fn answer(store: &AccessStore, action: &str, options: Value) -> String {
    run(&ask(action, options), GUILD, Some(store), NOW).await
}

/// Funciones de quien escribe en el canal 102, con el rol 20 y esos permisos.
fn holds(store: &AccessStore, permissions: Permissions, now: i64) -> Granted {
    let mut command = ask("comprobar", json!([]));
    command.member.as_mut().unwrap().permissions = Some(permissions);
    granted(Some(store), &command, now)
}

const WRITER: Permissions = Permissions::SEND_MESSAGES.union(Permissions::SEND_POLLS);

#[tokio::test]
async fn a_role_gains_and_loses_a_function_at_once() {
    let dir = TestDir::new("asignar");
    let store = open(&dir);
    let text = answer(&store, "asignar", json!([what("encuestas"), to_role("20")])).await;
    assert!(
        text.contains("<@&20>") && text.contains("sin vencimiento"),
        "{text}"
    );
    // Discord puede ocultar el comando aunque el bot lo acepte.
    assert!(text.contains("Integraciones"), "{text}");
    assert!(holds(&store, WRITER, NOW).contains(Function::Polls));
    assert!(!holds(&store, WRITER, NOW).contains(Function::Support));
    // Una concesión no reemplaza el permiso para publicar ahí.
    let silent = holds(&store, Permissions::SEND_MESSAGES, NOW);
    assert_eq!(silent, Granted::NONE);
    let listed = answer(&store, "listar", json!([])).await;
    assert!(listed.contains("1 de 40") && listed.contains("<@&20>"));
    let text = answer(&store, "quitar", json!([what("encuestas"), to_role("20")])).await;
    assert!(text.starts_with("Listo."), "{text}");
    assert_eq!(holds(&store, WRITER, NOW), Granted::NONE);
    let again = answer(&store, "quitar", json!([what("encuestas"), to_role("20")])).await;
    assert!(again.starts_with("No había nada"), "{again}");
}

#[tokio::test]
async fn a_delegation_has_a_term_and_a_channel() {
    let dir = TestDir::new("delegar");
    let store = open(&dir);
    // Quien administra es 104, la misma persona del pedido.
    let own = answer(
        &store,
        "delegar",
        json!([what("soporte"), to_person("104"), days(1)]),
    )
    .await;
    assert!(own.starts_with("No podés delegarte"), "{own}");
    let bot = answer(
        &store,
        "delegar",
        json!([what("soporte"), to_person("301"), days(1)]),
    )
    .await;
    assert!(bot.contains("no para bots"), "{bot}");
    let options = json!([what("soporte"), to_person("300"), days(1), place()]);
    let text = answer(&store, "delegar", options).await;
    assert!(
        text.contains("<#102>") && text.contains("casos sin área"),
        "{text}"
    );
    let person = |channel: u64, now| {
        let mut command = ask("comprobar", json!([]));
        command.user.id = UserId::new(300);
        command.channel_id = ChannelId::new(channel);
        granted(Some(&store), &command, now).contains(Function::Support)
    };
    assert!(person(102, NOW) && !person(103, NOW));
    assert!(!person(102, NOW + 86_400));
    let text = answer(&store, "revocar", json!([to_person("300")])).await;
    assert!(text.contains("todas las funciones"), "{text}");
    assert!(!person(102, NOW));
}

#[tokio::test]
async fn invalid_requests_change_nothing() {
    let dir = TestDir::new("accesos-invalidos");
    let store = open(&dir);
    for (action, options) in [
        ("asignar", json!([what("banear"), to_role("20")])),
        ("asignar", json!([what("encuestas")])),
        ("asignar", json!([what("encuestas"), to_role("99")])),
        ("asignar", json!([what("encuestas"), to_role("42")])),
        ("asignar", json!([what("encuestas"), to_person("300")])),
        (
            "asignar",
            json!([what("encuestas"), to_role("20"), days(0)]),
        ),
        (
            "asignar",
            json!([what("encuestas"), to_role("20"), days(91)]),
        ),
        (
            "asignar",
            json!([what("encuestas"), what("sorteos"), to_role("20")]),
        ),
        ("delegar", json!([what("encuestas"), to_person("300")])),
        (
            "delegar",
            json!([what("encuestas"), to_person("300"), days(500)]),
        ),
        ("quitar", json!([to_role("20")])),
        ("revocar", json!([])),
        ("otra", json!([])),
        ("listar", json!([{"name": "pagina", "type": 4, "value": 0}])),
    ] {
        let text = answer(&store, action, options.clone()).await;
        assert!(!text.contains("**Acceso concedido**"), "{options} {text}");
        assert!(store.current().entries().is_empty(), "{options}");
    }
    let without = run(&ask("listar", json!([])), GUILD, None, NOW).await;
    assert_eq!(without, UNAVAILABLE);
}

#[tokio::test]
async fn a_long_list_is_split_into_pages_that_fit() {
    let dir = TestDir::new("accesos-lista");
    let store = open(&dir);
    for id in 0..MAX_GRANTS as u64 {
        let holder = Holder::Person(u64::MAX - id);
        let (actor, channel) = (UserId::new(1), Some(u64::MAX));
        let given = store.give(
            actor,
            holder,
            Function::Reminders,
            channel,
            Some(MAX_DAYS),
            NOW,
        );
        assert!(given.await.unwrap().is_ok());
    }
    for page in 1..=4 {
        let text = list(&store, page, NOW);
        assert_eq!(text.matches("\n- ").count(), PER_PAGE, "{text}");
        assert!(text.contains(&format!("Página {page} de 4")));
        assert!(text.encode_utf16().count() < 1500);
    }
    assert!(list(&store, 5, NOW).starts_with("Esa página no existe"));
}
