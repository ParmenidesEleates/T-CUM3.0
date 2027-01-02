// SPDX-License-Identifier: AGPL-3.0-only
//! Casos de soporte. Traduce comandos y respuestas privadas. No guarda ni registra datos.
use bot_application::{
    community::visible_key,
    support::{
        AreaEdit, Author, Case, CheckedHolder, Colleague, Error, MAX_AREAS, MAX_CASES, MAX_NAME,
        MAX_NOTES, MAX_ROLES, MAX_TEMPLATES, MAX_TEXT, MIN_GROUP, Move, Note, Notice, PAGE_SIZE,
        Pace, Place, Priority, Queue, RETENTION_SECONDS, Request, Response, Scope, Stats, Step,
        Summary, Tag,
    },
};
use serenity::all::{
    CommandInteraction, CommandOptionType, CreateAttachment, CreateCommandOption, GuildId, Http,
    InteractionId, Timestamp, UserId,
};

use crate::{
    access_store::AccessStore,
    args::Args,
    attendance,
    cases::{self, CaseStore, priority_key, tag_key},
    visibility::paged,
};

#[cfg(test)]
use bot_application::support::Actor;
#[cfg(test)]
mod tests;

const LIST_PAGES: usize = MAX_CASES.div_ceil(PAGE_SIZE);
const RETENTION_DAYS: i64 = RETENTION_SECONDS / 86_400;
/// Cifras del mayor identificador posible.
const ID_LENGTH: u16 = 20;
const INVALID: &str = "Revisá los datos del comando.";
const AREA_ACTIONS: [&str; 4] = ["agregar", "quitar", "escalado", "borrar"];
const NO_TAG: &str = "ninguna";
/// Movimientos que entran en una respuesta.
const SHOWN_MOVES: usize = 12;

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
    use CommandOptionType::{Boolean, Integer, Role, String as Text, SubCommand, User};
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
    let name = |name: &str, description: &str| {
        CreateCommandOption::new(Text, name, description).max_length(MAX_NAME as u16)
    };
    let person = |description: &str| CreateCommandOption::new(User, "persona", description);
    let choices = |option: CreateCommandOption, keys: &[&str]| {
        let all = keys.iter();
        all.fold(option, |option, key| option.add_string_choice(*key, *key))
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
            action(
                "avisos",
                "Recibí un mensaje directo cuando haya novedades en tu caso abierto.",
            )
            .add_sub_option(
                CreateCommandOption::new(
                    Boolean,
                    "activar",
                    "True para recibirlos, False para apagarlos.",
                )
                .required(true),
            ),
            action(
                "categoria",
                "Elegí o cambiá el área que atiende tu caso abierto.",
            )
            .add_sub_option(name(
                "area",
                "Nombre del área. Si no escribís, te muestro cuáles hay.",
            )),
            action(
                "reabrir",
                "Volvé a abrir un caso cerrado que todavía no venció.",
            )
            .add_sub_option(id()),
            action(
                "valorar",
                "Puntuá la atención de un caso cerrado. Es opcional.",
            )
            .add_sub_option(id())
            .add_sub_option(
                CreateCommandOption::new(
                    Integer,
                    "puntos",
                    "De 1, mala, a 5, muy buena. El equipo solo ve la cantidad a partir de cinco valoraciones.",
                )
                .min_int_value(1)
                .max_int_value(5)
                .required(true),
            ),
            action(
                "descargar",
                "Bajá en privado un archivo con tu conversación.",
            )
            .add_sub_option(id()),
        ],
        Scope::Staff => vec![
            action("activar", "Permití que los miembros abran casos."),
            action("desactivar", "Pausá los casos y las respuestas nuevas."),
            action("pendientes", "Consultá los casos abiertos, sin sus textos.")
                .add_sub_option(list()),
            action("ver", "Leé un mensaje de un caso.")
                .add_sub_option(id())
                .add_sub_option(note())
                .add_sub_option(CreateCommandOption::new(
                    Boolean,
                    "movimientos",
                    "True para ver quién hizo cada cambio, en lugar del mensaje.",
                )),
            action("responder", "Respondé un caso abierto.")
                .add_sub_option(id())
                .add_sub_option(message(
                    "Lo leen la persona que abrió el caso y todo el equipo.",
                )),
            action("cerrar", "Cerrá un caso. No admite más mensajes.").add_sub_option(id()),
            action(
                "colas",
                "Consultá las áreas que atendés. Con Gestionar servidor, configuralas.",
            )
            .add_sub_option(choices(
                CreateCommandOption::new(Text, "accion", "Qué cambiar. Si no elegís, las muestro."),
                &AREA_ACTIONS,
            ))
            .add_sub_option(name("area", "Nombre del área."))
            .add_sub_option(CreateCommandOption::new(
                Role,
                "rol",
                "Rol que atiende el área, o que deja de atenderla.",
            ))
            .add_sub_option(page(MAX_AREAS, "Página de la lista.")),
            action("tomar", "Quedá a cargo de un caso.").add_sub_option(id()),
            action(
                "asignar",
                "Con Gestionar servidor, dale un caso a alguien del equipo.",
            )
            .add_sub_option(id())
            .add_sub_option(person("Quien queda a cargo.").required(true)),
            action(
                "transferir",
                "Pasá un caso a otra persona, a otra área o las dos cosas.",
            )
            .add_sub_option(id())
            .add_sub_option(person("Quien queda a cargo. Tiene que atender el área."))
            .add_sub_option(name("area", "Área que lo recibe. «general» es sin área.")),
            action("prioridad", "Cambiá la prioridad de un caso.")
                .add_sub_option(id())
                .add_sub_option(
                    choices(
                        CreateCommandOption::new(
                            Text,
                            "nivel",
                            "Los urgentes van primero en la lista.",
                        ),
                        &Priority::ALL.map(priority_key),
                    )
                    .required(true),
                ),
            action("etiqueta", "Indicá de qué trata un caso.")
                .add_sub_option(id())
                .add_sub_option(
                    choices(
                        CreateCommandOption::new(
                            Text,
                            "etiqueta",
                            "De qué trata. Solo la ve el equipo.",
                        ),
                        &Tag::ALL.map(tag_key),
                    )
                    .add_string_choice(NO_TAG, NO_TAG)
                    .required(true),
                ),
            action(
                "plantilla",
                "Consultá, enviá o guardá respuestas preparadas.",
            )
            .add_sub_option(name(
                "nombre",
                "Nombre. Si no escribís, te muestro la lista.",
            ))
            .add_sub_option(
                CreateCommandOption::new(Text, "id", "Caso al que se la mandás.")
                    .max_length(ID_LENGTH),
            )
            .add_sub_option(
                CreateCommandOption::new(
                    Text,
                    "texto",
                    "Con Gestionar servidor: guarda o cambia el texto.",
                )
                .max_length(MAX_TEXT as u16),
            )
            .add_sub_option(CreateCommandOption::new(
                Boolean,
                "quitar",
                "Con Gestionar servidor: True para borrarla.",
            )),
            action("escalar", "Mandá un caso al área definida para escalar.").add_sub_option(id()),
            action(
                "estadisticas",
                "Consultá cantidades y tiempos agrupados, sin personas.",
            ),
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

/// Un pedido ya validado. Los que nombran a otra persona necesitan comprobar sus accesos.
enum Order {
    Ready(Request<UserId, InteractionId>),
    Moves(InteractionId),
    Assign(InteractionId, UserId),
    Transfer(InteractionId, Option<UserId>, Option<String>),
}

/// Acepta solo lo que ofrece el registro. Una opción repetida o ajena anula el pedido.
fn parse(command: &CommandInteraction, scope: Scope) -> Option<Order> {
    use Order::Ready;
    use Scope::{Personal, Staff};
    if command.data.name != command_name(scope) {
        return None;
    }
    let (action, mut args) = Args::of(command)?;
    let list = |args: &mut Args| {
        let page = args.number("pagina").unwrap_or(1);
        parse_page(page, LIST_PAGES).map(|page| Ready(Request::List(page)))
    };
    // Lo que no se retira de `args` anula el pedido al final.
    let order = match (scope, action) {
        (Personal, "abrir") => Ready(Request::Open(args.text("mensaje")?.into())),
        (Personal, "listar") | (Staff, "pendientes") => list(&mut args)?,
        (_, "ver") => {
            let id = parse_id(args.text("id")?)?;
            if scope == Staff && args.flag("movimientos") == Some(true) {
                Order::Moves(id)
            } else {
                let page = match args.number("pagina") {
                    Some(page) => Some(parse_page(page, MAX_NOTES)?),
                    None => None,
                };
                Ready(Request::Read { id, page })
            }
        }
        (_, "responder") => Ready(Request::Reply {
            id: parse_id(args.text("id")?)?,
            text: args.text("mensaje")?.into(),
        }),
        (_, "cerrar") => Ready(Request::Close(parse_id(args.text("id")?)?)),
        (Personal, "borrar") => Ready(Request::Delete {
            id: parse_id(args.text("id")?)?,
            confirmed: args.flag("confirmar")?,
        }),
        (Personal, "avisos") => Ready(Request::Alerts(args.flag("activar")?)),
        (Personal, "categoria") => Ready(match args.text("area") {
            Some(area) => Request::Categorize(area.into(), None),
            None => Request::Areas,
        }),
        (Personal, "reabrir") => Ready(Request::Reopen(parse_id(args.text("id")?)?)),
        (Personal, "valorar") => Ready(Request::Rate {
            id: parse_id(args.text("id")?)?,
            score: u8::try_from(args.number("puntos")?).ok()?,
        }),
        (Personal, "descargar") => Ready(Request::Export(parse_id(args.text("id")?)?)),
        (Staff, "activar") => Ready(Request::Enable(true)),
        (Staff, "desactivar") => Ready(Request::Enable(false)),
        (Staff, "colas") => match args.text("accion") {
            None => {
                args.number("pagina");
                Ready(Request::Queues)
            }
            Some(action) => {
                let name = args.text("area")?.to_owned();
                let role = args.role("rol");
                if role.is_some_and(|role| Some(role.get()) == command.guild_id.map(GuildId::get)) {
                    return None;
                }
                let role = role.map(|role| role.get());
                Ready(Request::EditArea(match (action, role) {
                    ("agregar", role) => AreaEdit::Add { name, role },
                    ("quitar", Some(role)) => AreaEdit::RemoveRole { name, role },
                    ("escalado", None) => AreaEdit::Escalation(name),
                    ("borrar", None) => AreaEdit::Delete(name),
                    _ => return None,
                }))
            }
        },
        (Staff, "tomar") => Ready(Request::Take {
            id: parse_id(args.text("id")?)?,
            lapsed: None,
        }),
        (Staff, "asignar") => Order::Assign(parse_id(args.text("id")?)?, args.person("persona")?),
        (Staff, "transferir") => {
            let id = parse_id(args.text("id")?)?;
            let (person, area) = (args.person("persona"), args.text("area"));
            if person.is_none() && area.is_none() {
                return None;
            }
            Order::Transfer(id, person, area.map(Into::into))
        }
        (Staff, "prioridad") => Ready(Request::Prioritize {
            id: parse_id(args.text("id")?)?,
            priority: cases::priority(args.text("nivel")?)?,
        }),
        (Staff, "etiqueta") => Ready(Request::Label {
            id: parse_id(args.text("id")?)?,
            tag: match args.text("etiqueta")? {
                NO_TAG => None,
                key => Some(cases::tag(key)?),
            },
        }),
        (Staff, "plantilla") => {
            let (name, id) = (args.text("nombre"), args.text("id"));
            let (text, drop) = (args.text("texto"), args.flag("quitar").unwrap_or(false));
            let name = name.map(str::to_owned);
            Ready(match (name, id, text, drop) {
                (None, None, None, false) => Request::Templates,
                (Some(name), None, None, false) => Request::Template(name),
                (Some(name), Some(id), None, false) => Request::SendTemplate {
                    id: parse_id(id)?,
                    name,
                },
                (Some(name), None, Some(text), false) => Request::SaveTemplate {
                    name,
                    text: text.into(),
                },
                (Some(name), None, None, true) => Request::DropTemplate(name),
                _ => return None,
            })
        }
        (Staff, "escalar") => Ready(Request::Escalate(parse_id(args.text("id")?)?)),
        (Staff, "estadisticas") => Ready(Request::Stats),
        _ => return None,
    };
    args.finish()?;
    Some(order)
}

/// Muestra el texto entero dentro de un bloque de código. Así Discord no interpreta enlaces,
/// menciones ni formato, y el mensaje no puede imitar los renglones del bot.
pub fn quote(text: &str) -> String {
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

/// Nombre elegido por la administración, sin formato.
fn label(name: &str) -> String {
    format!("`{}`", name.replace('`', "ˋ"))
}

fn place(place: &Place) -> String {
    match place {
        Place::General => "sin área".into(),
        Place::Area(name) => label(name),
        Place::Retired => "área retirada".into(),
    }
}

/// Lo que no es habitual. Sin áreas ni cambios, la lista queda como siempre.
fn extras(item: &Summary<UserId, InteractionId>) -> Vec<String> {
    let mut extras = Vec::new();
    if item.priority != Priority::Normal {
        extras.push(priority_key(item.priority).into());
    }
    extras.extend(item.tag.map(|tag| tag_key(tag).into()));
    if item.place != Place::General {
        extras.push(place(&item.place));
    }
    extras
}

/// Una línea sin extractos ni identidades.
fn summarize(
    item: &Summary<UserId, InteractionId>,
    scope: Scope,
    reader: Option<UserId>,
) -> String {
    let turn = match (item.closed, item.last_from, scope) {
        (true, ..) => "cerrado",
        (_, Scope::Personal, Scope::Staff) => "falta responder",
        (_, Scope::Staff, Scope::Staff) => "espera a la persona",
        (_, Scope::Personal, Scope::Personal) => "espera al equipo",
        (_, Scope::Staff, Scope::Personal) => "tenés una respuesta",
    };
    let count = messages(item.count);
    let mut text = format!("`{}` · <t:{}:R> · {count} · {turn}", item.id, item.opened);
    for extra in extras(item) {
        text.push_str(&format!(" · {extra}"));
    }
    match item.holder {
        Some(holder) if Some(holder) == reader => text.push_str(" · lo tenés vos"),
        Some(_) => text.push_str(" · asignado"),
        None => {}
    }
    match item.notice {
        Notice::Failed => text.push_str(" · ⚠️ no pude avisarte"),
        Notice::Unsure => text.push_str(" · ⚠️ aviso sin confirmar"),
        _ => {}
    }
    text
}

fn list(
    items: &[Summary<UserId, InteractionId>],
    page: usize,
    pages: usize,
    scope: Scope,
    reader: Option<UserId>,
) -> String {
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
        text.push_str(&summarize(item, scope, reader));
    }
    let name = command_name(scope);
    text.push_str(&format!(
        "\nPara leer uno, usá `/{name} ver` con su número."
    ));
    text
}

fn read(
    case: &Summary<UserId, InteractionId>,
    page: usize,
    note: &Note<InteractionId>,
    scope: Scope,
) -> String {
    let from = match (note.from, scope) {
        (Scope::Staff, _) => "Equipo",
        (Scope::Personal, Scope::Personal) => "Vos",
        (Scope::Personal, Scope::Staff) => "Quien abrió el caso",
    };
    let mut details = extras(case);
    details.extend(case.holder.map(|holder| format!("a cargo de <@{holder}>")));
    let details = if details.is_empty() {
        String::new()
    } else {
        format!("{}\n", details.join(" · "))
    };
    let notice = match case.notice {
        Notice::Failed => {
            "⚠️ Hubo novedades y no pude avisarte por mensaje directo. Revisá si los aceptás en este servidor.\n"
        }
        Notice::Unsure => {
            "⚠️ Hubo novedades y no sé si te llegó el mensaje directo. No lo repetí.\n"
        }
        _ => "",
    };
    format!(
        "**Caso** `{}` · {} · mensaje {page} de {}\n{details}{notice}**{from}** · <t:{}:f>\n{}",
        case.id,
        state(case.closed),
        case.count,
        note.at,
        quote(&note.text)
    )
}

fn step(step: Step) -> &'static str {
    match step {
        Step::Taken => "lo tomó",
        Step::Assigned => "lo asignó",
        Step::Transferred => "lo transfirió",
        Step::Moved => "cambió el área",
        Step::Escalated => "lo escaló",
        Step::Prioritized => "cambió la prioridad",
        Step::Labelled => "cambió la etiqueta",
        Step::Closed => "lo cerró",
        Step::Reopened => "lo reabrió",
    }
}

fn history(case: &Summary<UserId, InteractionId>, moves: &[Move<UserId>]) -> String {
    let mut text = format!("**Movimientos del caso** `{}`", case.id);
    if moves.is_empty() {
        text.push_str("\nTodavía no hay ninguno.");
    }
    for one in moves.iter().rev().take(SHOWN_MOVES) {
        let who = match one.by {
            Author::Owner => "Quien abrió el caso".into(),
            Author::Staff(id) => format!("<@{id}>"),
            Author::Gone => "Alguien que ya no está".into(),
        };
        text.push_str(&format!("\n<t:{}:f> · {who} {}", one.at, step(one.step)));
    }
    if moves.len() > SHOWN_MOVES {
        text.push_str(&format!("\nHay {} anteriores.", moves.len() - SHOWN_MOVES));
    }
    text
}

fn queues(areas: &[Queue], general: Option<usize>, page: usize) -> String {
    let cases = |open: usize| match open {
        1 => "1 caso abierto".into(),
        open => format!("{open} casos abiertos"),
    };
    let mut lines: Vec<String> = Vec::new();
    lines.extend(general.map(|open| format!("Sin área · {}", cases(open))));
    for area in areas {
        let mut line = format!("{} · {}", label(&area.name), cases(area.open));
        if area.escalation {
            line.push_str(" · recibe lo escalado");
        }
        let roles: Vec<_> = area.roles.iter().map(|id| format!("<@&{id}>")).collect();
        if !roles.is_empty() {
            line.push_str(&format!(" · {}", roles.join(" ")));
        }
        lines.push(line);
    }
    if lines.is_empty() {
        return "No atendés ningún área en este momento.".into();
    }
    paged(
        "**Áreas que podés atender**",
        &lines,
        page,
        "/soporte colas",
    )
}

fn statistics(stats: Option<&Stats>) -> String {
    let Some(stats) = stats else {
        return format!(
            "Hay menos de {MIN_GROUP} casos en lo que atendés. No muestro cantidades para no señalar a nadie."
        );
    };
    let mut text = format!("**Casos vigentes que atendés**: {}", stats.total);
    match stats.split {
        Some((open, closed)) => text.push_str(&format!("\nAbiertos: {open} · cerrados: {closed}")),
        None => text.push_str("\nAbiertos y cerrados: todavía son pocos para separarlos"),
    }
    for (area, count) in &stats.places {
        text.push_str(&format!("\n{}: {count}", place(area)));
    }
    text.push_str(match stats.pace {
        Some(Pace::Hour) => "\nPrimera respuesta: la mitad llega en menos de una hora",
        Some(Pace::Day) => "\nPrimera respuesta: la mitad llega en menos de un día",
        Some(Pace::More) => "\nPrimera respuesta: la mitad tarda un día o más",
        None => "\nPrimera respuesta: todavía hay pocas",
    });
    match stats.ratings {
        Some(count) => text.push_str(&format!("\nValoraciones: {count}")),
        None => text.push_str("\nValoraciones: todavía hay pocas"),
    }
    text.push_str("\nNo separo por persona del equipo.");
    text
}

/// La conversación propia, sin nombrar a quienes respondieron.
fn transcript(case: &Case<UserId, InteractionId>) -> String {
    let date = |at: i64| {
        Timestamp::from_unix_timestamp(at).map_or_else(|_| at.to_string(), |at| at.to_string())
    };
    let first = &case.notes[0];
    let mut text = format!(
        "Caso {} · {}\r\nAbierto: {}\r\nLas fechas están en UTC.\r\n",
        first.id,
        state(case.closed),
        date(first.at)
    );
    for note in &case.notes {
        let from = match note.from {
            Scope::Personal => "Vos",
            Scope::Staff => "Equipo",
        };
        let body = note.text.replace("\r\n", "\n").replace('\n', "\r\n    ");
        text.push_str(&format!("\r\n{from} · {}\r\n    {body}\r\n", date(note.at)));
    }
    text
}

/// Lo que se muestra en privado. El archivo solo existe al descargar.
#[derive(Default)]
pub struct Answer {
    pub text: String,
    pub file: Option<CreateAttachment>,
}

impl From<String> for Answer {
    fn from(text: String) -> Self {
        Self { text, file: None }
    }
}

impl From<&str> for Answer {
    fn from(text: &str) -> Self {
        text.to_owned().into()
    }
}

fn describe(
    response: &Response<UserId, InteractionId>,
    page: usize,
    scope: Scope,
    reader: Option<UserId>,
) -> String {
    match response {
        Response::Enabled(true) => "Soporte activado. Los miembros pueden usar `/ticket abrir`. Revisá `/soporte pendientes` seguido, porque el bot no avisa cuando llega un caso.".into(),
        Response::Enabled(false) => "Soporte en pausa. No se abren casos ni se agregan mensajes. Los guardados se pueden leer y cerrar, y cada persona puede borrar los suyos.".into(),
        Response::Opened(id) => format!(
            "Abriste el caso `{id}`. Lo leen quienes tengan **Gestionar servidor** y quienes la administración autorice. También puede acceder quien controla el equipo del bot.\nConsultalo con `/ticket ver`. Para recibir un mensaje directo cuando respondan, usá `/ticket avisos`. Si el servidor tiene áreas, elegí una con `/ticket categoria`. Se borra a los {RETENTION_DAYS} días."
        ),
        Response::Listed { items, pages } => list(items, page, *pages, scope, reader),
        Response::Read { case, page, note, .. } => read(case, *page, note, scope),
        Response::Replied => match scope {
            Scope::Personal => "Agregaste el mensaje a tu caso.".into(),
            Scope::Staff => "Guardé la respuesta. La persona la ve cuando consulta su caso.".into(),
        },
        Response::Closed => "Cerraste el caso. No admite más mensajes y se puede seguir leyendo hasta que venza o se borre.".into(),
        Response::Deleted => "Borraste el caso con todos sus mensajes.".into(),
        Response::Alerts(true) => "Listo. Cuando el equipo responda o cierre este caso, te mando un mensaje directo. Solo dice que hay novedades, sin el tema ni el texto. No mando otro hasta que mires el caso.\nSi no aceptás mensajes directos, la marca queda en `/ticket listar`.".into(),
        Response::Alerts(false) => "Listo. No te mando más avisos de este caso. Si ya estaba en camino, todavía puede llegar.".into(),
        Response::Areas(names) if names.is_empty() => "Este servidor no tiene áreas. Tu caso lo atiende el equipo de soporte.".into(),
        Response::Areas(names) => {
            let names: Vec<_> = names.iter().map(|name| label(name)).collect();
            format!(
                "**Áreas**\n{}\nElegí una con `/ticket categoria area:` y su nombre. `general` es sin área. Quienes la atienden leen el caso entero.",
                names.join(" · ")
            )
        }
        Response::Categorized(area) => format!(
            "Tu caso quedó {}. Lo leen quienes atienden ahí y quienes tengan **Gestionar servidor**, con todos los mensajes anteriores.",
            match area {
                Place::Area(name) => format!("en {}", label(name)),
                other => place(other),
            }
        ),
        Response::Reopened => "Reabriste el caso. Conserva la fecha de vencimiento original.".into(),
        Response::Rated(score) => format!("Guardé tu valoración: {score} de 5. El equipo solo ve cuántas valoraciones hubo a partir de {MIN_GROUP}."),
        Response::Exported(case) => format!(
            "Acá está tu conversación del caso `{}`. Solo la ves vos. El bot no guarda este archivo: queda en tus manos, y quien lo reciba puede leerlo.",
            case.notes[0].id
        ),
        Response::Queues { areas, general } => queues(areas, *general, page),
        Response::AreaEdited => "Listo. El cambio vale desde el próximo comando. Un área sin roles solo la ve quien tenga **Gestionar servidor**.\nDiscord puede ocultar `/soporte` a esos roles. Habilitalo en **Ajustes del servidor → Integraciones**, en este bot.".into(),
        Response::Taken => "Quedaste a cargo del caso. Para soltarlo, usá `/soporte transferir`.".into(),
        Response::Assigned(person) => format!("Listo. <@{person}> quedó a cargo. El bot no le avisa."),
        Response::Transferred { to, place: area } => format!(
            "Listo. El caso quedó {}{}.",
            match area {
                Place::Area(name) => format!("en {}", label(name)),
                other => place(other),
            },
            match to {
                Some(person) => format!(", a cargo de <@{person}>. El bot no le avisa"),
                None => ", sin nadie a cargo".into(),
            }
        ),
        Response::Escalated(area) => format!("Listo. El caso quedó en {}, sin nadie a cargo.", place(area)),
        Response::Prioritized(priority) => format!("Listo. La prioridad es {}.", priority_key(*priority)),
        Response::Labelled(Some(tag)) => format!("Listo. La etiqueta es {}.", tag_key(*tag)),
        Response::Labelled(None) => "Listo. Quité la etiqueta.".into(),
        Response::Templates(names) if names.is_empty() => "No hay respuestas preparadas. Con **Gestionar servidor** se guardan con `nombre` y `texto`.".into(),
        Response::Templates(names) => {
            let names: Vec<_> = names.iter().map(|name| label(name)).collect();
            format!(
                "**Respuestas preparadas**\n{}\nElegí `nombre` para leerla. Sumá `id` para mandarla a ese caso.",
                names.join(" · ")
            )
        }
        Response::Template(template) => format!(
            "**Respuesta preparada** {}\n{}",
            label(&template.name),
            quote(&template.text)
        ),
        Response::TemplateSaved => "Guardé la respuesta preparada.".into(),
        Response::TemplateDropped => "Borré la respuesta preparada. Lo que ya se envió no cambia.".into(),
        Response::Stats(stats) => statistics(stats.as_ref()),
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
        Error::Forbidden if scope == Scope::Staff => {
            "Para eso hace falta **Gestionar servidor**. No hice ningún cambio.".into()
        }
        Error::Forbidden | Error::InvalidScore => INVALID.into(),
        Error::InvalidTime | Error::Corrupt => FAILED.into(),
        Error::NoneOpen => "No tenés un caso abierto. Abrí uno con `/ticket abrir`.".into(),
        Error::StillOpen => "Ese caso sigue abierto. Esto se puede hacer cuando está cerrado.".into(),
        Error::Held if scope == Scope::Personal => "Cambió la asignación del caso. Volvé a elegir el área.".into(),
        Error::Held => "Ese caso está a cargo de otra persona. No hice ningún cambio. Podés leerlo, y quien lo tiene puede transferírtelo. Con **Gestionar servidor** se reasigna con `/soporte asignar`.".into(),
        Error::Same => "Ya estaba así. No hice ningún cambio.".into(),
        Error::Unreachable => "Esa persona no puede atender el área del caso en este momento. No hice ningún cambio. Revisá sus roles en `/soporte colas` o sus accesos.".into(),
        Error::NoArea => match scope {
            Scope::Personal => "No hay un área con ese nombre. Mirá cuáles hay con `/ticket categoria`.".into(),
            Scope::Staff => "No hay un área con ese nombre. Mirá cuáles hay con `/soporte colas`.".into(),
        },
        Error::NoEscalation => "Todavía no hay un área para escalar. Se define con `/soporte colas accion:escalado`.".into(),
        Error::NoTemplate => "No hay una respuesta preparada con ese nombre. Mirá la lista con `/soporte plantilla`.".into(),
        Error::InvalidName => format!("Elegí un nombre visible de hasta {MAX_NAME} unidades UTF-16. `general` está reservado."),
        Error::TooMany => format!("Llegaste al máximo: {MAX_AREAS} áreas, {MAX_ROLES} roles por área y {MAX_TEMPLATES} respuestas preparadas."),
    }
}

/// No revela el motivo, que solo le sirve a quien administra el equipo.
const FAILED: &str = "No pude completar el pedido. Los casos guardados pueden seguir como estaban. Volvé a consultarlos antes de repetirlo.";

/// Un texto que nadie podría leer.
fn blank(request: &Request<UserId, InteractionId>) -> bool {
    match request {
        Request::Open(text) | Request::Reply { text, .. } => visible_key(text).is_none(),
        _ => false,
    }
}

/// De dónde salen los accesos actuales de otra persona.
enum People<'a> {
    Discord {
        http: &'a Http,
        guild: GuildId,
        grants: Option<&'a AccessStore>,
        departures: &'a attendance::Departures,
    },
    #[cfg(test)]
    Known(&'a [Colleague<UserId>], Actor<'a, UserId>, i64),
}

impl People<'_> {
    /// `None` si no está en la comunidad.
    async fn find(&self, person: UserId) -> Result<Option<Colleague<UserId>>, ()> {
        match self {
            Self::Discord {
                http,
                guild,
                grants,
                ..
            } => attendance::colleague(http, *guild, person, *grants, None).await,
            #[cfg(test)]
            Self::Known(all, ..) => Ok(all.iter().find(|one| one.person == person).cloned()),
        }
    }

    /// Como `find`, con el motivo para mostrar.
    async fn expect(&self, person: UserId) -> Result<Colleague<UserId>, String> {
        match self.find(person).await {
            Ok(Some(found)) => Ok(found),
            Ok(None) => Err(explain(Error::Unreachable, Scope::Staff)),
            Err(()) => Err(attendance::UNCHECKED.to_owned()),
        }
    }
}

async fn respond(
    command: &CommandInteraction,
    scope: Scope,
    store: &CaseStore,
    people: &People<'_>,
) -> Answer {
    let reader = (scope == Scope::Staff).then_some(command.user.id);
    let (Some(guild), Some(order)) = (command.guild_id, parse(command, scope)) else {
        return INVALID.into();
    };
    let moves = matches!(order, Order::Moves(_));
    let request = match order {
        Order::Ready(Request::Categorize(name, _)) => {
            let current = match store.open_holder(command.user.id).await {
                Some(assignment) => match people.find(assignment.person).await {
                    Ok(current) => Some(CheckedHolder {
                        assignment,
                        current,
                    }),
                    Err(()) => return attendance::UNCHECKED.into(),
                },
                None => None,
            };
            Request::Categorize(name, current)
        }
        Order::Ready(request) => request,
        Order::Moves(id) => Request::Read { id, page: None },
        Order::Assign(id, person) => match people.expect(person).await {
            Ok(to) => Request::Assign { id, to },
            Err(text) => return text.into(),
        },
        Order::Transfer(id, person, area) => {
            let to = match person {
                Some(person) => match people.expect(person).await {
                    Ok(to) => Some(to),
                    Err(text) => return text.into(),
                },
                None => None,
            };
            Request::Transfer { id, to, area }
        }
    };
    if blank(&request) {
        // Si solo tiene caracteres invisibles, nadie podría leerlo.
        return explain(Error::InvalidText, scope).into();
    }
    let page = match &request {
        Request::List(page) => *page,
        Request::Queues => {
            let asked = Args::of(command).and_then(|(_, mut args)| args.number("pagina"));
            asked.map_or(1, |page| usize::try_from(page).unwrap_or(0))
        }
        _ => 1,
    };
    let reading_template = matches!(request, Request::Templates | Request::Template(_));
    let taking = match request {
        Request::Take { id, .. } => Some(id),
        _ => None,
    };
    let departures = match people {
        People::Discord { departures, .. } => *departures,
        #[cfg(test)]
        People::Known(..) => &Default::default(),
    };
    let check = || async {
        let person = command.user.id;
        match people {
            People::Discord { http, grants, .. } => {
                let own = match scope {
                    Scope::Staff => Some(
                        attendance::colleague(http, guild, person, *grants, Some(command))
                            .await
                            .ok()
                            .flatten()
                            .ok_or(attendance::UNCHECKED)?,
                    ),
                    Scope::Personal if attendance::present(http, guild, person).await => None,
                    _ => return Err(attendance::UNCHECKED),
                };
                Ok((person, own, Timestamp::now().unix_timestamp()))
            }
            #[cfg(test)]
            People::Known(_, actor, now) => match actor {
                Actor::Member(owner) => Ok((*owner, None, *now)),
                Actor::Staff(agent) => Ok((
                    agent.person,
                    Some(Colleague {
                        person: agent.person,
                        manages: agent.manages,
                        general: agent.general,
                        roles: agent.roles.to_vec(),
                    }),
                    *now,
                )),
            },
        }
    };
    let mut result = store
        .checked(guild, command.id, request, departures, check)
        .await;
    // Solo se consulta al responsable tras comprobar que el pedido puede ver el caso.
    if let (Ok(Err(Error::Held)), Some(id)) = (&result, taking)
        && let Some(assignment) = store.holder(id).await
        && let Ok(found) = people.find(assignment.person).await
    {
        let request = Request::Take {
            id,
            lapsed: Some(CheckedHolder {
                assignment,
                current: found,
            }),
        };
        result = store
            .checked(guild, command.id, request, departures, check)
            .await;
    }
    match result {
        Ok(Ok(Response::Read {
            case, moves: all, ..
        })) if moves => history(&case, &all).into(),
        Ok(Ok(response)) => {
            let text = describe(&response, page, scope, reader);
            let file = match &response {
                Response::Exported(case) => {
                    let name = format!("caso-{}.txt", case.notes[0].id);
                    Some(CreateAttachment::bytes(transcript(case), name))
                }
                _ => None,
            };
            Answer { text, file }
        }
        Ok(Err(Error::Forbidden)) if reading_template => {
            "Ya no tenés acceso a soporte. Revisá tus roles o pedí acceso al equipo.".into()
        }
        Ok(Err(error)) => explain(error, scope).into(),
        Err(attendance::UNCHECKED) => attendance::UNCHECKED.into(),
        Err(reason) => {
            eprintln!("{reason}");
            FAILED.into()
        }
    }
}

/// Todo lo que necesita un pedido.
pub struct Desk<'a> {
    pub http: &'a Http,
    pub command: &'a CommandInteraction,
    pub guild: GuildId,
    pub store: &'a CaseStore,
    pub grants: Option<&'a AccessStore>,
    pub departures: &'a attendance::Departures,
}

impl Desk<'_> {
    /// Atiende un pedido ya autorizado. La respuesta es para mostrar en privado. La identidad
    /// viene de Discord: ninguna opción puede cambiarla.
    pub async fn run(&self, scope: Scope) -> Answer {
        let people = People::Discord {
            http: self.http,
            guild: self.guild,
            grants: self.grants,
            departures: self.departures,
        };
        respond(self.command, scope, self.store, &people).await
    }
}
