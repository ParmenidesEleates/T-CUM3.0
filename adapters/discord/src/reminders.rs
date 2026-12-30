// SPDX-License-Identifier: AGPL-3.0-only
//! Avisos programados en un canal. Se guardan con los ajustes del servidor.
use std::{convert::Infallible, sync::Arc, time::Duration};

use bot_application::{
    community::clean,
    modules::Module,
    schedule::{self, Reminder, ScheduleAction, ScheduleError},
};
use serenity::all::{
    ChannelId, ChannelType, CommandDataOption, CommandDataOptionValue, CommandInteraction,
    CommandOptionType, CreateAllowedMentions, CreateCommandOption, CreateMessage, Http,
    InteractionId, Nonce, Permissions, Timestamp,
};
use tokio::time::{sleep, timeout};

use crate::{
    dispatch::Dispatches,
    report,
    settings::{Settings, Store},
};

#[cfg(test)]
mod tests;

const PER_PAGE: usize = 5;
const MAX_PAGE: usize = schedule::MAX_PENDING.div_ceil(PER_PAGE);
/// Una página completa entra en una respuesta con el pie más largo.
const PREVIEW: usize = 80;
/// Cada cuánto se buscan avisos vencidos.
const INTERVAL: Duration = Duration::from_secs(15);
/// Plazo para publicar un aviso.
const LIMIT: Duration = Duration::from_secs(30);

const INVALID: &str = "Revisá los datos del comando.";

type Notice = Reminder<InteractionId, ChannelId>;

pub fn options(action: ScheduleAction) -> Vec<CreateCommandOption> {
    use CommandOptionType::{Integer, String as Text, SubCommand};
    match action {
        ScheduleAction::Create => vec![
            CreateCommandOption::new(
                Integer,
                "minutos",
                "Cuánto falta, de 1 a 43200 minutos. Un día son 1440.",
            )
            .min_int_value(1)
            .max_int_value(schedule::MAX_MINUTES as u64)
            .required(true),
            CreateCommandOption::new(Text, "texto", "Qué publicar en este canal.")
                .max_length(schedule::MAX_TEXT as u16)
                .required(true),
        ],
        ScheduleAction::Agenda => vec![
            CreateCommandOption::new(
                SubCommand,
                "ver",
                "Consultá los avisos pendientes de este canal.",
            )
            .add_sub_option(
                CreateCommandOption::new(Integer, "pagina", "Página de la lista.")
                    .min_int_value(1)
                    .max_int_value(MAX_PAGE as u64),
            ),
            CreateCommandOption::new(
                SubCommand,
                "cancelar",
                "Cancelá un aviso pendiente de este canal.",
            )
            .add_sub_option(
                CreateCommandOption::new(Text, "id", "El ID que muestra la agenda.")
                    .max_length(20)
                    .required(true),
            ),
        ],
    }
}

enum Request<'a> {
    Create { minutes: i64, text: &'a str },
    Show { page: usize },
    Cancel(InteractionId),
}

/// Acepta solo lo que ofrece el registro. Una opción repetida o ajena anula el pedido.
fn parse(options: &[CommandDataOption], action: ScheduleAction) -> Option<Request<'_>> {
    use CommandDataOptionValue::{Integer, String as Text, SubCommand};
    if action == ScheduleAction::Create {
        let (mut minutes, mut text) = (None, None);
        for option in options {
            match (option.name.as_str(), &option.value) {
                ("minutos", Integer(value)) if minutes.is_none() => minutes = Some(*value),
                ("texto", Text(value)) if text.is_none() => text = Some(value),
                _ => return None,
            }
        }
        return Some(Request::Create {
            minutes: minutes?,
            text: text?,
        });
    }
    let [option] = options else {
        return None;
    };
    let SubCommand(values) = &option.value else {
        return None;
    };
    match (option.name.as_str(), values.as_slice()) {
        ("ver", []) => Some(Request::Show { page: 1 }),
        ("ver", [value]) if value.name == "pagina" => match value.value {
            Integer(page) => usize::try_from(page)
                .ok()
                .filter(|page| (1..=MAX_PAGE).contains(page))
                .map(|page| Request::Show { page }),
            _ => None,
        },
        ("cancelar", [value]) if value.name == "id" => {
            let Text(text) = &value.value else {
                return None;
            };
            let id: u64 = text.parse().ok()?;
            // Solo la forma que muestra la agenda, sin signo ni ceros adelante.
            (id != 0 && id.to_string() == *text).then(|| Request::Cancel(InteractionId::new(id)))
        }
        _ => None,
    }
}

/// Discord informa los permisos del bot en el canal del comando. `None` si falta el dato.
fn can_write(command: &CommandInteraction) -> Option<bool> {
    use ChannelType::{NewsThread, PrivateThread, PublicThread};
    let granted = command.app_permissions?;
    let kind = command.channel.as_ref().map(|channel| channel.kind);
    let send = match kind {
        Some(NewsThread | PrivateThread | PublicThread) => Permissions::SEND_MESSAGES_IN_THREADS,
        _ => Permissions::SEND_MESSAGES,
    };
    Some(granted.administrator() || granted.contains(Permissions::VIEW_CHANNEL | send))
}

async fn create(
    command: &CommandInteraction,
    store: &Store,
    now: i64,
    (minutes, text): (i64, &str),
) -> String {
    match can_write(command) {
        Some(true) => {}
        Some(false) => return "No puedo escribir en este canal. Dame permiso para verlo y enviar mensajes. No guardé nada.".into(),
        None => return "No pude comprobar mis permisos en este canal, porque Discord no los informó. No guardé nada. Probá de nuevo.".into(),
    }
    let (id, channel) = (command.id, command.channel_id);
    let saved = store.update(|settings| {
        // La pausa pudo llegar después de la autorización.
        if !settings.modules.enabled(Module::Reminders) {
            return (None, None);
        }
        let mut next = settings.clone();
        let list = Arc::make_mut(&mut next.reminders);
        list.expire(now);
        match list.schedule(id, channel, now, minutes, text) {
            Ok(due) => (Some(next), Some(Ok(due))),
            Err(error) => (None, Some(Err(error))),
        }
    });
    match saved.await {
        Ok(Some(Ok(due))) => format!(
            "Listo. Voy a publicar el aviso en <#{channel}> el <t:{due}:F>.\nID: `{id}`. Para cancelarlo, usá `/agenda cancelar` en este canal."
        ),
        Ok(Some(Err(ScheduleError::InvalidTime))) => format!(
            "Elegí entre 1 y {} minutos, hasta 30 días. No guardé nada.",
            schedule::MAX_MINUTES
        ),
        Ok(Some(Err(ScheduleError::InvalidText))) => format!(
            "Escribí un texto de hasta {} caracteres. Cada emoji cuenta como dos o más. No guardé nada.",
            schedule::MAX_TEXT
        ),
        Ok(Some(Err(ScheduleError::Duplicate))) => "Ese pedido ya está en la agenda.".into(),
        Ok(Some(Err(ScheduleError::Full))) => format!(
            "El servidor ya tiene {} avisos pendientes, el máximo. Cancelá alguno con `/agenda cancelar`.",
            schedule::MAX_PENDING
        ),
        Ok(None) => "Los recordatorios están en pausa en este servidor. No guardé nada.".into(),
        Err(error) => error.into(),
    }
}

/// Una línea sin formato. Un bloque de código abierto ocultaría los avisos siguientes.
fn preview(text: &str) -> String {
    let text = clean(text).unwrap_or_default();
    let (mut output, mut used) = (String::new(), 0);
    for c in text.chars() {
        let escaped = matches!(c, '\\' | '*' | '_' | '~' | '`' | '|' | '<' | '[');
        used += c.len_utf16() + usize::from(escaped);
        if used > PREVIEW {
            output.push('…');
            break;
        }
        if escaped {
            output.push('\\');
        }
        output.push(c);
    }
    output
}

fn show(settings: &Settings, channel: ChannelId, now: i64, page: usize) -> String {
    // Los que pasaron su margen ya no se publican, aunque falte quitarlos del archivo.
    let cutoff = now.saturating_sub(schedule::GRACE_SECONDS);
    let pending: Vec<_> = settings
        .reminders
        .for_channel(&channel)
        .filter(|item| item.due >= cutoff)
        .collect();
    let pages = pending.len().div_ceil(PER_PAGE);
    let Some(items) = pending.chunks(PER_PAGE).nth(page - 1) else {
        return match pages {
            0 => "No hay avisos pendientes en este canal.".into(),
            1 => "La agenda de este canal tiene una sola página.".into(),
            _ => format!("La agenda de este canal tiene {pages} páginas."),
        };
    };
    let mut output = format!("**Avisos de este canal** · página {page} de {pages}");
    for item in items {
        let text = preview(&item.text);
        output.push_str(&format!("\n`{}` · <t:{}:f>\n{text}", item.id, item.due));
    }
    if !settings.modules.enabled(Module::Reminders) {
        output.push_str(
            "\n⚠️ La función está en pausa. Cada aviso se descarta una hora después de su horario.",
        );
    }
    output
}

async fn cancel(store: &Store, channel: ChannelId, id: InteractionId) -> String {
    let saved = store.update(|settings| {
        if !settings
            .reminders
            .for_channel(&channel)
            .any(|item| item.id == id)
        {
            return (None, false);
        }
        let mut next = settings.clone();
        let done = Arc::make_mut(&mut next.reminders).cancel(&channel, &id);
        (Some(next), done)
    });
    match saved.await {
        Ok(true) => format!("Cancelé el aviso `{id}`."),
        Ok(false) => "No hay un aviso pendiente con ese ID en este canal.".into(),
        Err(error) => error.into(),
    }
}

async fn respond(
    command: &CommandInteraction,
    action: ScheduleAction,
    store: &Store,
    now: i64,
) -> String {
    let channel = command.channel_id;
    match parse(&command.data.options, action) {
        Some(Request::Create { minutes, text }) => {
            create(command, store, now, (minutes, text)).await
        }
        Some(Request::Show { page }) => show(&store.get().await, channel, now, page),
        Some(Request::Cancel(id)) => cancel(store, channel, id).await,
        None => INVALID.into(),
    }
}

fn now() -> i64 {
    Timestamp::now().unix_timestamp()
}

pub async fn run(command: &CommandInteraction, action: ScheduleAction, store: &Store) -> String {
    respond(command, action, store, now()).await
}

/// Retira del disco el próximo aviso que corresponde publicar y descarta los atrasados.
async fn claim(store: &Store, now: i64) -> Result<Option<Notice>, &'static str> {
    let decide = |settings: &Settings| {
        let enabled = settings.modules.enabled(Module::Reminders);
        // En pausa solo hay algo que hacer cuando se cumple el margen.
        let ready = if enabled {
            now
        } else {
            now.saturating_sub(schedule::GRACE_SECONDS + 1)
        };
        let first = settings.reminders.entries().first();
        if first.is_none_or(|item| item.due > ready) {
            return (None, None);
        }
        let mut next = settings.clone();
        let item = Arc::make_mut(&mut next.reminders).claim(now, enabled);
        (Some(next), item)
    };
    store.update(decide).await
}

/// El aviso ya no está en la agenda. Ante cualquier error se pierde, para no duplicarlo.
async fn publish(http: &Http, item: Notice, limit: Duration) {
    let message = CreateMessage::new()
        .content(format!("⏰ **Recordatorio**\n{}", item.text))
        .allowed_mentions(CreateAllowedMentions::new())
        // Discord descarta el mensaje si un reintento interno lo repite.
        .nonce(Nonce::String(item.id.to_string()))
        .enforce_nonce(true);
    match timeout(limit, item.channel.send_message(http, message)).await {
        // Discord aceptó el mensaje, aunque la respuesta no se entienda.
        Ok(Ok(_) | Err(serenity::Error::Json(_))) => {}
        Ok(Err(error)) => report("publicar un recordatorio", error),
        Err(_) => eprintln!("Se agotó el plazo para publicar un recordatorio. No lo repito."),
    }
}

/// Publica de a uno todos los avisos vencidos. Se detiene si no puede guardar un retiro
/// o si comenzó el cierre. Lo que no se retiró queda para la próxima sesión.
async fn round(
    http: &Http,
    store: &Store,
    clock: impl Fn() -> i64,
    dispatches: &Dispatches,
) -> Result<(), &'static str> {
    // El permiso cubre un aviso, desde antes del retiro hasta el final del envío.
    while let Some(_permit) = dispatches.begin() {
        let Some(item) = claim(store, clock()).await? else {
            break;
        };
        publish(http, item, LIMIT).await;
    }
    Ok(())
}

/// Revisa la agenda al empezar y cada 15 segundos. Solo termina al descartarla.
pub async fn deliver(http: &Http, store: &Store, dispatches: &Dispatches) -> Infallible {
    let mut failing = false;
    loop {
        let result = round(http, store, now, dispatches).await;
        // Un disco lleno no debe llenar también el registro.
        if let Err(error) = result
            && !failing
        {
            eprintln!("{error} Los recordatorios vencidos quedan en espera.");
        }
        failing = result.is_err();
        sleep(INTERVAL).await;
    }
}
