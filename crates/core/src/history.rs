// SPDX-License-Identifier: AGPL-3.0-only
//! Historial de acciones de moderación. Empieza apagado y cada caso vence. Un caso se reserva
//! antes de actuar y se confirma después, para no perder ni repetir una sanción.
//! Los identificadores son opacos y el tiempo es Unix, en segundos.

#[cfg(test)]
mod tests;

pub const MAX_CASES: usize = 2000;
pub const MAX_NOTES: usize = 10;
/// Unidades UTF-16 de cada nota.
pub const MAX_TEXT: usize = 300;
pub const MAX_LINKS: usize = 5;
pub const MAX_CHANGES: usize = 20;
pub const MAX_EXCLUDED: usize = 20;
pub const DAY: i64 = 86_400;
pub const MIN_DAYS: u16 = 7;
pub const MAX_DAYS: u16 = 90;
pub const DEFAULT_DAYS: u16 = 30;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Timeout,
    EndTimeout,
    Kick,
    Ban,
    Unban,
    Purge,
}

impl Kind {
    pub const ALL: [Self; 6] = [
        Self::Timeout,
        Self::EndTimeout,
        Self::Kick,
        Self::Ban,
        Self::Unban,
        Self::Purge,
    ];
}

/// Motivo categórico. El historial no guarda el texto libre que recibe Discord.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Reason {
    #[default]
    Unspecified,
    Spam,
    Harassment,
    Content,
    Impersonation,
    Other,
}

impl Reason {
    pub const ALL: [Self; 6] = [
        Self::Unspecified,
        Self::Spam,
        Self::Harassment,
        Self::Content,
        Self::Impersonation,
        Self::Other,
    ];
}

/// Qué pasó con la acción en la plataforma.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    /// Reservada. Todavía no se sabe el resultado.
    Pending,
    Done,
    /// La plataforma la rechazó. No tuvo efecto.
    Failed,
    /// La respuesta se perdió. Una persona tiene que revisarla.
    Uncertain,
}

// No derivar Debug en lo que sigue. Puede identificar a personas.
#[derive(Clone, Eq, PartialEq)]
pub struct Note {
    pub author: u64,
    pub at: i64,
    pub text: Box<str>,
}

/// Valor anterior de algo que se corrigió. El actual está en el caso.
#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Previous {
    Reason(Reason),
    Outcome(Outcome),
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Change {
    pub author: u64,
    pub at: i64,
    pub previous: Previous,
}

/// Acción que se quiere registrar.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Act {
    /// Pedido que la originó. Repetirlo no crea otro caso.
    pub event: u64,
    pub kind: Kind,
    /// Ausente al limpiar mensajes de varias personas.
    pub target: Option<u64>,
    pub author: u64,
    pub channel: u64,
    pub at: i64,
}

#[derive(Clone, Eq, PartialEq)]
pub struct Case {
    /// Número corto. Nunca se reutiliza.
    pub id: u32,
    pub act: Act,
    pub outcome: Outcome,
    pub reason: Reason,
    pub resolved: bool,
    pub notes: Vec<Note>,
    pub links: Vec<u32>,
    pub changes: Vec<Change>,
}

#[derive(Clone, Eq, PartialEq)]
pub struct Rules {
    pub enabled: bool,
    /// Días que se conserva un caso desde su fecha.
    pub days: u16,
    /// Acciones que no se registran.
    pub ignored: Vec<Kind>,
    /// Canales cuyas órdenes no se registran.
    pub excluded: Vec<u64>,
    /// Canal que recibe un aviso sin personas ni motivos.
    pub destination: Option<u64>,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            enabled: false,
            days: DEFAULT_DAYS,
            ignored: Vec::new(),
            excluded: Vec::new(),
            destination: None,
        }
    }
}

impl Rules {
    fn valid(&self) -> bool {
        (MIN_DAYS..=MAX_DAYS).contains(&self.days)
            && self.excluded.len() <= MAX_EXCLUDED
            && unique(&self.excluded)
            && unique(&self.ignored)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// El reloj no es confiable.
    Clock,
    Full,
    /// No existe o ya venció.
    Unknown,
    /// Un caso resuelto solo se rectifica.
    Resolved,
    /// Sigue reservado. No hay nada que corregir todavía.
    Pending,
    Invalid,
    /// Ya tenía ese valor.
    Same,
    Corrupt,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reserved {
    /// El registro está apagado o la acción está excluida.
    Skipped,
    New(u32),
    /// El mismo pedido ya tiene un caso. No hay que volver a actuar.
    Repeated(u32),
}

/// Condiciones de búsqueda. Las ausentes no filtran.
#[derive(Clone, Copy, Default)]
pub struct Filter {
    pub target: Option<u64>,
    pub author: Option<u64>,
    pub kind: Option<Kind>,
    pub open_only: bool,
}

// No derivar Debug. Puede identificar a personas.
#[derive(Clone, Default, Eq, PartialEq)]
pub struct History {
    rules: Rules,
    /// Último número usado.
    last: u32,
    /// Ordenados por número.
    cases: Vec<Case>,
}

impl History {
    /// Lo que quedó reservado al interrumpirse el proceso pasa a revisión humana.
    pub fn restore(rules: Rules, last: u32, mut cases: Vec<Case>) -> Result<Self, Error> {
        let ordered = cases.windows(2).all(|pair| pair[0].id < pair[1].id);
        let mut events: Vec<_> = cases.iter().map(|case| case.act.event).collect();
        events.sort_unstable();
        let repeated = events.windows(2).any(|pair| pair[0] == pair[1]);
        let within = cases.last().is_none_or(|case| case.id <= last);
        if !rules.valid()
            || cases.len() > MAX_CASES
            || !ordered
            || repeated
            || !within
            || !cases.iter().all(|case| sound(case, last))
        {
            return Err(Error::Corrupt);
        }
        for case in &mut cases {
            if case.outcome == Outcome::Pending {
                case.outcome = Outcome::Uncertain;
            }
        }
        Ok(Self { rules, last, cases })
    }

    pub fn rules(&self) -> &Rules {
        &self.rules
    }

    /// Reemplaza las reglas. Acortar el plazo también alcanza a los casos anteriores.
    pub fn configure(&mut self, rules: Rules) -> Result<(), Error> {
        if !rules.valid() {
            return Err(Error::Invalid);
        }
        self.rules = rules;
        Ok(())
    }

    /// Último número usado y todos los casos, para guardarlos.
    pub fn entries(&self) -> (u32, &[Case]) {
        (self.last, &self.cases)
    }

    pub fn expires(&self, case: &Case) -> i64 {
        case.act.at + i64::from(self.rules.days) * DAY
    }

    /// Los pendientes no vencen, porque falta saber si la acción ocurrió.
    pub fn expire(&mut self, now: i64) -> bool {
        if now <= 0 {
            return false;
        }
        let before = self.cases.len();
        let life = i64::from(self.rules.days) * DAY;
        self.cases
            .retain(|case| case.outcome == Outcome::Pending || now < case.act.at + life);
        if before == self.cases.len() {
            return false;
        }
        let ids: Vec<_> = self.cases.iter().map(|case| case.id).collect();
        for case in &mut self.cases {
            case.links.retain(|link| ids.binary_search(link).is_ok());
        }
        true
    }

    /// Anota la acción antes de hacerla. Con el registro lleno se retira el caso resuelto más
    /// antiguo. Nunca uno abierto.
    pub fn reserve(&mut self, act: Act, reason: Reason) -> Result<Reserved, Error> {
        if let Some(case) = self.cases.iter().find(|case| case.act.event == act.event) {
            return Ok(Reserved::Repeated(case.id));
        }
        let rules = &self.rules;
        if !rules.enabled
            || rules.ignored.contains(&act.kind)
            || rules.excluded.contains(&act.channel)
        {
            return Ok(Reserved::Skipped);
        }
        if act.at <= 0 {
            return Err(Error::Clock);
        }
        self.expire(act.at);
        let id = self.last.checked_add(1).ok_or(Error::Full)?;
        if self.cases.len() >= MAX_CASES {
            let oldest = self.cases.iter().position(|case| case.resolved);
            let removed = self.cases.remove(oldest.ok_or(Error::Full)?).id;
            for case in &mut self.cases {
                case.links.retain(|link| *link != removed);
            }
        }
        self.last = id;
        self.cases.push(Case {
            id,
            act,
            outcome: Outcome::Pending,
            reason,
            resolved: false,
            notes: Vec::new(),
            links: Vec::new(),
            changes: Vec::new(),
        });
        Ok(Reserved::New(id))
    }

    /// Anota el resultado de una reserva. No cambia uno que ya se conocía.
    pub fn settle(&mut self, id: u32, outcome: Outcome) -> bool {
        match self.cases.iter_mut().find(|case| case.id == id) {
            Some(case) if case.outcome == Outcome::Pending && outcome != Outcome::Pending => {
                case.outcome = outcome;
                true
            }
            _ => false,
        }
    }

    pub fn find(&self, id: u32, now: i64) -> Option<&Case> {
        self.cases
            .iter()
            .find(|case| case.id == id && self.current(case, now))
    }

    fn current(&self, case: &Case, now: i64) -> bool {
        now > 0 && (case.outcome == Outcome::Pending || now < self.expires(case))
    }

    /// Del más reciente al más antiguo.
    pub fn search(&self, filter: Filter, now: i64) -> impl Iterator<Item = &Case> {
        self.cases.iter().rev().filter(move |case| {
            self.current(case, now)
                && filter.target.is_none_or(|id| case.act.target == Some(id))
                && filter.author.is_none_or(|id| case.act.author == id)
                && filter.kind.is_none_or(|kind| case.act.kind == kind)
                && !(filter.open_only && case.resolved)
        })
    }

    fn change(&mut self, id: u32, now: i64) -> Result<&mut Case, Error> {
        if now <= 0 {
            return Err(Error::Clock);
        }
        self.find(id, now).ok_or(Error::Unknown)?;
        let case = self.cases.iter_mut().find(|case| case.id == id);
        case.ok_or(Error::Unknown)
    }

    fn open(&mut self, id: u32, now: i64) -> Result<&mut Case, Error> {
        let case = self.change(id, now)?;
        if case.resolved {
            return Err(Error::Resolved);
        }
        Ok(case)
    }

    /// Cambia el motivo de un caso abierto y conserva el anterior.
    pub fn classify(
        &mut self,
        id: u32,
        author: u64,
        reason: Reason,
        now: i64,
    ) -> Result<(), Error> {
        let case = self.open(id, now)?;
        revise(case, author, now, Correction::Reason(reason))
    }

    pub fn annotate(&mut self, id: u32, author: u64, text: &str, now: i64) -> Result<(), Error> {
        let case = self.open(id, now)?;
        if !valid_text(text) {
            return Err(Error::Invalid);
        }
        if case.notes.len() >= MAX_NOTES {
            return Err(Error::Full);
        }
        case.notes.push(Note {
            author,
            at: now,
            text: text.into(),
        });
        Ok(())
    }

    /// El vínculo se ve desde los dos casos.
    pub fn link(&mut self, one: u32, other: u32, now: i64) -> Result<(), Error> {
        if one == other {
            return Err(Error::Invalid);
        }
        for (id, new) in [(one, other), (other, one)] {
            let case = self.open(id, now)?;
            if case.links.contains(&new) {
                return Err(Error::Same);
            }
            if case.links.len() >= MAX_LINKS {
                return Err(Error::Full);
            }
        }
        for (id, new) in [(one, other), (other, one)] {
            self.open(id, now)?.links.push(new);
        }
        Ok(())
    }

    pub fn resolve(&mut self, id: u32, now: i64) -> Result<(), Error> {
        let case = self.open(id, now)?;
        if case.outcome == Outcome::Pending {
            return Err(Error::Pending);
        }
        case.resolved = true;
        Ok(())
    }

    /// Corrige un caso, también si está resuelto. Siempre conserva el valor anterior.
    pub fn rectify(
        &mut self,
        id: u32,
        author: u64,
        correction: Correction,
        now: i64,
    ) -> Result<(), Error> {
        let case = self.change(id, now)?;
        if case.outcome == Outcome::Pending {
            return Err(Error::Pending);
        }
        revise(case, author, now, correction)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Correction {
    Reason(Reason),
    Outcome(Outcome),
}

fn revise(case: &mut Case, author: u64, at: i64, correction: Correction) -> Result<(), Error> {
    let previous = match correction {
        Correction::Reason(new) if new == case.reason => return Err(Error::Same),
        Correction::Outcome(new) if new == case.outcome => return Err(Error::Same),
        // Un resultado conocido no vuelve a quedar en espera.
        Correction::Outcome(Outcome::Pending) => return Err(Error::Invalid),
        Correction::Reason(_) => Previous::Reason(case.reason),
        Correction::Outcome(_) => Previous::Outcome(case.outcome),
    };
    if case.changes.len() >= MAX_CHANGES {
        return Err(Error::Full);
    }
    case.changes.push(Change {
        author,
        at,
        previous,
    });
    match correction {
        Correction::Reason(new) => case.reason = new,
        Correction::Outcome(new) => case.outcome = new,
    }
    Ok(())
}

fn valid_text(text: &str) -> bool {
    !text.trim().is_empty() && text.encode_utf16().count() <= MAX_TEXT
}

fn unique<T: PartialEq>(items: &[T]) -> bool {
    items
        .iter()
        .enumerate()
        .all(|(index, item)| !items[..index].contains(item))
}

fn sound(case: &Case, last: u32) -> bool {
    case.id > 0
        && case.act.at > 0
        && case.notes.len() <= MAX_NOTES
        && case.notes.iter().all(|note| valid_text(&note.text))
        && case.changes.len() <= MAX_CHANGES
        && case.links.len() <= MAX_LINKS
        && unique(&case.links)
        && case
            .links
            .iter()
            .all(|link| *link != case.id && *link <= last)
}
