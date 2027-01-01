// SPDX-License-Identifier: AGPL-3.0-only
//! Hora local de un conjunto corto de zonas, con sus reglas escritas acá, y de cualquier
//! desplazamiento UTC. Fuera de los años revisados no da una hora: las reglas las cambia una ley.

use crate::calendar::LocalTime;
use crate::event_time::{parse_clock, parse_date, parse_offset};

#[cfg(test)]
mod tests;

const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

/// Fecha en que se revisaron las reglas de abajo.
pub const REVIEWED: &str = "2027-01-01";
/// Años para los que valen. Al ampliarlos hay que revisar cada zona.
pub const YEARS: std::ops::RangeInclusive<i64> = 2024..=2028;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Summer {
    Never,
    /// Del último domingo de marzo al último de octubre, a la 01:00 UTC.
    Europe,
    /// Del segundo domingo de marzo al primero de noviembre, a las 02:00 locales.
    UnitedStates,
}

#[derive(Clone, Copy, Debug)]
pub struct Place {
    pub key: &'static str,
    pub name: &'static str,
    /// Horas que la hora estándar adelanta a UTC.
    standard: i64,
    summer: Summer,
}

const fn place(key: &'static str, name: &'static str, standard: i64, summer: Summer) -> Place {
    Place {
        key,
        name,
        standard,
        summer,
    }
}

pub const PLACES: [Place; 10] = [
    place("argentina", "Argentina", -3, Summer::Never),
    place("uruguay", "Uruguay", -3, Summer::Never),
    place("brasilia", "Brasilia", -3, Summer::Never),
    place("colombia", "Colombia", -5, Summer::Never),
    place("peru", "Perú", -5, Summer::Never),
    place("cdmx", "Ciudad de México", -6, Summer::Never),
    place("madrid", "Madrid", 1, Summer::Europe),
    place("nueva-york", "Nueva York", -5, Summer::UnitedStates),
    place("los-angeles", "Los Ángeles", -8, Summer::UnitedStates),
    place("japon", "Japón", 9, Summer::Never),
];

#[derive(Clone, Copy, Debug)]
pub enum Zone {
    /// Segundos que la hora local adelanta a UTC.
    Fixed(i64),
    Named(&'static Place),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ZoneError {
    Date,
    Clock,
    /// Los años de una zona con nombre están limitados a los revisados.
    Unreviewed,
    /// Antes de 1970 o después de 9999.
    OutOfRange,
    /// El reloj se adelantó y esa hora no existió.
    Missing,
}

/// Instantes que corresponden a una hora local.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Instants {
    One(i64),
    /// El reloj se atrasó y esa hora ocurrió dos veces, en este orden.
    Two(i64, i64),
}

/// Fecha y hora que muestra un reloj, con su desplazamiento.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Reading {
    pub year: i64,
    pub month: i64,
    pub day: i64,
    pub hour: i64,
    pub minute: i64,
    /// Segundos que adelanta a UTC.
    pub offset: i64,
}

/// Año, mes y día a partir de los días desde 1970-01-01. El año empieza en marzo para que el
/// día bisiesto quede al final.
fn civil(days: i64) -> (i64, i64, i64) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year + year / 4 - year / 100);
    let shifted = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    };
    (year + era * 400 + i64::from(month <= 2), month, day)
}

/// Días desde 1970-01-01 del domingo número `nth` del mes, o del último con `None`.
fn sunday(year: i64, month: u8, nth: Option<i64>) -> Option<i64> {
    let day = |day: u8| parse_date(&format!("{year:04}-{month:02}-{day:02}"));
    // El 1 de enero de 1970 fue jueves.
    let weekday = |days: i64| (days + 4).rem_euclid(7);
    match nth {
        Some(nth) => {
            let first = day(1)?;
            Some(first + (7 - weekday(first)) % 7 + 7 * (nth - 1))
        }
        None => {
            let exists = |last: &u8| {
                let year = i32::try_from(year).ok();
                year.is_some_and(|year| LocalTime::new(year, month, *last, 0).is_some())
            };
            let last = day((28..=31).rev().find(exists)?)?;
            Some(last - weekday(last))
        }
    }
}

impl Place {
    /// Desplazamiento en un instante. `None` fuera de los años revisados.
    fn offset(&self, unix: i64) -> Option<i64> {
        let standard = self.standard * HOUR;
        let (year, ..) = civil((unix + standard).div_euclid(DAY));
        if !YEARS.contains(&year) {
            return None;
        }
        let (start, end) = match self.summer {
            Summer::Never => return Some(standard),
            Summer::Europe => (
                sunday(year, 3, None)? * DAY + HOUR,
                sunday(year, 10, None)? * DAY + HOUR,
            ),
            // El final se mide con la hora de verano, todavía vigente.
            Summer::UnitedStates => (
                sunday(year, 3, Some(2))? * DAY + 2 * HOUR - standard,
                sunday(year, 11, Some(1))? * DAY + HOUR - standard,
            ),
        };
        let summer = (start..end).contains(&unix);
        Some(standard + if summer { HOUR } else { 0 })
    }
}

impl Zone {
    /// Lee el nombre de una zona, `Z` o `±HH:MM`.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if let Some(offset) = parse_offset(text) {
            return Some(Self::Fixed(offset));
        }
        let key = text.to_lowercase().replace(' ', "-");
        let key = key.as_str();
        let name = |place: &Place| place.name.to_lowercase().replace(' ', "-");
        let named = |place: &&Place| place.key == key || name(place) == key;
        PLACES.iter().find(named).map(Self::Named)
    }

    fn offset(self, unix: i64) -> Option<i64> {
        match self {
            Self::Fixed(offset) => Some(offset),
            Self::Named(place) => place.offset(unix),
        }
    }

    /// Lo que marca un reloj en esa zona.
    pub fn read(self, unix: i64) -> Result<Reading, ZoneError> {
        let offset = self.offset(unix).ok_or(ZoneError::Unreviewed)?;
        let local = unix + offset;
        let (year, month, day) = civil(local.div_euclid(DAY));
        if !(1970..=9999).contains(&year) {
            return Err(ZoneError::OutOfRange);
        }
        let seconds = local.rem_euclid(DAY);
        Ok(Reading {
            year,
            month,
            day,
            hour: seconds / HOUR,
            minute: seconds % HOUR / MINUTE,
            offset,
        })
    }

    /// Instantes en que un reloj de esa zona marca `AAAA-MM-DD` y `HH:MM`.
    pub fn instants(self, date: &str, clock: &str) -> Result<Instants, ZoneError> {
        let days = parse_date(date).ok_or(ZoneError::Date)?;
        let clock = parse_clock(clock.as_bytes()).ok_or(ZoneError::Clock)?;
        let local = days * DAY + clock;
        let place = match self {
            Self::Fixed(offset) => return Ok(Instants::One(local - offset)),
            Self::Named(place) => place,
        };
        let (year, ..) = civil(days);
        if !YEARS.contains(&year) {
            return Err(ZoneError::Unreviewed);
        }
        let standard = place.standard * HOUR;
        // Solo hay dos desplazamientos posibles. Vale el que se confirma al volver.
        let fits = |offset: i64| place.offset(local - offset) == Some(offset);
        // La hora de verano se atrasa después, así que su instante es el primero.
        let summer = fits(standard + HOUR).then_some(local - standard - HOUR);
        let winter = fits(standard).then_some(local - standard);
        match (summer, winter) {
            (Some(first), Some(second)) => Ok(Instants::Two(first, second)),
            (Some(only), None) | (None, Some(only)) => Ok(Instants::One(only)),
            (None, None) => Err(ZoneError::Missing),
        }
    }
}
