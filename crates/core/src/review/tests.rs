// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

const NOW: i64 = 1_800_000_000;
const TOPIC: Topic = Topic::Admission;

#[test]
fn each_person_waits_once_and_numbers_are_never_reused() {
    let mut queue = Queue::default();
    assert_eq!(queue.push(TOPIC, 300, 0), Err(Error::Clock));
    assert_eq!(queue.push(TOPIC, 300, NOW), Ok(1));
    assert_eq!(queue.push(TOPIC, 300, NOW), Err(Error::Taken(1)));
    assert_eq!(queue.push(TOPIC, 301, NOW), Ok(2));
    assert!(queue.take(TOPIC, 1).is_some_and(|case| case.person == 300));
    // Dos decisiones sobre el mismo caso: solo una lo resuelve.
    assert!(queue.take(TOPIC, 1).is_none());
    assert_eq!(queue.push(TOPIC, 300, NOW), Ok(3));
    let order: Vec<_> = queue.list(TOPIC).map(|case| case.person).collect();
    assert_eq!(order, [301, 300]);
}

#[test]
fn departures_and_the_term_remove_only_what_corresponds() {
    let mut queue = Queue::default();
    queue.push(TOPIC, 300, NOW).unwrap();
    queue.push(TOPIC, 301, NOW + 10).unwrap();
    // Un pedido posterior a la salida es de un ingreso nuevo.
    assert!(!queue.depart(300, NOW - 1));
    assert!(queue.depart(300, NOW));
    assert!(!queue.depart(300, i64::MAX));
    assert!(!queue.expire(NOW + 9 + TERM));
    assert!(queue.expire(NOW + 10 + TERM));
    assert!(queue.entries().1.is_empty());
}

#[test]
fn the_queue_is_bounded_and_rejects_damaged_data() {
    let mut queue = Queue::default();
    for person in 1..=MAX_WAITING as u64 {
        queue.push(TOPIC, person, NOW).unwrap();
    }
    assert_eq!(queue.push(TOPIC, 9999, NOW), Err(Error::Full));
    let (last, all) = queue.entries();
    assert!(Queue::restore(last, all.to_vec()).is_ok_and(|same| same == queue));
    let one = all[0];
    for (last, waiting) in [
        (0, vec![one]),
        (2, vec![one, one]),
        (2, vec![one, Waiting { id: 2, ..one }]),
        (1, vec![Waiting { person: 0, ..one }]),
        (1, vec![Waiting { at: 0, ..one }]),
    ] {
        assert!(Queue::restore(last, waiting).is_err());
    }
}
