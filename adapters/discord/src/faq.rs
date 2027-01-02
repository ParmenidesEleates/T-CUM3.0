// SPDX-License-Identifier: AGPL-3.0-only
//! `/faq`: respuestas que revisó el equipo. Cualquiera busca en privado y puede sugerir, pero nada
//! se publica sin que alguien lo apruebe. No lee los casos de soporte.
use bot_application::{
    FaqAction,
    faq::{Error, Faq, MAX_ANSWER, MAX_ENTRIES, MAX_QUESTION, MAX_SUGGESTIONS, PER_PERSON, TERM},
};
use serenity::all::{CommandInteraction, CommandOptionType, CreateCommandOption, GuildId, Http};

use crate::{
    args::{Args, INVALID},
    attendance,
    attention_store::AttentionStore,
    info::escape,
    visibility::{names_a_channel, page, paged},
};

#[cfg(test)]
mod tests;

const CHANNEL: &str = "No guardo menciones ni enlaces a canales, porque podrían verlos personas que no tienen acceso. Para eso está `/directorio`.";

pub fn options() -> Vec<CreateCommandOption> {
    use CommandOptionType::{Integer, String as Text, SubCommand};
    let action = |name: &str, text: &str| CreateCommandOption::new(SubCommand, name, text);
    let question = |text: &str| {
        CreateCommandOption::new(Text, "pregunta", text).max_length(MAX_QUESTION as u16)
    };
    let answer = |text: &str| {
        CreateCommandOption::new(Text, "respuesta", text).max_length(MAX_ANSWER as u16)
    };
    let number = |name: &str, text: &str| {
        CreateCommandOption::new(Integer, name, text)
            .min_int_value(1)
            .max_int_value(u64::from(u32::MAX))
    };
    vec![
        action(
            "crear",
            "Gestión: publicá una respuesta o revisá las sugerencias.",
        )
        .add_sub_option(question(
            "Pregunta. Sin opciones, te muestro las sugerencias.",
        ))
        .add_sub_option(answer("Respuesta que va a leer cualquiera."))
        .add_sub_option(number(
            "sugerencia",
            "Sugerencia que aprobás. Completa lo que no escribas.",
        ))
        .add_sub_option(number("pagina", "Página de las sugerencias.")),
        action("editar", "Gestión: cambiá una respuesta publicada.")
            .add_sub_option(number("numero", "Número que muestra la búsqueda.").required(true))
            .add_sub_option(question("Pregunta nueva."))
            .add_sub_option(answer("Respuesta nueva."))
            .add_sub_option(number(
                "sugerencia",
                "Sugerencia de la que tomás la respuesta.",
            )),
        action("buscar", "Buscá en las preguntas frecuentes.")
            .add_sub_option(
                CreateCommandOption::new(
                    Text,
                    "texto",
                    "Qué buscás. Si no escribís, las muestro todas.",
                )
                .max_length(MAX_QUESTION as u16),
            )
            .add_sub_option(number("pagina", "Número de página.")),
        action(
            "sugerir",
            "Proponé una pregunta. El equipo la revisa y ve que es tuya.",
        )
        .add_sub_option(question("Qué pregunta falta. No pongas datos privados.").required(true))
        .add_sub_option(answer("Respuesta que proponés. Es opcional.")),
        action(
            "retirar",
            "Gestión: quitá una respuesta o descartá una sugerencia.",
        )
        .add_sub_option(
            number("numero", "Número de la respuesta o de la sugerencia.").required(true),
        ),
    ]
}

pub fn action(command: &CommandInteraction) -> FaqAction {
    match command.data.options.as_slice() {
        [] => FaqAction::Use,
        [action] if matches!(action.name.as_str(), "buscar" | "sugerir") => FaqAction::Use,
        _ => FaqAction::Manage,
    }
}

fn explain(error: Error) -> String {
    match error {
        Error::NotFound => "No hay una respuesta con ese número. Miralo en `/faq buscar`.".into(),
        Error::NoSuggestion => "No hay una sugerencia con ese número, o ya venció. Miralas con `/faq crear`, sin opciones.".into(),
        Error::Taken(id) => format!("Esa pregunta ya está publicada con el número {id}. Cambiala con `/faq editar`."),
        Error::Full => format!("Llegaste al máximo: {MAX_ENTRIES} respuestas y {MAX_SUGGESTIONS} sugerencias. No guardé nada."),
        Error::Patience => format!("Ya tenés {PER_PERSON} sugerencias esperando. Cuando el equipo revise alguna, podés mandar otra."),
        Error::InvalidQuestion => format!("Escribí una pregunta de hasta {MAX_QUESTION} unidades UTF-16. No guardé nada."),
        Error::InvalidAnswer => format!("Escribí una respuesta de hasta {MAX_ANSWER} unidades UTF-16. No guardé nada."),
        Error::Same => "No cambiaste nada. Escribí la pregunta, la respuesta o elegí una sugerencia.".into(),
        Error::Clock | Error::Corrupt => INVALID.into(),
    }
}

/// Protege cada renglón por separado para no perder los saltos.
fn prose(text: &str) -> String {
    let lines: Vec<_> = text.lines().map(escape).collect();
    lines.join("\n")
}

fn suggestions(faq: &Faq, page: usize, now: i64) -> String {
    let lines: Vec<_> = faq
        .suggestions()
        .iter()
        .filter(|one| now < one.at.saturating_add(TERM))
        .map(|one| {
            let answer = if one.answer.is_empty() {
                "*Sin respuesta propuesta*".into()
            } else {
                prose(&one.answer)
            };
            format!(
                "**#{} · {}**\nDe <@{}> · <t:{}:R>\n{answer}",
                one.id,
                escape(&one.question),
                one.person,
                one.at
            )
        })
        .collect();
    if lines.is_empty() {
        return "No hay sugerencias para revisar. Para publicar una respuesta, completá `pregunta` y `respuesta`.".into();
    }
    let title = "**Sugerencias sin publicar**\nAprobalas con `/faq crear` o `/faq editar` y su número. Descartalas con `/faq retirar`.";
    paged(title, &lines, page, "/faq crear")
}

/// Todo lo que necesita una orden.
pub struct Desk<'a> {
    pub departures: &'a attendance::Departures,
    pub http: &'a Http,
    pub command: &'a CommandInteraction,
    pub guild: GuildId,
    pub store: &'a AttentionStore,
    pub now: i64,
}

impl Desk<'_> {
    pub async fn run(&self) -> String {
        if action(self.command) == FaqAction::Manage
            && let Err(text) =
                attendance::manages(self.http, self.guild, self.command.user.id).await
        {
            return text.into();
        }
        self.answer().await.unwrap_or_else(|| INVALID.into())
    }

    fn edit(
        &self,
        done: impl FnOnce(u32) -> String,
        edit: impl FnOnce(&mut Faq) -> Result<u32, Error>,
    ) -> String {
        match self.store.change_now(|book| {
            if !self
                .departures
                .allows(self.command.user.id, self.command.id)
            {
                return Err(
                    "El pedido es anterior a tu salida del servidor. Volvé a enviarlo.".to_owned(),
                );
            }
            edit(&mut book.faq).map_err(explain)
        }) {
            Ok(Ok(id)) => done(id),
            Ok(Err(text)) => text,
            Err(error) => error.into(),
        }
    }

    async fn answer(&self) -> Option<String> {
        let (action, mut args) = Args::of(self.command)?;
        let now = self.now;
        let id = |number: Option<i64>| match number {
            Some(number) => u32::try_from(number).ok().map(Some),
            None => Some(None),
        };
        match action {
            "crear" if args.is_empty() => {
                Some(self.store.read(|book| suggestions(&book.faq, 1, now)).await)
            }
            "crear" | "editar" => {
                let target = id(args.number("numero"))?;
                let (question, answer) = (args.text("pregunta"), args.text("respuesta"));
                let from = id(args.number("sugerencia"))?;
                if action == "crear" && question.is_none() && answer.is_none() && from.is_none() {
                    let page = page(&mut args)?;
                    args.finish()?;
                    let list = self.store.read(|book| suggestions(&book.faq, page, now));
                    return Some(list.await);
                }
                args.finish()?;
                if [question, answer]
                    .into_iter()
                    .flatten()
                    .any(names_a_channel)
                {
                    return Some(CHANNEL.into());
                }
                let text = (question, answer);
                Some(match (action, target) {
                    ("crear", None) => {
                        let done = |id| {
                            format!(
                                "Publiqué la respuesta con el número {id}. Cualquiera la encuentra con `/faq buscar`."
                            )
                        };
                        self.edit(done, |faq| faq.create(text, from, now))
                    }
                    ("editar", Some(id)) => {
                        let done = |id| format!("Cambié la respuesta {id}.");
                        self.edit(done, |faq| faq.edit(id, text, from, now).map(|()| id))
                    }
                    _ => return None,
                })
            }
            "buscar" => {
                let text = args.text("texto").unwrap_or_default();
                let page = page(&mut args)?;
                args.finish()?;
                let lines: Vec<String> = self
                    .store
                    .read(|book| {
                        let found = book.faq.search(text).into_iter();
                        let line = |entry: &bot_application::faq::Entry| {
                            let (question, answer) =
                                (escape(&entry.question), prose(&entry.answer));
                            format!("**#{} · {question}**\n{answer}", entry.id)
                        };
                        found.map(line).collect()
                    })
                    .await;
                if lines.is_empty() {
                    return Some("No encontré una respuesta. Probá con otras palabras, proponé la pregunta con `/faq sugerir` o pedí ayuda al equipo.".into());
                }
                Some(paged(
                    "**Preguntas frecuentes**",
                    &lines,
                    page,
                    "/faq buscar",
                ))
            }
            "sugerir" => {
                let (question, answer) = (args.text("pregunta")?, args.text("respuesta"));
                args.finish()?;
                if [Some(question), answer]
                    .into_iter()
                    .flatten()
                    .any(names_a_channel)
                {
                    return Some(CHANNEL.into());
                }
                if !attendance::present(self.http, self.guild, self.command.user.id).await {
                    return Some(attendance::UNCHECKED.into());
                }
                let person = self.command.user.id.get();
                let done = |_| {
                    "Guardé tu sugerencia. No se publica hasta que el equipo la apruebe. Se borra a los 30 días si nadie la revisa.".to_owned()
                };
                let suggest =
                    |faq: &mut Faq| faq.suggest(person, question, answer, now).map(|()| 0);
                Some(self.edit(done, suggest))
            }
            "retirar" => {
                let id = u32::try_from(args.number("numero")?).ok()?;
                args.finish()?;
                let done = |id| format!("Retiré la número {id}. Ya no aparece.");
                let remove = |faq: &mut Faq| {
                    // Los números no se repiten entre respuestas y sugerencias.
                    faq.remove(id)
                        .or_else(|error| faq.reject(id).map_err(|_| error))?;
                    Ok(id)
                };
                Some(self.edit(done, remove))
            }
            _ => None,
        }
    }
}
