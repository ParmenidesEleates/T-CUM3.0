// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::{
    channels::tests::NOW as CONTAINED,
    fake::TestDir,
    member_roles::tests::{HOUR, MODERATE, World, button, flag, number, role_option, text},
    translate::tests::GUILD,
};
use bot_application::{
    containment::{Order, Value},
    loans::Stage,
};
use serde_json::json;

const COMMAND: &str = "verificacion";

/// Un equipo de moderación sin contenciones abiertas.
fn calm(dir: &TestDir) -> ContainmentStore {
    ContainmentStore::open(dir, GUILD, [7; 32]).unwrap()
}

async fn ready(label: &str, mode: &str) -> World {
    let mut world = World::new(label).await;
    let options = json!([
        text("texto", "No molestar.\\nSin spam."),
        role_option("rol", 10),
        text("modo", mode)
    ]);
    let answer = world.send(COMMAND, "reglas", options).await;
    assert!(answer.contains("queda apagada"), "{answer}");
    let answer = world.send(COMMAND, "panel", json!([])).await;
    assert!(answer.contains("activé la verificación"), "{answer}");
    world
}

async fn press(world: &World, store: Option<&ContainmentStore>, user: u64, version: u32) -> String {
    let button = button(user, &accept_id(version), None, 500);
    let place = world.place();
    let answer = accept(&place, store, UserId::new(user), Some((&button, version)));
    Box::pin(answer)
        .await
        .unwrap_or_else(crate::gateway::explain)
}

#[tokio::test]
async fn it_starts_off_and_accepting_the_current_rules_gives_the_role() {
    let empty = World::new("apagada").await;
    assert_eq!(press(&empty, None, 300, 1).await, OFF);
    assert!(!empty.dir.join("ingreso-42.bin").exists());

    let mut world = ready("directa", "directo").await;
    let store = calm(&world.dir);
    let shown = world.model().messages[&500].clone();
    assert_eq!(shown["content"], "No molestar.\nSin spam.");
    assert_eq!(press(&world, Some(&store), 300, 2).await, OLD_PANEL);
    let answer = press(&world, Some(&store), 300, 1).await;
    assert!(answer.contains("Te di el rol <@&10>"), "{answer}");
    assert_eq!(world.held(300), [10]);
    let answer = press(&world, Some(&store), 300, 1).await;
    assert!(answer.contains("Ya estás dentro"), "{answer}");
    // De quien ya entró no queda nada guardado.
    let left = world.store.read(|book| {
        book.admissions.waiting(300).is_none() && book.admissions.delivering(300).is_none()
    });
    assert!(left.await);

    // Cambiar el texto la apaga, y el panel viejo no sirve para el nuevo.
    let edit = json!([text("texto", "Otras reglas")]);
    world.send(COMMAND, "reglas", edit).await;
    assert_eq!(press(&world, Some(&store), 301, 1).await, OFF);
    world.send(COMMAND, "panel", json!([])).await;
    assert_eq!(press(&world, Some(&store), 301, 1).await, OLD_PANEL);
    world
        .send(COMMAND, "panel", json!([flag("apagar", true)]))
        .await;
    assert_eq!(press(&world, Some(&store), 301, 2).await, OFF);
}

#[tokio::test]
async fn discords_own_screening_is_never_skipped() {
    let mut world = ready("pendiente", "directo").await;
    let store = calm(&world.dir);
    world.model().people.get_mut(&300).unwrap().pending = true;
    assert_eq!(press(&world, Some(&store), 300, 1).await, SCREENING);
    assert!(
        world
            .store
            .read(|b| b.admissions.waiting(300).is_none())
            .await
    );
    assert_eq!(world.held(300), [0; 0]);
    // Tampoco al aprobar un pedido.
    world.model().people.get_mut(&300).unwrap().pending = false;
    press(&world, None, 300, 1).await;
    world.model().people.get_mut(&300).unwrap().pending = true;
    let answer = world
        .send(COMMAND, "aprobar", json!([number("pedido", 1)]))
        .await;
    assert!(answer.contains("sigue en espera"), "{answer}");
    assert_eq!(world.held(300), [0; 0]);
}

#[tokio::test]
async fn an_open_containment_sends_everyone_to_the_team_and_its_end_approves_nobody() {
    let world = ready("contenida", "directo").await;
    let store = calm(&world.dir);
    let order = Order {
        event: 1,
        channel: 200,
        author: 104,
        at: CONTAINED,
        due: Some(CONTAINED + 3600),
        before: Value::Slow(0),
        after: Value::Slow(30),
        grouped: true,
    };
    let task = store.change(|book| book.ledger.reserve(order)).await;
    let task = task.unwrap().ok().unwrap();
    let answer = press(&world, Some(&store), 300, 1).await;
    assert!(answer.contains("revisar tu pedido `1`"), "{answer}");
    assert_eq!(world.held(300), [0; 0]);
    use bot_application::containment::{End, Stage as Step};
    let end = store.change(|book| {
        let end = Step::Closed(End::Rejected);
        book.ledger.advance(task, end, None, CONTAINED)
    });
    assert!(end.await.unwrap());
    world.tick().await;
    let answer = press(&world, Some(&store), 300, 1).await;
    assert!(answer.contains("ya espera al equipo"), "{answer}");
    assert_eq!(world.held(300), [0; 0]);
    // Quien llega después ya no espera. Sin poder saberlo, sí.
    press(&world, Some(&store), 301, 1).await;
    assert_eq!(world.held(301), [10]);
    press(&world, None, 302, 1).await;
    assert_eq!(world.held(302), [0; 0]);
}

#[tokio::test]
async fn the_team_decides_and_nobody_decides_about_themselves() {
    let mut world = ready("equipo", "revision").await;
    for user in [300, 301, 104] {
        press(&world, None, user, 1).await;
    }
    let queue = world.send(COMMAND, "revisar", json!([])).await;
    assert!(queue.contains("Pedidos en espera: 3"), "{queue}");
    let case = |id| json!([number("pedido", id)]);
    let answer = world.send(COMMAND, "aprobar", case(1)).await;
    assert!(answer.contains("Aprobé"), "{answer}");
    assert_eq!(world.held(300), [10]);
    world.discord.changes();
    let answer = world.send(COMMAND, "rechazar", case(2)).await;
    assert!(answer.contains("10 minutos"), "{answer}");
    assert!(world.discord.changes().is_empty());
    for action in ["aprobar", "rechazar"] {
        let answer = world.send(COMMAND, action, case(3)).await;
        assert!(answer.contains("tu propio pedido"), "{answer}");
        assert_eq!(world.send(COMMAND, action, case(1)).await, UNKNOWN);
    }
    let answer = press(&world, None, 301, 1).await;
    assert!(answer.contains("volver a intentarlo"), "{answer}");
    world.now += 11 * 60;
    let answer = press(&world, None, 301, 1).await;
    assert!(answer.contains("pedido `4`"), "{answer}");
    // Perdió el permiso después de abrir el comando.
    world.model().grant(20, 0);
    assert_eq!(world.send(COMMAND, "aprobar", case(4)).await, NOT_STAFF);
}

#[tokio::test]
async fn an_approval_that_fails_or_is_uncertain_keeps_the_request() {
    let mut world = ready("aprobacion", "revision").await;
    press(&world, None, 300, 1).await;
    let case = || json!([number("pedido", 1)]);
    world.model().grant(10, MODERATE);
    let answer = world.send(COMMAND, "aprobar", case()).await;
    assert!(
        answer.contains("moderación") && answer.contains("sigue en espera"),
        "{answer}"
    );
    world.model().grant(10, 0);
    world.force("PUT", 500, true);
    let answer = world.send(COMMAND, "aprobar", case()).await;
    assert!(answer.contains("no confirmó"), "{answer}");
    world.calm();
    world.reopen();
    world.discord.changes();
    let answer = world.send(COMMAND, "aprobar", case()).await;
    assert!(answer.contains("ya tenía"), "{answer}");
    assert!(world.discord.changes().is_empty());
}

#[tokio::test]
async fn leaving_or_coming_back_drops_the_old_request() {
    let mut world = ready("salidas", "revision").await;
    for user in [300, 301] {
        press(&world, None, user, 1).await;
    }
    world.now += HOUR;
    world.model().people.remove(&300);
    world.model().people.get_mut(&301).unwrap().joined = world.now - 600;
    let answer = world
        .send(COMMAND, "aprobar", json!([number("pedido", 1)]))
        .await;
    assert!(answer.contains("ya no está"), "{answer}");
    let answer = world
        .send(COMMAND, "aprobar", json!([number("pedido", 2)]))
        .await;
    assert_eq!(answer, UNKNOWN);
    assert_eq!(world.held(301), [0; 0]);
}

#[tokio::test]
async fn nothing_is_accepted_with_a_full_disk() {
    let mut world = ready("disco", "directo").await;
    let store = calm(&world.dir);
    press(&world, None, 301, 1).await;
    world.discord.changes();
    let blocker = world.block_disk();
    let case = || json!([number("pedido", 1)]);
    for answer in [
        press(&world, Some(&store), 300, 1).await,
        world.send(COMMAND, "aprobar", case()).await,
        world.send(COMMAND, "rechazar", case()).await,
        world
            .send(COMMAND, "reglas", json!([text("texto", "x")]))
            .await,
    ] {
        assert!(answer.contains("No pude guardar"), "{answer}");
    }
    assert!(world.discord.changes().is_empty());
    // Un panel que no quedó guardado no sigue publicado.
    let before = world.model().messages.len();
    let answer = world.send(COMMAND, "panel", json!([])).await;
    assert!(answer.contains("No pude guardar"), "{answer}");
    assert_eq!(world.model().messages.len(), before);
    std::fs::remove_dir(blocker).unwrap();
}

#[tokio::test]
async fn each_person_sees_only_their_own_situation() {
    let mut world = ready("estado", "revision").await;
    press(&world, None, 300, 1).await;
    world.lend(300, 11).await;
    assert_eq!(world.stage(1).await, Stage::Active);
    let own = world.send_as(300, COMMAND, "estado", json!([])).await;
    assert!(
        own.contains("Tu pedido `1`") && own.contains("<@&11>"),
        "{own}"
    );
    let other = world.send_as(301, COMMAND, "estado", json!([])).await;
    assert!(other.contains("Todavía no aceptaste"), "{other}");
    assert!(
        !other.contains("300") && !other.contains("<@&11>"),
        "{other}"
    );
    // `aceptar` equivale al botón.
    let answer = world.send_as(301, COMMAND, "aceptar", json!([])).await;
    assert!(answer.contains("pedido `2`"), "{answer}");
}
