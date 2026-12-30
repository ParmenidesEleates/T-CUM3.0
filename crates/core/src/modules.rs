// SPDX-License-Identifier: AGPL-3.0-only
//! Funciones opcionales de una comunidad. Los datos propios, la ayuda y la
//! administración de módulos nunca dependen de estos interruptores.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Module {
    Moderation,
    Notices,
    Roles,
    Polls,
    Utilities,
    Draws,
    Reminders,
}

impl Module {
    pub const ALL: [Self; 7] = [
        Self::Moderation,
        Self::Notices,
        Self::Roles,
        Self::Polls,
        Self::Utilities,
        Self::Draws,
        Self::Reminders,
    ];
}

/// Por omisión se mantiene el comportamiento de las instalaciones existentes.
/// El orden interno de los bits no forma parte del formato persistido.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Modules {
    disabled: u32,
}

impl Modules {
    pub const ALL_ENABLED: Self = Self { disabled: 0 };

    pub const fn enabled(self, module: Module) -> bool {
        self.disabled & (1 << module as u8) == 0
    }

    pub fn set(&mut self, module: Module, enabled: bool) {
        let bit = 1_u32 << module as u8;
        if enabled {
            self.disabled &= !bit;
        } else {
            self.disabled |= bit;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_combination_is_independent_and_reversible() {
        for mask in 0..(1 << Module::ALL.len()) {
            let mut modules = Modules::default();
            for (index, module) in Module::ALL.into_iter().enumerate() {
                modules.set(module, mask & (1 << index) != 0);
            }
            for (index, module) in Module::ALL.into_iter().enumerate() {
                assert_eq!(modules.enabled(module), mask & (1 << index) != 0);
                modules.set(module, true);
                modules.set(module, true);
            }
            assert_eq!(modules, Modules::ALL_ENABLED);
        }
    }
}
