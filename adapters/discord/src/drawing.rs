// SPDX-License-Identifier: AGPL-3.0-only
//! Sorteos y equipos sobre una lista escrita en el comando. No guarda nombres ni resultados.
use std::ops::RangeInclusive;

use bot_application::{
    community::{ChoiceError, MIN_CHOICES},
    drawing::{
        DrawAction, DrawError, MAX_LIST, MAX_NAME, MAX_PARTICIPANTS, Raffle, TEAMS, Teams, WINNERS,
    },
};
use serenity::all::{
    CommandDataOptionValue, CommandInteraction, CommandOptionType, CreateAllowedMentions,
    CreateCommandOption, CreateMessage, Http, Nonce,
};

use crate::community::{NO_RANDOM, system_random};

#[cfg(test)]
mod tests;

const DEFAULT_WINNERS: i64 = 1;
const INVALID: &str = "Revisá los datos del comando.";

fn quantity(name: &str, description: &str, range: RangeInclusive<u8>) -> CreateCommandOption {
    CreateCommandOption::new(CommandOptionType::Integer, name, description)
        .min_int_value((*range.start()).into())
        .max_int_value((*range.end()).into())
}

pub fn options(action: DrawAction) -> Vec<CreateCommandOption> {
    let participants = CreateCommandOption::new(
        CommandOptionType::String,
        "participantes",
        "De 2 a 30 nombres separados por |. Por ejemplo: Ana | Beto | Caro",
    )
    .max_length(MAX_LIST)
    .required(true);
    let quantity = match action {
        DrawAction::Raffle => quantity(
            "ganadores",
            "Cuántas personas ganan, de 1 a 10. Si no elegís, 1.",
            WINNERS,
        ),
        DrawAction::Teams => {
            quantity("cantidad", "Cuántos equipos armar, de 2 a 10.", TEAMS).required(true)
        }
    };
    vec![participants, quantity]
}

#[derive(Debug)]
enum Draw {
    Raffle(Raffle),
    Teams(Teams),
}

fn explain(error: DrawError) -> String {
    match error {
        DrawError::Quantity => INVALID.into(),
        DrawError::NotEnough => "Hay menos participantes que ganadores o equipos.".into(),
        DrawError::TooLong => format!(
            "La lista admite hasta {MAX_LIST} unidades UTF-16. Muchos emojis ocupan dos o más."
        ),
        DrawError::Hidden => {
            "Hay caracteres invisibles o saltos de línea en la lista. Escribí los nombres a mano."
                .into()
        }
        DrawError::List(ChoiceError::Blank) => {
            "Hay un nombre vacío. Escribí un nombre entre cada |.".into()
        }
        DrawError::List(ChoiceError::Repeated) => {
            "Hay nombres repetidos. Dejá cada uno solo una vez.".into()
        }
        DrawError::List(ChoiceError::TooLong) => {
            format!(
                "Cada nombre admite hasta {MAX_NAME} unidades UTF-16. Muchos emojis ocupan dos o más."
            )
        }
        DrawError::List(ChoiceError::Count) => {
            format!("Escribí entre {MIN_CHOICES} y {MAX_PARTICIPANTS} nombres separados por |.")
        }
    }
}

/// Acepta solo lo que ofrece el registro de cada comando. El error es para la persona.
fn parse(command: &CommandInteraction, action: DrawAction) -> Result<Draw, String> {
    use CommandDataOptionValue::{Integer, String as Text};
    let (mut names, mut quantity) = (None, None);
    for option in &command.data.options {
        // Una opción repetida anula todo el pedido.
        let repeated = match (action, option.name.as_str(), &option.value) {
            (_, "participantes", Text(value)) => names.replace(value.as_str()).is_some(),
            (DrawAction::Raffle, "ganadores", Integer(value))
            | (DrawAction::Teams, "cantidad", Integer(value)) => quantity.replace(*value).is_some(),
            _ => return Err(INVALID.into()),
        };
        if repeated {
            return Err(INVALID.into());
        }
    }
    let names = names.ok_or(INVALID)?;
    let draw = match action {
        DrawAction::Raffle => {
            Raffle::new(names, quantity.unwrap_or(DEFAULT_WINNERS)).map(Draw::Raffle)
        }
        DrawAction::Teams => Teams::new(names, quantity.ok_or(INVALID)?).map(Draw::Teams),
    };
    let draw = draw.map_err(explain)?;
    // Cerraría el formato que separa un nombre de otro.
    if names.contains('`') {
        return Err("Los nombres no pueden llevar acentos graves (\\`).".into());
    }
    Ok(draw)
}

/// Como código, Discord no interpreta enlaces, menciones ni formato dentro del nombre.
fn literal(name: &str) -> String {
    format!("`{name}`")
}

fn describe_teams(teams: &[Vec<&str>]) -> String {
    let people: usize = teams.iter().map(Vec::len).sum();
    let mut text = format!("🧩 **{people} participantes en {} equipos**", teams.len());
    for (index, team) in teams.iter().enumerate() {
        let names: Vec<String> = team.iter().map(|name| literal(name)).collect();
        text.push_str(&format!(
            "\n**Equipo {}** ({}): {}",
            index + 1,
            team.len(),
            names.join(", ")
        ));
    }
    text
}

async fn publish(
    http: &Http,
    command: &CommandInteraction,
    people: usize,
    winners: &[&str],
) -> serenity::Result<String> {
    let title = format!("🎉 **Sorteo entre {people} participantes**");
    let (content, summary) = match winners {
        [winner] => (
            format!("{title}\nGanó {}", literal(winner)),
            "1 persona ganadora".into(),
        ),
        winners => {
            let lines: Vec<String> = winners.iter().map(|name| literal(name)).collect();
            (
                format!("{title}\nGanaron:\n• {}", lines.join("\n• ")),
                format!("{} personas ganadoras", winners.len()),
            )
        }
    };
    let message = CreateMessage::new()
        .content(content)
        .allowed_mentions(CreateAllowedMentions::new())
        // Discord descarta el mensaje si la misma interacción se procesa dos veces.
        .nonce(Nonce::String(command.id.to_string()))
        .enforce_nonce(true);
    command.channel_id.send_message(http, message).await?;
    Ok(format!(
        "Publiqué el sorteo en este canal: {summary} entre {people} participantes."
    ))
}

async fn execute(
    http: &Http,
    command: &CommandInteraction,
    action: DrawAction,
    mut source: impl FnMut() -> Option<u32>,
) -> serenity::Result<String> {
    match parse(command, action) {
        Err(reason) => Ok(reason),
        Ok(Draw::Teams(teams)) => Ok(teams
            .run(&mut source)
            .map_or_else(|| NO_RANDOM.into(), |teams| describe_teams(&teams))),
        Ok(Draw::Raffle(raffle)) => match raffle.run(&mut source) {
            Some(winners) => publish(http, command, raffle.participants(), &winners).await,
            None => Ok(NO_RANDOM.into()),
        },
    }
}

pub async fn run(
    http: &Http,
    command: &CommandInteraction,
    action: DrawAction,
) -> serenity::Result<String> {
    execute(http, command, action, system_random()).await
}
