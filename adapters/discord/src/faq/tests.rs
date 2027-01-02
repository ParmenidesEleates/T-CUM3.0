// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::fake::{self, Discord, TestDir};
use crate::translate::tests::GUILD;
use serde_json::{Value, json};
use serenity::all::Permissions;

const NOW: i64 = 1_800_000_000;
const TEAM: u64 = 300;
const MEMBER: u64 = 301;

fn respond(_: &str, path: &str) -> (u16, Value) {
    let manage = Permissions::MANAGE_GUILD.bits();
    match path {
        "/guilds/42" => (
            200,
            fake::guild(&[fake::role("42", 0, 0), fake::role("10", 1, manage)]),
        ),
        "/guilds/42/members/300" => (200, fake::member("300", "10")),
        _ => (200, fake::member("301", "42")),
    }
}

async fn ask(
    (discord, store): (&Discord, &AttentionStore),
    person: u64,
    action: &str,
    options: Value,
) -> String {
    let options = json!([{"name": action, "type": 1, "options": options}]);
    let mut command = fake::command("faq", options, json!({}));
    command.user.id = person.into();
    let desk = Desk {
        departures: &Default::default(),
        http: &discord.http,
        command: &command,
        guild: GUILD,
        store,
        now: NOW,
    };
    desk.run().await
}

fn text(name: &str, value: &str) -> Value {
    json!({"name": name, "type": 3, "value": value})
}

fn number(name: &str, value: i64) -> Value {
    json!({"name": name, "type": 4, "value": value})
}

#[tokio::test]
async fn a_suggestion_waits_for_the_team_and_the_search_ignores_accents() {
    let dir = TestDir::new("faq");
    let store = AttentionStore::open(&dir, GUILD, [7; 32]).unwrap();
    let discord = Discord::start(respond).await;
    let desk = (&discord, &store);
    let suggest = json!([
        text("pregunta", "¿Cómo pido un rol?"),
        text("respuesta", "@everyone *mirá*\nel panel")
    ]);
    let answer = ask(desk, MEMBER, "sugerir", suggest).await;
    assert!(answer.contains("No se publica hasta"), "{answer}");
    let answer = ask(desk, MEMBER, "buscar", json!([text("texto", "rol")])).await;
    assert!(answer.starts_with("No encontré"), "{answer}");
    let approve = json!([number("sugerencia", 1)]);
    // El comando llegó con permiso, pero la persona no lo tiene.
    let answer = ask(desk, MEMBER, "crear", approve.clone()).await;
    assert!(answer.contains("Ya no tenés"), "{answer}");
    let answer = ask(desk, TEAM, "crear", json!([])).await;
    assert!(
        answer.contains("#1") && answer.contains("<@301>"),
        "{answer}"
    );
    let answer = ask(desk, TEAM, "crear", approve).await;
    assert!(answer.contains("número 2"), "{answer}");
    for query in ["COMO pido", "ROL", "panel"] {
        let answer = ask(desk, MEMBER, "buscar", json!([text("texto", query)])).await;
        assert!(
            answer.contains(r"#2 · ¿Cómo pido un rol\?"),
            "{query}: {answer}"
        );
        // Conserva los renglones, sin formato ni menciones. Ya no dice quién la sugirió.
        assert!(
            answer.contains(r"\@everyone \*mirá\*") && answer.contains("\nel panel"),
            "{answer}"
        );
        assert!(!answer.contains("301"), "{answer}");
    }
    let edit = json!([
        number("numero", 2),
        text("respuesta", "En el canal de roles")
    ]);
    assert!(ask(desk, TEAM, "editar", edit).await.starts_with("Cambié"));
    let answer = ask(desk, TEAM, "retirar", json!([number("numero", 2)])).await;
    assert!(answer.starts_with("Retiré"), "{answer}");
    assert!(
        ask(desk, MEMBER, "buscar", json!([]))
            .await
            .starts_with("No encontré")
    );
    assert!(
        ask(desk, TEAM, "retirar", json!([number("numero", 2)]))
            .await
            .starts_with("No hay")
    );
}

#[tokio::test]
async fn limits_channels_and_foreign_options_are_rejected() {
    let dir = TestDir::new("faq-limites");
    let store = AttentionStore::open(&dir, GUILD, [7; 32]).unwrap();
    let discord = Discord::start(respond).await;
    let desk = (&discord, &store);
    for index in 0..PER_PERSON {
        let question = json!([text("pregunta", &format!("Pregunta {index}"))]);
        assert!(
            ask(desk, MEMBER, "sugerir", question)
                .await
                .starts_with("Guardé")
        );
    }
    let answer = ask(desk, MEMBER, "sugerir", json!([text("pregunta", "Otra")])).await;
    assert!(answer.starts_with("Ya tenés 3"), "{answer}");
    let channel = json!([text("pregunta", "¿Dónde?"), text("respuesta", "En <#200>")]);
    assert_eq!(ask(desk, TEAM, "crear", channel).await, CHANNEL);
    // Sin respuesta propuesta, el equipo tiene que escribirla.
    let answer = ask(desk, TEAM, "crear", json!([number("sugerencia", 1)])).await;
    assert!(answer.starts_with("Escribí una respuesta"), "{answer}");
    for (action, options) in [
        ("crear", json!([number("numero", 1), text("pregunta", "a")])),
        ("crear", json!([text("pregunta", "a"), number("pagina", 1)])),
        ("editar", json!([text("pregunta", "a")])),
        ("buscar", json!([number("pagina", 0)])),
        ("otra", json!([])),
    ] {
        assert_eq!(ask(desk, TEAM, action, options).await, INVALID, "{action}");
    }
}
