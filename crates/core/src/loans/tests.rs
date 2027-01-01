// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

const NOW: i64 = 1_800_000_000;
const HOUR: i64 = 3600;

fn order(event: u64, person: u64, role: u64) -> Order {
    Order {
        event,
        person,
        role,
        author: 104,
        at: NOW,
        due: NOW + HOUR,
    }
}

fn active() -> (Loans, u32) {
    let mut loans = Loans::default();
    let id = loans.reserve(order(1, 300, 10)).unwrap();
    assert!(loans.advance(id, Stage::Active, NOW));
    (loans, id)
}

#[test]
fn a_role_has_one_open_task_and_a_repeated_order_creates_none() {
    let (mut loans, id) = active();
    assert_eq!(loans.reserve(order(1, 301, 11)), Err(Error::Repeated(id)));
    assert_eq!(loans.reserve(order(2, 300, 10)), Err(Error::Taken(id)));
    assert_eq!(loans.reserve(order(2, 300, 11)), Ok(2));
    let bad = |edit: fn(&mut Order)| {
        let mut order = order(9, 309, 10);
        edit(&mut order);
        Loans::default().reserve(order)
    };
    assert_eq!(bad(|order| order.at = 0), Err(Error::Clock));
    assert_eq!(bad(|order| order.due = NOW + 1), Err(Error::Invalid));
    let long = bad(|order| order.due = NOW + MAX_TERM + 1);
    assert_eq!(long, Err(Error::Invalid));
    assert_eq!(bad(|order| order.person = 0), Err(Error::Invalid));
}

#[test]
fn an_expired_role_is_taken_only_while_the_person_keeps_it() {
    let (mut loans, id) = active();
    assert!(loans.due(NOW + HOUR - 1).is_empty());
    let due = loans.due(NOW + HOUR);
    assert_eq!(due.len(), 1);
    let gone = Step::Move(Stage::Closed(End::Removed));
    assert_eq!(due[0].settle(false, NOW + HOUR), gone);
    assert_eq!(due[0].settle(true, NOW + HOUR), Step::Take);
    // Sin confirmación vuelve a mirarse. Terminada, ya no.
    assert!(loans.advance(id, Stage::Taking, NOW + HOUR));
    assert!(loans.due(NOW + HOUR).is_empty());
    assert!(loans.advance(id, Stage::Active, NOW + HOUR));
    assert_eq!(loans.due(NOW + HOUR).len(), 1);
    assert!(loans.advance(id, Stage::Taking, NOW + HOUR));
    assert!(loans.advance(id, Stage::Closed(End::Taken), NOW + HOUR));
    assert!(loans.due(i64::MAX).is_empty());
    assert!(!loans.advance(id, Stage::Active, NOW + HOUR));
}

#[test]
fn an_unconfirmed_delivery_is_trusted_only_for_a_short_time() {
    let mut loans = Loans::default();
    let id = loans.reserve(order(1, 300, 10)).unwrap();
    assert!(loans.advance(id, Stage::Unconfirmed, NOW));
    assert!(loans.due(NOW + SETTLING - 1).is_empty());
    let loan = loans.due(NOW + SETTLING)[0];
    let rejected = Step::Move(Stage::Closed(End::Rejected));
    assert_eq!(loan.settle(false, NOW + SETTLING), rejected);
    let active = Step::Move(Stage::Active);
    assert_eq!(loan.settle(true, NOW + SETTLING), active);
    let doubtful = Stage::Review(Why::Doubtful);
    assert_eq!(loan.settle(true, NOW + STALE), Step::Move(doubtful));
    // En la duda no se retira solo.
    assert!(loans.advance(id, doubtful, NOW + STALE));
    assert!(loans.due(i64::MAX).is_empty());
    assert_eq!(loans.open()[0].settle(true, i64::MAX), Step::Wait);
}

#[test]
fn a_refused_removal_is_tried_again_later() {
    let (mut loans, id) = active();
    let refused = Stage::Review(Why::Refused);
    assert!(loans.advance(id, Stage::Taking, NOW + HOUR));
    assert!(loans.advance(id, refused, NOW + HOUR));
    assert!(loans.due(NOW + HOUR + RETRY - 1).is_empty());
    assert_eq!(loans.due(NOW + HOUR + RETRY).len(), 1);
}

#[test]
fn a_restart_never_loses_an_expiration_nor_the_doubt() {
    let mut loans = Loans::default();
    for (event, role) in [(1, 10), (2, 11)] {
        loans.reserve(order(event, 300, role)).unwrap();
    }
    assert!(loans.advance(2, Stage::Active, NOW));
    assert!(loans.advance(2, Stage::Taking, NOW + HOUR));
    let (last, all) = loans.entries();
    let back = Loans::restore(last, all.to_vec()).ok().unwrap();
    assert!(back.find(1).unwrap().stage == Stage::Unconfirmed);
    assert!(back.find(2).unwrap().stage == Stage::Active);
    let due = back.due(NOW + 2 * HOUR);
    assert_eq!(due.len(), 2);
    // Pasó demasiado tiempo para saber quién dio el rol.
    let doubtful = Step::Move(Stage::Review(Why::Doubtful));
    assert!(
        due.iter()
            .any(|loan| loan.settle(true, NOW + 2 * HOUR) == doubtful)
    );

    // Lo mismo si el pedido quedó colgado sin reiniciar.
    assert!(!loans.expire(NOW + STALE));
    assert!(loans.expire(NOW + HOUR + STALE + 1));
    assert!(loans.find(1).unwrap().stage == Stage::Unconfirmed);
    assert_eq!(loans.find(1).unwrap().changed, NOW);
}

#[test]
fn extending_adds_time_only_to_a_current_task() {
    let (mut loans, id) = active();
    assert_eq!(loans.extend(id, HOUR, NOW), Some(NOW + 2 * HOUR));
    assert_eq!(loans.extend(id, MAX_TERM, NOW), None);
    assert_eq!(loans.extend(id, 0, NOW), None);
    assert_eq!(loans.extend(id, HOUR, NOW + 2 * HOUR), None);
    loans.hasten(id, NOW + 5);
    assert_eq!(loans.due(NOW + 5).len(), 1);
    assert!(loans.advance(id, Stage::Closed(End::Kept), NOW + 5));
    assert_eq!(loans.extend(id, HOUR, NOW), None);
}

#[test]
fn a_known_removal_or_departure_cancels_only_that_person() {
    let (mut loans, id) = active();
    loans.reserve(order(2, 301, 10)).unwrap();
    assert!(!loans.removed(300, 11, NOW) && loans.removed(300, 10, NOW));
    assert!(loans.find(id).unwrap().stage == Stage::Closed(End::Removed));
    assert!(!loans.depart(300, NOW - 1) && loans.depart(300, NOW));
    assert_eq!(loans.entries().1.len(), 1);
    // Una tarea abierta no se borra a pedido: el rol quedaría para siempre.
    assert!(!loans.erase(301));
    assert!(loans.advance(2, Stage::Active, NOW));
    assert!(loans.removed(301, 10, NOW) && loans.erase(301));
}

#[test]
fn the_register_is_bounded_and_rejects_damaged_data() {
    let mut loans = Loans::default();
    for n in 1..=MAX_LOANS as u64 {
        loans.reserve(order(n, n, 10)).unwrap();
    }
    let next = order(9999, 9999, 10);
    assert_eq!(loans.reserve(next), Err(Error::Full));
    assert!(loans.advance(5, Stage::Closed(End::Rejected), NOW));
    assert_eq!(loans.reserve(next), Ok(MAX_LOANS as u32 + 1));
    assert!(loans.find(5).is_none());

    let (loans, _) = active();
    let one = loans.entries().1[0];
    let twin = Loan { id: 2, ..one };
    let other = Loan {
        order: Order {
            event: 7,
            ..one.order
        },
        ..twin
    };
    for (last, bad) in [
        (0, vec![one]),
        (2, vec![one, twin]),
        (2, vec![one, other]),
        (1, vec![Loan { changed: 0, ..one }]),
    ] {
        assert!(Loans::restore(last, bad).is_err());
    }
}
