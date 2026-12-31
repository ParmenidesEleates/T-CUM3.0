// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

fn unix(date: &str, clock: &str, offset: &str) -> Result<u64, TimeError> {
    EventTime::parse(date, clock, offset).map(EventTime::unix)
}

#[test]
fn known_instants_match_their_unix_seconds() {
    for (date, clock, offset, expected) in [
        ("1970-01-01", "00:00", "Z", 0),
        ("1970-01-01", "05:30", "+05:30", 0),
        ("1970-01-01", "00:01", "+00:00", 60),
        ("2000-02-29", "00:00", "Z", 951_782_400),
        ("2000-03-01", "00:00", "Z", 951_868_800),
        ("2001-09-09", "01:46", "Z", 999_999_960),
        ("2028-02-29", "20:30", "-03:00", 1_835_479_800),
        ("2100-02-28", "00:00", "Z", 4_107_456_000),
        ("2100-03-01", "00:00", "Z", 4_107_542_400),
        ("9999-12-31", "23:59", "Z", 253_402_300_740),
    ] {
        assert_eq!(unix(date, clock, offset), Ok(expected), "{date} {clock}");
    }
}

#[test]
fn every_day_from_1970_to_9999_follows_the_previous_one() {
    let mut expected = 0;
    for year in 1970..=9999 {
        for month in 1..=12 {
            for day in 1..=31 {
                if LocalTime::new(year, month, day, 0).is_none() {
                    continue;
                }
                let date = format!("{year}-{month:02}-{day:02}");
                assert_eq!(parse_date(&date), Some(expected), "{date}");
                expected += 1;
            }
        }
    }
    assert_eq!(expected * DAY, 253_402_300_800);
}

#[test]
fn equivalent_local_times_cross_days_and_years() {
    for (local, utc) in [
        (("2028-01-01", "00:15", "+05:45"), ("2027-12-31", "18:30")),
        (("2027-12-31", "22:00", "-03:30"), ("2028-01-01", "01:30")),
        (("2028-03-01", "01:00", "+14:00"), ("2028-02-29", "11:00")),
        (("2028-02-28", "23:59", "-12:00"), ("2028-02-29", "11:59")),
        (("2100-03-01", "00:00", "+00:01"), ("2100-02-28", "23:59")),
    ] {
        assert_eq!(
            unix(local.0, local.1, local.2),
            unix(utc.0, utc.1, "Z"),
            "{local:?}"
        );
        assert!(unix(utc.0, utc.1, "Z").is_ok());
    }
}

#[test]
fn the_utc_instant_must_stay_in_range() {
    for (date, clock, offset, expected) in [
        ("1970-01-01", "00:00", "+00:01", Err(TimeError::OutOfRange)),
        ("1970-01-01", "13:59", "+14:00", Err(TimeError::OutOfRange)),
        ("1970-01-01", "14:00", "+14:00", Ok(0)),
        ("9999-12-31", "23:59", "-00:01", Err(TimeError::OutOfRange)),
        ("9999-12-31", "12:00", "-12:00", Err(TimeError::OutOfRange)),
        ("9999-12-31", "11:59", "-12:00", Ok(253_402_300_740)),
    ] {
        assert_eq!(unix(date, clock, offset), expected, "{date} {clock}");
    }
}

#[test]
fn dates_must_exist_and_be_canonical() {
    for date in [
        "",
        "1969-12-31",
        "0000-01-01",
        "10000-01-01",
        "2027-02-29",
        "2100-02-29",
        "2028-02-30",
        "2028-04-31",
        "2028-00-01",
        "2028-13-01",
        "2028-01-00",
        "2028-01-32",
        "2028-2-29",
        "28-02-29",
        "2028/02/29",
        "20280229",
        "29-02-2028",
        " 2028-02-29",
        "2028-02-29 ",
        "2028-02-29\n",
        "+028-02-29",
        "2028-+2-29",
        "2028-02-2é",
        "２０２８-02-29",
        "2028‐02‐29",
    ] {
        assert_eq!(unix(date, "20:30", "Z"), Err(TimeError::Date), "{date:?}");
    }
}

#[test]
fn clocks_must_be_canonical() {
    for clock in [
        "", "24:00", "23:60", "99:99", "8:30", "08:3", "0830", "08:30:00", "08.30", " 08:30",
        "08:30 ", "+8:30", "08:-1", "08:30Z", "8:30 PM", "٠٨:30",
    ] {
        assert_eq!(
            unix("2028-02-29", clock, "Z"),
            Err(TimeError::Clock),
            "{clock:?}"
        );
    }
}

#[test]
fn offsets_must_be_explicit_and_within_limits() {
    for offset in [
        "",
        "z",
        "UTC",
        "GMT-3",
        "-00:00",
        "+14:01",
        "+15:00",
        "-12:01",
        "-13:00",
        "+05:60",
        "05:30",
        "+5:30",
        "+0530",
        "+05",
        "\u{2212}03:00",
        " +05:30",
        "+05:30 ",
        "Z ",
        "ZZ",
        "++5:30",
        "+",
        "-",
        "America/Lima",
    ] {
        assert_eq!(
            unix("2028-02-29", "20:30", offset),
            Err(TimeError::Offset),
            "{offset:?}"
        );
    }
}

#[test]
fn relative_time_never_overflows() {
    let at = |unix| EventTime { unix };
    for (event, now, expected) in [
        (0, 0, Relative::Now),
        (1, 0, Relative::Future(1)),
        (0, 1, Relative::Past(1)),
        (LAST_UNIX, 0, Relative::Future(LAST_UNIX)),
        (0, u64::MAX, Relative::Past(u64::MAX)),
        (LAST_UNIX, u64::MAX, Relative::Past(u64::MAX - LAST_UNIX)),
    ] {
        assert_eq!(at(event).relative_to(now), expected, "{event} {now}");
    }
}
