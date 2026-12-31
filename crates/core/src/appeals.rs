// SPDX-License-Identifier: AGPL-3.0-only
//! Denuncias y apelaciones. Ninguna sanciona ni revierte algo. Solo guardan categorías y
//! referencias, sin texto libre. Los identificadores son opacos y el tiempo es Unix, en segundos.

use crate::history::{Case, DAY, Kind, Outcome, Reason};

#[cfg(test)]
mod tests;

/// Denuncias y apelaciones juntas.
pub const MAX_ENTRIES: usize = 2000;
pub const MAX_LINKS: usize = 5;
/// Respuestas de cada parte en una apelación.
pub const MAX_REPLIES: usize = 4;
/// Denuncias o apelaciones sin terminar de una persona.
pub const MAX_OPEN: usize = 3;
/// Denuncias de una persona en 24 horas, también las retiradas.
pub const MAX_DAILY: usize = 5;
/// Días desde la sanción para apelarla.
pub const APPEAL_DAYS: i64 = 30;
/// Después de estos días sin terminar, se marca como demorada.
pub const REVIEW_DAYS: i64 = 7;
/// Días que se conserva algo sin terminar.
pub const OPEN_DAYS: i64 = 60;
/// Días que se conserva algo terminado. No puede ser menor que `APPEAL_DAYS`, porque permitiría
/// apelar dos veces la misma sanción.
pub const DONE_DAYS: i64 = 30;

/// Quién hace el pedido. El adaptador comprueba `staff` en cada uso.
#[derive(Clone, Copy)]
pub struct Actor {
    pub id: u64,
    pub staff: bool,
}

/// Mensaje señalado como contexto. No se guarda su contenido.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Link {
    pub channel: u64,
    pub message: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Finding {
    Action,
    NoAction,
    Insufficient,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Ground {
    WrongPerson,
    WrongReason,
    Excessive,
    Context,
    Other,
}

/// Es una recomendación. Una persona tiene que aplicarla.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Decision {
    Uphold,
    Reduce,
    Lift,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Statement {
    NeedLink,
    NeedAnswer,
    NeedTime,
    Admit,
    Deny,
    Context,
    Nothing,
}

impl Statement {
    /// Las demás son de quien apela.
    pub fn from_staff(self) -> bool {
        matches!(self, Self::NeedLink | Self::NeedAnswer | Self::NeedTime)
    }
}

// No derivar Debug en lo que sigue. Puede identificar a personas.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Resolution {
    pub finding: Finding,
    /// Caso de moderación sobre la misma persona.
    pub case: Option<u32>,
    pub at: i64,
}

#[derive(Clone, Eq, PartialEq)]
pub struct Report {
    /// Número corto. Nunca se reutiliza.
    pub id: u32,
    /// Pedido que la originó.
    pub event: u64,
    pub reporter: u64,
    pub target: u64,
    pub category: Reason,
    pub at: i64,
    pub links: Vec<Link>,
    pub reviewer: Option<u64>,
    pub resolution: Option<Resolution>,
    pub withdrawn: Option<i64>,
}

impl Report {
    pub fn open(&self) -> bool {
        self.resolution.is_none() && self.withdrawn.is_none()
    }

    pub fn overdue(&self, now: i64) -> bool {
        self.open() && now >= after(self.at, REVIEW_DAYS)
    }

    /// Una denuncia retirada solo se conserva para que retirar no evite el límite diario.
    pub fn expires(&self) -> i64 {
        match (self.withdrawn, self.resolution) {
            (Some(at), _) => after(at, 1),
            (None, Some(done)) => after(done.at, DONE_DAYS),
            (None, None) => after(self.at, OPEN_DAYS),
        }
    }

    fn sound(&self) -> bool {
        self.id > 0
            && self.at > 0
            && self.reporter != self.target
            && self.category != Reason::Unspecified
            && self.links.len() <= MAX_LINKS
            && unique(&self.links)
            && self
                .reviewer
                .is_none_or(|id| id != self.target && id != self.reporter)
            && self.withdrawn.is_none_or(|at| at > 0)
            && self.resolution.is_none_or(|done| {
                done.at > 0
                    && self.reviewer.is_some()
                    && self.withdrawn.is_none()
                    && (done.case.is_none() || done.finding == Finding::Action)
            })
    }
}

/// Copia mínima del caso apelado. Sigue sirviendo si el caso vence.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Sanction {
    pub case: u32,
    /// Distingue el caso de otro con el mismo número en un historial restaurado.
    pub event: u64,
    pub kind: Kind,
    pub author: u64,
    pub at: i64,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Reply {
    pub event: u64,
    pub at: i64,
    pub statement: Statement,
    pub link: Option<Link>,
}

#[derive(Clone, Eq, PartialEq)]
pub struct Appeal {
    /// Número corto. Nunca se reutiliza.
    pub id: u32,
    pub event: u64,
    /// Persona sancionada.
    pub owner: u64,
    /// Es otra persona si el equipo la registró por un contacto externo.
    pub filed_by: u64,
    pub sanction: Sanction,
    pub ground: Ground,
    pub at: i64,
    pub replies: Vec<Reply>,
    pub reviewer: Option<u64>,
    pub decision: Option<Decision>,
    /// Fecha de la decisión, o del cierre si no hubo una.
    pub finished: Option<i64>,
    pub closed: bool,
}

impl Appeal {
    pub fn open(&self) -> bool {
        self.finished.is_none()
    }

    pub fn overdue(&self, now: i64) -> bool {
        self.open() && now >= after(self.at, REVIEW_DAYS)
    }

    pub fn expires(&self) -> i64 {
        self.finished
            .map_or(after(self.at, OPEN_DAYS), |at| after(at, DONE_DAYS))
    }

    /// Ni la persona sancionada ni quien la sancionó pueden revisar.
    fn conflicted(&self, id: u64) -> bool {
        id == self.owner || id == self.sanction.author
    }

    fn sound(&self) -> bool {
        let staff = self.replies.iter().filter(|r| r.statement.from_staff());
        let staff = staff.count();
        self.id > 0
            && self.at > 0
            && self.sanction.at > 0
            && sanctions(self.sanction.kind)
            && (self.filed_by == self.owner || self.filed_by != self.sanction.author)
            && staff <= MAX_REPLIES
            && self.replies.len() - staff <= MAX_REPLIES
            && self.replies.iter().all(|reply| {
                reply.at > 0 && !(reply.statement.from_staff() && reply.link.is_some())
            })
            && self.reviewer.is_none_or(|id| !self.conflicted(id))
            && (self.decision.is_none() || self.reviewer.is_some())
            && self.finished.is_none_or(|at| at > 0)
            && self.finished.is_some() == (self.closed || self.decision.is_some())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// El reloj no es confiable.
    Clock,
    /// No entra otra denuncia o apelación en el archivo.
    Full,
    /// Se alcanzó un límite de la persona o de este pedido.
    Limit,
    /// No existe, venció o quien pregunta no puede saber que existe.
    Unknown,
    /// Solo para el equipo.
    Forbidden,
    /// Quien pide es parte y no puede revisar.
    Conflict,
    /// Hay que tomar la revisión antes.
    Unassigned,
    /// Todavía no hay una decisión.
    Undecided,
    /// Ya terminó.
    Closed,
    /// El caso de moderación es de otra persona o ya no es el mismo.
    Mismatch,
    /// Pasó el plazo para apelar.
    Late,
    /// Ya hay una con ese número para lo mismo.
    Existing(u32),
    /// Ya estaba así.
    Same,
    Invalid,
    Corrupt,
}

/// Datos de una denuncia nueva.
#[derive(Clone, Copy)]
pub struct Complaint {
    /// Repetir el mismo pedido no crea otra.
    pub event: u64,
    pub target: u64,
    pub category: Reason,
    pub link: Option<Link>,
}

/// Datos de una respuesta.
#[derive(Clone, Copy)]
pub struct Answer {
    pub event: u64,
    pub statement: Statement,
    pub link: Option<Link>,
}

// No derivar Debug. Puede identificar a personas.
#[derive(Clone, Default, Eq, PartialEq)]
pub struct Reviews {
    last_report: u32,
    last_appeal: u32,
    /// Ordenadas por número.
    reports: Vec<Report>,
    appeals: Vec<Appeal>,
}

impl Reviews {
    pub fn restore(
        (last_report, reports): (u32, Vec<Report>),
        (last_appeal, appeals): (u32, Vec<Appeal>),
    ) -> Result<Self, Error> {
        let ordered = |ids: Vec<u32>, last: u32| {
            ids.windows(2).all(|pair| pair[0] < pair[1]) && ids.last().is_none_or(|id| *id <= last)
        };
        let mut events: Vec<_> = reports.iter().map(|report| report.event).collect();
        for appeal in &appeals {
            events.push(appeal.event);
            events.extend(appeal.replies.iter().map(|reply| reply.event));
        }
        let mut sanctions: Vec<_> = appeals.iter().map(|a| a.sanction.event).collect();
        let distinct = |items: &mut Vec<u64>| {
            items.sort_unstable();
            items.windows(2).all(|pair| pair[0] != pair[1])
        };
        if reports.len() + appeals.len() > MAX_ENTRIES
            || !ordered(reports.iter().map(|r| r.id).collect(), last_report)
            || !ordered(appeals.iter().map(|a| a.id).collect(), last_appeal)
            || !distinct(&mut events)
            || !distinct(&mut sanctions)
            || !reports.iter().all(Report::sound)
            || !appeals.iter().all(Appeal::sound)
        {
            return Err(Error::Corrupt);
        }
        Ok(Self {
            last_report,
            last_appeal,
            reports,
            appeals,
        })
    }

    /// Último número usado y todas las denuncias, para guardarlas.
    pub fn reports(&self) -> (u32, &[Report]) {
        (self.last_report, &self.reports)
    }

    /// Último número usado y todas las apelaciones, para guardarlas.
    pub fn appeals(&self) -> (u32, &[Appeal]) {
        (self.last_appeal, &self.appeals)
    }

    pub fn expire(&mut self, now: i64) -> bool {
        if now <= 0 {
            return false;
        }
        let before = self.reports.len() + self.appeals.len();
        self.reports.retain(|report| now < report.expires());
        self.appeals.retain(|appeal| now < appeal.expires());
        before != self.reports.len() + self.appeals.len()
    }

    /// Denuncias que hizo una persona, de la más reciente a la más antigua.
    pub fn reported_by(&self, id: u64, now: i64) -> impl Iterator<Item = &Report> {
        let reports = self.reports.iter().rev();
        reports.filter(move |r| r.reporter == id && now > 0 && now < r.expires())
    }

    /// Apelaciones de una persona, de la más reciente a la más antigua.
    pub fn appealed_by(&self, id: u64, now: i64) -> impl Iterator<Item = &Appeal> {
        let appeals = self.appeals.iter().rev();
        appeals.filter(move |a| a.owner == id && now > 0 && now < a.expires())
    }

    /// Denuncias que esta persona del equipo puede revisar, de la más antigua a la más reciente.
    /// Omite las que la nombran, sin indicarlo.
    pub fn report_queue(&self, actor: Actor, now: i64) -> impl Iterator<Item = &Report> {
        self.reports.iter().filter(move |report| {
            actor.staff
                && now > 0
                && now < report.expires()
                && report.open()
                && report.target != actor.id
                && report.reporter != actor.id
        })
    }

    pub fn appeal_queue(&self, actor: Actor, now: i64) -> impl Iterator<Item = &Appeal> {
        self.appeals.iter().filter(move |appeal| {
            actor.staff
                && now > 0
                && now < appeal.expires()
                && appeal.open()
                && !appeal.conflicted(actor.id)
        })
    }

    /// Para el equipo. La persona denunciada recibe lo mismo que si no existiera.
    pub fn report(&self, id: u32, actor: Actor, now: i64) -> Result<&Report, Error> {
        if !actor.staff {
            return Err(Error::Forbidden);
        }
        let found = self.reports.iter().find(|report| {
            report.id == id
                && now > 0
                && now < report.expires()
                && report.withdrawn.is_none()
                && report.target != actor.id
        });
        let report = found.ok_or(Error::Unknown)?;
        if report.reporter == actor.id {
            return Err(Error::Conflict);
        }
        Ok(report)
    }

    /// Para quien apela o para el equipo que no participó de la sanción.
    pub fn appeal(&self, id: u32, actor: Actor, now: i64) -> Result<&Appeal, Error> {
        let found = self.appeals.iter().find(|appeal| {
            appeal.id == id
                && now > 0
                && now < appeal.expires()
                && (appeal.owner == actor.id || actor.staff)
        });
        let appeal = found.ok_or(Error::Unknown)?;
        if appeal.owner != actor.id && appeal.conflicted(actor.id) {
            return Err(Error::Conflict);
        }
        Ok(appeal)
    }

    fn prepare(&mut self, now: i64) -> Result<(), Error> {
        if now <= 0 {
            return Err(Error::Clock);
        }
        self.expire(now);
        Ok(())
    }

    fn room(&self) -> Result<(), Error> {
        if self.reports.len() + self.appeals.len() >= MAX_ENTRIES {
            return Err(Error::Full);
        }
        Ok(())
    }

    /// Devuelve el número. Repetir el mismo pedido devuelve el anterior.
    pub fn file(&mut self, reporter: u64, new: Complaint, now: i64) -> Result<u32, Error> {
        self.prepare(now)?;
        if let Some(report) = self.reports.iter().find(|r| r.event == new.event) {
            return if report.reporter == reporter {
                Ok(report.id)
            } else {
                Err(Error::Invalid)
            };
        }
        if reporter == new.target || new.category == Reason::Unspecified {
            return Err(Error::Invalid);
        }
        let own = || self.reports.iter().filter(|r| r.reporter == reporter);
        if let Some(same) = own().find(|r| r.open() && r.target == new.target) {
            return Err(Error::Existing(same.id));
        }
        if own().filter(|r| r.open()).count() >= MAX_OPEN
            || own().filter(|r| now < after(r.at, 1)).count() >= MAX_DAILY
        {
            return Err(Error::Limit);
        }
        self.room()?;
        let id = self.last_report.checked_add(1).ok_or(Error::Full)?;
        self.last_report = id;
        self.reports.push(Report {
            id,
            event: new.event,
            reporter,
            target: new.target,
            category: new.category,
            at: now,
            links: new.link.into_iter().collect(),
            reviewer: None,
            resolution: None,
            withdrawn: None,
        });
        Ok(id)
    }

    /// Denuncia abierta de quien pide.
    fn own_report(&mut self, id: u32, reporter: u64, now: i64) -> Result<&mut Report, Error> {
        self.prepare(now)?;
        let mut reports = self.reports.iter_mut();
        let report = reports
            .find(|r| r.id == id && r.reporter == reporter)
            .ok_or(Error::Unknown)?;
        if !report.open() {
            return Err(Error::Closed);
        }
        Ok(report)
    }

    pub fn extend(&mut self, id: u32, reporter: u64, link: Link, now: i64) -> Result<(), Error> {
        let report = self.own_report(id, reporter, now)?;
        if report.links.contains(&link) {
            return Err(Error::Same);
        }
        if report.links.len() >= MAX_LINKS {
            return Err(Error::Limit);
        }
        report.links.push(link);
        Ok(())
    }

    /// Borra las referencias y la oculta al equipo.
    pub fn withdraw(&mut self, id: u32, reporter: u64, now: i64) -> Result<(), Error> {
        let report = self.own_report(id, reporter, now)?;
        report.links.clear();
        report.withdrawn = Some(now);
        Ok(())
    }

    /// Denuncia abierta que `actor` puede revisar.
    fn reviewable(&mut self, id: u32, actor: Actor, now: i64) -> Result<&mut Report, Error> {
        self.prepare(now)?;
        if !self.report(id, actor, now)?.open() {
            return Err(Error::Closed);
        }
        let mut reports = self.reports.iter_mut();
        reports.find(|r| r.id == id).ok_or(Error::Unknown)
    }

    /// También releva a quien la tenía, para que una ausencia no la detenga.
    pub fn take(&mut self, id: u32, actor: Actor, now: i64) -> Result<(), Error> {
        let report = self.reviewable(id, actor, now)?;
        if report.reviewer.replace(actor.id) == Some(actor.id) {
            return Err(Error::Same);
        }
        Ok(())
    }

    /// `case` es la acción tomada, si está en el historial.
    pub fn resolve(
        &mut self,
        id: u32,
        actor: Actor,
        finding: Finding,
        case: Option<&Case>,
        now: i64,
    ) -> Result<(), Error> {
        let report = self.reviewable(id, actor, now)?;
        if report.reviewer != Some(actor.id) {
            return Err(Error::Unassigned);
        }
        if let Some(case) = case {
            if finding != Finding::Action {
                return Err(Error::Invalid);
            }
            if case.act.target != Some(report.target) || !effective(case) {
                return Err(Error::Mismatch);
            }
        }
        report.resolution = Some(Resolution {
            finding,
            case: case.map(|case| case.id),
            at: now,
        });
        Ok(())
    }

    /// Abre una apelación para `owner`, que tiene que ser la persona sancionada. El equipo puede
    /// registrar la de alguien que ya no está, salvo quien la sancionó.
    pub fn contest(
        &mut self,
        event: u64,
        actor: Actor,
        owner: u64,
        case: &Case,
        ground: Ground,
        now: i64,
    ) -> Result<u32, Error> {
        self.prepare(now)?;
        if let Some(appeal) = self.appeals.iter().find(|a| a.event == event) {
            return if appeal.filed_by == actor.id && appeal.sanction.event == case.act.event {
                Ok(appeal.id)
            } else {
                Err(Error::Invalid)
            };
        }
        if actor.id != owner && !actor.staff {
            return Err(Error::Forbidden);
        }
        if case.act.target != Some(owner) {
            return Err(Error::Unknown);
        }
        if actor.id != owner && actor.id == case.act.author {
            return Err(Error::Conflict);
        }
        if !sanctions(case.act.kind) || !effective(case) {
            return Err(Error::Invalid);
        }
        let mut own = self.appeals.iter().filter(|a| a.owner == owner);
        if let Some(same) = own.clone().find(|a| a.sanction.event == case.act.event) {
            return Err(Error::Existing(same.id));
        }
        if now >= after(case.act.at, APPEAL_DAYS) {
            return Err(Error::Late);
        }
        if own.by_ref().filter(|a| a.open()).count() >= MAX_OPEN {
            return Err(Error::Limit);
        }
        self.room()?;
        let id = self.last_appeal.checked_add(1).ok_or(Error::Full)?;
        self.last_appeal = id;
        self.appeals.push(Appeal {
            id,
            event,
            owner,
            filed_by: actor.id,
            sanction: Sanction {
                case: case.id,
                event: case.act.event,
                kind: case.act.kind,
                author: case.act.author,
                at: case.act.at,
            },
            ground,
            at: now,
            replies: Vec::new(),
            reviewer: None,
            decision: None,
            finished: None,
            closed: false,
        });
        Ok(id)
    }

    /// Apelación que `actor` puede ver.
    fn visible(&mut self, id: u32, actor: Actor, now: i64) -> Result<&mut Appeal, Error> {
        self.prepare(now)?;
        self.appeal(id, actor, now)?;
        let mut appeals = self.appeals.iter_mut();
        appeals.find(|a| a.id == id).ok_or(Error::Unknown)
    }

    /// Como `visible`, pero sin terminar y para revisarla.
    fn judged(&mut self, id: u32, actor: Actor, now: i64) -> Result<&mut Appeal, Error> {
        if !actor.staff {
            return Err(Error::Forbidden);
        }
        let appeal = self.visible(id, actor, now)?;
        if appeal.conflicted(actor.id) {
            return Err(Error::Conflict);
        }
        if !appeal.open() {
            return Err(Error::Closed);
        }
        Ok(appeal)
    }

    /// El adaptador comprueba que `reviewer` sea del equipo.
    pub fn assign(&mut self, id: u32, actor: Actor, reviewer: u64, now: i64) -> Result<(), Error> {
        let appeal = self.judged(id, actor, now)?;
        if appeal.conflicted(reviewer) {
            return Err(Error::Conflict);
        }
        if appeal.reviewer.replace(reviewer) == Some(reviewer) {
            return Err(Error::Same);
        }
        Ok(())
    }

    /// Responde quien apela o quien tiene la revisión. Cada parte tiene sus propias respuestas.
    pub fn reply(&mut self, id: u32, actor: Actor, new: Answer, now: i64) -> Result<(), Error> {
        let appeal = self.visible(id, actor, now)?;
        let staff = appeal.owner != actor.id;
        if new.statement.from_staff() != staff || (staff && new.link.is_some()) {
            return Err(Error::Invalid);
        }
        if appeal.replies.iter().any(|r| r.event == new.event) {
            return Ok(());
        }
        if !appeal.open() {
            return Err(Error::Closed);
        }
        if staff && appeal.reviewer != Some(actor.id) {
            return Err(Error::Unassigned);
        }
        let sent = appeal.replies.iter();
        let sent = sent.filter(|r| r.statement.from_staff() == staff);
        if sent.count() >= MAX_REPLIES {
            return Err(Error::Limit);
        }
        appeal.replies.push(Reply {
            event: new.event,
            at: now,
            statement: new.statement,
            link: new.link,
        });
        Ok(())
    }

    /// `current` es el caso que hoy tiene ese número en el historial. Ausente si ya venció.
    pub fn decide(
        &mut self,
        id: u32,
        actor: Actor,
        decision: Decision,
        current: Option<&Case>,
        now: i64,
    ) -> Result<(), Error> {
        let appeal = self.judged(id, actor, now)?;
        if appeal.reviewer != Some(actor.id) {
            return Err(Error::Unassigned);
        }
        if current.is_some_and(|case| {
            case.id != appeal.sanction.case
                || case.act.event != appeal.sanction.event
                || case.act.target != Some(appeal.owner)
        }) {
            return Err(Error::Mismatch);
        }
        appeal.decision = Some(decision);
        appeal.finished = Some(now);
        Ok(())
    }

    /// Quien apela puede desistir en cualquier momento. El equipo cierra después de decidir.
    pub fn close(&mut self, id: u32, actor: Actor, now: i64) -> Result<(), Error> {
        let appeal = self.visible(id, actor, now)?;
        if appeal.closed {
            return Err(Error::Same);
        }
        if appeal.owner != actor.id {
            if appeal.reviewer != Some(actor.id) {
                return Err(Error::Unassigned);
            }
            if appeal.decision.is_none() {
                return Err(Error::Undecided);
            }
        }
        appeal.closed = true;
        appeal.finished.get_or_insert(now);
        Ok(())
    }
}

/// Se puede apelar ahora. No indica si ya se apeló.
pub fn appealable(case: &Case, now: i64) -> bool {
    sanctions(case.act.kind) && effective(case) && now < after(case.act.at, APPEAL_DAYS)
}

fn sanctions(kind: Kind) -> bool {
    matches!(kind, Kind::Timeout | Kind::Kick | Kind::Ban)
}

/// La acción ocurrió o pudo haber ocurrido.
fn effective(case: &Case) -> bool {
    matches!(case.outcome, Outcome::Done | Outcome::Uncertain)
}

fn after(at: i64, days: i64) -> i64 {
    at.saturating_add(days * DAY)
}

fn unique<T: PartialEq>(items: &[T]) -> bool {
    items
        .iter()
        .enumerate()
        .all(|(index, item)| !items[..index].contains(item))
}
