// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::{
    channels::tests::{NOW, World, channel, flag, number, rule, text_channel},
    fake::{self, Discord, role},
    translate::tests::GUILD,
};
use serde_json::{Value, json};

async fn send(world: &World, action: &str, options: Value) -> String {
    let command = world.command("integridad", action, options);
    let text = run(&world.desk(&command)).await.unwrap();
    assert!(text.encode_utf16().count() <= 2000, "{text}");
    text
}

async fn start(world: &World) {
    let text = send(world, "vigilar", json!([flag("activo")])).await;
    assert!(text.contains("Vigilancia activa"), "{text}");
}

async fn check(world: &World) -> Result<(), String> {
    tick(&world.discord.http, GUILD, &world.store, world.now).await
}

async fn incident(world: &World, action: &str) -> String {
    send(
        world,
        "incidente",
        json!([{"name":"accion","type":3,"value":action}]),
    )
    .await
}

#[tokio::test]
async fn manual_comparison_uses_only_the_accepted_inventory() {
    let mut world = World::new("comparar").await;
    assert_eq!(send(&world, "comparar", json!([])).await, NOT_ACCEPTED);
    let accept = json!([flag("aceptar")]);
    assert!(
        send(&world, "inventario", accept.clone())
            .await
            .contains("Acepté")
    );
    world.grant("10", Permissions::BAN_MEMBERS.bits());
    world.model().channel(200)["permission_overwrites"] = json!([rule(10, 0, 1)]);
    let mut bot = role("60", 7, Permissions::ADMINISTRATOR.bits());
    bot["tags"] = json!({"bot_id":"900"});
    world.model().roles.push(bot);
    world.reopen();
    let text = send(&world, "inventario", json!([])).await;
    assert!(text.contains("Bots con rol propio: 1"), "{text}");
    assert!(text.contains("Administrador"));
    start(&world).await;
    let text = send(&world, "comparar", json!([])).await;
    for expected in [
        "Banear miembros",
        "Bot nuevo: 60",
        "Permisos cambiados en <#200>",
        WHO,
    ] {
        assert!(text.contains(expected), "{text}");
    }
    send(&world, "inventario", accept).await;
    assert!(
        send(&world, "comparar", json!([]))
            .await
            .contains("Sin diferencias")
    );
    assert!(world.discord.changes().is_empty());
}

#[tokio::test]
async fn restart_reports_severe_changes_once_and_logs_minor_ones_privately() {
    let mut world = World::new("reconexion").await;
    world.alerts_to(299).await;
    start(&world).await;
    world.grant("10", Permissions::SEND_MESSAGES.bits());
    check(&world).await.unwrap();
    assert!(world.discord.changes().is_empty());
    world.grant("10", Permissions::ADMINISTRATOR.bits());
    world.model().channels.push(text_channel(202, json!([])));
    world.model().channel(202)["name"] = json!("confidencial");
    world.reopen();
    check(&world).await.unwrap();
    let posts = world.discord.changes();
    assert_eq!(posts.len(), 1, "{posts:?}");
    let post = &posts[0];
    assert!(
        post.starts_with("POST /api/v10/channels/299/messages"),
        "{post}"
    );
    assert!(post.contains("Administrador") && post.contains(WHO));
    assert!(
        !post.contains("confidencial") && !post.contains("Canal nuevo") && !post.contains("<@")
    );
    world.reopen();
    check(&world).await.unwrap();
    assert!(world.discord.changes().is_empty());
    let text = send(&world, "cambios", json!([])).await;
    assert!(
        text.contains("Cambios anotados: 3") && text.contains("confidencial"),
        "{text}"
    );
}

#[tokio::test]
async fn mass_removals_are_reported_together_without_private_channel_names() {
    let world = World::new("bajas").await;
    world.alerts_to(299).await;
    start(&world).await;
    world.model().roles.remove(1);
    world
        .model()
        .channels
        .retain(|channel| channel["id"] == "299");
    check(&world).await.unwrap();
    let posts = world.discord.changes();
    assert_eq!(posts.len(), 1);
    assert_eq!(
        posts[0]
            .matches("Canal borrado u oculto para el bot")
            .count(),
        2
    );
    assert!(posts[0].contains("Rol borrado") && !posts[0].contains("canal-"));
}

#[tokio::test]
async fn webhooks_survive_permission_loss_without_inventing_deletions() {
    let mut world = World::new("webhooks").await;
    world.model().hooks = Some(vec![44]);
    world.alerts_to(299).await;
    start(&world).await;
    world.model().hooks = None;
    check(&world).await.unwrap();
    assert!(
        send(&world, "comparar", json!([]))
            .await
            .contains("No comparé los webhooks")
    );
    assert!(
        send(&world, "inventario", json!([]))
            .await
            .contains("sin datos")
    );
    world.reopen();
    world.model().hooks = Some(vec![45]);
    check(&world).await.unwrap();
    let text = send(&world, "cambios", json!([])).await;
    assert!(
        text.contains("Webhook nuevo")
            && text.contains("Webhook borrado")
            && text.contains("Cambios anotados: 2"),
        "{text}"
    );
    let posts = world.discord.changes();
    assert_eq!(posts.len(), 1);
    assert!(posts[0].contains("Webhook nuevo") && !posts[0].contains("Webhook borrado"));
    assert!(!posts[0].contains("secreto") && !text.contains("secreto"));
}

#[tokio::test]
async fn stopping_discards_the_cursor_preserving_history_and_reference() {
    let mut world = World::new("pausa").await;
    world.model().hooks = None;
    let text = send(&world, "vigilar", json!([flag("activo")])).await;
    assert!(text.contains("No veo los webhooks"));
    world.grant("10", 1);
    check(&world).await.unwrap();
    send(
        &world,
        "vigilar",
        json!([{"name":"activo","type":5,"value":false}]),
    )
    .await;
    world.reopen();
    world.force("GET /guilds", 403, false);
    check(&world).await.unwrap();
    let text = send(&world, "cambios", json!([])).await;
    assert!(text.contains("apagada") && text.contains("Cambios anotados: 1"));
    world.calm();
    world.model().hooks = Some(vec![50]);
    world.grant("10", Permissions::ADMINISTRATOR.bits());
    start(&world).await;
    check(&world).await.unwrap();
    assert!(
        send(&world, "cambios", json!([]))
            .await
            .contains("Cambios anotados: 1")
    );
    assert!(
        send(&world, "comparar", json!([]))
            .await
            .contains("Administrador")
    );
}

#[tokio::test]
async fn incomplete_and_foreign_snapshots_cannot_replace_known_data() {
    let world = World::new("incompleto").await;
    start(&world).await;
    let before = world.store.read(|book| book.record.clone()).await;
    world.model().channel(200)["guild_id"] = json!("43");
    assert!(check(&world).await.is_err());
    world.model().channel(200)["guild_id"] = json!("42");
    world.model().hooks = Some(vec![8, 8]);
    assert!(check(&world).await.is_err());
    world.model().hooks = Some(vec![]);
    world.model().roles.remove(0);
    assert!(check(&world).await.is_err());
    let text = send(&world, "inventario", json!([flag("aceptar")])).await;
    assert!(text.contains("No pude hacer"));
    for foreign in ["guild", "hook"] {
        let discord = Discord::start(move |_, path| match path {
            "/guilds/42" => {
                let mut guild = fake::guild(&[role("42", 0, 0)]);
                if foreign == "guild" {
                    guild["id"] = json!("43");
                }
                (200, guild)
            }
            "/guilds/42/channels" => (200, json!([])),
            "/guilds/42/webhooks" if foreign == "hook" => {
                (200, json!([{"id":"8","type":1,"guild_id":"43","name":"x"}]))
            }
            "/guilds/42/webhooks" => (200, json!([])),
            _ => panic!("{path}"),
        })
        .await;
        assert!(snapshot(&discord.http, GUILD, NOW).await.unwrap().is_none());
    }
    assert!(world.store.read(|book| book.record == before).await);
}

#[tokio::test]
async fn failed_reads_and_writes_neither_advance_the_cursor_nor_send_alerts() {
    let world = World::new("fallos").await;
    world.alerts_to(299).await;
    start(&world).await;
    world.grant("10", Permissions::MANAGE_GUILD.bits());
    for (path, code) in [
        ("GET /guilds/42/webhooks", 401),
        ("GET /guilds/42/channels", 403),
    ] {
        world.force(path, code, false);
        assert!(check(&world).await.is_err());
    }
    world.calm();
    let blocked = world.block();
    assert!(check(&world).await.is_err());
    assert!(world.store.read(|book| book.record.log().is_empty()).await);
    assert!(world.discord.changes().is_empty());
    std::fs::remove_dir(blocked).unwrap();
    check(&world).await.unwrap();
    assert_eq!(world.discord.changes().len(), 1);
    assert!(world.store.read(|book| book.record.log().len() == 1).await);
}

#[tokio::test]
async fn alerts_require_private_visible_writable_channels_and_recheck_privacy() {
    let world = World::new("equipo").await;
    let staff = json!([channel("canal", 299)]);
    let text = send(&world, "alertas", json!([channel("canal", 200)])).await;
    assert!(text.contains("cualquiera"), "{text}");
    world.model().channel(299)["permission_overwrites"] =
        json!([rule(42, 0, Permissions::VIEW_CHANNEL.bits())]);
    assert!(
        send(&world, "alertas", staff.clone())
            .await
            .contains("No podés ver")
    );
    let view = Permissions::VIEW_CHANNEL.bits();
    world.model().channel(299)["permission_overwrites"] = json!([
        rule(42, 0, view | Permissions::SEND_MESSAGES.bits()),
        rule(20, view, 0),
        rule(30, view, 0)
    ]);
    assert!(
        send(&world, "alertas", staff.clone())
            .await
            .contains("me hacen falta")
    );
    assert!(
        world
            .store
            .read(|book| book.integrity_alerts.is_none())
            .await
    );
    world.model().channel(299)["permission_overwrites"] =
        json!([rule(42, 0, view), rule(20, view, 0), rule(30, view, 0)]);
    assert!(send(&world, "alertas", staff).await.contains("<#299>"));
    start(&world).await;
    world.model().channel(299)["permission_overwrites"] = json!([]);
    world.grant("10", Permissions::ADMINISTRATOR.bits());
    check(&world).await.unwrap();
    assert!(world.discord.changes().is_empty());
    send(&world, "alertas", json!([])).await;
    assert!(
        world
            .store
            .read(|book| book.integrity_alerts.is_none())
            .await
    );
}

#[tokio::test]
async fn incidents_include_channel_tasks_but_ignore_only_the_bots_own_overwrite() {
    let mut world = World::new("incidente").await;
    start(&world).await;
    assert!(incident(&world, "ver").await.contains("Todavía"));
    assert!(
        incident(&world, "abrir")
            .await
            .contains("Incidente 1 abierto")
    );
    assert!(incident(&world, "abrir").await.contains("ya está abierto"));
    let text = world
        .send(
            "bloquear",
            json!([number("tiempo", 60), channel("canal", 200)]),
        )
        .await;
    assert!(text.contains("Cerré la escritura"), "{text}");
    world.now += 60;
    check(&world).await.unwrap();
    assert!(
        send(&world, "comparar", json!([]))
            .await
            .contains("Sin diferencias")
    );
    world.model().channel(200)["permission_overwrites"] = json!([rule(
        42,
        0,
        WRITING.bits() | Permissions::VIEW_CHANNEL.bits()
    )]);
    check(&world).await.unwrap();
    world.reopen();
    let report = incident(&world, "cerrar").await;
    for expected in [
        "Incidente 1 · cerrado",
        "Cambios anotados: 1",
        "Permisos cambiados en <#200>",
        "Canales restringidos: 1",
    ] {
        assert!(report.contains(expected), "{report}");
    }
    world.now += 60;
    world.grant("10", Permissions::KICK_MEMBERS.bits());
    check(&world).await.unwrap();
    assert_eq!(incident(&world, "ver").await, report);
    assert!(incident(&world, "cerrar").await.contains("No hay"));
}

#[tokio::test]
async fn every_long_change_is_reachable_once_with_room_for_the_source_link() {
    let world = World::new("paginas").await;
    for n in 100..127 {
        let mut extra = role(&n.to_string(), n, 0);
        extra["name"] = json!(format!("rol{n}{}", "🎂".repeat(60)));
        world.model().roles.push(extra);
    }
    world.alerts_to(299).await;
    start(&world).await;
    incident(&world, "abrir").await;
    for n in 100..127 {
        world.grant(&n.to_string(), delicate());
    }
    check(&world).await.unwrap();
    let posts = world.discord.changes();
    assert_eq!(posts.len(), 1);
    assert!(posts[0].encode_utf16().count() <= 2000);
    for action in ["inventario", "comparar"] {
        assert!(send(&world, action, json!([])).await.contains("más."));
    }
    assert!(
        incident(&world, "cerrar")
            .await
            .contains("Cambios anotados: 27")
    );
    let mut all = String::new();
    for page in 1..=28 {
        let text = send(&world, "cambios", json!([number("pagina", page)])).await;
        assert!(text.encode_utf16().count() <= 900, "{text}");
        if text.contains("no existe") {
            break;
        }
        assert!(text.contains(&format!("Página {page} de ")), "{text}");
        all.push_str(&text);
    }
    for n in 100..127 {
        assert_eq!(all.matches(&format!("rol{n}")).count(), 1);
    }
    assert!(
        send(&world, "cambios", json!([number("pagina", 0)]))
            .await
            .contains("no existe")
    );
}

#[tokio::test]
async fn malformed_options_cannot_change_settings() {
    let world = World::new("opciones").await;
    world.force("GET /guilds", 403, false);
    for (action, options) in [
        ("vigilar", json!([])),
        ("vigilar", json!([flag("activo"), flag("activo")])),
        ("inventario", json!([number("aceptar", 1)])),
        ("comparar", json!([flag("aceptar")])),
        ("alertas", json!([channel("canal", 666)])),
        ("cambios", json!([number("pagina", -1)])),
    ] {
        assert_eq!(send(&world, action, options).await, INVALID);
    }
    assert_eq!(incident(&world, "inventada").await, INVALID);
    assert!(
        world
            .store
            .read(|book| !book.watching && book.record.accepted.is_none())
            .await
    );
}
