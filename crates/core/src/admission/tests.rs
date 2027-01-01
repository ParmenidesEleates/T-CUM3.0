// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

const NOW: i64 = 1_800_000_000;
const READY: Facts = Facts {
    enabled: true,
    mode: Mode::Direct,
    screening: false,
    admitted: false,
    contained: false,
};

#[test]
fn only_a_calm_direct_mode_delivers_without_a_person() {
    let desk = Admissions::default();
    let decide = |facts| desk.decide(300, facts, NOW);
    assert_eq!(decide(READY), Ok(Route::Deliver));
    let contained = Facts {
        contained: true,
        ..READY
    };
    assert_eq!(decide(contained), Ok(Route::Review));
    for contained in [false, true] {
        let facts = Facts {
            mode: Mode::Review,
            contained,
            ..READY
        };
        assert_eq!(decide(facts), Ok(Route::Review));
    }
    let off = Facts {
        enabled: false,
        ..READY
    };
    assert_eq!(decide(off), Err(Refusal::Off));
    let screening = Facts {
        screening: true,
        ..READY
    };
    assert_eq!(decide(screening), Err(Refusal::Screening));
    let admitted = Facts {
        admitted: true,
        ..READY
    };
    assert_eq!(decide(admitted), Err(Refusal::Admitted));
}

#[test]
fn a_contained_request_keeps_waiting_when_the_incident_ends() {
    let mut desk = Admissions::default();
    let id = desk.ask(300, NOW).unwrap();
    assert_eq!(desk.decide(300, READY, NOW), Err(Refusal::Waiting(id)));
    desk.expire(NOW + 60);
    assert!(desk.waiting(300).is_some());
}

#[test]
fn a_refusal_allows_another_try_after_a_short_wait() {
    let mut desk = Admissions::default();
    let id = desk.ask(300, NOW).unwrap();
    assert_eq!(desk.refuse(id, NOW), Some(300));
    assert_eq!(desk.refuse(id, NOW), None);
    let until = NOW + COOLDOWN;
    assert_eq!(
        desk.decide(300, READY, until - 1),
        Err(Refusal::Cooling(until))
    );
    // Pedir el borrado no evita la espera.
    assert!(!desk.erase(300, NOW + 1));
    assert!(desk.cooling(300, NOW + 1).is_some());
    assert_eq!(desk.decide(300, READY, until), Ok(Route::Deliver));
    assert!(desk.erase(300, until));
    assert!(
        desk == Admissions {
            queue: desk.queue.clone(),
            ..Admissions::default()
        }
    );
}

#[test]
fn an_unconfirmed_delivery_keeps_the_request_until_it_is_confirmed() {
    let mut desk = Admissions::default();
    desk.ask(300, NOW).unwrap();
    desk.deliver(300, NOW);
    assert!(desk.undelivered(300) && desk.waiting(300).is_some());
    desk.deliver(300, NOW);
    assert!(desk.admitted(300));
    assert!(desk.waiting(300).is_none() && desk.delivering(300).is_none());
    assert!(!desk.admitted(300));
}

#[test]
fn access_forgets_an_earlier_refusal() {
    let mut desk = Admissions::default();
    let id = desk.ask(300, NOW).unwrap();
    desk.refuse(id, NOW);
    let other = desk.ask(301, NOW).unwrap();
    desk.refuse(other, NOW);
    assert!(desk.admitted(300));
    let (refused, _) = desk.notes();
    assert_eq!(refused, [(301, NOW)]);
}

#[test]
fn departures_forget_one_person_and_everything_expires() {
    let mut desk = Admissions::default();
    for person in [300, 301] {
        let id = desk.ask(person, NOW).unwrap();
        desk.refuse(id, NOW);
        desk.ask(person, NOW).unwrap();
        desk.deliver(person, NOW);
    }
    assert!(desk.depart(300, NOW) && !desk.depart(300, NOW));
    assert!(desk.waiting(301).is_some() && desk.delivering(301).is_some());
    assert!(desk.expire(NOW + review::TERM));
    let (refused, delivering) = desk.notes();
    assert!(refused.is_empty() && delivering.is_empty() && desk.waiting(301).is_none());
}

#[test]
fn notes_are_bounded_and_damaged_ones_are_rejected() {
    let mut desk = Admissions::default();
    for person in 1..=MAX_NOTES as u64 + 1 {
        desk.deliver(person, NOW);
    }
    assert_eq!(desk.notes().1.len(), MAX_NOTES);
    assert!(desk.delivering(1).is_none() && desk.delivering(2).is_some());
    let restore = |list: Vec<(u64, i64)>| Admissions::restore(Queue::default(), list, Vec::new());
    assert!(restore(vec![(1, NOW), (2, NOW)]).is_some());
    for bad in [vec![(0, NOW)], vec![(1, 0)], vec![(1, NOW), (1, NOW)]] {
        assert!(restore(bad).is_none());
    }
}
