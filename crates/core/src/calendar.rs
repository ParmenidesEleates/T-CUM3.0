// SPDX-License-Identifier: AGPL-3.0-only
//! Calendario gregoriano compartido por los adaptadores.

pub const fn is_leap_year(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

/// Día y mes que existen en algún año. Admite el 29 de febrero.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DayMonth {
    day: u8,
    month: u8,
}

impl DayMonth {
    pub const fn new(day: u8, month: u8) -> Option<Self> {
        let days = match month {
            2 => 29,
            4 | 6 | 9 | 11 => 30,
            1..=12 => 31,
            _ => return None,
        };
        if day == 0 || day > days {
            return None;
        }
        Some(Self { day, month })
    }

    pub const fn day(self) -> u8 {
        self.day
    }

    /// De 1 a 12.
    pub const fn month(self) -> u8 {
        self.month
    }
}

/// Fecha y hora en la zona de la comunidad. El adaptador convierte su reloj.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalTime {
    year: i32,
    today: DayMonth,
    hour: u8,
}

impl LocalTime {
    pub fn new(year: i32, month: u8, day: u8, hour: u8) -> Option<Self> {
        let today = DayMonth::new(day, month)?;
        let exists = (day, month) != (29, 2) || is_leap_year(year);
        (exists && hour < 24).then_some(Self { year, today, hour })
    }

    pub const fn today(&self) -> DayMonth {
        self.today
    }

    pub const fn hour(&self) -> u8 {
        self.hour
    }

    /// Identifica el día con el formato `AAAA-MM-DD`.
    pub fn day_id(&self) -> String {
        let DayMonth { day, month } = self.today;
        format!("{}-{month:02}-{day:02}", self.year)
    }

    /// En los años comunes, el 29 de febrero se celebra el 28.
    pub fn celebrates(&self, date: DayMonth) -> bool {
        let february = |day| DayMonth { day, month: 2 };
        date == self.today
            || (!is_leap_year(self.year) && date == february(29) && self.today == february(28))
    }

    /// Indica si corresponde saludar desde `hour`. `greeted` es el último día cerrado.
    pub fn greeting_due(&self, hour: u8, greeted: Option<&str>) -> bool {
        self.hour >= hour && greeted != Some(self.day_id().as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(day: u8, month: u8) -> DayMonth {
        DayMonth::new(day, month).unwrap()
    }

    fn at(year: i32, month: u8, day: u8, hour: u8) -> LocalTime {
        LocalTime::new(year, month, day, hour).unwrap()
    }

    #[test]
    fn centuries_are_leap_only_every_four_hundred_years() {
        for (year, leap) in [(2027, false), (2028, true), (2100, false), (2000, true)] {
            assert_eq!(is_leap_year(year), leap, "{year}");
        }
    }

    #[test]
    fn only_real_days_of_some_year_are_accepted() {
        let last = [31, 29, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
        for (month, last) in (1..).zip(last) {
            assert!(DayMonth::new(1, month).is_some());
            assert!(DayMonth::new(last, month).is_some());
            assert_eq!(DayMonth::new(0, month), None);
            assert_eq!(DayMonth::new(last + 1, month), None);
        }
        for month in [0, 13, u8::MAX] {
            assert_eq!(DayMonth::new(1, month), None);
        }
        assert_eq!((date(29, 2).day(), date(29, 2).month()), (29, 2));
    }

    #[test]
    fn a_local_time_must_exist() {
        assert_eq!(LocalTime::new(2027, 2, 29, 0), None);
        assert_eq!(LocalTime::new(2027, 13, 1, 0), None);
        assert_eq!(LocalTime::new(2027, 1, 1, 24), None);
        assert_eq!(at(2028, 2, 29, 23).day_id(), "2028-02-29");
    }

    #[test]
    fn leap_day_birthdays_move_to_the_28th_only_in_common_years() {
        for (year, month, day, expected) in [
            (2027, 2, 28, true),
            (2027, 3, 1, false),
            (2028, 2, 28, false),
            (2028, 2, 29, true),
            (2100, 2, 28, true),
            (2000, 2, 28, false),
        ] {
            let now = at(year, month, day, 12);
            assert_eq!(now.celebrates(date(29, 2)), expected, "{now:?}");
        }
        let now = at(2027, 2, 28, 12);
        assert!(now.celebrates(date(28, 2)));
        assert!(!now.celebrates(date(28, 3)));
    }

    #[test]
    fn a_greeting_is_due_from_its_hour_until_the_day_is_closed() {
        for (hour, greeted, expected) in [
            (8, None, false),
            (9, None, true),
            (23, None, true),
            (9, Some("2027-03-04"), true),
            (9, Some("2027-03-05"), false),
        ] {
            let now = at(2027, 3, 5, hour);
            assert_eq!(now.greeting_due(9, greeted), expected, "{hour} {greeted:?}");
        }
    }
}
