// SPDX-License-Identifier: AGPL-3.0-only
//! Roles entregados por un plazo. Cada uno se anota antes de entregarlo y antes de retirarlo, y
//! solo se retira lo que entregó el bot.
//! Los identificadores son opacos y el tiempo es Unix, en segundos.

#[cfg(test)]
mod tests;

pub const MAX_LOANS: usize = 500;
pub const MIN_TERM: i64 = 30 * 60;
pub const MAX_TERM: i64 = 90 * 86_400;
/// Las terminadas se conservan este tiempo.
pub const RETENTION: i64 = 7 * 86_400;
/// Una reserva más vieja quedó interrumpida. Ningún pedido a la plataforma dura tanto.
pub const STALE: i64 = 5 * 60;
/// Margen para que un pedido sin respuesta termine de aplicarse antes de comprobarlo.
const SETTLING: i64 = 60;
/// Pausa entre dos intentos de retirar un rol que la plataforma no permitió.
const RETRY: i64 = 60 * 60;

/// Por qué hace falta una persona.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Why {
    /// La plataforma no permitió retirarlo.
    Refused,
    /// La entrega no se confirmó a tiempo. El rol pudo darlo otra persona.
    Doubtful,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum End {
    /// El bot lo retiró.
    Taken,
    /// La persona ya no lo tenía.
    Removed,
    /// El equipo decidió dejarlo sin vencimiento.
    Kept,
    /// No llegó a entregarse.
    Rejected,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stage {
    /// Reservada antes de entregar el rol.
    Giving,
    Active,
    /// No se sabe si se entregó.
    Unconfirmed,
    /// Reservada antes de retirarlo.
    Taking,
    Review(Why),
    Closed(End),
}

impl Stage {
    pub fn open(self) -> bool {
        !matches!(self, Self::Closed(_))
    }

    /// Hay un pedido en curso.
    pub fn busy(self) -> bool {
        matches!(self, Self::Giving | Self::Taking)
    }

    fn leads_to(self, next: Self) -> bool {
        match self {
            Self::Giving => matches!(
                next,
                Self::Active | Self::Unconfirmed | Self::Closed(End::Rejected)
            ),
            Self::Unconfirmed => matches!(
                next,
                Self::Active | Self::Taking | Self::Review(Why::Doubtful) | Self::Closed(_)
            ),
            Self::Taking => matches!(
                next,
                Self::Active | Self::Review(Why::Refused) | Self::Closed(End::Taken | End::Removed)
            ),
            Self::Active | Self::Review(_) => {
                matches!(next, Self::Taking | Self::Closed(End::Removed | End::Kept))
            }
            Self::Closed(_) => false,
        }
    }
}

// No derivar Debug en lo que sigue. Identifica a personas.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Order {
    /// Pedido que la originó.
    pub event: u64,
    pub person: u64,
    pub role: u64,
    pub author: u64,
    pub at: i64,
    pub due: i64,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Loan {
    /// Número corto. Nunca se reutiliza.
    pub id: u32,
    pub order: Order,
    pub stage: Stage,
    /// Último cambio de estado.
    pub changed: i64,
}

/// Qué hacer según lo que tiene la persona ahora.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Step {
    /// Retirar el rol.
    Take,
    /// Cambiar solo la tarea.
    Move(Stage),
    Wait,
}

impl Loan {
    pub fn settle(&self, holds: bool, now: i64) -> Step {
        match (self.stage, holds) {
            (Stage::Giving | Stage::Taking | Stage::Closed(_), _) => Step::Wait,
            (Stage::Unconfirmed, false) => Step::Move(Stage::Closed(End::Rejected)),
            (_, false) => Step::Move(Stage::Closed(End::Removed)),
            // Antes del pedido no tenía el rol. Con poco tiempo en el medio, lo dio el bot.
            (Stage::Unconfirmed, true) if now < self.changed.saturating_add(STALE) => {
                Step::Move(Stage::Active)
            }
            (Stage::Unconfirmed, true) => Step::Move(Stage::Review(Why::Doubtful)),
            (Stage::Review(Why::Doubtful), true) => Step::Wait,
            (Stage::Active | Stage::Review(Why::Refused), true) => Step::Take,
        }
    }

    fn pending(&self, now: i64) -> bool {
        let since = |wait: i64| self.changed.saturating_add(wait) <= now;
        match self.stage {
            Stage::Active => self.order.due <= now,
            Stage::Unconfirmed => since(SETTLING),
            Stage::Review(Why::Refused) => since(RETRY),
            _ => false,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// El reloj no es confiable.
    Clock,
    /// Plazo o identificadores fuera de los límites.
    Invalid,
    /// Ese pedido ya creó esta tarea.
    Repeated(u32),
    /// Esa persona ya tiene este rol con vencimiento.
    Taken(u32),
    Full,
    Corrupt,
}

#[derive(Clone, Default, Eq, PartialEq)]
pub struct Loans {
    last: u32,
    /// Ordenadas por número.
    loans: Vec<Loan>,
}

fn known(order: &Order) -> bool {
    order.at > 0 && ![order.event, order.person, order.role, order.author].contains(&0)
}

/// Un pedido interrumpido pudo haber ocurrido. Antes de repetirlo se mira qué tiene la persona.
fn interrupted(stage: Stage) -> Stage {
    match stage {
        Stage::Giving => Stage::Unconfirmed,
        Stage::Taking => Stage::Active,
        stage => stage,
    }
}

impl Loans {
    pub fn restore(last: u32, mut loans: Vec<Loan>) -> Result<Self, Error> {
        let clash = |one: &Loan, two: &Loan| {
            let same = (one.order.person, one.order.role) == (two.order.person, two.order.role);
            one.order.event == two.order.event || same && one.stage.open() && two.stage.open()
        };
        if loans.len() > MAX_LOANS
            || loans.windows(2).any(|pair| pair[0].id >= pair[1].id)
            || loans.last().is_some_and(|loan| loan.id > last)
            || loans.iter().any(|loan| {
                loan.id == 0 || loan.changed <= 0 || loan.order.due <= 0 || !known(&loan.order)
            })
            || loans
                .iter()
                .enumerate()
                .any(|(index, one)| loans[index + 1..].iter().any(|two| clash(one, two)))
        {
            return Err(Error::Corrupt);
        }
        for loan in &mut loans {
            loan.stage = interrupted(loan.stage);
        }
        Ok(Self { last, loans })
    }

    /// Último número usado y todas las tareas, para guardarlas.
    pub fn entries(&self) -> (u32, &[Loan]) {
        (self.last, &self.loans)
    }

    pub fn find(&self, id: u32) -> Option<&Loan> {
        self.loans.iter().find(|loan| loan.id == id)
    }

    /// Anota la entrega antes de pedirla. Con el registro lleno se retira la terminada más
    /// antigua. Nunca una abierta.
    pub fn reserve(&mut self, order: Order) -> Result<u32, Error> {
        if order.at <= 0 {
            return Err(Error::Clock);
        }
        let term = order.due.saturating_sub(order.at);
        if !known(&order) || !(MIN_TERM..=MAX_TERM).contains(&term) {
            return Err(Error::Invalid);
        }
        for loan in &self.loans {
            if loan.order.event == order.event {
                return Err(Error::Repeated(loan.id));
            }
            let same = (loan.order.person, loan.order.role) == (order.person, order.role);
            if same && loan.stage.open() {
                return Err(Error::Taken(loan.id));
            }
        }
        let id = self.last.checked_add(1).ok_or(Error::Full)?;
        if self.loans.len() >= MAX_LOANS {
            let oldest = self.loans.iter().position(|loan| !loan.stage.open());
            self.loans.remove(oldest.ok_or(Error::Full)?);
        }
        self.last = id;
        self.loans.push(Loan {
            id,
            order,
            stage: Stage::Giving,
            changed: order.at,
        });
        Ok(id)
    }

    /// Única forma de cambiar un estado. `false` si no corresponde.
    pub fn advance(&mut self, id: u32, next: Stage, now: i64) -> bool {
        match self.loans.iter_mut().find(|loan| loan.id == id) {
            Some(loan) if now > 0 && loan.stage.leads_to(next) => {
                loan.stage = next;
                loan.changed = now;
                true
            }
            _ => false,
        }
    }

    /// Suma tiempo a una entrega vigente. Devuelve el vencimiento nuevo.
    pub fn extend(&mut self, id: u32, seconds: i64, now: i64) -> Option<i64> {
        let loan = self.loans.iter_mut().find(|loan| loan.id == id)?;
        let due = loan.order.due.checked_add(seconds)?;
        let valid = seconds > 0
            && loan.stage == Stage::Active
            && now > 0
            && now < loan.order.due
            && due <= now.saturating_add(MAX_TERM);
        valid.then(|| {
            loan.order.due = due;
            due
        })
    }

    /// Una persona pidió terminarla ahora. Si el pedido falla, se sigue intentando.
    pub fn hasten(&mut self, id: u32, now: i64) {
        if let Some(loan) = self.loans.iter_mut().find(|loan| loan.id == id) {
            loan.order.due = loan.order.due.min(now);
        }
    }

    /// Cierra lo que vigilaba un rol que la persona ya no tiene.
    pub fn removed(&mut self, person: u64, role: u64, now: i64) -> bool {
        let watched = self.watching(person, role).map(|loan| loan.id);
        watched.is_some_and(|id| self.advance(id, Stage::Closed(End::Removed), now))
    }

    /// Entrega sin terminar de este rol a esta persona.
    pub fn watching(&self, person: u64, role: u64) -> Option<&Loan> {
        self.of(person).find(|loan| loan.order.role == role)
    }

    /// Entregas sin terminar de una persona.
    pub fn of(&self, person: u64) -> impl Iterator<Item = &Loan> {
        let mine = move |loan: &&Loan| loan.order.person == person && loan.stage.open();
        self.loans.iter().filter(mine)
    }

    /// Lo que hay que resolver ahora, de lo más atrasado a lo más reciente.
    pub fn due(&self, now: i64) -> Vec<Loan> {
        let ready = self.loans.iter().filter(|loan| loan.pending(now));
        let mut due: Vec<_> = ready.copied().collect();
        due.sort_by_key(|loan| (matches!(loan.stage, Stage::Review(_)), loan.order.due));
        due
    }

    /// Abiertas. Primero las que esperan a una persona y después por vencimiento.
    pub fn open(&self) -> Vec<Loan> {
        let open = self.loans.iter().filter(|loan| loan.stage.open());
        let mut open: Vec<_> = open.copied().collect();
        open.sort_by_key(|loan| (!matches!(loan.stage, Stage::Review(_)), loan.order.due));
        open
    }

    /// Olvida todo lo de una persona que se fue, si es anterior a ese momento.
    pub fn depart(&mut self, person: u64, until: i64) -> bool {
        let before = self.loans.len();
        self.loans
            .retain(|loan| loan.order.person != person || loan.order.at > until);
        before != self.loans.len()
    }

    /// Borra a pedido de la persona lo que ya terminó. Lo abierto hace falta para retirar el rol.
    pub fn erase(&mut self, person: u64) -> bool {
        let before = self.loans.len();
        self.loans
            .retain(|loan| loan.order.person != person || loan.stage.open());
        before != self.loans.len()
    }

    /// Retira las terminadas al cumplirse su plazo y libera las reservas interrumpidas.
    pub fn expire(&mut self, now: i64) -> bool {
        if now <= 0 {
            return false;
        }
        let before = self.loans.len();
        self.loans
            .retain(|loan| loan.stage.open() || now < loan.changed.saturating_add(RETENTION));
        let mut changed = before != self.loans.len();
        for loan in &mut self.loans {
            // Se conserva la hora del pedido: dice cuánto se puede confiar en lo que se vea después.
            if loan.stage.busy() && loan.changed.saturating_add(STALE) < now {
                loan.stage = interrupted(loan.stage);
                changed = true;
            }
        }
        changed
    }
}
