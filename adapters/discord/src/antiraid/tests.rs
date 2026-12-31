// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::{
    channels::tests::{HOUR, NOW, World, flag, number, rule, text_channel},
    fake,
    translate::tests::GUILD,
};
use serde_json::Value as Json;

fn confirm() -> Json {
    json!([flag("confirmar")])
}

fn pause() -> Json {
    json!([flag("invitaciones")])
}

fn thresholds(joins: i64, seconds: i64) -> Json {
    json!([number("ingresos", joins), number("segundos", seconds)])
}

async fn send(world: &mut World, watch: &Watch, action: &str, args: Json) -> String {
    let command = world.command("antiraid", action, args);
    world.event += 1;
    run(&world.desk(&command), watch, false).await.unwrap()
}

#[tokio::test]
async fn preview_expires_and_only_its_author_can_confirm_once() {
    let w = &mut World::new("raid-preview").await;
    let watch = &Watch::default();
    let delayed = w.command("antiraid", "contener", confirm());
    w.event += 1;
    let preview = send(w, watch, "contener", json!([])).await;
    assert_eq!(
        run(&w.desk(&delayed), watch, true).await.unwrap(),
        NO_PREVIEW
    );
    assert!(preview.contains("<#200> <#201>") && preview.contains("<@&10>"));
    assert!(!preview.contains("<#299>"));
    assert!(preview.contains("/antiraid levantar"));
    let mut other = w.command("antiraid", "contener", confirm());
    other.user.id = 999.into();
    assert_eq!(run(&w.desk(&other), watch, true).await.unwrap(), NO_PREVIEW);
    let mut mixed = confirm();
    mixed.as_array_mut().unwrap().push(pause()[0].clone());
    assert!(send(w, watch, "contener", mixed).await.contains("solo"));
    assert_eq!(PREVIEW, Duration::from_secs(120));
    watch
        .plans
        .lock()
        .unwrap()
        .values_mut()
        .next()
        .unwrap()
        .seen -= PREVIEW;
    assert_eq!(send(w, watch, "contener", confirm()).await, NO_PREVIEW);
    send(w, watch, "contener", json!([])).await;
    assert!(w.discord.changes().is_empty());
    assert_eq!(w.count().await, 0);
    assert!(
        send(w, watch, "contener", confirm())
            .await
            .contains("2 de 2")
    );
    assert_eq!(send(w, watch, "contener", confirm()).await, NO_PREVIEW);
    assert_eq!(w.discord.changes().len(), 2);
    assert_eq!(w.count().await, 2);
}

#[tokio::test]
async fn explicit_selection_and_confirmation_exclude_staff_channels() {
    let w = &mut World::new("raid-team").await;
    let watch = &Watch::default();
    send(w, watch, "contener", json!([])).await;
    let private = json!([{"name":"canal-1","type":7,"value":"299"}]);
    assert!(
        send(w, watch, "contener", private)
            .await
            .contains("No hay canales")
    );
    assert_eq!(send(w, watch, "contener", confirm()).await, NO_PREVIEW);
    send(w, watch, "contener", json!([])).await;
    w.alerts_to(200).await;
    w.model().channel(201)["permission_overwrites"] =
        json!([rule(42, 0, Permissions::VIEW_CHANNEL.bits())]);
    assert!(
        send(w, watch, "contener", confirm())
            .await
            .contains("0 de 2")
    );
    let staff = json!([{"name":"canal-1","type":7,"value":"200"}]);
    assert!(
        send(w, watch, "contener", staff)
            .await
            .contains("No hay canales")
    );
    assert!(w.discord.changes().is_empty());
}

#[tokio::test]
async fn preview_counts_every_chosen_channel_it_leaves_out() {
    let w = &mut World::new("raid-chosen").await;
    let watch = &Watch::default();
    // Público, repetido, privado y uno que Discord no le muestra al bot.
    let chosen = [
        ("canal-1", "200"),
        ("canal-2", "200"),
        ("canal-3", "299"),
        ("canal-4", "998"),
    ]
    .map(|(name, id)| json!({"name":name,"type":7,"value":id}));
    let mut command = w.command("antiraid", "contener", json!(chosen));
    let known = command.data.resolved.channels[&ChannelId::new(200)].clone();
    for id in [299, 998].map(ChannelId::new) {
        command
            .data
            .resolved
            .channels
            .entry(id)
            .or_insert_with(|| known.clone());
    }
    let text = run(&w.desk(&command), watch, false).await.unwrap();
    assert!(
        text.contains("en 1 canales") && text.contains("ya restringidos: 2."),
        "{text}"
    );
}

#[tokio::test]
async fn confirmation_rechecks_both_members() {
    for role in ["20", "30"] {
        let w = &mut World::new("raid-permissions").await;
        let watch = &Watch::default();
        send(w, watch, "contener", pause()).await;
        w.grant(role, 0);
        let text = send(w, watch, "contener", confirm()).await;
        if role == "20" {
            assert_eq!(text, NEEDS_MANAGER);
            assert_eq!(send(w, watch, "contener", pause()).await, NEEDS_MANAGER);
            assert!(w.discord.changes().is_empty());
            continue;
        }
        assert!(
            text.contains("0 de 2") && text.contains(NEEDS_INVITES),
            "{text}"
        );
        assert_eq!(send(w, watch, "contener", pause()).await, NEEDS_INVITES);
        assert!(w.discord.changes().is_empty());
    }
}

#[tokio::test]
async fn channel_rights_alone_cannot_confirm_even_without_pausing_invites() {
    let w = &mut World::new("raid-server").await;
    let watch = &Watch::default();
    let preview = send(w, watch, "contener", json!([])).await;
    assert!(preview.contains("<#200>"));
    w.grant(
        "20",
        (Permissions::MANAGE_CHANNELS | Permissions::MANAGE_ROLES).bits(),
    );
    assert_eq!(send(w, watch, "contener", confirm()).await, NEEDS_MANAGER);
    assert_eq!(send(w, watch, "contener", json!([])).await, NEEDS_MANAGER);
    assert_eq!(w.count().await, 0);
    assert!(w.discord.changes().is_empty());
}

#[tokio::test]
async fn partial_slow_mode_and_early_restoration_survive_restart() {
    let w = &mut World::new("raid-partial").await;
    let watch = &Watch::default();
    let slow =
        json!([{"type":3,"name":"medida","value":"lento"},{"type":4,"name":"tiempo","value":10}]);
    let preview = send(w, watch, "contener", slow).await;
    assert!(preview.contains("10 minutos") && preview.contains("30 segundos"));
    w.force("PATCH /channels/201", 403, false);
    let result = send(w, watch, "contener", confirm()).await;
    assert!(
        result.contains("1 de 2") && result.contains("<#201>"),
        "{result}"
    );
    assert_eq!(w.model().channel(200)["rate_limit_per_user"], PACE);
    assert_eq!(w.model().channel(201)["rate_limit_per_user"], 0);
    w.calm();
    w.reopen();
    let watch = &Watch::default();
    let state = send(w, watch, "estado", json!([])).await;
    assert!(state.contains("Con esta contención: 1"));
    assert!(
        send(w, watch, "levantar", json!([]))
            .await
            .contains("1 de 1")
    );
    assert_eq!(w.model().channel(200)["rate_limit_per_user"], 0);
}

fn incident(w: &World) -> Json {
    let changes = w.discord.changes();
    assert_eq!(changes.len(), 1, "{changes:?}");
    let (_, body) = changes[0]
        .split_once("/guilds/42/incident-actions ")
        .unwrap();
    serde_json::from_str(body).unwrap()
}

#[tokio::test]
async fn only_our_pause_is_reversed_and_neither_request_touches_dms() {
    let w = &mut World::new("raid-invites").await;
    let watch = &Watch::default();
    w.model().channels.clear();
    send(w, watch, "contener", pause()).await;
    let result = send(w, watch, "contener", confirm()).await;
    assert!(result.contains("Invitaciones en pausa"), "{result}");
    let until = Timestamp::from_unix_timestamp(NOW + HOUR).unwrap();
    assert_eq!(incident(w), json!({"invites_disabled_until":until}));
    w.reopen();
    w.grant("20", 0);
    assert!(
        send(w, watch, "levantar", json!([]))
            .await
            .contains(NEEDS_INVITES)
    );
    assert!(w.discord.changes().is_empty());
    w.grant("20", Permissions::MANAGE_GUILD.bits());
    send(w, watch, "levantar", json!([])).await;
    assert_eq!(incident(w), json!({"invites_disabled_until":null}));
    assert!(w.store.read(|book| book.invites.is_none()).await);
    send(w, watch, "contener", pause()).await;
    send(w, watch, "contener", confirm()).await;
    incident(w);
    let external = json!(Timestamp::from_unix_timestamp(NOW + 600).unwrap());
    w.model().invites = external.clone();
    assert!(
        send(w, watch, "levantar", json!([]))
            .await
            .contains("Alguien")
    );
    send(w, watch, "contener", pause()).await;
    assert!(
        send(w, watch, "contener", confirm())
            .await
            .contains("ya estaban")
    );
    assert_eq!(w.model().invites, external);
    assert!(w.discord.changes().is_empty());
}

#[tokio::test]
async fn a_full_day_pause_stays_below_the_platform_limit_and_remains_ours() {
    let w = &mut World::new("raid-day").await;
    let watch = &Watch::default();
    w.model().channels.clear();
    let day = json!([number("tiempo", 24 * 60), flag("invitaciones")]);
    send(w, watch, "contener", day).await;
    send(w, watch, "contener", confirm()).await;
    let until = NOW + MAX_PAUSE;
    let sent = Timestamp::from_unix_timestamp(until).unwrap();
    assert_eq!(incident(w), json!({"invites_disabled_until":sent}));
    assert_eq!(
        w.store.read(|book| book.invites.unwrap().until).await,
        until
    );
    assert!(
        send(w, watch, "levantar", json!([]))
            .await
            .contains("Volví a habilitar")
    );
}

#[tokio::test]
async fn concurrent_orders_cannot_overwrite_the_pause_or_lift_mid_operation() {
    let w = &mut World::new("raid-concurrent").await;
    w.model().channels.clear();
    let watch = &Watch::default();
    send(w, watch, "contener", pause()).await;
    let command = w.command("antiraid", "contener", confirm());
    let lift = w.command("antiraid", "levantar", json!([]));
    let first = w.desk(&command);
    let second = w.desk(&lift);
    let (result, duplicate, early) = tokio::join!(
        run(&first, watch, true),
        run(&first, watch, true),
        run(&second, watch, true)
    );
    assert!(result.unwrap().contains("Invitaciones en pausa"));
    assert!(duplicate.unwrap().contains("en curso"));
    assert!(early.unwrap().contains("en curso"));
    incident(w);
    assert_eq!(send(w, watch, "contener", confirm()).await, NO_PREVIEW);
}

async fn wave(w: &World, watch: &Watch, now: i64) {
    for i in 0..3 {
        let mut data = fake::member(&(110 + i).to_string(), "10");
        data["guild_id"] = json!(GUILD);
        data["joined_at"] = json!(Timestamp::from_unix_timestamp(now + i).unwrap());
        let member: Member = serde_json::from_value(data).unwrap();
        for _ in 0..2 {
            watch
                .joined(&w.discord.http, &w.store, &member, now + i)
                .await;
        }
    }
}

#[tokio::test]
async fn observation_persists_settings_and_only_warns_once_in_a_private_channel() {
    let w = &mut World::new("raid-observe").await;
    let watch = &Watch::default();
    let channel = |id: &str| json!([{"type":7,"name":"canal","value":id}]);
    assert!(
        send(w, watch, "alertas", channel("200"))
            .await
            .contains("cualquiera")
    );
    assert!(w.store.read(|book| book.raid_alerts.is_none()).await);
    send(w, watch, "alertas", channel("299")).await;
    let enabled = json!([{"type":5,"name":"activo","value":true}]);
    assert!(
        send(w, watch, "observar", enabled)
            .await
            .contains("Server Members Intent")
    );
    send(w, watch, "umbrales", thresholds(3, 10)).await;
    for (joins, seconds) in [(2, 10), (501, 10), (3, 9), (3, 601), (-1, 10)] {
        assert_eq!(
            send(w, watch, "umbrales", thresholds(joins, seconds)).await,
            INVALID
        );
    }
    w.reopen();
    assert_eq!(
        w.store.read(|book| book.rules).await,
        Rules {
            enabled: true,
            joins: 3,
            seconds: 10
        }
    );
    wave(w, watch, NOW).await;
    let changes = w.discord.changes();
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert!(changes[0].starts_with("POST "));
    let (_, body) = changes[0].split_once("/channels/299/messages ").unwrap();
    let post: Json = serde_json::from_str(body).unwrap();
    assert_eq!(post["allowed_mentions"]["parse"], json!([]));
    let text = post["content"].as_str().unwrap();
    assert!(text.contains("3 cuentas en 10 segundos") && !text.contains('@'));
    w.now += 3;
    let state = send(w, watch, "estado", json!([])).await;
    assert!(
        state.contains("En esa ventana: 3,") && state.contains("Server Members Intent"),
        "{state}"
    );
    w.model().channel(299)["permission_overwrites"] = json!([]);
    wave(w, watch, NOW + 900).await;
    assert!(w.discord.changes().is_empty());
    assert_eq!(w.count().await, 0);
    send(w, watch, "alertas", json!([])).await;
    assert!(w.store.read(|book| book.raid_alerts.is_none()).await);
}

#[tokio::test]
async fn worst_case_preview_keeps_every_target_and_instructions_before_the_footer() {
    let w = &mut World::new("raid-limit").await;
    let watch = &Watch::default();
    let channels = (0..60)
        .map(|i| {
            let mut channel = text_channel(
                i,
                json!([rule(u64::MAX - i, Permissions::SEND_MESSAGES.bits(), 0)]),
            );
            channel["id"] = json!((u64::MAX - i).to_string());
            if i >= 30 {
                channel["permission_overwrites"] = json!([
                    rule(42, 0, Permissions::MANAGE_ROLES.bits()),
                    rule(30, 0, Permissions::MANAGE_ROLES.bits())
                ]);
            }
            channel
        })
        .collect();
    w.model().channels = channels;
    let preview = send(w, watch, "contener", pause()).await;
    assert_eq!(preview.matches("<#").count(), 25, "{preview}");
    for i in 0..25 {
        assert!(preview.contains(&format!("<#{}>", u64::MAX - i)));
    }
    assert!(
        preview.contains("invitaciones")
            && preview.contains("confirmar:True")
            && preview.contains("/antiraid levantar")
    );
    assert!(preview.encode_utf16().count() <= 910, "{preview}");
    w.grant("30", 0);
    let failed = send(w, watch, "contener", confirm()).await;
    assert!(
        failed.contains("0 de 25") && failed.contains(NEEDS_INVITES),
        "{failed}"
    );
    assert!(failed.encode_utf16().count() <= 910, "{failed}");
    assert!(w.discord.changes().is_empty());
}

#[tokio::test]
async fn an_uncertain_pause_is_recoverable_but_a_rejection_is_forgotten() {
    let w = &mut World::new("raid-uncertain").await;
    let watch = &Watch::default();
    w.model().channels.clear();
    for (status, effect) in [(403, false), (500, true)] {
        w.force("PUT /guilds/42/incident-actions", status, effect);
        send(w, watch, "contener", pause()).await;
        let text = send(w, watch, "contener", confirm()).await;
        assert!(text.contains("Discord no"), "{text}");
        w.reopen();
        assert_eq!(w.store.read(|book| book.invites.is_some()).await, effect);
        assert_eq!(!w.model().invites.is_null(), effect);
    }
    w.calm();
    send(w, watch, "levantar", json!([])).await;
    assert!(w.model().invites.is_null());
}

#[tokio::test]
async fn three_unconfirmed_writes_stop_the_batch_and_are_checked_before_restoration() {
    let w = &mut World::new("raid-unconfirmed").await;
    let watch = &Watch::default();
    w.model().channels = (200..205).map(|id| text_channel(id, json!([]))).collect();
    send(w, watch, "contener", json!([])).await;
    w.force("PUT /channels/", 500, true);
    let text = send(w, watch, "contener", confirm()).await;
    assert!(
        text.contains("0 de 5") && text.contains("no seguí con 2"),
        "{text}"
    );
    assert_eq!(w.discord.changes().len(), 3);
    w.calm();
    w.reopen();
    let state = send(w, watch, "estado", json!([])).await;
    assert!(state.contains("Para revisar: 3"), "{state}");
    let result = send(w, watch, "levantar", json!([])).await;
    assert!(result.contains("3 de 3"), "{result}");
    for id in 200..205 {
        assert_eq!(w.model().general(id), None);
    }
}
