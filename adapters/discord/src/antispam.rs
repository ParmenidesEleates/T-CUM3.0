// SPDX-License-Identifier: AGPL-3.0-only
//! Traducción del antispam. Solo borra el mensaje nuevo que excede el límite, y solo si puede
//! comprobar que corresponde. No lee textos, no sanciona a nadie y no registra identificadores.
use std::{
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use bot_application::{
    antispam::{
        ATTEMPT_WINDOW, Arrival, Guard, Limit, MAX_ATTEMPTS, MAX_CHANNELS, MAX_CHECKS, Mode,
        PROTECTION, Refusal, Report, Ticket, Verdict,
    },
    modules::Module,
};
use serenity::all::{
    Channel, ChannelId, ChannelType, CommandDataOptionValue, CommandInteraction, CommandOptionType,
    CreateCommandOption, GuildChannel, GuildId, Http, Message, MessageType, PartialGuild,
    Permissions, RoleId, UserId,
};
use tokio::{sync::Semaphore, time::timeout};

use crate::{args::Args, settings::Store};
use policy::Policy;

mod manage;
pub mod policy;
#[cfg(test)]
pub mod tests;

/// Comprobaciones simultáneas en toda la instancia. Las demás no esperan: el mensaje se conserva.
const MAX_CONCURRENT: usize = 4;
const CHECK_TIMEOUT: Duration = Duration::from_secs(5);
/// También limita cuánto puede demorar un borrado después de la última comprobación.
const DELETE_TIMEOUT: Duration = Duration::from_secs(2);

/// Quien tiene alguno de estos permisos, por sus roles o en el canal, no está alcanzado.
const STAFF: Permissions = Permissions::ADMINISTRATOR
    .union(Permissions::MANAGE_GUILD)
    .union(Permissions::MANAGE_ROLES)
    .union(Permissions::MANAGE_CHANNELS)
    .union(Permissions::MANAGE_MESSAGES)
    .union(Permissions::MANAGE_THREADS)
    .union(Permissions::MODERATE_MEMBERS)
    .union(Permissions::KICK_MEMBERS)
    .union(Permissions::BAN_MEMBERS);

const AUDIT: &str = "Antispam: ráfaga de mensajes en el canal";
const INVALID: &str = "Revisá los datos del comando.";
const PAUSED: &str = "La moderación quedó en pausa. No hice ningún cambio.";
const STALE: &str = "Ya atendí ese pedido u otro posterior. No hice ningún cambio. Consultá `/antispam estado` y, si hace falta, repetilo.";
const FULL: &str = "Ya no hay lugar para vigilar otro canal. Desactivá uno con `/antispam desactivar`. Si hace poco revisó permisos o borró mensajes, su lugar se libera en un minuto.";
const SKIPPED: &str = "Este canal está excluido del antispam. Para volver a medirlo, usá `/antispam excluir` con la acción **Quitar**.";
const NOT_OBSERVED: &str = "Antes de proteger, usá `/antispam observar` en este canal.";

pub fn options() -> Vec<CreateCommandOption> {
    let action = |name, help| CreateCommandOption::new(CommandOptionType::SubCommand, name, help);
    let mut options = vec![
        action("observar", "Medí ráfagas en este canal sin borrar nada."),
        action("estado", "Consultá el modo y los recuentos de este canal."),
        action(
            "proteger",
            "Borrá durante 15 minutos los mensajes que excedan el límite.",
        )
        .add_sub_option(
            CreateCommandOption::new(
                CommandOptionType::Boolean,
                "confirmar",
                "Confirmá que el bot puede borrar mensajes en este canal.",
            )
            .required(true),
        ),
        action(
            "desactivar",
            "Dejá de medir este canal y borrá sus recuentos.",
        ),
    ];
    options.extend(manage::options());
    options
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Observe,
    Report,
    Protect { confirmed: bool },
    Disable,
}

/// Acepta solo lo que ofrece el registro.
fn parse(command: &CommandInteraction) -> Option<Action> {
    let [action] = command.data.options.as_slice() else {
        return None;
    };
    let CommandDataOptionValue::SubCommand(arguments) = &action.value else {
        return None;
    };
    match (action.name.as_str(), arguments.as_slice()) {
        ("observar", []) => Some(Action::Observe),
        ("estado", []) => Some(Action::Report),
        ("desactivar", []) => Some(Action::Disable),
        ("proteger", [option]) if option.name == "confirmar" => match option.value {
            CommandDataOptionValue::Boolean(confirmed) => Some(Action::Protect { confirmed }),
            _ => None,
        },
        _ => None,
    }
}

type Clock = Box<dyn Fn() -> Duration + Send + Sync>;

/// Una instancia por comunidad. Se comparte entre reconexiones y termina vacía al reiniciar.
/// Los límites y las exclusiones se guardan aparte, con los ajustes.
pub struct AntiSpam {
    guard: Mutex<Guard<ChannelId, UserId>>,
    /// Impide proteger un canal mientras se guarda un cambio de sus límites.
    changes: tokio::sync::Mutex<()>,
    /// Tiempo monotónico desde el inicio.
    clock: Clock,
    checks: Semaphore,
    /// Plazos de red. Solo las pruebas los cambian.
    check_timeout: Duration,
    delete_timeout: Duration,
}

impl Default for AntiSpam {
    fn default() -> Self {
        let start = Instant::now();
        Self::with_clock(Box::new(move || start.elapsed()))
    }
}

/// Los números de Discord incluyen los milisegundos de su creación.
fn sent_at(id: u64) -> Duration {
    Duration::from_millis(id >> 22)
}

/// Mensaje común de una persona de esta comunidad.
fn is_eligible(message: &Message, guild: GuildId) -> bool {
    message.guild_id == Some(guild)
        && message.webhook_id.is_none()
        && !message.author.bot
        && !message.author.system
        && matches!(
            message.kind,
            MessageType::Regular | MessageType::InlineReply
        )
}

/// Estado actual del servidor y del canal. `None` si no es un canal de texto de esta comunidad.
async fn place(
    http: &Http,
    guild: GuildId,
    channel: ChannelId,
) -> serenity::Result<Option<(PartialGuild, GuildChannel)>> {
    let Channel::Guild(channel) = http.get_channel(channel).await? else {
        return Ok(None);
    };
    // Los permisos de un hilo dependen de otro canal. No se calculan con datos incompletos.
    if channel.guild_id != guild || !matches!(channel.kind, ChannelType::Text | ChannelType::News) {
        return Ok(None);
    }
    Ok(Some((http.get_guild(guild).await?, channel)))
}

/// Permisos por roles y permisos en el canal. `None` si falta un dato para calcularlos.
async fn permissions(
    http: &Http,
    (guild, channel): (&PartialGuild, &GuildChannel),
    user: UserId,
) -> serenity::Result<Option<(Permissions, Permissions, Vec<RoleId>)>> {
    let member = http.get_member(guild.id, user).await?;
    let everyone = serenity::all::RoleId::new(guild.id.get());
    let known = member.user.id == user
        && guild.roles.contains_key(&everyone)
        && member
            .roles
            .iter()
            .all(|role| guild.roles.contains_key(role));
    Ok(known.then(|| {
        (
            guild.member_permissions(&member),
            guild.user_permissions_in(channel, &member),
            member.roles,
        )
    }))
}

/// Permisos del bot en un canal que se puede vigilar. El segundo `None` indica una duda.
async fn bot_permissions(
    http: &Http,
    guild: GuildId,
    channel: ChannelId,
    bot: UserId,
) -> serenity::Result<Option<Option<Permissions>>> {
    let Some((guild, channel)) = place(http, guild, channel).await? else {
        return Ok(None);
    };
    let own = permissions(http, (&guild, &channel), bot).await?;
    Ok(Some(own.map(|(_, in_channel, _)| in_channel)))
}

/// Comprueba con datos actuales que el bot pueda borrar y que la persona no esté exenta.
async fn is_removable(
    http: &Http,
    guild: GuildId,
    channel: ChannelId,
    author: UserId,
    policy: &Policy,
) -> serenity::Result<bool> {
    let Some(bot) = http.application_id().map(|id| UserId::new(id.get())) else {
        return Ok(false);
    };
    let Some((guild, channel)) = place(http, guild, channel).await? else {
        return Ok(false);
    };
    if author == guild.owner_id || author == bot {
        return Ok(false);
    }
    let Some((by_role, in_channel, roles)) = permissions(http, (&guild, &channel), author).await?
    else {
        return Ok(false);
    };
    if (by_role | in_channel).intersects(STAFF) || policy.exempts(&roles) {
        return Ok(false);
    }
    let own = permissions(http, (&guild, &channel), bot).await?;
    Ok(own.is_some_and(|(_, own, _)| {
        own.contains(Permissions::VIEW_CHANNEL | Permissions::MANAGE_MESSAGES)
    }))
}

fn shown(limit: Limit) -> String {
    format!(
        "más de {} mensajes de una persona en {} s",
        limit.messages(),
        limit.seconds()
    )
}

fn describe(report: Option<Report>, limit: Limit) -> String {
    let limit = shown(limit);
    let Some(Report { mode, counts }) = report else {
        return format!(
            "**Antispam en este canal**\nModo · inactivo\nPara medir ráfagas de {limit}, usá `/antispam observar`."
        );
    };
    let mode = match mode {
        Mode::Observing => "observación, sin borrar".to_owned(),
        Mode::Protecting { remaining } => {
            let minutes = remaining.as_secs().div_ceil(60).max(1);
            format!("protección, vuelve a observación en {minutes} min")
        }
    };
    let mut text = format!(
        "**Antispam en este canal**\nModo · {mode}\nLímite · {limit}\nMensajes medidos · {}\nExcesos · {}\nBorrados · {}\nConservados o sin confirmar durante la protección · {}",
        counts.messages, counts.excess, counts.deleted, counts.kept
    );
    if counts.unmeasured > 0 {
        text.push_str(&format!(
            "\nSin medir por exceso de personas · {}",
            counts.unmeasured
        ));
    }
    text.push_str("\nLos excesos pueden incluir a la moderación, pero no borro sus mensajes. Los recuentos se pierden al reiniciar.");
    text
}

fn refused(refusal: Refusal) -> String {
    match refusal {
        Refusal::Full => format!("{FULL} El máximo es {MAX_CHANNELS}."),
        Refusal::NotObserved => NOT_OBSERVED.into(),
        Refusal::Stale => STALE.into(),
    }
}

impl AntiSpam {
    fn with_clock(clock: Clock) -> Self {
        Self {
            guard: Mutex::default(),
            changes: tokio::sync::Mutex::default(),
            clock,
            checks: Semaphore::new(MAX_CONCURRENT),
            check_timeout: CHECK_TIMEOUT,
            delete_timeout: DELETE_TIMEOUT,
        }
    }

    /// El reloj se lee con el estado retenido, para que `now` nunca retroceda.
    /// No conservar el resultado durante un pedido de red.
    fn lock(&self) -> (MutexGuard<'_, Guard<ChannelId, UserId>>, Duration) {
        let guard = self.guard.lock().unwrap_or_else(PoisonError::into_inner);
        let now = (self.clock)();
        (guard, now)
    }

    pub async fn run(
        &self,
        http: &Http,
        command: &CommandInteraction,
        guild: GuildId,
        store: &Store,
    ) -> serenity::Result<String> {
        let channel = command.channel_id;
        if let Some((action, args)) = Args::of(command)
            && manage::ACTIONS.contains(&action)
        {
            let desk = manage::Desk {
                antispam: self,
                http,
                command,
                guild,
                store,
            };
            // Fuera de la pila. Consultan varios canales o cientos de mensajes.
            return Box::pin(desk.run(action, args)).await;
        }
        let protect = match parse(command) {
            None => return Ok(INVALID.into()),
            Some(Action::Report) => {
                let policy = store.policy();
                if policy.skips(channel) {
                    return Ok(SKIPPED.into());
                }
                let (state, now) = self.lock();
                return Ok(describe(state.report(channel, now), policy.limit(channel)));
            }
            Some(Action::Disable) => {
                let (mut state, now) = self.lock();
                return Ok(match state.disable(channel, command.id.get(), now) {
                    Ok(true) => "Antispam desactivado en este canal. Borré sus recuentos.".into(),
                    Ok(false) => "El antispam ya estaba inactivo en este canal.".into(),
                    Err(refusal) => refused(refusal),
                });
            }
            Some(Action::Protect { confirmed: false }) => {
                return Ok(
                    "No hice ningún cambio. Para proteger, elegí **True** en `confirmar`.".into(),
                );
            }
            Some(Action::Protect { confirmed: true }) => true,
            Some(Action::Observe) => false,
        };
        if protect && !self.lock().0.watches(channel) {
            return Ok(NOT_OBSERVED.into());
        }
        let bot = UserId::new(command.application_id.get());
        let consulted = bot_permissions(http, guild, channel, bot);
        let consulted = timeout(self.check_timeout, consulted)
            .await
            .map_err(|_| serenity::Error::Other("Se agotó el plazo de las consultas."))??;
        let Some(own) = consulted else {
            return Ok("El antispam solo funciona en canales de texto o de anuncios. Los hilos no están incluidos.".into());
        };
        let has = |needed| own.is_some_and(|own| own.contains(needed));
        if !has(Permissions::VIEW_CHANNEL) {
            return Ok("Necesito el permiso **Ver canal** acá. No hice ningún cambio.".into());
        }
        if protect && !has(Permissions::MANAGE_MESSAGES) {
            return Ok("Para proteger necesito el permiso **Gestionar mensajes** en este canal. No hice ningún cambio.".into());
        }
        // La administración pudo pausar la moderación durante las consultas.
        if !store.status().modules.enabled(Module::Moderation) {
            return Ok(PAUSED.into());
        }
        let _change = self.changes.lock().await;
        let policy = store.policy();
        if policy.skips(channel) {
            return Ok(SKIPPED.into());
        }
        let limit = policy.limit(channel);
        let (allowed, seconds) = (limit.messages(), limit.seconds());
        let (mut state, now) = self.lock();
        let order = command.id.get();
        let result = if protect {
            state.protect(channel, order, now)
        } else {
            state.observe(channel, order, now)
        };
        Ok(match result {
            Err(refusal) => refused(refusal),
            Ok(()) if protect => format!(
                "Protección activada en este canal por {} minutos. Voy a intentar borrar solo cada mensaje nuevo que supere los {allowed} de una misma persona en {seconds} s, con un máximo de {MAX_CHECKS} consultas de permisos y {MAX_ATTEMPTS} intentos de borrado cada {} s.\nNo alcanza a bots, webhooks, hilos, roles excluidos ni a la moderación. No silencio, expulso ni baneo. Ante una duda, conservo el mensaje.",
                PROTECTION.as_secs() / 60,
                ATTEMPT_WINDOW.as_secs(),
            ),
            Ok(()) => format!(
                "Observación activada en este canal. Mido si una persona envía más de {allowed} mensajes en {seconds} s, sin leer textos ni borrar nada.\nPara consultar los recuentos, usá `/antispam estado`."
            ),
        })
    }

    /// Mide un mensaje y, si excede el límite de un canal protegido, intenta borrarlo.
    /// No informa errores en el registro: una ráfaga lo llenaría.
    pub async fn receive(&self, http: &Http, message: &Message, guild: GuildId, store: &Store) {
        let policy = store.policy();
        // Un cambio de límites o exclusiones durante las consultas deja en duda el resultado.
        let active = || {
            store.status().modules.enabled(Module::Moderation)
                && Arc::ptr_eq(&policy, &store.policy())
        };
        if !is_eligible(message, guild) || policy.skips(message.channel_id) || !active() {
            return;
        }
        let sequence = message.id.get();
        let arrival = Arrival {
            sequence,
            sent: sent_at(sequence),
        };
        let verdict = {
            let (mut state, now) = self.lock();
            let limit = policy.limit(message.channel_id);
            state.receive(message.channel_id, message.author.id, arrival, limit, now)
        };
        if let Verdict::Remove(ticket) = verdict {
            // Los roles que trae el mensaje alcanzan para conservarlo sin gastar una consulta.
            let exempt = message
                .member
                .as_ref()
                .is_some_and(|member| policy.exempts(&member.roles));
            let deleted = !exempt
                && self
                    .remove(http, message, (guild, &policy), &ticket, active)
                    .await;
            self.lock().0.settle(ticket, deleted);
        }
    }

    /// Indica si Discord confirmó el borrado.
    async fn remove(
        &self,
        http: &Http,
        message: &Message,
        (guild, policy): (GuildId, &Policy),
        ticket: &Ticket<ChannelId>,
        active: impl Fn() -> bool,
    ) -> bool {
        let Ok(_slot) = self.checks.try_acquire() else {
            return false;
        };
        let reserved = {
            let (mut state, now) = self.lock();
            state.reserve_check(ticket, now)
        };
        if !reserved {
            return false;
        }
        let check = is_removable(http, guild, ticket.channel, message.author.id, policy);
        if !matches!(timeout(self.check_timeout, check).await, Ok(Ok(true))) {
            return false;
        }
        // Durante las consultas pudo llegar una pausa, vencer la protección o agotarse el cupo.
        let reserved = active() && {
            let (mut state, now) = self.lock();
            state.reserve_deletion(ticket, now)
        };
        if !reserved {
            return false;
        }
        let deletion = http.delete_message(ticket.channel, message.id, Some(AUDIT));
        matches!(timeout(self.delete_timeout, deletion).await, Ok(Ok(())))
    }

    /// Olvida a quien se fue de la comunidad.
    pub fn depart(&self, user: UserId) {
        self.lock().0.forget(user);
    }

    /// Retira los identificadores vencidos. Llamar cada minuto.
    pub fn cleanup(&self) {
        let (mut state, now) = self.lock();
        state.clean(now);
    }
}
