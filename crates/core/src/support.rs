// SPDX-License-Identifier: AGPL-3.0-only
//! Casos privados de una comunidad. El adaptador verifica el origen y aporta
//! identidades opacas y tiempo Unix. Los textos nunca forman parte de una lista.

use std::{collections::HashSet, hash::Hash, sync::Arc};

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
pub enum Actor<User> {
    Member(User),
    Staff,
}

impl<User> Actor<User> {
    fn scope(&self) -> Scope {
        match self {
            Self::Member(_) => Scope::Personal,
            Self::Staff => Scope::Staff,
        }
    }
}

pub enum Request<Id> {
    Enable(bool),
    Open(String),
    List(usize),
    Read { id: Id, page: Option<usize> },
    Reply { id: Id, text: String },
    Close(Id),
    Delete { id: Id, confirmed: bool },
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
}

#[derive(Clone, PartialEq, Eq)]
pub struct Summary<Id> {
    pub id: Id,
    pub opened: i64,
    pub closed: bool,
    pub last_from: Scope,
    pub count: usize,
}

#[derive(PartialEq, Eq)]
pub enum Response<Id> {
    Enabled(bool),
    Opened(Id),
    Listed {
        items: Vec<Summary<Id>>,
        pages: usize,
    },
    Read {
        case: Summary<Id>,
        page: usize,
        note: Note<Id>,
    },
    Replied,
    Closed,
    Deleted,
}

impl<Id> Response<Id> {
    pub fn changed(&self) -> bool {
        !matches!(self, Self::Listed { .. } | Self::Read { .. })
    }
}

impl<User, Id: Copy> Case<User, Id> {
    fn summary(&self) -> Summary<Id> {
        Summary {
            id: self.notes[0].id,
            opened: self.notes[0].at,
            closed: self.closed,
            last_from: self.notes[self.notes.len() - 1].from,
            count: self.notes.len(),
        }
    }
}

fn valid(text: &str) -> bool {
    !text.trim().is_empty() && text.encode_utf16().count() <= MAX_TEXT
}

/// La persistencia prepara una copia, la guarda y solo entonces la hace visible.
/// Las lecturas comparten todos los casos. Solo una modificación efectiva
/// copia la lista y los textos de las notas siguen compartidos.
#[derive(Clone)]
pub struct Desk<User, Id> {
    enabled: bool,
    cases: Arc<Vec<Case<User, Id>>>,
}

impl<User, Id> Default for Desk<User, Id> {
    fn default() -> Self {
        Self {
            enabled: false,
            cases: Arc::default(),
        }
    }
}

impl<User: Copy + Eq + Hash, Id: Copy + Eq + Hash> Desk<User, Id> {
    pub fn restore(enabled: bool, cases: Vec<Case<User, Id>>) -> Result<Self, Error> {
        if cases.len() > MAX_CASES {
            return Err(Error::Corrupt);
        }
        let mut active = HashSet::new();
        let mut ids = HashSet::new();
        for case in &cases {
            if !(1..=MAX_NOTES).contains(&case.notes.len())
                || case.notes[0].from != Scope::Personal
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
            cases: Arc::new(cases),
        })
    }

    pub fn enabled(&self) -> bool {
        self.enabled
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

    pub fn depart(&mut self, owner: User) -> bool {
        self.remove_if(|case| case.owner == owner)
    }

    fn index(&self, actor: Actor<User>, id: Id) -> Result<usize, Error> {
        self.cases
            .iter()
            .position(|case| {
                case.notes[0].id == id
                    && (actor == Actor::Staff || actor == Actor::Member(case.owner))
            })
            .ok_or(Error::NotFound)
    }

    fn list(&self, actor: Actor<User>, page: usize) -> Result<Response<Id>, Error> {
        let visible = self.cases.iter().rev().filter(|case| match actor {
            Actor::Member(owner) => case.owner == owner,
            Actor::Staff => !case.closed,
        });
        let count = visible.clone().count();
        let pages = count.div_ceil(PAGE_SIZE).max(1);
        if !(1..=pages).contains(&page) {
            return Err(Error::InvalidPage);
        }
        let items = visible
            .skip((page - 1) * PAGE_SIZE)
            .take(PAGE_SIZE)
            .map(Case::summary)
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
        actor: Actor<User>,
        event: Id,
        now: i64,
        request: Request<Id>,
    ) -> Result<Response<Id>, Error> {
        if now <= 0 {
            return Err(Error::InvalidTime);
        }
        self.expire(now);
        match request {
            Request::Enable(enabled) => {
                if actor != Actor::Staff {
                    return Err(Error::Forbidden);
                }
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
                });
                Ok(Response::Opened(event))
            }
            Request::List(page) => self.list(actor, page),
            Request::Read { id, page } => {
                let case = &self.cases[self.index(actor, id)?];
                let page = page.unwrap_or(case.notes.len());
                if !(1..=case.notes.len()).contains(&page) {
                    return Err(Error::InvalidPage);
                }
                Ok(Response::Read {
                    case: case.summary(),
                    page,
                    note: case.notes[page - 1].clone(),
                })
            }
            Request::Reply { id, text } => {
                let index = self.index(actor, id)?;
                let case = &self.cases[index];
                if !self.enabled {
                    return Err(Error::Disabled);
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
                let note = self.note(event, now, actor.scope(), &text)?;
                Arc::make_mut(&mut self.cases)[index].notes.push(note);
                Ok(Response::Replied)
            }
            Request::Close(id) => {
                let index = self.index(actor, id)?;
                if self.cases[index].closed {
                    return Err(Error::Closed);
                }
                Arc::make_mut(&mut self.cases)[index].closed = true;
                Ok(Response::Closed)
            }
            Request::Delete { id, confirmed } => {
                if actor == Actor::Staff {
                    return Err(Error::Forbidden);
                }
                let index = self.index(actor, id)?;
                if !confirmed {
                    return Err(Error::Unconfirmed);
                }
                Arc::make_mut(&mut self.cases).remove(index);
                Ok(Response::Deleted)
            }
        }
    }
}

#[cfg(test)]
mod tests;
