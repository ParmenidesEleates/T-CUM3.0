// SPDX-License-Identifier: AGPL-3.0-only
//! Límites y exclusiones que elige la administración. Solo canales, roles y números.
use bot_application::antispam::Limit;
use serde::{Deserialize, Serialize};
use serenity::all::{ChannelId, RoleId};

/// Topes por servidor, para que el archivo no crezca sin control.
pub const MAX_LIMITS: usize = 50;
pub const MAX_ROLES: usize = 20;
pub const MAX_CHANNELS: usize = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Own {
    pub channel: ChannelId,
    pub messages: u8,
    pub seconds: u8,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Policy {
    /// Canales con un límite distinto del inicial.
    pub limits: Vec<Own>,
    pub roles: Vec<RoleId>,
    pub channels: Vec<ChannelId>,
}

fn unique<T: Ord>(values: impl Iterator<Item = T>) -> bool {
    let mut values: Vec<_> = values.collect();
    values.sort_unstable();
    values.windows(2).all(|pair| pair[0] != pair[1])
}

impl Policy {
    pub fn is_valid(&self) -> bool {
        self.limits.len() <= MAX_LIMITS
            && self.roles.len() <= MAX_ROLES
            && self.channels.len() <= MAX_CHANNELS
            && self
                .limits
                .iter()
                .all(|own| Limit::new(own.messages, own.seconds).is_some())
            && unique(self.limits.iter().map(|own| own.channel))
            && unique(self.roles.iter())
            && unique(self.channels.iter())
    }

    pub fn limit(&self, channel: ChannelId) -> Limit {
        self.limits
            .iter()
            .find(|own| own.channel == channel)
            .and_then(|own| Limit::new(own.messages, own.seconds))
            .unwrap_or_default()
    }

    /// Guarda el límite de un canal. El inicial no ocupa lugar. Falla si no queda.
    pub fn set_limit(&mut self, channel: ChannelId, limit: Limit) -> bool {
        self.limits.retain(|own| own.channel != channel);
        if limit == Limit::default() {
            return true;
        }
        if self.limits.len() >= MAX_LIMITS {
            return false;
        }
        self.limits.push(Own {
            channel,
            messages: limit.messages(),
            seconds: limit.seconds(),
        });
        true
    }

    pub fn skips(&self, channel: ChannelId) -> bool {
        self.channels.contains(&channel)
    }

    pub fn exempts(&self, roles: &[RoleId]) -> bool {
        roles.iter().any(|role| self.roles.contains(role))
    }
}
