// SPDX-License-Identifier: AGPL-3.0-only
//! Datos que el bot guarda sobre quien hace el pedido. Nunca recibe a otra persona.
use bot_application::{
    absences::Absence,
    access::{Grant, Holder},
    faq::Suggestion,
    forms::Form,
    history::{self, Filter},
    loans::Loan,
    support::{Author, Case, Move, Scope},
    warnings::Warning,
};
use serde_json::{Value, json};
use serenity::all::{
    CommandDataOptionValue, CommandInteraction, CommandOptionType, CreateAttachment,
    CreateCommandOption, GuildId, InteractionId, UserId,
};

use crate::{
    access_admin,
    access_store::AccessStore,
    attention_store::AttentionStore,
    cases::{self, CaseStore},
    community_store::CommunityStore,
    entry_store::EntryStore,
    history_store::{self as keys, HistoryStore},
    role_admin,
    vault::{Birthday, Choices, Vault},
    warnings,
    warnings::Warnings,
};

#[cfg(test)]
mod tests;

const FILE: &str = "mis-datos.json";
const INVALID: &str = "Revisá los datos del comando.";
const UNCONFIRMED: &str =
    "No borré nada. Para confirmar, repetí el comando con `confirmar` en verdadero.";
const POLICY: &str = "\n[Política de privacidad](<https://github.com/ParmenidesEleates/T-CUM3.0/blob/main/PRIVACY.md>)";
const ELSEWHERE: &str = "\nLas denuncias, apelaciones y tareas de moderación se gestionan aparte. Esta operación tampoco incluye lo que conserva Discord, los mensajes publicados ni las copias de la administración.";

pub fn options() -> Vec<CreateCommandOption> {
    use CommandOptionType::{Boolean, SubCommand};
    let action = |name: &str, text: &str| CreateCommandOption::new(SubCommand, name, text);
    vec![
        action("resumen", "Consultá qué guarda el bot sobre vos."),
        action(
            "exportar",
            "Descargá en privado lo que el bot guarda sobre vos.",
        ),
        action(
            "borrar",
            "Borrá tu cumpleaños, ausencia, casos de soporte, respuestas, sugerencias, accesos y pedido de entrada.",
        )
        .add_sub_option(
            CreateCommandOption::new(
                Boolean,
                "confirmar",
                "Elegí verdadero. No se puede deshacer.",
            )
            .required(true),
        ),
    ]
}

/// Almacenes de esta instalación. `None` si no se pudo abrir.
pub struct Sources<'a> {
    pub vault: Option<&'a Vault>,
    pub cases: Option<&'a CaseStore>,
    pub access: Option<&'a AccessStore>,
    pub history: Option<&'a HistoryStore>,
    pub entry: Option<&'a EntryStore>,
    pub community: Option<&'a CommunityStore>,
    pub attention: Option<&'a AttentionStore>,
    pub warnings: &'a Warnings,
}

/// Un almacén cerrado se distingue de uno sin datos.
// No implementar Debug. Contiene datos personales.
struct Data {
    birthday: Option<Option<(Birthday, Option<String>, Choices)>>,
    absence: Option<Option<Absence>>,
    cases: Option<Vec<Case<UserId, InteractionId>>>,
    /// Casos ajenos que tiene a cargo o movió.
    attended: Vec<(InteractionId, bool, Vec<Move<UserId>>)>,
    visible: Vec<InteractionId>,
    /// Formularios con su respuesta y sugerencias para las preguntas frecuentes.
    written: Option<(Vec<Form>, Vec<Suggestion>)>,
    grants: Option<Vec<Grant>>,
    /// Acciones de moderación sobre la persona.
    record: Option<Vec<history::Case>>,
    entry: Option<Entry>,
    warnings: Vec<Warning<InteractionId>>,
}

/// Verificación y roles con vencimiento.
// No implementar Debug. Contiene datos personales.
struct Entry {
    /// Momento en que pidió entrar, si todavía espera.
    waiting: Option<i64>,
    /// Hasta cuándo espera después de un rechazo.
    cooling: Option<i64>,
    delivering: Option<i64>,
    /// Con lo que terminó hace poco.
    loans: Vec<Loan>,
}

impl Entry {
    async fn of(store: &EntryStore, user: UserId, now: i64) -> Self {
        let person = user.get();
        store
            .read(|book| Self {
                waiting: book.admissions.waiting(person).map(|case| case.at),
                cooling: book.admissions.cooling(person, now),
                delivering: book.admissions.delivering(person),
                loans: {
                    let (_, all) = book.loans.entries();
                    let own = all.iter().filter(|loan| loan.order.person == person);
                    own.copied().collect()
                },
            })
            .await
    }
}

async fn collect(user: UserId, sources: &Sources<'_>, now: i64) -> Data {
    let birthday = match sources.vault {
        Some(vault) => Some(vault.saved(user).await),
        None => None,
    };
    let cases = match sources.cases {
        Some(cases) => Some(cases.owned(user, now).await),
        None => None,
    };
    let attended = match sources.cases {
        Some(cases) => cases.attended(user, now).await,
        None => Vec::new(),
    };
    let written = match sources.attention {
        Some(store) => Some(
            store
                .read(|book| {
                    let all = book.forms.entries();
                    let forms = all.iter().filter_map(|form| {
                        // Sin las respuestas de otras personas.
                        let reply = form.reply_of(user.get())?;
                        (now < form.expires(reply)).then(|| Form {
                            replies: vec![reply.clone()],
                            ..form.clone()
                        })
                    });
                    let own = book.faq.suggestions().iter();
                    let own = own.filter(|one| {
                        one.person == user.get()
                            && now < one.at.saturating_add(bot_application::faq::TERM)
                    });
                    (forms.collect(), own.cloned().collect())
                })
                .await,
        ),
        None => None,
    };
    let own = Holder::Person(user.get());
    let grants = sources.access.map(|access| {
        let current = access.current();
        let grants = current.entries().iter();
        grants
            .filter(|grant| grant.holder == own)
            .copied()
            .collect()
    });
    let filter = Filter {
        target: Some(user.get()),
        ..Filter::default()
    };
    let record = match sources.history {
        Some(history) => Some(
            history
                .read(|h| h.search(filter, now).cloned().collect())
                .await,
        ),
        None => None,
    };
    let entry = match sources.entry {
        Some(entry) => Some(Entry::of(entry, user, now).await),
        None => None,
    };
    let absence = match sources.community {
        Some(community) => Some(
            community
                .read(|book| book.absences.current(user.get(), now).cloned())
                .await,
        ),
        None => None,
    };
    Data {
        absence,
        entry,
        birthday,
        cases,
        attended,
        visible: Vec::new(),
        written,
        grants,
        record,
        warnings: sources.warnings.current(user),
    }
}

fn count<T>(items: &Option<Vec<T>>) -> String {
    match items {
        Some(items) if items.is_empty() => "nada guardado".into(),
        Some(items) => items.len().to_string(),
        None => CLOSED.into(),
    }
}

const CLOSED: &str = "no disponible en esta instalación";

fn summary(data: &Data) -> String {
    let birthday = match &data.birthday {
        Some(Some(_)) => "guardado",
        Some(None) => "nada guardado",
        None => CLOSED,
    };
    let absence = match &data.absence {
        Some(Some(_)) => "guardada",
        Some(None) => "nada guardado",
        None => CLOSED,
    };
    let entry = match &data.entry {
        None => CLOSED,
        Some(entry) if entry.waiting.is_some() => "pedido en espera",
        Some(entry) if entry.cooling.is_some() => "pedido rechazado hace poco",
        Some(entry) if entry.delivering.is_some() => "entrega sin confirmar",
        Some(_) => "nada guardado",
    };
    let loans = data.entry.as_ref().map(|entry| entry.loans.len());
    let loans = loans.map_or(CLOSED.into(), |count| match count {
        0 => "nada guardado".into(),
        count => count.to_string(),
    });
    let attended = match data.attended.len() {
        _ if data.cases.is_none() => CLOSED.into(),
        0 => "nada guardado".into(),
        count => count.to_string(),
    };
    let (replies, suggestions) = match &data.written {
        Some((replies, suggestions)) => (
            count(&Some(replies.iter().collect())),
            count(&Some(suggestions.iter().collect())),
        ),
        None => (CLOSED.to_owned(), CLOSED.to_owned()),
    };
    format!(
        "**Lo que el bot guarda sobre vos**\nCumpleaños: {birthday}\nAusencia: {absence}\nCasos de soporte: {}\nCasos que atendiste: {attended}\nRespuestas a formularios: {replies}\nSugerencias de preguntas: {suggestions}\nAccesos delegados: {}\nAdvertencias vigentes: {}\nCasos de moderación: {}\nVerificación: {entry}\nRoles temporales: {loans}\nEl antispam y el ingreso usan datos temporales, solo en memoria.\nUsá `/privacidad exportar` para descargar estos datos. Con `/privacidad borrar` podés quitarlos, salvo las advertencias, los casos de moderación y los roles temporales vigentes.{ELSEWHERE}{POLICY}",
        count(&data.cases),
        count(&data.grants),
        data.warnings.len(),
        count(&data.record),
    )
}

fn export(data: &Data, user: UserId, guild: GuildId, now: i64) -> Value {
    let birthday = data.birthday.as_ref().map(|saved| {
        saved.as_ref().map(|(date, greeted, choices)| {
            json!({
                "dia": date.day, "mes": date.month, "ultimo_saludo": greeted,
                "en_calendario": choices.calendar, "saludo_activo": !choices.quiet
            })
        })
    });
    let cases = data.cases.as_ref().map(|cases| {
        let case = |case: &Case<UserId, InteractionId>| {
            let notes = case.notes.iter().map(|note| {
                let from = match note.from {
                    Scope::Personal => "vos",
                    Scope::Staff => "equipo",
                };
                json!({
                    "id": note.id.to_string(), "fecha_unix": note.at,
                    "de": from, "texto": &*note.text
                })
            });
            let track = &case.track;
            json!({
                "cerrado": case.closed, "mensajes": notes.collect::<Vec<_>>(),
                "avisos": track.alerts, "valoracion": track.score
            })
        };
        cases.iter().map(case).collect::<Vec<_>>()
    });
    let grants = data.grants.as_ref().map(|grants| {
        let grant = |grant: &Grant| {
            json!({
                "funcion": access_admin::key(grant.function),
                "canal": grant.channel.map(|id| id.to_string()),
                "vence_unix": grant.expires
            })
        };
        grants.iter().map(grant).collect::<Vec<_>>()
    });
    let warnings = data.warnings.iter().map(|warning| {
        json!({
            "id": warning.id.to_string(), "motivo": warnings::label(warning.reason),
            "vence_en_segundos": warning.remaining.as_secs()
        })
    });
    // Sin responsables ni notas, que son datos de otras personas.
    let record = data.record.as_ref().map(|cases| {
        let case = |case: &history::Case| {
            json!({
                "caso": case.id, "fecha_unix": case.act.at,
                "accion": keys::kind_key(case.act.kind),
                "motivo": keys::reason_key(case.reason),
                "resultado": keys::outcome_key(case.outcome),
                "resuelto": case.resolved
            })
        };
        cases.iter().map(case).collect::<Vec<_>>()
    });
    // Quién dio cada rol es un dato de otra persona.
    let entry = data.entry.as_ref().map(|entry| {
        let loans = entry.loans.iter().map(|loan| {
            json!({
                "rol": loan.order.role.to_string(), "fecha_unix": loan.order.at,
                "vence_unix": loan.order.due, "estado": role_admin::state(loan.stage)
            })
        });
        json!({
            "pedido_unix": entry.waiting,
            "puede_reintentar_unix": entry.cooling,
            "entrega_sin_confirmar_unix": entry.delivering,
            "roles_temporales": loans.collect::<Vec<_>>()
        })
    });
    let absence = data.absence.as_ref().map(|saved| {
        saved.as_ref().map(|absence| {
            json!({
                "fecha_unix": absence.at, "vence_unix": absence.until, "motivo": absence.reason
            })
        })
    });
    // Sin decir de quién es cada caso.
    let attended = data.attended.iter().map(|(id, holds, moves)| {
        let moves = moves.iter().filter(|one| one.by == Author::Staff(user));
        let moves =
            moves.map(|one| json!({"que": cases::step_key(one.step), "fecha_unix": one.at}));
        let mut item = json!({"movimientos": moves.collect::<Vec<_>>()});
        if data.visible.contains(id) {
            item["caso"] = json!(id.to_string());
            item["a_cargo"] = json!(holds);
        }
        item
    });
    let forms = data.written.as_ref().map(|(forms, _)| {
        let form = |form: &Form| {
            let reply = &form.replies[0];
            let answers = form.fields.iter().zip(&reply.answers);
            let answers = answers.map(|(field, text)| json!({"campo": field.name, "texto": text}));
            json!({
                "formulario": form.name, "rol_que_lee": form.role.to_string(),
                "fecha_unix": reply.at, "vence_unix": form.expires(reply),
                "respuestas": answers.collect::<Vec<_>>()
            })
        };
        forms.iter().map(form).collect::<Vec<_>>()
    });
    let suggestions = data.written.as_ref().map(|(_, all)| {
        let one = |one: &Suggestion| {
            json!({"fecha_unix": one.at, "pregunta": one.question, "respuesta": one.answer})
        };
        all.iter().map(one).collect::<Vec<_>>()
    });
    let closed = [
        ("formularios", data.written.is_none()),
        ("ausencia", data.absence.is_none()),
        ("cumpleanos", data.birthday.is_none()),
        ("soporte", data.cases.is_none()),
        ("accesos", data.grants.is_none()),
        ("moderacion", data.record.is_none()),
        ("ingreso", data.entry.is_none()),
    ];
    let closed = closed.into_iter().filter(|(_, closed)| *closed);
    json!({
        "formato": 1,
        "servidor": guild.to_string(),
        "cuenta": user.to_string(),
        "generado_unix": now,
        "cumpleanos": birthday.flatten(),
        "ausencia": absence.flatten(),
        "soporte": cases,
        "soporte_atendido": attended.collect::<Vec<_>>(),
        "formularios": forms,
        "sugerencias": suggestions,
        "accesos": grants,
        "advertencias": warnings.collect::<Vec<_>>(),
        "moderacion": record,
        "ingreso": entry,
        "no_disponible": closed.map(|(name, _)| name).collect::<Vec<_>>(),
    })
}

/// Borra cada parte por separado. Un fallo no impide borrar las demás.
async fn erase(user: UserId, sources: &Sources<'_>, now: i64) -> String {
    let birthday = match sources.vault {
        Some(vault) => vault.remove(user).await.map_err(str::to_owned),
        None => Err(CLOSED.into()),
    };
    let cases = match sources.cases {
        Some(cases) => cases.depart(user).await.map_err(str::to_owned),
        None => Err(CLOSED.into()),
    };
    let access = match sources.access {
        Some(access) => {
            let taken = access.take(Holder::Person(user.get()), None).await;
            taken.map(|_| ()).map_err(str::to_owned)
        }
        None => Err(CLOSED.into()),
    };
    let mut active = false;
    let entry = match sources.entry {
        Some(entry) => {
            let person = user.get();
            let erased = entry.change(|book| {
                book.admissions.erase(person, now);
                book.loans.erase(person);
                active = book.loans.of(person).next().is_some();
            });
            erased.await.map_err(str::to_owned)
        }
        None => Err(CLOSED.into()),
    };
    let absence = match sources.community {
        Some(community) => {
            let erased = community.change(|book| book.absences.depart(user.get(), i64::MAX));
            erased.await.map(|_| ()).map_err(str::to_owned)
        }
        None => Err(CLOSED.into()),
    };
    let written = match sources.attention {
        // Vale enseguida, aunque el disco falle y haya que reintentarlo.
        Some(store) => {
            let erased = store.force(|book| book.depart(user.get(), i64::MAX));
            erased.await.map_err(str::to_owned)
        }
        None => Err(CLOSED.into()),
    };
    let results = [
        ("Cumpleaños", birthday),
        ("Ausencia", absence),
        ("Casos de soporte", cases),
        ("Respuestas y sugerencias", written),
        ("Accesos delegados", access),
        ("Verificación y roles terminados", entry),
    ];
    let title = if results.iter().all(|(_, result)| result.is_ok()) {
        "**Listo. Borré los datos indicados.**"
    } else {
        "**No pude borrar todo.**"
    };
    let mut text = title.to_owned();
    for (name, result) in results {
        let result = result.map_or_else(|error| error, |()| "sin datos guardados".into());
        text.push_str(&format!("\n{name}: {result}"));
    }
    if active {
        text.push_str("\nConservo tus roles temporales vigentes hasta que venzan. Sin ese dato no podría quitarlos.");
    }
    text.push_str(
        "\nLas advertencias vencen solas a las 24 horas y solo las puede retirar el equipo de moderación. Los casos de moderación no se borran a pedido y vencen según el plazo del servidor.",
    );
    text + ELSEWHERE
}

/// Atiende `/privacidad`. El archivo solo existe al exportar.
pub async fn run(
    http: &serenity::all::Http,
    command: &CommandInteraction,
    guild: GuildId,
    sources: &Sources<'_>,
    now: i64,
) -> (String, Option<CreateAttachment>) {
    use CommandDataOptionValue::{Boolean, SubCommand};
    let user = command.user.id;
    let action = match command.data.options.as_slice() {
        [action] => match &action.value {
            SubCommand(options) => Some((action.name.as_str(), options.as_slice())),
            _ => None,
        },
        _ => None,
    };
    let text = match action {
        Some(("resumen", [])) => summary(&collect(user, sources, now).await),
        Some(("exportar", [])) => {
            let mut data = collect(user, sources, now).await;
            // Ante una consulta incompleta, solo se entregan los movimientos propios.
            if !data.attended.is_empty()
                && let Some(cases) = sources.cases
                && let Ok(Some(current)) =
                    crate::attendance::colleague(http, guild, user, sources.access, Some(command))
                        .await
            {
                data.visible = cases.visible(&current);
            }
            let file = export(&data, user, guild, now);
            let Ok(file) = serde_json::to_vec_pretty(&file) else {
                return ("No pude preparar el archivo. Probá de nuevo.".into(), None);
            };
            let text = format!(
                "Este archivo tiene tus datos. Solo lo ves vos. Los casos de moderación no incluyen quién actuó ni las notas del equipo. Quien reciba el archivo o su enlace puede leerlo.{ELSEWHERE}"
            );
            return (text, Some(CreateAttachment::bytes(file, FILE)));
        }
        Some(("borrar", [option])) if option.name == "confirmar" => match option.value {
            Boolean(true) => erase(user, sources, now).await,
            Boolean(false) => UNCONFIRMED.into(),
            _ => INVALID.into(),
        },
        _ => INVALID.into(),
    };
    (text, None)
}
