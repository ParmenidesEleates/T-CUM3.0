// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

const NOW: i64 = 1_800_000_000;
const ADMIN: u64 = 1;
const ANA: Holder = Holder::Person(2);
const TEAM: Holder = Holder::Role(20);

fn asking<'a>(person: u64, roles: &'a [u64], channels: &'a [u64]) -> Requester<'a> {
    Requester {
        person,
        roles,
        channels,
    }
}

fn give(grants: &mut Grants, holder: Holder, channel: Option<u64>, days: Option<i64>) {
    let given = grants.give(ADMIN, holder, Function::Support, channel, days, NOW);
    assert!(given.is_ok());
}

#[test]
fn a_grant_only_reaches_its_holder_function_and_channel() {
    let mut grants = Grants::default();
    give(&mut grants, TEAM, Some(7), None);
    let holds = |person, roles: &[u64], channels: &[u64]| {
        grants.granted(&asking(person, roles, channels), NOW)
    };
    let granted = holds(5, &[3, 20], &[7]);
    for function in Function::ALL {
        let expected = function == Function::Support;
        assert_eq!(granted.contains(function), expected, "{function:?}");
    }
    // Un hilo también presenta su canal superior.
    assert!(holds(5, &[20], &[70, 7]).contains(Function::Support));
    assert_eq!(holds(5, &[20], &[8]), Granted::NONE);
    assert_eq!(holds(5, &[3], &[7]), Granted::NONE);
    // Una persona y un rol con el mismo número no se confunden.
    assert_eq!(holds(20, &[], &[7]), Granted::NONE);
}

#[test]
fn an_expired_grant_stops_working_without_being_removed() {
    let mut grants = Grants::default();
    give(&mut grants, ANA, None, Some(1));
    let at = |now| {
        let granted = grants.granted(&asking(2, &[], &[7]), now);
        granted.contains(Function::Support)
    };
    assert!(at(NOW) && at(NOW + DAY - 1));
    assert!(!at(NOW + DAY));
    // Un reloj inválido no extiende nada.
    assert!(!at(0) && !at(-1));
    assert!(!grants.expire(NOW + DAY - 1) && !grants.expire(0));
    assert!(grants.expire(NOW + DAY) && grants.entries().is_empty());
}

#[test]
fn people_need_a_term_and_nobody_grants_themselves() {
    let mut grants = Grants::default();
    let mut give = |holder, days, now| {
        let given = grants.give(ADMIN, holder, Function::Polls, None, days, now);
        given.map(|grant| grant.expires)
    };
    assert_eq!(
        give(Holder::Person(ADMIN), Some(1), NOW).err(),
        Some(Error::Own)
    );
    for days in [None, Some(0), Some(-1), Some(MAX_DAYS + 1), Some(i64::MAX)] {
        assert_eq!(give(ANA, days, NOW).err(), Some(Error::InvalidTerm));
    }
    assert_eq!(give(ANA, Some(1), 0).err(), Some(Error::InvalidTerm));
    let last = Some(NOW + MAX_DAYS * DAY);
    assert_eq!(give(ANA, Some(MAX_DAYS), NOW), Ok(last));
    assert_eq!(give(TEAM, None, NOW), Ok(None));
}

#[test]
fn repeating_replaces_the_term_and_removing_covers_every_channel() {
    let mut grants = Grants::default();
    give(&mut grants, TEAM, None, Some(5));
    give(&mut grants, TEAM, None, Some(1));
    assert!(grants.entries().len() == 1);
    assert_eq!(grants.entries()[0].expires, Some(NOW + DAY));
    give(&mut grants, TEAM, Some(7), None);
    give(&mut grants, ANA, None, Some(1));
    assert_eq!(grants.take(TEAM, Some(Function::Polls)), 0);
    assert_eq!(grants.take(TEAM, Some(Function::Support)), 2);
    assert_eq!(grants.take(ANA, None), 1);
    assert_eq!(grants.take(ANA, None), 0);
}

#[test]
fn the_limit_counts_only_what_is_valid_and_damaged_data_is_rejected() {
    let mut grants = Grants::default();
    for id in 0..MAX_GRANTS as u64 {
        give(&mut grants, Holder::Role(id), None, Some(1));
    }
    let extra = |grants: &mut Grants, now| {
        let given = grants.give(ADMIN, ANA, Function::Polls, None, Some(1), now);
        given.map(|_| ())
    };
    assert_eq!(extra(&mut grants, NOW), Err(Error::Full));
    let entries = grants.entries().to_vec();
    assert!(Grants::restore(entries.clone()) == Ok(grants.clone()));
    assert_eq!(extra(&mut grants, NOW + DAY), Ok(()));
    assert!(grants.entries().len() == 1);

    let grant = entries[0];
    let endless = Grant {
        holder: ANA,
        expires: None,
        ..grant
    };
    let invalid = Grant {
        expires: Some(0),
        ..grant
    };
    let mut many = entries;
    many.push(Grant {
        holder: ANA,
        ..grant
    });
    for damaged in [vec![grant, grant], vec![endless], vec![invalid], many] {
        assert!(Grants::restore(damaged).err() == Some(Error::Corrupt));
    }
}
