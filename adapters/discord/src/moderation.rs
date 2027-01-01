// SPDX-License-Identifier: AGPL-3.0-only
//! Ejecuta acciones ya autorizadas por la aplicación. Si el registro está activo, las anota antes.
//! Discord limita al bot según sus roles, pero no a quien lo usa: esa jerarquía se comprueba acá.
use std::ops::RangeInclusive;

use hyper::header::{HeaderMap, HeaderValue};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::json;
use serenity::all::{
    Ban, ChannelId, CommandDataOptionValue, CommandInteraction, CommandOptionType,
    CreateCommandOption, EditMember, GetMessages, GuildId, Http, HttpError, Member, MessageId,
    PartialGuild, Permissions, Role, RoleId, StatusCode, Timestamp, UserId,
};
use serenity::http::{LightMethod, Request, Route};

use bot_application::history::{Act, Error, Kind, Outcome, Reason, Reserved};

use crate::{channels::limited, gateway::explain, history_store::HistoryStore, record};

#[cfg(test)]
mod tests;

pub const MAX_REASON: u16 = 300;
/// Valores que se ofrecen al registrar cada comando. Son también los únicos que se aceptan.
const TIMEOUT_MINUTES: &[(&str, i32)] = &[
    ("5 minutos", 5),
    ("10 minutos", 10),
    ("1 hora", 60),
    ("1 día", 24 * 60),
    ("1 semana", 7 * 24 * 60),
    ("28 días", 28 * 24 * 60),
];
pub const BAN_DELETE_DAYS: &[(&str, i32)] =
    &[("Ninguno", 0), ("Último día", 1), ("Última semana", 7)];
const PURGE_AMOUNT: RangeInclusive<u8> = 1..=100;
/// Discord no borra en lote mensajes de 14 días o más. Se deja una hora de margen.
pub const MAX_AGE: i64 = (14 * 24 - 1) * 60 * 60;
// Códigos de Discord. Un 404 con otro código no dice nada sobre la persona.
const UNKNOWN_MEMBER: isize = 10007;
const UNKNOWN_BAN: isize = 10026;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Timeout { user: UserId, minutes: i64 },
    EndTimeout { user: UserId },
    Kick { user: UserId },
    Ban { user: UserId, delete_days: i64 },
    Unban { user: UserId },
    Purge { amount: u8, author: Option<UserId> },
}

struct Order {
    action: Action,
    /// Texto para el registro de auditoría de Discord.
    audit: String,
    moderator: UserId,
    bot: UserId,
    channel: ChannelId,
    /// Los identificadores crecen con el tiempo. Limita la limpieza a mensajes anteriores.
    before: MessageId,
}

pub fn with_choices(option: CreateCommandOption, choices: &[(&str, i32)]) -> CreateCommandOption {
    choices.iter().fold(option, |option, (label, value)| {
        option.add_int_choice(*label, *value)
    })
}

pub fn offered(choices: &[(&str, i32)], value: i64) -> bool {
    choices
        .iter()
        .any(|(_, choice)| i64::from(*choice) == value)
}

pub fn options(command: &str) -> Vec<CreateCommandOption> {
    let user = |description| {
        CreateCommandOption::new(CommandOptionType::User, "persona", description).required(true)
    };
    let reason = CreateCommandOption::new(
        CommandOptionType::String,
        "motivo",
        "Queda en el registro de auditoría de Discord.",
    )
    .max_length(MAX_REASON);
    match command {
        "silenciar" => vec![
            user("A quién silenciar."),
            with_choices(
                CreateCommandOption::new(CommandOptionType::Integer, "tiempo", "Duración.")
                    .required(true),
                TIMEOUT_MINUTES,
            ),
            reason,
        ],
        "desilenciar" => vec![user("A quién quitarle el silencio."), reason],
        "expulsar" => vec![user("A quién expulsar."), reason],
        "banear" => vec![
            user("A quién banear. También acepta un ID."),
            reason,
            with_choices(
                CreateCommandOption::new(
                    CommandOptionType::Integer,
                    "borrar",
                    "Mensajes recientes de esa persona que se borran.",
                ),
                BAN_DELETE_DAYS,
            ),
        ],
        "desbanear" => vec![user("ID de la persona baneada."), reason],
        "limpiar" => vec![
            CreateCommandOption::new(
                CommandOptionType::Integer,
                "cantidad",
                "Cuántos mensajes borrar, de 1 a 100.",
            )
            .required(true)
            .min_int_value((*PURGE_AMOUNT.start()).into())
            .max_int_value((*PURGE_AMOUNT.end()).into()),
            CreateCommandOption::new(
                CommandOptionType::User,
                "persona",
                "Borrar solo los mensajes de esta persona.",
            ),
            reason,
        ],
        _ => Vec::new(),
    }
}

/// Guarda el valor de una opción. Falla si ya se había recibido.
fn set_once<T>(slot: &mut Option<T>, value: T) -> Option<()> {
    slot.replace(value).is_none().then_some(())
}

/// Acepta solo lo que ofrece el registro. Una opción repetida, ajena o de otro tipo anula todo.
fn parse(command: &CommandInteraction) -> Option<Order> {
    use CommandDataOptionValue::{Integer, String, User};
    let (mut user, mut reason) = (None, None);
    let (mut minutes, mut days, mut amount) = (None, None, None);
    // Se leen los tipos originales porque serenity presenta una mención genérica como persona.
    for option in &command.data.options {
        match (option.name.as_str(), &option.value) {
            ("persona", User(id)) if command.data.resolved.users.contains_key(id) => {
                set_once(&mut user, *id)?;
            }
            ("motivo", String(text)) if text.chars().count() <= MAX_REASON.into() => {
                set_once(&mut reason, text.as_str())?;
            }
            ("tiempo", Integer(value)) if offered(TIMEOUT_MINUTES, *value) => {
                set_once(&mut minutes, *value)?;
            }
            ("borrar", Integer(value)) if offered(BAN_DELETE_DAYS, *value) => {
                set_once(&mut days, *value)?;
            }
            ("cantidad", Integer(value)) => {
                let value = u8::try_from(*value).ok();
                set_once(&mut amount, value.filter(|n| PURGE_AMOUNT.contains(n))?)?;
            }
            _ => return None,
        }
    }
    // Cada comando enumera todas las opciones, también las que no admite.
    let action = match (command.data.name.as_str(), user, minutes, days, amount) {
        ("silenciar", Some(user), Some(minutes), None, None) => Action::Timeout { user, minutes },
        ("desilenciar", Some(user), None, None, None) => Action::EndTimeout { user },
        ("expulsar", Some(user), None, None, None) => Action::Kick { user },
        ("banear", Some(user), None, days, None) => Action::Ban {
            user,
            delete_days: days.unwrap_or(0),
        },
        ("desbanear", Some(user), None, None, None) => Action::Unban { user },
        ("limpiar", author, None, None, Some(amount)) => Action::Purge { amount, author },
        _ => return None,
    };
    let reason = match reason.unwrap_or_default().trim() {
        "" => "sin motivo",
        text => text,
    };
    Some(Order {
        action,
        audit: format!("{} ({}): {reason}", command.user.name, command.user.id),
        moderator: command.user.id,
        bot: UserId::new(command.application_id.get()),
        channel: command.channel_id,
        before: MessageId::new(command.id.get()),
    })
}

/// Rol más alto, o ninguno si la persona no tiene roles. Falla si el servidor no informó alguno.
fn highest<'a>(guild: &'a PartialGuild, roles: &[RoleId]) -> Option<Option<&'a Role>> {
    let roles: Option<Vec<&Role>> = roles.iter().map(|id| guild.roles.get(id)).collect();
    Some(roles?.into_iter().max())
}

/// Ante roles desconocidos responde que no, porque cualquiera podría ser el más alto.
fn outranks(
    guild: &PartialGuild,
    (actor, actor_roles): (UserId, &[RoleId]),
    (target, target_roles): (UserId, &[RoleId]),
) -> bool {
    if target == guild.owner_id || target == actor {
        return false;
    }
    if actor == guild.owner_id {
        return true;
    }
    match (highest(guild, actor_roles), highest(guild, target_roles)) {
        (Some(actor), Some(target)) => actor > target,
        _ => false,
    }
}

fn is_not_found(error: &serenity::Error, code: isize) -> bool {
    matches!(error, serenity::Error::Http(HttpError::UnsuccessfulRequest(response))
        if response.status_code == StatusCode::NOT_FOUND && response.error.code == code)
}

/// Discord confirma que esa persona no está en el servidor.
pub fn not_member(error: &serenity::Error) -> bool {
    is_not_found(error, UNKNOWN_MEMBER)
}

/// Lo que Discord informa ahora sobre quien modera.
pub struct Actor {
    /// Puede aislar temporalmente a miembros.
    pub can_time_out: bool,
    /// Puede banear a miembros.
    pub can_ban: bool,
}

/// Relación vigente entre quien modera y otra persona.
pub enum Standing {
    /// Es la persona propietaria o quien envió el pedido. No hace falta consultar más.
    Protected,
    /// Discord confirmó que no está en el servidor.
    Absent(Actor),
    Present {
        actor: Actor,
        bot: bool,
        /// El rol más alto de quien modera está por encima.
        outranked: bool,
    },
}

/// Permisos vigentes. Un rol desconocido no concede nada. Quien está en silencio conserva solo
/// la administración.
fn powers(guild: &PartialGuild, moderator: UserId, member: &Member) -> Actor {
    let everyone = RoleId::new(guild.id.get());
    let granted = std::iter::once(&everyone)
        .chain(&member.roles)
        .filter_map(|id| guild.roles.get(id))
        .fold(Permissions::empty(), |all, role| all | role.permissions);
    let silenced = member
        .communication_disabled_until
        .is_some_and(|until| until > Timestamp::now());
    let full = moderator == guild.owner_id || granted.contains(Permissions::ADMINISTRATOR);
    let has = |permission| full || (granted.contains(permission) && !silenced);
    Actor {
        can_time_out: has(Permissions::MODERATE_MEMBERS),
        can_ban: has(Permissions::BAN_MEMBERS),
    }
}

/// Consulta a Discord porque los roles pueden haber cambiado desde que se envió el comando.
pub async fn consult(
    http: &Http,
    guild: GuildId,
    moderator: UserId,
    target: UserId,
) -> serenity::Result<Standing> {
    let details = http.get_guild(guild).await?;
    // No dependen de los roles ni de que Discord encuentre a la persona.
    if target == details.owner_id || target == moderator {
        return Ok(Standing::Protected);
    }
    let member = http.get_member(guild, moderator).await?;
    let actor = powers(&details, moderator, &member);
    match http.get_member(guild, target).await {
        Ok(person) => Ok(Standing::Present {
            actor,
            bot: person.user.bot,
            outranked: outranks(
                &details,
                (moderator, &member.roles),
                (target, &person.roles),
            ),
        }),
        Err(error) if is_not_found(&error, UNKNOWN_MEMBER) => Ok(Standing::Absent(actor)),
        Err(error) => Err(error),
    }
}

/// Devuelve un impedimento para actuar sobre la persona, si existe.
async fn obstacle(
    http: &Http,
    guild: GuildId,
    order: &Order,
    target: UserId,
) -> serenity::Result<Option<&'static str>> {
    if target == order.bot {
        return Ok(Some("No puedo aplicarme esa acción."));
    }
    let refusal = "No podés moderar a esa persona. Su rol más alto iguala o supera al tuyo, o no pude comprobarlo.";
    Ok(match consult(http, guild, order.moderator, target).await? {
        Standing::Protected => Some(refusal),
        // Se puede banear de forma preventiva a quien no está en el servidor.
        Standing::Absent(_) if matches!(order.action, Action::Ban { .. }) => {
            // Un baneo nuevo no reemplaza al vigente, que además puede tener un vencimiento.
            let current = banned(http, guild, target).await?;
            current.is_some().then_some("Esa persona ya está baneada. No cambié nada. Si el baneo tiene un vencimiento, aparece en `/moderacion pendientes`. Al cancelarlo, queda sin fecha de fin.")
        }
        Standing::Absent(_) => Some("Esa persona no está en el servidor."),
        Standing::Present { outranked, .. } => (!outranked).then_some(refusal),
    })
}

/// Mensajes que corresponde borrar. Solo consulta.
async fn recent(
    http: &Http,
    order: &Order,
    amount: u8,
    author: Option<UserId>,
) -> serenity::Result<Vec<MessageId>> {
    let oldest = Timestamp::now().unix_timestamp() - MAX_AGE;
    let recent = GetMessages::new().before(order.before).limit(100);
    let found = order
        .channel
        .messages(http, recent)
        .await?
        .into_iter()
        .filter(|message| {
            !message.pinned
                && message.timestamp.unix_timestamp() > oldest
                && author.is_none_or(|author| message.author.id == author)
        })
        .map(|message| message.id)
        .take(amount.into());
    Ok(found.collect())
}

async fn purge(http: &Http, order: &Order, ids: &[MessageId]) -> serenity::Result<()> {
    let audit = Some(order.audit.as_str());
    match ids {
        [] => {}
        // El borrado en lote exige al menos dos mensajes.
        [id] => http.delete_message(order.channel, *id, audit).await?,
        ids => {
            http.delete_messages(order.channel, &json!({ "messages": ids }), audit)
                .await?;
        }
    }
    Ok(())
}

/// Discord documenta el borrado en el cuerpo del pedido. Serenity 0.12.5 lo envía en la dirección.
pub async fn ban(
    http: &Http,
    guild_id: GuildId,
    user_id: UserId,
    delete_days: i64,
    audit: &str,
) -> serenity::Result<()> {
    let body = json!({ "delete_message_seconds": delete_days * 24 * 60 * 60 });
    let reason = utf8_percent_encode(audit, NON_ALPHANUMERIC).to_string();
    let reason =
        HeaderValue::try_from(reason).map_err(|_| serenity::Error::Other("Motivo inválido."))?;
    let mut headers = HeaderMap::new();
    headers.insert("x-audit-log-reason", reason);
    let request = Request::new(Route::GuildBan { guild_id, user_id }, LightMethod::Put)
        .headers(Some(headers))
        .body(Some(body.to_string().into_bytes()));
    http.request(request).await.map(|_| ())
}

/// Baneo vigente. `None` solo si Discord confirmó que no existe.
pub async fn banned(
    http: &Http,
    guild_id: GuildId,
    user_id: UserId,
) -> serenity::Result<Option<Ban>> {
    let request = Request::new(Route::GuildBan { guild_id, user_id }, LightMethod::Get);
    match http.fire(request).await {
        Ok(ban) => Ok(Some(ban)),
        Err(error) if is_not_found(&error, UNKNOWN_BAN) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Agrega al motivo de un baneo el pedido que lo originó. Permite reconocerlo después.
pub fn mark(audit: &str, event: u64) -> String {
    format!("{audit} [cum:{event}]")
}

/// Marca final de un motivo. Lo que alguien escriba antes no la reemplaza.
pub fn marker(reason: &str) -> Option<u64> {
    let (_, id) = reason.strip_suffix(']')?.rsplit_once(" [cum:")?;
    let marker = id.parse().ok()?;
    // Solo la forma que escribe el bot, sin signo ni ceros adelante.
    (marker != 0 && id == format!("{marker}")).then_some(marker)
}

/// Discord respondió que la persona no estaba baneada.
pub fn not_banned(error: &serenity::Error) -> bool {
    is_not_found(error, UNKNOWN_BAN)
}

async fn carry_out(
    http: &Http,
    guild: GuildId,
    order: &Order,
    history: Option<&HistoryStore>,
) -> serenity::Result<String> {
    if let Action::Timeout { user, .. }
    | Action::EndTimeout { user }
    | Action::Kick { user }
    | Action::Ban { user, .. } = order.action
        && let Some(text) = obstacle(http, guild, order, user).await?
    {
        return Ok(text.into());
    }
    let messages = match order.action {
        Action::Purge { amount, author } => {
            let found = recent(http, order, amount, author).await?;
            if found.is_empty() {
                return Ok("No encontré mensajes recientes para borrar.".into());
            }
            found
        }
        _ => Vec::new(),
    };
    recorded(http, order, history, perform(http, guild, order, &messages)).await
}

/// Borra mensajes que la persona ya revisó y anota el caso, igual que `/limpiar`.
pub async fn erase(
    http: &Http,
    guild: GuildId,
    command: &CommandInteraction,
    history: Option<&HistoryStore>,
    author: Option<UserId>,
    messages: &[MessageId],
) -> serenity::Result<String> {
    let order = Order {
        action: Action::Purge {
            amount: u8::try_from(messages.len())
                .map_err(|_| serenity::Error::Other("Demasiados mensajes."))?,
            author,
        },
        audit: format!(
            "{} ({}): purga revisada",
            command.user.name, command.user.id
        ),
        moderator: command.user.id,
        bot: UserId::new(command.application_id.get()),
        channel: command.channel_id,
        before: MessageId::new(command.id.get()),
    };
    let deletion = limited(perform(http, guild, &order, messages));
    recorded(http, &order, history, deletion).await
}

/// Hace la acción. Si el registro está activo, la anota antes y completa el resultado después.
async fn recorded(
    http: &Http,
    order: &Order,
    history: Option<&HistoryStore>,
    action: impl Future<Output = serenity::Result<(String, bool)>>,
) -> serenity::Result<String> {
    let Some(history) = history else {
        return action.await.map(|(text, _)| text);
    };
    // Primero se anota. Si el proceso se corta, queda un caso para revisar.
    let case = match reserve(history, order).await {
        Ok(case) => case,
        Err(reason) => return Ok(reason),
    };
    let result = action.await;
    let Some(case) = case else {
        return result.map(|(text, _)| text);
    };
    let outcome = match &result {
        Ok((_, true)) => Outcome::Done,
        Ok((_, false)) => Outcome::Failed,
        Err(error) if refused(error) => Outcome::Failed,
        Err(_) => Outcome::Uncertain,
    };
    let saved = history.force(|h| h.settle(case, outcome)).await;
    record::announce(http, history, case, Timestamp::now().unix_timestamp()).await;
    let text = result.map_or_else(explain, |(text, _)| text);
    let next = match (saved, outcome) {
        (Err(_), _) => {
            "No pude guardar el resultado en el historial. Voy a reintentarlo. No repitas la acción.".into()
        }
        (Ok(()), Outcome::Done) => format!("Indicá el motivo con `/caso motivo caso:{case}`."),
        (Ok(()), Outcome::Uncertain) => format!(
            "Cuando compruebes qué pasó, anotalo con `/caso rectificar caso:{case}`."
        ),
        _ => "Quedó anotada como rechazada.".into(),
    };
    Ok(format!("{text}\nCaso `{case}`. {next}"))
}

/// Discord respondió que no. Ante cualquier otro error, la acción pudo haber ocurrido.
pub fn refused(error: &serenity::Error) -> bool {
    matches!(error, serenity::Error::Http(http)
        if http.status_code().is_some_and(|status| status.is_client_error()))
}

/// Anota la acción antes de hacerla. `None` si no corresponde guardarla. El error es para la
/// persona e impide actuar.
async fn reserve(history: &HistoryStore, order: &Order) -> Result<Option<u32>, String> {
    let (kind, target) = match order.action {
        Action::Timeout { user, .. } => (Kind::Timeout, Some(user)),
        Action::EndTimeout { user } => (Kind::EndTimeout, Some(user)),
        Action::Kick { user } => (Kind::Kick, Some(user)),
        Action::Ban { user, .. } => (Kind::Ban, Some(user)),
        Action::Unban { user } => (Kind::Unban, Some(user)),
        Action::Purge { author, .. } => (Kind::Purge, author),
    };
    let act = Act {
        event: order.before.get(),
        kind,
        target: target.map(UserId::get),
        author: order.moderator.get(),
        channel: order.channel.get(),
        at: Timestamp::now().unix_timestamp(),
    };
    let reserved = history.change(|h| h.reserve(act, Reason::Unspecified));
    let problem = match reserved.await {
        Ok(Ok(Reserved::Skipped)) => return Ok(None),
        Ok(Ok(Reserved::New(id))) => return Ok(Some(id)),
        Ok(Ok(Reserved::Repeated(id))) => {
            return Err(format!(
                "Ese pedido ya tiene el caso `{id}`. No repetí la acción."
            ));
        }
        Ok(Err(Error::Full)) => {
            "El historial está lleno y no tiene casos resueltos para reemplazar."
        }
        Ok(Err(_)) => "La hora del equipo del bot es incorrecta.",
        Err(error) => error,
    };
    Err(format!(
        "**No hice la acción, porque no pude anotarla en el historial.**\n{problem}\nPara moderar igual, pausá el registro con `/registro pausar` o usá las herramientas de Discord."
    ))
}

/// Pide la acción a Discord. El segundo valor indica si tuvo efecto.
async fn perform(
    http: &Http,
    guild: GuildId,
    order: &Order,
    messages: &[MessageId],
) -> serenity::Result<(String, bool)> {
    let audit = Some(order.audit.as_str());
    let text = match order.action {
        Action::Timeout { user, minutes } => {
            let until = Timestamp::now().unix_timestamp() + minutes * 60;
            let time = Timestamp::from_unix_timestamp(until)
                .map_err(|_| serenity::Error::Other("Fecha fuera de rango."))?;
            let change = EditMember::new().disable_communication_until_datetime(time);
            http.edit_member(guild, user, &change, audit).await?;
            format!("Silenciaste a <@{user}> hasta <t:{until}:f>.")
        }
        Action::EndTimeout { user } => {
            let change = EditMember::new().enable_communication();
            http.edit_member(guild, user, &change, audit).await?;
            format!("Le quitaste el silencio a <@{user}>.")
        }
        Action::Kick { user } => {
            http.kick_member(guild, user, audit).await?;
            format!("Expulsaste a <@{user}>.")
        }
        Action::Ban { user, delete_days } => {
            let audit = mark(&order.audit, order.before.get());
            ban(http, guild, user, delete_days, &audit).await?;
            format!("Baneaste a <@{user}>.")
        }
        Action::Unban { user } => match http.remove_ban(guild, user, audit).await {
            Err(error) if not_banned(&error) => {
                return Ok(("Esa persona no está baneada.".into(), false));
            }
            result => {
                result?;
                format!("<@{user}> ya puede volver a entrar.")
            }
        },
        Action::Purge { .. } => {
            purge(http, order, messages).await?;
            match messages.len() {
                1 => "Borraste 1 mensaje.".into(),
                count => format!("Borraste {count} mensajes."),
            }
        }
    };
    Ok((text, true))
}

pub async fn run(
    http: &Http,
    command: &CommandInteraction,
    guild: GuildId,
    history: Option<&HistoryStore>,
) -> serenity::Result<String> {
    match parse(command) {
        Some(order) => carry_out(http, guild, &order, history).await,
        None => Ok("Revisá los datos del comando.".into()),
    }
}
