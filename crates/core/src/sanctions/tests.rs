// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

const NOW: i64 = 1_800_000_000;

fn order(event: u64, target: u64) -> Order {
    Order {
        event,
        target,
        author: 1,
        channel: 2,
        marker: event,
        at: NOW,
        due: NOW + 3600,
    }
}

fn scheduled(targets: std::ops::Range<u64>) -> Agenda {
    let mut agenda = Agenda::default();
    for target in targets {
        agenda
            .reserve(order(target, target), Stage::Scheduled)
            .unwrap();
    }
    agenda
}

fn stage(agenda: &Agenda, id: u32) -> Stage {
    agenda.find(id).unwrap().stage
}

#[test]
fn an_event_or_a_person_never_gets_two_open_jobs() {
    let mut agenda = scheduled(10..11);
    let again = agenda.reserve(order(10, 10), Stage::Applying);
    assert_eq!(again, Err(Error::Repeated(1)));
    let other = agenda.reserve(order(11, 10), Stage::Applying);
    assert_eq!(other, Err(Error::Taken(1)));
    let seen = agenda.active(10);
    assert_eq!(
        agenda.reserve_absent(order(10, 10), seen),
        Err(Error::Repeated(1))
    );
    assert_eq!(
        agenda.reserve_absent(order(11, 10), None),
        Err(Error::Taken(1))
    );
    assert_eq!(stage(&agenda, 1), Stage::Scheduled);
    assert_eq!(agenda.reserve_absent(order(11, 10), seen), Ok(2));
    assert_eq!(stage(&agenda, 1), Stage::Closed(End::Gone));
    assert!(agenda.advance(2, Stage::Scheduled, None, NOW));
    assert_eq!(
        agenda.reserve_absent(order(12, 10), seen),
        Err(Error::Taken(2))
    );
    assert_eq!(stage(&agenda, 2), Stage::Scheduled);
}

#[test]
fn limits_are_checked_before_saving() {
    let mut agenda = Agenda::default();
    for (at, due, error) in [
        (0, 3600, Error::Clock),
        (NOW, NOW, Error::Time),
        (NOW, NOW + 3599, Error::Time),
        (NOW, NOW + MAX_MINUTES * 60 + 1, Error::Time),
        (NOW, i64::MIN, Error::Time),
    ] {
        let order = Order {
            at,
            due,
            ..order(1, 1)
        };
        assert_eq!(agenda.reserve(order, Stage::Scheduled), Err(error));
    }
    assert!(agenda.entries().1.is_empty());
}

#[test]
fn a_full_agenda_only_drops_closed_jobs() {
    let mut agenda = scheduled(1..MAX_JOBS as u64 + 1);
    let next = order(9999, 9999);
    assert_eq!(agenda.reserve(next, Stage::Scheduled), Err(Error::Full));
    assert!(agenda.advance(7, Stage::Closed(End::Cancelled), Some(1), NOW));
    assert_eq!(agenda.reserve(next, Stage::Scheduled), Ok(2001));
    assert!(agenda.find(7).is_none() && agenda.entries().1.len() == MAX_JOBS);
}

#[test]
fn a_cancelled_job_is_never_claimed_and_a_claimed_one_is_not_cancelled() {
    let mut agenda = scheduled(1..3);
    let cancelled = Stage::Closed(End::Cancelled);
    assert!(agenda.advance(1, cancelled, Some(1), NOW));
    assert!(!agenda.advance(1, Stage::Lifting, None, NOW));
    assert!(agenda.advance(2, Stage::Lifting, None, NOW));
    assert!(!agenda.advance(2, cancelled, Some(1), NOW));
    // Dos consumidores no pueden reservar la misma.
    assert!(!agenda.advance(2, Stage::Lifting, None, NOW));
    assert!(agenda.due(NOW + 3600).is_empty());
}

#[test]
fn only_due_and_unreviewed_jobs_are_attempted() {
    let mut agenda = scheduled(1..5);
    assert!(agenda.due(NOW + 3599).is_empty());
    agenda.advance(2, Stage::Review(Why::Doubtful), None, NOW);
    agenda.advance(3, Stage::Lifting, None, NOW);
    let due: Vec<_> = agenda.due(NOW + 3600).iter().map(|job| job.id).collect();
    assert_eq!(due, [1, 4]);
    // Lo que espera a una persona encabeza la lista.
    assert_eq!(agenda.pending()[0].id, 2);
}

#[test]
fn interrupted_reservations_are_not_repeated() {
    let mut agenda = Agenda::default();
    agenda.reserve(order(1, 1), Stage::Applying).unwrap();
    agenda.reserve(order(2, 2), Stage::Scheduled).unwrap();
    agenda.advance(2, Stage::Lifting, None, NOW);
    let (last, jobs) = agenda.entries();
    let restarted = Agenda::restore(last, jobs.to_vec()).ok().unwrap();
    // Sin reiniciar pasa lo mismo cuando la reserva queda vieja.
    assert!(!agenda.expire(30, NOW + STALE));
    assert!(agenda.expire(30, NOW + STALE + 1));
    for agenda in [agenda, restarted] {
        assert_eq!(stage(&agenda, 1), Stage::Unconfirmed);
        assert_eq!(stage(&agenda, 2), Stage::Review(Why::Doubtful));
    }
}

#[test]
fn only_closed_jobs_expire() {
    let mut agenda = scheduled(1..3);
    agenda.advance(1, Stage::Closed(End::Lifted), None, NOW);
    assert_eq!(stage(&agenda, 1), Stage::Scheduled);
    agenda.advance(1, Stage::Closed(End::Gone), None, NOW);
    let end = NOW + 7 * DAY;
    assert_eq!(agenda.closed(Some(1), 7, end - 1).len(), 1);
    assert!(agenda.closed(Some(2), 7, end - 1).is_empty());
    assert!(agenda.closed(None, 7, end).is_empty());
    assert!(!agenda.expire(7, end - 1) && !agenda.expire(7, 0));
    assert!(agenda.expire(7, end));
    assert!(agenda.find(1).is_none() && agenda.find(2).is_some());
}

#[test]
fn a_damaged_agenda_is_rejected() {
    let agenda = scheduled(1..3);
    let (last, jobs) = agenda.entries();
    let broken = |edit: fn(&mut Vec<Job>)| {
        let mut jobs = jobs.to_vec();
        edit(&mut jobs);
        Agenda::restore(last, jobs).is_err()
    };
    assert!(!broken(|_| {}));
    assert!(broken(|jobs| jobs.swap(0, 1)));
    assert!(broken(|jobs| jobs[0].id = 0));
    assert!(broken(|jobs| jobs[1].id = 3));
    assert!(broken(|jobs| jobs[1].order.event = 1));
    assert!(broken(|jobs| jobs[1].order.target = 1));
    assert!(broken(|jobs| jobs[1].order.due = 0));
    assert!(broken(|jobs| jobs[1].changed = 0));
}
