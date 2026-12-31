// SPDX-License-Identifier: AGPL-3.0-only
//! `/denuncia` y `/apelacion`, con su archivo cifrado. Ninguna sanciona ni revierte.
use std::{
    path::Path,
    sync::{Mutex, MutexGuard, PoisonError},
};

use bot_application::{
    appeals::{
        self as rules, APPEAL_DAYS, Actor, Answer, Appeal, Complaint, DONE_DAYS, Decision, Error,
        Finding, Ground, Link, MAX_DAILY, MAX_LINKS, MAX_OPEN, MAX_REPLIES, OPEN_DAYS, Reply,
        Report, Resolution, Reviews, Sanction, Statement,
    },
    history::{Case, Filter, Reason},
};
use serde::{Deserialize, Serialize};
use serenity::all::{
    CommandInteraction, CommandOptionType, CreateCommandOption, GuildId, Permissions, UserId,
};

use crate::{
    args::{Args, INVALID},
    history_store::{self as keys, FAILED, HistoryStore},
    record::{kind_label, reason_label},
    sealed::{Failure, Sealed},
};

#[cfg(test)]
mod tests;

const PER_PAGE: usize = 10;
/// Apelaciones y sanciones propias que muestra `/apelacion ver`.
const OWN: usize = 5;
const UNREADABLE: &str = "No se pudieron descifrar las denuncias y apelaciones. No las modifiqué.";
const PENDING: &str = "Un cambio de denuncias o apelaciones no llegó al disco. Voy a reintentarlo.";
const PAUSED: &str = "La comunidad no tiene activo el registro de moderación, así que no recibo denuncias ni apelaciones nuevas. Consultá a la administración.";
const LINK: &str = "Ese enlace no es de un mensaje de este servidor. En Discord, abrí el menú del mensaje y elegí **Copiar enlace del mensaje**.";
const NO_CASE: &str = "No existe ese caso de moderación o ya venció.";
const NOT_YOURS: &str = "No encontré una sanción tuya con ese número. Consultá las que podés apelar con `/apelacion ver`.";

/// Valor, clave que se guarda y texto que se muestra.
type Table<T, const N: usize> = [(T, &'static str, &'static str); N];

const FINDINGS: Table<Finding, 3> = [
    (Finding::Action, "con-medidas", "Se tomaron medidas"),
    (
        Finding::NoAction,
        "sin-medidas",
        "No hicieron falta medidas",
    ),
    (
        Finding::Insufficient,
        "sin-datos",
        "Faltan datos para actuar",
    ),
];
const GROUNDS: Table<Ground, 5> = [
    (Ground::WrongPerson, "identidad", "No fui yo"),
    (Ground::WrongReason, "motivo", "El motivo no corresponde"),
    (Ground::Excessive, "desproporcion", "La sanción es excesiva"),
    (Ground::Context, "contexto", "Falta contexto"),
    (Ground::Other, "otro", "Otro"),
];
const DECISIONS: Table<Decision, 3> = [
    (Decision::Uphold, "mantener", "Mantener la sanción"),
    (Decision::Reduce, "reducir", "Reducir la sanción"),
    (Decision::Lift, "levantar", "Levantar la sanción"),
];
const STATEMENTS: Table<Statement, 7> = [
    (
        Statement::NeedLink,
        "pedir-enlace",
        "Equipo: falta el enlace a un mensaje",
    ),
    (
        Statement::NeedAnswer,
        "pedir-respuesta",
        "Equipo: contanos si reconocés lo ocurrido",
    ),
    (
        Statement::NeedTime,
        "pedir-tiempo",
        "Equipo: necesitamos más tiempo",
    ),
    (Statement::Admit, "reconocer", "Reconozco lo ocurrido"),
    (Statement::Deny, "negar", "No ocurrió así"),
    (Statement::Context, "aportar-contexto", "Aporto contexto"),
    (Statement::Nothing, "sin-mas-datos", "No tengo más datos"),
];

fn entry<T: Copy + PartialEq, const N: usize>(table: &Table<T, N>, value: T) -> (&str, &str) {
    let found = table.iter().find(|(item, ..)| *item == value);
    found.map_or(("", ""), |(_, key, label)| (key, label))
}

fn key<T: Copy + PartialEq, const N: usize>(table: &Table<T, N>, value: T) -> String {
    entry(table, value).0.into()
}

fn label<T: Copy + PartialEq, const N: usize>(table: &Table<T, N>, value: T) -> &str {
    entry(table, value).1
}

fn parse<T: Copy, const N: usize>(table: &Table<T, N>, key: &str) -> Option<T> {
    let found = table.iter().find(|(_, other, _)| *other == key);
    found.map(|(value, ..)| *value)
}

// Formato del archivo. No implementar Debug. Puede identificar a personas.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    last_report: u32,
    reports: Vec<SavedReport>,
    last_appeal: u32,
    appeals: Vec<SavedAppeal>,
}

/// Canal y mensaje.
type SavedLink = (u64, u64);

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedReport {
    id: u32,
    event: u64,
    reporter: u64,
    target: u64,
    category: String,
    at: i64,
    links: Vec<SavedLink>,
    reviewer: Option<u64>,
    resolution: Option<SavedResolution>,
    withdrawn: Option<i64>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedResolution {
    finding: String,
    case: Option<u32>,
    at: i64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedAppeal {
    id: u32,
    event: u64,
    owner: u64,
    filed_by: u64,
    sanction: SavedSanction,
    ground: String,
    at: i64,
    replies: Vec<SavedReply>,
    reviewer: Option<u64>,
    decision: Option<String>,
    finished: Option<i64>,
    closed: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedSanction {
    case: u32,
    event: u64,
    kind: String,
    author: u64,
    at: i64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedReply {
    event: u64,
    at: i64,
    statement: String,
    link: Option<SavedLink>,
}

fn pack(link: &Link) -> SavedLink {
    (link.channel, link.message)
}

fn unpack((channel, message): SavedLink) -> Link {
    Link { channel, message }
}

fn encode(reviews: &Reviews) -> Option<Vec<u8>> {
    let (last_report, reports) = reviews.reports();
    let (last_appeal, appeals) = reviews.appeals();
    let reports = reports.iter().map(|report| SavedReport {
        id: report.id,
        event: report.event,
        reporter: report.reporter,
        target: report.target,
        category: keys::reason_key(report.category).into(),
        at: report.at,
        links: report.links.iter().map(pack).collect(),
        reviewer: report.reviewer,
        resolution: report.resolution.map(|done| SavedResolution {
            finding: key(&FINDINGS, done.finding),
            case: done.case,
            at: done.at,
        }),
        withdrawn: report.withdrawn,
    });
    let reply = |reply: &Reply| SavedReply {
        event: reply.event,
        at: reply.at,
        statement: key(&STATEMENTS, reply.statement),
        link: reply.link.as_ref().map(pack),
    };
    let appeals = appeals.iter().map(|appeal| SavedAppeal {
        id: appeal.id,
        event: appeal.event,
        owner: appeal.owner,
        filed_by: appeal.filed_by,
        sanction: SavedSanction {
            case: appeal.sanction.case,
            event: appeal.sanction.event,
            kind: keys::kind_key(appeal.sanction.kind).into(),
            author: appeal.sanction.author,
            at: appeal.sanction.at,
        },
        ground: key(&GROUNDS, appeal.ground),
        at: appeal.at,
        replies: appeal.replies.iter().map(reply).collect(),
        reviewer: appeal.reviewer,
        decision: appeal.decision.map(|decision| key(&DECISIONS, decision)),
        finished: appeal.finished,
        closed: appeal.closed,
    });
    let saved = Saved {
        last_report,
        reports: reports.collect(),
        last_appeal,
        appeals: appeals.collect(),
    };
    serde_json::to_vec(&saved).ok()
}

/// El núcleo vuelve a validar los límites, los plazos y quién puede revisar.
fn decode(data: &[u8]) -> Option<Reviews> {
    let saved: Saved = serde_json::from_slice(data).ok()?;
    let report = |report: SavedReport| {
        let resolution = match report.resolution {
            Some(done) => Some(Resolution {
                finding: parse(&FINDINGS, &done.finding)?,
                case: done.case,
                at: done.at,
            }),
            None => None,
        };
        Some(Report {
            id: report.id,
            event: report.event,
            reporter: report.reporter,
            target: report.target,
            category: keys::reason(&report.category)?,
            at: report.at,
            links: report.links.into_iter().map(unpack).collect(),
            reviewer: report.reviewer,
            resolution,
            withdrawn: report.withdrawn,
        })
    };
    let reply = |reply: SavedReply| {
        Some(Reply {
            event: reply.event,
            at: reply.at,
            statement: parse(&STATEMENTS, &reply.statement)?,
            link: reply.link.map(unpack),
        })
    };
    let appeal = |appeal: SavedAppeal| {
        let decision = match appeal.decision {
            Some(key) => Some(parse(&DECISIONS, &key)?),
            None => None,
        };
        let replies = appeal.replies.into_iter().map(reply);
        Some(Appeal {
            id: appeal.id,
            event: appeal.event,
            owner: appeal.owner,
            filed_by: appeal.filed_by,
            sanction: Sanction {
                case: appeal.sanction.case,
                event: appeal.sanction.event,
                kind: keys::kind(&appeal.sanction.kind)?,
                author: appeal.sanction.author,
                at: appeal.sanction.at,
            },
            ground: parse(&GROUNDS, &appeal.ground)?,
            at: appeal.at,
            replies: replies.collect::<Option<_>>()?,
            reviewer: appeal.reviewer,
            decision,
            finished: appeal.finished,
            closed: appeal.closed,
        })
    };
    let reports = saved.reports.into_iter().map(report);
    let appeals = saved.appeals.into_iter().map(appeal);
    Reviews::restore(
        (saved.last_report, reports.collect::<Option<_>>()?),
        (saved.last_appeal, appeals.collect::<Option<_>>()?),
    )
    .ok()
}

// No implementar Debug. Puede identificar a personas.
#[derive(Default)]
struct State {
    reviews: Reviews,
    /// La memoria tiene vencimientos que no llegaron al disco.
    unsaved: bool,
}

// No implementar Debug. Contiene la clave y datos personales.
pub struct Inbox {
    file: Sealed,
    guild: GuildId,
    state: Mutex<State>,
}

impl Inbox {
    /// Un almacén nuevo no crea el archivo.
    pub fn open(directory: &Path, guild: GuildId, key: [u8; 32]) -> Result<Self, &'static str> {
        let file = Sealed::new(directory, "revisiones", guild, &key).ok_or(UNREADABLE)?;
        let reviews = match file.read() {
            Ok(Some(data)) => decode(&data).ok_or(UNREADABLE)?,
            Ok(None) => Reviews::default(),
            Err(Failure::Undecipherable) => return Err(UNREADABLE),
            Err(Failure::Unreadable) => {
                return Err("No se pudo leer el archivo de denuncias y apelaciones.");
            }
        };
        Ok(Self {
            file,
            guild,
            state: Mutex::new(State {
                reviews,
                unsaved: false,
            }),
        })
    }

    /// El estado se reemplaza entero, así que sigue siendo válido si otro hilo falló.
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn save(&self, reviews: &Reviews) -> Option<()> {
        self.file.write(encode(reviews)?)
    }

    fn read<T>(&self, look: impl FnOnce(&Reviews) -> T) -> T {
        look(&self.lock().reviews)
    }

    /// Un cambio solo vale después de guardarlo. El error interior es la decisión del núcleo.
    fn change<T>(
        &self,
        edit: impl FnOnce(&mut Reviews) -> Result<T, Error>,
    ) -> Result<Result<T, Error>, &'static str> {
        let mut state = self.lock();
        let mut next = state.reviews.clone();
        let result = edit(&mut next);
        if result.is_ok() && next != state.reviews {
            self.save(&next).ok_or(FAILED)?;
            *state = State {
                reviews: next,
                unsaved: false,
            };
        }
        Ok(result)
    }

    /// Retira lo vencido y reintenta lo pendiente. Sin cambios no escribe.
    pub fn maintain(&self, now: i64) -> Result<(), &'static str> {
        let mut state = self.lock();
        state.unsaved |= state.reviews.expire(now);
        if state.unsaved {
            self.save(&state.reviews).ok_or(PENDING)?;
            state.unsaved = false;
        }
        Ok(())
    }

    /// Denuncias que hizo una persona y apelaciones suyas. No incluye las denuncias que la nombran,
    /// porque revelaría que existen.
    pub fn owned(&self, user: UserId, now: i64) -> (Vec<Report>, Vec<Appeal>) {
        self.read(|reviews| {
            (
                reviews.reported_by(user.get(), now).cloned().collect(),
                reviews.appealed_by(user.get(), now).cloned().collect(),
            )
        })
    }
}

fn choices<'a>(
    option: CreateCommandOption,
    items: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> CreateCommandOption {
    items.into_iter().fold(option, |option, (key, label)| {
        option.add_string_choice(label, key)
    })
}

/// Opciones de `denuncia` o de `apelacion`.
pub fn options(name: &str) -> Vec<CreateCommandOption> {
    use CommandOptionType::{Boolean, Integer, String, SubCommand, User};
    let sub = |name: &str, text: &str| CreateCommandOption::new(SubCommand, name, text);
    let number = |name: &str, text: &str| {
        CreateCommandOption::new(Integer, name, text)
            .min_int_value(1)
            .max_int_value(u32::MAX.into())
    };
    let word = |name: &str, text: &str| CreateCommandOption::new(String, name, text);
    let link = |text: &str| word("mensaje", text).max_length(150);
    let page = || number("pagina", "Número de página.");
    let table = |option, items: Vec<(&'static str, &'static str)>| choices(option, items);
    match name {
        "denuncia" => {
            let id = || number("denuncia", "Número de la denuncia.");
            let categories = Reason::ALL.into_iter().skip(1);
            let categories = categories.map(|r| (keys::reason_key(r), reason_label(r)));
            vec![
                sub("crear", "Avisale en privado al equipo sobre una persona.")
                    .add_sub_option(
                        CreateCommandOption::new(User, "persona", "A quién denunciás.")
                            .required(true),
                    )
                    .add_sub_option(
                        table(word("categoria", "Qué pasó."), categories.collect()).required(true),
                    )
                    .add_sub_option(link("Enlace a un mensaje como contexto.")),
                sub("estado", "Consultá tus denuncias.").add_sub_option(id()),
                sub("ampliar", "Agregá otro mensaje a una denuncia tuya.")
                    .add_sub_option(id().required(true))
                    .add_sub_option(link("Enlace al mensaje.").required(true)),
                sub("retirar", "Retirá una denuncia tuya que siga abierta.")
                    .add_sub_option(id().required(true)),
                sub(
                    "revisar",
                    "Equipo: consultá las denuncias pendientes o una.",
                )
                .add_sub_option(id())
                .add_sub_option(CreateCommandOption::new(
                    Boolean,
                    "tomar",
                    "Verdadero para encargarte de esa denuncia.",
                ))
                .add_sub_option(page()),
                sub(
                    "resolver",
                    "Equipo: cerrá una denuncia que tomaste. No sanciona.",
                )
                .add_sub_option(id().required(true))
                .add_sub_option(
                    table(
                        word("resultado", "Conclusión."),
                        FINDINGS.iter().map(|(_, k, l)| (*k, *l)).collect(),
                    )
                    .required(true),
                )
                .add_sub_option(number("caso", "Caso de moderación de la misma persona.")),
            ]
        }
        "apelacion" => {
            let id = || number("apelacion", "Número de la apelación.");
            vec![
                sub("abrir", "Pedí que otra persona revise una sanción.")
                    .add_sub_option(
                        number("caso", "Número del caso. Está en /apelacion ver.").required(true),
                    )
                    .add_sub_option(
                        table(
                            word("motivo", "Por qué apelás."),
                            GROUNDS.iter().map(|(_, k, l)| (*k, *l)).collect(),
                        )
                        .required(true),
                    )
                    .add_sub_option(CreateCommandOption::new(
                        User,
                        "persona",
                        "Equipo: persona sancionada que apeló por otro medio.",
                    )),
                sub("ver", "Consultá tus apelaciones y las sanciones apelables.")
                    .add_sub_option(id())
                    .add_sub_option(page()),
                sub("responder", "Respondé en una apelación.")
                    .add_sub_option(id().required(true))
                    .add_sub_option(
                        table(
                            word("respuesta", "Respuesta."),
                            STATEMENTS.iter().map(|(_, k, l)| (*k, *l)).collect(),
                        )
                        .required(true),
                    )
                    .add_sub_option(link("Enlace a un mensaje, si sos quien apela.")),
                sub("asignar", "Equipo: tomá una apelación o asignala.")
                    .add_sub_option(id().required(true))
                    .add_sub_option(CreateCommandOption::new(
                        User,
                        "persona",
                        "Otra persona del equipo. Si no elegís, quedás vos.",
                    )),
                sub(
                    "decidir",
                    "Equipo: decidí una apelación. No cambia la sanción.",
                )
                .add_sub_option(id().required(true))
                .add_sub_option(
                    table(
                        word("decision", "Decisión."),
                        DECISIONS.iter().map(|(_, k, l)| (*k, *l)).collect(),
                    )
                    .required(true),
                ),
                sub("cerrar", "Desistí de tu apelación o cerrá una ya decidida.")
                    .add_sub_option(id().required(true)),
            ]
        }
        _ => Vec::new(),
    }
}

fn explain(error: Error) -> String {
    match error {
        Error::Clock => "La hora del equipo del bot es incorrecta. No hice ningún cambio.".into(),
        Error::Full => "No entran más denuncias ni apelaciones. Avisale a la administración.".into(),
        Error::Limit => format!(
            "Se alcanzó un límite: {MAX_OPEN} sin terminar por persona, {MAX_DAILY} denuncias por día, {MAX_LINKS} mensajes por denuncia o {MAX_REPLIES} respuestas de cada parte."
        ),
        Error::Unknown => "No existe, ya venció o no podés consultarla.".into(),
        Error::Forbidden => "Eso solo lo puede hacer el equipo de moderación.".into(),
        Error::Conflict => "No puede revisarla quien participó. Tiene que hacerlo otra persona del equipo.".into(),
        Error::Unassigned => "La tiene que atender quien la tomó. Para encargarte usá `/denuncia revisar` con `tomar` en verdadero o `/apelacion asignar`.".into(),
        Error::Undecided => "Falta decidirla con `/apelacion decidir`.".into(),
        Error::Closed => "Ya terminó. No hice ningún cambio.".into(),
        Error::Mismatch => "Ese caso de moderación no corresponde a la misma persona o a la misma sanción. No hice ningún cambio.".into(),
        Error::Late => format!("Pasaron más de {APPEAL_DAYS} días desde la sanción. Ya no se puede apelar."),
        Error::Existing(id) => format!("Ya hay una para lo mismo, con el número `{id}`."),
        Error::Same => "Ya estaba así. No hice ningún cambio.".into(),
        Error::Invalid | Error::Corrupt => INVALID.into(),
    }
}

/// El enlace tiene que ser de un mensaje de este servidor. No comprueba que exista.
fn message(text: &str, guild: GuildId) -> Option<Link> {
    let rest = text.trim().strip_prefix("https://")?;
    let (host, path) = rest.split_once("/channels/")?;
    if !["discord.com", "ptb.discord.com", "canary.discord.com"].contains(&host) {
        return None;
    }
    let ids = path.split('/').map(|part| {
        let digits = part.bytes().all(|byte| byte.is_ascii_digit());
        let id = part.parse().ok().filter(|id| digits && *id > 0)?;
        Some(id)
    });
    match ids.collect::<Option<Vec<u64>>>()?.as_slice() {
        [server, channel, message] if *server == guild.get() => Some(Link {
            channel: *channel,
            message: *message,
        }),
        _ => None,
    }
}

fn show(link: &Link, guild: GuildId) -> String {
    format!(
        "https://discord.com/channels/{guild}/{}/{}",
        link.channel, link.message
    )
}

/// Una página de una lista que no está vacía.
fn paged(title: &str, lines: &[String], page: usize) -> String {
    let pages = lines.len().div_ceil(PER_PAGE);
    let chunk = page
        .checked_sub(1)
        .and_then(|p| lines.chunks(PER_PAGE).nth(p));
    let Some(chunk) = chunk else {
        return format!("Esa página no existe. Hay {pages}.");
    };
    let mut text = format!("**{title}: {}**\n{}", lines.len(), chunk.join("\n"));
    if pages > 1 {
        text.push_str(&format!("\nPágina {page} de {pages}"));
    }
    text
}

fn late(overdue: bool) -> &'static str {
    if overdue { " · ⚠️ demorada" } else { "" }
}

fn handler(reviewer: Option<u64>) -> String {
    reviewer.map_or("sin asignar".into(), |id| format!("a cargo de <@{id}>"))
}

/// Lo que ve quien denunció. No informa quién revisa ni qué se hizo con la otra persona.
fn own_report(report: &Report) -> String {
    let state = match (report.withdrawn, report.resolution, report.reviewer) {
        (Some(_), ..) => "retirada",
        (None, Some(_), _) => "revisada y cerrada",
        (None, None, Some(_)) => "en revisión",
        (None, None, None) => "pendiente",
    };
    format!(
        "`{}` · <@{}> · {} · {state} · <t:{}:d>",
        report.id,
        report.target,
        reason_label(report.category),
        report.at
    )
}

/// Lo que ve el equipo. Nunca indica quién denunció.
fn staff_report(report: &Report, guild: GuildId, now: i64) -> String {
    let state = match report.resolution {
        Some(done) => {
            let case = done.case.map(|id| format!(" · caso `{id}`"));
            format!(
                "{}{}",
                label(&FINDINGS, done.finding),
                case.unwrap_or_default()
            )
        }
        None => handler(report.reviewer) + late(report.overdue(now)),
    };
    let mut text = format!(
        "**Denuncia {}**\nPersona: <@{}>\nCategoría: {}\nFecha: <t:{}:f>\nEstado: {state}\nVence: <t:{}:R>",
        report.id,
        report.target,
        reason_label(report.category),
        report.at,
        report.expires(),
    );
    for link in &report.links {
        text.push_str(&format!("\nMensaje: {}", show(link, guild)));
    }
    text + "\nEl enlace lo eligió quien denunció. Comprobá de quién es el mensaje."
}

fn appeal_state(appeal: &Appeal) -> String {
    match (appeal.decision, appeal.closed) {
        (Some(decision), closed) => {
            let closed = if closed { " · cerrada" } else { "" };
            format!("Decisión: {}{closed}", label(&DECISIONS, decision))
        }
        (None, true) => "Cerrada sin decisión".into(),
        (None, false) if appeal.reviewer.is_some() => "En revisión".into(),
        (None, false) => "Pendiente".into(),
    }
}

fn appeal_line(appeal: &Appeal) -> String {
    format!(
        "`{}` · {} del <t:{}:d> · {}",
        appeal.id,
        kind_label(appeal.sanction.kind),
        appeal.sanction.at,
        appeal_state(appeal)
    )
}

/// Quien apela no ve quién sancionó ni quién revisa.
fn describe(appeal: &Appeal, staff: bool, guild: GuildId, now: i64) -> String {
    let mut text = format!(
        "**Apelación {}**\nSanción: {} del <t:{}:f> · caso `{}`\nMotivo: {}\nEstado: {}{}\nAbierta: <t:{}:f>\nVence: <t:{}:R>",
        appeal.id,
        kind_label(appeal.sanction.kind),
        appeal.sanction.at,
        appeal.sanction.case,
        label(&GROUNDS, appeal.ground),
        appeal_state(appeal),
        late(appeal.overdue(now)),
        appeal.at,
        appeal.expires(),
    );
    if staff {
        text.push_str(&format!(
            "\nPersona: <@{}>\nSancionó: <@{}>\nRevisión: {}",
            appeal.owner,
            appeal.sanction.author,
            handler(appeal.reviewer)
        ));
        if appeal.filed_by != appeal.owner {
            text.push_str(&format!("\nLa registró: <@{}>", appeal.filed_by));
        }
    } else if appeal.filed_by != appeal.owner {
        text.push_str("\nLa registró el equipo por un contacto externo.");
    }
    for reply in &appeal.replies {
        let link = reply
            .link
            .as_ref()
            .map(|link| format!(" {}", show(link, guild)));
        text.push_str(&format!(
            "\n<t:{}:d> · {}{}",
            reply.at,
            label(&STATEMENTS, reply.statement),
            link.unwrap_or_default()
        ));
    }
    text
}

fn answer(result: Result<Result<(), Error>, &'static str>, done: String) -> String {
    match result {
        Err(error) => error.into(),
        Ok(Err(error)) => explain(error),
        Ok(Ok(())) => done,
    }
}

/// Atiende `/denuncia` y `/apelacion`. La aplicación ya comprobó el origen y el módulo. `staff`
/// tiene que ser el permiso actual de quien pide.
pub async fn run(
    command: &CommandInteraction,
    inbox: &Inbox,
    history: &HistoryStore,
    staff: bool,
    now: i64,
) -> String {
    if command.guild_id != Some(inbox.guild) {
        return INVALID.into();
    }
    let actor = Actor {
        id: command.user.id.get(),
        staff,
    };
    let text = match command.data.name.as_str() {
        "denuncia" => report(command, inbox, history, actor, now).await,
        "apelacion" => appeal(command, inbox, history, actor, now).await,
        _ => None,
    };
    text.unwrap_or_else(|| INVALID.into())
}

/// `Some(None)` si no se indicó. `None` si no es válido.
fn optional(args: &mut Args<'_>, name: &str) -> Option<Option<u32>> {
    match args.number(name) {
        Some(number) => u32::try_from(number).ok().map(Some),
        None => Some(None),
    }
}

fn page(args: &mut Args<'_>) -> Option<usize> {
    usize::try_from(args.number("pagina").unwrap_or(1)).ok()
}

async fn enabled(history: &HistoryStore) -> bool {
    history.read(|h| h.rules().enabled).await
}

async fn case(history: &HistoryStore, id: u32, now: i64) -> Option<Case> {
    history.read(|h| h.find(id, now).cloned()).await
}

async fn report(
    command: &CommandInteraction,
    inbox: &Inbox,
    history: &HistoryStore,
    actor: Actor,
    now: i64,
) -> Option<String> {
    let (action, mut args) = Args::of(command)?;
    match action {
        "crear" => {
            let target = args.person("persona")?.get();
            let category = keys::reason(args.text("categoria")?)?;
            let link = args.text("mensaje");
            args.finish()?;
            if target == actor.id {
                return Some("No podés denunciarte.".into());
            }
            let link = match link.map(|text| message(text, inbox.guild)) {
                Some(None) => return Some(LINK.into()),
                other => other.flatten(),
            };
            if !enabled(history).await {
                return Some(PAUSED.into());
            }
            let new = Complaint {
                event: command.id.get(),
                target,
                category,
                link,
            };
            return Some(match inbox.change(|r| r.file(actor.id, new, now)) {
                Err(error) => error.into(),
                Ok(Err(error)) => explain(error),
                Ok(Ok(id)) => format!(
                    "**Denuncia {id} recibida**\nEl bot no le avisa a la persona ni muestra tu identidad al equipo. Si es del equipo, tampoco puede verla.\nSeguila con `/denuncia estado`. Podés agregar mensajes con `/denuncia ampliar` o retirarla con `/denuncia retirar`.\nSe conserva hasta {OPEN_DAYS} días, o {DONE_DAYS} desde que se resuelva. Si hay peligro inmediato, no esperes esta respuesta."
                ),
            });
        }
        "estado" => {
            let id = optional(&mut args, "denuncia")?;
            args.finish()?;
            let (own, _) = inbox.owned(command.user.id, now);
            let own = own.iter().filter(|r| id.is_none_or(|id| r.id == id));
            let lines: Vec<_> = own.map(own_report).collect();
            return Some(if lines.is_empty() {
                "No tenés denuncias vigentes con esas condiciones.".into()
            } else {
                // Las anteriores se consultan por número.
                let shown = &lines[..lines.len().min(PER_PAGE)];
                format!(
                    "**Tus denuncias**\n{}\nPor privacidad no informo qué medidas se tomaron con otra persona.",
                    shown.join("\n")
                )
            });
        }
        "revisar" => {
            let id = optional(&mut args, "denuncia")?;
            let take = args.flag("tomar") == Some(true);
            let page = page(&mut args)?;
            args.finish()?;
            if !actor.staff {
                return Some(explain(Error::Forbidden));
            }
            let Some(id) = id else {
                if take {
                    return Some("Indicá qué `denuncia` querés tomar.".into());
                }
                let lines: Vec<_> = inbox.read(|reviews| {
                    let queue = reviews.report_queue(actor, now);
                    let line = |r: &Report| {
                        format!(
                            "`{}` · <@{}> · {} · {}{}",
                            r.id,
                            r.target,
                            reason_label(r.category),
                            handler(r.reviewer),
                            late(r.overdue(now))
                        )
                    };
                    queue.map(line).collect()
                });
                return Some(if lines.is_empty() {
                    "No hay denuncias pendientes que puedas revisar.".into()
                } else {
                    paged("Denuncias pendientes", &lines, page)
                });
            };
            if take {
                match inbox.change(|r| r.take(id, actor, now)) {
                    Err(error) => return Some(error.into()),
                    // Ya era suya. Igual quiere verla.
                    Ok(Ok(()) | Err(Error::Same)) => {}
                    Ok(Err(error)) => return Some(explain(error)),
                }
            }
            return Some(inbox.read(|reviews| match reviews.report(id, actor, now) {
                Ok(report) => staff_report(report, inbox.guild, now),
                Err(error) => explain(error),
            }));
        }
        _ => {}
    }
    let id = u32::try_from(args.number("denuncia")?).ok()?;
    Some(match action {
        "ampliar" => {
            let link = args.text("mensaje")?;
            args.finish()?;
            let Some(link) = message(link, inbox.guild) else {
                return Some(LINK.into());
            };
            if !enabled(history).await {
                return Some(PAUSED.into());
            }
            answer(
                inbox.change(|r| r.extend(id, actor.id, link, now)),
                format!("Agregué el mensaje a la denuncia `{id}`."),
            )
        }
        "retirar" => {
            args.finish()?;
            answer(
                inbox.change(|r| r.withdraw(id, actor.id, now)),
                format!(
                    "Retiré la denuncia `{id}`. El equipo ya no puede verla y borré los mensajes que señalaste. El resto se borra en 24 horas."
                ),
            )
        }
        "resolver" => {
            let finding = parse(&FINDINGS, args.text("resultado")?)?;
            let number = optional(&mut args, "caso")?;
            args.finish()?;
            // Antes de consultar el historial, para no contestar sobre casos a quien no corresponde.
            if let Err(error) = inbox.read(|r| r.report(id, actor, now).map(|_| ())) {
                return Some(explain(error));
            }
            let case = match number {
                Some(number) => match case(history, number, now).await {
                    Some(case) => Some(case),
                    None => return Some(NO_CASE.into()),
                },
                None => None,
            };
            if case.is_some() && finding != Finding::Action {
                return Some("Solo se vincula un `caso` cuando se tomaron medidas.".into());
            }
            answer(
                inbox.change(|r| r.resolve(id, actor, finding, case.as_ref(), now)),
                format!(
                    "Denuncia `{id}` resuelta: {}. No apliqué ninguna sanción. Quien denunció solo ve que se revisó.",
                    label(&FINDINGS, finding)
                ),
            )
        }
        _ => return None,
    })
}

/// Permiso nativo de la persona elegida, según lo que informa Discord en este pedido.
fn moderates(command: &CommandInteraction, user: UserId) -> bool {
    let resolved = &command.data.resolved;
    let person = resolved.users.get(&user).is_some_and(|user| !user.bot);
    let member = resolved.members.get(&user);
    let permissions = member.and_then(|member| member.permissions);
    person
        && permissions.is_some_and(|granted| {
            granted.intersects(Permissions::ADMINISTRATOR | Permissions::MODERATE_MEMBERS)
        })
}

async fn overview(
    inbox: &Inbox,
    history: &HistoryStore,
    actor: Actor,
    page: usize,
    now: i64,
) -> String {
    let (_, own) = inbox.owned(UserId::new(actor.id), now);
    let filter = Filter {
        target: Some(actor.id),
        ..Filter::default()
    };
    let sanctions = history.read(|h| {
        let cases = h.search(filter, now).filter(|case| {
            let appealed = own.iter().any(|a| a.sanction.event == case.act.event);
            rules::appealable(case, now) && !appealed
        });
        let line = |case: &Case| {
            format!(
                "Caso `{}` · {} · <t:{}:d> · hasta <t:{}:f>",
                case.id,
                kind_label(case.act.kind),
                case.act.at,
                h.expires(case)
                    .min(case.act.at.saturating_add(APPEAL_DAYS * 86_400))
            )
        };
        cases.take(OWN).map(line).collect::<Vec<_>>()
    });
    let sanctions = sanctions.await;
    let mut parts = Vec::new();
    if !own.is_empty() {
        let lines: Vec<_> = own.iter().take(OWN).map(appeal_line).collect();
        parts.push(format!("**Tus apelaciones**\n{}", lines.join("\n")));
    }
    if !sanctions.is_empty() {
        parts.push(format!(
            "**Sanciones que podés apelar con `/apelacion abrir`**\n{}",
            sanctions.join("\n")
        ));
    }
    let queue: Vec<_> = inbox.read(|reviews| {
        let queue = reviews.appeal_queue(actor, now);
        let line = |a: &Appeal| {
            format!(
                "`{}` · <@{}> · {} · {}{}",
                a.id,
                a.owner,
                kind_label(a.sanction.kind),
                handler(a.reviewer),
                late(a.overdue(now))
            )
        };
        queue.map(line).collect()
    });
    if !queue.is_empty() {
        parts.push(paged("Apelaciones por revisar", &queue, page));
    }
    if parts.is_empty() {
        return "No hay apelaciones ni sanciones apelables que puedas consultar.".into();
    }
    parts.join("\n")
}

async fn appeal(
    command: &CommandInteraction,
    inbox: &Inbox,
    history: &HistoryStore,
    actor: Actor,
    now: i64,
) -> Option<String> {
    let (action, mut args) = Args::of(command)?;
    match action {
        "abrir" => {
            let number = u32::try_from(args.number("caso")?).ok()?;
            let ground = parse(&GROUNDS, args.text("motivo")?)?;
            let owner = args.person("persona").map_or(actor.id, UserId::get);
            args.finish()?;
            if owner != actor.id && !actor.staff {
                return Some(explain(Error::Forbidden));
            }
            if !enabled(history).await {
                return Some(PAUSED.into());
            }
            let missing = if owner == actor.id {
                NOT_YOURS
            } else {
                NO_CASE
            };
            let Some(case) = case(history, number, now).await else {
                return Some(missing.into());
            };
            let event = command.id.get();
            let filed = inbox.change(|r| r.contest(event, actor, owner, &case, ground, now));
            return Some(match filed {
                Err(error) => error.into(),
                Ok(Err(Error::Unknown)) if owner == actor.id => NOT_YOURS.into(),
                Ok(Err(Error::Unknown)) => explain(Error::Mismatch),
                Ok(Err(Error::Invalid)) => {
                    "Solo se apelan silencios, expulsiones y baneos que se hayan aplicado.".into()
                }
                Ok(Err(error)) => explain(error),
                Ok(Ok(id)) => format!(
                    "**Apelación {id} abierta**\nLa revisa una persona distinta de quien sancionó. La sanción sigue vigente mientras tanto.\nSeguila con `/apelacion ver apelacion:{id}`. Se conserva hasta {OPEN_DAYS} días, o {DONE_DAYS} desde que termine."
                ),
            });
        }
        "ver" => {
            let id = optional(&mut args, "apelacion")?;
            let page = page(&mut args)?;
            args.finish()?;
            let Some(id) = id else {
                return Some(overview(inbox, history, actor, page, now).await);
            };
            return Some(inbox.read(|reviews| match reviews.appeal(id, actor, now) {
                Ok(appeal) => describe(appeal, appeal.owner != actor.id, inbox.guild, now),
                Err(error) => explain(error),
            }));
        }
        _ => {}
    }
    let id = u32::try_from(args.number("apelacion")?).ok()?;
    Some(match action {
        "responder" => {
            let statement = parse(&STATEMENTS, args.text("respuesta")?)?;
            let link = args.text("mensaje");
            args.finish()?;
            let link = match link.map(|text| message(text, inbox.guild)) {
                Some(None) => return Some(LINK.into()),
                other => other.flatten(),
            };
            let new = Answer {
                event: command.id.get(),
                statement,
                link,
            };
            match inbox.change(|r| r.reply(id, actor, new, now)) {
                Ok(Err(Error::Invalid)) => "Esa respuesta es de la otra parte. Las que empiezan con «Equipo» son de quien revisa, sin enlace. Las demás son de quien apela.".into(),
                result => answer(result, format!("Respuesta guardada en la apelación `{id}`.")),
            }
        }
        "asignar" => {
            let person = args.person("persona");
            args.finish()?;
            let reviewer = person.unwrap_or(command.user.id);
            if !actor.staff {
                return Some(explain(Error::Forbidden));
            }
            if reviewer != command.user.id && !moderates(command, reviewer) {
                return Some("Esa persona no tiene **Aislar temporalmente a miembros**. Si modera por un acceso delegado, tiene que tomarla con `/apelacion asignar`.".into());
            }
            answer(
                inbox.change(|r| r.assign(id, actor, reviewer.get(), now)),
                format!("La apelación `{id}` queda a cargo de <@{reviewer}>. El bot no le avisa."),
            )
        }
        "decidir" => {
            let decision = parse(&DECISIONS, args.text("decision")?)?;
            args.finish()?;
            if !actor.staff {
                return Some(explain(Error::Forbidden));
            }
            let number = inbox.read(|r| r.appeal(id, actor, now).map(|a| a.sanction.case));
            let number = match number {
                Ok(number) => number,
                Err(error) => return Some(explain(error)),
            };
            let current = case(history, number, now).await;
            let next = match decision {
                Decision::Uphold => "La sanción sigue igual.",
                _ => "No cambié la sanción. Una persona con permiso tiene que hacerlo a mano.",
            };
            answer(
                inbox.change(|r| r.decide(id, actor, decision, current.as_ref(), now)),
                format!(
                    "Apelación `{id}`: {}. {next}\nDespués podés cerrarla con `/apelacion cerrar`.",
                    label(&DECISIONS, decision)
                ),
            )
        }
        "cerrar" => {
            args.finish()?;
            answer(
                inbox.change(|r| r.close(id, actor, now)),
                format!("Apelación `{id}` cerrada. Esa sanción no se puede volver a apelar."),
            )
        }
        _ => return None,
    })
}
