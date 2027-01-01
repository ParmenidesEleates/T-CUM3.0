// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

fn zone(text: &str) -> Zone {
    Zone::parse(text).unwrap()
}

fn at(zone_name: &str, date: &str, clock: &str) -> Result<Instants, ZoneError> {
    zone(zone_name).instants(date, clock)
}

fn unix(date: &str, clock: &str) -> i64 {
    match at("Z", date, clock).unwrap() {
        Instants::One(unix) => unix,
        Instants::Two(..) => panic!("UTC no se repite"),
    }
}

fn read(zone_name: &str, unix: i64) -> (String, i64) {
    let r = zone(zone_name).read(unix).unwrap();
    let text = format!(
        "{}-{:02}-{:02} {:02}:{:02}",
        r.year, r.month, r.day, r.hour, r.minute
    );
    (text, r.offset / HOUR)
}

#[test]
fn every_day_returns_to_its_own_date() {
    let first = parse_date("1970-01-01").unwrap();
    let last = parse_date("9999-12-31").unwrap();
    for days in (first..=last).step_by(13) {
        let (year, month, day) = civil(days);
        let text = format!("{year:04}-{month:02}-{day:02}");
        assert_eq!(parse_date(&text), Some(days), "{text}");
    }
    assert_eq!(civil(unix("2028-02-29", "00:00") / DAY), (2028, 2, 29));
}

#[test]
fn the_clock_changes_on_the_published_dates() {
    for (place, before, after, offsets) in [
        // Madrid 2027: 28 de marzo y 31 de octubre, a la 01:00 UTC.
        ("madrid", "2027-03-28 00:59", "2027-03-28 01:00", (1, 2)),
        ("madrid", "2027-10-31 00:59", "2027-10-31 01:00", (2, 1)),
        // Nueva York 2027: 14 de marzo y 7 de noviembre.
        (
            "nueva-york",
            "2027-03-14 06:59",
            "2027-03-14 07:00",
            (-5, -4),
        ),
        (
            "nueva-york",
            "2027-11-07 05:59",
            "2027-11-07 06:00",
            (-4, -5),
        ),
        (
            "los-angeles",
            "2028-03-12 09:59",
            "2028-03-12 10:00",
            (-8, -7),
        ),
        (
            "los-angeles",
            "2028-11-05 08:59",
            "2028-11-05 09:00",
            (-7, -8),
        ),
        ("madrid", "2024-03-31 00:59", "2024-03-31 01:00", (1, 2)),
        (
            "nueva-york",
            "2026-03-08 06:59",
            "2026-03-08 07:00",
            (-5, -4),
        ),
        (
            "argentina",
            "2027-03-28 00:59",
            "2027-10-31 01:00",
            (-3, -3),
        ),
    ] {
        let instant = |text: &str| {
            let (date, clock) = text.split_once(' ').unwrap();
            unix(date, clock)
        };
        let found = (
            read(place, instant(before)).1,
            read(place, instant(after)).1,
        );
        assert_eq!(found, offsets, "{place} {before}");
    }
}

#[test]
fn missing_and_repeated_hours_are_told_apart() {
    for (place, date, clock) in [
        ("madrid", "2027-03-28", "02:00"),
        ("madrid", "2027-03-28", "02:59"),
        ("nueva-york", "2027-03-14", "02:30"),
    ] {
        assert_eq!(at(place, date, clock), Err(ZoneError::Missing), "{place}");
    }
    let first = unix("2027-10-31", "00:30");
    let twice = Ok(Instants::Two(first, first + HOUR));
    assert_eq!(at("madrid", "2027-10-31", "02:30"), twice);
    let first = unix("2027-11-07", "05:30");
    let twice = Ok(Instants::Two(first, first + HOUR));
    assert_eq!(at("nueva-york", "2027-11-07", "01:30"), twice);
    for (place, date, clock, expected) in [
        ("madrid", "2027-03-28", "01:59", "00:59"),
        ("madrid", "2027-03-28", "03:00", "01:00"),
        ("madrid", "2027-10-31", "03:00", "02:00"),
        ("nueva-york", "2027-11-07", "02:00", "07:00"),
        ("madrid", "2027-07-01", "12:00", "10:00"),
    ] {
        let expected = Ok(Instants::One(unix(date, expected)));
        assert_eq!(at(place, date, clock), expected, "{place} {date} {clock}");
    }
}

#[test]
fn years_without_reviewed_rules_get_no_answer() {
    for place in &PLACES {
        for date in ["2023-12-31", "2029-01-01", "2040-07-01"] {
            let asked = at(place.key, date, "12:00");
            assert_eq!(asked, Err(ZoneError::Unreviewed), "{}", place.key);
            let unix = unix(date, "12:00");
            let read = zone(place.key).read(unix);
            assert_eq!(read, Err(ZoneError::Unreviewed), "{}", place.key);
        }
        for date in ["2024-01-01", "2028-12-31"] {
            assert!(at(place.key, date, "12:00").is_ok(), "{}", place.key);
        }
    }
    // Un desplazamiento no depende de ninguna ley.
    let far = unix("2040-07-01", "12:00");
    assert_eq!(read("+05:30", far).0, "2040-07-01 17:30");
    assert_eq!(zone("-03:00").read(0), Err(ZoneError::OutOfRange));
}

#[test]
fn zones_are_read_by_name_or_offset_only() {
    for text in [
        "Argentina",
        " nueva york ",
        "Ciudad de México",
        "JAPÓN",
        "Z",
        "-03:30",
    ] {
        assert!(Zone::parse(text).is_some(), "{text}");
    }
    for text in ["", "chile", "-3", "+15:00", "UTC-3", "-00:00"] {
        assert!(Zone::parse(text).is_none(), "{text}");
    }
    assert_eq!(at("Z", "2027-02-29", "10:00"), Err(ZoneError::Date));
    assert_eq!(at("Z", "2027-02-28", "24:00"), Err(ZoneError::Clock));
}
