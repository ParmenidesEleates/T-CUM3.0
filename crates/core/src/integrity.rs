// SPDX-License-Identifier: AGPL-3.0-only
//! Inventario mínimo del servidor y sus cambios. Dice qué cambió, nunca quién lo hizo.
//! Los permisos son bits opacos: el adaptador indica cuáles son delicados.

#[cfg(test)]
mod tests;

pub const MAX_ROLES: usize = 300;
pub const MAX_CHANNELS: usize = 600;
pub const MAX_HOOKS: usize = 1000;
pub const MAX_LOG: usize = 300;
pub const MAX_INCIDENTS: usize = 50;
/// Cambios e incidentes cerrados se conservan este tiempo.
pub const RETENTION: i64 = 30 * 86_400;
/// Bajas en una misma revisión que ya no parecen una tarea de rutina.
pub const MASS: usize = 3;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Role {
    pub id: u64,
    pub name: String,
    pub permissions: u64,
    /// Pertenece a un bot instalado.
    pub bot: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Channel {
    pub id: u64,
    pub name: String,
    /// Rol, permisos concedidos y negados. Ordenados por rol.
    pub rules: Vec<(u64, u64, u64)>,
    /// Cuántas personas tienen permisos propios. No se guarda quiénes.
    pub people: u16,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Inventory {
    pub at: i64,
    /// Ordenados por identificador, igual que el resto.
    pub roles: Vec<Role>,
    pub channels: Vec<Channel>,
    /// `None` si la plataforma no permitió consultarlos.
    pub hooks: Option<Vec<u64>>,
}

impl Inventory {
    /// Ordena lo recibido. `None` si está vacío, repetido o es demasiado grande.
    pub fn new(
        at: i64,
        mut roles: Vec<Role>,
        mut channels: Vec<Channel>,
        mut hooks: Option<Vec<u64>>,
    ) -> Option<Self> {
        roles.sort_by_key(|role| role.id);
        channels.sort_by_key(|channel| channel.id);
        for channel in &mut channels {
            channel.rules.sort_unstable();
        }
        if let Some(hooks) = &mut hooks {
            hooks.sort_unstable();
        }
        let repeated = roles.windows(2).any(|pair| pair[0].id == pair[1].id)
            || channels.windows(2).any(|pair| pair[0].id == pair[1].id);
        let fits = (1..=MAX_ROLES).contains(&roles.len())
            && channels.len() <= MAX_CHANNELS
            && hooks.as_ref().is_none_or(|hooks| hooks.len() <= MAX_HOOKS);
        (at > 0 && !repeated && fits).then_some(Self {
            at,
            roles,
            channels,
            hooks,
        })
    }

    /// Conserva los webhooks conocidos si esta vez no se pudieron consultar.
    pub fn keeping_hooks(mut self, known: &Self) -> Self {
        if self.hooks.is_none() {
            self.hooks.clone_from(&known.hooks);
        }
        self
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum What {
    RoleAdded,
    RoleRemoved,
    /// Permisos que ganó y perdió.
    RolePowers {
        gained: u64,
        lost: u64,
    },
    BotAdded,
    BotRemoved,
    ChannelAdded,
    ChannelRemoved,
    ChannelAccess,
    HookAdded,
    HookRemoved,
    /// Oleada de ingresos.
    Wave {
        joins: u32,
        young: u32,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Difference {
    pub id: u64,
    pub name: String,
    pub what: What,
}

/// Parejas de dos listas ordenadas. Cada identificador aparece una vez.
fn pairs<'a, T>(
    old: &'a [T],
    new: &'a [T],
    id: impl Fn(&T) -> u64 + Copy + 'a,
) -> impl Iterator<Item = (Option<&'a T>, Option<&'a T>)> {
    let gone = old
        .iter()
        .filter(move |one| new.binary_search_by_key(&id(one), id).is_err())
        .map(|one| (Some(one), None));
    let here = new.iter().map(move |two| {
        let one = old.binary_search_by_key(&id(two), id);
        (one.ok().map(|index| &old[index]), Some(two))
    });
    gone.chain(here)
}

/// Qué cambió entre dos inventarios. Un cambio de nombre no se informa.
pub fn compare(old: &Inventory, new: &Inventory) -> Vec<Difference> {
    let mut found = Vec::new();
    let mut add = |id, name: &str, what| {
        found.push(Difference {
            id,
            name: name.into(),
            what,
        });
    };
    for pair in pairs(&old.roles, &new.roles, |role| role.id) {
        match pair {
            (Some(one), None) if one.bot => add(one.id, &one.name, What::BotRemoved),
            (Some(one), None) => add(one.id, &one.name, What::RoleRemoved),
            (None, Some(two)) if two.bot => add(two.id, &two.name, What::BotAdded),
            (None, Some(two)) => add(two.id, &two.name, What::RoleAdded),
            (Some(one), Some(two)) if one.permissions != two.permissions => {
                let gained = two.permissions & !one.permissions;
                let lost = one.permissions & !two.permissions;
                add(two.id, &two.name, What::RolePowers { gained, lost });
            }
            _ => {}
        }
    }
    for pair in pairs(&old.channels, &new.channels, |channel| channel.id) {
        match pair {
            (Some(one), None) => add(one.id, &one.name, What::ChannelRemoved),
            (None, Some(two)) => add(two.id, &two.name, What::ChannelAdded),
            (Some(one), Some(two)) if one.rules != two.rules || one.people != two.people => {
                add(two.id, &two.name, What::ChannelAccess);
            }
            _ => {}
        }
    }
    // Sin alguna de las dos listas no hay con qué comparar.
    if let (Some(one), Some(two)) = (&old.hooks, &new.hooks) {
        for pair in pairs(one, two, |hook| *hook) {
            match pair {
                (Some(id), None) => add(*id, "", What::HookRemoved),
                (None, Some(id)) => add(*id, "", What::HookAdded),
                _ => {}
            }
        }
    }
    found
}

/// Un rol o un bot que sumó permisos delicados, un webhook nuevo o varias bajas juntas.
pub fn serious(differences: &[Difference], new: &Inventory, delicate: u64) -> bool {
    let powers = |id| {
        let role = new.roles.iter().find(|role| role.id == id);
        role.map_or(0, |role| role.permissions)
    };
    let removals = differences.iter().filter(|difference| {
        matches!(
            difference.what,
            What::RoleRemoved | What::ChannelRemoved | What::BotRemoved
        )
    });
    removals.count() >= MASS
        || differences.iter().any(|difference| match difference.what {
            What::RolePowers { gained, .. } => gained & delicate != 0,
            What::RoleAdded | What::BotAdded => powers(difference.id) & delicate != 0,
            What::HookAdded => true,
            _ => false,
        })
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Logged {
    pub at: i64,
    pub difference: Difference,
}

// No derivar Debug. Puede identificar a quien administra.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Incident {
    pub id: u32,
    pub opened: i64,
    pub by: u64,
    /// Cuándo y quién lo cerró.
    pub closed: Option<(i64, u64)>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Clock,
    /// Ya hay uno abierto.
    Open(u32),
    /// No hay ninguno abierto.
    Absent,
    Full,
    Corrupt,
}

// No derivar Debug. Puede identificar a quien administra.
#[derive(Clone, Default, Eq, PartialEq)]
pub struct Record {
    /// Estado que la administración dio por bueno.
    pub accepted: Option<Inventory>,
    /// Último estado conocido. Permite notar lo que cambió con el bot apagado.
    pub seen: Option<Inventory>,
    log: Vec<Logged>,
    last: u32,
    incidents: Vec<Incident>,
}

impl Record {
    pub fn restore(
        accepted: Option<Inventory>,
        seen: Option<Inventory>,
        log: Vec<Logged>,
        last: u32,
        incidents: Vec<Incident>,
    ) -> Result<Self, Error> {
        let open = incidents
            .iter()
            .filter(|incident| incident.closed.is_none());
        let sound = |incident: &Incident| {
            let ordered = incident.closed.is_none_or(|(at, _)| at >= incident.opened);
            incident.id > 0 && incident.id <= last && incident.opened > 0 && ordered
        };
        if log.len() > MAX_LOG
            || log.iter().any(|entry| entry.at <= 0)
            || incidents.len() > MAX_INCIDENTS
            || incidents.windows(2).any(|pair| pair[0].id >= pair[1].id)
            || !incidents.iter().all(sound)
            || open.count() > 1
        {
            return Err(Error::Corrupt);
        }
        Ok(Self {
            accepted,
            seen,
            log,
            last,
            incidents,
        })
    }

    pub fn log(&self) -> &[Logged] {
        &self.log
    }

    /// Último número usado y todos los incidentes.
    pub fn incidents(&self) -> (u32, &[Incident]) {
        (self.last, &self.incidents)
    }

    /// Con la lista llena se pierden los más antiguos.
    pub fn note(&mut self, differences: impl IntoIterator<Item = Difference>, at: i64) {
        let entries = differences
            .into_iter()
            .map(|difference| Logged { at, difference });
        self.log.extend(entries);
        let extra = self.log.len().saturating_sub(MAX_LOG);
        self.log.drain(..extra);
    }

    pub fn open(&mut self, by: u64, now: i64) -> Result<u32, Error> {
        if now <= 0 {
            return Err(Error::Clock);
        }
        if let Some(open) = self.current() {
            return Err(Error::Open(open.id));
        }
        let id = self.last.checked_add(1).ok_or(Error::Full)?;
        if self.incidents.len() >= MAX_INCIDENTS {
            self.incidents.remove(0);
        }
        self.last = id;
        self.incidents.push(Incident {
            id,
            opened: now,
            by,
            closed: None,
        });
        Ok(id)
    }

    pub fn close(&mut self, by: u64, now: i64) -> Result<Incident, Error> {
        let open = self
            .incidents
            .iter_mut()
            .find(|incident| incident.closed.is_none())
            .ok_or(Error::Absent)?;
        // Un reloj atrasado no puede cerrar antes de abrir.
        open.closed = Some((now.max(open.opened), by));
        Ok(*open)
    }

    pub fn current(&self) -> Option<Incident> {
        let mut open = self.incidents.iter();
        open.find(|incident| incident.closed.is_none()).copied()
    }

    pub fn latest(&self) -> Option<Incident> {
        self.incidents.last().copied()
    }

    /// Cambios anotados durante un incidente.
    pub fn during(&self, incident: &Incident) -> impl Iterator<Item = &Logged> {
        let (from, to) = (
            incident.opened,
            incident.closed.map_or(i64::MAX, |(at, _)| at),
        );
        self.log
            .iter()
            .filter(move |entry| (from..=to).contains(&entry.at))
    }

    /// Retira lo que cumplió su plazo. Un incidente abierto no vence.
    pub fn expire(&mut self, now: i64) -> bool {
        if now <= 0 {
            return false;
        }
        let before = (self.log.len(), self.incidents.len());
        let kept = |at: i64| now < at.saturating_add(RETENTION);
        self.log.retain(|entry| kept(entry.at));
        self.incidents
            .retain(|incident| incident.closed.is_none_or(|(at, _)| kept(at)));
        before != (self.log.len(), self.incidents.len())
    }
}
