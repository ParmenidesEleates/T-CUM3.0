// SPDX-License-Identifier: AGPL-3.0-only
//! Ausencias que cada persona marca sobre sí misma. Siempre tienen un final.

pub const MAX_ENTRIES: usize = 1000;
/// Largo del motivo, en unidades UTF-16.
pub const MAX_REASON: usize = 100;
pub const MAX_TERM: i64 = 30 * 24 * 60 * 60;

// No implementar Debug. Identifica a una persona.
#[derive(Clone, Eq, PartialEq)]
pub struct Absence {
    pub person: u64,
    pub at: i64,
    pub until: i64,
    /// Vacío si no lo indicó.
    pub reason: String,
}

impl Absence {
    fn valid(&self) -> bool {
        self.person != 0
            && self.at >= 0
            && (1..=MAX_TERM).contains(&self.until.saturating_sub(self.at))
            && self.reason.encode_utf16().count() <= MAX_REASON
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Invalid,
    /// La comunidad llegó al máximo.
    Full,
}

// No implementar Debug. Identifica a personas.
#[derive(Clone, Default, Eq, PartialEq)]
pub struct Absences(Vec<Absence>);

impl Absences {
    pub fn restore(entries: Vec<Absence>) -> Result<Self, Error> {
        let mut people: Vec<_> = entries.iter().map(|entry| entry.person).collect();
        people.sort_unstable();
        let repeated = people.windows(2).any(|pair| pair[0] == pair[1]);
        if repeated || entries.len() > MAX_ENTRIES || !entries.iter().all(Absence::valid) {
            return Err(Error::Invalid);
        }
        Ok(Self(entries))
    }

    pub fn entries(&self) -> &[Absence] {
        &self.0
    }

    /// Marca la ausencia o reemplaza la anterior.
    pub fn mark(&mut self, absence: Absence) -> Result<(), Error> {
        if !absence.valid() {
            return Err(Error::Invalid);
        }
        self.expire(absence.at);
        self.0.retain(|old| old.person != absence.person);
        if self.0.len() >= MAX_ENTRIES {
            return Err(Error::Full);
        }
        self.0.push(absence);
        Ok(())
    }

    pub fn current(&self, person: u64, now: i64) -> Option<&Absence> {
        let own = |entry: &&Absence| entry.person == person && now < entry.until;
        self.0.iter().find(own)
    }

    pub fn expire(&mut self, now: i64) -> bool {
        let before = self.0.len();
        self.0.retain(|entry| now < entry.until);
        before != self.0.len()
    }

    /// Olvida lo que una persona marcó hasta ese momento.
    pub fn depart(&mut self, person: u64, until: i64) -> bool {
        let before = self.0.len();
        self.0
            .retain(|entry| entry.person != person || entry.at > until);
        before != self.0.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000;

    fn absence(person: u64, at: i64, term: i64) -> Absence {
        Absence {
            person,
            at,
            until: at + term,
            reason: String::new(),
        }
    }

    #[test]
    fn an_absence_ends_alone_or_when_it_is_replaced() {
        let mut all = Absences::default();
        all.mark(absence(1, NOW, 60)).unwrap();
        all.mark(absence(2, NOW, 120)).unwrap();
        assert!(all.current(1, NOW + 59).is_some());
        assert!(all.current(1, NOW + 60).is_none());
        all.mark(absence(2, NOW + 1, 600)).unwrap();
        assert_eq!(all.entries().len(), 2);
        assert!(all.expire(NOW + 60) && !all.expire(NOW + 60));
        assert!(all.current(2, NOW + 300).is_some());
    }

    #[test]
    fn leaving_forgets_only_what_was_marked_before() {
        let mut all = Absences::default();
        all.mark(absence(1, NOW, 600)).unwrap();
        assert!(!all.depart(1, NOW - 1) && !all.depart(2, NOW));
        assert!(all.depart(1, NOW));
        assert!(all.entries().is_empty());
    }

    #[test]
    fn limits_hold_when_marking_and_when_reading_a_file() {
        let mut all = Absences::default();
        for (person, at, term) in [(0, NOW, 60), (1, NOW, 0), (1, NOW, MAX_TERM + 1)] {
            assert!(all.mark(absence(person, at, term)) == Err(Error::Invalid));
        }
        let mut long = absence(1, NOW, 60);
        long.reason = "🎂".repeat(MAX_REASON / 2 + 1);
        assert!(all.mark(long.clone()) == Err(Error::Invalid));
        assert!(Absences::restore(vec![long]).is_err());
        let twice = vec![absence(1, NOW, 60), absence(1, NOW, 90)];
        assert!(Absences::restore(twice).is_err());
        assert!(Absences::restore(vec![absence(1, i64::MIN, 60)]).is_err());
        for person in 1..=MAX_ENTRIES as u64 {
            all.mark(absence(person, NOW, 60)).unwrap();
        }
        assert!(all.mark(absence(5000, NOW, 60)) == Err(Error::Full));
        // Quien ya tenía una la puede cambiar, y lo vencido deja lugar.
        assert!(all.mark(absence(7, NOW, 90)).is_ok());
        assert!(all.mark(absence(5000, NOW + 60, 60)).is_ok());
    }
}
