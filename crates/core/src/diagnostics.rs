// SPDX-License-Identifier: AGPL-3.0-only
//! Decide por qué una función no está disponible, a partir de hechos ya comprobados.
//! El adaptador reúne los hechos y traduce el resultado.
use std::cmp::Ordering;

#[cfg(test)]
mod tests;

/// Resultado de una comprobación. Una consulta fallida nunca equivale a un permiso denegado.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Fact {
    Yes,
    No,
    Unknown,
}

impl From<bool> for Fact {
    fn from(value: bool) -> Self {
        if value { Self::Yes } else { Self::No }
    }
}

/// Condiciones de una función, en el orden en que conviene resolverlas.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Check {
    /// La comunidad no pausó el módulo.
    Active,
    /// La instalación ofrece lo que la función necesita.
    Dependency,
    /// La administración ya eligió el canal, el rol o el texto.
    Configured,
    /// La función admite ese tipo de canal.
    ChannelKind,
    /// El bot ve el canal.
    ChannelVisible,
    /// El bot tiene los permisos de la función.
    BotPermission,
    /// El rol se puede repartir sin entregar permisos sensibles.
    RoleAllowed,
    /// El bot está por encima del rol o de la persona.
    BotRank,
    /// Quien consulta está por encima del rol o de la persona.
    ActorRank,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Facts {
    /// Quien consulta tiene permiso para usar la función.
    pub actor: Fact,
    /// Solo las condiciones que la función necesita.
    pub checks: Vec<(Check, Fact)>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Outcome {
    /// Falta el permiso de la persona. No informa nada más.
    Forbidden,
    /// No se pudo confirmar el permiso de la persona. No informa nada más.
    Unconfirmed,
    /// Ambas listas están ordenadas y sin repeticiones. Vacías, la función está disponible.
    Checked {
        problems: Vec<Check>,
        unverified: Vec<Check>,
    },
}

/// Discord exige una posición estrictamente superior.
pub fn outranks(position: Option<Ordering>) -> Fact {
    position.map_or(Fact::Unknown, |order| (order == Ordering::Greater).into())
}

pub fn evaluate(facts: Facts) -> Outcome {
    match facts.actor {
        Fact::No => return Outcome::Forbidden,
        Fact::Unknown => return Outcome::Unconfirmed,
        Fact::Yes => {}
    }
    let collect = |wanted: Fact| {
        let mut found: Vec<_> = facts
            .checks
            .iter()
            .filter(|(_, fact)| *fact == wanted)
            .map(|(check, _)| *check)
            .collect();
        found.sort_unstable();
        found.dedup();
        found
    };
    let problems = collect(Fact::No);
    let mut unverified = collect(Fact::Unknown);
    // Un problema confirmado prevalece sobre otra consulta fallida de lo mismo.
    unverified.retain(|check| !problems.contains(check));
    Outcome::Checked {
        problems,
        unverified,
    }
}
