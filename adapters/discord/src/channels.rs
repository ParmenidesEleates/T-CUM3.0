// SPDX-License-Identifier: AGPL-3.0-only
//! `/canal`: modo lento y cierre de la escritura, siempre reversibles. Antes de deshacer algo se
//! vuelve a leer el canal, y solo se tocan los permisos que el bot administra.
use std::time::Duration;

use bot_application::containment::{
    End, Entry, Error, Kind, MAX_ENTRIES, Order, Stage, Step, Value, Why,
};
use serde_json::json;
use serenity::all::{
    ChannelId, ChannelType, CommandInteraction, CommandOptionType, CreateAllowedMentions,
    CreateCommandOption, CreateMessage, GuildChannel, GuildId, Http, Member, PartialGuild,
    PermissionOverwrite, PermissionOverwriteType, Permissions, RoleId, TargetId, UserId,
};
use tokio::time::timeout;

use crate::{
    args::{Args, INVALID},
    containment_store::ContainmentStore,
    diagnostic_checks::{Place, is_complete, permissions, read_channel},
    moderation::{offered, refused, with_choices},
    report,
};

#[cfg(test)]
pub mod tests;

/// Únicos permisos generales que el bot cambia.
pub const WRITING: Permissions = Permissions::SEND_MESSAGES
    .union(Permissions::SEND_MESSAGES_IN_THREADS)
    .union(Permissions::CREATE_PUBLIC_THREADS)
    .union(Permissions::CREATE_PRIVATE_THREADS);
/// Únicos plazos que se ofrecen y se aceptan, en minutos.
pub const TERMS: &[(&str, i32)] = &[
    ("10 minutos", 10),
    ("30 minutos", 30),
    ("1 hora", 60),
    ("3 horas", 3 * 60),
    ("6 horas", 6 * 60),
    ("12 horas", 12 * 60),
    ("24 horas", 24 * 60),
];
const PACES: &[(&str, i32)] = &[
    ("5 segundos", 5),
    ("10 segundos", 10),
    ("30 segundos", 30),
    ("1 minuto", 60),
    ("5 minutos", 5 * 60),
    ("15 minutos", 15 * 60),
    ("1 hora", 60 * 60),
    ("6 horas", 6 * 60 * 60),
];
/// Plazo de cada pedido a Discord.
const LIMIT: Duration = Duration::from_secs(30);
/// Máximo por revisión. El resto queda para el minuto siguiente.
const BATCH: usize = 50;
/// Fallos que terminan una revisión.
pub const MAX_FAILURES: usize = 3;
// Deja sitio para el pie de fuentes de hasta 1024 caracteres y la navegación.
const SHOWN: usize = 5;
const RECENT: usize = 5;

const UNKNOWN: &str = "No existe esa tarea o ya venció su plazo de conservación.";
const NOT_ALLOWED: &str = "No hice la acción. En ese canal te hacen falta **Ver canal** y **Gestionar canales**. Para abrir o cerrar la escritura, también **Gestionar permisos**.";
const NEEDS_SLOW: &str =
    "No hice la acción. En ese canal me hacen falta **Ver canal** y **Gestionar canales**.";
const NEEDS_LOCK: &str = "No hice la acción. En ese canal me hacen falta **Ver canal** y **Gestionar permisos**. Mi rol también necesita **Enviar mensajes**, **Enviar mensajes en hilos**, **Crear hilos públicos** y **Crear hilos privados**, porque Discord solo deja cambiar los permisos que uno tiene.";
pub const INCOMPLETE: &str =
    "Discord no informó todos los datos para comprobar los permisos. No hice la acción.";

/// Sin respuesta en el plazo, no se sabe si el pedido tuvo efecto.
pub async fn limited<T>(request: impl Future<Output = serenity::Result<T>>) -> serenity::Result<T> {
    timeout(LIMIT, request)
        .await
        .unwrap_or(Err(serenity::Error::Other("Se agotó el plazo.")))
}

/// Datos recién consultados. Los permisos pudieron cambiar desde que se envió el comando.
pub struct Scene {
    pub guild: PartialGuild,
    pub bot: Member,
    pub actor: Member,
}

impl Scene {
    /// `None` si Discord no informó algún rol, porque cualquiera podría cambiar el resultado.
    pub async fn new(
        http: &Http,
        guild: GuildId,
        command: &CommandInteraction,
    ) -> serenity::Result<Option<Self>> {
        let own = UserId::new(command.application_id.get());
        Self::of(http, guild, own, command.user.id).await
    }

    pub async fn of(
        http: &Http,
        guild: GuildId,
        own: UserId,
        user: UserId,
    ) -> serenity::Result<Option<Self>> {
        let (details, bot, actor) = tokio::try_join!(
            limited(http.get_guild(guild)),
            limited(http.get_member(guild, own)),
            limited(http.get_member(guild, user)),
        )?;
        let complete = details.id == guild
            && is_complete(&details, &bot, own)
            && is_complete(&details, &actor, user);
        Ok(complete.then_some(Self {
            guild: details,
            bot,
            actor,
        }))
    }

    /// Permiso vigente de quien pide el cambio en este canal.
    pub fn may(&self, channel: &GuildChannel, kind: Kind) -> bool {
        let mut needed = Permissions::VIEW_CHANNEL | Permissions::MANAGE_CHANNELS;
        needed.set(Permissions::MANAGE_ROLES, kind == Kind::Lock);
        permissions(&self.guild, Some(channel), &self.actor).contains(needed)
    }

    /// Lo que al bot le falta en este canal.
    pub fn lacks(&self, channel: &GuildChannel, kind: Kind) -> Option<&'static str> {
        let here = permissions(&self.guild, Some(channel), &self.bot);
        let (needed, text) = match kind {
            Kind::Slow => (Permissions::MANAGE_CHANNELS, NEEDS_SLOW),
            Kind::Lock => (Permissions::MANAGE_ROLES, NEEDS_LOCK),
        };
        // El propio cierre puede quitarle la escritura en el canal, no en el servidor.
        let own = here | permissions(&self.guild, None, &self.bot);
        let enough = here.contains(Permissions::VIEW_CHANNEL | needed)
            && (kind == Kind::Slow || own.contains(WRITING));
        (!enough).then_some(text)
    }

    fn obstacle(&self, channel: &GuildChannel, kind: Kind) -> Option<&'static str> {
        if self.may(channel, kind) {
            self.lacks(channel, kind)
        } else {
            Some(NOT_ALLOWED)
        }
    }
}

fn general(channel: &GuildChannel) -> Option<&PermissionOverwrite> {
    let everyone = PermissionOverwriteType::Role(RoleId::new(channel.guild_id.get()));
    let mut rules = channel.permission_overwrites.iter();
    rules.find(|rule| rule.kind == everyone)
}

/// Lo que puede hacer en el canal quien no tiene ningún rol.
pub fn anyone(guild: &PartialGuild, channel: &GuildChannel) -> Permissions {
    let everyone = guild.roles.get(&RoleId::new(guild.id.get()));
    let base = everyone.map_or(Permissions::empty(), |role| role.permissions);
    let own = match general(channel) {
        _ if base.administrator() => Permissions::all(),
        Some(rule) => (base - rule.deny) | rule.allow,
        None => base,
    };
    if own.contains(Permissions::VIEW_CHANNEL) {
        own
    } else {
        Permissions::empty()
    }
}

/// Valor actual de lo que el bot administra.
pub fn value(channel: &GuildChannel, kind: Kind) -> Value {
    match kind {
        Kind::Slow => Value::Slow(channel.rate_limit_per_user.unwrap_or(0)),
        Kind::Lock => {
            let rule = general(channel);
            let bits = |own: Option<Permissions>| own.map_or(0, |own| (own & WRITING).bits());
            Value::Access {
                allow: bits(rule.map(|rule| rule.allow)),
                deny: bits(rule.map(|rule| rule.deny)),
                present: rule.is_some(),
            }
        }
    }
}

/// Canales con un valor propio que cambiar. Un hilo depende de su canal.
pub fn supports(kind: Kind, channel: ChannelType) -> bool {
    match channel {
        ChannelType::Text | ChannelType::Forum | ChannelType::Voice => true,
        ChannelType::News => kind == Kind::Lock,
        _ => false,
    }
}

/// Escribe el valor y conserva el resto de la regla tal como se acaba de leer.
async fn write(
    http: &Http,
    channel: &GuildChannel,
    value: Value,
    audit: &str,
) -> serenity::Result<()> {
    let audit = Some(audit);
    match value {
        Value::Slow(seconds) => {
            let body = json!({ "rate_limit_per_user": seconds });
            http.edit_channel(channel.id, &body, audit).await.map(drop)
        }
        Value::Access {
            allow,
            deny,
            present,
        } => {
            let rule = general(channel);
            let others = |own: Option<Permissions>| own.map_or(0, |own| (own - WRITING).bits());
            let allow = allow | others(rule.map(|rule| rule.allow));
            let deny = deny | others(rule.map(|rule| rule.deny));
            let everyone = TargetId::new(channel.guild_id.get());
            if !present && allow | deny == 0 {
                return http.delete_permission(channel.id, everyone, audit).await;
            }
            let body = json!({
                "type": 0, "allow": allow.to_string(), "deny": deny.to_string()
            });
            http.create_permission(channel.id, everyone, &body, audit)
                .await
        }
    }
}

/// Restricción que se pide para un canal.
#[derive(Clone, Copy)]
pub struct Measure {
    /// Segundos entre mensajes. `None` cierra la escritura.
    pub pace: Option<u16>,
    pub due: Option<i64>,
    pub grouped: bool,
}

impl Measure {
    pub fn kind(self) -> Kind {
        match self.pace {
            Some(_) => Kind::Slow,
            None => Kind::Lock,
        }
    }

    fn after(self) -> Value {
        match self.pace {
            Some(seconds) => Value::Slow(seconds),
            None => Value::Access {
                allow: 0,
                deny: WRITING.bits(),
                present: true,
            },
        }
    }

    /// Una contención no puede aflojar un modo lento más estricto.
    pub fn already(self, before: Value) -> bool {
        before.same(self.after())
            || self.grouped
                && matches!((before, self.pace), (Value::Slow(now), Some(new)) if now >= new)
    }
}

/// Cómo terminó un cambio y lo que hay que decir.
pub struct Outcome {
    /// Quedó hecho.
    pub done: bool,
    /// Discord no respondió. Conviene no seguir con otros canales.
    pub lost: bool,
    pub text: String,
}

impl Outcome {
    fn no(text: impl Into<String>) -> Self {
        Self {
            done: false,
            lost: false,
            text: text.into(),
        }
    }

    fn lost(text: impl Into<String>) -> Self {
        Self {
            lost: true,
            ..Self::no(text)
        }
    }

    fn done(text: impl Into<String>) -> Self {
        Self {
            done: true,
            ..Self::no(text)
        }
    }
}

const UNSAVED: &str = " No pude guardar el resultado. Voy a reintentarlo. No repitas la acción.";

/// Todo lo que necesita una orden.
pub struct Desk<'a> {
    pub http: &'a Http,
    pub command: &'a CommandInteraction,
    pub guild: GuildId,
    pub store: &'a ContainmentStore,
    pub now: i64,
}

impl Desk<'_> {
    pub async fn scene(&self) -> serenity::Result<Option<Scene>> {
        Scene::new(self.http, self.guild, self.command).await
    }

    /// Lee el canal, lo anota y recién entonces lo cambia.
    pub async fn apply(&self, scene: &Scene, id: ChannelId, measure: Measure) -> Outcome {
        let &Self {
            http,
            command,
            guild,
            store,
            now,
        } = self;
        let kind = measure.kind();
        let channel = match limited(read_channel(http, guild, id)).await {
            Ok(Place::Read(channel)) => channel,
            Ok(Place::Hidden) => return Outcome::no("No puedo ver ese canal. No hice la acción."),
            Ok(Place::Gone) => return Outcome::no("Ese canal ya no existe."),
            Ok(Place::Unknown) => {
                return Outcome::no(
                    "Eso no es un canal que pueda restringir. En un hilo, usá el canal al que pertenece.",
                );
            }
            Err(error) => {
                report("leer un canal", error);
                return Outcome::lost("No pude leer el canal. No hice la acción.");
            }
        };
        if !supports(kind, channel.kind) {
            return Outcome::no("Ese tipo de canal no admite esta restricción.");
        }
        if let Some(text) = scene.obstacle(&channel, kind) {
            return Outcome::no(text);
        }
        if measure.grouped
            && !anyone(&scene.guild, &channel)
                .contains(Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES)
        {
            return Outcome::no("El canal ya no admite escritura pública. No cambié nada.");
        }
        let before = value(&channel, kind);
        if measure.already(before) {
            return Outcome::no("Ese canal ya está así. No cambié nada.");
        }
        let author = command.user.id.get();
        let order = Order {
            event: command.id.get(),
            channel: id.get(),
            author,
            at: now,
            due: measure.due,
            before,
            after: measure.after(),
            grouped: measure.grouped,
        };
        let task = match store
            .change(|book| {
                if [book.raid_alerts, book.integrity_alerts].contains(&Some(id.get())) {
                    return None;
                }
                Some(book.ledger.reserve(order))
            })
            .await
        {
            Ok(None) => return Outcome::no("Es un canal de avisos del equipo. No lo restringí."),
            Ok(Some(Ok(task))) => task,
            Ok(Some(Err(error))) => return Outcome::no(refusal(error)),
            Err(error) => return Outcome::no(error),
        };
        let audit = format!("Restricción solicitada por {author}, tarea {task}");
        let result = limited(write(http, &channel, order.after, &audit)).await;
        let (stage, mut outcome) = match result {
            Ok(()) => (Stage::Active, Outcome::done(applied(&order))),
            Err(error) if refused(&error) => {
                report("restringir un canal", error);
                (
                    Stage::Closed(End::Rejected),
                    Outcome::no("Discord no me lo permitió. Revisá mis permisos en ese canal."),
                )
            }
            Err(error) => {
                report("restringir un canal", error);
                (
                    Stage::Unconfirmed,
                    Outcome::lost(
                        "Discord no confirmó el cambio. Comprobalo con `/canal revisar`.",
                    ),
                )
            }
        };
        let saved = store.force(|book| book.ledger.advance(task, stage, Some(author), now));
        if saved.await.is_err() {
            outcome.text.push_str(UNSAVED);
        }
        if stage.open() {
            outcome.text.push_str(&format!(" Tarea `{task}`."));
        }
        outcome
    }
}

/// Deshace una restricción si el canal conserva lo aplicado. Con `scene` la pide una persona, y
/// se comprueba su permiso.
pub async fn lift(
    http: &Http,
    guild: GuildId,
    store: &ContainmentStore,
    entry: &Entry,
    scene: Option<&Scene>,
    now: i64,
) -> (Option<Stage>, Outcome) {
    if entry.stage.busy() || !entry.stage.open() {
        return (None, Outcome::no("La tarea ya terminó o está en curso."));
    }
    let (id, kind) = (entry.id, entry.kind());
    let by = scene.map(|scene| scene.actor.user.id.get());
    let close = async |expected: Entry, stage: Stage, mut outcome: Outcome| {
        let mut advanced = false;
        let saved = store
            .force(|book| {
                advanced = book.ledger.find(id) == Some(&expected)
                    && book.ledger.advance(id, stage, by, now);
                advanced
            })
            .await;
        if !advanced {
            return (
                None,
                Outcome::no("La tarea cambió. Consultá `/canal revisar`."),
            );
        }
        if saved.is_err() {
            outcome.text.push_str(UNSAVED);
        }
        (Some(stage), outcome)
    };
    let place = limited(read_channel(
        http,
        guild,
        ChannelId::new(entry.order.channel),
    ))
    .await;
    let channel = match place {
        Ok(Place::Read(channel)) => Some(channel),
        Ok(Place::Gone) => None,
        Ok(Place::Hidden) if scene.is_none() => {
            let text = "No puedo ver el canal para restaurarlo.";
            return close(*entry, Stage::Review(Why::Refused), Outcome::no(text)).await;
        }
        Ok(Place::Hidden) => return (None, Outcome::no("No puedo ver ese canal.")),
        Ok(Place::Unknown) => {
            return (
                None,
                Outcome::lost("Discord no informó todos los datos del canal."),
            );
        }
        Err(error) => {
            report("leer un canal", error);
            return (
                None,
                Outcome::lost("No pude leer el canal. No cambié nada."),
            );
        }
    };
    if let Some((scene, channel)) = scene.zip(channel.as_ref())
        && let Some(text) = scene.obstacle(channel, kind)
    {
        return (None, Outcome::no(text));
    }
    let current = channel.as_ref().map(|channel| value(channel, kind));
    let channel = match (entry.settle(current), channel) {
        (Step::Restore, Some(channel)) => channel,
        (Step::Review(why), _) => {
            let text = "Alguien cambió el canal después de la restricción, así que no lo pisé.";
            return close(*entry, Stage::Review(why), Outcome::no(text)).await;
        }
        (Step::Close(End::Gone), _) | (Step::Restore, None) => {
            let gone = Outcome::done("Ese canal ya no existe. Cerré la tarea.");
            return close(*entry, Stage::Closed(End::Gone), gone).await;
        }
        (Step::Close(end), _) => {
            let text = "El canal ya estaba como antes. Cerré la tarea.";
            return close(*entry, Stage::Closed(end), Outcome::done(text)).await;
        }
    };
    match store
        .change(|book| {
            book.ledger.find(id) == Some(entry) && book.ledger.advance(id, Stage::Lifting, by, now)
        })
        .await
    {
        Ok(true) => {}
        Ok(false) => {
            return (
                None,
                Outcome::no("La tarea cambió mientras la revisaba. No hice la acción."),
            );
        }
        Err(error) => return (None, Outcome::no(error)),
    }
    let reserved = Entry {
        stage: Stage::Lifting,
        changed: now,
        by,
        ..*entry
    };
    let audit = match by {
        Some(by) => format!("Restricción deshecha por {by}, tarea {id}"),
        None => format!("Vencimiento de la restricción, tarea {id}"),
    };
    let result = limited(write(http, &channel, entry.order.before, &audit)).await;
    match result {
        Ok(()) => {
            let text = "El canal volvió a como estaba antes.";
            close(reserved, Stage::Closed(End::Restored), Outcome::done(text)).await
        }
        Err(error) if refused(&error) => {
            report("restaurar un canal", error);
            let text = "Discord no me dejó restaurar el canal. Revisá mis permisos.";
            close(reserved, Stage::Review(Why::Refused), Outcome::no(text)).await
        }
        // Repetirlo es seguro, porque antes se vuelve a leer el canal.
        Err(error) => {
            report("restaurar un canal", error);
            let text = "Discord no confirmó el cambio. Comprobalo con `/canal revisar`.";
            close(reserved, Stage::Active, Outcome::lost(text)).await
        }
    }
}

/// Mensaje al equipo. Nunca menciona a nadie.
pub async fn alert(http: &Http, guild: GuildId, channel: Option<u64>, text: &str) {
    let Some(channel) = channel else {
        return;
    };
    // El destino pudo hacerse público desde que se eligió. Si faltan datos, no publicar.
    let id = ChannelId::new(channel);
    let (Ok(details), Ok(Place::Read(target))) = tokio::join!(
        limited(http.get_guild(guild)),
        limited(read_channel(http, guild, id))
    ) else {
        return;
    };
    if details.id != guild
        || !details.roles.contains_key(&RoleId::new(guild.get()))
        || anyone(&details, &target).view_channel()
    {
        return;
    }
    let message = CreateMessage::new()
        .content(text)
        .allowed_mentions(CreateAllowedMentions::new());
    let sent = ChannelId::new(channel).send_message(http, message);
    if let Err(error) = limited(sent).await {
        report("avisar al equipo", error);
    }
}

/// Deshace lo vencido. Sigue durante una pausa de la moderación, para no dejar canales cerrados.
pub async fn tick(http: &Http, guild: GuildId, store: &ContainmentStore, now: i64) {
    if let Err(error) = store.maintain(now).await {
        eprintln!("{error}");
        // Sin poder reservar no se deshace nada.
        return;
    }
    let (mut restored, mut waiting) = (Vec::new(), Vec::new());
    let mut failures = 0;
    let (due, channel) = store
        .read(|book| (book.ledger.due(now), book.raid_alerts))
        .await;
    for entry in due.iter().take(BATCH) {
        let (stage, outcome) = lift(http, guild, store, entry, None, now).await;
        let line = format!("<#{}> · tarea `{}`", entry.order.channel, entry.id);
        match stage {
            Some(Stage::Closed(_)) => restored.push(line),
            Some(Stage::Review(_)) => waiting.push(format!("{line} · {}", outcome.text)),
            _ => {}
        }
        failures += usize::from(outcome.lost);
        if failures == MAX_FAILURES {
            break;
        }
    }
    let mut text = String::new();
    if !waiting.is_empty() {
        text.push_str(
            "**⚠️ Hay canales que necesitan una persona.** Consultalos con `/canal revisar`.\n",
        );
        text.push_str(&listed(&waiting));
        text.push('\n');
    }
    if !restored.is_empty() {
        text.push_str("**Terminó la restricción de estos canales:**\n");
        text.push_str(&listed(&restored));
    }
    if !text.is_empty() {
        alert(http, guild, channel, text.trim_end()).await;
    }
}

/// Los primeros renglones y cuántos faltan.
pub fn listed(lines: &[String]) -> String {
    const MAX: usize = 8;
    let mut text = lines[..lines.len().min(MAX)].join("\n");
    if lines.len() > MAX {
        text.push_str(&format!("\n…y {} más.", lines.len() - MAX));
    }
    text
}

fn refusal(error: Error) -> String {
    match error {
        Error::Clock => "La hora del equipo del bot es incorrecta. No hice la acción.".into(),
        Error::Repeated(id) => {
            format!("Ese pedido ya creó la tarea `{id}`. No repetí la acción.")
        }
        Error::Taken(id) => format!(
            "Ese canal ya tiene la tarea `{id}` abierta. Consultala con `/canal revisar` o deshacela antes de crear otra."
        ),
        Error::Full => format!("Ya hay {MAX_ENTRIES} restricciones abiertas, el máximo."),
        Error::Invalid | Error::Corrupt => INVALID.into(),
    }
}

fn applied(order: &Order) -> String {
    let what = match order.after {
        Value::Slow(seconds) => format!("Puse modo lento de {} en", pace(seconds)),
        Value::Access { .. } => "Cerré la escritura en".into(),
    };
    let until = match order.due {
        Some(due) => format!(" hasta <t:{due}:f>. Después vuelve a como estaba."),
        None => ", sin fecha de fin. Para abrirlo usá `/canal reabrir`.".into(),
    };
    format!("{what} <#{}>{until}", order.channel)
}

pub fn pace(seconds: u16) -> String {
    let known = PACES.iter().find(|(_, value)| *value == i32::from(seconds));
    known.map_or_else(|| format!("{seconds} segundos"), |(name, _)| (*name).into())
}

fn shown(value: Value) -> String {
    match value {
        Value::Slow(0) => "sin modo lento".into(),
        Value::Slow(seconds) => format!("modo lento de {}", pace(seconds)),
        Value::Access { deny, .. } if deny == WRITING.bits() => "escritura cerrada".into(),
        Value::Access { deny: 0, .. } => "escritura sin restricción propia".into(),
        Value::Access { .. } => "escritura restringida en parte".into(),
    }
}

pub fn label(stage: Stage) -> &'static str {
    match stage {
        Stage::Applying => "aplicando",
        Stage::Active => "activa",
        Stage::Unconfirmed => "⚠️ sin confirmar",
        Stage::Lifting => "restaurando",
        Stage::Review(Why::Changed) => "⚠️ para revisar, alguien cambió el canal",
        Stage::Review(Why::Refused) => "⚠️ para revisar, Discord no lo permitió",
        Stage::Closed(End::Restored) => "restaurada",
        Stage::Closed(End::Kept) => "aceptada como quedó",
        Stage::Closed(End::Gone) => "el canal ya no existe",
        Stage::Closed(End::Rejected) => "no se aplicó",
    }
}

pub fn line(entry: &Entry) -> String {
    let order = &entry.order;
    let time = match order.due {
        _ if !entry.stage.open() => format!("<t:{}:f>", entry.changed),
        Some(due) => format!("hasta <t:{due}:f>"),
        None => "sin fecha de fin".into(),
    };
    let what = shown(order.after);
    let state = label(entry.stage);
    format!(
        "`{}` · <#{}> · {what} · {time} · {state}",
        entry.id, order.channel
    )
}

fn describe(entry: &Entry) -> String {
    let order = &entry.order;
    let by = entry
        .by
        .map_or("automático".into(), |id| format!("<@{id}>"));
    let due = order
        .due
        .map_or("sin fecha".into(), |due| format!("<t:{due}:f>"));
    format!(
        "**Tarea {} · {}**\nCanal: <#{}>\nResponsable: <@{}>\nAntes: {}\nRestricción: {}\nCreada: <t:{}:f>\nVencimiento: {due}\nÚltimo cambio: <t:{}:f> · {by}",
        entry.id,
        label(entry.stage),
        order.channel,
        order.author,
        shown(order.before),
        shown(order.after),
        order.at,
        entry.changed,
    )
}

impl Desk<'_> {
    async fn restrict(&self, id: ChannelId, measure: Measure) -> serenity::Result<String> {
        let Some(scene) = self.scene().await? else {
            return Ok(INCOMPLETE.into());
        };
        Ok(self.apply(&scene, id, measure).await.text)
    }

    /// Deshace las restricciones de un canal. Las que no tienen fecha de fin se piden aparte.
    async fn release(&self, id: ChannelId, temporary: bool) -> serenity::Result<String> {
        let open = self.store.read(|book| book.ledger.open()).await;
        let here = open.iter().filter(|entry| entry.order.channel == id.get());
        let (chosen, others): (Vec<_>, Vec<_>) =
            here.partition(|entry| entry.order.due.is_some() == temporary);
        if chosen.is_empty() {
            return Ok(match (others.is_empty(), temporary) {
                (true, _) => format!("<#{id}> no tiene ninguna restricción puesta con el bot."),
                (false, true) => {
                    format!(
                        "<#{id}> está cerrado sin fecha de fin. Para abrirlo usá `/canal reabrir`."
                    )
                }
                (false, false) => {
                    format!(
                        "<#{id}> tiene una restricción temporal. Para quitarla usá `/canal desbloquear`."
                    )
                }
            });
        }
        let Some(scene) = self.scene().await? else {
            return Ok(INCOMPLETE.into());
        };
        let mut lines = Vec::new();
        for entry in chosen {
            let lifted = lift(
                self.http,
                self.guild,
                self.store,
                entry,
                Some(&scene),
                self.now,
            );
            let (_, outcome) = lifted.await;
            lines.push(format!("Tarea `{}`: {}", entry.id, outcome.text));
        }
        Ok(format!("<#{id}>\n{}", lines.join("\n")))
    }

    async fn list(&self, page: usize) -> String {
        let read = self.store.read(|book| {
            let (_, all) = book.ledger.entries();
            let mut closed: Vec<_> = all.iter().filter(|e| !e.stage.open()).copied().collect();
            closed.sort_by_key(|entry| std::cmp::Reverse(entry.changed));
            (book.ledger.open(), closed)
        });
        let (open, closed) = read.await;
        let mut text = if open.is_empty() {
            "**No hay canales restringidos con el bot.**".into()
        } else {
            format!("**Canales restringidos: {}**", open.len())
        };
        let pages = open.len().div_ceil(SHOWN).max(1);
        if !(1..=pages).contains(&page) {
            return "Esa página no existe. Consultá `/canal revisar`.".into();
        }
        for entry in open.iter().skip((page - 1) * SHOWN).take(SHOWN) {
            text.push_str(&format!("\n{}", line(entry)));
        }
        if pages > 1 {
            text.push_str(&format!("\nPágina {page} de {pages}"));
            if page < pages {
                text.push_str(&format!(" · `/canal revisar pagina:{}`", page + 1));
            }
        }
        if page == pages && !closed.is_empty() {
            text.push_str("\n**Terminadas hace poco**");
            for entry in closed.iter().take(RECENT) {
                let row = line(entry);
                if text.encode_utf16().count() + row.encode_utf16().count() >= 910 {
                    break;
                }
                text.push_str(&format!("\n{row}"));
            }
        }
        text
    }

    /// Compara una tarea con el canal. Aceptarla deja el canal como está.
    async fn review(&self, id: u32, accept: bool) -> serenity::Result<String> {
        let &Self {
            http, guild, store, ..
        } = self;
        let Some(entry) = store.read(|book| book.ledger.find(id).copied()).await else {
            return Ok(UNKNOWN.into());
        };
        if !entry.stage.open() || entry.stage.busy() {
            let mut text = describe(&entry);
            if accept {
                text.push_str("\nNo hice la acción.");
            }
            return Ok(text);
        }
        let place = read_channel(http, guild, ChannelId::new(entry.order.channel));
        let channel = match limited(place).await? {
            Place::Read(channel) => Some(channel),
            Place::Gone => None,
            Place::Hidden | Place::Unknown => {
                let text = describe(&entry);
                return Ok(format!("{text}\nNo pude leer el canal para compararlo."));
            }
        };
        if accept && let Some(channel) = &channel {
            let allowed = self.scene().await?.map(|s| s.may(channel, entry.kind()));
            match allowed {
                Some(true) => {}
                Some(false) => return Ok(NOT_ALLOWED.into()),
                None => return Ok(INCOMPLETE.into()),
            }
        }
        let current = channel.map(|channel| value(&channel, entry.kind()));
        let (stage, verdict) = match entry.settle(current) {
            Step::Close(End::Gone) => (
                Stage::Closed(End::Gone),
                "Ese canal ya no existe. Cerré la tarea.",
            ),
            Step::Close(end) => (
                Stage::Closed(end),
                "El canal ya está como antes de la restricción. Cerré la tarea.",
            ),
            _ if accept => (
                Stage::Closed(End::Kept),
                "Dejé el canal como está ahora y cerré la tarea. No lo voy a restaurar.",
            ),
            Step::Restore if entry.stage == Stage::Unconfirmed && entry.order.due.is_some() => (
                entry.stage,
                "La restricción sí se aplicó. Va a deshacerse en su fecha.",
            ),
            Step::Restore => (
                entry.stage,
                "El canal conserva la restricción. Para quitarla usá `/canal desbloquear`, o `/canal reabrir` si no tiene fecha de fin.",
            ),
            Step::Review(why) => (
                Stage::Review(why),
                "Alguien cambió el canal después de la restricción, así que no lo voy a pisar. Corregilo a mano si hace falta. Para cerrar la tarea y dejarlo como está, repetí el comando con `aceptar` en verdadero.",
            ),
        };
        let by = Some(self.command.user.id.get());
        let changed = store.change(|book| {
            // Pudo cambiar durante la consulta.
            let now = book.ledger.find(id).map(|entry| entry.stage);
            if now == Some(entry.stage) && stage != entry.stage {
                book.ledger.advance(id, stage, by, self.now);
            }
            book.ledger.find(id).copied()
        });
        Ok(match changed.await {
            Ok(Some(entry)) if entry.stage == stage => {
                let current = match current {
                    Some(value) => format!("\nAhora: {}", shown(value)),
                    None => String::new(),
                };
                format!("{}{current}\n{verdict}", describe(&entry))
            }
            Ok(Some(entry)) => describe(&entry),
            Ok(None) => UNKNOWN.into(),
            Err(_) => "No pude guardar el cambio en el equipo del bot. Probá de nuevo.".into(),
        })
    }
}

pub fn options() -> Vec<CreateCommandOption> {
    use CommandOptionType::{Boolean, Channel, Integer, SubCommand};
    let sub = |name: &str, text: &str| CreateCommandOption::new(SubCommand, name, text);
    let channel = |kind| {
        let kinds = [
            ChannelType::Text,
            ChannelType::News,
            ChannelType::Forum,
            ChannelType::Voice,
        ];
        let kinds = kinds.into_iter().filter(|channel| supports(kind, *channel));
        CreateCommandOption::new(Channel, "canal", "Canal. Si no elegís, este.")
            .channel_types(kinds.collect())
    };
    let term = || {
        let option =
            CreateCommandOption::new(Integer, "tiempo", "Cuánto dura. Después se deshace.")
                .required(true);
        with_choices(option, TERMS)
    };
    vec![
        sub("lento", "Poné modo lento durante un tiempo.")
            .add_sub_option(with_choices(
                CreateCommandOption::new(
                    Integer,
                    "espera",
                    "Tiempo entre dos mensajes de una persona.",
                )
                .required(true),
                PACES,
            ))
            .add_sub_option(term())
            .add_sub_option(channel(Kind::Slow)),
        sub("bloquear", "Cerrá la escritura durante un tiempo.")
            .add_sub_option(term())
            .add_sub_option(channel(Kind::Lock)),
        sub(
            "desbloquear",
            "Quitá antes de tiempo el modo lento o el cierre temporal.",
        )
        .add_sub_option(channel(Kind::Lock)),
        sub("cerrar", "Cerrá la escritura sin fecha de fin.").add_sub_option(channel(Kind::Lock)),
        sub("reabrir", "Abrí un canal cerrado sin fecha de fin.")
            .add_sub_option(channel(Kind::Lock)),
        sub(
            "revisar",
            "Consultá los canales restringidos y lo que falta resolver.",
        )
        .add_sub_option(
            CreateCommandOption::new(Integer, "pagina", "Página de restricciones abiertas.")
                .min_int_value(1),
        )
        .add_sub_option(
            CreateCommandOption::new(Integer, "tarea", "Número de la tarea para compararla.")
                .min_int_value(1),
        )
        .add_sub_option(CreateCommandOption::new(
            Boolean,
            "aceptar",
            "Verdadero para cerrar la tarea y dejar el canal como está.",
        )),
    ]
}

/// Lee y valida la orden completa antes de consultar a Discord. `None` si algo no corresponde.
async fn attend(desk: &Desk<'_>) -> Option<serenity::Result<String>> {
    let (action, mut args) = Args::of(desk.command)?;
    let channel = |args: &mut Args| args.channel("canal").unwrap_or(desk.command.channel_id);
    let term = |args: &mut Args| {
        let minutes = args.number("tiempo")?;
        offered(TERMS, minutes).then(|| desk.now.saturating_add(minutes * 60))
    };
    let measure = |pace, due| Measure {
        pace,
        due,
        grouped: false,
    };
    Some(match action {
        "lento" => {
            let pace = args.number("espera")?;
            let due = term(&mut args)?;
            let id = channel(&mut args);
            args.finish()?;
            if !offered(PACES, pace) {
                return None;
            }
            let pace = u16::try_from(pace).ok()?;
            desk.restrict(id, measure(Some(pace), Some(due))).await
        }
        "bloquear" => {
            let due = term(&mut args)?;
            let id = channel(&mut args);
            args.finish()?;
            desk.restrict(id, measure(None, Some(due))).await
        }
        "cerrar" => {
            let id = channel(&mut args);
            args.finish()?;
            desk.restrict(id, measure(None, None)).await
        }
        "desbloquear" | "reabrir" => {
            let id = channel(&mut args);
            args.finish()?;
            desk.release(id, action == "desbloquear").await
        }
        "revisar" => {
            let task = args.number("tarea");
            let page = args.number("pagina");
            let accept = args.flag("aceptar");
            args.finish()?;
            match task {
                Some(_) if page.is_some() => return None,
                Some(task) => {
                    let task = u32::try_from(task).ok()?;
                    if task == 0 {
                        return None;
                    }
                    desk.review(task, accept.unwrap_or(false)).await
                }
                // Sin tarea no hay nada que aceptar.
                None if accept.is_some() => return None,
                None => {
                    let page = usize::try_from(page.unwrap_or(1)).ok()?;
                    if page == 0 {
                        return None;
                    }
                    Ok(desk.list(page).await)
                }
            }
        }
        _ => return None,
    })
}

pub async fn run(desk: &Desk<'_>) -> serenity::Result<String> {
    attend(desk).await.unwrap_or_else(|| Ok(INVALID.into()))
}
