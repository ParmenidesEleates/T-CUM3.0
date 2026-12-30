// SPDX-License-Identifier: AGPL-3.0-only
//! Ejecuta acciones ya autorizadas por la aplicación. No guarda datos ni registra a quién afectan.
//! Discord limita al bot según sus roles, pero no a quien lo usa: esa jerarquía se comprueba acá.
use std::time::Duration;

use hyper::header::{HeaderMap, HeaderValue};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::json;
use serenity::all::{
    ChannelId, CommandInteraction, CommandOptionType, CreateAllowedMentions, CreateCommandOption,
    EditInteractionResponse, EditMember, GetMessages, GuildId, Http, MessageId, PartialGuild,
    ResolvedValue, RoleId, StatusCode, Timestamp, UserId,
};
use serenity::http::{LightMethod, Request, Route};
use tokio::time::timeout;

use crate::{Mode, report, translate};

#[cfg(test)]
mod tests;

const MAX_REASON: u16 = 300;
const MAX_MINUTES: i64 = 28 * 24 * 60;
/// Discord no borra en lote mensajes de 14 días o más. Se deja una hora de margen.
const MAX_AGE: i64 = (14 * 24 - 1) * 60 * 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Timeout {
        user: UserId,
        minutes: i64,
    },
    EndTimeout {
        user: UserId,
    },
    Kick {
        user: UserId,
    },
    Ban {
        user: UserId,
        delete_days: u8,
    },
    Unban {
        user: UserId,
    },
    Purge {
        amount: usize,
        author: Option<UserId>,
    },
}

struct Order {
    action: Action,
    /// Texto para el registro de auditoría de Discord.
    audit: String,
    moderator: UserId,
    moderator_roles: Vec<RoleId>,
    bot: UserId,
    channel: ChannelId,
    /// Los identificadores crecen con el tiempo. Limita la limpieza a mensajes anteriores.
    before: MessageId,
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
            CreateCommandOption::new(CommandOptionType::Integer, "tiempo", "Duración.")
                .required(true)
                .add_int_choice("5 minutos", 5)
                .add_int_choice("10 minutos", 10)
                .add_int_choice("1 hora", 60)
                .add_int_choice("1 día", 24 * 60)
                .add_int_choice("1 semana", 7 * 24 * 60)
                .add_int_choice("28 días", 28 * 24 * 60),
            reason,
        ],
        "desilenciar" => vec![user("A quién quitarle el silencio."), reason],
        "expulsar" => vec![user("A quién expulsar."), reason],
        "banear" => vec![
            user("A quién banear. También acepta un ID."),
            reason,
            CreateCommandOption::new(
                CommandOptionType::Integer,
                "borrar",
                "Mensajes recientes de esa persona que se borran.",
            )
            .add_int_choice("Ninguno", 0)
            .add_int_choice("Último día", 1)
            .add_int_choice("Última semana", 7),
        ],
        "desbanear" => vec![user("ID de la persona baneada."), reason],
        "limpiar" => vec![
            CreateCommandOption::new(
                CommandOptionType::Integer,
                "cantidad",
                "Cuántos mensajes borrar, de 1 a 100.",
            )
            .required(true)
            .min_int_value(1)
            .max_int_value(100),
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

fn parse(command: &CommandInteraction) -> Option<Order> {
    let (mut user, mut number, mut reason) = (None, None, "");
    for option in command.data.options() {
        match (option.name, option.value) {
            ("persona", ResolvedValue::User(target, _)) => user = Some(target.id),
            ("tiempo" | "borrar" | "cantidad", ResolvedValue::Integer(value)) => {
                number = Some(value);
            }
            ("motivo", ResolvedValue::String(text)) => reason = text,
            _ => return None,
        }
    }
    if reason.chars().count() > MAX_REASON.into() {
        return None;
    }
    let action = match command.data.name.as_str() {
        "silenciar" => Action::Timeout {
            user: user?,
            minutes: number.filter(|value| (1..=MAX_MINUTES).contains(value))?,
        },
        "desilenciar" => Action::EndTimeout { user: user? },
        "expulsar" => Action::Kick { user: user? },
        "banear" => Action::Ban {
            user: user?,
            delete_days: u8::try_from(number.unwrap_or(0))
                .ok()
                .filter(|days| *days <= 7)?,
        },
        "desbanear" => Action::Unban { user: user? },
        "limpiar" => Action::Purge {
            amount: usize::try_from(number?)
                .ok()
                .filter(|amount| (1..=100).contains(amount))?,
            author: user,
        },
        _ => return None,
    };
    let reason = match reason.trim() {
        "" => "sin motivo",
        text => text,
    };
    Some(Order {
        action,
        audit: format!("{} ({}): {reason}", command.user.name, command.user.id),
        moderator: command.user.id,
        moderator_roles: command.member.as_ref()?.roles.clone(),
        bot: UserId::new(command.application_id.get()),
        channel: command.channel_id,
        before: MessageId::new(command.id.get()),
    })
}

fn outranks(
    guild: &PartialGuild,
    (actor, actor_roles): (UserId, &[RoleId]),
    (target, target_roles): (UserId, &[RoleId]),
) -> bool {
    let highest = |roles: &[RoleId]| roles.iter().filter_map(|id| guild.roles.get(id)).max();
    if target == guild.owner_id || target == actor {
        return false;
    }
    actor == guild.owner_id || highest(actor_roles) > highest(target_roles)
}

fn is_not_found(error: &serenity::Error) -> bool {
    matches!(error, serenity::Error::Http(http) if http.status_code() == Some(StatusCode::NOT_FOUND))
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
    let details = http.get_guild(guild).await?;
    // Se consulta a Discord para no depender de los datos que trae el comando.
    let roles = match http.get_member(guild, target).await {
        Ok(member) => member.roles,
        Err(error) if is_not_found(&error) => {
            // Se puede banear de forma preventiva a quien no está en el servidor.
            return Ok((!matches!(order.action, Action::Ban { .. }))
                .then_some("Esa persona no está en el servidor."));
        }
        Err(error) => return Err(error),
    };
    let allowed = outranks(
        &details,
        (order.moderator, &order.moderator_roles),
        (target, &roles),
    );
    Ok((!allowed)
        .then_some("No podés moderar a esa persona. Su rol más alto iguala o supera al tuyo."))
}

async fn purge(
    http: &Http,
    order: &Order,
    amount: usize,
    author: Option<UserId>,
) -> serenity::Result<usize> {
    let oldest = Timestamp::now().unix_timestamp() - MAX_AGE;
    let recent = GetMessages::new().before(order.before).limit(100);
    let ids: Vec<MessageId> = order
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
        .take(amount)
        .collect();
    let audit = Some(order.audit.as_str());
    match ids.as_slice() {
        [] => {}
        // El borrado en lote exige al menos dos mensajes.
        [id] => http.delete_message(order.channel, *id, audit).await?,
        ids => {
            http.delete_messages(order.channel, &json!({ "messages": ids }), audit)
                .await?;
        }
    }
    Ok(ids.len())
}

/// Discord documenta el borrado en el cuerpo del pedido. Serenity 0.12.5 lo envía en la dirección.
async fn ban(
    http: &Http,
    guild_id: GuildId,
    user_id: UserId,
    delete_days: u8,
    audit: &str,
) -> serenity::Result<()> {
    let body = json!({ "delete_message_seconds": u32::from(delete_days) * 24 * 60 * 60 });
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

async fn carry_out(http: &Http, guild: GuildId, order: &Order) -> serenity::Result<String> {
    let audit = Some(order.audit.as_str());
    if let Action::Timeout { user, .. }
    | Action::EndTimeout { user }
    | Action::Kick { user }
    | Action::Ban { user, .. } = order.action
        && let Some(text) = obstacle(http, guild, order, user).await?
    {
        return Ok(text.into());
    }
    Ok(match order.action {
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
            ban(http, guild, user, delete_days, &order.audit).await?;
            format!("Baneaste a <@{user}>.")
        }
        Action::Unban { user } => match http.remove_ban(guild, user, audit).await {
            Err(error) if is_not_found(&error) => "Esa persona no está baneada.".into(),
            result => {
                result?;
                format!("<@{user}> ya puede volver a entrar.")
            }
        },
        Action::Purge { amount, author } => match purge(http, order, amount, author).await? {
            0 => "No encontré mensajes recientes para borrar.".into(),
            1 => "Borraste 1 mensaje.".into(),
            count => format!("Borraste {count} mensajes."),
        },
    })
}

fn explain(error: serenity::Error) -> String {
    let forbidden = matches!(&error, serenity::Error::Http(http)
        if http.status_code() == Some(StatusCode::FORBIDDEN));
    report("moderar", error);
    if forbidden {
        "Discord no me lo permitió. Revisá que mi rol tenga el permiso y esté por encima del rol de esa persona."
    } else {
        "No pude confirmar la acción. Revisá el registro de auditoría antes de repetirla."
    }
    .into()
}

pub async fn handle(http: &Http, command: &CommandInteraction, guild: GuildId, mode: &Mode) {
    // Sin este aviso Discord muestra un error a los tres segundos. Si falla, no se actúa.
    let deferred = command.defer_ephemeral(http);
    match timeout(Duration::from_millis(2500), deferred).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => return report("responder a la interacción", error),
        Err(_) => return eprintln!("Se agotó el plazo local de respuesta."),
    }
    let text = match parse(command) {
        Some(order) => carry_out(http, guild, &order).await.unwrap_or_else(explain),
        None => "Revisá los datos del comando.".into(),
    };
    let edit = EditInteractionResponse::new()
        .content(translate::with_footer(text, mode))
        .allowed_mentions(CreateAllowedMentions::new());
    if let Err(error) = command.edit_response(http, edit).await {
        report("informar el resultado", error);
    }
}
