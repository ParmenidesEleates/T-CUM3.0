// SPDX-License-Identifier: AGPL-3.0-only
//! Reúne hechos para explicar por qué falla una función. Solo hace consultas de lectura.
use std::time::Duration;

use bot_application::{
    Access, Denial, Operation,
    access::Granted,
    diagnostics::{Check, Fact, Facts, Outcome, evaluate, outranks},
    modules::{Module, Modules},
};
use serde_json::Value;
use serenity::all::{
    ChannelId, ChannelType, CommandInteraction, GuildChannel, GuildId, Http, HttpError, Member,
    PartialChannel, PartialGuild, Permissions, Role, RoleId, StatusCode, Timestamp, UserId,
};
use serenity::http::{LightMethod, Request, Route};
use tokio::time::{Instant, timeout_at};

use crate::{
    report, roles,
    settings::{Settings, Store},
    translate,
};

#[cfg(test)]
mod tests;

/// Lo que ofrece esta instalación.
pub struct Instance<'a> {
    pub store: &'a Store,
    /// Discord avisa quién entra y sale.
    pub sees_members: bool,
    /// Existe el almacén cifrado para las fechas.
    pub birthdays: bool,
    /// Existe el almacén de los casos de soporte.
    pub cases: bool,
    pub history: bool,
    /// Accesos concedidos. `None` sin su almacén.
    pub grants: Option<usize>,
}

/// Funciones que se pueden revisar.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Feature {
    RolePanel,
    AutoRole,
    Welcome,
    Farewell,
    Birthdays,
    Reminder,
    Poll,
    Raffle,
    Purge,
    AntiSpam,
    Timeout,
    Kick,
    Ban,
}

impl Feature {
    pub const ALL: [Self; 13] = [
        Self::RolePanel,
        Self::AutoRole,
        Self::Welcome,
        Self::Farewell,
        Self::Birthdays,
        Self::Reminder,
        Self::Poll,
        Self::Raffle,
        Self::Purge,
        Self::AntiSpam,
        Self::Timeout,
        Self::Kick,
        Self::Ban,
    ];

    /// Comando que la ofrece, sin la barra. También identifica la opción registrada.
    pub const fn command(self) -> &'static str {
        match self {
            Self::RolePanel => "panel-roles",
            Self::AutoRole => "rol-automatico",
            Self::Welcome => "bienvenida",
            Self::Farewell => "despedida",
            Self::Birthdays => "cumple-avisos",
            Self::Reminder => "recordatorio",
            Self::Poll => "encuesta",
            Self::Raffle => "sorteo",
            Self::Purge => "limpiar",
            Self::AntiSpam => "antispam",
            Self::Timeout => "silenciar",
            Self::Kick => "expulsar",
            Self::Ban => "banear",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Finding {
    pub feature: Feature,
    pub outcome: Outcome,
    /// Permisos que le faltan al bot. Vacío si no faltan o no se pudo saber.
    pub missing: Permissions,
    /// Canal revisado. `None` si no hay o si quien consulta no lo ve.
    pub channel: Option<ChannelId>,
    /// Rol revisado, si hay uno.
    pub role: Option<RoleId>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ChannelFinding {
    pub channel: ChannelId,
    /// El bot ve el canal.
    pub visible: Fact,
    /// Permisos efectivos del bot. `None` si no se pudieron consultar.
    pub granted: Option<Permissions>,
}

/// Permisos del bot en todo el servidor, sin las excepciones de cada canal.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BotFinding {
    pub granted: Permissions,
    /// Cada permiso que falta, con las funciones que lo usan.
    pub lacking: Vec<(Permissions, Vec<Feature>)>,
    /// Roles que están por debajo del bot.
    pub below: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ServerFinding {
    /// `None` si no se pudieron consultar.
    pub bot: Option<BotFinding>,
    /// Sin contar @everyone.
    pub roles: usize,
}

/// Motivos para no informar nada. No distinguen un recurso ajeno de uno inexistente.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Rejection {
    Channel,
    Role,
    /// Quien consulta perdió el acceso durante la revisión.
    Access,
    /// No se pudo confirmar el acceso de quien consulta.
    Unconfirmed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ModuleState {
    Ready,
    Paused,
    /// Falta algo en la instalación.
    MissingDependency,
    /// La administración todavía no lo configuró.
    Unconfigured,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ModuleFinding {
    pub module: Module,
    pub state: ModuleState,
}

/// Plazos de las consultas. Quien consulta tiene el suyo, para que un canal lento no impida
/// confirmar su acceso.
#[derive(Clone, Copy)]
struct Limits {
    facts: Duration,
    actor: Duration,
}

const LIMITS: Limits = Limits {
    facts: Duration::from_secs(6),
    actor: Duration::from_secs(4),
};

/// Código de Discord. Un 404 con otro código no dice nada sobre el canal.
const UNKNOWN_CHANNEL: isize = 10003;

/// Lo que una función usa al actuar.
struct Needs {
    /// Permisos en el canal. Vacío si la función no usa uno.
    channel: Permissions,
    /// Permisos que valen para todo el servidor.
    guild: Permissions,
}

fn needs(feature: Feature) -> Needs {
    let write = Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES;
    let none = Permissions::empty();
    let (channel, guild) = match feature {
        Feature::RolePanel => (write, Permissions::MANAGE_ROLES),
        Feature::AutoRole => (none, Permissions::MANAGE_ROLES),
        Feature::Welcome
        | Feature::Farewell
        | Feature::Birthdays
        | Feature::Reminder
        | Feature::Raffle => (write, none),
        Feature::Poll => (write | Permissions::SEND_POLLS, none),
        Feature::Purge => (
            Permissions::VIEW_CHANNEL
                | Permissions::READ_MESSAGE_HISTORY
                | Permissions::MANAGE_MESSAGES,
            none,
        ),
        Feature::AntiSpam => (
            Permissions::VIEW_CHANNEL | Permissions::MANAGE_MESSAGES,
            none,
        ),
        Feature::Timeout => (none, Permissions::MODERATE_MEMBERS),
        Feature::Kick => (none, Permissions::KICK_MEMBERS),
        Feature::Ban => (none, Permissions::BAN_MEMBERS),
    };
    Needs { channel, guild }
}

impl Feature {
    /// Canal guardado. `None` si la función no guarda uno.
    fn saved_channel(self, settings: &Settings) -> Option<Option<ChannelId>> {
        let notice = match self {
            Self::Welcome => &settings.welcome,
            Self::Farewell => &settings.farewell,
            Self::Birthdays => {
                let greeting = settings.birthdays.as_ref();
                return Some(greeting.map(|greeting| greeting.channel));
            }
            _ => return None,
        };
        Some(notice.as_ref().map(|notice| notice.channel))
    }

    /// Lo que la instalación tiene que ofrecer. `None` si no necesita nada especial.
    fn dependency(self, instance: &Instance<'_>) -> Option<bool> {
        let saves = instance.store.can_save();
        match self {
            Self::AutoRole | Self::Welcome | Self::Farewell => Some(saves && instance.sees_members),
            Self::Birthdays => Some(saves && instance.birthdays),
            Self::Reminder => Some(saves),
            _ => None,
        }
    }

    /// Solo admite canales de texto o de anuncios.
    fn rejects_other_channels(self) -> bool {
        matches!(
            self,
            Self::Welcome | Self::Farewell | Self::Birthdays | Self::AntiSpam
        )
    }
}

fn is_thread(kind: ChannelType) -> bool {
    use ChannelType::{NewsThread, PrivateThread, PublicThread};
    matches!(kind, NewsThread | PrivateThread | PublicThread)
}

/// Canal que se revisa.
struct Target {
    id: ChannelId,
    /// De dónde salen los permisos: el propio canal o, en un hilo, su canal superior.
    source: Option<ChannelId>,
    /// `None` si no es un hilo.
    thread: Option<ChannelType>,
}

impl Target {
    fn plain(id: ChannelId) -> Self {
        Self {
            id,
            source: Some(id),
            thread: None,
        }
    }

    fn resolved(channel: &PartialChannel) -> Self {
        if !is_thread(channel.kind) {
            return Self::plain(channel.id);
        }
        Self {
            id: channel.id,
            source: channel.parent_id,
            thread: Some(channel.kind),
        }
    }

    /// Canal donde se escribió el comando.
    fn current(command: &CommandInteraction) -> Self {
        match &command.channel {
            Some(channel) if channel.id == command.channel_id => Self::resolved(channel),
            _ => Self::plain(command.channel_id),
        }
    }

    /// Canal pedido, si quien consulta lo ve. No consulta a Discord.
    fn requested(command: &CommandInteraction, id: ChannelId) -> Result<Self, Rejection> {
        let channel = command.data.resolved.channels.get(&id);
        channel
            .filter(|channel| {
                let seen = Permissions::VIEW_CHANNEL | Permissions::ADMINISTRATOR;
                channel.permissions.is_some_and(|own| own.intersects(seen))
            })
            .map(Self::resolved)
            .ok_or(Rejection::Channel)
    }

    /// En los hilos se escribe con otro permiso.
    fn translate(&self, mut needed: Permissions) -> Permissions {
        if self.thread.is_some() && needed.contains(Permissions::SEND_MESSAGES) {
            needed.remove(Permissions::SEND_MESSAGES);
            needed.insert(Permissions::SEND_MESSAGES_IN_THREADS);
        }
        needed
    }
}

/// Lo que se supo del canal.
pub enum Place {
    Read(Box<GuildChannel>),
    /// Discord no deja que el bot lo lea.
    Hidden,
    /// No existe o es de otra comunidad.
    Gone,
    Unknown,
}

/// Datos recién consultados. Solo existe si quien consulta conserva el acceso.
struct Survey {
    guild: PartialGuild,
    /// `None` si falta un dato para calcular sus permisos.
    bot: Option<Member>,
    actor: Member,
    place: Place,
}

/// Un plazo vencido equivale a cualquier otra consulta fallida.
async fn consult<T>(
    deadline: Instant,
    action: &str,
    query: impl Future<Output = serenity::Result<T>>,
) -> Option<T> {
    let expired = Err(serenity::Error::Other("Se agotó el plazo."));
    timeout_at(deadline, query)
        .await
        .unwrap_or(expired)
        .map_err(|error| report(action, error))
        .ok()
}

/// Un rol que el servidor no informó podría cambiar el resultado.
pub fn is_complete(guild: &PartialGuild, member: &Member, user: UserId) -> bool {
    let everyone = RoleId::new(guild.id.get());
    let known = |role| guild.roles.contains_key(role);
    member.user.id == user && known(&everyone) && member.roles.iter().all(known)
}

pub async fn read_channel(http: &Http, guild: GuildId, id: ChannelId) -> serenity::Result<Place> {
    let route = Route::Channel { channel_id: id };
    let answer = http.fire::<Value>(Request::new(route, LightMethod::Get));
    let data = match answer.await {
        Err(serenity::Error::Http(HttpError::UnsuccessfulRequest(response)))
            if response.status_code == StatusCode::FORBIDDEN =>
        {
            return Ok(Place::Hidden);
        }
        Err(serenity::Error::Http(HttpError::UnsuccessfulRequest(response)))
            if response.status_code == StatusCode::NOT_FOUND
                && response.error.code == UNKNOWN_CHANNEL =>
        {
            return Ok(Place::Gone);
        }
        answer => answer?,
    };
    // Serenity completa estos datos si faltan, y el resultado sería falso.
    let complete = ["guild_id", "permission_overwrites"]
        .iter()
        .all(|field| data.get(field).is_some_and(|value| !value.is_null()));
    if !complete {
        return Ok(Place::Unknown);
    }
    let channel: GuildChannel = serde_json::from_value(data)?;
    Ok(if channel.id != id || is_thread(channel.kind) {
        Place::Unknown
    } else if channel.guild_id != guild {
        Place::Gone
    } else {
        Place::Read(Box::new(channel))
    })
}

/// Hace como máximo cuatro consultas. Quien consulta va al final, para usar sus roles actuales.
async fn survey(
    http: &Http,
    command: &CommandInteraction,
    id: GuildId,
    target: Option<&Target>,
    limits: Limits,
) -> Result<Survey, Rejection> {
    let deadline = Instant::now() + limits.facts;
    // Sin el servidor no se pueden calcular los permisos de nadie.
    let guild = consult(deadline, "consultar el servidor", http.get_guild(id))
        .await
        .filter(|guild| guild.id == id)
        .ok_or(Rejection::Unconfirmed)?;
    let bot = UserId::new(command.application_id.get());
    let own = consult(deadline, "consultar al bot", http.get_member(id, bot))
        .await
        .filter(|member| is_complete(&guild, member, bot));
    let place = match target.and_then(|target| target.source) {
        Some(source) => {
            let query = read_channel(http, id, source);
            let place = consult(deadline, "consultar el canal", query).await;
            place.unwrap_or(Place::Unknown)
        }
        None => Place::Unknown,
    };
    let user = command.user.id;
    let deadline = Instant::now() + limits.actor;
    let actor = consult(deadline, "confirmar el acceso", http.get_member(id, user))
        .await
        .filter(|member| is_complete(&guild, member, user))
        .ok_or(Rejection::Unconfirmed)?;
    // Esta operación no depende de ningún módulo.
    let access = Access {
        capabilities: translate::capabilities(permissions(&guild, None, &actor)),
        granted: Granted::NONE,
        modules: Modules::ALL_ENABLED,
    };
    if access.check(Operation::Diagnose).is_err() {
        return Err(Rejection::Access);
    }
    Ok(Survey {
        guild,
        bot: own,
        actor,
        place,
    })
}

/// Permisos en el canal o, sin él, en todo el servidor. No descuenta la falta de acceso al canal.
pub fn permissions(
    guild: &PartialGuild,
    channel: Option<&GuildChannel>,
    member: &Member,
) -> Permissions {
    let granted = match channel {
        Some(channel) => guild.user_permissions_in(channel, member),
        None => guild.member_permissions(member),
    };
    let silenced = member
        .communication_disabled_until
        .is_some_and(|until| until > Timestamp::now());
    // Un silencio no alcanza a la administración ni a quien es dueño.
    if silenced && !granted.administrator() {
        granted & (Permissions::VIEW_CHANNEL | Permissions::READ_MESSAGE_HISTORY)
    } else {
        granted
    }
}

impl Survey {
    fn channel(&self) -> Option<&GuildChannel> {
        match &self.place {
            Place::Read(channel) => Some(channel),
            _ => None,
        }
    }

    /// Lo que quien consulta puede hacer en el canal. `None` si no se pudo leer.
    fn actor_in_channel(&self) -> Option<Permissions> {
        let own = permissions(&self.guild, Some(self.channel()?), &self.actor);
        Some(if own.contains(Permissions::VIEW_CHANNEL) {
            own
        } else {
            Permissions::empty()
        })
    }

    /// Permisos otorgados al bot en el canal, aunque no lo vea. `None` si falta un dato.
    fn bot_in_channel(&self, target: &Target) -> Option<Permissions> {
        let own = permissions(&self.guild, Some(self.channel()?), self.bot.as_ref()?);
        // Un hilo privado también exige participar, y eso no se consulta.
        let certain = target.thread != Some(ChannelType::PrivateThread)
            || own.contains(Permissions::MANAGE_THREADS);
        certain.then_some(own)
    }

    fn bot_sees(&self, granted: Option<Permissions>) -> Fact {
        match self.place {
            Place::Hidden => Fact::No,
            _ => granted.map_or(Fact::Unknown, |own| {
                own.contains(Permissions::VIEW_CHANNEL).into()
            }),
        }
    }

    /// Lo que quien consulta puede hacer donde pidió revisar. Si no se pudo leer el canal, valen
    /// los permisos que Discord calculó para el pedido, porque una consulta fallida no los quita.
    fn actor_at(&self, command: &CommandInteraction, target: &Target) -> Permissions {
        let sent = || {
            if target.id == command.channel_id {
                return command.member.as_ref()?.permissions;
            }
            command.data.resolved.channels.get(&target.id)?.permissions
        };
        self.actor_in_channel()
            .or_else(sent)
            .unwrap_or_else(|| permissions(&self.guild, None, &self.actor))
    }

    fn is_owner(&self) -> bool {
        self.actor.user.id == self.guild.owner_id
    }

    /// La misma comparación que `roles::offerable`: solo alcanza un rol estrictamente superior.
    fn is_above(&self, member: Option<&Member>, role: &Role) -> Fact {
        outranks(member.map(|member| {
            let own = member.roles.iter();
            let highest = own.filter_map(|id| self.guild.roles.get(id)).max();
            highest.cmp(&Some(role))
        }))
    }

    fn role_checks(&self, role: &Role) -> Vec<(Check, Fact)> {
        let allowed = roles::shareable(&self.guild, role.id).is_ok();
        let mut checks = vec![
            (Check::RoleAllowed, allowed.into()),
            (Check::BotRank, self.is_above(self.bot.as_ref(), role)),
        ];
        if !self.is_owner() {
            checks.push((Check::ActorRank, self.is_above(Some(&self.actor), role)));
        }
        checks
    }

    /// Todavía no se sabe sobre quién o sobre qué rol se va a actuar.
    fn unknown_rank(&self) -> Vec<(Check, Fact)> {
        let mut checks = vec![(Check::BotRank, Fact::Unknown)];
        if !self.is_owner() {
            checks.push((Check::ActorRank, Fact::Unknown));
        }
        checks
    }
}

/// Revisa una función. Sin canal usa el configurado o, si la función no guarda uno, el actual.
pub async fn feature(
    http: &Http,
    command: &CommandInteraction,
    guild: GuildId,
    instance: &Instance<'_>,
    feature: Feature,
    channel: Option<ChannelId>,
    role: Option<RoleId>,
) -> Result<Finding, Rejection> {
    let requested = channel
        .map(|id| Target::requested(command, id))
        .transpose()?;
    if role.is_some_and(|id| !command.data.resolved.roles.contains_key(&id)) {
        return Err(Rejection::Role);
    }
    let operation = translate::operation(feature.command()).ok_or(Rejection::Unconfirmed)?;
    let settings = instance.store.get().await;
    let needs = needs(feature);
    let saved = feature.saved_channel(&settings);
    // El canal guardado puede dejar de existir. Los demás los eligió quien consulta.
    let from_settings = requested.is_none() && saved.is_some();
    let target = if needs.channel.is_empty() {
        None
    } else {
        requested.or_else(|| match saved {
            Some(saved) => saved.map(Target::plain),
            None => Some(Target::current(command)),
        })
    };

    let survey = survey(http, command, guild, target.as_ref(), LIMITS).await?;
    let gone = matches!(survey.place, Place::Gone);
    let actor_here = survey.actor_in_channel();
    let invisible = actor_here.is_some_and(|own| !own.contains(Permissions::VIEW_CHANNEL));
    if target.is_some() && !from_settings && (gone || invisible) {
        return Err(Rejection::Channel);
    }

    let modules = instance.store.status().modules;
    let everywhere = permissions(&survey.guild, None, &survey.actor);
    // Un comando que actúa donde se escribe se autoriza con los permisos de ese canal.
    let used = match &target {
        Some(target) if saved.is_none() => survey.actor_at(command, target),
        _ => everywhere,
    };
    let access = Access {
        capabilities: translate::capabilities(used),
        granted: Granted::NONE,
        modules,
    };
    let actor = access.check(operation) != Err(Denial::Forbidden);

    let mut checks = Vec::new();
    let mut missing = Permissions::empty();
    if let Some(module) = operation.module() {
        checks.push((Check::Active, modules.enabled(module).into()));
    }
    if let Some(ready) = feature.dependency(instance) {
        checks.push((Check::Dependency, ready.into()));
    }
    if let Some(saved) = saved {
        let exists = saved.is_some() && !(from_settings && gone);
        checks.push((Check::Configured, exists.into()));
    }

    let target = target.filter(|_| !gone);
    if let Some(target) = &target {
        let granted = survey.bot_in_channel(target);
        let kind = survey.channel().map(|channel| channel.kind);
        let plain = target.thread.is_none()
            && kind.is_none_or(|kind| matches!(kind, ChannelType::Text | ChannelType::News));
        if feature.rejects_other_channels() && !plain {
            // Ningún permiso haría que funcione en ese lugar.
            checks.push((Check::ChannelKind, Fact::No));
        } else {
            let lacking = granted.map(|own| target.translate(needs.channel) - own);
            missing |= lacking.unwrap_or(Permissions::empty());
            checks.push((Check::ChannelVisible, survey.bot_sees(granted)));
            let enough = lacking.map_or(Fact::Unknown, |lacking| lacking.is_empty().into());
            checks.push((Check::BotPermission, enough));
        }
    }
    if !needs.guild.is_empty() {
        let bot = survey.bot.as_ref();
        let lacking = bot.map(|bot| needs.guild - permissions(&survey.guild, None, bot));
        missing |= lacking.unwrap_or(Permissions::empty());
        let enough = lacking.map_or(Fact::Unknown, |lacking| lacking.is_empty().into());
        checks.push((Check::BotPermission, enough));
    }

    let mut reviewed = None;
    let existing = |id: RoleId| survey.guild.roles.get(&id);
    match feature {
        Feature::RolePanel | Feature::AutoRole => {
            // El rol pedido estaba en el comando, pero pudo borrarse durante la revisión.
            let chosen = role.map(|id| existing(id).ok_or(Rejection::Role));
            let chosen = chosen.transpose()?;
            let configured = settings.auto_role.and_then(existing);
            if feature == Feature::AutoRole {
                checks.push((Check::Configured, configured.is_some().into()));
                reviewed = chosen.or(configured);
            } else {
                reviewed = chosen;
            }
            match reviewed {
                Some(role) => checks.extend(survey.role_checks(role)),
                None if feature == Feature::RolePanel => {
                    checks.push((Check::RoleAllowed, Fact::Unknown));
                    checks.extend(survey.unknown_rank());
                }
                None => {}
            }
        }
        Feature::Timeout | Feature::Kick | Feature::Ban => checks.extend(survey.unknown_rank()),
        _ => {}
    }

    let outcome = evaluate(Facts {
        actor: actor.into(),
        checks,
    });
    // Sin permiso para la función, no se informa nada más.
    let informed = matches!(outcome, Outcome::Checked { .. });
    // Un canal guardado que no se pudo leer solo se nombra ante quien ve todos.
    let sees = match actor_here {
        Some(_) => !invisible,
        None => !from_settings || everywhere.administrator(),
    };
    Ok(Finding {
        feature,
        outcome,
        missing: if informed {
            missing
        } else {
            Permissions::empty()
        },
        channel: target.filter(|_| informed && sees).map(|target| target.id),
        role: reviewed.filter(|_| informed).map(|role| role.id),
    })
}

/// Permisos del bot en un canal. Sin canal usa el actual.
pub async fn channel(
    http: &Http,
    command: &CommandInteraction,
    guild: GuildId,
    channel: Option<ChannelId>,
) -> Result<ChannelFinding, Rejection> {
    let target = match channel {
        Some(id) => Target::requested(command, id)?,
        None => Target::current(command),
    };
    let survey = survey(http, command, guild, Some(&target), LIMITS).await?;
    let invisible = survey
        .actor_in_channel()
        .is_some_and(|own| !own.contains(Permissions::VIEW_CHANNEL));
    if invisible || matches!(survey.place, Place::Gone) {
        return Err(Rejection::Channel);
    }
    let granted = survey.bot_in_channel(&target);
    Ok(ChannelFinding {
        channel: target.id,
        visible: survey.bot_sees(granted),
        granted: granted.map(|own| effective(own, &target)),
    })
}

/// Permisos y jerarquía del bot en el servidor.
pub async fn server(
    http: &Http,
    command: &CommandInteraction,
    guild: GuildId,
) -> Result<ServerFinding, Rejection> {
    let survey = survey(http, command, guild, None, LIMITS).await?;
    let everyone = RoleId::new(survey.guild.id.get());
    let roles = || survey.guild.roles.values().filter(|r| r.id != everyone);
    let bot = survey.bot.as_ref().map(|bot| {
        let granted = permissions(&survey.guild, None, bot);
        let mut lacking: Vec<(Permissions, Vec<Feature>)> = Vec::new();
        for feature in Feature::ALL {
            let needs = needs(feature);
            for permission in ((needs.channel | needs.guild) - granted).iter() {
                match lacking.iter_mut().find(|(known, _)| *known == permission) {
                    Some((_, features)) => features.push(feature),
                    None => lacking.push((permission, vec![feature])),
                }
            }
        }
        let below = roles().filter(|r| survey.is_above(Some(bot), r) == Fact::Yes);
        BotFinding {
            granted,
            lacking,
            below: below.count(),
        }
    });
    Ok(ServerFinding {
        bot,
        roles: roles().count(),
    })
}

/// Descuenta lo que Discord ignora si el bot no ve el canal o no puede escribir.
fn effective(granted: Permissions, target: &Target) -> Permissions {
    if !granted.contains(Permissions::VIEW_CHANNEL) {
        return Permissions::empty();
    }
    if granted.contains(target.translate(Permissions::SEND_MESSAGES)) {
        return granted;
    }
    granted
        - (Permissions::SEND_TTS_MESSAGES
            | Permissions::MENTION_EVERYONE
            | Permissions::EMBED_LINKS
            | Permissions::ATTACH_FILES)
}

/// Estado de cada módulo, en el orden de `Module::ALL`. No consulta a Discord.
pub async fn modules(instance: &Instance<'_>) -> Vec<ModuleFinding> {
    let settings = instance.store.get().await;
    let ready = |feature: Feature| feature.dependency(instance).unwrap_or(true);
    let state = |module| {
        // El panel de roles no necesita nada, así que solo cuenta el rol automático en uso.
        let (available, configured) = match module {
            Module::Notices => (
                ready(Feature::Welcome),
                settings.welcome.is_some() || settings.farewell.is_some(),
            ),
            Module::Roles => (
                settings.auto_role.is_none() || ready(Feature::AutoRole),
                true,
            ),
            Module::Reminders => (ready(Feature::Reminder), true),
            Module::Moderation | Module::Polls | Module::Utilities | Module::Draws => (true, true),
        };
        if !settings.modules.enabled(module) {
            ModuleState::Paused
        } else if !available {
            ModuleState::MissingDependency
        } else if !configured {
            ModuleState::Unconfigured
        } else {
            ModuleState::Ready
        }
    };
    Module::ALL
        .map(|module| ModuleFinding {
            module,
            state: state(module),
        })
        .into()
}
