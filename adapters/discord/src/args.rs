// SPDX-License-Identifier: AGPL-3.0-only
//! Opciones de un subcomando. Se retiran de a una y al final no puede sobrar ninguna, así que
//! una opción repetida, ajena o de otro tipo anula el pedido.
use serenity::all::{
    ChannelId, CommandDataOption, CommandDataOptionValue, CommandInteraction, RoleId, UserId,
};

pub const INVALID: &str = "Revisá los datos del comando.";

pub struct Args<'a> {
    command: &'a CommandInteraction,
    left: Vec<&'a CommandDataOption>,
}

impl<'a> Args<'a> {
    /// Nombre del subcomando y sus opciones.
    pub fn of(command: &'a CommandInteraction) -> Option<(&'a str, Self)> {
        let [action] = command.data.options.as_slice() else {
            return None;
        };
        let CommandDataOptionValue::SubCommand(options) = &action.value else {
            return None;
        };
        let left = options.iter().collect();
        Some((action.name.as_str(), Self { command, left }))
    }

    /// Un tipo inesperado queda sin retirar y `finish` lo rechaza.
    fn take<T>(
        &mut self,
        name: &str,
        read: impl Fn(&'a CommandDataOptionValue) -> Option<T>,
    ) -> Option<T> {
        let index = self.left.iter().position(|option| option.name == name)?;
        let value = read(&self.left[index].value)?;
        self.left.remove(index);
        Some(value)
    }

    pub fn text(&mut self, name: &str) -> Option<&'a str> {
        self.take(name, |value| match value {
            CommandDataOptionValue::String(text) => Some(text.as_str()),
            _ => None,
        })
    }

    pub fn number(&mut self, name: &str) -> Option<i64> {
        self.take(name, |value| match value {
            CommandDataOptionValue::Integer(number) => Some(*number),
            _ => None,
        })
    }

    pub fn decimal(&mut self, name: &str) -> Option<f64> {
        self.take(name, |value| match value {
            CommandDataOptionValue::Number(number) => Some(*number),
            _ => None,
        })
    }

    pub fn flag(&mut self, name: &str) -> Option<bool> {
        self.take(name, |value| match value {
            CommandDataOptionValue::Boolean(flag) => Some(*flag),
            _ => None,
        })
    }

    pub fn person(&mut self, name: &str) -> Option<UserId> {
        let users = &self.command.data.resolved.users;
        self.take(name, |value| match value {
            CommandDataOptionValue::User(id) if users.contains_key(id) => Some(*id),
            _ => None,
        })
    }

    pub fn channel(&mut self, name: &str) -> Option<ChannelId> {
        let channels = &self.command.data.resolved.channels;
        self.take(name, |value| match value {
            CommandDataOptionValue::Channel(id) if channels.contains_key(id) => Some(*id),
            _ => None,
        })
    }

    pub fn role(&mut self, name: &str) -> Option<RoleId> {
        let roles = &self.command.data.resolved.roles;
        self.take(name, |value| match value {
            CommandDataOptionValue::Role(id) if roles.contains_key(id) => Some(*id),
            _ => None,
        })
    }

    pub fn is_empty(&self) -> bool {
        self.left.is_empty()
    }

    /// Todo lo recibido se usó.
    pub fn finish(self) -> Option<()> {
        self.left.is_empty().then_some(())
    }
}
