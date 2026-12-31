// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

const NOW: i64 = 1_800_000_000;
const FREE: Value = Value::Access {
    allow: 0,
    deny: 0,
    present: false,
};
const SHUT: Value = Value::Access {
    allow: 0,
    deny: 0b110,
    present: true,
};

fn lock(event: u64, channel: u64) -> Order {
    Order {
        event,
        channel,
        author: 7,
        at: NOW,
        due: Some(NOW + 3600),
        before: FREE,
        after: SHUT,
        grouped: false,
    }
}

fn slow(event: u64, channel: u64) -> Order {
    Order {
        before: Value::Slow(0),
        after: Value::Slow(30),
        ..lock(event, channel)
    }
}

#[test]
fn a_channel_takes_one_restriction_of_each_kind_and_a_request_reaches_it_once() {
    let mut ledger = Ledger::default();
    assert_eq!(ledger.reserve(lock(1, 10)), Ok(1));
    assert_eq!(ledger.reserve(slow(1, 10)), Ok(2));
    assert_eq!(ledger.reserve(lock(1, 11)), Ok(3));
    assert_eq!(ledger.reserve(lock(1, 10)), Err(Error::Repeated(1)));
    assert_eq!(ledger.reserve(lock(2, 10)), Err(Error::Taken(1)));
    assert!(ledger.advance(1, Stage::Closed(End::Rejected), None, NOW));
    // El pedido repetido sigue sin repetirse, aunque la restricción haya terminado.
    assert_eq!(ledger.reserve(lock(1, 10)), Err(Error::Repeated(1)));
    assert_eq!(ledger.reserve(lock(2, 10)), Ok(4));
}

#[test]
fn unreliable_orders_are_refused_before_touching_the_channel() {
    let mut ledger = Ledger::default();
    type InvalidOrder = (fn(&mut Order), Error);
    let edits: [InvalidOrder; 6] = [
        (|o| o.at = 0, Error::Clock),
        (|o| o.due = Some(NOW + 599), Error::Invalid),
        (|o| o.due = Some(NOW + MAX_MINUTES * 60 + 1), Error::Invalid),
        (|o| o.due = Some(i64::MIN), Error::Invalid),
        (|o| o.after = FREE, Error::Invalid),
        (|o| o.after = Value::Slow(5), Error::Invalid),
    ];
    for (edit, expected) in edits {
        let mut order = lock(1, 10);
        edit(&mut order);
        assert_eq!(ledger.reserve(order), Err(expected));
    }
    assert!(ledger.entries().1.is_empty());
    let mut endless = lock(1, 10);
    endless.due = None;
    assert_eq!(ledger.reserve(endless), Ok(1));
}

#[test]
fn only_an_untouched_channel_is_restored() {
    let mut ledger = Ledger::default();
    ledger.reserve(lock(1, 10)).unwrap();
    let entry = *ledger.find(1).unwrap();
    let edited = Value::Access {
        allow: 0b10,
        deny: 0b100,
        present: true,
    };
    let emptied = Value::Access {
        allow: 0,
        deny: 0,
        present: true,
    };
    for (current, step) in [
        (Some(SHUT), Step::Restore),
        (Some(FREE), Step::Close(End::Restored)),
        (Some(emptied), Step::Close(End::Restored)),
        (Some(edited), Step::Review(Why::Changed)),
        (Some(Value::Slow(3)), Step::Review(Why::Changed)),
        (None, Step::Close(End::Gone)),
    ] {
        assert_eq!(entry.settle(current), step);
    }
}

#[test]
fn stages_only_move_forward_and_a_closed_one_stays_closed() {
    let mut ledger = Ledger::default();
    ledger.reserve(lock(1, 10)).unwrap();
    assert!(!ledger.advance(1, Stage::Lifting, None, NOW));
    assert!(!ledger.advance(1, Stage::Active, None, 0));
    assert!(ledger.advance(1, Stage::Active, Some(7), NOW));
    assert!(ledger.advance(1, Stage::Lifting, None, NOW + 1));
    // Una segunda parte no puede deshacerla a la vez.
    assert!(!ledger.advance(1, Stage::Lifting, None, NOW + 1));
    assert!(ledger.advance(1, Stage::Review(Why::Refused), None, NOW + 2));
    assert!(ledger.advance(1, Stage::Lifting, Some(8), NOW + 3));
    assert!(ledger.advance(1, Stage::Closed(End::Restored), Some(8), NOW + 4));
    for next in [Stage::Active, Stage::Lifting, Stage::Closed(End::Kept)] {
        assert!(!ledger.advance(1, next, None, NOW + 5));
    }
}

#[test]
fn expiry_never_forgets_an_open_restriction() {
    let mut ledger = Ledger::default();
    for (event, channel) in [(1, 10), (2, 11), (3, 12)] {
        ledger.reserve(lock(event, channel)).unwrap();
        ledger.advance(event as u32, Stage::Active, None, NOW);
    }
    ledger.reserve(lock(4, 13)).unwrap();
    ledger.advance(1, Stage::Closed(End::Kept), Some(7), NOW);
    ledger.advance(2, Stage::Review(Why::Changed), None, NOW);
    assert_eq!(ledger.due(NOW + 3599).len(), 0);
    let due: Vec<_> = ledger.due(NOW + 3600).iter().map(|e| e.id).collect();
    assert_eq!(due, [3]);
    let open: Vec<_> = ledger.open().iter().map(|e| e.id).collect();
    assert_eq!(open, [2, 3, 4]);
    assert!(!ledger.expire(NOW + STALE));
    assert!(ledger.expire(NOW + STALE + 1));
    assert!(ledger.find(4).unwrap().stage == Stage::Unconfirmed);
    assert!(ledger.expire(NOW + RETENTION));
    let left: Vec<_> = ledger.entries().1.iter().map(|e| e.id).collect();
    assert_eq!(left, [2, 3, 4]);
    assert!(!ledger.expire(-1));
}

#[test]
fn a_restart_retries_what_was_in_progress_and_rejects_inconsistent_data() {
    let mut ledger = Ledger::default();
    ledger.reserve(lock(1, 10)).unwrap();
    ledger.reserve(lock(2, 11)).unwrap();
    ledger.advance(2, Stage::Active, None, NOW);
    ledger.advance(2, Stage::Lifting, None, NOW);
    let (last, entries) = ledger.entries();
    let entries = entries.to_vec();
    let again = Ledger::restore(last, entries.clone()).ok().unwrap();
    assert!(again.find(1).unwrap().stage == Stage::Unconfirmed);
    // Se vuelve a comparar el canal antes de repetirlo.
    assert!(again.find(2).unwrap().stage == Stage::Active);
    assert_eq!(again.due(NOW + 3600).len(), 2);

    let edits: [fn(&mut Vec<Entry>); 6] = [
        |all| all[0].id = 0,
        |all| all[1].id = 1,
        |all| all[1].id = 3,
        |all| all[0].changed = 0,
        |all| all[1].order.channel = 10,
        |all| all[0].order.after = FREE,
    ];
    for edit in edits {
        let mut entries = entries.clone();
        edit(&mut entries);
        assert!(Ledger::restore(last, entries).is_err());
    }
}

#[test]
fn a_full_ledger_replaces_only_finished_ones() {
    let mut ledger = Ledger::default();
    for event in 1..=MAX_ENTRIES as u64 {
        ledger.reserve(lock(event, event)).unwrap();
    }
    assert_eq!(ledger.reserve(lock(9999, 9999)), Err(Error::Full));
    ledger.advance(5, Stage::Closed(End::Rejected), None, NOW);
    assert_eq!(ledger.reserve(lock(9999, 9999)), Ok(501));
    assert!(ledger.find(5).is_none() && ledger.find(1).is_some());
}

#[test]
fn its_own_changes_are_recognized_for_a_while() {
    let mut ledger = Ledger::default();
    ledger.reserve(lock(1, 10)).unwrap();
    ledger.reserve(slow(2, 11)).unwrap();
    ledger.advance(1, Stage::Active, None, NOW);
    assert!(ledger.explains(10, NOW + 99_999));
    assert!(!ledger.explains(11, NOW) && !ledger.explains(12, NOW));
    ledger.advance(1, Stage::Closed(End::Restored), None, NOW + 60);
    assert!(ledger.explains(10, NOW + 60 + STALE - 1));
    assert!(!ledger.explains(10, NOW + 60 + STALE));
}
