// SPDX-License-Identifier: AGPL-3.0-only
//! Advertencias temporales de una comunidad. Solo existen en memoria. El adaptador comprueba
//! quién puede verlas o cambiarlas y aporta identidades opacas y un reloj que no retrocede.
use std::{collections::VecDeque, time::Duration};

#[cfg(test)]
mod tests;

/// Vigencia de una advertencia.
pub const LIFETIME: Duration = Duration::from_secs(24 * 60 * 60);
pub const MAX_PER_PERSON: usize = 5;
pub const MAX_ACTIVE: usize = 1000;
/// Desde esta cantidad conviene que una persona revise la situación.
pub const REVIEW_FROM: usize = 3;
/// Pedidos que se pueden comprobar a la vez.
pub const MAX_PENDING: usize = 1000;
/// Tiempo durante el que se reconoce un pedido ya evaluado, aunque se haya rechazado por un
/// límite o su advertencia se haya retirado.
pub const REPLAY_WINDOW: Duration = Duration::from_secs(60 * 60);
/// Pedidos recordados. Al llegar al límite se rechazan los nuevos en vez de olvidar alguno.
pub const MAX_REMEMBERED: usize = 4096;

/// Motivos cerrados. No se admite texto libre.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Spam,
    Harassment,
    Insults,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Hay demasiados pedidos en comprobación. No depende de las advertencias existentes.
    Busy,
    /// El pedido ya se evaluó.
    Duplicate,
    /// La persona se fue mientras se comprobaba el pedido.
    Departed,
    PersonFull,
    Full,
    /// No se pueden recordar más pedidos. Este no se evaluó ni se recuerda.
    Saturated,
    NotFound,
}

/// Lo que se puede mostrar. No incluye a la persona ni a quien moderó.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Warning<Id> {
    pub id: Id,
    pub reason: Reason,
    pub remaining: Duration,
}

/// Reserva de un pedido en comprobación. No indica a quién afecta ni si es repetido.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ticket(u64);

// No implementar Debug. Relaciona personas con advertencias.
struct Entry<User, Id> {
    user: User,
    id: Id,
    reason: Reason,
    at: Duration,
}

// No implementar Debug. Relaciona personas con advertencias.
pub struct Ledger<User, Id> {
    /// En orden de creación.
    active: VecDeque<Entry<User, Id>>,
    /// Pedidos en comprobación. Permite anularlos si la persona se va antes de terminar.
    pending: Vec<(Ticket, User)>,
    next: u64,
    /// Pedidos ya evaluados, sin indicar a quién afectaron.
    remembered: VecDeque<(Id, Duration)>,
}

impl<User, Id> Default for Ledger<User, Id> {
    fn default() -> Self {
        Self {
            active: VecDeque::new(),
            pending: Vec::new(),
            next: 0,
            remembered: VecDeque::new(),
        }
    }
}

impl<User: Copy + Eq, Id: Copy + Eq> Ledger<User, Id> {
    pub fn expire(&mut self, now: Duration) {
        self.active
            .retain(|entry| now.saturating_sub(entry.at) < LIFETIME);
        self.remembered
            .retain(|(_, at)| now.saturating_sub(*at) < REPLAY_WINDOW);
    }

    /// Reserva un pedido antes de comprobar los permisos. No consulta las advertencias, para
    /// no revelar nada a quien todavía no está autorizado.
    /// Quien reserva debe terminar con `commit` o `cancel`.
    pub fn begin(&mut self, user: User) -> Result<Ticket, Error> {
        if self.pending.len() >= MAX_PENDING {
            return Err(Error::Busy);
        }
        let ticket = Ticket(self.next);
        self.next += 1;
        self.pending.push((ticket, user));
        Ok(ticket)
    }

    /// Evalúa un pedido ya autorizado y devuelve cuántas advertencias vigentes tiene la persona.
    /// Desde acá el pedido queda recordado, también si un límite de advertencias lo rechaza.
    pub fn commit(
        &mut self,
        now: Duration,
        ticket: Ticket,
        id: Id,
        reason: Reason,
    ) -> Result<usize, Error> {
        self.expire(now);
        let index = self.pending.iter().position(|(t, _)| *t == ticket);
        let (_, user) = self.pending.swap_remove(index.ok_or(Error::Departed)?);
        if self.active.iter().any(|entry| entry.id == id)
            || self.remembered.iter().any(|(seen, _)| *seen == id)
        {
            return Err(Error::Duplicate);
        }
        if self.remembered.len() >= MAX_REMEMBERED {
            return Err(Error::Saturated);
        }
        self.remembered.push_back((id, now));
        let count = self.active.iter().filter(|e| e.user == user).count();
        if count >= MAX_PER_PERSON {
            return Err(Error::PersonFull);
        }
        if self.active.len() >= MAX_ACTIVE {
            return Err(Error::Full);
        }
        self.active.push_back(Entry {
            user,
            id,
            reason,
            at: now,
        });
        Ok(count + 1)
    }

    /// Abandona una reserva. No afecta a una advertencia ya agregada.
    pub fn cancel(&mut self, ticket: Ticket) {
        self.pending.retain(|(pending, _)| *pending != ticket);
    }

    /// Advertencias vigentes de una persona, de la más antigua a la más nueva.
    pub fn list(&mut self, now: Duration, user: User) -> Vec<Warning<Id>> {
        self.expire(now);
        self.active
            .iter()
            .filter(|entry| entry.user == user)
            .map(|entry| Warning {
                id: entry.id,
                reason: entry.reason,
                remaining: LIFETIME.saturating_sub(now.saturating_sub(entry.at)),
            })
            .collect()
    }

    /// Un ID de otra persona se informa igual que uno inexistente.
    pub fn retire(&mut self, now: Duration, user: User, id: Id) -> Result<(), Error> {
        self.expire(now);
        let index = self
            .active
            .iter()
            .position(|entry| entry.user == user && entry.id == id)
            .ok_or(Error::NotFound)?;
        self.active.remove(index);
        Ok(())
    }

    /// Borra lo que hay sobre una persona y anula los pedidos en curso que la afectan.
    pub fn depart(&mut self, user: User) {
        self.active.retain(|entry| entry.user != user);
        self.pending.retain(|(_, pending)| *pending != user);
    }
}
