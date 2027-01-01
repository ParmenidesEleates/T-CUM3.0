// SPDX-License-Identifier: AGPL-3.0-only
//! Aceptación de las reglas de una comunidad. Decide si corresponde entregar el acceso o esperar
//! a una persona del equipo. De cada persona guarda lo mínimo y nunca un texto.
//! Los identificadores son opacos y el tiempo es Unix, en segundos.

use crate::review::{self, Queue, Topic};

#[cfg(test)]
mod tests;

/// Espera después de un rechazo para volver a intentarlo.
pub const COOLDOWN: i64 = 10 * 60;
/// Un rechazo se olvida al día siguiente.
pub const REFUSAL_TERM: i64 = 86_400;
/// Una entrega sin confirmar se olvida después de este tiempo. El acceso real lo sabe la plataforma.
pub const DELIVERY_TERM: i64 = 60 * 60;
/// Máximo de cada lista. Con el máximo alcanzado se olvida lo más antiguo.
pub const MAX_NOTES: usize = 500;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Mode {
    /// Aceptar alcanza.
    #[default]
    Direct,
    /// Aceptar deja un pedido para el equipo.
    Review,
}

/// Persona y momento.
pub type Note = (u64, i64);

/// Lo que se sabe de quien acepta y del momento.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Facts {
    pub enabled: bool,
    pub mode: Mode,
    /// La plataforma todavía espera que acepte sus propias reglas.
    pub screening: bool,
    /// Ya tiene el acceso.
    pub admitted: bool,
    /// Hay un incidente en contención, o no se pudo saber.
    pub contained: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Route {
    Deliver,
    Review,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    Off,
    Screening,
    Admitted,
    Waiting(u32),
    /// Lo rechazaron hace poco. Puede volver a intentar en ese momento.
    Cooling(i64),
}

// No derivar Debug. Identifica a personas.
#[derive(Clone, Default, Eq, PartialEq)]
pub struct Admissions {
    pub queue: Queue,
    /// Persona y momento del rechazo.
    refused: Vec<(u64, i64)>,
    /// Entregas anotadas antes de pedirlas. Quedan si no se confirmaron.
    delivering: Vec<(u64, i64)>,
}

fn note(list: &mut Vec<(u64, i64)>, person: u64, now: i64) {
    list.retain(|(other, _)| *other != person);
    if list.len() >= MAX_NOTES {
        list.remove(0);
    }
    list.push((person, now));
}

fn moment(list: &[(u64, i64)], person: u64) -> Option<i64> {
    let mut all = list.iter();
    all.find(|(other, _)| *other == person).map(|(_, at)| *at)
}

fn forget(list: &mut Vec<(u64, i64)>, keep: impl Fn(u64, i64) -> bool) -> bool {
    let before = list.len();
    list.retain(|(person, at)| keep(*person, *at));
    before != list.len()
}

impl Admissions {
    pub fn restore(
        queue: Queue,
        refused: Vec<(u64, i64)>,
        delivering: Vec<(u64, i64)>,
    ) -> Option<Self> {
        for list in [&refused, &delivering] {
            let repeated = |(index, (person, _)): (usize, &(u64, i64))| {
                list[index + 1..].iter().any(|(other, _)| other == person)
            };
            if list.len() > MAX_NOTES
                || list.iter().any(|(person, at)| *person == 0 || *at <= 0)
                || list.iter().enumerate().any(repeated)
            {
                return None;
            }
        }
        Some(Self {
            queue,
            refused,
            delivering,
        })
    }

    /// Rechazos y entregas sin confirmar, para guardarlos.
    pub fn notes(&self) -> (&[Note], &[Note]) {
        (&self.refused, &self.delivering)
    }

    pub fn waiting(&self, person: u64) -> Option<&review::Waiting> {
        self.queue.of(Topic::Admission, person)
    }

    pub fn delivering(&self, person: u64) -> Option<i64> {
        moment(&self.delivering, person)
    }

    /// Hasta cuándo tiene que esperar quien fue rechazado.
    pub fn cooling(&self, person: u64, now: i64) -> Option<i64> {
        let until = moment(&self.refused, person)?.saturating_add(COOLDOWN);
        (now < until).then_some(until)
    }

    /// Qué corresponde al aceptar. No cambia nada.
    pub fn decide(&self, person: u64, facts: Facts, now: i64) -> Result<Route, Refusal> {
        if !facts.enabled {
            return Err(Refusal::Off);
        }
        if facts.screening {
            return Err(Refusal::Screening);
        }
        if facts.admitted {
            return Err(Refusal::Admitted);
        }
        if let Some(case) = self.waiting(person) {
            return Err(Refusal::Waiting(case.id));
        }
        if let Some(until) = self.cooling(person, now) {
            return Err(Refusal::Cooling(until));
        }
        Ok(match facts.mode {
            Mode::Direct if !facts.contained => Route::Deliver,
            _ => Route::Review,
        })
    }

    pub fn ask(&mut self, person: u64, now: i64) -> Result<u32, review::Error> {
        self.queue.push(Topic::Admission, person, now)
    }

    /// Anota una entrega antes de pedirla. El pedido en espera se conserva hasta confirmarla.
    pub fn deliver(&mut self, person: u64, now: i64) {
        note(&mut self.delivering, person, now);
    }

    /// La plataforma confirmó el acceso. No hace falta recordar nada más.
    pub fn admitted(&mut self, person: u64) -> bool {
        self.undelivered(person)
            | self.queue.depart(person, i64::MAX)
            | forget(&mut self.refused, |other, _| other != person)
    }

    /// La plataforma rechazó la entrega. Un pedido en espera sigue ahí.
    pub fn undelivered(&mut self, person: u64) -> bool {
        forget(&mut self.delivering, |other, _| other != person)
    }

    /// Cierra un pedido sin dar el acceso.
    pub fn refuse(&mut self, id: u32, now: i64) -> Option<u64> {
        let case = self.queue.take(Topic::Admission, id)?;
        note(&mut self.refused, case.person, now);
        Some(case.person)
    }

    /// Olvida lo anterior a la salida de una persona.
    pub fn depart(&mut self, person: u64, until: i64) -> bool {
        let keep = |other: u64, at: i64| other != person || at > until;
        self.queue.depart(person, until)
            | forget(&mut self.refused, keep)
            | forget(&mut self.delivering, keep)
    }

    /// Borra a pedido de la persona. Un rechazo reciente se conserva hasta que termina la espera.
    pub fn erase(&mut self, person: u64, now: i64) -> bool {
        let cooling = self.cooling(person, now).is_some();
        self.queue.depart(person, i64::MAX)
            | forget(&mut self.refused, |other, _| other != person || cooling)
            | self.undelivered(person)
    }

    pub fn expire(&mut self, now: i64) -> bool {
        self.queue.expire(now)
            | forget(&mut self.refused, |_, at| {
                now < at.saturating_add(REFUSAL_TERM)
            })
            | forget(&mut self.delivering, |_, at| {
                now < at.saturating_add(DELIVERY_TERM)
            })
    }
}
