// SPDX-License-Identifier: AGPL-3.0-only
//! `/utilidad`: cuentas y conversiones privadas. No guarda nada y solo `enlace` usa la red.
use bot_application::{
    calculator::{self, CalcError, DIGITS, calculate, display, is_rounded},
    colors::Color,
    community::draw,
    units::{self, UNITS, UnitError},
    zones::{Instants, PLACES, REVIEWED, Reading, YEARS, Zone, ZoneError},
};
use serenity::all::{
    ChannelId, CommandInteraction, CommandOptionType, CreateCommandOption, GuildId, Http,
    MessageId, Permissions,
};
use url::Url;

use crate::{
    args::{Args, INVALID},
    channels::limited,
    community::{NO_RANDOM, system_random},
    report,
    visibility::{View, message_link},
};

#[cfg(test)]
mod tests;

/// Extremos de `azar`. El rango completo entra en 32 bits.
const MAX_RANDOM: i64 = 1_000_000_000;
const MAX_DRAWN: i64 = 20;
/// Cifras de una conversión.
const SHOWN: usize = 10;

/// Igual si el mensaje no existe, está en otro servidor o en un canal que no se ve.
const NO_MESSAGE: &str = "No encontré ese mensaje en un canal que podamos ver los dos. Revisá el número o el enlace y, si está en otro canal, elegilo en `canal`. En un hilo, usá el comando ahí mismo.";

pub fn options() -> Vec<CreateCommandOption> {
    use CommandOptionType::{Channel, Integer, Number, String, SubCommand};
    let sub = |name: &str, text: &str| CreateCommandOption::new(SubCommand, name, text);
    let text = |name: &str, about: &str, max: u16| {
        CreateCommandOption::new(String, name, about).max_length(max)
    };
    let unit = |name: &str, about: &str| {
        UNITS.iter().fold(
            CreateCommandOption::new(String, name, about).required(true),
            |option, unit| option.add_string_choice(unit.name, unit.key),
        )
    };
    let zone = |name: &str| {
        text(
            name,
            "Por ejemplo Argentina, Madrid, Japón o una diferencia como -03:00.",
            30,
        )
        .required(true)
    };
    let limit = |name: &str, about: &str| {
        // Serenity no admite un mínimo negativo. Se comprueba al recibirlo.
        CreateCommandOption::new(Integer, name, about).max_int_value(MAX_RANDOM.unsigned_abs())
    };
    let max_length = u16::try_from(calculator::MAX_LENGTH).unwrap_or(1);
    vec![
        sub("calcular", "Resolvé una cuenta.").add_sub_option(
            text(
                "expresion",
                "Usá + - * / ^ %, paréntesis y coma decimal. El % da el resto.",
                max_length,
            )
            .required(true),
        ),
        sub("convertir", "Convertí una medida.")
            .add_sub_option(CreateCommandOption::new(Number, "valor", "Cantidad.").required(true))
            .add_sub_option(unit("de", "Unidad de origen."))
            .add_sub_option(unit("a", "Unidad de destino.")),
        sub("zona", "Pasá un horario de una zona a otra.")
            .add_sub_option(text("fecha", "Fecha con el formato AAAA-MM-DD.", 10).required(true))
            .add_sub_option(text("hora", "Hora con el formato HH:MM.", 5).required(true))
            .add_sub_option(zone("de"))
            .add_sub_option(zone("a")),
        sub("hora", "Consultá qué hora es en otra zona.").add_sub_option(zone("zona")),
        sub("azar", "Elegí números al azar. Pueden repetirse.")
            .add_sub_option(limit("minimo", "El menor posible. Si no elegís, 1."))
            .add_sub_option(limit("maximo", "El mayor posible. Si no elegís, 100."))
            .add_sub_option(
                CreateCommandOption::new(Integer, "cantidad", "Cuántos, de 1 a 20.")
                    .min_int_value(1)
                    .max_int_value(MAX_DRAWN.unsigned_abs()),
            ),
        sub(
            "color",
            "Consultá las equivalencias de un color y su contraste.",
        )
        .add_sub_option(text("color", "Como #1E90FF o 30,144,255.", 20).required(true))
        .add_sub_option(text("fondo", "Otro color para comparar el contraste.", 20)),
        sub("enlace", "Conseguí el enlace de un mensaje que podés ver.")
            .add_sub_option(text("mensaje", "Número o enlace del mensaje.", 120).required(true))
            .add_sub_option(CreateCommandOption::new(
                Channel,
                "canal",
                "Dónde está. Si no elegís, acá.",
            )),
    ]
}

fn equals(value: f64, digits: usize) -> char {
    if is_rounded(value, digits) {
        '≈'
    } else {
        '='
    }
}

fn solve(text: &str) -> String {
    match calculate(text) {
        Ok(value) => format!(
            "`{}` {} **{}**",
            text.replace('`', ""),
            equals(value, DIGITS),
            display(value, DIGITS)
        ),
        Err(error) => match error {
            CalcError::Empty => "Escribí una cuenta.".into(),
            CalcError::TooLong => format!(
                "La cuenta admite hasta {} caracteres.",
                calculator::MAX_LENGTH
            ),
            CalcError::TooDeep => format!(
                "La cuenta admite hasta {} niveles de paréntesis o signos.",
                calculator::MAX_DEPTH
            ),
            CalcError::Unexpected(position) => format!(
                "No entendí el carácter {position}. Usá números, + - * / ^ % y paréntesis, sin separador de miles."
            ),
            CalcError::Unfinished => {
                "La cuenta está incompleta. Revisá los paréntesis y el final.".into()
            }
            CalcError::DivisionByZero => "No se puede dividir por cero.".into(),
            CalcError::Undefined => {
                "Esa cuenta no tiene un resultado entre los números reales.".into()
            }
            CalcError::TooLarge => {
                "El resultado es demasiado grande. El límite es mil billones.".into()
            }
            CalcError::TooSmall => "El resultado es demasiado chico para mostrarlo.".into(),
        },
    }
}

fn convert(value: f64, from: &str, to: &str) -> String {
    let name = |key| units::find(key).map_or("", |unit| unit.name);
    match units::convert(value, from, to) {
        Ok(result) => format!(
            "{} ({}) {} **{}** ({})",
            display(value, DIGITS),
            name(from),
            equals(result, SHOWN),
            display(result, SHOWN),
            name(to)
        ),
        Err(UnitError::Unknown) => INVALID.into(),
        Err(UnitError::Mismatch) => {
            "Esas unidades miden cosas distintas. Elegí dos del mismo tipo.".into()
        }
        Err(UnitError::TooLarge) => "Ese valor es demasiado grande.".into(),
        Err(UnitError::TooCold) => "Esa temperatura está por debajo del cero absoluto.".into(),
    }
}

fn places() -> String {
    let names: Vec<_> = PLACES.iter().map(|place| place.name).collect();
    format!(
        "No conozco esa zona. Podés usar {} o una diferencia con UTC como `-03:00`.",
        names.join(", ")
    )
}

fn explain(error: ZoneError) -> String {
    match error {
        ZoneError::Date => "Esa fecha no existe. Usá el formato AAAA-MM-DD.".into(),
        ZoneError::Clock => "Esa hora no es válida. Usá el formato HH:MM, de 00:00 a 23:59.".into(),
        ZoneError::Unreviewed => format!(
            "Solo tengo revisadas las reglas de esas zonas de {} a {}. Para otros años usá una diferencia con UTC como `-03:00`.",
            YEARS.start(),
            YEARS.end()
        ),
        ZoneError::OutOfRange => "Esa fecha está fuera de lo que puedo mostrar.".into(),
        ZoneError::Missing => "Esa hora no existió ni va a existir en esa zona: ese día el reloj se adelanta y la saltea. Elegí una hora posterior.".into(),
    }
}

fn clock(reading: &Reading) -> String {
    let offset = reading.offset.abs() / 60;
    let sign = if reading.offset < 0 { '-' } else { '+' };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02} (UTC{sign}{:02}:{:02})",
        reading.year,
        reading.month,
        reading.day,
        reading.hour,
        reading.minute,
        offset / 60,
        offset % 60
    )
}

/// Las reglas escritas en el bot pueden quedar viejas. Un desplazamiento fijo no.
fn reviewed(zones: &[Zone]) -> String {
    if zones.iter().any(|zone| matches!(zone, Zone::Named(_))) {
        format!("\nReglas de horario revisadas el {REVIEWED}.")
    } else {
        String::new()
    }
}

fn translate(date: &str, time: &str, from: &str, to: &str) -> String {
    let (Some(from), Some(to)) = (Zone::parse(from), Zone::parse(to)) else {
        return places();
    };
    let line = |unix: i64| -> Result<String, ZoneError> {
        let (here, there) = (from.read(unix)?, to.read(unix)?);
        Ok(format!(
            "{} → **{}**\nEn tu hora local: <t:{unix}:f>",
            clock(&here),
            clock(&there)
        ))
    };
    let text = from.instants(date, time).and_then(|found| match found {
        Instants::One(unix) => line(unix),
        Instants::Two(first, second) => Ok(format!(
            "Esa hora ocurre dos veces, porque ese día el reloj se atrasa.\nPrimera: {}\nSegunda: {}",
            line(first)?,
            line(second)?
        )),
    });
    text.map_or_else(explain, |text| text + &reviewed(&[from, to]))
}

fn hour(zone: &str, now: i64) -> String {
    let Some(zone) = Zone::parse(zone) else {
        return places();
    };
    match zone.read(now) {
        Ok(reading) => format!("Ahí son las **{}**.{}", clock(&reading), reviewed(&[zone])),
        Err(error) => explain(error),
    }
}

fn random(
    min: i64,
    max: i64,
    count: i64,
    source: &mut impl FnMut() -> Option<u32>,
) -> Option<String> {
    let range = -MAX_RANDOM..=MAX_RANDOM;
    if !range.contains(&min) || !range.contains(&max) || !(1..=MAX_DRAWN).contains(&count) {
        return Some(INVALID.into());
    }
    if min > max {
        return Some("El mínimo no puede ser mayor que el máximo.".into());
    }
    let bound = u32::try_from(max - min + 1).ok()?;
    let mut drawn = Vec::new();
    for _ in 0..count {
        drawn.push((min + i64::from(draw(bound, source)?)).to_string());
    }
    Some(format!("🎲 De {min} a {max}: **{}**", drawn.join(", ")))
}

fn contrast(one: Color, other: Color) -> String {
    let ratio = one.contrast(other);
    // Se trunca para no anunciar un nivel que no alcanza.
    let shown = display((ratio * 100.0).floor() / 100.0, 4);
    let level = match ratio {
        ratio if ratio >= 7.0 => "se lee bien en cualquier tamaño (AAA)",
        ratio if ratio >= 4.5 => "se lee bien (AA)",
        ratio if ratio >= 3.0 => "alcanza solo para texto grande",
        _ => "no alcanza para leer",
    };
    format!("{shown}:1, {level}")
}

fn color(text: &str, background: Option<&str>) -> String {
    const UNKNOWN: &str = "No entendí el color. Usá un formato como `#1E90FF` o `30,144,255`.";
    let Some(color) = Color::parse(text) else {
        return UNKNOWN.into();
    };
    let (hue, saturation, light) = color.hsl();
    let mut out = format!(
        "**#{:06X}**\nRGB: {}, {}, {}\nHSL: {hue}°, {saturation} %, {light} %\nNúmero: {}",
        color.number(),
        color.red,
        color.green,
        color.blue,
        color.number()
    );
    match background.map(Color::parse) {
        Some(None) => return UNKNOWN.into(),
        Some(Some(other)) => out.push_str(&format!(
            "\nContraste con #{:06X}: {}",
            other.number(),
            contrast(color, other)
        )),
        None => out.push_str(&format!(
            "\nContraste con blanco: {}\nContraste con negro: {}",
            contrast(color, Color::WHITE),
            contrast(color, Color::BLACK)
        )),
    }
    out
}

/// Número del mensaje y, si vino un enlace de este servidor, su canal.
fn target(text: &str, guild: GuildId) -> Option<(MessageId, Option<ChannelId>)> {
    let id = |text: &str| text.parse::<u64>().ok().filter(|id| *id != 0);
    if let Some(message) = id(text.trim()) {
        return Some((MessageId::new(message), None));
    }
    let url = Url::parse(text.trim()).ok()?;
    let known = [
        "discord.com",
        "ptb.discord.com",
        "canary.discord.com",
        "discordapp.com",
    ];
    if url.scheme() != "https" || !known.contains(&url.host_str()?) {
        return None;
    }
    let parts: Vec<_> = url.path_segments()?.collect();
    let ["channels", server, channel, message] = parts.as_slice() else {
        return None;
    };
    if id(server)? != guild.get() {
        return None;
    }
    let channel = ChannelId::new(id(channel)?);
    Some((MessageId::new(id(message)?), Some(channel)))
}

/// Comprueba el acceso con datos actuales. Nunca muestra el contenido del mensaje.
async fn link(
    http: &Http,
    guild: GuildId,
    command: &CommandInteraction,
    text: &str,
    chosen: Option<ChannelId>,
) -> Option<String> {
    let (message, from) = target(text, guild)?;
    // El enlace y la opción no pueden contradecirse.
    if from.is_some() && chosen.is_some() && from != chosen {
        return None;
    }
    let channel = from.or(chosen).unwrap_or(command.channel_id);
    let needed = Permissions::VIEW_CHANNEL | Permissions::READ_MESSAGE_HISTORY;
    let allowed = if channel == command.channel_id {
        // Discord los informa con el pedido. También valen en un hilo.
        let person = command.member.as_ref()?.permissions?;
        let bot = command.app_permissions?;
        let all = |own: Permissions| own.administrator() || own.contains(needed);
        all(person) && all(bot)
    } else {
        let view = View::new(http, guild, command).await?;
        let place = view.channel(channel.get())?;
        view.actor_in(place).contains(needed) && view.bot_in(place).contains(needed)
    };
    if !allowed {
        return None;
    }
    let found = limited(http.get_message(channel, message))
        .await
        .map_err(|error| report("consultar un mensaje", error))
        .ok()?;
    (found.id == message).then(|| message_link(guild, channel, message.get()))
}

pub async fn run(http: &Http, guild: GuildId, command: &CommandInteraction, now: i64) -> String {
    answer(http, guild, command, now)
        .await
        .unwrap_or_else(|| INVALID.into())
}

/// `None` si sobra, falta o no corresponde un dato.
async fn answer(
    http: &Http,
    guild: GuildId,
    command: &CommandInteraction,
    now: i64,
) -> Option<String> {
    let (action, mut args) = Args::of(command)?;
    Some(match action {
        "calcular" => {
            let text = args.text("expresion")?;
            args.finish()?;
            solve(text)
        }
        "convertir" => {
            let (value, from, to) = (args.decimal("valor")?, args.text("de")?, args.text("a")?);
            args.finish()?;
            convert(value, from, to)
        }
        "zona" => {
            let (date, time) = (args.text("fecha")?, args.text("hora")?);
            let (from, to) = (args.text("de")?, args.text("a")?);
            args.finish()?;
            translate(date, time, from, to)
        }
        "hora" => {
            let zone = args.text("zona")?;
            args.finish()?;
            hour(zone, now)
        }
        "azar" => {
            let min = args.number("minimo").unwrap_or(1);
            let max = args.number("maximo").unwrap_or(100);
            let count = args.number("cantidad").unwrap_or(1);
            args.finish()?;
            let text = random(min, max, count, &mut system_random());
            text.unwrap_or_else(|| NO_RANDOM.into())
        }
        "color" => {
            let (text, background) = (args.text("color")?, args.text("fondo"));
            args.finish()?;
            color(text, background)
        }
        "enlace" => {
            let (text, channel) = (args.text("mensaje")?, args.channel("canal"));
            args.finish()?;
            let found = link(http, guild, command, text, channel).await;
            found.unwrap_or_else(|| NO_MESSAGE.into())
        }
        _ => return None,
    })
}
