// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

const NOW: i64 = 1_800_000_000;
const MOD: u64 = 7;

fn act(event: u64, at: i64) -> Act {
    Act {
        event,
        kind: Kind::Timeout,
        target: Some(100 + event),
        author: MOD,
        channel: 5,
        at,
    }
}

fn active() -> History {
    let mut history = History::default();
    let rules = Rules {
        enabled: true,
        ..Rules::default()
    };
    history.configure(rules).unwrap();
    history
}

fn done(history: &mut History, event: u64, at: i64) -> u32 {
    let Ok(Reserved::New(id)) = history.reserve(act(event, at), Reason::Spam) else {
        panic!("sin reserva")
    };
    assert!(history.settle(id, Outcome::Done));
    id
}

fn reload(history: &History) -> Result<History, Error> {
    let (last, cases) = history.entries();
    History::restore(history.rules().clone(), last, cases.to_vec())
}

#[test]
fn it_starts_off_and_skips_what_is_excluded() {
    let mut history = History::default();
    let skipped = Ok(Reserved::Skipped);
    assert!(history.reserve(act(1, NOW), Reason::Spam) == skipped);
    let mut rules = active().rules().clone();
    rules.ignored = vec![Kind::Timeout];
    history.configure(rules.clone()).unwrap();
    assert!(history.reserve(act(1, NOW), Reason::Spam) == skipped);
    rules.ignored.clear();
    rules.excluded = vec![5];
    history.configure(rules).unwrap();
    assert!(history.reserve(act(1, NOW), Reason::Spam) == skipped);
    assert!(history.entries().1.is_empty());
}

#[test]
fn repeating_an_event_gives_the_same_case() {
    let mut history = active();
    let id = done(&mut history, 1, NOW);
    let again = history.reserve(act(1, NOW + 5), Reason::Other);
    assert!(again == Ok(Reserved::Repeated(id)));
    assert_eq!(history.entries().1.len(), 1);
    // También si se apagó después.
    history.configure(Rules::default()).unwrap();
    assert!(history.reserve(act(1, NOW), Reason::Other) == Ok(Reserved::Repeated(id)));
}

#[test]
fn an_interrupted_action_needs_review_and_a_known_result_is_kept() {
    let mut history = active();
    let Ok(Reserved::New(id)) = history.reserve(act(1, NOW), Reason::Spam) else {
        panic!()
    };
    assert_eq!(history.resolve(id, NOW), Err(Error::Pending));
    let mut history = reload(&history).unwrap();
    let outcome = |history: &History| history.find(id, NOW).unwrap().outcome;
    assert_eq!(outcome(&history), Outcome::Uncertain);
    assert!(!history.settle(id, Outcome::Failed));
    let fix = Correction::Outcome(Outcome::Done);
    history.rectify(id, MOD, fix, NOW).unwrap();
    assert_eq!(outcome(&history), Outcome::Done);
    let changes = &history.find(id, NOW).unwrap().changes;
    assert!(changes[0].previous == Previous::Outcome(Outcome::Uncertain));
    let back = Correction::Outcome(Outcome::Pending);
    assert_eq!(history.rectify(id, MOD, back, NOW), Err(Error::Invalid));
}

#[test]
fn cases_expire_and_numbers_are_never_reused() {
    let mut history = active();
    let first = done(&mut history, 1, NOW);
    let second = done(&mut history, 2, NOW + DAY);
    history.link(first, second, NOW + DAY).unwrap();
    let end = NOW + i64::from(DEFAULT_DAYS) * DAY;
    assert!(history.find(first, end - 1).is_some());
    // Deja de verse aunque falte retirarlo.
    assert!(history.find(first, end).is_none());
    assert_eq!(history.search(Filter::default(), end).count(), 1);
    assert_eq!(history.annotate(first, MOD, "x", end), Err(Error::Unknown));
    assert!(history.expire(end) && !history.expire(end));
    assert!(history.find(second, end).unwrap().links.is_empty());
    assert!(history.expire(end + DAY));
    let mut history = reload(&history).unwrap();
    assert_eq!(done(&mut history, 3, end + DAY), 3);
}

#[test]
fn a_shorter_term_reaches_older_cases() {
    let mut history = active();
    let id = done(&mut history, 1, NOW);
    let mut rules = history.rules().clone();
    rules.days = MIN_DAYS;
    history.configure(rules.clone()).unwrap();
    assert!(history.find(id, NOW + 7 * DAY).is_none());
    for days in [0, MIN_DAYS - 1, MAX_DAYS + 1] {
        rules.days = days;
        assert_eq!(history.configure(rules.clone()), Err(Error::Invalid));
    }
}

#[test]
fn without_a_clock_nothing_is_recorded_shown_or_lost() {
    let mut history = active();
    assert!(history.reserve(act(9, 0), Reason::Spam) == Err(Error::Clock));
    let id = done(&mut history, 1, NOW);
    assert!(!history.expire(0));
    assert!(history.find(id, 0).is_none());
    assert_eq!(history.annotate(id, MOD, "x", 0), Err(Error::Clock));
}

#[test]
fn a_full_record_drops_only_resolved_cases() {
    let mut history = active();
    for event in 1..=MAX_CASES as u64 {
        done(&mut history, event, NOW);
    }
    let extra = act(9999, NOW);
    assert!(history.reserve(extra, Reason::Spam) == Err(Error::Full));
    history.link(1, 3, NOW).unwrap();
    history.resolve(3, NOW).unwrap();
    assert!(matches!(
        history.reserve(extra, Reason::Spam),
        Ok(Reserved::New(_))
    ));
    assert!(history.find(3, NOW).is_none() && history.find(1, NOW).is_some());
    assert!(history.find(1, NOW).unwrap().links.is_empty());
    assert!(reload(&history).is_ok());
}

#[test]
fn a_resolved_case_only_admits_traceable_corrections() {
    let mut history = active();
    let id = done(&mut history, 1, NOW);
    let other = done(&mut history, 2, NOW);
    history.annotate(id, MOD, "contexto", NOW).unwrap();
    assert_eq!(
        history.classify(id, MOD, Reason::Spam, NOW),
        Err(Error::Same)
    );
    history.classify(id, MOD, Reason::Content, NOW).unwrap();
    history.resolve(id, NOW).unwrap();
    let closed = Err(Error::Resolved);
    assert_eq!(history.annotate(id, MOD, "x", NOW), closed);
    assert_eq!(history.classify(id, MOD, Reason::Other, NOW), closed);
    assert_eq!(history.link(other, id, NOW), closed);
    assert_eq!(history.resolve(id, NOW), closed);
    let fix = Correction::Reason(Reason::Other);
    history.rectify(id, 8, fix, NOW + 1).unwrap();
    let case = history.find(id, NOW + 1).unwrap();
    assert_eq!(case.reason, Reason::Other);
    assert!(case.changes[1].previous == Previous::Reason(Reason::Content));
    assert_eq!(case.changes[1].author, 8);
    // Un vínculo rechazado no queda a medias.
    assert!(history.find(other, NOW).unwrap().links.is_empty());
}

#[test]
fn limits_apply_to_text_links_and_searches() {
    let mut history = active();
    let id = done(&mut history, 1, NOW);
    for text in [String::new(), " \n".into(), "🎂".repeat(MAX_TEXT / 2 + 1)] {
        assert_eq!(history.annotate(id, MOD, &text, NOW), Err(Error::Invalid));
    }
    for _ in 0..MAX_NOTES {
        history.annotate(id, MOD, "nota", NOW).unwrap();
    }
    assert_eq!(history.annotate(id, MOD, "nota", NOW), Err(Error::Full));
    assert_eq!(history.link(id, id, NOW), Err(Error::Invalid));
    assert_eq!(history.link(id, 99, NOW), Err(Error::Unknown));
    for event in 2..=MAX_LINKS as u64 + 2 {
        let other = done(&mut history, event, NOW);
        let expected = if event <= MAX_LINKS as u64 + 1 {
            Ok(())
        } else {
            Err(Error::Full)
        };
        assert_eq!(history.link(id, other, NOW), expected);
    }
    history.resolve(2, NOW).unwrap();
    let count = |filter| history.search(filter, NOW).count();
    let filter = Filter::default();
    assert_eq!(count(filter), 7);
    assert_eq!(
        count(Filter {
            open_only: true,
            ..filter
        }),
        6
    );
    assert_eq!(
        count(Filter {
            target: Some(101),
            ..filter
        }),
        1
    );
    assert_eq!(
        count(Filter {
            kind: Some(Kind::Ban),
            ..filter
        }),
        0
    );
    assert_eq!(
        count(Filter {
            author: Some(8),
            ..filter
        }),
        0
    );
    let newest = history.search(filter, NOW).next().unwrap();
    assert_eq!(newest.id, 7);
}

#[test]
fn damaged_records_are_rejected() {
    let mut history = active();
    done(&mut history, 1, NOW);
    done(&mut history, 2, NOW);
    let (last, cases) = history.entries();
    let check = |last: u32, edit: &dyn Fn(&mut Vec<Case>)| {
        let mut cases = cases.to_vec();
        edit(&mut cases);
        History::restore(Rules::default(), last, cases).is_ok()
    };
    assert!(check(last, &|_| {}));
    assert!(!check(1, &|_| {}));
    assert!(!check(last, &|cases| cases.reverse()));
    assert!(!check(last, &|cases| cases[1].act.event = 1));
    assert!(!check(last, &|cases| cases[0].id = 0));
    assert!(!check(last, &|cases| cases[0].act.at = 0));
    assert!(!check(last, &|cases| cases[0].links = vec![1]));
    assert!(!check(last, &|cases| cases[0].links = vec![2, 2]));
}
