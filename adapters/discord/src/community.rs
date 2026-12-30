// SPDX-License-Identifier: AGPL-3.0-only
//! Encuestas y sorteos simples. No guarda votos, nombres ni textos.
use std::{ops::RangeInclusive, time::Duration};

use bot_application::community::{
    ChoiceError, Coin, CommunityAction, Dice, MIN_CHOICES, choices, clean, flip, pick,
};
use ring::rand::{SecureRandom, SystemRandom};
use serenity::all::{
    CommandDataOptionValue, CommandInteraction, CommandOptionType, CreateAllowedMentions,
    CreateCommandOption, CreateMessage, CreatePoll, CreatePollAnswer, Http, Nonce,
};

#[cfg(test)]
mod tests;

// Límites de Discord para las encuestas.
const MAX_QUESTION: u16 = 300;
const MAX_ANSWER: usize = 55;
const MAX_ANSWERS: usize = 10;
const POLL_HOURS: RangeInclusive<u16> = 1..=32 * 24;
const DEFAULT_HOURS: u16 = 24;

const MAX_LIST: u16 = 1000;
const MAX_PICK: usize = 100;
const MAX_PICKS: usize = 20;
const DEFAULT_SIDES: i64 = 6;
const DEFAULT_COUNT: i64 = 1;

const INVALID: &str = "Revisá los datos del comando.";
pub(crate) const NO_RANDOM: &str = "El sistema no generó un número al azar. Probá de nuevo.";

fn required_text(name: &str, description: &str, max: u16) -> CreateCommandOption {
    CreateCommandOption::new(CommandOptionType::String, name, description)
        .max_length(max)
        .required(true)
}

fn whole_number(
    name: &str,
    description: &str,
    range: RangeInclusive<impl Into<u64> + Copy>,
) -> CreateCommandOption {
    CreateCommandOption::new(CommandOptionType::Integer, name, description)
        .min_int_value((*range.start()).into())
        .max_int_value((*range.end()).into())
}

pub fn options(action: CommunityAction) -> Vec<CreateCommandOption> {
    match action {
        CommunityAction::Poll => vec![
            required_text("pregunta", "Qué querés preguntar.", MAX_QUESTION),
            required_text(
                "opciones",
                "De 2 a 10 respuestas separadas por |. Por ejemplo: Sí | No | Tal vez",
                MAX_LIST,
            ),
            whole_number(
                "duracion",
                "Horas que queda abierta, de 1 a 768. Si no elegís, 24.",
                POLL_HOURS,
            ),
            CreateCommandOption::new(
                CommandOptionType::Boolean,
                "varias",
                "Permitir que cada persona vote más de una respuesta.",
            ),
        ],
        CommunityAction::Dice => vec![
            whole_number(
                "caras",
                "Caras de cada dado, de 2 a 1000. Si no elegís, 6.",
                Dice::SIDES,
            ),
            whole_number(
                "cantidad",
                "Cuántos dados tirar, de 1 a 20. Si no elegís, 1.",
                Dice::COUNT,
            ),
        ],
        CommunityAction::Coin => Vec::new(),
        CommunityAction::Pick => vec![required_text(
            "opciones",
            "De 2 a 20 opciones separadas por |. Por ejemplo: pizza | empanadas",
            MAX_LIST,
        )],
    }
}

#[derive(Debug)]
struct Poll {
    question: String,
    answers: Vec<String>,
    hours: u16,
    multiple: bool,
}

/// Se resuelve sin consultar a Discord.
#[derive(Debug)]
enum Game {
    Dice(Dice),
    Coin,
    Pick(Vec<String>),
}

#[derive(Debug)]
enum Request {
    Poll(Poll),
    Local(Game),
}

fn within(text: &str, max: u16) -> bool {
    text.chars().count() <= max.into()
}

fn list(text: &str, max_count: usize, max_length: usize) -> Result<Vec<String>, String> {
    choices(text, max_count, max_length).map_err(|error| match error {
        ChoiceError::Blank => "Hay una opción vacía. Escribí algo entre cada |.".into(),
        ChoiceError::Repeated => "Hay opciones repetidas. Dejá cada una solo una vez.".into(),
        ChoiceError::TooLong => format!("Cada opción admite hasta {max_length} caracteres."),
        ChoiceError::Count => {
            format!("Escribí entre {MIN_CHOICES} y {max_count} opciones separadas por |.")
        }
    })
}

/// Acepta solo lo que ofrece el registro de cada comando. El error es para la persona.
fn parse(command: &CommandInteraction, action: CommunityAction) -> Result<Request, String> {
    use CommandDataOptionValue::{Boolean, Integer, String as Text};
    use CommunityAction as Action;

    let (mut question, mut items, mut hours, mut multiple) = (None, None, None, None);
    let (mut sides, mut count) = (None, None);
    for option in &command.data.options {
        // Una opción repetida anula todo el pedido.
        let repeated = match (action, option.name.as_str(), &option.value) {
            (Action::Poll, "pregunta", Text(value)) if within(value, MAX_QUESTION) => {
                question.replace(value).is_some()
            }
            (Action::Poll | Action::Pick, "opciones", Text(value)) if within(value, MAX_LIST) => {
                items.replace(value).is_some()
            }
            (Action::Poll, "duracion", Integer(value)) => hours.replace(*value).is_some(),
            (Action::Poll, "varias", Boolean(value)) => multiple.replace(*value).is_some(),
            (Action::Dice, "caras", Integer(value)) => sides.replace(*value).is_some(),
            (Action::Dice, "cantidad", Integer(value)) => count.replace(*value).is_some(),
            _ => return Err(INVALID.into()),
        };
        if repeated {
            return Err(INVALID.into());
        }
    }
    let game = match action {
        Action::Poll => {
            let hours = u16::try_from(hours.unwrap_or(DEFAULT_HOURS.into())).ok();
            return Ok(Request::Poll(Poll {
                question: question.and_then(|text| clean(text)).ok_or(INVALID)?,
                answers: list(items.ok_or(INVALID)?, MAX_ANSWERS, MAX_ANSWER)?,
                hours: hours
                    .filter(|hours| POLL_HOURS.contains(hours))
                    .ok_or(INVALID)?,
                multiple: multiple.unwrap_or(false),
            }));
        }
        Action::Dice => {
            let dice = Dice::new(
                sides.unwrap_or(DEFAULT_SIDES),
                count.unwrap_or(DEFAULT_COUNT),
            );
            Game::Dice(dice.ok_or(INVALID)?)
        }
        Action::Coin => Game::Coin,
        Action::Pick => Game::Pick(list(items.ok_or(INVALID)?, MAX_PICKS, MAX_PICK)?),
    };
    Ok(Request::Local(game))
}

fn play(game: &Game, mut source: impl FnMut() -> Option<u32>) -> String {
    let answer = match game {
        Game::Dice(dice) => dice.roll(&mut source).map(|rolled| {
            let (sides, total) = (dice.sides(), rolled.iter().sum::<u32>());
            if rolled.len() == 1 {
                return format!("🎲 Dado de {sides} caras: **{total}**");
            }
            let each: Vec<String> = rolled.iter().map(u32::to_string).collect();
            let (count, each) = (rolled.len(), each.join(" + "));
            format!("🎲 {count} dados de {sides} caras: {each} = **{total}**")
        }),
        Game::Coin => flip(&mut source).map(|coin| match coin {
            Coin::Heads => "🪙 Salió **cara**.".into(),
            Coin::Tails => "🪙 Salió **cruz**.".into(),
        }),
        Game::Pick(items) => pick(items, &mut source)
            .map(|item| format!("Entre {} opciones, salió **{item}**.", items.len())),
    };
    answer.unwrap_or_else(|| NO_RANDOM.into())
}

/// Fuente segura del sistema. Entrega `None` si falla.
pub(crate) fn system_random() -> impl FnMut() -> Option<u32> {
    let system = SystemRandom::new();
    move || {
        let mut bytes = [0; 4];
        system.fill(&mut bytes).ok()?;
        Some(u32::from_ne_bytes(bytes))
    }
}

async fn publish(
    http: &Http,
    command: &CommandInteraction,
    poll: Poll,
) -> serenity::Result<String> {
    let answers = poll.answers.into_iter();
    let answers = answers.map(|answer| CreatePollAnswer::new().text(answer));
    let mut native = CreatePoll::new()
        .question(poll.question)
        .answers(answers.collect())
        .duration(Duration::from_secs(u64::from(poll.hours) * 60 * 60));
    if poll.multiple {
        native = native.allow_multiselect();
    }
    let message = CreateMessage::new()
        .poll(native)
        .allowed_mentions(CreateAllowedMentions::new())
        // Discord descarta el mensaje si la misma interacción se procesa dos veces.
        .nonce(Nonce::String(command.id.to_string()))
        .enforce_nonce(true);
    command.channel_id.send_message(http, message).await?;
    let time = match poll.hours {
        1 => "1 hora".into(),
        hours => format!("{hours} horas"),
    };
    Ok(format!(
        "Publiqué la encuesta. Queda abierta {time}. Para quitarla, borrá el mensaje."
    ))
}

pub async fn run(
    http: &Http,
    command: &CommandInteraction,
    action: CommunityAction,
) -> serenity::Result<String> {
    match parse(command, action) {
        Ok(Request::Poll(poll)) => publish(http, command, poll).await,
        Ok(Request::Local(game)) => Ok(play(&game, system_random())),
        Err(reason) => Ok(reason),
    }
}
