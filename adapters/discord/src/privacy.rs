// SPDX-License-Identifier: AGPL-3.0-only
//! Datos que el bot guarda sobre quien hace el pedido. Nunca recibe a otra persona.
use bot_application::{
    access::{Grant, Holder},
    history::{self, Filter},
    support::{Case, Scope},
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
    cases::CaseStore,
    history_store::{self as keys, HistoryStore},
    vault::Birthday,
    vault::Vault,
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
            "Borrá tu cumpleaños, tus casos de soporte y tus accesos personales.",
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
    pub warnings: &'a Warnings,
}

/// Un almacén cerrado se distingue de uno sin datos.
// No implementar Debug. Contiene datos personales.
struct Data {
    birthday: Option<Option<(Birthday, Option<String>)>>,
    cases: Option<Vec<Case<UserId, InteractionId>>>,
    grants: Option<Vec<Grant>>,
    /// Acciones de moderación sobre la persona.
    record: Option<Vec<history::Case>>,
    warnings: Vec<Warning<InteractionId>>,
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
    Data {
        birthday,
        cases,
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
    format!(
        "**Lo que el bot guarda sobre vos**\nCumpleaños: {birthday}\nCasos de soporte: {}\nAccesos delegados: {}\nAdvertencias vigentes: {}\nCasos de moderación: {}\nEl antispam y el ingreso usan datos temporales, solo en memoria.\nUsá `/privacidad exportar` para descargar estos datos. Con `/privacidad borrar` podés quitar el cumpleaños, el soporte y los accesos personales.{ELSEWHERE}{POLICY}",
        count(&data.cases),
        count(&data.grants),
        data.warnings.len(),
        count(&data.record),
    )
}

fn export(data: &Data, user: UserId, guild: GuildId, now: i64) -> Value {
    let birthday = data.birthday.as_ref().map(|saved| {
        saved.as_ref().map(
            |(date, greeted)| json!({"dia": date.day, "mes": date.month, "ultimo_saludo": greeted}),
        )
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
            json!({"cerrado": case.closed, "mensajes": notes.collect::<Vec<_>>()})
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
    let closed = [
        ("cumpleanos", data.birthday.is_none()),
        ("soporte", data.cases.is_none()),
        ("accesos", data.grants.is_none()),
        ("moderacion", data.record.is_none()),
    ];
    let closed = closed.into_iter().filter(|(_, closed)| *closed);
    json!({
        "formato": 1,
        "servidor": guild.to_string(),
        "cuenta": user.to_string(),
        "generado_unix": now,
        "cumpleanos": birthday.flatten(),
        "soporte": cases,
        "accesos": grants,
        "advertencias": warnings.collect::<Vec<_>>(),
        "moderacion": record,
        "no_disponible": closed.map(|(name, _)| name).collect::<Vec<_>>(),
    })
}

/// Borra cada parte por separado. Un fallo no impide borrar las demás.
async fn erase(user: UserId, sources: &Sources<'_>) -> String {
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
    let results = [
        ("Cumpleaños", birthday),
        ("Casos de soporte", cases),
        ("Accesos delegados", access),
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
    text.push_str(
        "\nLas advertencias vencen solas a las 24 horas y solo las puede retirar el equipo de moderación. Los casos de moderación no se borran a pedido y vencen según el plazo del servidor.",
    );
    text + ELSEWHERE
}

/// Atiende `/privacidad`. El archivo solo existe al exportar.
pub async fn run(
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
            let data = collect(user, sources, now).await;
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
            Boolean(true) => erase(user, sources).await,
            Boolean(false) => UNCONFIRMED.into(),
            _ => INVALID.into(),
        },
        _ => INVALID.into(),
    };
    (text, None)
}
