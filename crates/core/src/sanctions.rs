// SPDX-License-Identifier: AGPL-3.0-only
//! Baneos con vencimiento. Cada tarea se liga a un baneo concreto mediante una marca. Se reserva
//! antes de actuar y lo que no se puede probar queda para una persona.
//! Los identificadores son opacos y el tiempo es Unix, en segundos.

#[cfg(test)]
mod tests;

pub const MAX_JOBS: usize = 2000;
pub const MIN_MINUTES: i64 = 60;
pub const MAX_MINUTES: i64 = 90 * 24 * 60;
/// Una reserva más vieja quedó interrumpida. Ningún pedido a la plataforma dura tanto.
pub const STALE: i64 = 5 * 60;
const DAY: i64 = 86_400;

/// Por qué hace falta una persona.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Why {
    /// El baneo vigente no lleva la marca de la tarea.
    Changed,
    /// La plataforma no permitió levantarlo.
    Refused,
    /// La respuesta se perdió. No se repite solo.
    Doubtful,
    /// El historial no admitió el caso, así que no se actuó.
    Unrecorded,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum End {
    /// La tarea levantó el baneo.
    Lifted,
    /// La persona ya no estaba baneada.
    Gone,
    /// El baneo sigue, sin vencimiento.
    Cancelled,
    /// La plataforma rechazó el baneo inicial.
    Rejected,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stage {
    /// Reservada antes de banear.
    Applying,
    Scheduled,
    /// No se sabe si el baneo inicial ocurrió. Al vencer, la marca lo decide.
    Unconfirmed,
    /// Reservada antes de levantar el baneo.
    Lifting,
    Review(Why),
    Closed(End),
}

impl Stage {
    pub fn open(self) -> bool {
        !matches!(self, Self::Closed(_))
    }

    /// Hay un pedido en curso. Ya no se puede cancelar.
    pub fn busy(self) -> bool {
        matches!(self, Self::Applying | Self::Lifting)
    }

    fn leads_to(self, next: Self) -> bool {
        use Stage::{Applying, Closed, Lifting, Review, Scheduled, Unconfirmed};
        match self {
            Applying => matches!(next, Scheduled | Unconfirmed | Closed(End::Rejected)),
            Lifting => matches!(
                next,
                Scheduled | Unconfirmed | Review(_) | Closed(End::Lifted | End::Gone)
            ),
            Scheduled | Unconfirmed | Review(_) => match next {
                Scheduled => self == Unconfirmed,
                Lifting | Review(_) | Closed(End::Gone | End::Cancelled) => true,
                _ => false,
            },
            Closed(_) => false,
        }
    }
}

// No derivar Debug en lo que sigue. Puede identificar a personas.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Order {
    /// Pedido que la originó. Repetirlo no crea otra tarea.
    pub event: u64,
    pub target: u64,
    pub author: u64,
    pub channel: u64,
    /// Identifica al baneo en la plataforma.
    pub marker: u64,
    pub at: i64,
    pub due: i64,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Job {
    /// Número corto. Nunca se reutiliza.
    pub id: u32,
    pub order: Order,
    pub stage: Stage,
    /// Último cambio de estado.
    pub changed: i64,
    /// Quién hizo ese cambio. Ausente si fue automático.
    pub by: Option<u64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// El reloj no es confiable.
    Clock,
    /// Plazo fuera de los límites.
    Time,
    /// Ese pedido ya creó esta tarea.
    Repeated(u32),
    /// Esa persona ya tiene esta tarea abierta.
    Taken(u32),
    Full,
    Corrupt,
}

// No derivar Debug. Puede identificar a personas.
#[derive(Clone, Default, Eq, PartialEq)]
pub struct Agenda {
    last: u32,
    /// Ordenadas por número.
    jobs: Vec<Job>,
}

fn sound(order: &Order) -> bool {
    order.at > 0
        && order
            .due
            .checked_sub(order.at)
            .is_some_and(|life| (MIN_MINUTES * 60..=MAX_MINUTES * 60).contains(&life))
}

fn repeated(mut ids: Vec<u64>) -> bool {
    ids.sort_unstable();
    ids.windows(2).any(|pair| pair[0] == pair[1])
}

/// Un pedido interrumpido pudo haber ocurrido.
fn interrupted(stage: Stage) -> Stage {
    match stage {
        Stage::Applying => Stage::Unconfirmed,
        Stage::Lifting => Stage::Review(Why::Doubtful),
        stage => stage,
    }
}

impl Agenda {
    pub fn restore(last: u32, mut jobs: Vec<Job>) -> Result<Self, Error> {
        let open = jobs.iter().filter(|job| job.stage.open());
        if jobs.len() > MAX_JOBS
            || jobs.windows(2).any(|pair| pair[0].id >= pair[1].id)
            || jobs.last().is_some_and(|job| job.id > last)
            || jobs
                .iter()
                .any(|job| job.id == 0 || job.changed <= 0 || !sound(&job.order))
            || repeated(jobs.iter().map(|job| job.order.event).collect())
            || repeated(open.map(|job| job.order.target).collect())
        {
            return Err(Error::Corrupt);
        }
        for job in &mut jobs {
            job.stage = interrupted(job.stage);
        }
        Ok(Self { last, jobs })
    }

    /// Último número usado y todas las tareas, para guardarlas.
    pub fn entries(&self) -> (u32, &[Job]) {
        (self.last, &self.jobs)
    }

    pub fn find(&self, id: u32) -> Option<&Job> {
        self.jobs.iter().find(|job| job.id == id)
    }

    /// Anota la tarea. Con la agenda llena se retira la cerrada más antigua. Nunca una abierta.
    pub fn reserve(&mut self, order: Order, stage: Stage) -> Result<u32, Error> {
        if let Some(job) = self.jobs.iter().find(|job| job.order.event == order.event) {
            return Err(Error::Repeated(job.id));
        }
        if order.at <= 0 {
            return Err(Error::Clock);
        }
        if !sound(&order) {
            return Err(Error::Time);
        }
        let taken = |job: &&Job| job.stage.open() && job.order.target == order.target;
        if let Some(job) = self.jobs.iter().find(taken) {
            return Err(Error::Taken(job.id));
        }
        let id = self.last.checked_add(1).ok_or(Error::Full)?;
        if self.jobs.len() >= MAX_JOBS {
            let oldest = self.jobs.iter().position(|job| !job.stage.open());
            self.jobs.remove(oldest.ok_or(Error::Full)?);
        }
        self.last = id;
        self.jobs.push(Job {
            id,
            order,
            stage,
            changed: order.at,
            by: Some(order.author),
        });
        Ok(id)
    }

    /// Única forma de cambiar un estado. `false` si no corresponde, por ejemplo porque otra
    /// parte ya la reservó, la canceló o la cerró.
    pub fn advance(&mut self, id: u32, next: Stage, by: Option<u64>, now: i64) -> bool {
        match self.jobs.iter_mut().find(|job| job.id == id) {
            Some(job) if now > 0 && job.stage.leads_to(next) => {
                job.stage = next;
                job.changed = now;
                job.by = by;
                true
            }
            _ => false,
        }
    }

    /// Fotografía anterior a consultar si la persona sigue baneada.
    pub fn active(&self, target: u64) -> Option<Job> {
        self.jobs
            .iter()
            .find(|job| job.stage.open() && job.order.target == target)
            .copied()
    }

    /// Una respuesta tardía de ausencia nunca retira una tarea más reciente.
    pub fn reserve_absent(&mut self, order: Order, observed: Option<Job>) -> Result<u32, Error> {
        if let Some(job) = self.jobs.iter().find(|job| job.order.event == order.event) {
            return Err(Error::Repeated(job.id));
        }
        if let Some(current) = self.active(order.target) {
            if observed != Some(current) || current.stage.busy() {
                return Err(Error::Taken(current.id));
            }
            let mut next = self.clone();
            next.advance(current.id, Stage::Closed(End::Gone), None, order.at);
            let id = next.reserve(order, Stage::Applying)?;
            *self = next;
            return Ok(id);
        }
        self.reserve(order, Stage::Applying)
    }

    /// Vencidas que se pueden intentar, de la más atrasada a la más reciente.
    pub fn due(&self, now: i64) -> Vec<Job> {
        let ready = |job: &&Job| {
            job.order.due <= now && matches!(job.stage, Stage::Scheduled | Stage::Unconfirmed)
        };
        let mut due: Vec<_> = self.jobs.iter().filter(ready).copied().collect();
        due.sort_by_key(|job| job.order.due);
        due
    }

    /// Abiertas. Primero las que esperan a una persona y después por vencimiento.
    pub fn pending(&self) -> Vec<Job> {
        let mut open: Vec<_> = self.jobs.iter().filter(|job| job.stage.open()).collect();
        open.sort_by_key(|job| (!matches!(job.stage, Stage::Review(_)), job.order.due));
        open.into_iter().copied().collect()
    }

    /// Cerradas que siguen en plazo, de la más reciente a la más antigua.
    pub fn closed(&self, target: Option<u64>, days: u16, now: i64) -> Vec<Job> {
        let shown = |job: &&Job| {
            !job.stage.open()
                && job.visible(days, now)
                && target.is_none_or(|target| job.order.target == target)
        };
        let mut closed: Vec<_> = self.jobs.iter().filter(shown).copied().collect();
        closed.sort_by_key(|job| std::cmp::Reverse((job.changed, job.id)));
        closed
    }

    /// Retira las cerradas al cumplirse el plazo y libera las reservas interrumpidas.
    /// Una abierta no vence, porque perderla dejaría un baneo sin fecha.
    pub fn expire(&mut self, days: u16, now: i64) -> bool {
        if now <= 0 {
            return false;
        }
        let before = self.jobs.len();
        self.jobs.retain(|job| job.visible(days, now));
        let mut changed = before != self.jobs.len();
        for job in &mut self.jobs {
            if job.stage.busy() && job.changed.saturating_add(STALE) < now {
                job.stage = interrupted(job.stage);
                job.changed = now;
                job.by = None;
                changed = true;
            }
        }
        changed
    }
}

impl Job {
    /// Las abiertas se ven siempre. Las cerradas, hasta cumplir su plazo de conservación.
    pub fn visible(&self, days: u16, now: i64) -> bool {
        self.stage.open() || now < self.changed.saturating_add(i64::from(days) * DAY)
    }
}
