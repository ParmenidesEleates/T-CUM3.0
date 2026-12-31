// SPDX-License-Identifier: AGPL-3.0-only
//! `/registro` y `/caso`. El primero decide qué se guarda. El segundo lo consulta y lo corrige.
use bot_application::history::{
    Case, Correction, Error, Filter, History, Kind, MAX_CASES, MAX_CHANGES, MAX_DAYS, MAX_EXCLUDED,
    MAX_LINKS, MAX_NOTES, MAX_TEXT, MIN_DAYS, Outcome, Previous, Reason, Rules,
};
use serenity::all::{
    ChannelId, ChannelType, CommandInteraction, CommandOptionType, CreateAllowedMentions,
    CreateCommandOption, CreateMessage, Http,
};

use crate::{
    args::{Args, INVALID},
    history_store::{self as keys, HistoryStore},
    info::escape,
    report,
};

#[cfg(test)]
mod tests;

const PER_PAGE: usize = 5;
pub const UNAVAILABLE: &str = "El historial de moderación no está disponible en esta instalación. Hacen falta una carpeta y una clave de datos. La ventana o el registro del bot indica el motivo.";
const UNKNOWN: &str = "No existe ese caso o ya venció.";

pub fn kind_label(kind: Kind) -> &'static str {
    match kind {
        Kind::Timeout => "Silencio",
        Kind::EndTimeout => "Fin del silencio",
        Kind::Kick => "Expulsión",
        Kind::Ban => "Baneo",
        Kind::Unban => "Desbaneo",
        Kind::Purge => "Limpieza de mensajes",
    }
}

pub fn reason_label(reason: Reason) -> &'static str {
    match reason {
        Reason::Unspecified => "Sin indicar",
        Reason::Spam => "Spam o publicidad",
        Reason::Harassment => "Acoso o insultos",
        Reason::Content => "Contenido no permitido",
        Reason::Impersonation => "Suplantación o engaño",
        Reason::Other => "Otro",
    }
}

pub fn outcome_label(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Pending => "en curso",
        Outcome::Done => "hecha",
        Outcome::Failed => "rechazada por Discord",
        Outcome::Uncertain => "⚠️ sin confirmar",
    }
}

fn sub(name: &str, text: &str) -> CreateCommandOption {
    CreateCommandOption::new(CommandOptionType::SubCommand, name, text)
}

fn kinds(name: &str, text: &str) -> CreateCommandOption {
    let option = CreateCommandOption::new(CommandOptionType::String, name, text);
    Kind::ALL.into_iter().fold(option, |option, kind| {
        option.add_string_choice(kind_label(kind), keys::kind_key(kind))
    })
}

fn reasons(text: &str) -> CreateCommandOption {
    let option = CreateCommandOption::new(CommandOptionType::String, "motivo", text);
    let offered = Reason::ALL.into_iter().skip(1);
    offered.fold(option, |option, reason| {
        option.add_string_choice(reason_label(reason), keys::reason_key(reason))
    })
}

pub fn options() -> Vec<CreateCommandOption> {
    use CommandOptionType::{Boolean, Channel, Integer};
    let channel = |text: &str| {
        CreateCommandOption::new(Channel, "canal", text)
            .channel_types(vec![ChannelType::Text, ChannelType::News])
    };
    let flag = |name: &str, text: &str| CreateCommandOption::new(Boolean, name, text);
    vec![
        sub(
            "activar",
            "Empezá a guardar las sanciones hechas con el bot.",
        )
        .add_sub_option(
            flag(
                "confirmar",
                "Elegí verdadero si la comunidad sabe que se guardan.",
            )
            .required(true),
        ),
        sub(
            "pausar",
            "Dejá de guardar casos nuevos sin borrar los anteriores.",
        ),
        sub("consultar", "Consultá qué se guarda y por cuánto tiempo."),
        sub(
            "destino",
            "Elegí un canal para avisar cada caso, sin personas.",
        )
        .add_sub_option(channel("Canal del equipo. Si no elegís, deja de avisar.")),
        sub("tipos", "Elegí qué acciones se guardan.")
            .add_sub_option(kinds("accion", "Acción.").required(true))
            .add_sub_option(flag("guardar", "Verdadero para guardarla.").required(true)),
        sub("excluir", "Dejá de guardar lo que se haga desde un canal.")
            .add_sub_option(channel("Canal.").required(true))
            .add_sub_option(flag("excluir", "Falso para volver a guardar.").required(true)),
        sub("retencion", "Elegí cuántos días se conserva cada caso.")
            .add_sub_option(
                CreateCommandOption::new(Integer, "dias", "Días desde la fecha del caso.")
                    .min_int_value(MIN_DAYS.into())
                    .max_int_value(MAX_DAYS.into())
                    .required(true),
            )
            .add_sub_option(flag(
                "confirmar",
                "Hace falta si el plazo nuevo borra casos guardados.",
            )),
    ]
}

pub fn case_options() -> Vec<CreateCommandOption> {
    use CommandOptionType::{Boolean, Integer, String, User};
    let number = |name: &str, text: &str| {
        CreateCommandOption::new(Integer, name, text)
            .min_int_value(1)
            .required(true)
    };
    let case = || number("caso", "Número del caso.");
    vec![
        sub("buscar", "Buscá casos, del más reciente al más antiguo.")
            .add_sub_option(CreateCommandOption::new(
                User,
                "persona",
                "Persona afectada. También acepta un ID.",
            ))
            .add_sub_option(CreateCommandOption::new(
                User,
                "responsable",
                "Quién actuó.",
            ))
            .add_sub_option(kinds("accion", "Acción."))
            .add_sub_option(CreateCommandOption::new(
                Boolean,
                "abiertos",
                "Verdadero para omitir los resueltos.",
            ))
            .add_sub_option(
                CreateCommandOption::new(Integer, "pagina", "Número de página.").min_int_value(1),
            ),
        sub("ver", "Consultá un caso completo.")
            .add_sub_option(case())
            .add_sub_option(
                CreateCommandOption::new(Integer, "pagina", "Página de notas y correcciones.")
                    .min_int_value(1),
            ),
        sub("motivo", "Indicá el motivo de un caso abierto.")
            .add_sub_option(case())
            .add_sub_option(reasons("Motivo.").required(true)),
        sub("nota", "Agregá contexto a un caso abierto.")
            .add_sub_option(case())
            .add_sub_option(
                CreateCommandOption::new(String, "texto", "Lo lee el equipo de moderación.")
                    .max_length(MAX_TEXT as u16)
                    .required(true),
            ),
        sub("relacionar", "Vinculá dos casos abiertos.")
            .add_sub_option(case())
            .add_sub_option(number("otro", "Número del otro caso.")),
        sub(
            "resolver",
            "Cerrá un caso. Después solo se puede rectificar.",
        )
        .add_sub_option(case()),
        sub(
            "rectificar",
            "Corregí un caso. El valor anterior queda a la vista.",
        )
        .add_sub_option(case())
        .add_sub_option(reasons("Motivo correcto."))
        .add_sub_option(
            CreateCommandOption::new(String, "resultado", "Qué pasó en realidad.")
                .add_string_choice("La acción se hizo", keys::outcome_key(Outcome::Done))
                .add_string_choice("La acción no se hizo", keys::outcome_key(Outcome::Failed)),
        ),
    ]
}

fn explain(error: Error) -> String {
    match error {
        Error::Clock => "La hora del equipo del bot es incorrecta. No hice ningún cambio.".into(),
        Error::Full => format!(
            "Se alcanzó un límite: {MAX_CASES} casos, {MAX_NOTES} notas, {MAX_LINKS} vínculos o {MAX_CHANGES} correcciones por caso."
        ),
        Error::Unknown => UNKNOWN.into(),
        Error::Resolved => "Ese caso está resuelto. Para corregirlo usá `/caso rectificar`.".into(),
        Error::Pending => {
            "La acción de ese caso todavía está en curso. Probá en un momento.".into()
        }
        Error::Same => "Ya estaba así. No hice ningún cambio.".into(),
        Error::Invalid | Error::Corrupt => INVALID.into(),
    }
}

fn overview(history: &History, now: i64) -> String {
    let rules = history.rules();
    let state = if rules.enabled { "activo" } else { "en pausa" };
    let kept: Vec<_> = Kind::ALL
        .into_iter()
        .filter(|kind| !rules.ignored.contains(kind))
        .map(kind_label)
        .collect();
    let kept = if kept.is_empty() {
        "ninguna".into()
    } else {
        kept.join(", ")
    };
    let destination = rules
        .destination
        .map_or("ninguno".into(), |id| format!("<#{id}>"));
    let mut text = format!(
        "**Registro {state}**\nCasos guardados: {} de {MAX_CASES}\nSe conservan: {} días\nAcciones: {kept}\nCanal de avisos: {destination}",
        history.search(Filter::default(), now).count(),
        rules.days,
    );
    if !rules.excluded.is_empty() {
        let excluded: Vec<_> = rules.excluded.iter().map(|id| format!("<#{id}>")).collect();
        text.push_str(&format!("\nCanales excluidos: {}", excluded.join(" ")));
    }
    let doubtful = history.search(Filter::default(), now);
    let doubtful = doubtful.filter(|case| case.outcome == Outcome::Uncertain);
    let doubtful = doubtful.count();
    if doubtful > 0 {
        text.push_str(&format!(
            "\n⚠️ Casos sin confirmar: {doubtful}. Comprobá qué pasó con `/caso buscar` y Discord antes de que venza el plazo. Los casos sin confirmar también vencen."
        ));
    }
    text + "\nLos lee quien tenga **Aislar temporalmente a miembros**. Solo se guardan las acciones hechas con el bot."
}

/// Guarda nuevas reglas y devuelve el texto de éxito.
async fn configure(
    store: &HistoryStore,
    edit: impl FnOnce(&mut Rules) -> Result<String, String>,
) -> String {
    let mut text = Err(INVALID.to_owned());
    let changed = store.change(|history| {
        let mut rules = history.rules().clone();
        text = edit(&mut rules);
        match text {
            Ok(_) => history.configure(rules),
            Err(_) => Err(Error::Invalid),
        }
    });
    match (changed.await, text) {
        (Err(error), _) => error.into(),
        (Ok(_), Err(reason)) => reason,
        (Ok(Err(error)), _) => explain(error),
        (Ok(Ok(())), Ok(text)) => text,
    }
}

/// Atiende `/registro`. La aplicación ya comprobó el permiso.
pub async fn run(command: &CommandInteraction, store: Option<&HistoryStore>, now: i64) -> String {
    let Some(store) = store else {
        return UNAVAILABLE.into();
    };
    rules(command, store, now)
        .await
        .unwrap_or_else(|| INVALID.into())
}

async fn rules(command: &CommandInteraction, store: &HistoryStore, now: i64) -> Option<String> {
    let (action, mut args) = Args::of(command)?;
    Some(match action {
        "consultar" => {
            args.finish()?;
            store.read(|history| overview(history, now)).await
        }
        "activar" => {
            let confirmed = args.flag("confirmar")?;
            args.finish()?;
            if !confirmed {
                return Some(
                    "No activé nada. El registro guarda la cuenta afectada, quién actuó, la acción y la fecha. Avisale a la comunidad y repetí el comando con `confirmar` en verdadero."
                        .into(),
                );
            }
            configure(store, |rules| {
                rules.enabled = true;
                Ok(format!(
                    "**Registro activo**\nGuardo las próximas acciones de moderación hechas con el bot durante {} días: cuenta afectada, responsable, acción, canal y fecha. No guardo mensajes ni el texto del motivo.\nLos lee quien tenga **Aislar temporalmente a miembros**, con `/caso`.",
                    rules.days
                ))
            })
            .await
        }
        "pausar" => {
            args.finish()?;
            // Tiene que servir aunque el disco esté lleno, para poder volver a moderar.
            let paused = store.force(|history| {
                let mut rules = history.rules().clone();
                let was = std::mem::replace(&mut rules.enabled, false);
                was && history.configure(rules).is_ok()
            });
            match paused.await {
                Ok(()) => "Registro en pausa. Los casos anteriores se conservan hasta su vencimiento y se pueden consultar.".into(),
                Err(_) => "Registro en pausa, pero no pude guardarlo en el equipo del bot. Voy a reintentarlo. Si el bot se reinicia antes, puede volver activo.".into(),
            }
        }
        "destino" => {
            let channel = args.channel("canal");
            args.finish()?;
            configure(store, |rules| {
                rules.destination = channel.map(ChannelId::get);
                Ok(match channel {
                    Some(channel) => format!(
                        "Voy a avisar cada caso en <#{channel}>, con el número, la acción y el resultado. No nombro a nadie."
                    ),
                    None => "Dejé de avisar los casos en un canal.".into(),
                })
            })
            .await
        }
        "tipos" => {
            let kind = keys::kind(args.text("accion")?)?;
            let keep = args.flag("guardar")?;
            args.finish()?;
            configure(store, |rules| {
                rules.ignored.retain(|other| *other != kind);
                if !keep {
                    rules.ignored.push(kind);
                }
                let verb = if keep { "Guardo" } else { "Dejo de guardar" };
                Ok(format!("{verb} esta acción: {}.", kind_label(kind)))
            })
            .await
        }
        "excluir" => {
            let channel = args.channel("canal")?;
            let exclude = args.flag("excluir")?;
            args.finish()?;
            configure(store, |rules| {
                rules.excluded.retain(|other| *other != channel.get());
                if !exclude {
                    return Ok(format!(
                        "Vuelvo a guardar lo que se haga desde <#{channel}>."
                    ));
                }
                if rules.excluded.len() >= MAX_EXCLUDED {
                    return Err(format!("Ya hay {MAX_EXCLUDED} canales excluidos."));
                }
                rules.excluded.push(channel.get());
                Ok(format!("No guardo las acciones hechas desde <#{channel}>."))
            })
            .await
        }
        "retencion" => {
            let days = u16::try_from(args.number("dias")?).ok()?;
            let confirmed = args.flag("confirmar") == Some(true);
            args.finish()?;
            let mut lost = 0;
            let changed = store.change(|history| {
                let mut rules = history.rules().clone();
                rules.days = days;
                let count = |history: &History| history.search(Filter::default(), now).count();
                // Al ampliar el plazo, no recuperar casos vencidos entre limpiezas.
                history.expire(now);
                let before = count(history);
                history.configure(rules)?;
                lost = before - count(history);
                if lost > 0 && !confirmed {
                    return Err(Error::Full);
                }
                history.expire(now);
                Ok(())
            });
            match changed.await {
                Err(error) => error.into(),
                Ok(Err(Error::Full)) => format!(
                    "No cambié nada. Con ese plazo se borran {lost} casos y no se puede deshacer. Para seguir, repetí el comando con `confirmar` en verdadero."
                ),
                Ok(Err(error)) => explain(error),
                Ok(Ok(())) => {
                    format!("Cada caso se conserva {days} días. Casos borrados ahora: {lost}.")
                }
            }
        }
        _ => return None,
    })
}

fn person(id: Option<u64>) -> String {
    id.map_or("varias personas".into(), |id| format!("<@{id}>"))
}

fn line(case: &Case) -> String {
    let closed = if case.resolved { " · resuelto" } else { "" };
    format!(
        "\n`{}` · {} a {} · {} · <t:{}:d>{closed}",
        case.id,
        kind_label(case.act.kind),
        person(case.act.target),
        outcome_label(case.outcome),
        case.act.at,
    )
}

fn listed(history: &History, filter: Filter, page: usize, now: i64) -> String {
    let found: Vec<_> = history.search(filter, now).collect();
    if found.is_empty() {
        return "No hay casos con esas condiciones.".into();
    }
    let pages = found.len().div_ceil(PER_PAGE);
    let Some(shown) = page
        .checked_sub(1)
        .and_then(|p| found.chunks(PER_PAGE).nth(p))
    else {
        return format!("Esa página no existe. Hay {pages}.");
    };
    let mut text = format!("**Casos encontrados: {}**", found.len());
    for case in shown {
        text.push_str(&line(case));
    }
    if pages > 1 {
        text.push_str(&format!("\nPágina {page} de {pages}"));
    }
    text
}

fn describe(history: &History, case: &Case, page: usize) -> String {
    let state = if case.resolved { "resuelto" } else { "abierto" };
    let mut text = format!(
        "**Caso {} · {} · {state}**\nPersona: {}\nResponsable: <@{}>\nCanal: <#{}>\nFecha: <t:{}:f>\nMotivo: {}\nResultado: {}\nVence: <t:{}:R>",
        case.id,
        kind_label(case.act.kind),
        person(case.act.target),
        case.act.author,
        case.act.channel,
        case.act.at,
        reason_label(case.reason),
        outcome_label(case.outcome),
        history.expires(case),
    );
    if !case.links.is_empty() {
        let links: Vec<_> = case.links.iter().map(|id| format!("`{id}`")).collect();
        text.push_str(&format!("\nRelacionado con: {}", links.join(" ")));
    }
    // Hasta 1024 unidades del mensaje se reservan al enlace de fuentes.
    // Cada nota escapada ocupa como máximo 600 más su atribución.
    let mut pages = Vec::new();
    let mut append = |line: String| {
        if text.encode_utf16().count() + line.encode_utf16().count() > 850 {
            pages.push(std::mem::replace(
                &mut text,
                format!("**Caso {}**", case.id),
            ));
        }
        text.push_str(&line);
    };
    for change in case.changes.iter().rev() {
        let old = match change.previous {
            Previous::Reason(old) => format!("motivo «{}»", reason_label(old)),
            Previous::Outcome(old) => format!("resultado «{}»", outcome_label(old)),
        };
        append(format!(
            "\nAntes: {old} · cambió <@{}> <t:{}:d>",
            change.author, change.at
        ));
    }
    for note in case.notes.iter().rev() {
        append(format!(
            "\nNota de <@{}> <t:{}:d>: {}",
            note.author,
            note.at,
            escape(&note.text)
        ));
    }
    pages.push(text);
    let count = pages.len();
    let Some(mut shown) = page
        .checked_sub(1)
        .and_then(|index| pages.into_iter().nth(index))
    else {
        return format!("Esa página no existe. Hay {count}.");
    };
    if count > 1 {
        shown.push_str(&format!(
            "\nPágina {page} de {count} · `/caso ver caso:{} pagina:…`",
            case.id
        ));
    }
    shown
}

/// Atiende `/caso`. La aplicación ya comprobó el permiso.
pub async fn cases(command: &CommandInteraction, store: Option<&HistoryStore>, now: i64) -> String {
    let Some(store) = store else {
        return UNAVAILABLE.into();
    };
    case(command, store, now)
        .await
        .unwrap_or_else(|| INVALID.into())
}

async fn case(command: &CommandInteraction, store: &HistoryStore, now: i64) -> Option<String> {
    let author = command.user.id.get();
    let (action, mut args) = Args::of(command)?;
    if action == "buscar" {
        let kind = match args.text("accion") {
            Some(key) => Some(keys::kind(key)?),
            None => None,
        };
        let filter = Filter {
            target: args.person("persona").map(|id| id.get()),
            author: args.person("responsable").map(|id| id.get()),
            kind,
            open_only: args.flag("abiertos") == Some(true),
        };
        let page = usize::try_from(args.number("pagina").unwrap_or(1)).ok()?;
        args.finish()?;
        return Some(store.read(|h| listed(h, filter, page, now)).await);
    }
    let id = u32::try_from(args.number("caso")?).ok()?;
    let (changed, done) = match action {
        "ver" => {
            let page = usize::try_from(args.number("pagina").unwrap_or(1)).ok()?;
            args.finish()?;
            let shown = store.read(|h| h.find(id, now).map(|case| describe(h, case, page)));
            return Some(shown.await.unwrap_or_else(|| UNKNOWN.into()));
        }
        "motivo" => {
            let reason = keys::reason(args.text("motivo")?)?;
            args.finish()?;
            let changed = store.change(|h| h.classify(id, author, reason, now));
            (changed.await, "Motivo guardado")
        }
        "nota" => {
            let text = args.text("texto")?.trim();
            args.finish()?;
            let changed = store.change(|h| h.annotate(id, author, text, now));
            (changed.await, "Nota guardada")
        }
        "relacionar" => {
            let other = u32::try_from(args.number("otro")?).ok()?;
            args.finish()?;
            let changed = store.change(|h| h.link(id, other, now));
            (changed.await, "Casos vinculados")
        }
        "resolver" => {
            args.finish()?;
            (store.change(|h| h.resolve(id, now)).await, "Caso resuelto")
        }
        "rectificar" => {
            let correction = match (args.text("motivo"), args.text("resultado")) {
                (Some(key), None) => Correction::Reason(keys::reason(key)?),
                (None, Some(key)) => Correction::Outcome(keys::outcome(key)?),
                (None, None) => {
                    args.finish()?;
                    return Some("Elegí qué corregir: `motivo` o `resultado`.".into());
                }
                _ => return Some("Corregí el motivo y el resultado por separado.".into()),
            };
            args.finish()?;
            let changed = store.change(|h| h.rectify(id, author, correction, now));
            (changed.await, "Caso rectificado")
        }
        _ => return None,
    };
    Some(match changed {
        Err(error) => error.into(),
        Ok(Err(error)) => explain(error),
        Ok(Ok(())) => format!("{done}. Consultalo con `/caso ver caso:{id}`."),
    })
}

/// Avisa en el canal elegido. No nombra a nadie, porque ver el canal no da acceso al historial.
pub async fn announce(http: &Http, store: &HistoryStore, id: u32, now: i64) {
    let notice = store.read(|history| {
        let channel = history.rules().destination?;
        let case = history.find(id, now)?;
        let (kind, outcome) = (kind_label(case.act.kind), outcome_label(case.outcome));
        Some((channel, format!("Caso `{id}` · {kind} · {outcome}")))
    });
    let Some((channel, text)) = notice.await else {
        return;
    };
    let message = CreateMessage::new()
        .content(text)
        .allowed_mentions(CreateAllowedMentions::new());
    if let Err(error) = ChannelId::new(channel).send_message(http, message).await {
        report("avisar un caso", error);
    }
}
