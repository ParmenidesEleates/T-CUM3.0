// SPDX-License-Identifier: AGPL-3.0-only
//! `/ausente`: cada persona avisa que no va a estar. El bot no lee mensajes, así que no detecta
//! menciones: quien quiera saberlo lo consulta.
use bot_application::{
    absences::{Absence, Error, MAX_REASON},
    community::clean,
};
use serenity::all::{CommandInteraction, CommandOptionType, CreateCommandOption, UserId};

use crate::{
    args::{Args, INVALID},
    community_store::CommunityStore,
    info::escape,
    moderation::{offered, with_choices},
    visibility::units,
};

#[cfg(test)]
mod tests;

/// Plazos que se ofrecen, en minutos.
const TERMS: &[(&str, i32)] = &[
    ("1 hora", 60),
    ("4 horas", 4 * 60),
    ("12 horas", 12 * 60),
    ("1 día", 24 * 60),
    ("3 días", 3 * 24 * 60),
    ("7 días", 7 * 24 * 60),
    ("14 días", 14 * 24 * 60),
    ("30 días", 30 * 24 * 60),
];

pub fn options() -> Vec<CreateCommandOption> {
    use CommandOptionType::{Integer, String, SubCommand, User};
    let sub = |name: &str, text: &str| CreateCommandOption::new(SubCommand, name, text);
    vec![
        sub("activar", "Avisá que no vas a estar.")
            .add_sub_option(with_choices(
                CreateCommandOption::new(Integer, "tiempo", "Hasta cuándo. Después termina sola.")
                    .required(true),
                TERMS,
            ))
            .add_sub_option(
                CreateCommandOption::new(
                    String,
                    "motivo",
                    "Lo puede leer cualquiera del servidor. No pongas datos privados.",
                )
                .max_length(u16::try_from(MAX_REASON).unwrap_or(1)),
            ),
        sub("volver", "Terminá tu ausencia."),
        sub("estado", "Consultá si vos u otra persona están ausentes.").add_sub_option(
            CreateCommandOption::new(User, "persona", "A quién consultar. Si no elegís, vos."),
        ),
    ]
}

enum Order {
    Start(i64, String),
    End,
    Look(Option<UserId>),
}

fn parse(command: &CommandInteraction) -> Option<Order> {
    let (action, mut args) = Args::of(command)?;
    let order = match action {
        "activar" => {
            let term = args.number("tiempo").filter(|term| offered(TERMS, *term))?;
            let reason = args.text("motivo").and_then(clean).unwrap_or_default();
            if units(&reason) > MAX_REASON {
                return None;
            }
            Order::Start(term * 60, reason)
        }
        "volver" => Order::End,
        "estado" => Order::Look(args.person("persona")),
        _ => return None,
    };
    args.finish()?;
    Some(order)
}

fn describe(absence: &Absence) -> String {
    let mut text = format!("Hasta <t:{0}:f> (<t:{0}:R>).", absence.until);
    if !absence.reason.is_empty() {
        text.push_str(&format!("\nMotivo: {}", escape(&absence.reason)));
    }
    text
}

pub async fn run(command: &CommandInteraction, store: &CommunityStore, now: i64) -> String {
    let own = command.user.id;
    match parse(command) {
        None => INVALID.into(),
        Some(Order::Start(term, reason)) => {
            let absence = Absence {
                person: own.get(),
                at: now,
                until: now + term,
                reason,
            };
            let text = describe(&absence);
            match store.change(|book| book.absences.mark(absence)).await {
                Ok(Ok(())) => format!(
                    "Listo. Figurás ausente.\n{text}\nCualquiera del servidor puede consultarlo con `/ausente estado`. Cuando vuelvas, usá `/ausente volver`."
                ),
                Ok(Err(Error::Full)) => {
                    "No lo guardé. Hay demasiadas ausencias a la vez en el servidor.".into()
                }
                Ok(Err(Error::Invalid)) => INVALID.into(),
                Err(error) => error.into(),
            }
        }
        Some(Order::End) => match store
            .change(|book| book.absences.depart(own.get(), now))
            .await
        {
            Ok(true) => "Listo. Ya no figurás ausente.".into(),
            Ok(false) => "No figurabas ausente.".into(),
            Err(error) => error.into(),
        },
        Some(Order::Look(person)) => {
            let person = person.unwrap_or(own);
            let found = store
                .read(|book| book.absences.current(person.get(), now).map(describe))
                .await;
            match (found, person == own) {
                (Some(text), true) => format!("Figurás ausente.\n{text}"),
                (Some(text), false) => format!("<@{person}> figura ausente.\n{text}"),
                (None, true) => "No figurás ausente.".into(),
                (None, false) => format!("<@{person}> no avisó ninguna ausencia."),
            }
        }
    }
}
