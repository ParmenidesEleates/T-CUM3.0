// SPDX-License-Identifier: AGPL-3.0-only
//! Cómo se reparte la atención: áreas, respuestas preparadas y el seguimiento de cada caso.
//! Los roles son opacos. Ningún dato de acá contiene el texto de una consulta.

use std::sync::Arc;

use crate::fold;

pub const MAX_AREAS: usize = 10;
pub const MAX_ROLES: usize = 10;
pub const MAX_TEMPLATES: usize = 20;
pub const MAX_NAME: usize = 30;
/// Con más movimientos se descartan los más viejos.
pub const MAX_MOVES: usize = 40;
pub const SCORES: std::ops::RangeInclusive<u8> = 1..=5;
/// Por debajo de esta cantidad, una estadística podría señalar a alguien.
pub const MIN_GROUP: usize = 5;
/// Un aviso más viejo ya no se manda. Queda la marca en el bot.
pub const NOTICE_SECONDS: i64 = 3_600;
/// Nombre de los casos sin área. Ninguna lo puede usar.
pub const GENERAL: &str = "general";

// No derivar Debug en lo que sigue. Puede identificar a personas.

/// Alguien del equipo, con los accesos que tiene en el momento del pedido.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Agent<'a, User> {
    pub person: User,
    /// Administra el servicio. Llega a todos los casos.
    pub manages: bool,
    /// Le concedieron la atención de los casos sin área.
    pub general: bool,
    pub roles: &'a [u64],
}

/// Como `Agent`, para quien va a recibir un caso.
#[derive(Clone, PartialEq, Eq)]
pub struct Colleague<User> {
    pub person: User,
    pub manages: bool,
    pub general: bool,
    pub roles: Vec<u64>,
}

impl<User: Copy> Colleague<User> {
    pub fn agent(&self) -> Agent<'_, User> {
        Agent {
            person: self.person,
            manages: self.manages,
            general: self.general,
            roles: &self.roles,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Area {
    /// Nunca se reutiliza. Un caso puede nombrar un área retirada.
    pub id: u32,
    pub name: Arc<str>,
    pub roles: Vec<u64>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Template {
    pub name: Arc<str>,
    pub text: Arc<str>,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Service {
    /// Último número de área usado.
    pub last_area: u32,
    pub areas: Vec<Area>,
    /// Área que recibe lo que se escala.
    pub escalation: Option<u32>,
    pub templates: Vec<Template>,
}

/// Dónde está un caso.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    General,
    Area(Arc<str>),
    /// Solo lo ve quien administra, hasta que lo pasen a otra.
    Retired,
}

fn same_name(one: &str, other: &str) -> bool {
    fold::fold(one) == fold::fold(other)
}

fn is_name(name: &str) -> bool {
    fold::line(name, MAX_NAME).as_deref() == Some(name)
}

impl Service {
    pub(super) fn is_valid(&self, max_text: usize) -> bool {
        let repeats = |names: &[&Arc<str>]| {
            let mut all = names.iter().enumerate();
            all.any(|(index, name)| names[..index].iter().any(|other| same_name(other, name)))
        };
        let areas: Vec<_> = self.areas.iter().map(|area| &area.name).collect();
        let templates: Vec<_> = self.templates.iter().map(|one| &one.name).collect();
        self.areas.len() <= MAX_AREAS
            && self.templates.len() <= MAX_TEMPLATES
            && self.areas.windows(2).all(|pair| pair[0].id < pair[1].id)
            && self.areas.iter().all(|area| {
                (1..=self.last_area).contains(&area.id)
                    && is_name(&area.name)
                    && !same_name(&area.name, GENERAL)
                    && area.roles.len() <= MAX_ROLES
                    && area
                        .roles
                        .iter()
                        .enumerate()
                        .all(|(index, role)| *role != 0 && !area.roles[..index].contains(role))
            })
            && self.escalation.is_none_or(|id| self.area(id).is_some())
            && self.templates.iter().all(|one| {
                is_name(&one.name)
                    && fold::prose(&one.text, max_text).as_deref() == Some(&*one.text)
            })
            && !repeats(&areas)
            && !repeats(&templates)
    }

    pub fn area(&self, id: u32) -> Option<&Area> {
        self.areas.iter().find(|area| area.id == id)
    }

    pub(super) fn named(&self, name: &str) -> Option<usize> {
        self.areas
            .iter()
            .position(|area| same_name(&area.name, name))
    }

    /// Área elegida por su nombre. El interior es `None` para los casos sin área.
    pub(super) fn chosen(&self, name: &str) -> Option<Option<u32>> {
        if same_name(name, GENERAL) {
            return Some(None);
        }
        self.named(name).map(|index| Some(self.areas[index].id))
    }

    pub fn template(&self, name: &str) -> Option<&Template> {
        self.templates.iter().find(|one| same_name(&one.name, name))
    }

    pub(super) fn place(&self, area: Option<u32>) -> Place {
        match area {
            None => Place::General,
            Some(id) => self
                .area(id)
                .map_or(Place::Retired, |area| Place::Area(area.name.clone())),
        }
    }

    /// Única regla para saber quién lee y atiende. Se consulta en cada pedido.
    pub fn reaches<User>(&self, agent: &Agent<'_, User>, area: Option<u32>) -> bool {
        agent.manages
            || match area {
                None => agent.general,
                Some(id) => self
                    .area(id)
                    .is_some_and(|area| area.roles.iter().any(|role| agent.roles.contains(role))),
            }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Priority {
    Low,
    #[default]
    Normal,
    High,
    Urgent,
}

impl Priority {
    pub const ALL: [Self; 4] = [Self::Low, Self::Normal, Self::High, Self::Urgent];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tag {
    Question,
    Problem,
    Claim,
    Suggestion,
    Access,
}

impl Tag {
    pub const ALL: [Self; 5] = [
        Self::Question,
        Self::Problem,
        Self::Claim,
        Self::Suggestion,
        Self::Access,
    ];
}

/// Aviso privado de que hay algo nuevo. Hay uno como mucho hasta que la persona mira el caso.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Notice {
    #[default]
    None,
    /// Falta mandarlo desde ese momento.
    Pending(i64),
    /// Se guardó antes de mandarlo. Si se ve al abrir el archivo, no se sabe si salió.
    Reserved,
    Sent,
    Failed,
    Unsure,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    Sent,
    Failed,
    Unsure,
    /// La persona ya no está. No se intenta otra vez.
    Gone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Taken,
    Assigned,
    Transferred,
    Moved,
    Escalated,
    Prioritized,
    Labelled,
    Closed,
    Reopened,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Author<User> {
    Owner,
    Staff(User),
    /// Alguien del equipo que se fue o borró sus datos.
    Gone,
}

/// Qué pasó, quién lo hizo y cuándo. Vence con el caso.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Move<User> {
    pub step: Step,
    pub by: Author<User>,
    pub at: i64,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Track<User> {
    pub area: Option<u32>,
    pub holder: Option<User>,
    pub priority: Priority,
    pub tag: Option<Tag>,
    pub score: Option<u8>,
    /// Quien abrió el caso pidió avisos.
    pub alerts: bool,
    pub notice: Notice,
    /// Número de la última reserva en este caso.
    pub reservation: u32,
    /// Cambia incluso al volver a asignar a la misma persona en la misma área.
    pub assignment: u64,
    pub moves: Vec<Move<User>>,
}

impl<User> Default for Track<User> {
    fn default() -> Self {
        Self {
            area: None,
            holder: None,
            priority: Priority::default(),
            tag: None,
            score: None,
            alerts: false,
            notice: Notice::None,
            reservation: 0,
            assignment: 0,
            moves: Vec::new(),
        }
    }
}

impl<User: Copy + Eq> Track<User> {
    pub(super) fn is_valid(&self, closed: bool, last_area: u32) -> bool {
        self.area.is_none_or(|id| (1..=last_area).contains(&id))
            && self
                .score
                .is_none_or(|score| closed && SCORES.contains(&score))
            && (self.alerts || !matches!(self.notice, Notice::Pending(_) | Notice::Reserved))
            && !matches!(self.notice, Notice::Pending(at) if at <= 0)
            && self.moves.len() <= MAX_MOVES
            && self.moves.iter().all(|one| one.at > 0)
    }

    pub(super) fn record(&mut self, step: Step, by: Author<User>, at: i64) {
        if matches!(
            step,
            Step::Taken | Step::Assigned | Step::Transferred | Step::Moved | Step::Escalated
        ) {
            self.assignment = self.assignment.wrapping_add(1);
        }
        if self.moves.len() >= MAX_MOVES {
            self.moves.remove(0);
        }
        self.moves.push(Move { step, by, at });
    }

    /// Hay algo nuevo para la persona. No agrega otro aviso al que todavía no miró.
    pub(super) fn news(&mut self, now: i64) {
        if self.alerts && self.notice == Notice::None {
            self.notice = Notice::Pending(now);
        }
    }

    pub(super) fn involves(&self, person: User) -> bool {
        self.holder == Some(person) || self.moves.iter().any(|one| one.by == Author::Staff(person))
    }

    pub(super) fn forget(&mut self, person: User) {
        if self.holder == Some(person) {
            self.holder = None;
        }
        for one in &mut self.moves {
            if one.by == Author::Staff(person) {
                one.by = Author::Gone;
            }
        }
    }
}

pub enum AreaEdit {
    /// Crea el área o le suma un rol.
    Add {
        name: String,
        role: Option<u64>,
    },
    RemoveRole {
        name: String,
        role: u64,
    },
    /// Recibe lo que se escala.
    Escalation(String),
    Delete(String),
}

#[derive(Clone, PartialEq, Eq)]
pub struct Queue {
    pub name: Arc<str>,
    /// Vacío para quien no administra.
    pub roles: Vec<u64>,
    pub open: usize,
    pub escalation: bool,
}

/// Cuánto suele tardar la primera respuesta.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
    Hour,
    Day,
    More,
}

/// Solo cantidades de al menos `MIN_GROUP` casos. Un grupo chico oculta todo el desglose, porque
/// se podría deducir restando.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stats {
    pub total: usize,
    /// Abiertos y cerrados.
    pub split: Option<(usize, usize)>,
    pub places: Vec<(Place, usize)>,
    pub pace: Option<Pace>,
    pub ratings: Option<usize>,
}

pub(super) fn few(count: usize) -> bool {
    (1..MIN_GROUP).contains(&count)
}
