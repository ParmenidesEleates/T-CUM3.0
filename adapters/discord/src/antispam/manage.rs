// SPDX-License-Identifier: AGPL-3.0-only
//! Límites, exclusiones, ensayo y resumen del antispam. Un cambio que podría alcanzar a más
//! mensajes devuelve los canales a observación, para poder revisarlo antes de proteger.
use bot_application::{
    antispam::{Arrival, Limit, MESSAGES, Mode, SECONDS, simulate},
    modules::Module,
};
use serenity::all::{
    ChannelId, ChannelType, CommandInteraction, CommandOptionType, CreateCommandOption,
    GuildChannel, GuildId, Http, MessageType, Permissions, RoleId,
};

use super::{
    AntiSpam, PAUSED,
    policy::{MAX_CHANNELS, MAX_LIMITS, MAX_ROLES, Policy},
    refused, sent_at, shown,
};
use crate::{
    args::{Args, INVALID},
    channels::{INCOMPLETE, Scene, limited},
    diagnostic_checks::{Place, permissions, read_channel},
    purge,
    settings::Store,
};

pub const ACTIONS: [&str; 5] = [
    "configurar",
    "excluir",
    "simular",
    "metricas",
    "restablecer",
];
const ADD: &str = "agregar";
const REMOVE: &str = "quitar";

const NOT_HERE: &str =
    "El antispam solo funciona en canales de texto o de anuncios. Los hilos no están incluidos.";
const NOT_ALLOWED: &str = "No hice cambios. En este canal necesitás **Ver canal** y **Gestionar mensajes**, y en el servidor **Gestionar servidor**.";
const HIDDEN: &str = "No hice cambios. Elegí un canal de texto o de anuncios que puedas ver.";

pub fn options() -> Vec<CreateCommandOption> {
    use CommandOptionType::{Boolean, Channel, Integer, Role, String, SubCommand};
    let sub = |name: &str, text: &str| CreateCommandOption::new(SubCommand, name, text);
    let range = |name: &str, text: &str, range: std::ops::RangeInclusive<u8>| {
        CreateCommandOption::new(Integer, name, text)
            .min_int_value((*range.start()).into())
            .max_int_value((*range.end()).into())
    };
    let messages = |text: &str| range("mensajes", text, MESSAGES);
    let seconds = |text: &str| range("segundos", text, SECONDS);
    vec![
        sub(
            "configurar",
            "Cambiá el límite de este canal. Vuelve a observación.",
        )
        .add_sub_option(messages("Mensajes que se admiten por persona.").required(true))
        .add_sub_option(seconds("En cuántos segundos.").required(true)),
        sub("excluir", "Elegí roles o canales que el antispam no toca.")
            .add_sub_option(
                CreateCommandOption::new(String, "accion", "Agregar o quitar la exclusión.")
                    .add_string_choice("Agregar", ADD)
                    .add_string_choice("Quitar", REMOVE)
                    .required(true),
            )
            .add_sub_option(CreateCommandOption::new(
                Role,
                "rol",
                "Rol que queda exento.",
            ))
            .add_sub_option(
                CreateCommandOption::new(Channel, "canal", "Canal que no se mide.")
                    .channel_types(vec![ChannelType::Text, ChannelType::News]),
            ),
        sub(
            "simular",
            "Probá un límite con los mensajes recientes, sin borrar nada.",
        )
        .add_sub_option(messages("Si no elegís, el límite actual."))
        .add_sub_option(seconds("Si no elegís, los segundos actuales.")),
        sub("metricas", "Consultá los canales vigilados que podés ver."),
        sub(
            "restablecer",
            "Volvé al límite inicial en este canal o en todo el servidor.",
        )
        .add_sub_option(CreateCommandOption::new(
            Boolean,
            "todo",
            "Verdadero para borrar también las exclusiones y los demás límites.",
        )),
    ]
}

pub struct Desk<'a> {
    pub antispam: &'a AntiSpam,
    pub http: &'a Http,
    pub command: &'a CommandInteraction,
    pub guild: GuildId,
    pub store: &'a Store,
}

fn is_supported(channel: &GuildChannel) -> bool {
    matches!(channel.kind, ChannelType::Text | ChannelType::News)
}

/// `None` si no entra en el tipo. Los márgenes los comprueba `Limit`.
fn small(value: Option<i64>) -> Option<Option<u8>> {
    value.map(u8::try_from).transpose().ok()
}

impl Desk<'_> {
    pub async fn run(&self, action: &str, args: Args<'_>) -> serenity::Result<String> {
        self.attend(action, args)
            .await
            .unwrap_or_else(|| Ok(INVALID.into()))
    }

    /// Valida la orden completa antes de consultar a Discord.
    async fn attend(&self, action: &str, mut args: Args<'_>) -> Option<serenity::Result<String>> {
        Some(match action {
            "configurar" => {
                let messages = small(args.number("mensajes"))??;
                let seconds = small(args.number("segundos"))??;
                args.finish()?;
                self.configure(Limit::new(messages, seconds)?).await
            }
            "excluir" => {
                let add = match args.text("accion")? {
                    ADD => true,
                    REMOVE => false,
                    _ => return None,
                };
                let role = args.role("rol");
                let channel = args.channel("canal");
                args.finish()?;
                if role.is_none() && channel.is_none() {
                    return Some(Ok(
                        "Elegí un rol, un canal o los dos. No hice cambios.".into()
                    ));
                }
                self.exclude(add, role, channel).await
            }
            "simular" => {
                let current = self.store.policy().limit(self.command.channel_id);
                let messages = small(args.number("mensajes"))?.unwrap_or(current.messages());
                let seconds = small(args.number("segundos"))?.unwrap_or(current.seconds());
                args.finish()?;
                self.rehearse(Limit::new(messages, seconds)?).await
            }
            "metricas" => {
                args.finish()?;
                self.metrics().await
            }
            "restablecer" => {
                let all = args.flag("todo").unwrap_or(false);
                args.finish()?;
                self.reset(all).await
            }
            _ => return None,
        })
    }

    /// Datos actuales del canal, si la persona conserva sus permisos. El error es para ella.
    async fn here(&self) -> serenity::Result<Result<(Scene, GuildChannel), String>> {
        let (scene, place) = tokio::try_join!(
            Scene::new(self.http, self.guild, self.command),
            limited(read_channel(self.http, self.guild, self.command.channel_id)),
        )?;
        let Some(scene) = scene else {
            return Ok(Err(INCOMPLETE.into()));
        };
        let Place::Read(channel) = place else {
            return Ok(Err(NOT_HERE.into()));
        };
        if !is_supported(&channel) {
            return Ok(Err(NOT_HERE.into()));
        }
        let own = permissions(&scene.guild, Some(&channel), &scene.actor);
        let needed = Permissions::VIEW_CHANNEL | Permissions::MANAGE_MESSAGES;
        let manages = permissions(&scene.guild, None, &scene.actor).manage_guild();
        Ok(if own.contains(needed) && manages {
            Ok((scene, *channel))
        } else {
            Err(NOT_ALLOWED.into())
        })
    }

    /// La administración pudo pausar la moderación durante las consultas.
    fn is_paused(&self) -> bool {
        !self.store.status().modules.enabled(Module::Moderation)
    }

    /// Guarda un cambio. `None` si no hay nada distinto.
    async fn save<T>(
        &self,
        change: impl FnOnce(&mut Policy) -> Option<T>,
    ) -> Result<Option<T>, &'static str> {
        self.store
            .update(|settings| {
                let mut policy = Policy::clone(&settings.antispam);
                let result = change(&mut policy);
                if result.is_none() || policy == *settings.antispam {
                    return (None, result);
                }
                let mut next = settings.clone();
                next.antispam = policy.into();
                (Some(next), result)
            })
            .await
    }

    async fn configure(&self, limit: Limit) -> serenity::Result<String> {
        let channel = self.command.channel_id;
        if let Err(text) = self.here().await? {
            return Ok(text);
        }
        if self.is_paused() {
            return Ok(PAUSED.into());
        }
        if !self.store.can_save() {
            return Ok(crate::settings::UNSAVED.into());
        }
        // Hasta que se guarda, ninguna orden puede volver a proteger con el límite anterior.
        let _change = self.antispam.changes.lock().await;
        let current = self.store.policy();
        if current.limit(channel) == limit {
            return Ok(format!(
                "Este canal ya usa ese límite: {}. No hice cambios.",
                shown(limit)
            ));
        }
        // Antes de tocar el canal: sin lugar para guardar, la protección sigue.
        if !Policy::clone(&current).set_limit(channel, limit) {
            return Ok(format!(
                "Ya hay {MAX_LIMITS} canales con un límite propio. Restablecé uno antes de agregar otro. No hice cambios."
            ));
        }
        let restarted = {
            let (mut state, _) = self.antispam.lock();
            state.reconfigure(channel, self.command.id.get())
        };
        let restarted = match restarted {
            Ok(restarted) => restarted,
            Err(refusal) => return Ok(refused(refusal)),
        };
        let saved = self
            .save(|policy| policy.set_limit(channel, limit).then_some(()))
            .await;
        let note = if restarted {
            "\nEl canal volvió a observación, con los recuentos en cero."
        } else {
            ""
        };
        Ok(match saved {
            Ok(Some(())) => format!(
                "Límite de este canal: {}.{note}\nPara ver sus efectos usá `/antispam simular` o dejalo en observación.",
                shown(limit)
            ),
            Ok(None) => format!("No pude guardar ese límite. Sigue el anterior.{note}"),
            Err(error) => format!("{error} Sigue el límite anterior.{note}"),
        })
    }

    async fn exclude(
        &self,
        add: bool,
        role: Option<RoleId>,
        channel: Option<ChannelId>,
    ) -> serenity::Result<String> {
        let scene = match self.here().await? {
            Ok((scene, _)) => scene,
            Err(text) => return Ok(text),
        };
        if let Some(role) = role {
            if role.get() == self.guild.get() {
                return Ok("Ese rol lo tienen todas las personas. Para dejar de medir, usá `/antispam desactivar`. No hice cambios.".into());
            }
            if !scene.guild.roles.contains_key(&role) {
                return Ok("Ese rol ya no existe. No hice cambios.".into());
            }
        }
        if let Some(id) = channel {
            let place = limited(read_channel(self.http, self.guild, id)).await?;
            let visible = matches!(&place, Place::Read(channel) if is_supported(channel)
                && permissions(&scene.guild, Some(channel), &scene.actor).view_channel());
            if !visible {
                return Ok(HIDDEN.into());
            }
        }
        if self.is_paused() {
            return Ok(PAUSED.into());
        }
        let _change = self.antispam.changes.lock().await;
        let before = self.store.policy();
        let saved = self
            .save(|policy| {
                if let Some(role) = role {
                    policy.roles.retain(|other| *other != role);
                    if add {
                        policy.roles.push(role);
                    }
                }
                if let Some(channel) = channel {
                    policy.channels.retain(|other| *other != channel);
                    if add {
                        policy.channels.push(channel);
                    }
                }
                let fits = policy.roles.len() <= MAX_ROLES && policy.channels.len() <= MAX_CHANNELS;
                fits.then_some(())
            })
            .await;
        match saved {
            Err(error) => return Ok(error.into()),
            Ok(None) => {
                return Ok(format!(
                    "No hay lugar para otra exclusión. El máximo es de {MAX_ROLES} roles y {MAX_CHANNELS} canales. No hice cambios."
                ));
            }
            Ok(Some(())) => {}
        }
        if *before == *self.store.policy() {
            return Ok(if add {
                "Eso ya estaba excluido. No hice cambios."
            } else {
                "Eso no estaba excluido. No hice cambios."
            }
            .into());
        }
        let order = self.command.id.get();
        let mut text = String::from("**Exclusiones actualizadas**");
        let (mut state, now) = self.antispam.lock();
        if let Some(role) = role {
            text.push_str(&if add {
                format!("\nNo borro mensajes de quien tenga <@&{role}>. Se siguen contando.")
            } else {
                // Lo ya medido incluye a personas que recién ahora quedan alcanzadas.
                state.reconfigure_all(order);
                format!("\n<@&{role}> deja de estar exento. Los canales protegidos volvieron a observación.")
            });
        }
        if let Some(channel) = channel {
            text.push_str(&if add {
                state.exclude(channel, order, now);
                format!("\nDejé de medir <#{channel}>.")
            } else {
                format!("\nYa podés volver a observar <#{channel}>.")
            });
        }
        Ok(text)
    }

    async fn rehearse(&self, limit: Limit) -> serenity::Result<String> {
        let (scene, channel) = match self.here().await? {
            Ok(here) => here,
            Err(text) => return Ok(text),
        };
        let reads = |member| {
            permissions(&scene.guild, Some(&channel), member)
                .contains(Permissions::VIEW_CHANNEL | Permissions::READ_MESSAGE_HISTORY)
        };
        if !reads(&scene.actor) || !reads(&scene.bot) {
            return Ok("Para simular, vos y el bot necesitan **Leer el historial de mensajes** en este canal.".into());
        }
        let found = purge::recent(self.http, self.command, |_| false).await?;
        let sent: Vec<_> = found
            .iter()
            .filter(|message| {
                message.webhook_id.is_none()
                    && !message.author.bot
                    && !message.author.system
                    && matches!(
                        message.kind,
                        MessageType::Regular | MessageType::InlineReply
                    )
            })
            .map(|message| {
                let sequence = message.id.get();
                let sent = sent_at(sequence);
                (message.author.id, Arrival { sequence, sent })
            })
            .collect();
        let (Some(newest), Some(oldest)) = (found.first(), found.last()) else {
            return Ok("No hay mensajes recientes para simular.".into());
        };
        let result = simulate(sent, limit);
        Ok(format!(
            "**Simulación en este canal**\nLímite · {}\nMensajes de personas · {}, entre <t:{}:f> y <t:{}:f>\nSe habrían pasado · {} mensajes de {} personas\nNo borré nada ni cambié el límite. Usé solo fechas y autores. Las cifras pueden incluir al equipo, a los roles excluidos y a personas que ya no están, y no cuentan los mensajes borrados.",
            shown(limit),
            result.messages,
            oldest.timestamp.unix_timestamp(),
            newest.timestamp.unix_timestamp(),
            result.excess,
            result.people,
        ))
    }

    async fn metrics(&self) -> serenity::Result<String> {
        let (scene, channels) = tokio::try_join!(
            Scene::new(self.http, self.guild, self.command),
            limited(self.http.get_channels(self.guild)),
        )?;
        let Some(scene) = scene else {
            return Ok(INCOMPLETE.into());
        };
        if !permissions(&scene.guild, None, &scene.actor).manage_guild() {
            return Ok("Para ver el resumen necesitás **Gestionar servidor**.".into());
        }
        let mut channels: Vec<_> = channels
            .into_iter()
            .filter(|channel| permissions(&scene.guild, Some(channel), &scene.actor).view_channel())
            .collect();
        channels.sort_by_key(|channel| (channel.position, channel.id));
        let policy = self.store.policy();
        let (state, now) = self.antispam.lock();
        let mut lines = Vec::new();
        for channel in &channels {
            let Some(report) = state.report(channel.id, now) else {
                continue;
            };
            let mode = match report.mode {
                Mode::Observing => "observa",
                Mode::Protecting { .. } => "protege",
            };
            let (limit, counts) = (policy.limit(channel.id), report.counts);
            lines.push(format!(
                "<#{}> · {mode} · {}/{} s · {} · {} · {} · {}",
                channel.id,
                limit.messages(),
                limit.seconds(),
                counts.messages,
                counts.excess,
                counts.deleted,
                counts.kept
            ));
        }
        drop(state);
        let skipped = channels.iter().filter(|channel| policy.skips(channel.id));
        let skipped = skipped.count();
        let mut text = String::from("**Antispam en los canales que podés ver**");
        if lines.is_empty() {
            text.push_str("\nNo hay canales vigilados. Empezá con `/antispam observar`.");
        } else {
            text.push_str("\nCanal · modo · límite · medidos · excesos · borrados · conservados\n");
            text.push_str(&lines.join("\n"));
        }
        text.push_str(&format!(
            "\nExcluidos · {} roles y {skipped} canales. Los recuentos se pierden al reiniciar.",
            policy.roles.len()
        ));
        Ok(text)
    }

    async fn reset(&self, all: bool) -> serenity::Result<String> {
        let channel = self.command.channel_id;
        if let Err(text) = self.here().await? {
            return Ok(text);
        }
        if self.is_paused() {
            return Ok(PAUSED.into());
        }
        let _change = self.antispam.changes.lock().await;
        let mut next = Policy::default();
        if !all {
            next = Policy::clone(&self.store.policy());
            next.set_limit(channel, Limit::default());
        }
        if next == *self.store.policy() {
            return Ok("Ya se usan los valores iniciales. No hice cambios.".into());
        }
        if !self.store.can_save() {
            return Ok(crate::settings::UNSAVED.into());
        }
        let order = self.command.id.get();
        {
            let (mut state, _) = self.antispam.lock();
            if all {
                state.reconfigure_all(order);
            } else if let Err(refusal) = state.reconfigure(channel, order) {
                return Ok(refused(refusal));
            }
        }
        let saved = self
            .save(|policy| {
                *policy = next;
                Some(())
            })
            .await;
        Ok(match saved {
            Err(error) => {
                format!(
                    "{error} Siguen los valores anteriores, y los canales afectados quedaron en observación."
                )
            }
            Ok(_) if all => format!(
                "Todos los canales usan el límite inicial: {}. Borré las exclusiones. Los canales vigilados volvieron a observación.",
                shown(Limit::default())
            ),
            Ok(_) => format!(
                "Este canal usa el límite inicial: {}. Si estaba vigilado, volvió a observación.",
                shown(Limit::default())
            ),
        })
    }
}
