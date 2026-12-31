// SPDX-License-Identifier: AGPL-3.0-only
//! Casos de soporte. Traduce comandos y respuestas privadas. No guarda ni registra datos.
use bot_application::{
    community::visible_key,
    support::{
        Actor, Error, MAX_CASES, MAX_NOTES, MAX_TEXT, Note, PAGE_SIZE, RETENTION_SECONDS, Request,
        Response, Scope, Summary,
    },
};
use serenity::all::{
    CommandDataOption, CommandDataOptionValue, CommandInteraction, CommandOptionType,
    CreateCommandOption, InteractionId, Timestamp,
};

use crate::cases::CaseStore;

#[cfg(test)]
mod tests;

const LIST_PAGES: usize = MAX_CASES.div_ceil(PAGE_SIZE);
const RETENTION_DAYS: i64 = RETENTION_SECONDS / 86_400;
/// Cifras del mayor identificador posible.
const ID_LENGTH: u16 = 20;
const INVALID: &str = "Revisá los datos del comando.";

const fn command_name(scope: Scope) -> &'static str {
    match scope {
        Scope::Personal => "ticket",
        Scope::Staff => "soporte",
    }
}

/// El pedido activa o pausa el servicio, en lugar de atender un caso.
pub fn switches(command: &CommandInteraction) -> bool {
    let action = command.data.options.first();
    command.data.name == command_name(Scope::Staff)
        && action.is_some_and(|a| matches!(a.name.as_str(), "activar" | "desactivar"))
}

pub fn options(scope: Scope) -> Vec<CreateCommandOption> {
    use CommandOptionType::{Boolean, Integer, String as Text, SubCommand};
    let action =
        |name: &str, description: &str| CreateCommandOption::new(SubCommand, name, description);
    let page = |max: usize, description: &str| {
        CreateCommandOption::new(Integer, "pagina", description)
            .min_int_value(1)
            .max_int_value(max as u64)
    };
    let id = || {
        CreateCommandOption::new(Text, "id", "El número de caso que muestra la lista.")
            .max_length(ID_LENGTH)
            .required(true)
    };
    let message = |description: &str| {
        CreateCommandOption::new(Text, "mensaje", description)
            .max_length(MAX_TEXT as u16)
            .required(true)
    };
    let list = || page(LIST_PAGES, "Página de la lista.");
    let note = || page(MAX_NOTES, "Número de mensaje. Si no elegís, el último.");
    match scope {
        Scope::Personal => vec![
            action("abrir", "Pedí ayuda en privado al equipo del servidor.").add_sub_option(
                message(
                    "Lo leen vos y el equipo de soporte del servidor. No escribas contraseñas.",
                ),
            ),
            action("listar", "Consultá tus casos y sus números.").add_sub_option(list()),
            action("ver", "Leé un mensaje de tu caso.")
                .add_sub_option(id())
                .add_sub_option(note()),
            action("responder", "Agregá un mensaje a tu caso abierto.")
                .add_sub_option(id())
                .add_sub_option(message(
                    "Lo lee también el equipo. No escribas contraseñas.",
                )),
            action("cerrar", "Cerrá tu caso. No admite más mensajes.").add_sub_option(id()),
            action("borrar", "Borrá tu caso con todos sus mensajes.")
                .add_sub_option(id())
                .add_sub_option(
                    CreateCommandOption::new(
                        Boolean,
                        "confirmar",
                        "Elegí True para borrarlo. No se puede deshacer.",
                    )
                    .required(true),
                ),
        ],
        Scope::Staff => vec![
            action("activar", "Permití que los miembros abran casos."),
            action("desactivar", "Pausá los casos y las respuestas nuevas."),
            action("pendientes", "Consultá los casos abiertos, sin sus textos.")
                .add_sub_option(list()),
            action("ver", "Leé un mensaje de un caso.")
                .add_sub_option(id())
                .add_sub_option(note()),
            action("responder", "Respondé un caso abierto.")
                .add_sub_option(id())
                .add_sub_option(message(
                    "Lo leen la persona que abrió el caso y todo el equipo.",
                )),
            action("cerrar", "Cerrá un caso. No admite más mensajes.").add_sub_option(id()),
        ],
    }
}

/// Solo la forma que muestran las listas, sin signo ni ceros adelante.
fn parse_id(text: &str) -> Option<InteractionId> {
    let id: u64 = text.parse().ok()?;
    (id != 0 && id.to_string() == text).then(|| InteractionId::new(id))
}

fn parse_page(value: i64, max: usize) -> Option<usize> {
    let page = usize::try_from(value).ok()?;
    (1..=max).contains(&page).then_some(page)
}

/// Acepta solo lo que ofrece el registro. Una opción repetida o ajena anula el pedido.
fn parse(command: &CommandInteraction, scope: Scope) -> Option<Request<InteractionId>> {
    use CommandDataOptionValue::{Boolean, Integer, String as Text, SubCommand};
    let [CommandDataOption { name, value, .. }] = command.data.options.as_slice() else {
        return None;
    };
    let SubCommand(values) = value else {
        return None;
    };
    if command.data.name != command_name(scope) {
        return None;
    }
    let (mut id, mut page, mut message, mut confirmed) = (None, None, None, None);
    for option in values {
        let repeated = match (option.name.as_str(), &option.value) {
            ("id", Text(value)) => id.replace(parse_id(value)?).is_some(),
            ("pagina", Integer(value)) => page.replace(*value).is_some(),
            ("mensaje", Text(value)) => message.replace(value.clone()).is_some(),
            ("confirmar", Boolean(value)) => confirmed.replace(*value).is_some(),
            _ => return None,
        };
        if repeated {
            return None;
        }
    }
    let list = |page: Option<i64>| parse_page(page.unwrap_or(1), LIST_PAGES).map(Request::List);
    // Cada acción enumera todas las opciones, también las que no admite.
    match (scope, name.as_str(), id, page, message, confirmed) {
        (Scope::Personal, "abrir", None, None, Some(text), None) => Some(Request::Open(text)),
        (Scope::Personal, "listar", None, page, None, None)
        | (Scope::Staff, "pendientes", None, page, None, None) => list(page),
        (_, "ver", Some(id), page, None, None) => {
            let page = match page {
                Some(page) => Some(parse_page(page, MAX_NOTES)?),
                None => None,
            };
            Some(Request::Read { id, page })
        }
        (_, "responder", Some(id), None, Some(text), None) => Some(Request::Reply { id, text }),
        (_, "cerrar", Some(id), None, None, None) => Some(Request::Close(id)),
        (Scope::Personal, "borrar", Some(id), None, None, Some(confirmed)) => {
            Some(Request::Delete { id, confirmed })
        }
        (Scope::Staff, "activar", None, None, None, None) => Some(Request::Enable(true)),
        (Scope::Staff, "desactivar", None, None, None, None) => Some(Request::Enable(false)),
        _ => None,
    }
}

/// Muestra el texto entero dentro de un bloque de código. Así Discord no interpreta enlaces,
/// menciones ni formato, y el mensaje no puede imitar los renglones del bot.
fn quote(text: &str) -> String {
    // Un separador invisible impide que el texto cierre el bloque.
    let text = text.replace("``", "`\u{200b}`");
    let text: String = text
        .chars()
        .map(|c| match c {
            '\n' => c,
            // Podrían ocultar o invertir parte del texto. Se nota que había algo.
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => '\u{fffd}',
            c if c.is_control() => '\u{fffd}',
            c => c,
        })
        .collect();
    format!("```\n{text}\n```")
}

fn state(closed: bool) -> &'static str {
    if closed { "cerrado" } else { "abierto" }
}

fn messages(count: usize) -> String {
    match count {
        1 => "1 mensaje".into(),
        count => format!("{count} mensajes"),
    }
}

/// Una línea sin extractos ni identidades.
fn summarize(item: &Summary<InteractionId>, scope: Scope) -> String {
    let turn = match (item.closed, item.last_from, scope) {
        (true, ..) => "cerrado",
        (_, Scope::Personal, Scope::Staff) => "falta responder",
        (_, Scope::Staff, Scope::Staff) => "espera a la persona",
        (_, Scope::Personal, Scope::Personal) => "espera al equipo",
        (_, Scope::Staff, Scope::Personal) => "tenés una respuesta",
    };
    let count = messages(item.count);
    format!("`{}` · <t:{}:R> · {count} · {turn}", item.id, item.opened)
}

fn list(items: &[Summary<InteractionId>], page: usize, pages: usize, scope: Scope) -> String {
    let (title, empty) = match scope {
        Scope::Personal => ("Tus casos", "No tenés casos guardados."),
        Scope::Staff => ("Casos abiertos", "No hay casos abiertos."),
    };
    if items.is_empty() {
        return empty.into();
    }
    let mut text = format!("**{title}** · página {page} de {pages}");
    for item in items {
        text.push('\n');
        text.push_str(&summarize(item, scope));
    }
    let name = command_name(scope);
    text.push_str(&format!(
        "\nPara leer uno, usá `/{name} ver` con su número."
    ));
    text
}

fn read(
    case: &Summary<InteractionId>,
    page: usize,
    note: &Note<InteractionId>,
    scope: Scope,
) -> String {
    let from = match (note.from, scope) {
        (Scope::Staff, _) => "Equipo",
        (Scope::Personal, Scope::Personal) => "Vos",
        (Scope::Personal, Scope::Staff) => "Quien abrió el caso",
    };
    format!(
        "**Caso** `{}` · {} · mensaje {page} de {}\n**{from}** · <t:{}:f>\n{}",
        case.id,
        state(case.closed),
        case.count,
        note.at,
        quote(&note.text)
    )
}

fn describe(response: &Response<InteractionId>, page: usize, scope: Scope) -> String {
    match response {
        Response::Enabled(true) => "Soporte activado. Los miembros pueden usar `/ticket abrir`. Revisá `/soporte pendientes` seguido, porque el bot no avisa cuando llega un caso.".into(),
        Response::Enabled(false) => "Soporte en pausa. No se abren casos ni se agregan mensajes. Los guardados se pueden leer y cerrar, y cada persona puede borrar los suyos.".into(),
        Response::Opened(id) => format!(
            "Abriste el caso `{id}`. Lo leen quienes tengan **Gestionar servidor** y quienes la administración autorice. También puede acceder quien controla el equipo del bot.\nEl bot no avisa cuando responden. Consultalo con `/ticket ver`. Se borra a los {RETENTION_DAYS} días."
        ),
        Response::Listed { items, pages } => list(items, page, *pages, scope),
        Response::Read { case, page, note } => read(case, *page, note, scope),
        Response::Replied => match scope {
            Scope::Personal => "Agregaste el mensaje a tu caso.".into(),
            Scope::Staff => "Guardé la respuesta. La persona la ve cuando consulta su caso.".into(),
        },
        Response::Closed => "Cerraste el caso. No admite más mensajes y se puede seguir leyendo hasta que venza o se borre.".into(),
        Response::Deleted => "Borraste el caso con todos sus mensajes.".into(),
    }
}

fn explain(error: Error, scope: Scope) -> String {
    match error {
        Error::Disabled => match scope {
            Scope::Personal => "El soporte no recibe mensajes en este momento. Podés leer, cerrar y borrar tus casos.".into(),
            Scope::Staff => "El soporte está en pausa. Para responder, usá `/soporte activar`.".into(),
        },
        // La misma respuesta para un número inexistente y para un caso ajeno.
        Error::NotFound => "No encontré ese caso. Revisá el número en la lista.".into(),
        Error::Closed => "Ese caso ya está cerrado.".into(),
        Error::Unconfirmed => {
            "No borré nada. Para borrar el caso, elegí `True` en `confirmar`.".into()
        }
        Error::InvalidText => format!(
            "Escribí un mensaje de hasta {MAX_TEXT} unidades UTF-16. Muchos emojis ocupan dos o más. No guardé nada."
        ),
        Error::InvalidPage => "Esa página no existe.".into(),
        Error::Pending => {
            "Ya tenés un caso abierto. Buscalo con `/ticket listar` y seguilo o cerralo.".into()
        }
        Error::Full => format!(
            "El servidor llegó a {MAX_CASES} casos guardados, el máximo. Avisale a la administración. No guardé nada."
        ),
        Error::ThreadFull => format!(
            "El caso llegó a {MAX_NOTES} mensajes, el máximo. Se puede leer y cerrar. No guardé nada."
        ),
        Error::Duplicate => "Ese pedido ya está guardado.".into(),
        Error::Forbidden => INVALID.into(),
        Error::InvalidTime | Error::Corrupt => FAILED.into(),
    }
}

/// No revela el motivo, que solo le sirve a quien administra el equipo.
const FAILED: &str = "No pude completar el pedido. Los casos guardados pueden seguir como estaban. Volvé a consultarlos antes de repetirlo.";

async fn respond(
    command: &CommandInteraction,
    scope: Scope,
    store: &CaseStore,
    now: i64,
) -> String {
    let (Some(guild), Some(request)) = (command.guild_id, parse(command, scope)) else {
        return INVALID.into();
    };
    let page = match &request {
        // Si solo tiene caracteres invisibles, nadie podría leerlo.
        Request::Open(text) | Request::Reply { text, .. } if visible_key(text).is_none() => {
            return explain(Error::InvalidText, scope);
        }
        Request::List(page) => *page,
        _ => 1,
    };
    // La identidad viene de Discord. Ninguna opción puede cambiarla.
    let actor = match scope {
        Scope::Personal => Actor::Member(command.user.id),
        Scope::Staff => Actor::Staff,
    };
    match store.handle(guild, actor, command.id, now, request).await {
        Ok(Ok(response)) => describe(&response, page, scope),
        Ok(Err(error)) => explain(error, scope),
        Err(reason) => {
            eprintln!("{reason}");
            FAILED.into()
        }
    }
}

/// Atiende un pedido ya autorizado. La respuesta es para mostrar en privado.
pub async fn run(command: &CommandInteraction, scope: Scope, store: &CaseStore) -> String {
    respond(command, scope, store, Timestamp::now().unix_timestamp()).await
}
