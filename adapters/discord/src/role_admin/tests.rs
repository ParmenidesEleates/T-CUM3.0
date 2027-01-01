// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::member_roles::{
    self,
    tests::{
        HOUR, MODERATE, World, button, flag, number, person, role_option, some_roles, text,
        user_option,
    },
};
use serde_json::{Value as Json, json};

fn batch(action: &str, role: u64, having: u64, confirm: bool) -> Json {
    json!([
        text("accion", action),
        role_option("rol", role),
        role_option("tienen", having),
        flag("confirmar", confirm)
    ])
}

#[tokio::test]
async fn only_roles_the_person_and_the_bot_can_manage_are_published() {
    let mut world = World::new("publicar").await;
    world.model().grant(11, MODERATE);
    world.model().raise(12, 5);
    for (role, reason) in [
        (11, "moderación"),
        (12, "debajo del tuyo"),
        (42, "no permite"),
    ] {
        let options = json!([text("texto", "x"), role_option("rol1", role)]);
        let answer = world.send("roles", "panel", options).await;
        assert!(answer.contains(reason), "{answer}");
    }
    // El permiso se vuelve a comprobar: el del comando pudo quedar viejo.
    world.model().grant(20, 0);
    let options = json!([text("texto", "x"), role_option("rol1", 10)]);
    let answer = world.send("roles", "panel", options).await;
    assert_eq!(answer, NOT_ALLOWED);
    assert!(world.discord.changes().is_empty());
    assert!(!world.dir.join("ingreso-42.bin").exists());
}

#[tokio::test]
async fn an_edited_panel_ignores_its_old_buttons() {
    let mut world = World::new("editar").await;
    let panel = world.panel("panel", &[10, 11]).await;
    let old = button(300, "rp:1:1:10", None, 500);
    let edit = json!([number("panel", 1), role_option("rol1", 12)]);
    let answer = world.send("roles", "editar", edit.clone()).await;
    assert!(answer.contains("Actualicé"), "{answer}");
    let shown = world.model().messages[&500].clone();
    assert_eq!(shown["content"], "Elegí");
    assert_eq!(
        shown["components"][0]["components"][0]["custom_id"],
        "rp:1:2:12"
    );
    assert!(world.click(&old).await.contains("cambió"));
    assert_eq!(world.held(300), [0; 0]);
    // La misma pulsación copiada en otro mensaje tampoco vale.
    let copied = button(300, "rp:1:2:12", None, 999);
    assert!(world.click(&copied).await.contains("cambió"));
    assert!(world.press(300, panel, 12).await.contains("Te di"));

    // Si Discord lo rechaza, siguen valiendo los botones que se ven.
    world.force("PATCH", 403, false);
    let edit = json!([number("panel", 1), role_option("rol1", 13)]);
    let answer = world.send("roles", "editar", edit.clone()).await;
    assert!(answer.contains("sigue como estaba"), "{answer}");
    world.calm();
    let shown = button(301, "rp:1:2:12", None, 500);
    assert!(world.click(&shown).await.contains("Te di"));
    // Sin respuesta se puede repetir.
    world.force("PATCH", 500, false);
    let answer = world.send("roles", "editar", edit.clone()).await;
    assert!(answer.contains("no confirmó"), "{answer}");
    world.calm();
    world.send("roles", "editar", edit).await;
    assert!(world.press(300, panel, 13).await.contains("Te di"));
}

#[tokio::test]
async fn an_unconfirmed_panel_is_adopted_and_a_removed_one_stops_working() {
    let mut world = World::new("sin-confirmar").await;
    world.force("POST", 500, true);
    let options = json!([text("texto", "x"), role_option("rol1", 10)]);
    let answer = world.send("roles", "panel", options.clone()).await;
    assert!(answer.contains("no confirmó"), "{answer}");
    world.calm();
    assert!(world.press(300, 1, 10).await.contains("Te di"));
    let message = world.store.read(|b| b.catalog.panel(1).unwrap().message);
    assert_eq!(message.await, Some(500));
    let old = button(301, "rp:1:1:10", None, 500);
    let answer = world
        .send("roles", "eliminar", json!([number("panel", 1)]))
        .await;
    assert!(answer.contains("Borré el panel"), "{answer}");
    assert!(world.model().messages.is_empty());
    assert!(world.click(&old).await.contains("cambió"));
    // Un rechazo no deja un panel guardado.
    world.force("POST", 403, false);
    world.send("roles", "panel", options).await;
    let answer = world.send("roles", "eliminar", json!([])).await;
    assert!(answer.contains("No hay paneles"), "{answer}");
}

#[tokio::test]
async fn contradictory_rules_are_explained_and_lists_need_no_discord() {
    let mut world = World::new("reglas").await;
    let needs = |role, other| json!([role_option("rol", role), role_option("pide", other)]);
    world.send("roles", "requisitos", needs(10, 11)).await;
    let answer = world.send("roles", "requisitos", needs(11, 10)).await;
    assert!(answer.contains("haría falta tenerlo antes"), "{answer}");
    let group = || json!(some_roles(&[10, 11]));
    let answer = world.send("roles", "exclusivos", group()).await;
    assert!(answer.contains("incompatible"), "{answer}");
    world
        .send("roles", "requisitos", json!([role_option("rol", 10)]))
        .await;
    let answer = world.send("roles", "exclusivos", group()).await;
    assert!(answer.contains("Listo"), "{answer}");
    world.force("GET", 500, false);
    let answer = world.send("roles", "exclusivos", json!([])).await;
    assert!(answer.contains("<@&10> · <@&11>"), "{answer}");
    let answer = world.send("roles", "requisitos", json!([])).await;
    assert!(answer.contains("Ningún rol"), "{answer}");
}

#[tokio::test]
async fn a_temporary_role_is_only_for_who_did_not_have_it() {
    let mut world = World::new("temporal").await;
    world.model().people.get_mut(&300).unwrap().roles.push(10);
    let answer = world.lend(300, 10).await;
    assert!(answer.contains("ya tiene"), "{answer}");
    world
        .send("roles", "exclusivos", json!(some_roles(&[10, 11])))
        .await;
    let answer = world.lend(300, 11).await;
    assert!(answer.contains("incompatible"), "{answer}");
    world.model().people.get_mut(&301).unwrap().pending = true;
    let answer = world.lend(301, 12).await;
    assert!(answer.contains("no aceptó las reglas"), "{answer}");
    world.force("PUT", 403, false);
    let answer = world.lend(302, 12).await;
    assert!(answer.contains("no me dejó"), "{answer}");
    world.calm();
    assert!(world.store.read(|book| book.loans.open().is_empty()).await);
    assert_eq!(world.held(300), [10]);
}

#[tokio::test]
async fn renewing_and_ending_early_use_the_saved_task() {
    let mut world = World::new("renovar").await;
    world.lend(300, 10).await;
    let renew = json!([number("tarea", 1), number("tiempo", 60)]);
    let answer = world.send("roles", "renovar", renew.clone()).await;
    assert!(answer.contains("conserva <@&10>"), "{answer}");
    world.now += HOUR + 60;
    world.tick().await;
    assert_eq!(world.held(300), [10]);
    let answer = world.send("roles", "vencer", json!([])).await;
    assert!(answer.contains("Roles temporales: 1"), "{answer}");
    let end = || json!([number("tarea", 1)]);
    // Sin respuesta, no espera el plazo original.
    world.force("DELETE", 500, false);
    let answer = world.send("roles", "vencer", end()).await;
    assert!(answer.contains("no respondió"), "{answer}");
    world.calm();
    world.reopen();
    world.tick().await;
    assert_eq!(world.held(300), [0; 0]);
    let answer = world.send("roles", "renovar", renew).await;
    assert_eq!(answer, UNKNOWN_TASK);

    world.lend(301, 10).await;
    let keep = json!([number("tarea", 2), flag("conservar", true)]);
    let answer = world.send("roles", "vencer", keep).await;
    assert!(answer.contains("sin vencimiento"), "{answer}");
    world.now += 5 * HOUR;
    world.tick().await;
    assert_eq!(world.held(301), [10]);
}

#[tokio::test]
async fn a_batch_changes_exactly_what_was_shown() {
    let mut world = World::new("lote").await;
    for id in [300, 301, 302] {
        world.model().people.insert(id, person(&[13]));
    }
    let mut bot = person(&[13]);
    bot.bot = true;
    world.model().people.insert(303, bot);
    world.discord.changes();
    let answer = world
        .send("roles", "lote", batch("dar", 10, 13, true))
        .await;
    assert_eq!(answer, EXPIRED);
    let answer = world
        .send("roles", "lote", batch("dar", 10, 13, false))
        .await;
    assert!(answer.contains("a 3 personas"), "{answer}");
    assert!(world.discord.changes().is_empty());
    // Alguien se suma después, y otra persona deja de cumplir.
    world.model().people.insert(304, person(&[13]));
    world.model().people.get_mut(&302).unwrap().roles.clear();
    // Otra orden no usa esta vista previa.
    let answer = world
        .send("roles", "lote", batch("dar", 11, 13, true))
        .await;
    assert_eq!(answer, EXPIRED);
    let answer = world
        .send("roles", "lote", batch("dar", 10, 13, true))
        .await;
    assert!(answer.contains("a 2 de 3 personas"), "{answer}");
    assert!(answer.contains("1: ya no cumplían"), "{answer}");
    assert_eq!(world.held(301), [10, 13]);
    assert_eq!(world.held(304), [13]);
    assert_eq!(world.held(302), [0; 0]);
    let answer = world
        .send("roles", "lote", batch("dar", 10, 13, true))
        .await;
    assert_eq!(answer, EXPIRED);
}

#[tokio::test]
async fn a_batch_has_a_limit_expires_and_reports_partial_failures() {
    let mut world = World::new("lote-parcial").await;
    for id in 1000..1120 {
        world.model().people.insert(id, person(&[13]));
    }
    let ask = || batch("dar", 10, 13, false);
    let answer = world.send("roles", "lote", ask()).await;
    assert!(
        answer.contains("a 100 personas") && answer.contains("Hay 120"),
        "{answer}"
    );
    let user = UserId::new(104);
    let old = Instant::now().checked_sub(PREVIEW).unwrap();
    world
        .store
        .previews
        .0
        .lock()
        .unwrap()
        .get_mut(&user)
        .unwrap()
        .seen = old;
    let apply = || batch("dar", 10, 13, true);
    assert_eq!(world.send("roles", "lote", apply()).await, EXPIRED);

    world.send("roles", "lote", ask()).await;
    world.force("PUT", 500, false);
    let answer = world.send("roles", "lote", apply()).await;
    assert!(answer.contains("a 0 de 100"), "{answer}");
    assert!(answer.contains("3: quedaron sin confirmar"), "{answer}");
    assert!(answer.contains("97: no llegué"), "{answer}");
    world.calm();
    world.model().lists_members = false;
    assert_eq!(world.send("roles", "lote", ask()).await, NO_INTENT);
}

#[tokio::test]
async fn a_batch_adds_up_different_failures() {
    let mut world = World::new("lote-mixto").await;
    for id in 1000..1010 {
        world.model().people.insert(id, person(&[13]));
    }
    world
        .send("roles", "lote", batch("dar", 10, 13, false))
        .await;
    world.model().forced = [(1000, 500), (1001, 403), (1002, 500)]
        .map(|(id, status)| (format!("PUT /guilds/42/members/{id}/"), status, false))
        .to_vec();
    let answer = world
        .send("roles", "lote", batch("dar", 10, 13, true))
        .await;
    assert!(answer.contains("a 0 de 10"), "{answer}");
    assert!(answer.contains("7: no llegué"), "{answer}");
}

#[tokio::test]
async fn a_batch_stops_if_the_role_becomes_powerful() {
    let mut world = World::new("lote-escalado").await;
    world.model().people.insert(300, person(&[13]));
    world
        .send("roles", "lote", batch("dar", 10, 13, false))
        .await;
    world.model().grant(10, MODERATE);
    world.discord.changes();
    let answer = world
        .send("roles", "lote", batch("dar", 10, 13, true))
        .await;
    assert!(answer.contains("Me detuve"), "{answer}");
    assert!(world.discord.changes().is_empty());
}

#[tokio::test]
async fn unexpected_options_never_reach_discord() {
    let world = World::new("invalido").await;
    for (action, options) in [
        ("panel", json!([text("texto", "x")])),
        (
            "panel",
            json!([text("texto", "  "), role_option("rol1", 10)]),
        ),
        (
            "maximo",
            json!([number("panel", 1), number("cantidad", 11)]),
        ),
        ("vencer", json!([flag("conservar", true)])),
        (
            "temporal",
            json!([
                user_option(300),
                role_option("rol", 10),
                number("tiempo", 7)
            ]),
        ),
        ("requisitos", json!([role_option("pide", 10)])),
        ("eliminar", json!([number("panel", -1)])),
    ] {
        let users = json!({"300": {"id": "300", "username": "x"}});
        let roles = json!({"10": crate::fake::role("10", 1, 0)});
        let order = json!([{"name": action, "type": 1, "options": options}]);
        let resolved = json!({"users": users, "roles": roles});
        let command = crate::fake::command("roles", order, resolved);
        let desk = Desk {
            http: &world.discord.http,
            command: &command,
            guild: crate::translate::tests::GUILD,
            store: &world.store,
            now: member_roles::tests::NOW,
        };
        assert_eq!(run(&desk).await.unwrap(), INVALID, "{action}");
    }
    assert!(world.discord.changes().is_empty());
}
