// SPDX-License-Identifier: AGPL-3.0-only
//! Roles que cada persona puede elegir: los paneles publicados y las reglas entre roles.
//! Las reglas valen para toda la comunidad, así que dos paneles no pueden contradecirse.
//! Los identificadores son opacos.

#[cfg(test)]
mod tests;

pub const MAX_PANELS: usize = 25;
/// Roles de un panel o de un grupo incompatible.
pub const MAX_ROLES: usize = 10;
pub const MAX_GROUPS: usize = 20;
pub const MAX_NEEDS: usize = 50;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Look {
    Buttons,
    Menu,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Panel {
    /// Número corto. Nunca se reutiliza.
    pub id: u32,
    /// Cambia con cada edición. Un mensaje viejo lleva una versión que ya no vale.
    pub version: u32,
    pub look: Look,
    pub channel: u64,
    /// Ausente mientras no se confirme la publicación.
    pub message: Option<u64>,
    pub text: String,
    pub roles: Vec<u64>,
    /// Cuántos roles de este panel puede tener cada persona. `None` si no hay límite.
    pub max: Option<u8>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// Cantidades o identificadores fuera de los límites.
    Invalid,
    Full,
    Unknown,
    /// Ese rol ya está en otro grupo incompatible.
    Grouped(u64),
    /// Para tener este rol harían falta roles que se piden entre sí.
    Cycle(u64),
    /// Este rol pide otro que es incompatible con él o con lo que ya pide.
    Contradiction(u64),
    /// Con el máximo del panel nadie podría elegir este rol.
    Unreachable {
        panel: u32,
        role: u64,
    },
}

/// Qué corresponde hacer con el rol elegido.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Choice {
    /// Ya lo tiene. Elegirlo otra vez lo quita.
    Drop,
    /// Primero se quitan los incompatibles.
    Give { replace: Vec<u64> },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Obstacle {
    /// Antes hace falta este otro rol.
    Needs(u64),
    /// Ya tiene el máximo de roles del panel.
    Limit(u8),
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Catalog {
    last: u32,
    /// Ordenados por número.
    panels: Vec<Panel>,
    /// Cada rol está en un grupo como máximo.
    groups: Vec<Vec<u64>>,
    /// Rol y el que hay que tener antes.
    needs: Vec<(u64, u64)>,
}

/// Todo lo que se guarda.
pub struct Parts<'a> {
    pub last: u32,
    pub panels: &'a [Panel],
    pub groups: &'a [Vec<u64>],
    pub needs: &'a [(u64, u64)],
}

fn distinct(roles: &[u64]) -> bool {
    let mut seen = roles.iter().enumerate();
    !roles.contains(&0) && seen.all(|(index, role)| !roles[..index].contains(role))
}

fn sound(panel: &Panel) -> bool {
    panel.id != 0
        && panel.version != 0
        && panel.channel != 0
        && panel.message != Some(0)
        && !panel.text.is_empty()
        && (1..=MAX_ROLES).contains(&panel.roles.len())
        && distinct(&panel.roles)
        && panel
            .max
            .is_none_or(|max| (1..=MAX_ROLES).contains(&max.into()))
}

impl Catalog {
    pub fn restore(
        last: u32,
        panels: Vec<Panel>,
        groups: Vec<Vec<u64>>,
        needs: Vec<(u64, u64)>,
    ) -> Result<Self, Error> {
        let catalog = Self {
            last,
            panels,
            groups,
            needs,
        };
        let ordered = catalog.panels.windows(2).all(|two| two[0].id < two[1].id);
        let known = catalog.panels.last().is_none_or(|panel| panel.id <= last);
        if !ordered || !known {
            return Err(Error::Invalid);
        }
        catalog.check()?;
        Ok(catalog)
    }

    pub fn parts(&self) -> Parts<'_> {
        Parts {
            last: self.last,
            panels: &self.panels,
            groups: &self.groups,
            needs: &self.needs,
        }
    }

    pub fn panel(&self, id: u32) -> Option<&Panel> {
        self.panels.iter().find(|panel| panel.id == id)
    }

    /// Roles que nadie puede tener junto con este.
    pub fn rivals(&self, role: u64) -> impl Iterator<Item = u64> + '_ {
        let group = self.groups.iter().find(move |group| group.contains(&role));
        let others = group.into_iter().flatten().copied();
        others.filter(move |other| *other != role)
    }

    pub fn needed(&self, role: u64) -> Option<u64> {
        let mut needs = self.needs.iter();
        needs.find(|(own, _)| *own == role).map(|(_, other)| *other)
    }

    /// El rol y todo lo que hay que tener antes. `None` si se piden en círculo.
    fn chain(&self, role: u64) -> Option<Vec<u64>> {
        let mut chain = vec![role];
        while let Some(next) = self.needed(*chain.last()?) {
            if chain.contains(&next) {
                return None;
            }
            chain.push(next);
        }
        Some(chain)
    }

    /// Ninguna combinación de reglas puede dejar un rol imposible de elegir.
    fn check(&self) -> Result<(), Error> {
        if self.panels.len() > MAX_PANELS
            || self.groups.len() > MAX_GROUPS
            || self.needs.len() > MAX_NEEDS
        {
            return Err(Error::Full);
        }
        let owners: Vec<_> = self.needs.iter().map(|(role, _)| *role).collect();
        let size = 2..=MAX_ROLES;
        if !self.panels.iter().all(sound)
            || !distinct(&owners)
            || self.needs.iter().any(|(_, needed)| *needed == 0)
            || !self
                .groups
                .iter()
                .all(|group| size.contains(&group.len()) && distinct(group))
        {
            return Err(Error::Invalid);
        }
        let mut grouped = Vec::new();
        for role in self.groups.iter().flatten() {
            if grouped.contains(role) {
                return Err(Error::Grouped(*role));
            }
            grouped.push(*role);
        }
        for role in owners {
            let chain = self.chain(role).ok_or(Error::Cycle(role))?;
            let clash = |one: &u64| self.rivals(*one).any(|other| chain.contains(&other));
            if chain.iter().any(clash) {
                return Err(Error::Contradiction(role));
            }
        }
        for panel in &self.panels {
            let Some(max) = panel.max else { continue };
            for role in &panel.roles {
                let chain = self.chain(*role).ok_or(Error::Cycle(*role))?;
                let own = chain.iter().filter(|role| panel.roles.contains(role));
                if own.count() > max.into() {
                    return Err(Error::Unreachable {
                        panel: panel.id,
                        role: *role,
                    });
                }
            }
        }
        Ok(())
    }

    /// Un cambio que deja reglas contradictorias no se aplica.
    fn edit<T>(&mut self, change: impl FnOnce(&mut Self) -> Result<T, Error>) -> Result<T, Error> {
        let mut next = self.clone();
        let result = change(&mut next)?;
        next.check()?;
        *self = next;
        Ok(result)
    }

    /// Agrega un panel antes de publicarlo. Devuelve su número.
    pub fn add(
        &mut self,
        look: Look,
        channel: u64,
        text: String,
        roles: Vec<u64>,
    ) -> Result<u32, Error> {
        self.edit(|next| {
            next.last = next.last.checked_add(1).ok_or(Error::Full)?;
            next.panels.push(Panel {
                id: next.last,
                version: 1,
                look,
                channel,
                message: None,
                text,
                roles,
                max: None,
            });
            Ok(next.last)
        })
    }

    /// Cambia lo que se muestra. Devuelve la versión nueva.
    pub fn redraw(
        &mut self,
        id: u32,
        text: Option<String>,
        roles: Option<Vec<u64>>,
    ) -> Result<u32, Error> {
        self.edit(|next| {
            let panel = next.panel_mut(id)?;
            panel.version = panel.version.checked_add(1).ok_or(Error::Full)?;
            if let Some(text) = text {
                panel.text = text;
            }
            if let Some(roles) = roles {
                panel.roles = roles;
            }
            Ok(panel.version)
        })
    }

    /// Vuelve al panel anterior si la edición no llegó al mensaje.
    pub fn revert(&mut self, old: Panel, version: u32) -> bool {
        let undone = self.edit(|next| {
            let panel = next.panel_mut(old.id)?;
            if panel.version != version {
                return Err(Error::Unknown);
            }
            // El máximo pudo cambiar por separado.
            let max = panel.max;
            *panel = Panel { max, ..old };
            Ok(())
        });
        undone.is_ok()
    }

    pub fn published(&mut self, id: u32, message: u64) -> bool {
        let Ok(panel) = self.panel_mut(id) else {
            return false;
        };
        message != 0 && panel.message.replace(message) != Some(message)
    }

    pub fn limit(&mut self, id: u32, max: Option<u8>) -> Result<(), Error> {
        self.edit(|next| {
            next.panel_mut(id)?.max = max;
            Ok(())
        })
    }

    pub fn remove(&mut self, id: u32) -> Option<Panel> {
        let index = self.panels.iter().position(|panel| panel.id == id)?;
        Some(self.panels.remove(index))
    }

    fn panel_mut(&mut self, id: u32) -> Result<&mut Panel, Error> {
        let mut panels = self.panels.iter_mut();
        panels.find(|panel| panel.id == id).ok_or(Error::Unknown)
    }

    pub fn group(&mut self, roles: Vec<u64>) -> Result<(), Error> {
        self.edit(|next| {
            next.groups.push(roles);
            Ok(())
        })
    }

    /// Deshace el grupo de un rol.
    pub fn ungroup(&mut self, role: u64) -> Option<Vec<u64>> {
        let index = self.groups.iter().position(|group| group.contains(&role))?;
        Some(self.groups.remove(index))
    }

    /// Pide tener `needed` antes de elegir `role`. Reemplaza lo que pedía.
    pub fn require(&mut self, role: u64, needed: u64) -> Result<(), Error> {
        self.edit(|next| {
            next.free(role);
            next.needs.push((role, needed));
            Ok(())
        })
    }

    pub fn free(&mut self, role: u64) -> bool {
        let before = self.needs.len();
        self.needs.retain(|(own, _)| *own != role);
        before != self.needs.len()
    }

    /// Decide con los roles que la persona tiene ahora. Sin panel no hay un máximo.
    pub fn choose(
        &self,
        panel: Option<&Panel>,
        role: u64,
        held: &[u64],
    ) -> Result<Choice, Obstacle> {
        if held.contains(&role) {
            return Ok(Choice::Drop);
        }
        if let Some(needed) = self.needed(role)
            && !held.contains(&needed)
        {
            return Err(Obstacle::Needs(needed));
        }
        let replace: Vec<_> = self
            .rivals(role)
            .filter(|rival| held.contains(rival))
            .collect();
        if let Some(panel) = panel
            && let Some(max) = panel.max
        {
            let kept = panel
                .roles
                .iter()
                .filter(|own| held.contains(own) && !replace.contains(own));
            if kept.count() >= max.into() {
                return Err(Obstacle::Limit(max));
            }
        }
        Ok(Choice::Give { replace })
    }
}
