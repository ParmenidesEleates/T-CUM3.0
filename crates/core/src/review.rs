// SPDX-License-Identifier: AGPL-3.0-only
//! Casos que esperan la decisión de una persona del equipo. No sabe qué se decide ni en qué
//! plataforma: cada función agrega su tema y resuelve lo suyo.
//! Los identificadores son opacos y el tiempo es Unix, en segundos.

#[cfg(test)]
mod tests;

pub const MAX_WAITING: usize = 500;
/// Quien espera tanto tiene que volver a pedirlo.
pub const TERM: i64 = 14 * 86_400;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Topic {
    /// Una persona aceptó las reglas y espera que la dejen pasar.
    Admission,
}

// No derivar Debug en lo que sigue. Identifica a una persona.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Waiting {
    /// Número corto. Nunca se reutiliza.
    pub id: u32,
    pub topic: Topic,
    pub person: u64,
    pub at: i64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// El reloj no es confiable.
    Clock,
    /// Esa persona ya espera por el mismo tema.
    Taken(u32),
    Full,
    Corrupt,
}

#[derive(Clone, Default, Eq, PartialEq)]
pub struct Queue {
    last: u32,
    /// Por orden de llegada.
    waiting: Vec<Waiting>,
}

impl Queue {
    pub fn restore(last: u32, waiting: Vec<Waiting>) -> Result<Self, Error> {
        let repeated = |(index, one): (usize, &Waiting)| {
            let mut others = waiting[index + 1..].iter();
            others.any(|two| (one.topic, one.person) == (two.topic, two.person))
        };
        if waiting.len() > MAX_WAITING
            || waiting.windows(2).any(|pair| pair[0].id >= pair[1].id)
            || waiting.last().is_some_and(|case| case.id > last)
            || waiting
                .iter()
                .any(|case| case.id == 0 || case.person == 0 || case.at <= 0)
            || waiting.iter().enumerate().any(repeated)
        {
            return Err(Error::Corrupt);
        }
        Ok(Self { last, waiting })
    }

    /// Último número usado y todos los casos, para guardarlos.
    pub fn entries(&self) -> (u32, &[Waiting]) {
        (self.last, &self.waiting)
    }

    pub fn push(&mut self, topic: Topic, person: u64, now: i64) -> Result<u32, Error> {
        if now <= 0 {
            return Err(Error::Clock);
        }
        self.expire(now);
        if let Some(case) = self.of(topic, person) {
            return Err(Error::Taken(case.id));
        }
        if self.waiting.len() >= MAX_WAITING {
            return Err(Error::Full);
        }
        let id = self.last.checked_add(1).ok_or(Error::Full)?;
        self.last = id;
        self.waiting.push(Waiting {
            id,
            topic,
            person,
            at: now,
        });
        Ok(id)
    }

    pub fn find(&self, topic: Topic, id: u32) -> Option<&Waiting> {
        let mut all = self.waiting.iter();
        all.find(|case| case.topic == topic && case.id == id)
    }

    pub fn of(&self, topic: Topic, person: u64) -> Option<&Waiting> {
        let mut all = self.waiting.iter();
        all.find(|case| case.topic == topic && case.person == person)
    }

    pub fn list(&self, topic: Topic) -> impl Iterator<Item = &Waiting> {
        self.waiting.iter().filter(move |case| case.topic == topic)
    }

    /// Cierra un caso. Solo quien lo retira puede resolverlo.
    pub fn take(&mut self, topic: Topic, id: u32) -> Option<Waiting> {
        let mut all = self.waiting.iter();
        let index = all.position(|case| case.topic == topic && case.id == id)?;
        Some(self.waiting.remove(index))
    }

    /// Retira lo que una persona pidió hasta ese momento, en todos los temas.
    pub fn depart(&mut self, person: u64, until: i64) -> bool {
        let before = self.waiting.len();
        self.waiting
            .retain(|case| case.person != person || case.at > until);
        before != self.waiting.len()
    }

    pub fn expire(&mut self, now: i64) -> bool {
        let before = self.waiting.len();
        self.waiting
            .retain(|case| now < case.at.saturating_add(TERM));
        before != self.waiting.len()
    }
}
