// SPDX-License-Identifier: AGPL-3.0-only
//! Restricciones reversibles de canales. Cada una guarda el valor anterior y el aplicado antes de
//! tocar nada, y solo se deshace si el canal conserva lo que se aplicó.
//! Los identificadores son opacos y el tiempo es Unix, en segundos.

#[cfg(test)]
mod tests;

pub const MAX_ENTRIES: usize = 500;
pub const MIN_MINUTES: i64 = 10;
pub const MAX_MINUTES: i64 = 24 * 60;
/// Las terminadas se conservan este tiempo.
pub const RETENTION: i64 = 30 * 86_400;
/// Una reserva más vieja quedó interrumpida. Ningún pedido a la plataforma dura tanto.
pub const STALE: i64 = 5 * 60;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Slow,
    Lock,
}

/// Lo único que el bot administra de un canal.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Value {
    /// Segundos entre mensajes de una persona.
    Slow(u16),
    /// Permisos generales que se concedieron o negaron, solo entre los que el bot administra.
    Access {
        allow: u64,
        deny: u64,
        /// El canal ya tenía una regla general. Sin ella, deshacer la quita.
        present: bool,
    },
}

impl Value {
    pub fn kind(self) -> Kind {
        match self {
            Self::Slow(_) => Kind::Slow,
            Self::Access { .. } => Kind::Lock,
        }
    }

    /// Mismo efecto. Una regla vacía equivale a no tenerla.
    pub fn same(self, other: Self) -> bool {
        match (self, other) {
            (Self::Slow(one), Self::Slow(two)) => one == two,
            (
                Self::Access { allow, deny, .. },
                Self::Access {
                    allow: other_allow,
                    deny: other_deny,
                    ..
                },
            ) => allow == other_allow && deny == other_deny,
            _ => false,
        }
    }
}

/// Por qué hace falta una persona.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Why {
    /// Alguien cambió el canal después. No se pisa ese cambio.
    Changed,
    /// La plataforma no permitió deshacerla.
    Refused,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum End {
    /// El canal volvió al valor anterior.
    Restored,
    /// Una persona decidió dejar el canal como está.
    Kept,
    /// El canal ya no existe.
    Gone,
    /// La plataforma rechazó la restricción.
    Rejected,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stage {
    /// Reservada antes de tocar el canal.
    Applying,
    Active,
    /// No se sabe si llegó a aplicarse. Al deshacerla lo decide el estado del canal.
    Unconfirmed,
    /// Reservada antes de deshacerla.
    Lifting,
    Review(Why),
    Closed(End),
}

impl Stage {
    pub fn open(self) -> bool {
        !matches!(self, Self::Closed(_))
    }

    /// Hay un pedido en curso.
    pub fn busy(self) -> bool {
        matches!(self, Self::Applying | Self::Lifting)
    }

    fn leads_to(self, next: Self) -> bool {
        match self {
            Self::Applying => {
                matches!(
                    next,
                    Self::Active | Self::Unconfirmed | Self::Closed(End::Rejected)
                )
            }
            Self::Lifting => matches!(
                next,
                Self::Active | Self::Review(_) | Self::Closed(End::Restored | End::Gone)
            ),
            Self::Active | Self::Unconfirmed | Self::Review(_) => matches!(
                next,
                Self::Lifting
                    | Self::Review(_)
                    | Self::Closed(End::Restored | End::Kept | End::Gone)
            ),
            Self::Closed(_) => false,
        }
    }
}

// No derivar Debug en lo que sigue. Puede identificar a quien modera.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Order {
    /// Pedido que la originó. Un pedido puede alcanzar varios canales, una vez cada uno.
    pub event: u64,
    pub channel: u64,
    pub author: u64,
    pub at: i64,
    /// Ausente si solo la quita una persona.
    pub due: Option<i64>,
    pub before: Value,
    pub after: Value,
    /// Forma parte de una contención de varios canales.
    pub grouped: bool,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Entry {
    /// Número corto. Nunca se reutiliza.
    pub id: u32,
    pub order: Order,
    pub stage: Stage,
    /// Último cambio de estado.
    pub changed: i64,
    /// Quién hizo ese cambio. Ausente si fue automático.
    pub by: Option<u64>,
}

impl Entry {
    pub fn kind(&self) -> Kind {
        self.order.after.kind()
    }

    /// Qué corresponde hacer según el valor actual del canal. `None` si ya no existe.
    pub fn settle(&self, current: Option<Value>) -> Step {
        match current {
            None => Step::Close(End::Gone),
            Some(value) if value.same(self.order.after) => Step::Restore,
            // Alguien ya lo deshizo o nunca llegó a aplicarse.
            Some(value) if value.same(self.order.before) => Step::Close(End::Restored),
            Some(_) => Step::Review(Why::Changed),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Step {
    Restore,
    Close(End),
    Review(Why),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// El reloj no es confiable.
    Clock,
    /// Plazo o valores fuera de los límites.
    Invalid,
    /// Ese pedido ya alcanzó este canal.
    Repeated(u32),
    /// Ese canal ya tiene esta restricción del mismo tipo.
    Taken(u32),
    Full,
    Corrupt,
}

// No derivar Debug. Puede identificar a quien modera.
#[derive(Clone, Default, Eq, PartialEq)]
pub struct Ledger {
    last: u32,
    /// Ordenadas por número.
    entries: Vec<Entry>,
}

fn sound(order: &Order) -> bool {
    let life = |due: i64| {
        due.checked_sub(order.at)
            .is_some_and(|life| (MIN_MINUTES * 60..=MAX_MINUTES * 60).contains(&life))
    };
    order.at > 0
        && order.due.is_none_or(life)
        && order.before.kind() == order.after.kind()
        && !order.before.same(order.after)
}

/// Un pedido interrumpido pudo haber ocurrido. Deshacer se puede repetir, porque antes se compara
/// el canal con lo aplicado.
fn interrupted(stage: Stage) -> Stage {
    match stage {
        Stage::Applying => Stage::Unconfirmed,
        Stage::Lifting => Stage::Active,
        stage => stage,
    }
}

impl Ledger {
    pub fn restore(last: u32, mut entries: Vec<Entry>) -> Result<Self, Error> {
        let clash = |one: &Entry, two: &Entry| {
            let same = one.order.channel == two.order.channel;
            same && (one.order.event == two.order.event && one.kind() == two.kind()
                || one.stage.open() && two.stage.open() && one.kind() == two.kind())
        };
        let clashes = entries.iter().enumerate();
        if entries.len() > MAX_ENTRIES
            || entries.windows(2).any(|pair| pair[0].id >= pair[1].id)
            || entries.last().is_some_and(|entry| entry.id > last)
            || entries
                .iter()
                .any(|entry| entry.id == 0 || entry.changed <= 0 || !sound(&entry.order))
            || clashes
                .into_iter()
                .any(|(index, one)| entries[index + 1..].iter().any(|two| clash(one, two)))
        {
            return Err(Error::Corrupt);
        }
        for entry in &mut entries {
            entry.stage = interrupted(entry.stage);
        }
        Ok(Self { last, entries })
    }

    /// Último número usado y todas las restricciones, para guardarlas.
    pub fn entries(&self) -> (u32, &[Entry]) {
        (self.last, &self.entries)
    }

    pub fn find(&self, id: u32) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.id == id)
    }

    /// Anota la restricción antes de aplicarla. Con el registro lleno se retira la terminada más
    /// antigua. Nunca una abierta.
    pub fn reserve(&mut self, order: Order) -> Result<u32, Error> {
        if order.at <= 0 {
            return Err(Error::Clock);
        }
        if !sound(&order) {
            return Err(Error::Invalid);
        }
        let kind = order.after.kind();
        let mut here = self
            .entries
            .iter()
            .filter(|entry| entry.order.channel == order.channel && entry.kind() == kind);
        if let Some(entry) = here.clone().find(|entry| entry.order.event == order.event) {
            return Err(Error::Repeated(entry.id));
        }
        if let Some(entry) = here.find(|entry| entry.stage.open()) {
            return Err(Error::Taken(entry.id));
        }
        let id = self.last.checked_add(1).ok_or(Error::Full)?;
        if self.entries.len() >= MAX_ENTRIES {
            let oldest = self.entries.iter().position(|entry| !entry.stage.open());
            self.entries.remove(oldest.ok_or(Error::Full)?);
        }
        self.last = id;
        self.entries.push(Entry {
            id,
            order,
            stage: Stage::Applying,
            changed: order.at,
            by: Some(order.author),
        });
        Ok(id)
    }

    /// Única forma de cambiar un estado. `false` si no corresponde.
    pub fn advance(&mut self, id: u32, next: Stage, by: Option<u64>, now: i64) -> bool {
        match self.entries.iter_mut().find(|entry| entry.id == id) {
            Some(entry) if now > 0 && entry.stage.leads_to(next) => {
                entry.stage = next;
                entry.changed = now;
                entry.by = by;
                true
            }
            _ => false,
        }
    }

    /// Vencidas que se pueden deshacer, de la más atrasada a la más reciente.
    pub fn due(&self, now: i64) -> Vec<Entry> {
        let ready = |entry: &&Entry| {
            entry.order.due.is_some_and(|due| due <= now)
                && matches!(entry.stage, Stage::Active | Stage::Unconfirmed)
        };
        let mut due: Vec<_> = self.entries.iter().filter(ready).copied().collect();
        due.sort_by_key(|entry| entry.order.due);
        due
    }

    /// Abiertas. Primero las que esperan a una persona y después por vencimiento.
    pub fn open(&self) -> Vec<Entry> {
        let mut open: Vec<_> = self
            .entries
            .iter()
            .filter(|entry| entry.stage.open())
            .copied()
            .collect();
        open.sort_by_key(|entry| {
            let waits = matches!(entry.stage, Stage::Review(_));
            (!waits, entry.order.due.unwrap_or(i64::MAX))
        });
        open
    }

    /// El bot cambió hace poco los permisos de este canal o los mantiene cambiados.
    pub fn explains(&self, channel: u64, now: i64) -> bool {
        self.entries.iter().any(|entry| {
            entry.order.channel == channel
                && entry.kind() == Kind::Lock
                && (entry.stage.open() || now < entry.changed.saturating_add(STALE))
        })
    }

    /// Retira las terminadas al cumplirse su plazo y libera las reservas interrumpidas.
    /// Una abierta no vence, porque perderla dejaría un canal cerrado.
    pub fn expire(&mut self, now: i64) -> bool {
        if now <= 0 {
            return false;
        }
        let before = self.entries.len();
        self.entries
            .retain(|entry| entry.stage.open() || now < entry.changed.saturating_add(RETENTION));
        let mut changed = before != self.entries.len();
        for entry in &mut self.entries {
            if entry.stage.busy() && entry.changed.saturating_add(STALE) < now {
                entry.stage = interrupted(entry.stage);
                entry.changed = now;
                entry.by = None;
                changed = true;
            }
        }
        changed
    }
}
