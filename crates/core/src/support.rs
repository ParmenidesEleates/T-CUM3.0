// SPDX-License-Identifier: AGPL-3.0-only
//! Casos privados de una comunidad. El adaptador verifica el origen y aporta
//! identidades opacas y tiempo Unix. Los textos nunca forman parte de una lista.

use std::{collections::HashSet, hash::Hash, sync::Arc};

mod service;

use crate::fold;
pub use service::*;

pub const RETENTION_SECONDS: i64 = 30 * 86_400;
pub const MAX_CASES: usize = 100;
pub const MAX_NOTES: usize = 20;
pub const MAX_TEXT: usize = 400;
pub const PAGE_SIZE: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Personal,
    Staff,
}

/// Solo la aplicación puede conceder la capacidad de atender a terceros.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Actor<'a, User> {
    Member(User),
    Staff(Agent<'a, User>),
}

impl<User> Actor<'_, User> {
    fn scope(&self) -> Scope {
        match self {
            Self::Member(_) => Scope::Personal,
            Self::Staff(_) => Scope::Staff,
        }
    }
}

/// Asignación consultada antes de pedir a Discord los roles del responsable.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Assignment<User, Id> {
    pub id: Id,
    pub person: User,
    pub area: Option<u32>,
    revision: u64,
}

pub struct CheckedHolder<User, Id> {
    pub assignment: Assignment<User, Id>,
    pub current: Option<Colleague<User>>,
}

pub enum Request<User, Id> {
    Enable(bool),
    Open(String),
    List(usize),
    Read {
        id: Id,
        page: Option<usize>,
    },
    Reply {
        id: Id,
        text: String,
    },
    Close(Id),
    Delete {
        id: Id,
        confirmed: bool,
    },
    // De quien abre el caso.
    Alerts(bool),
    /// Áreas que puede elegir.
    Areas,
    Categorize(String, Option<CheckedHolder<User, Id>>),
    Reopen(Id),
    Rate {
        id: Id,
        score: u8,
    },
    /// Todo el caso propio.
    Export(Id),
    // Del equipo.
    Queues,
    EditArea(AreaEdit),
    Take {
        id: Id,
        /// Quien lo tiene y ya no puede atenderlo, según lo comprobó el adaptador.
        lapsed: Option<CheckedHolder<User, Id>>,
    },
    Assign {
        id: Id,
        to: Colleague<User>,
    },
    Transfer {
        id: Id,
        to: Option<Colleague<User>>,
        area: Option<String>,
    },
    Escalate(Id),
    Prioritize {
        id: Id,
        priority: Priority,
    },
    Label {
        id: Id,
        tag: Option<Tag>,
    },
    Templates,
    Template(String),
    SaveTemplate {
        name: String,
        text: String,
    },
    DropTemplate(String),
    SendTemplate {
        id: Id,
        name: String,
    },
    Stats,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Forbidden,
    Disabled,
    NotFound,
    Closed,
    Unconfirmed,
    InvalidText,
    InvalidPage,
    InvalidTime,
    Pending,
    Full,
    ThreadFull,
    Duplicate,
    Corrupt,
    /// La persona no tiene un caso abierto.
    NoneOpen,
    StillOpen,
    InvalidScore,
    /// Otra persona es la responsable.
    Held,
    /// Ya estaba así.
    Same,
    /// Esa persona no puede atender el área.
    Unreachable,
    NoArea,
    NoEscalation,
    NoTemplate,
    InvalidName,
    TooMany,
}

// No derivar Debug en estructuras con datos privados.
#[derive(Clone, PartialEq, Eq)]
pub struct Note<Id> {
    pub id: Id,
    pub at: i64,
    pub from: Scope,
    pub text: Arc<str>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Case<User, Id> {
    pub owner: User,
    pub closed: bool,
    /// La primera nota identifica la consulta y determina el vencimiento.
    pub notes: Vec<Note<Id>>,
    pub track: Track<User>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Summary<User, Id> {
    pub id: Id,
    pub opened: i64,
    pub closed: bool,
    pub last_from: Scope,
    pub count: usize,
    pub place: Place,
    /// Las tres que siguen, solo para el equipo.
    pub priority: Priority,
    pub tag: Option<Tag>,
    pub holder: Option<User>,
    /// Solo para quien abrió el caso.
    pub notice: Notice,
    pub alerts: bool,
}

#[derive(PartialEq, Eq)]
pub enum Response<User, Id> {
    Enabled(bool),
    Opened(Id),
    Listed {
        items: Vec<Summary<User, Id>>,
        pages: usize,
    },
    Read {
        case: Summary<User, Id>,
        page: usize,
        note: Note<Id>,
        /// Solo para el equipo.
        moves: Vec<Move<User>>,
        /// Quien abrió el caso vio la novedad. Conviene guardarlo, pero no hace falta para leer.
        looked: bool,
    },
    Replied,
    Closed,
    Deleted,
    Alerts(bool),
    Areas(Vec<Arc<str>>),
    Categorized(Place),
    Reopened,
    Rated(u8),
    Exported(Case<User, Id>),
    Queues {
        areas: Vec<Queue>,
        /// Casos abiertos sin área, si puede atenderlos.
        general: Option<usize>,
    },
    AreaEdited,
    Taken,
    Assigned(User),
    Transferred {
        to: Option<User>,
        place: Place,
    },
    Escalated(Place),
    Prioritized(Priority),
    Labelled(Option<Tag>),
    Templates(Vec<Arc<str>>),
    Template(Template),
    TemplateSaved,
    TemplateDropped,
    /// `None` con pocos casos.
    Stats(Option<Stats>),
}

impl<User, Id> Response<User, Id> {
    pub fn changed(&self) -> bool {
        !matches!(
            self,
            Self::Listed { .. }
                | Self::Read { .. }
                | Self::Areas(_)
                | Self::Exported(_)
                | Self::Queues { .. }
                | Self::Templates(_)
                | Self::Template(_)
                | Self::Stats(_)
        )
    }
}

fn valid(text: &str) -> bool {
    !text.trim().is_empty() && text.encode_utf16().count() <= MAX_TEXT
}

/// La persistencia prepara una copia, la guarda y solo entonces la hace visible.
/// Las lecturas comparten todos los casos. Solo una modificación efectiva
/// copia la lista y los textos de las notas siguen compartidos.
#[derive(Clone, PartialEq, Eq)]
pub struct Desk<User, Id> {
    enabled: bool,
    service: Service,
    cases: Arc<Vec<Case<User, Id>>>,
}

impl<User, Id> Default for Desk<User, Id> {
    fn default() -> Self {
        Self {
            enabled: false,
            service: Service::default(),
            cases: Arc::default(),
        }
    }
}

impl<User: Copy + Eq + Hash, Id: Copy + Eq + Hash> Desk<User, Id> {
    pub fn restore(
        enabled: bool,
        service: Service,
        cases: Vec<Case<User, Id>>,
    ) -> Result<Self, Error> {
        if cases.len() > MAX_CASES || !service.is_valid(MAX_TEXT) {
            return Err(Error::Corrupt);
        }
        let mut active = HashSet::new();
        let mut ids = HashSet::new();
        for case in &cases {
            if !(1..=MAX_NOTES).contains(&case.notes.len())
                || case.notes[0].from != Scope::Personal
                || !case.track.is_valid(case.closed, service.last_area)
                || (!case.closed && !active.insert(case.owner))
                || case
                    .notes
                    .iter()
                    .any(|note| note.at <= 0 || !valid(&note.text) || !ids.insert(note.id))
                || !case.notes.windows(2).all(|pair| pair[0].at <= pair[1].at)
            {
                return Err(Error::Corrupt);
            }
        }
        Ok(Self {
            enabled,
            service,
            cases: Arc::new(cases),
        })
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn service(&self) -> &Service {
        &self.service
    }

    /// Para el adaptador de persistencia. Las consultas pasan por execute.
    pub fn cases(&self) -> &[Case<User, Id>] {
        &self.cases
    }

    fn remove_if(&mut self, predicate: impl Fn(&Case<User, Id>) -> bool) -> bool {
        if !self.cases.iter().any(&predicate) {
            return false;
        }
        Arc::make_mut(&mut self.cases).retain(|case| !predicate(case));
        true
    }

    pub fn expire(&mut self, now: i64) -> bool {
        let limit = now.saturating_sub(RETENTION_SECONDS);
        self.remove_if(|case| case.notes[0].at <= limit)
    }

    /// Retira los casos de una persona. En los ajenos que atendió, no queda su identidad.
    pub fn depart(&mut self, person: User) -> bool {
        let own = self.remove_if(|case| case.owner == person);
        let helped = self.cases.iter().any(|case| case.track.involves(person));
        if helped {
            for case in Arc::make_mut(&mut self.cases) {
                case.track.forget(person);
            }
        }
        own || helped
    }

    /// Hay algo que las versiones anteriores no entienden.
    pub fn is_extended(&self) -> bool {
        self.service != Service::default()
            || self.cases.iter().any(|case| case.track != Track::default())
    }

    /// Los datos vienen de una copia. Los accesos, responsables y avisos pudieron cambiar después,
    /// así que no valen.
    pub fn relocate(&mut self) {
        for area in &mut self.service.areas {
            area.roles.clear();
        }
        for case in Arc::make_mut(&mut self.cases) {
            case.track.holder = None;
            case.track.alerts = false;
            case.track.notice = Notice::None;
        }
    }

    /// Un aviso reservado antes de un corte pudo haber salido. No se repite.
    pub fn resume(&mut self) -> bool {
        let cut = |case: &Case<User, Id>| case.track.notice == Notice::Reserved;
        if !self.cases.iter().any(cut) {
            return false;
        }
        for case in Arc::make_mut(&mut self.cases) {
            if cut(case) {
                case.track.notice = Notice::Unsure;
            }
        }
        true
    }

    /// Queda algún aviso por mandar o por descartar.
    pub fn has_notices(&self) -> bool {
        let waits = |case: &Case<User, Id>| matches!(case.track.notice, Notice::Pending(_));
        self.cases.iter().any(waits)
    }

    /// Reserva el próximo aviso. Guardar el cambio antes de mandarlo. Los atrasados quedan
    /// marcados como no entregados.
    pub fn claim(&mut self, now: i64) -> Option<(User, Id, u32)> {
        self.expire(now);
        if now <= 0 || !self.has_notices() {
            return None;
        }
        let enabled = self.enabled;
        for case in Arc::make_mut(&mut self.cases) {
            let Notice::Pending(at) = case.track.notice else {
                continue;
            };
            if now >= at.saturating_add(NOTICE_SECONDS) || case.track.reservation == u32::MAX {
                case.track.notice = Notice::Failed;
            } else if enabled {
                case.track.notice = Notice::Reserved;
                case.track.reservation += 1;
                return Some((case.owner, case.notes[0].id, case.track.reservation));
            }
        }
        None
    }

    /// Anota qué pasó con un aviso reservado. Si la persona ya miró el caso, no cambia nada.
    pub fn settle(&mut self, id: Id, reservation: u32, delivery: Delivery) -> bool {
        let waits = |c: &Case<User, Id>| {
            c.notes[0].id == id
                && c.track.reservation == reservation
                && c.track.notice == Notice::Reserved
        };
        let Some(index) = self.cases.iter().position(waits) else {
            return false;
        };
        let track = &mut Arc::make_mut(&mut self.cases)[index].track;
        track.notice = match delivery {
            Delivery::Sent => Notice::Sent,
            Delivery::Failed => Notice::Failed,
            Delivery::Unsure => Notice::Unsure,
            Delivery::Gone => {
                track.alerts = false;
                Notice::None
            }
        };
        true
    }

    /// Para comprobar si quien lo tiene sigue atendiendo.
    pub fn holder(&self, id: Id) -> Option<Assignment<User, Id>> {
        let case = self.cases.iter().find(|case| case.notes[0].id == id)?;
        case.track.holder.map(|person| Assignment {
            id,
            person,
            area: case.track.area,
            revision: case.track.assignment,
        })
    }

    /// Lo que se guarda de alguien del equipo: si tiene el caso y sus movimientos.
    pub fn attended(&self, person: User) -> impl Iterator<Item = (Id, bool, Vec<Move<User>>)> {
        let cases = self.cases.iter();
        cases
            .filter(move |case| case.track.involves(person))
            .map(move |case| {
                let track = &case.track;
                let own = track.moves.iter().filter(|m| m.by == Author::Staff(person));
                let holds = track.holder == Some(person);
                (case.notes[0].id, holds, own.copied().collect())
            })
    }

    fn sees(&self, actor: Actor<'_, User>, case: &Case<User, Id>) -> bool {
        match actor {
            Actor::Member(owner) => case.owner == owner,
            Actor::Staff(agent) => self.service.reaches(&agent, case.track.area),
        }
    }

    fn index(&self, actor: Actor<'_, User>, id: Id) -> Result<usize, Error> {
        let mut all = self.cases.iter();
        all.position(|case| case.notes[0].id == id && self.sees(actor, case))
            .ok_or(Error::NotFound)
    }

    /// Caso abierto que quien pide puede mover. El de otra persona responsable, solo quien
    /// administra.
    fn control(&self, agent: Agent<'_, User>, id: Id) -> Result<usize, Error> {
        let index = self.index(Actor::Staff(agent), id)?;
        let case = &self.cases[index];
        if case.closed {
            return Err(Error::Closed);
        }
        let other = case.track.holder.is_some_and(|who| who != agent.person);
        if other && !agent.manages {
            return Err(Error::Held);
        }
        Ok(index)
    }

    fn track(&mut self, index: usize) -> &mut Track<User> {
        &mut Arc::make_mut(&mut self.cases)[index].track
    }

    fn summary(&self, case: &Case<User, Id>, scope: Scope) -> Summary<User, Id> {
        let (track, staff) = (&case.track, scope == Scope::Staff);
        Summary {
            id: case.notes[0].id,
            opened: case.notes[0].at,
            closed: case.closed,
            last_from: case.notes[case.notes.len() - 1].from,
            count: case.notes.len(),
            place: self.service.place(track.area),
            priority: if staff {
                track.priority
            } else {
                Priority::Normal
            },
            tag: track.tag.filter(|_| staff),
            holder: track.holder.filter(|_| staff),
            notice: if staff { Notice::None } else { track.notice },
            alerts: track.alerts && !staff,
        }
    }

    fn list(&self, actor: Actor<'_, User>, page: usize) -> Result<Response<User, Id>, Error> {
        let staff = actor.scope() == Scope::Staff;
        let cases = self.cases.iter().rev();
        let mut visible: Vec<_> = cases
            .filter(|case| self.sees(actor, case) && !(staff && case.closed))
            .collect();
        if staff {
            // Entre dos con la misma prioridad conserva el orden.
            visible.sort_by_key(|case| std::cmp::Reverse(case.track.priority));
        }
        let pages = visible.len().div_ceil(PAGE_SIZE).max(1);
        if !(1..=pages).contains(&page) {
            return Err(Error::InvalidPage);
        }
        let items = visible
            .iter()
            .skip((page - 1) * PAGE_SIZE)
            .take(PAGE_SIZE)
            .map(|case| self.summary(case, actor.scope()))
            .collect();
        Ok(Response::Listed { items, pages })
    }

    fn note(&self, id: Id, at: i64, from: Scope, text: &str) -> Result<Note<Id>, Error> {
        if !valid(text) {
            return Err(Error::InvalidText);
        }
        if self.cases.iter().flat_map(|c| &c.notes).any(|n| n.id == id) {
            return Err(Error::Duplicate);
        }
        Ok(Note {
            id,
            at,
            from,
            text: text.trim().into(),
        })
    }

    /// El vencimiento es independiente del resultado del pedido y de la pausa.
    pub fn execute(
        &mut self,
        actor: Actor<'_, User>,
        event: Id,
        now: i64,
        request: Request<User, Id>,
    ) -> Result<Response<User, Id>, Error> {
        if now <= 0 {
            return Err(Error::InvalidTime);
        }
        self.expire(now);
        match request {
            Request::Enable(enabled) => {
                administrator(actor)?;
                self.enabled = enabled;
                Ok(Response::Enabled(enabled))
            }
            Request::Open(text) => {
                let Actor::Member(owner) = actor else {
                    return Err(Error::Forbidden);
                };
                if !self.enabled {
                    return Err(Error::Disabled);
                }
                if self.cases.iter().any(|c| c.owner == owner && !c.closed) {
                    return Err(Error::Pending);
                }
                if self.cases.len() >= MAX_CASES {
                    return Err(Error::Full);
                }
                let note = self.note(event, now, Scope::Personal, &text)?;
                Arc::make_mut(&mut self.cases).push(Case {
                    owner,
                    closed: false,
                    notes: vec![note],
                    track: Track::default(),
                });
                Ok(Response::Opened(event))
            }
            Request::List(page) => self.list(actor, page),
            Request::Read { id, page } => {
                let index = self.index(actor, id)?;
                let case = &self.cases[index];
                let page = page.unwrap_or(case.notes.len());
                if !(1..=case.notes.len()).contains(&page) {
                    return Err(Error::InvalidPage);
                }
                let staff = actor.scope() == Scope::Staff;
                let summary = self.summary(case, actor.scope());
                let note = case.notes[page - 1].clone();
                let moves = if staff {
                    case.track.moves.clone()
                } else {
                    Vec::new()
                };
                let looked = !staff && case.track.notice != Notice::None;
                if looked {
                    self.track(index).notice = Notice::None;
                }
                Ok(Response::Read {
                    case: summary,
                    page,
                    note,
                    moves,
                    looked,
                })
            }
            Request::Reply { id, text } => self.reply(actor, event, now, id, &text),
            Request::Close(id) => {
                let (index, by) = match actor {
                    Actor::Member(_) => (self.index(actor, id)?, Author::Owner),
                    Actor::Staff(agent) => (self.control(agent, id)?, Author::Staff(agent.person)),
                };
                if self.cases[index].closed {
                    return Err(Error::Closed);
                }
                let case = &mut Arc::make_mut(&mut self.cases)[index];
                case.closed = true;
                case.track.record(Step::Closed, by, now);
                if by != Author::Owner {
                    case.track.news(now);
                }
                Ok(Response::Closed)
            }
            Request::Delete { id, confirmed } => {
                member(actor)?;
                let index = self.index(actor, id)?;
                if !confirmed {
                    return Err(Error::Unconfirmed);
                }
                Arc::make_mut(&mut self.cases).remove(index);
                Ok(Response::Deleted)
            }
            Request::Alerts(on) => {
                let index = self.own_open(member(actor)?)?;
                let track = self.track(index);
                track.alerts = on;
                if !on {
                    track.notice = match track.notice {
                        Notice::Pending(_) => Notice::None,
                        Notice::Reserved => Notice::Unsure,
                        other => other,
                    };
                }
                Ok(Response::Alerts(on))
            }
            Request::Areas => {
                let areas = self.service.areas.iter();
                Ok(Response::Areas(areas.map(|a| a.name.clone()).collect()))
            }
            Request::Categorize(name, current) => {
                let index = self.own_open(member(actor)?)?;
                if !self.enabled {
                    return Err(Error::Disabled);
                }
                let area = self.service.chosen(&name).ok_or(Error::NoArea)?;
                let assignment = self.holder(self.cases[index].notes[0].id);
                if assignment != current.as_ref().map(|check| check.assignment) {
                    return Err(Error::Held);
                }
                let keep = current.is_some_and(|check| {
                    check.current.is_some_and(|person| {
                        check.assignment.person == person.person
                            && self.service.reaches(&person.agent(), area)
                    })
                });
                let track = self.track(index);
                if track.area == area {
                    return Err(Error::Same);
                }
                track.area = area;
                if !keep {
                    track.holder = None;
                }
                track.record(Step::Moved, Author::Owner, now);
                Ok(Response::Categorized(self.service.place(area)))
            }
            Request::Reopen(id) => {
                let owner = member(actor)?;
                let index = self.index(actor, id)?;
                if !self.cases[index].closed {
                    return Err(Error::StillOpen);
                }
                if !self.enabled {
                    return Err(Error::Disabled);
                }
                if self.own_open(owner).is_ok() {
                    return Err(Error::Pending);
                }
                let case = &mut Arc::make_mut(&mut self.cases)[index];
                case.closed = false;
                // Era la opinión sobre una atención que todavía no terminó.
                case.track.score = None;
                case.track.record(Step::Reopened, Author::Owner, now);
                Ok(Response::Reopened)
            }
            Request::Rate { id, score } => {
                member(actor)?;
                let index = self.index(actor, id)?;
                if !self.cases[index].closed {
                    return Err(Error::StillOpen);
                }
                if !SCORES.contains(&score) {
                    return Err(Error::InvalidScore);
                }
                self.track(index).score = Some(score);
                Ok(Response::Rated(score))
            }
            Request::Export(id) => {
                member(actor)?;
                Ok(Response::Exported(
                    self.cases[self.index(actor, id)?].clone(),
                ))
            }
            request => self.attend(staff(actor)?, event, now, request),
        }
    }

    fn own_open(&self, owner: User) -> Result<usize, Error> {
        let mut all = self.cases.iter();
        all.position(|case| case.owner == owner && !case.closed)
            .ok_or(Error::NoneOpen)
    }

    fn reply(
        &mut self,
        actor: Actor<'_, User>,
        event: Id,
        now: i64,
        id: Id,
        text: &str,
    ) -> Result<Response<User, Id>, Error> {
        let index = self.index(actor, id)?;
        let case = &self.cases[index];
        if !self.enabled {
            return Err(Error::Disabled);
        }
        if let Actor::Staff(agent) = actor {
            self.control(agent, id)?;
        }
        if case.closed {
            return Err(Error::Closed);
        }
        if case.notes.len() >= MAX_NOTES {
            return Err(Error::ThreadFull);
        }
        if case.notes[case.notes.len() - 1].at > now {
            return Err(Error::InvalidTime);
        }
        let note = self.note(event, now, actor.scope(), text)?;
        let case = &mut Arc::make_mut(&mut self.cases)[index];
        case.notes.push(note);
        if actor.scope() == Scope::Staff {
            case.track.news(now);
        }
        Ok(Response::Replied)
    }

    /// Lo que solo hace el equipo. Cada pedido vuelve a comprobar a qué casos llega.
    fn attend(
        &mut self,
        agent: Agent<'_, User>,
        event: Id,
        now: i64,
        request: Request<User, Id>,
    ) -> Result<Response<User, Id>, Error> {
        let by = Author::Staff(agent.person);
        match request {
            Request::Queues => {
                let open = |area: Option<u32>| {
                    let cases = self.cases.iter();
                    cases.filter(|c| !c.closed && c.track.area == area).count()
                };
                let areas = self.service.areas.iter();
                let areas = areas
                    .filter(|area| self.service.reaches(&agent, Some(area.id)))
                    .map(|area| Queue {
                        name: area.name.clone(),
                        roles: if agent.manages {
                            area.roles.clone()
                        } else {
                            Vec::new()
                        },
                        open: open(Some(area.id)),
                        escalation: self.service.escalation == Some(area.id),
                    });
                Ok(Response::Queues {
                    areas: areas.collect(),
                    general: self.service.reaches(&agent, None).then(|| open(None)),
                })
            }
            Request::EditArea(edit) => {
                administrator(Actor::Staff(agent))?;
                self.edit_area(edit)?;
                Ok(Response::AreaEdited)
            }
            Request::Take { id, lapsed } => {
                let index = self.index(Actor::Staff(agent), id)?;
                if self.cases[index].closed {
                    return Err(Error::Closed);
                }
                match self.cases[index].track.holder {
                    Some(holder) if holder == agent.person => return Err(Error::Same),
                    Some(holder) => {
                        let Some(CheckedHolder {
                            assignment: checked,
                            current: found,
                        }) = lapsed
                        else {
                            return Err(Error::Held);
                        };
                        if self.holder(id) != Some(checked)
                            || found.is_some_and(|who| {
                                who.person != holder
                                    || self.service.reaches(&who.agent(), checked.area)
                            })
                        {
                            return Err(Error::Held);
                        }
                    }
                    _ => {}
                }
                let track = self.track(index);
                track.holder = Some(agent.person);
                track.record(Step::Taken, by, now);
                Ok(Response::Taken)
            }
            Request::Assign { id, to } => {
                administrator(Actor::Staff(agent))?;
                let index = self.control(agent, id)?;
                let track = &self.cases[index].track;
                if !self.service.reaches(&to.agent(), track.area) {
                    return Err(Error::Unreachable);
                }
                if track.holder == Some(to.person) {
                    return Err(Error::Same);
                }
                let track = self.track(index);
                track.holder = Some(to.person);
                track.record(Step::Assigned, by, now);
                Ok(Response::Assigned(to.person))
            }
            Request::Transfer { id, to, area } => {
                let index = self.control(agent, id)?;
                let track = &self.cases[index].track;
                let area = match area {
                    Some(name) => self.service.chosen(&name).ok_or(Error::NoArea)?,
                    None => track.area,
                };
                if let Some(to) = &to
                    && !self.service.reaches(&to.agent(), area)
                {
                    return Err(Error::Unreachable);
                }
                let to = to.map(|to| to.person);
                if track.area == area && (to.is_none() || to == track.holder) {
                    return Err(Error::Same);
                }
                let track = self.track(index);
                (track.area, track.holder) = (area, to);
                track.record(Step::Transferred, by, now);
                let place = self.service.place(area);
                Ok(Response::Transferred { to, place })
            }
            Request::Escalate(id) => {
                let index = self.control(agent, id)?;
                let area = self.service.escalation.ok_or(Error::NoEscalation)?;
                let track = self.track(index);
                if track.area == Some(area) {
                    return Err(Error::Same);
                }
                (track.area, track.holder) = (Some(area), None);
                track.record(Step::Escalated, by, now);
                Ok(Response::Escalated(self.service.place(Some(area))))
            }
            Request::Prioritize { id, priority } => {
                let index = self.control(agent, id)?;
                let track = self.track(index);
                if track.priority == priority {
                    return Err(Error::Same);
                }
                track.priority = priority;
                track.record(Step::Prioritized, by, now);
                Ok(Response::Prioritized(priority))
            }
            Request::Label { id, tag } => {
                let index = self.control(agent, id)?;
                let track = self.track(index);
                if track.tag == tag {
                    return Err(Error::Same);
                }
                track.tag = tag;
                track.record(Step::Labelled, by, now);
                Ok(Response::Labelled(tag))
            }
            Request::Templates | Request::Template(_)
                if !self.service.reaches(&agent, None)
                    && !self
                        .service
                        .areas
                        .iter()
                        .any(|area| self.service.reaches(&agent, Some(area.id))) =>
            {
                Err(Error::Forbidden)
            }
            Request::Templates => {
                let names = self.service.templates.iter().map(|one| one.name.clone());
                Ok(Response::Templates(names.collect()))
            }
            Request::Template(name) => {
                let found = self.service.template(&name).ok_or(Error::NoTemplate)?;
                Ok(Response::Template(found.clone()))
            }
            Request::SaveTemplate { name, text } => {
                administrator(Actor::Staff(agent))?;
                let name = fold::line(&name, MAX_NAME).ok_or(Error::InvalidName)?;
                let text = fold::prose(&text, MAX_TEXT).ok_or(Error::InvalidText)?;
                let saved = Template {
                    name: name.as_str().into(),
                    text: text.into(),
                };
                let templates = &mut self.service.templates;
                let key = fold::fold(&name);
                let mut all = templates.iter();
                match all.position(|one| fold::fold(&one.name) == key) {
                    Some(index) => templates[index] = saved,
                    None if templates.len() >= MAX_TEMPLATES => return Err(Error::TooMany),
                    None => templates.push(saved),
                }
                Ok(Response::TemplateSaved)
            }
            Request::DropTemplate(name) => {
                administrator(Actor::Staff(agent))?;
                let found = self.service.template(&name).ok_or(Error::NoTemplate)?;
                let name = found.name.clone();
                self.service.templates.retain(|one| one.name != name);
                Ok(Response::TemplateDropped)
            }
            Request::SendTemplate { id, name } => {
                // Primero el caso, para no distinguir uno ajeno de uno inexistente.
                self.index(Actor::Staff(agent), id)?;
                let found = self.service.template(&name).ok_or(Error::NoTemplate)?;
                let text = found.text.clone();
                self.reply(Actor::Staff(agent), event, now, id, &text)
            }
            Request::Stats => Ok(Response::Stats(self.stats(agent))),
            // `execute` ya atendió el resto.
            _ => Err(Error::Forbidden),
        }
    }

    fn edit_area(&mut self, edit: AreaEdit) -> Result<(), Error> {
        let service = &mut self.service;
        match edit {
            AreaEdit::Add { name, role } => {
                let name = fold::line(&name, MAX_NAME).ok_or(Error::InvalidName)?;
                let index = match service.named(&name) {
                    Some(_) if role.is_none() => return Err(Error::Same),
                    Some(index) => index,
                    None if service.chosen(&name).is_some() => return Err(Error::InvalidName),
                    None if service.areas.len() >= MAX_AREAS => return Err(Error::TooMany),
                    None => {
                        let id = service.last_area.checked_add(1).ok_or(Error::TooMany)?;
                        service.last_area = id;
                        service.areas.push(Area {
                            id,
                            name: name.into(),
                            roles: Vec::new(),
                        });
                        service.areas.len() - 1
                    }
                };
                let roles = &mut service.areas[index].roles;
                if let Some(role) = role {
                    if roles.contains(&role) {
                        return Err(Error::Same);
                    }
                    if roles.len() >= MAX_ROLES {
                        return Err(Error::TooMany);
                    }
                    roles.push(role);
                }
            }
            AreaEdit::RemoveRole { name, role } => {
                let index = service.named(&name).ok_or(Error::NoArea)?;
                let roles = &mut service.areas[index].roles;
                let at = roles.iter().position(|r| *r == role).ok_or(Error::Same)?;
                roles.remove(at);
            }
            AreaEdit::Escalation(name) => {
                let index = service.named(&name).ok_or(Error::NoArea)?;
                let id = Some(service.areas[index].id);
                if service.escalation == id {
                    return Err(Error::Same);
                }
                service.escalation = id;
            }
            AreaEdit::Delete(name) => {
                let index = service.named(&name).ok_or(Error::NoArea)?;
                let area = service.areas.remove(index);
                if service.escalation == Some(area.id) {
                    service.escalation = None;
                }
            }
        }
        Ok(())
    }

    fn stats(&self, agent: Agent<'_, User>) -> Option<Stats> {
        let actor = Actor::Staff(agent);
        let cases: Vec<_> = self.cases.iter().filter(|c| self.sees(actor, c)).collect();
        if cases.len() < MIN_GROUP {
            return None;
        }
        let open = cases.iter().filter(|case| !case.closed).count();
        let closed = cases.len() - open;
        let mut places: Vec<(Place, usize)> = Vec::new();
        for case in &cases {
            let place = self.service.place(case.track.area);
            match places.iter_mut().find(|(known, _)| *known == place) {
                Some((_, count)) => *count += 1,
                None => places.push((place, 1)),
            }
        }
        if places.len() < 2 || places.iter().any(|(_, count)| few(*count)) {
            places.clear();
        }
        let first = |case: &&Case<User, Id>| {
            let answer = case.notes.iter().find(|note| note.from == Scope::Staff)?;
            Some(answer.at - case.notes[0].at)
        };
        let mut waits: Vec<i64> = cases.iter().filter_map(first).collect();
        waits.sort_unstable();
        let pace = (waits.len() >= MIN_GROUP).then(|| match waits[waits.len() / 2] {
            ..3_600 => Pace::Hour,
            3_600..86_400 => Pace::Day,
            _ => Pace::More,
        });
        let ratings = cases
            .iter()
            .filter(|case| case.track.score.is_some())
            .count();
        Some(Stats {
            total: cases.len(),
            split: (!few(open) && !few(closed)).then_some((open, closed)),
            places,
            pace,
            ratings: (ratings >= MIN_GROUP).then_some(ratings),
        })
    }
}

fn member<User>(actor: Actor<'_, User>) -> Result<User, Error> {
    match actor {
        Actor::Member(owner) => Ok(owner),
        Actor::Staff(_) => Err(Error::Forbidden),
    }
}

fn staff<User>(actor: Actor<'_, User>) -> Result<Agent<'_, User>, Error> {
    match actor {
        Actor::Member(_) => Err(Error::Forbidden),
        Actor::Staff(agent) => Ok(agent),
    }
}

fn administrator<User>(actor: Actor<'_, User>) -> Result<(), Error> {
    if staff(actor)?.manages {
        Ok(())
    } else {
        Err(Error::Forbidden)
    }
}

#[cfg(test)]
mod tests;
