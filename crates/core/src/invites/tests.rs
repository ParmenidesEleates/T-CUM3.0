// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

const NOW: i64 = 1_800_000_000;

fn list(entries: &[(&str, u64, u64)]) -> Snapshot {
    let uses = |&(code, now, max): &(&str, u64, u64)| (code.to_owned(), Uses { now, max });
    entries.iter().map(uses).collect()
}

fn code(origin: &Origin) -> &str {
    match origin {
        Origin::Code(code) => code,
        Origin::Unknown => "?",
    }
}

fn ready(entries: &[(&str, u64, u64)]) -> Tracker {
    let mut tracker = Tracker::default();
    let survey = tracker.survey();
    assert!(tracker.surveyed(survey, list(entries)));
    tracker
}

/// Una entrada sin otra de por medio.
fn join(tracker: &mut Tracker, after: Option<Snapshot>) -> String {
    let arrival = tracker.arrive();
    code(&tracker.settle(arrival, after)).to_owned()
}

#[test]
fn a_lone_arrival_is_attributed_to_the_only_invite_that_grew() {
    let mut tracker = ready(&[("a", 1, 10), ("b", 5, 0)]);
    assert_eq!(
        join(&mut tracker, Some(list(&[("a", 2, 10), ("b", 5, 0)]))),
        "a"
    );
    // Una que no existía antes empezó en cero.
    let after = list(&[("a", 2, 10), ("b", 5, 0), ("c", 1, 1)]);
    assert_eq!(join(&mut tracker, Some(after)), "c");
    // Otra borrada con usos de sobra no confunde.
    assert_eq!(
        join(&mut tracker, Some(list(&[("b", 6, 0), ("c", 1, 1)]))),
        "b"
    );
}

#[test]
fn anything_ambiguous_is_unknown() {
    let before = [("a", 1, 10), ("b", 5, 0), ("c", 0, 1)];
    for (after, why) in [
        (list(&before), "ninguna creció"),
        (
            list(&[("a", 2, 10), ("b", 6, 0), ("c", 0, 1)]),
            "dos crecieron",
        ),
        (
            list(&[("a", 3, 10), ("b", 5, 0), ("c", 0, 1)]),
            "creció dos veces",
        ),
        (
            list(&[("a", 0, 10), ("b", 5, 0), ("c", 0, 1)]),
            "retrocedió",
        ),
        (
            list(&[("a", 1, 10), ("b", 5, 0)]),
            "pudo gastar su último uso",
        ),
        (
            list(&[("a", 2, 10), ("b", 5, 0)]),
            "pudo ser cualquiera de las dos",
        ),
    ] {
        assert_eq!(join(&mut ready(&before), Some(after)), "?", "{why}");
    }
    assert_eq!(join(&mut ready(&before), None), "?");
    assert_eq!(join(&mut Tracker::default(), Some(list(&before))), "?");
}

#[test]
fn two_arrivals_at_once_are_both_unknown() {
    let mut tracker = ready(&[("a", 1, 0), ("b", 1, 0)]);
    let (one, two) = (tracker.arrive(), tracker.arrive());
    let first = tracker.settle(one, Some(list(&[("a", 2, 0), ("b", 1, 0)])));
    let second = tracker.settle(two, Some(list(&[("a", 2, 0), ("b", 2, 0)])));
    assert_eq!((code(&first), code(&second)), ("?", "?"));
    // La siguiente tampoco tiene una lista confiable para comparar. Después se recupera.
    let after = |a| Some(list(&[("a", a, 0), ("b", 2, 0)]));
    assert_eq!(join(&mut tracker, after(3)), "?");
    assert_eq!(join(&mut tracker, after(4)), "a");
}

#[test]
fn a_cut_discards_what_was_known_and_what_was_in_progress() {
    let (before, after) = (list(&[("a", 1, 0)]), list(&[("a", 2, 0)]));
    let mut tracker = ready(&[("a", 1, 0)]);
    let arrival = tracker.arrive();
    tracker.reset();
    assert_eq!(code(&tracker.settle(arrival, Some(after.clone()))), "?");
    let mut tracker = ready(&[("a", 1, 0)]);
    tracker.reset();
    assert_eq!(join(&mut tracker, Some(after)), "?");
    // Una consulta que empezó antes del corte o de una entrada no sirve.
    let survey = tracker.survey();
    tracker.reset();
    assert!(!tracker.surveyed(survey, before.clone()));
    let survey = tracker.survey();
    let _arrival = tracker.arrive();
    assert!(!tracker.surveyed(survey, before));
}

#[test]
fn totals_never_say_who_and_start_again_when_turned_on() {
    let mut invites = Invites::default();
    let id = invites.add("propia".into(), 7, NOW, 3600, 5).unwrap();
    let own = Origin::Code("propia".into());
    assert!(!invites.count(&own) && invites.counts().is_none());
    invites.track(Some(NOW));
    for origin in [&own, &own, &Origin::Code("ajena".into()), &Origin::Unknown] {
        assert!(invites.count(origin));
    }
    invites.track(Some(NOW + 5));
    let counts = invites.counts().unwrap();
    assert_eq!((counts.since, counts.others, counts.unknown), (NOW, 1, 1));
    assert_eq!(invites.find(id).unwrap().joins, 2);
    invites.track(None);
    assert_eq!(invites.find(id).unwrap().joins, 0);
}

#[test]
fn limits_hold_when_adding_and_when_reading_a_file() {
    let mut invites = Invites::default();
    for (code, age, uses) in [
        ("", 60, 1),
        ("a/b", 60, 1),
        ("a", 0, 1),
        ("a", MAX_AGE + 1, 1),
        ("a", 60, 0),
        ("a", 60, 101),
    ] {
        let added = invites.add(code.into(), 7, NOW, age, uses);
        assert_eq!(added, Err(Error::Invalid), "{code}");
    }
    for index in 0..MAX_ENTRIES {
        invites.add(format!("c{index}"), 7, NOW, 60, 1).unwrap();
    }
    assert_eq!(
        invites.add("c0".into(), 7, NOW + 60, 60, 1),
        Err(Error::Invalid)
    );
    assert_eq!(invites.add("z".into(), 7, NOW, 60, 1), Err(Error::Full));
    // Una vencida deja su lugar.
    assert_eq!(invites.add("z".into(), 7, NOW + 60, 60, 1), Ok(51));
    assert_eq!(invites.entries().len(), MAX_ENTRIES);
    let entries = invites.entries().to_vec();
    assert!(Invites::restore(51, entries.clone(), None).is_ok());
    assert!(Invites::restore(50, entries.clone(), None).is_err());
    assert!(Invites::restore(51, [entries.clone(), entries].concat(), None).is_err());
    assert!(!invites.expire(NOW + 60) && invites.expire(NOW + 60 + KEPT));
    assert_eq!(invites.entries().len(), 1);
}
