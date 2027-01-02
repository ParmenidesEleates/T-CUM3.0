// SPDX-License-Identifier: AGPL-3.0-only
//! Qué puede ver ahora quien hace un pedido. Un canal que no ve no se nombra ni se cuenta.
use serde_json::Value;
use serenity::all::{
    ChannelId, ChannelType, CommandInteraction, GuildChannel, GuildId, Http, LightMethod,
    Permissions, Request, Route, UserId,
};

use crate::{
    channels::{Scene, limited},
    diagnostic_checks::permissions,
    report,
};

#[cfg(test)]
pub mod tests;

/// Igual para un canal invisible, ajeno o inexistente.
pub const HIDDEN: &str = "No puedo usar ese canal. Elegí uno que puedas ver.";
/// No depende de lo que haya cargado, para no revelarlo.
pub const UNCHECKED: &str = "No pude comprobar qué canales podés ver, así que no muestro ninguno. Probá de nuevo en un rato.";
/// Canales que se pueden ofrecer.
pub const KINDS: [ChannelType; 5] = [
    ChannelType::Text,
    ChannelType::News,
    ChannelType::Voice,
    ChannelType::Stage,
    ChannelType::Forum,
];
/// Espacio de una lista. El pie de fuentes puede ocupar más de mil unidades.
const ROOM: usize = 750;

/// Datos recién consultados.
pub struct View {
    pub scene: Scene,
    channels: Vec<GuildChannel>,
}

impl View {
    /// `None` si falta algún dato para calcular los permisos.
    pub async fn of(http: &Http, guild: GuildId, own: UserId, user: UserId) -> Option<Self> {
        let (scene, channels) =
            tokio::join!(Scene::of(http, guild, own, user), channels(http, guild));
        let scene = scene
            .map_err(|error| report("comprobar los permisos", error))
            .ok()??;
        let channels = channels
            .map_err(|error| report("consultar los canales", error))
            .ok()??;
        Some(Self { scene, channels })
    }

    pub async fn new(http: &Http, guild: GuildId, command: &CommandInteraction) -> Option<Self> {
        let own = UserId::new(command.application_id.get());
        Self::of(http, guild, own, command.user.id).await
    }

    /// Para publicar en nombre de alguien, consultar sus permisos después del canal y del bot.
    pub async fn publication(
        http: &Http,
        guild: GuildId,
        command: &CommandInteraction,
    ) -> Option<Self> {
        let own = UserId::new(command.application_id.get());
        let user = command.user.id;
        let (channels, bot) =
            tokio::try_join!(channels(http, guild), limited(http.get_member(guild, own))).ok()?;
        let channels = channels?;
        let (details, actor) = tokio::try_join!(
            limited(http.get_guild(guild)),
            limited(http.get_member(guild, user))
        )
        .ok()?;
        if details.id != guild
            || !crate::diagnostic_checks::is_complete(&details, &bot, own)
            || !crate::diagnostic_checks::is_complete(&details, &actor, user)
        {
            return None;
        }
        Some(Self {
            scene: Scene {
                guild: details,
                bot,
                actor,
            },
            channels,
        })
    }

    /// El canal, si quien pide lo ve.
    pub fn channel(&self, id: u64) -> Option<&GuildChannel> {
        let channel = self.channels.iter().find(|c| c.id.get() == id)?;
        self.actor_in(channel).view_channel().then_some(channel)
    }

    pub fn sees(&self, id: u64) -> bool {
        self.channel(id).is_some()
    }

    /// Discord informó todos los canales y este no está.
    pub fn is_gone(&self, id: u64) -> bool {
        self.channels.iter().all(|c| c.id.get() != id)
    }

    pub fn actor_in(&self, channel: &GuildChannel) -> Permissions {
        permissions(&self.scene.guild, Some(channel), &self.scene.actor)
    }

    pub fn bot_in(&self, channel: &GuildChannel) -> Permissions {
        permissions(&self.scene.guild, Some(channel), &self.scene.bot)
    }

    /// Conserva **Gestionar servidor**.
    pub fn manages(&self) -> bool {
        permissions(&self.scene.guild, None, &self.scene.actor).manage_guild()
    }

    pub fn bot_manages(&self) -> bool {
        permissions(&self.scene.guild, None, &self.scene.bot).manage_guild()
    }
}

/// Todos los canales. `None` si a alguno le falta un dato, porque Serenity lo completaría con
/// uno que permite verlo.
async fn channels(http: &Http, guild: GuildId) -> serenity::Result<Option<Vec<GuildChannel>>> {
    let route = Route::GuildChannels { guild_id: guild };
    let list = http.fire::<Vec<Value>>(Request::new(route, LightMethod::Get));
    let mut channels = Vec::new();
    for mut data in limited(list).await? {
        let Some(fields) = data.as_object_mut() else {
            return Ok(None);
        };
        if fields
            .get("permission_overwrites")
            .is_none_or(Value::is_null)
        {
            return Ok(None);
        }
        // En una lista puede faltar, porque ya está en la dirección.
        fields
            .entry("guild_id")
            .or_insert_with(|| guild.to_string().into());
        let channel: GuildChannel = serde_json::from_value(data)?;
        if channel.guild_id != guild {
            return Ok(None);
        }
        channels.push(channel);
    }
    Ok(Some(channels))
}

pub fn units(text: &str) -> usize {
    text.encode_utf16().count()
}

/// Reparte renglones en páginas que entran completas, sin cortar ninguno.
pub fn paged(title: &str, lines: &[String], page: usize, command: &str) -> String {
    let mut pages: Vec<String> = vec![String::new()];
    for line in lines {
        match pages.last_mut() {
            Some(last) if last.is_empty() || units(last) + units(line) < ROOM => {
                if !last.is_empty() {
                    last.push('\n');
                }
                last.push_str(line);
            }
            _ => pages.push(line.clone()),
        }
    }
    let total = pages.len();
    let Some(shown) = page.checked_sub(1).and_then(|index| pages.get(index)) else {
        return format!("Esa página no existe. Consultá `{command}`.");
    };
    let mut text = format!("{title}\n{shown}");
    if total > 1 {
        text.push_str(&format!("\nPágina {page} de {total}"));
        if page < total {
            text.push_str(&format!(" · `{command} pagina:{}`", page + 1));
        }
    }
    text
}

/// Página pedida. Sin elegir, la primera. `None` si no es un número válido.
pub fn page(args: &mut crate::args::Args) -> Option<usize> {
    match args.number("pagina") {
        None => Some(1),
        Some(page) => usize::try_from(page).ok().filter(|page| *page > 0),
    }
}

/// Un texto que nombra un canal lo mostraría a quien no lo ve.
pub fn names_a_channel(text: &str) -> bool {
    text.contains("<#") || text.to_lowercase().contains("/channels/")
}

/// Dirección de un canal de este servidor, para el enlace a un mensaje.
pub fn message_link(guild: GuildId, channel: ChannelId, message: u64) -> String {
    format!("https://discord.com/channels/{guild}/{channel}/{message}")
}
