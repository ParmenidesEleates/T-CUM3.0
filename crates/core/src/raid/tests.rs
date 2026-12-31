// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

const START: i64 = 1_800_000_000_000;
const OLD: Option<i64> = Some(1_500_000_000_000);
const RULES: Rules = Rules {
    enabled: true,
    joins: 5,
    seconds: 60,
};

/// Ingresos separados por un segundo. Devuelve los avisos.
fn wave(detector: &mut Detector, from: i64, count: i64, created: Option<i64>) -> Vec<Signal> {
    (0..count)
        .filter_map(|n| detector.observe(Some(from + n * 1000), created, RULES))
        .collect()
}

#[test]
fn a_wave_is_reported_once_with_its_grade() {
    let mut detector = Detector::default();
    let signals = wave(&mut detector, START, 40, OLD);
    assert_eq!(
        signals,
        [Signal {
            joins: 5,
            young: 0,
            grade: Grade::Possible
        }]
    );
    let mut detector = Detector::default();
    let signals = wave(&mut detector, START, 40, Some(START - 1000));
    assert_eq!((signals.len(), signals[0].young), (1, 5));
    assert_eq!(signals[0].grade, Grade::Probable);
    // Vuelve a pasar antes de una hora y, mucho después, empieza de nuevo.
    let again = wave(&mut detector, START + 30 * 60_000, 10, OLD);
    assert_eq!(again[0].grade, Grade::Repeated);
    let later = wave(&mut detector, START + 5 * HOUR, 10, OLD);
    assert_eq!(later[0].grade, Grade::Possible);
}

#[test]
fn slow_arrivals_and_repeated_events_do_not_look_like_a_wave() {
    let mut detector = Detector::default();
    for n in 0..50 {
        let at = Some(START + n * 15_000);
        assert_eq!(detector.observe(at, OLD, RULES), None);
        // La plataforma repite avisos al reanudar una sesión.
        assert_eq!(detector.observe(at, OLD, RULES), None);
    }
    assert_eq!(detector.counts(START + 49 * 15_000, RULES).joins, 4);
}

#[test]
fn late_events_are_counted_in_their_own_time() {
    let mut detector = Detector::default();
    detector.observe(Some(START), OLD, RULES);
    for n in 1..20 {
        assert_eq!(
            detector.observe(Some(START - 600_000 - n), OLD, RULES),
            None
        );
    }
    let counts = detector.counts(START, RULES);
    assert_eq!((counts.joins, counts.hour), (1, 20));
}

#[test]
fn missing_data_is_distinguished_from_silence() {
    let mut detector = Detector::default();
    for joined in [None, Some(0), Some(-5)] {
        assert_eq!(detector.observe(joined, None, RULES), None);
    }
    let counts = detector.counts(START, RULES);
    assert_eq!((counts.undated, counts.joins), (3, 0));
    // Sin fecha de creación no se supone que la cuenta sea nueva.
    detector.observe(Some(START), None, RULES);
    assert_eq!(detector.counts(START, RULES).young, 0);
}

#[test]
fn while_disabled_it_counts_but_never_reports() {
    let mut detector = Detector::default();
    let off = Rules {
        enabled: false,
        ..RULES
    };
    for n in 0..30 {
        assert_eq!(detector.observe(Some(START + n), OLD, off), None);
    }
    assert_eq!(detector.counts(START + 30, off).joins, 30);
}

#[test]
fn totals_cover_a_day_with_bounded_memory() {
    let mut detector = Detector::default();
    for hour in 0..30 {
        wave(&mut detector, START + hour * HOUR, 3, OLD);
    }
    let now = START + 29 * HOUR + 5000;
    let counts = detector.counts(now, RULES);
    assert_eq!((counts.hour, counts.day), (3, 72));
    for n in 0..5000 {
        detector.observe(Some(now + n), OLD, RULES);
    }
    assert!(detector.recent.len() <= MAX_RECENT);
}

#[test]
fn thresholds_have_limits() {
    assert!(Rules::default().valid() && !Rules::default().enabled);
    for (joins, seconds, valid) in [
        (3, 10, true),
        (500, 600, true),
        (2, 60, false),
        (501, 60, false),
        (10, 9, false),
        (10, 601, false),
    ] {
        let rules = Rules {
            enabled: true,
            joins,
            seconds,
        };
        assert_eq!(rules.valid(), valid);
    }
}
