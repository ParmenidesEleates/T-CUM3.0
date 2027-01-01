// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use std::time::{Duration, Instant};

fn shown(text: &str) -> String {
    display(calculate(text).unwrap(), DIGITS)
}

#[test]
fn operations_follow_the_usual_order() {
    for (text, expected) in [
        ("2+3*4", "14"),
        ("(2 + 3) × 4", "20"),
        ("-2^2", "-4"),
        ("(-2)^2", "4"),
        ("2^3^2", "512"),
        ("2^-1", "0,5"),
        ("10 - 4 - 3", "3"),
        ("7 % 4", "3"),
        ("1,5 + 1.5", "3"),
        (",5 + 5.", "5,5"),
        ("0,1 + 0,2", "0,3"),
        ("0,3 - 0,1 - 0,2", "0"),
        ("1/3", "0,333333333333333"),
        ("(1/3)*3", "1"),
        ("2 - -2", "4"),
        ("0/5", "0"),
        ("0 * 3", "0"),
        ("4^0,5", "2"),
        ("999999999999999 + 1", "1000000000000000"),
        ("123456789012345,5", "123456789012346"),
    ] {
        assert_eq!(shown(text), expected, "{text}");
    }
}

#[test]
fn mistakes_say_where_they_are() {
    for (text, expected) in [
        ("", CalcError::Empty),
        ("   ", CalcError::Empty),
        ("2+", CalcError::Unfinished),
        ("(2", CalcError::Unfinished),
        ("2)", CalcError::Unexpected(2)),
        ("2 2", CalcError::Unexpected(3)),
        ("1e5", CalcError::Unexpected(2)),
        ("1.000,5", CalcError::Unexpected(6)),
        ("2 + casa", CalcError::Unexpected(5)),
        (".", CalcError::Unexpected(1)),
        ("()", CalcError::Unexpected(2)),
        ("5/0", CalcError::DivisionByZero),
        ("5 % (1-1)", CalcError::DivisionByZero),
        ("5/(0,3-0,1-0,2)", CalcError::DivisionByZero),
        ("0^-1", CalcError::DivisionByZero),
        ("0^0", CalcError::Undefined),
        ("(-8)^0,5", CalcError::Undefined),
    ] {
        assert_eq!(calculate(text), Err(expected), "{text}");
    }
}

#[test]
fn huge_nested_or_extreme_expressions_end_quickly_with_a_reason() {
    let started = Instant::now();
    let nested = format!("{}1{}", "(".repeat(90), ")".repeat(90));
    for (text, expected) in [
        ("9".repeat(1_000_000), CalcError::TooLong),
        ("(".repeat(200), CalcError::TooDeep),
        (nested, CalcError::TooDeep),
        ("-".repeat(200), CalcError::TooDeep),
        (format!("2{}", "^2".repeat(99)), CalcError::TooDeep),
        ("9".repeat(200), CalcError::TooLarge),
        ("9^9^9^9^9".into(), CalcError::TooLarge),
        ("10^15*10".into(), CalcError::TooLarge),
        ("2^99999999".into(), CalcError::TooLarge),
        ("0,1^99999".into(), CalcError::TooSmall),
        (format!("0,{}1", "0".repeat(190)), CalcError::TooSmall),
    ] {
        assert_eq!(calculate(&text), Err(expected), "{text:.20}");
    }
    // El límite admite una profundidad razonable.
    let deep = format!("{}1{}", "(".repeat(MAX_DEPTH), ")".repeat(MAX_DEPTH));
    assert_eq!(calculate(&deep), Ok(1.0));
    assert!(started.elapsed() < Duration::from_secs(1));
}

#[test]
fn numbers_are_written_without_scientific_notation() {
    for (value, digits, expected) in [
        (-0.0, 15, "0"),
        (1e15, 15, "1000000000000000"),
        (0.000_000_621_371, 6, "0,000000621371"),
        (1234.5678, 6, "1234,57"),
        (-0.125, 15, "-0,125"),
        (99.999_99, 3, "100"),
        (123_456.7, 3, "123457"),
    ] {
        assert_eq!(display(value, digits), expected, "{value}");
    }
}

#[test]
fn a_rounded_result_is_recognized() {
    for (text, rounded) in [
        ("1/3", true),
        ("-2/3", true),
        ("123456789012345,5", true),
        ("0,1+0,2", false),
        ("1/8", false),
        ("3,14159265358979", false),
        ("10^15", false),
        ("0", false),
    ] {
        assert_eq!(is_rounded(calculate(text).unwrap(), 15), rounded, "{text}");
    }
}
