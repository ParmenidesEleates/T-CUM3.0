// SPDX-License-Identifier: AGPL-3.0-only
//! Horarios de eventos en una respuesta privada. No programa avisos ni guarda datos.
use bot_application::event_time::{EventTime, Relative, TimeAction, TimeError};
use serenity::all::{
    CommandDataOptionValue, CommandInteraction, CommandOptionType, CreateCommandOption, Timestamp,
};

#[cfg(test)]
mod tests;

const INVALID: &str = "Revisá los datos del comando.";

pub fn options() -> Vec<CreateCommandOption> {
    let text = |name, description, min, max| {
        CreateCommandOption::new(CommandOptionType::String, name, description)
            .min_length(min)
            .max_length(max)
            .required(true)
    };
    vec![
        text(
            "fecha",
            "Año, mes y día del evento. Por ejemplo: 2028-02-29",
            10,
            10,
        ),
        text(
            "hora",
            "Hora y minutos, de 00:00 a 23:59. Por ejemplo: 20:30",
            5,
            5,
        ),
        text(
            "zona",
            "Diferencia con UTC, de -12:00 a +14:00, o Z para UTC. Por ejemplo: -03:00",
            1,
            6,
        ),
    ]
}

fn explain(error: TimeError) -> &'static str {
    match error {
        TimeError::Date => {
            "Esa fecha no es válida. Escribí un día que exista entre 1970 y 9999, como `2028-02-29`."
        }
        TimeError::Clock => "Esa hora no es válida. Usá el formato de 24 horas, como `20:30`.",
        TimeError::Offset => {
            "Esa zona no es válida. Usá `Z` para UTC o una diferencia de `-12:00` a `+14:00`, como `-03:00`."
        }
        TimeError::OutOfRange => {
            "Ese horario, convertido a UTC, queda fuera de los años 1970 a 9999."
        }
    }
}

/// Acepta solo lo que ofrece el registro. El error no repite lo que escribió la persona.
fn parse(command: &CommandInteraction, action: TimeAction) -> Result<EventTime, &'static str> {
    let name = match action {
        TimeAction::Date => "fecha",
        TimeAction::Countdown => "cuenta-atras",
    };
    if command.data.name != name {
        return Err(INVALID);
    }
    let (mut date, mut clock, mut offset) = (None, None, None);
    for option in &command.data.options {
        let CommandDataOptionValue::String(value) = &option.value else {
            return Err(INVALID);
        };
        let field = match option.name.as_str() {
            "fecha" => &mut date,
            "hora" => &mut clock,
            "zona" => &mut offset,
            _ => return Err(INVALID),
        };
        // Una opción repetida anula todo el pedido.
        if field.replace(value.as_str()).is_some() {
            return Err(INVALID);
        }
    }
    let (Some(date), Some(clock), Some(offset)) = (date, clock, offset) else {
        return Err(INVALID);
    };
    EventTime::parse(date, clock, offset).map_err(explain)
}

/// Referencia con el mismo orden que piden las opciones, sin segundos.
fn utc(unix: u64) -> Option<String> {
    let time = Timestamp::from_unix_timestamp(i64::try_from(unix).ok()?).ok()?;
    let text = time.to_string();
    let (date, clock) = text.split_once('T')?;
    Some(format!("{date} {} UTC", clock.get(..5)?))
}

/// Días de 24 horas. Omite las unidades en cero.
fn duration(seconds: u64) -> String {
    let units = [
        (seconds / 86_400, "día"),
        (seconds / 3_600 % 24, "hora"),
        (seconds / 60 % 60, "minuto"),
        (seconds % 60, "segundo"),
    ];
    let parts: Vec<String> = units
        .into_iter()
        .filter(|(amount, _)| *amount > 0)
        .map(|(amount, unit)| format!("{amount} {unit}{}", if amount == 1 { "" } else { "s" }))
        .collect();
    match parts.as_slice() {
        [] => "0 segundos".into(),
        [only] => only.clone(),
        [first @ .., last] => format!("{} y {last}", first.join(", ")),
    }
}

/// `now` son los segundos Unix de la consulta.
pub fn render(command: &CommandInteraction, action: TimeAction, now: u64) -> String {
    let event = match parse(command, action) {
        Ok(event) => event,
        Err(reason) => return reason.into(),
    };
    let unix = event.unix();
    let Some(utc) = utc(unix) else {
        return explain(TimeError::OutOfRange).into();
    };
    let heading = match action {
        TimeAction::Date => "🗓️ **Horario del evento**".into(),
        TimeAction::Countdown => {
            let difference = match event.relative_to(now) {
                Relative::Future(seconds) => {
                    format!("Al consultar faltaban: {}", duration(seconds))
                }
                Relative::Now => "¡Es ahora!".into(),
                Relative::Past(seconds) => {
                    format!("Tiempo transcurrido al consultar: {}", duration(seconds))
                }
            };
            format!("⏳ **Cuenta atrás**\n{difference}")
        }
    };
    format!(
        "{heading}\nEn tu hora local: <t:{unix}:F>\nReferencia: {utc}\nPara compartirlo, copiá este código en el canal: `<t:{unix}:F>`"
    )
}
