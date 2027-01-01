// SPDX-License-Identifier: AGPL-3.0-only
//! Horarios de eventos con desplazamiento explícito. Sin reloj del sistema ni almacenamiento.

use crate::calendar::LocalTime;
use std::cmp::Ordering;

const FIRST_YEAR: u16 = 1970;
const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;
/// 9999-12-31 23:59:59 UTC.
const LAST_UNIX: u64 = 253_402_300_799;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TimeAction {
    Date,
    Countdown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TimeError {
    Date,
    Clock,
    Offset,
    /// Las partes son válidas, pero el instante UTC queda fuera de 1970 a 9999.
    OutOfRange,
}

/// Segundos que separan un evento del instante consultado.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Relative {
    Future(u64),
    Now,
    Past(u64),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EventTime {
    unix: u64,
}

impl EventTime {
    /// Lee `AAAA-MM-DD`, `HH:MM` y `Z` o `±HH:MM`, sin espacios ni variantes.
    pub fn parse(date: &str, clock: &str, offset: &str) -> Result<Self, TimeError> {
        let days = parse_date(date).ok_or(TimeError::Date)?;
        let clock = parse_clock(clock.as_bytes()).ok_or(TimeError::Clock)?;
        let offset = parse_offset(offset).ok_or(TimeError::Offset)?;
        u64::try_from(days * DAY + clock - offset)
            .ok()
            .filter(|unix| *unix <= LAST_UNIX)
            .map(|unix| Self { unix })
            .ok_or(TimeError::OutOfRange)
    }

    /// Segundos Unix, entre 0 y 253402300799.
    pub const fn unix(self) -> u64 {
        self.unix
    }

    pub fn relative_to(self, now: u64) -> Relative {
        match self.unix.cmp(&now) {
            Ordering::Greater => Relative::Future(self.unix - now),
            Ordering::Equal => Relative::Now,
            Ordering::Less => Relative::Past(now - self.unix),
        }
    }
}

/// Días completos desde 1970-01-01.
pub(crate) fn parse_date(text: &str) -> Option<i64> {
    let &[y1, y2, y3, y4, b'-', m1, m2, b'-', d1, d2] = text.as_bytes() else {
        return None;
    };
    let year = u16::from(two_digits(y1, y2)?) * 100 + u16::from(two_digits(y3, y4)?);
    let (month, day) = (two_digits(m1, m2)?, two_digits(d1, d2)?);
    if year < FIRST_YEAR {
        return None;
    }
    let exists = |month, day| LocalTime::new(year.into(), month, day, 0).is_some();
    if !exists(month, day) {
        return None;
    }
    let years = 365 * i64::from(year - FIRST_YEAR) + leap_years_before(year)
        - leap_years_before(FIRST_YEAR);
    let months: i64 = (1..month)
        .map(|month| (28..=31).rev().find(|day| exists(month, *day)))
        .map(|last| last.map_or(0, i64::from))
        .sum();
    Some(years + months + i64::from(day) - 1)
}

/// Años bisiestos desde el año 1, sin contar `year`.
fn leap_years_before(year: u16) -> i64 {
    let last = i64::from(year) - 1;
    last / 4 - last / 100 + last / 400
}

/// Segundos desde la medianoche.
pub(crate) fn parse_clock(text: &[u8]) -> Option<i64> {
    let &[h1, h2, b':', m1, m2] = text else {
        return None;
    };
    let (hour, minute) = (two_digits(h1, h2)?, two_digits(m1, m2)?);
    (hour < 24 && minute < 60).then(|| i64::from(hour) * HOUR + i64::from(minute) * MINUTE)
}

/// Segundos que la hora local adelanta a UTC. `-00:00` es ambiguo y se rechaza.
pub(crate) fn parse_offset(text: &str) -> Option<i64> {
    match text.as_bytes() {
        b"Z" => Some(0),
        [b'+', clock @ ..] => parse_clock(clock).filter(|seconds| *seconds <= 14 * HOUR),
        [b'-', clock @ ..] => parse_clock(clock)
            .filter(|seconds| (1..=12 * HOUR).contains(seconds))
            .map(|seconds| -seconds),
        _ => None,
    }
}

fn two_digits(tens: u8, units: u8) -> Option<u8> {
    (tens.is_ascii_digit() && units.is_ascii_digit()).then(|| (tens - b'0') * 10 + (units - b'0'))
}

#[cfg(test)]
mod tests;
