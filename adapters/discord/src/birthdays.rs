// SPDX-License-Identifier: AGPL-3.0-only
//! Fecha propia de cada persona y saludo diario.
use std::{convert::Infallible, time::Duration};

use serenity::all::{
    CommandInteraction, CommandOptionType, CreateAllowedMentions, CreateCommandOption,
    CreateMessage, GuildId, Http, Nonce, ResolvedOption, ResolvedValue, StatusCode, Timestamp,
    UserId,
};
use tokio::time::sleep;

use crate::{
    report,
    settings::{Greeting, Store},
    vault::{Birthday, Vault},
};

#[cfg(test)]
mod tests;

pub const UNAVAILABLE: &str = "Los cumpleaños no están disponibles en esta instalación. La ventana o el registro del bot indica el motivo.";
const MONTHS: [&str; 12] = [
    "enero",
    "febrero",
    "marzo",
    "abril",
    "mayo",
    "junio",
    "julio",
    "agosto",
    "septiembre",
    "octubre",
    "noviembre",
    "diciembre",
];
/// Las menciones de un mensaje ocupan menos de 1000 caracteres.
const PER_MESSAGE: usize = 30;

impl Birthday {
    fn new(day: i64, month: i64) -> Option<Self> {
        let days = match month {
            2 => 29,
            4 | 6 | 9 | 11 => 30,
            1..=12 => 31,
            _ => return None,
        };
        (1..=days).contains(&day).then_some(Self {
            day: u8::try_from(day).ok()?,
            month: u8::try_from(month).ok()?,
        })
    }

    fn text(self) -> String {
        format!("{} de {}", self.day, MONTHS[usize::from(self.month) - 1])
    }
}

/// Fecha y hora en la zona del servidor.
struct Local {
    year: i32,
    today: Birthday,
    hour: u8,
}

impl Local {
    fn at(time: Timestamp, offset: i8) -> Option<Self> {
        let seconds = time.unix_timestamp() + i64::from(offset) * 3600;
        let time = Timestamp::from_unix_timestamp(seconds).ok()?;
        Some(Self {
            year: time.year(),
            today: Birthday {
                day: time.day(),
                month: time.month().into(),
            },
            hour: time.hour(),
        })
    }

    fn id(&self) -> String {
        format!(
            "{}-{:02}-{:02}",
            self.year, self.today.month, self.today.day
        )
    }

    fn celebrates(&self, date: Birthday) -> bool {
        let leap = self.year % 4 == 0 && (self.year % 100 != 0 || self.year % 400 == 0);
        let february = |day| Birthday { day, month: 2 };
        date == self.today || (!leap && date == february(29) && self.today == february(28))
    }
}

pub fn options() -> Vec<CreateCommandOption> {
    let subcommand = |name, description| {
        CreateCommandOption::new(CommandOptionType::SubCommand, name, description)
    };
    let day = CreateCommandOption::new(CommandOptionType::Integer, "dia", "Día.")
        .min_int_value(1)
        .max_int_value(31)
        .required(true);
    let month = CreateCommandOption::new(CommandOptionType::Integer, "mes", "Mes.").required(true);
    let month = MONTHS
        .into_iter()
        .zip(1..)
        .fold(month, |option, (name, number)| {
            option.add_int_choice(name, number)
        });
    vec![
        subcommand("guardar", "Guardá tu día y mes para que el bot te salude.")
            .add_sub_option(day)
            .add_sub_option(month),
        subcommand("ver", "Consultá la fecha que guardaste."),
        subcommand("borrar", "Eliminá tu fecha."),
    ]
}

#[derive(Debug, PartialEq, Eq)]
enum Order {
    Save(Birthday),
    Show,
    Delete,
}

fn parse(command: &CommandInteraction) -> Option<Order> {
    let options = command.data.options();
    let [
        ResolvedOption {
            name,
            value: ResolvedValue::SubCommand(values),
            ..
        },
    ] = options.as_slice()
    else {
        return None;
    };
    let (mut day, mut month) = (None, None);
    for option in values {
        match (option.name, &option.value) {
            ("dia", ResolvedValue::Integer(value)) => day = Some(*value),
            ("mes", ResolvedValue::Integer(value)) => month = Some(*value),
            _ => return None,
        }
    }
    match (*name, values.is_empty()) {
        ("guardar", _) => Birthday::new(day?, month?).map(Order::Save),
        ("ver", true) => Some(Order::Show),
        ("borrar", true) => Some(Order::Delete),
        _ => None,
    }
}

/// Atiende la fecha de quien ejecuta el comando. Nunca recibe a otra persona.
pub async fn run(command: &CommandInteraction, store: &Store, vault: Option<&Vault>) -> String {
    let Some(vault) = vault else {
        return UNAVAILABLE.into();
    };
    let user = command.user.id;
    match parse(command) {
        None => "Esa fecha no existe. Revisá el día y el mes.".into(),
        Some(Order::Show) => match vault.get(user).await {
            Some(date) => format!("Tu cumpleaños guardado es el {}.", date.text()),
            None => "No tenés una fecha guardada.".into(),
        },
        Some(Order::Delete) => match vault.remove(user).await {
            Ok(()) => "Listo. No queda ninguna fecha tuya guardada.".into(),
            Err(error) => error.into(),
        },
        Some(Order::Save(date)) => {
            // Sin saludos activos, la fecha no tendría uso.
            let Some(greeting) = store.get().await.birthdays else {
                return "La administración todavía no activó los saludos de cumpleaños. No guardé nada.".into();
            };
            if let Err(error) = vault.set(user, date).await {
                return error.into();
            }
            let missed = Local::at(Timestamp::now(), greeting.offset).is_some_and(|now| {
                now.celebrates(date) && greeting.greeted.as_deref() == Some(now.id().as_str())
            });
            format!(
                "Guardé tu cumpleaños, {}. Ese día voy a publicar un saludo con tu mención en <#{}>.{} Podés borrarlo con `/cumple borrar`.",
                date.text(),
                greeting.channel,
                if missed {
                    " El saludo de hoy ya salió, así que el tuyo va a ser el año que viene."
                } else {
                    ""
                }
            )
        }
    }
}

pub fn render(text: &str, people: &[UserId], server: &str) -> String {
    let mentions: Vec<_> = people.iter().map(|id| format!("<@{id}>")).collect();
    let mentions = match mentions.split_last() {
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} y {last}", rest.join(", ")),
        None => String::new(),
    };
    text.replace("{servidor}", server)
        .replace("{personas}", &mentions)
        .chars()
        .take(2000)
        .collect()
}

/// Personas que cumplen hoy y siguen en el servidor. Borra las fechas de quienes se fueron.
async fn present(
    http: &Http,
    guild: GuildId,
    vault: &Vault,
    now: &Local,
) -> serenity::Result<Vec<UserId>> {
    let mut present = Vec::new();
    for user in vault.matching(|date| now.celebrates(date)).await {
        match http.get_member(guild, user).await {
            Ok(_) => present.push(user),
            Err(serenity::Error::Http(error))
                if error.status_code() == Some(StatusCode::NOT_FOUND) =>
            {
                if let Err(error) = vault.remove(user).await {
                    eprintln!("{error}");
                }
            }
            Err(error) => return Err(error),
        }
    }
    Ok(present)
}

async fn greet(
    http: &Http,
    guild: GuildId,
    store: &Store,
    vault: &Vault,
    time: Timestamp,
) -> serenity::Result<()> {
    let Some(greeting) = store.get().await.birthdays else {
        return Ok(());
    };
    let Some(now) = Local::at(time, greeting.offset) else {
        return Ok(());
    };
    let id = now.id();
    if now.hour < greeting.hour || greeting.greeted.as_ref() == Some(&id) {
        return Ok(());
    }
    let people = present(http, guild, vault, &now).await?;
    if people.is_empty() {
        return Ok(());
    }
    let server = http.get_guild(guild).await?.name;
    for (part, people) in people.chunks(PER_MESSAGE).enumerate() {
        let message = CreateMessage::new()
            .content(render(&greeting.text, people, &server))
            .allowed_mentions(CreateAllowedMentions::new().users(people))
            // Discord descarta el mensaje si un reintento lo repite.
            .nonce(Nonce::String(format!("cumple-{id}-{part}")))
            .enforce_nonce(true);
        match greeting.channel.send_message(http, message).await {
            // Discord aceptó el mensaje, aunque la respuesta no se entienda. No repetirlo.
            Ok(_) | Err(serenity::Error::Json(_)) => {}
            Err(error) => return Err(error),
        }
    }
    let saved = store.change(|settings| {
        if let Some(Greeting { greeted, .. }) = &mut settings.birthdays {
            *greeted = Some(id);
        }
    });
    if let Err(error) = saved.await {
        eprintln!("{error}");
    }
    Ok(())
}

pub async fn greet_daily(
    http: &Http,
    guild: GuildId,
    store: &Store,
    vault: Option<&Vault>,
) -> Infallible {
    let Some(vault) = vault else {
        return std::future::pending().await;
    };
    let mut wait = Duration::from_secs(60);
    loop {
        sleep(wait).await;
        wait = Duration::from_secs(60);
        if let Err(error) = greet(http, guild, store, vault, Timestamp::now()).await {
            // Un rechazo, por ejemplo por permisos, no se resuelve en un minuto.
            if matches!(&error, serenity::Error::Http(http)
                if http.status_code().is_some_and(|status| status.is_client_error()))
            {
                wait = Duration::from_secs(3600);
            }
            report("saludar por los cumpleaños", error);
        }
    }
}
