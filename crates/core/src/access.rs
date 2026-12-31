// SPDX-License-Identifier: AGPL-3.0-only
//! Accesos que la administración concede a un rol o a una persona. Solo habilitan funciones
//! internas del bot. Los identificadores son opacos y el tiempo es Unix, en segundos.

#[cfg(test)]
mod tests;

pub const MAX_GRANTS: usize = 40;
pub const DAY: i64 = 86_400;
/// Plazo máximo de cualquier concesión con vencimiento, en días.
pub const MAX_DAYS: i64 = 90;

/// Funciones que se pueden conceder. Ninguna actúa sobre otras personas, sus roles ni los ajustes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Function {
    Polls,
    Raffles,
    Reminders,
    /// Leer y responder los casos de soporte.
    Support,
}

impl Function {
    pub const ALL: [Self; 4] = [Self::Polls, Self::Raffles, Self::Reminders, Self::Support];
}

/// Funciones concedidas a quien hace un pedido, en el lugar y el momento del pedido.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Granted(u8);

impl Granted {
    pub const NONE: Self = Self(0);

    pub const fn contains(self, function: Function) -> bool {
        self.0 & (1 << function as u8) != 0
    }

    pub fn set(&mut self, function: Function, granted: bool) {
        let bit = 1 << function as u8;
        if granted {
            self.0 |= bit;
        } else {
            self.0 &= !bit;
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Holder {
    Role(u64),
    Person(u64),
}

// No derivar Debug. Puede identificar a una persona.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Grant {
    pub holder: Holder,
    pub function: Function,
    /// `None` si vale en toda la comunidad.
    pub channel: Option<u64>,
    /// A partir de ese instante deja de valer. Solo un rol puede no tenerlo.
    pub expires: Option<i64>,
}

impl Grant {
    fn valid_at(&self, now: i64) -> bool {
        // Sin una hora confiable, lo que vence no vale.
        self.expires.is_none_or(|end| now > 0 && now < end)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// Nadie puede concederse una función.
    Own,
    Full,
    InvalidTerm,
    Corrupt,
}

/// Quien hace el pedido, con sus roles actuales y el canal, que puede ser un hilo de otro.
pub struct Requester<'a> {
    pub person: u64,
    pub roles: &'a [u64],
    pub channels: &'a [u64],
}

// No derivar Debug. Puede identificar a personas.
#[derive(Clone, Default, Eq, PartialEq)]
pub struct Grants(Vec<Grant>);

impl Grants {
    pub fn restore(grants: Vec<Grant>) -> Result<Self, Error> {
        let unbounded = |grant: &Grant| match grant.expires {
            Some(end) => end <= 0,
            None => matches!(grant.holder, Holder::Person(_)),
        };
        let repeated = |(index, grant): (usize, &Grant)| {
            grants[..index].iter().any(|other| same(other, grant))
        };
        if grants.len() > MAX_GRANTS
            || grants.iter().any(unbounded)
            || grants.iter().enumerate().any(repeated)
        {
            return Err(Error::Corrupt);
        }
        Ok(Self(grants))
    }

    pub fn entries(&self) -> &[Grant] {
        &self.0
    }

    /// Concede una función durante `days` días. Repetirla cambia el plazo.
    pub fn give(
        &mut self,
        actor: u64,
        holder: Holder,
        function: Function,
        channel: Option<u64>,
        days: Option<i64>,
        now: i64,
    ) -> Result<Grant, Error> {
        if holder == Holder::Person(actor) {
            return Err(Error::Own);
        }
        let expires = match days {
            Some(days) if now > 0 && (1..=MAX_DAYS).contains(&days) => Some(now + days * DAY),
            None if matches!(holder, Holder::Role(_)) => None,
            _ => return Err(Error::InvalidTerm),
        };
        let grant = Grant {
            holder,
            function,
            channel,
            expires,
        };
        self.expire(now);
        match self.0.iter().position(|other| same(other, &grant)) {
            Some(index) => self.0[index] = grant,
            None if self.0.len() >= MAX_GRANTS => return Err(Error::Full),
            None => self.0.push(grant),
        }
        Ok(grant)
    }

    /// Quita una función, o todas, en todos los canales. Devuelve cuántas concesiones quitó.
    pub fn take(&mut self, holder: Holder, function: Option<Function>) -> usize {
        let before = self.0.len();
        self.0.retain(|grant| {
            grant.holder != holder || function.is_some_and(|function| function != grant.function)
        });
        before - self.0.len()
    }

    /// Retira lo vencido. Nunca hace falta para que deje de valer.
    pub fn expire(&mut self, now: i64) -> bool {
        let before = self.0.len();
        self.0
            .retain(|grant| now <= 0 || grant.expires.is_none_or(|end| now < end));
        before != self.0.len()
    }

    pub fn granted(&self, requester: &Requester<'_>, now: i64) -> Granted {
        let mut granted = Granted::NONE;
        for grant in &self.0 {
            let held = match grant.holder {
                Holder::Person(id) => id == requester.person,
                Holder::Role(id) => requester.roles.contains(&id),
            };
            let here = grant
                .channel
                .is_none_or(|channel| requester.channels.contains(&channel));
            if held && here && grant.valid_at(now) {
                granted.set(grant.function, true);
            }
        }
        granted
    }
}

fn same(one: &Grant, other: &Grant) -> bool {
    (one.holder, one.function, one.channel) == (other.holder, other.function, other.channel)
}
