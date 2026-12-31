// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

const NOW: i64 = 1_800_000_000;
const ADMIN: u64 = 8;

fn role(id: u64, permissions: u64) -> Role {
    Role {
        id,
        name: format!("rol-{id}"),
        permissions,
        bot: false,
    }
}

fn channel(id: u64) -> Channel {
    Channel {
        id,
        name: format!("canal-{id}"),
        rules: vec![(1, 0, 2)],
        people: 0,
    }
}

fn inventory(roles: Vec<Role>, channels: Vec<Channel>, hooks: Option<Vec<u64>>) -> Inventory {
    Inventory::new(NOW, roles, channels, hooks).unwrap()
}

fn base() -> Inventory {
    inventory(
        vec![role(3, 1), role(1, 1), role(2, 1)],
        vec![channel(12), channel(10), channel(11)],
        Some(vec![50]),
    )
}

fn found(new: &Inventory) -> Vec<(u64, What)> {
    let all = compare(&base(), new);
    all.into_iter().map(|one| (one.id, one.what)).collect()
}

#[test]
fn every_kind_of_change_is_told_apart() {
    assert!(found(&base()).is_empty());
    let mut bot = role(4, ADMIN);
    bot.bot = true;
    let mut opened = channel(10);
    opened.rules = vec![(1, 2, 0)];
    let mut shared = channel(11);
    shared.people = 1;
    let new = inventory(
        vec![role(1, 1 | ADMIN), role(2, 2), bot, role(5, 0)],
        vec![opened, shared, channel(13)],
        Some(vec![51]),
    );
    let powers = |gained, lost| What::RolePowers { gained, lost };
    assert_eq!(
        found(&new),
        [
            (3, What::RoleRemoved),
            (1, powers(ADMIN, 0)),
            (2, powers(2, 1)),
            (4, What::BotAdded),
            (5, What::RoleAdded),
            (12, What::ChannelRemoved),
            (10, What::ChannelAccess),
            (11, What::ChannelAccess),
            (13, What::ChannelAdded),
            (50, What::HookRemoved),
            (51, What::HookAdded),
        ]
    );
}

#[test]
fn order_and_names_are_not_changes_and_missing_data_is_not_a_removal() {
    let mut renamed = role(1, 1);
    renamed.name = "otro".into();
    let new = inventory(
        vec![role(2, 1), renamed, role(3, 1)],
        vec![channel(11), channel(12), channel(10)],
        None,
    );
    assert!(found(&new).is_empty());
    // Al volver a consultarlos se comparan con los últimos conocidos.
    let kept = new.keeping_hooks(&base());
    let mut later = base();
    later.hooks = Some(vec![50, 60]);
    let changes = compare(&kept, &later);
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].what, What::HookAdded);
}

#[test]
fn only_delicate_or_massive_changes_are_serious() {
    let judge = |new: &Inventory| serious(&compare(&base(), new), new, ADMIN);
    let all = || (base().roles, base().channels, Some(vec![50]));
    let (roles, channels, hooks) = all();
    assert!(!judge(&inventory(roles, channels, hooks)));

    let (mut roles, channels, hooks) = all();
    roles[0].permissions = 2;
    roles.push(role(9, 1));
    assert!(!judge(&inventory(
        roles.clone(),
        channels.clone(),
        hooks.clone()
    )));
    roles.push(role(8, ADMIN));
    assert!(judge(&inventory(roles, channels, hooks)));

    let (mut roles, channels, hooks) = all();
    roles[1].permissions |= ADMIN;
    assert!(judge(&inventory(roles, channels, hooks)));

    let (roles, channels, _) = all();
    assert!(judge(&inventory(roles, channels, Some(vec![50, 51]))));

    let (roles, channels, hooks) = all();
    let two = inventory(roles[..2].to_vec(), channels[..2].to_vec(), hooks.clone());
    assert!(!judge(&two));
    let three = inventory(roles[..2].to_vec(), channels[..1].to_vec(), hooks);
    assert!(judge(&three));
}

#[test]
fn unusable_answers_are_not_an_inventory() {
    let new = Inventory::new;
    assert!(new(NOW, vec![], vec![channel(1)], None).is_none());
    assert!(new(NOW, vec![role(1, 0), role(1, 0)], vec![], None).is_none());
    assert!(new(NOW, vec![role(1, 0)], vec![channel(1), channel(1)], None).is_none());
    assert!(new(0, vec![role(1, 0)], vec![], None).is_none());
    let many = (1..=MAX_CHANNELS as u64 + 1).map(channel).collect();
    assert!(new(NOW, vec![role(1, 0)], many, None).is_none());
    assert!(new(NOW, vec![role(1, 0)], vec![], None).is_some());
}

fn wave() -> Difference {
    Difference {
        id: 0,
        name: String::new(),
        what: What::Wave { joins: 9, young: 1 },
    }
}

#[test]
fn an_incident_gathers_what_happened_while_it_was_open() {
    let mut record = Record::default();
    assert_eq!(record.open(7, 0), Err(Error::Clock));
    assert!(record.close(7, NOW).is_err());
    record.note([wave()], NOW - 1);
    assert_eq!(record.open(7, NOW), Ok(1));
    assert_eq!(record.open(8, NOW), Err(Error::Open(1)));
    record.note([wave(), wave()], NOW + 5);
    assert_eq!(record.during(&record.current().unwrap()).count(), 2);
    let closed = record.close(8, NOW + 10).ok().unwrap();
    record.note([wave()], NOW + 11);
    assert_eq!(record.during(&closed).count(), 2);
    assert!(record.current().is_none() && record.latest() == Some(closed));
    assert_eq!(record.open(7, NOW + 20), Ok(2));
    // Un reloj atrasado no deja un incidente que termina antes de empezar.
    let closed = record.close(7, NOW).ok().unwrap();
    assert_eq!(closed.closed, Some((NOW + 20, 7)));
}

#[test]
fn old_entries_expire_but_an_open_incident_stays() {
    let mut record = Record::default();
    record.note([wave()], NOW);
    record.open(7, NOW).unwrap();
    record.close(7, NOW + 1).ok().unwrap();
    record.open(7, NOW + 2).unwrap();
    assert!(!record.expire(NOW + RETENTION - 1) && !record.expire(0));
    assert!(record.expire(NOW + RETENTION + 1));
    assert!(record.log().is_empty());
    assert_eq!(record.incidents().1.len(), 1);
    assert_eq!(record.current().unwrap().id, 2);
    let many = std::iter::repeat_with(wave).take(MAX_LOG + 20);
    record.note(many, NOW);
    assert_eq!(record.log().len(), MAX_LOG);
}

#[test]
fn inconsistent_data_is_rejected() {
    let incident = |id, closed| Incident {
        id,
        opened: NOW,
        by: 7,
        closed,
    };
    let restore = |last, incidents| Record::restore(None, None, vec![], last, incidents).is_ok();
    assert!(restore(
        2,
        vec![incident(1, Some((NOW, 7))), incident(2, None)]
    ));
    assert!(!restore(2, vec![incident(1, None), incident(2, None)]));
    assert!(!restore(1, vec![incident(2, None)]));
    assert!(!restore(1, vec![incident(0, None)]));
    assert!(!restore(1, vec![incident(1, Some((NOW - 1, 7)))]));
    assert!(!restore(2, vec![incident(2, None), incident(1, None)]));
}
