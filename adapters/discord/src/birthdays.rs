// SPDX-License-Identifier: AGPL-3.0-only
//! Fecha propia de cada persona y saludo diario.
use std::{convert::Infallible, pin::pin, time::Duration};

use bot_application::calendar::{DayMonth, LocalTime};
use ring::rand::{SecureRandom, SystemRandom};
use serenity::all::{
    CommandInteraction, CommandOptionType, CreateAllowedMentions, CreateCommandOption,
    CreateMessage, GuildId, Http, HttpError, Nonce, StatusCode, Timestamp, UserId,
};
use tokio::time::{Instant, sleep, timeout};

use crate::{
    args::Args,
    channels::limited,
    dispatch::Dispatches,
    info::escape,
    members::render_template,
    report,
    settings::{Greeting, Store},
    vault::{Birthday, Choices, Vault},
    visibility::page,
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
/// Discord descarta copias durante unos minutos. El reintento sale mucho antes.
const RETRY: Duration = Duration::from_secs(1);
/// Espera después de un rechazo, por ejemplo por permisos. No se resuelve en un minuto.
const PAUSE: Duration = Duration::from_secs(3600);
/// Lugar de las menciones en el texto. Tiene que aparecer una sola vez.
const PEOPLE: &str = "{personas}";
/// Cada cuánto se comprueba que un envío demorado siga autorizado.
const CHECK: Duration = Duration::from_millis(250);
/// Plazo de cada intento, en comprobaciones. Son 30 segundos.
const CHECKS: usize = 120;
/// Código de Discord. Un 404 con otro código no dice nada sobre la persona.
const UNKNOWN_MEMBER: isize = 10007;
/// Días que abarca `/cumple proximos`, contando hoy.
const AHEAD: i64 = 30;
/// Cada nombre necesita una consulta a Discord.
const PER_PAGE: usize = 10;
const NO_DATE: &str = "No cambié nada. Primero guardá tu fecha con `/cumple guardar`.";

impl Birthday {
    /// Los valores del comando. Solo admite fechas que existen.
    fn new(day: i64, month: i64) -> Option<Self> {
        let (day, month) = (u8::try_from(day).ok()?, u8::try_from(month).ok()?);
        DayMonth::new(day, month).map(|_| Self { day, month })
    }

    /// `None` si la fecha guardada no existe.
    fn valid(self) -> Option<DayMonth> {
        DayMonth::new(self.day, self.month)
    }

    fn text(self) -> Option<String> {
        let date = self.valid()?;
        let month = MONTHS.get(usize::from(date.month()) - 1)?;
        Some(format!("{} de {month}", date.day()))
    }

    fn is_today(self, now: &LocalTime) -> bool {
        self.valid().is_some_and(|date| now.celebrates(date))
    }
}

/// Lleva el reloj a la zona del servidor.
fn local(time: Timestamp, offset: i8) -> Option<LocalTime> {
    let seconds = time.unix_timestamp() + i64::from(offset) * 3600;
    let time = Timestamp::from_unix_timestamp(seconds).ok()?;
    LocalTime::new(time.year(), time.month().into(), time.day(), time.hour())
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
    let page = || {
        CreateCommandOption::new(CommandOptionType::Integer, "pagina", "Página de la lista.")
            .min_int_value(1)
    };
    let flag =
        |name, description| CreateCommandOption::new(CommandOptionType::Boolean, name, description);
    vec![
        subcommand("guardar", "Guardá tu día y mes para que el bot te salude.")
            .add_sub_option(day)
            .add_sub_option(month.clone()),
        subcommand("ver", "Consultá la fecha que guardaste."),
        subcommand("borrar", "Eliminá tu fecha."),
        subcommand(
            "proximos",
            "Consultá quiénes cumplen en los próximos 30 días.",
        )
        .add_sub_option(page()),
        subcommand("calendario", "Consultá los cumpleaños de un mes.")
            .add_sub_option(month)
            .add_sub_option(page()),
        subcommand("visibilidad", "Elegí si aparecés en el calendario.").add_sub_option(flag(
            "mostrar",
            "Verdadero para que cualquiera del servidor vea tu nombre, día y mes.",
        )),
        subcommand("saludo", "Elegí si querés que el bot te salude.").add_sub_option(flag(
            "activar",
            "Verdadero para recibir el saludo. Falso para que no se publique.",
        )),
    ]
}

#[derive(Debug, PartialEq, Eq)]
enum Order {
    Save(Birthday),
    Show,
    Delete,
    Upcoming(usize),
    Month(u8, usize),
    Visibility(Option<bool>),
    Greeting(Option<bool>),
}

fn parse(command: &CommandInteraction) -> Option<Order> {
    let (action, mut args) = Args::of(command)?;
    let order = match action {
        "guardar" => Order::Save(Birthday::new(args.number("dia")?, args.number("mes")?)?),
        "ver" => Order::Show,
        "borrar" => Order::Delete,
        "proximos" => Order::Upcoming(page(&mut args)?),
        "calendario" => {
            let month = u8::try_from(args.number("mes")?).ok()?;
            Order::Month(
                Some(month).filter(|m| (1..=12).contains(m))?,
                page(&mut args)?,
            )
        }
        "visibilidad" => Order::Visibility(args.flag("mostrar")),
        "saludo" => Order::Greeting(args.flag("activar")),
        _ => return None,
    };
    // También rechaza opciones repetidas.
    args.finish()?;
    Some(order)
}

fn explain(choices: Choices) -> String {
    format!(
        "Calendario: {}.\nSaludo: {}.",
        if choices.calendar {
            "aparecés, con tu nombre, día y mes"
        } else {
            "no aparecés"
        },
        if choices.quiet { "apagado" } else { "activo" }
    )
}

/// Atiende la fecha de quien ejecuta el comando. De las demás personas solo muestra las que
/// aceptaron aparecer en el calendario.
pub async fn run(
    http: &Http,
    guild: GuildId,
    command: &CommandInteraction,
    store: &Store,
    vault: Option<&Vault>,
    now: Timestamp,
) -> String {
    let Some(vault) = vault else {
        return UNAVAILABLE.into();
    };
    let user = command.user.id;
    match parse(command) {
        None => "Esa fecha no existe. Revisá el día y el mes.".into(),
        Some(Order::Show) => match vault.get(user).await {
            Some(date) => match date.text() {
                Some(date) => format!(
                    "Tu cumpleaños guardado es el {date}.\n{}",
                    explain(vault.choices(user).await.unwrap_or_default())
                ),
                None => "Tu fecha guardada no es válida. Volvé a cargarla con `/cumple guardar` o eliminala con `/cumple borrar`.".into(),
            },
            None => "No tenés una fecha guardada.".into(),
        },
        Some(Order::Delete) => match vault.remove(user).await {
            Ok(()) => "Listo. No queda ninguna fecha tuya guardada.".into(),
            Err(error) => error.into(),
        },
        Some(Order::Save(date)) => save(user, date, store, vault, now).await,
        Some(Order::Upcoming(page)) => {
            // Sin saludos configurados no hay una zona elegida.
            let greeting = store.get().await.birthdays;
            let offset = greeting.map_or(0, |greeting| greeting.offset);
            let people = upcoming(&vault.calendar().await, now, offset);
            let list = Listing {
                title: format!("**Cumpleaños de los próximos {AHEAD} días** (UTC{offset:+})"),
                again: "/cumple proximos".into(),
                people,
            };
            list.show(http, guild, vault, page).await
        }
        Some(Order::Month(month, page)) => {
            let mut people = vault.calendar().await;
            people.retain(|(_, date)| date.month == month && date.valid().is_some());
            people.sort_by_key(|(user, date)| (date.day, *user));
            let name = MONTHS[usize::from(month) - 1];
            let list = Listing {
                title: format!("**Cumpleaños de {name}**"),
                again: format!("/cumple calendario mes:{name}"),
                people,
            };
            list.show(http, guild, vault, page).await
        }
        Some(Order::Visibility(None) | Order::Greeting(None)) => match vault.choices(user).await {
            Some(choices) => explain(choices),
            None => "No tenés una fecha guardada.".into(),
        },
        Some(Order::Visibility(Some(show))) => {
            let saved = vault.choose(user, |choices| choices.calendar = show).await;
            answer(
                saved,
                if show {
                    "Listo. Cualquiera del servidor puede ver tu nombre, día y mes en `/cumple calendario` y `/cumple proximos`. Nunca el año. El saludo no cambió."
                } else {
                    "Listo. Ya no aparecés en el calendario. El saludo no cambió."
                },
            )
        }
        Some(Order::Greeting(Some(on))) => {
            let saved = vault.choose(user, |choices| choices.quiet = !on).await;
            answer(
                saved,
                if on {
                    "Listo. El bot te va a saludar si la administración tiene activos los saludos. El calendario no cambió."
                } else {
                    "Listo. No voy a publicar tu saludo. Tu fecha sigue guardada y el calendario no cambió."
                },
            )
        }
    }
}

fn answer(saved: Result<bool, &'static str>, done: &str) -> String {
    match saved {
        Ok(true) => done.into(),
        Ok(false) => NO_DATE.into(),
        Err(error) => error.into(),
    }
}

async fn save(
    user: UserId,
    date: Birthday,
    store: &Store,
    vault: &Vault,
    time: Timestamp,
) -> String {
    // Sin saludos activos, la fecha no tendría uso.
    let Some(greeting) = store.get().await.birthdays else {
        return "La administración todavía no activó los saludos de cumpleaños. No guardé nada."
            .into();
    };
    if let Err(error) = vault.set(user, date).await {
        return error.into();
    }
    let choices = vault.choices(user).await.unwrap_or_default();
    let text = date.text().unwrap_or_default();
    if choices.quiet {
        return format!(
            "Guardé tu cumpleaños, {text}. Tu saludo sigue apagado. Podés activarlo con `/cumple saludo` o borrar la fecha con `/cumple borrar`."
        );
    }
    let missed = match local(time, greeting.offset) {
        Some(now) if date.is_today(&now) => {
            let id = now.day_id();
            greeting.greeted.as_ref() == Some(&id) || vault.greeted(user, &id).await
        }
        _ => false,
    };
    format!(
        "Guardé tu cumpleaños, {text}. Ese día voy a publicar un saludo con tu mención en <#{}>.{} Podés borrarlo con `/cumple borrar`.",
        greeting.channel,
        if missed {
            " El saludo de hoy ya salió, así que el tuyo va a ser el año que viene."
        } else {
            ""
        }
    )
}

/// Ordena a quienes cumplen desde hoy. El 29 de febrero sigue la misma regla que el saludo.
fn upcoming(people: &[(UserId, Birthday)], now: Timestamp, offset: i8) -> Vec<(UserId, Birthday)> {
    let days = (0..AHEAD).filter_map(|day| {
        let time = now.unix_timestamp() + day * 24 * 60 * 60;
        local(Timestamp::from_unix_timestamp(time).ok()?, offset)
    });
    days.flat_map(|day| {
        let today = people.iter().filter(move |(_, date)| date.is_today(&day));
        today.copied()
    })
    .collect()
}

struct Listing {
    title: String,
    /// Comando para pedir otra página.
    again: String,
    people: Vec<(UserId, Birthday)>,
}

impl Listing {
    /// Usa el nombre actual, sin mencionar a nadie.
    async fn show(self, http: &Http, guild: GuildId, vault: &Vault, page: usize) -> String {
        let Self {
            title,
            again,
            people,
        } = self;
        if people.is_empty() {
            return format!(
                "{title}\nNadie que haya aceptado aparecer. Para sumarte usá `/cumple visibilidad`."
            );
        }
        let total = people.len().div_ceil(PER_PAGE);
        let Some(shown) = page
            .checked_sub(1)
            .and_then(|at| people.chunks(PER_PAGE).nth(at))
        else {
            return format!("Esa página no existe. Consultá `{again}`.");
        };
        let mut lines = vec![title];
        for (user, _) in shown {
            let seen = vault.enrollments().await;
            let member = limited(http.get_member(guild, *user)).await;
            // Pudo dejar de aceptarlo, cambiar la fecha o borrarla durante la consulta.
            let current = vault.calendar().await;
            let Some((_, date)) = current.iter().find(|(id, _)| id == user) else {
                continue;
            };
            let date = date.text().unwrap_or_default();
            match member {
                Ok(member) => lines.push(format!("{date} · {}", escape(member.display_name()))),
                Err(error) if is_absent(&error) => {
                    if let Err(error) = vault.remove_absent(*user, seen).await {
                        eprintln!("{error}");
                    }
                }
                Err(error) => {
                    report("consultar un cumpleaños", error);
                    lines.push(
                        "No pude consultar los demás nombres. Probá de nuevo en un rato.".into(),
                    );
                    break;
                }
            }
        }
        if total > 1 {
            lines.push(format!("Página {page} de {total}"));
            if page < total {
                lines.push(format!("Para seguir: `{again} pagina:{}`", page + 1));
            }
        }
        lines.join("\n")
    }
}

/// Discord confirmó que la persona no está en el servidor.
fn is_absent(error: &serenity::Error) -> bool {
    matches!(error, serenity::Error::Http(HttpError::UnsuccessfulRequest(response))
        if response.status_code == StatusCode::NOT_FOUND
            && response.error.code == UNKNOWN_MEMBER)
}

pub fn render(text: &str, people: &[UserId], server: &str) -> String {
    let mentions: Vec<_> = people.iter().map(|id| format!("<@{id}>")).collect();
    let mentions = match mentions.split_last() {
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} y {last}", rest.join(", ")),
        None => String::new(),
    };
    render_template(text, PEOPLE, &mentions, server)
}

/// Personas sin saludar que cumplen hoy y siguen en el servidor. Borra las fechas de quienes se fueron.
async fn present(
    http: &Http,
    guild: GuildId,
    vault: &Vault,
    now: &LocalTime,
) -> serenity::Result<Vec<UserId>> {
    let mut present = Vec::new();
    for user in vault
        .pending(&now.day_id(), |date| date.is_today(now))
        .await
    {
        let seen = vault.enrollments().await;
        match http.get_member(guild, user).await {
            Ok(_) => present.push(user),
            Err(error) if is_absent(&error) => {
                if let Err(error) = vault.remove_absent(user, seen).await {
                    eprintln!("{error}");
                }
            }
            Err(error) => return Err(error),
        }
    }
    Ok(present)
}

/// Indica que Discord no publicó el mensaje. Ante la duda, `false`.
fn was_rejected(error: &serenity::Error) -> bool {
    match error {
        serenity::Error::Http(HttpError::UnsuccessfulRequest(response)) => {
            response.status_code.is_client_error()
        }
        serenity::Error::Http(HttpError::Request(error)) => error.is_connect(),
        _ => false,
    }
}

/// Identifica un mensaje y sus reintentos. No depende del reloj ni de las personas.
fn unique() -> Option<String> {
    let mut value = [0; 8];
    SystemRandom::new().fill(&mut value).ok()?;
    Some(format!("cumple-{:016x}", u64::from_ne_bytes(value)))
}

/// Saludos de un día con una misma configuración.
struct Round<'a> {
    http: &'a Http,
    store: &'a Store,
    vault: &'a Vault,
    greeting: &'a Greeting,
    now: &'a LocalTime,
    day: &'a str,
    server: &'a str,
}

impl Round<'_> {
    async fn unchanged(&self) -> bool {
        self.store.get().await.birthdays.as_ref() == Some(self.greeting)
    }

    /// Quienes todavía pueden recibir el saludo que tienen reservado.
    async fn allowed(&self, people: &[UserId]) -> Vec<UserId> {
        if !self.unchanged().await {
            return Vec::new();
        }
        let today = |date: Birthday| date.is_today(self.now);
        self.vault.reserved(people, self.day, today).await
    }

    /// `None` si se abandonó el envío sin conocer el resultado.
    async fn attempt(&self, people: &[UserId], nonce: &str) -> Option<serenity::Result<()>> {
        let message = CreateMessage::new()
            .content(render(&self.greeting.text, people, self.server))
            .allowed_mentions(CreateAllowedMentions::new().users(people))
            // Discord descarta el mensaje si un reintento lo repite.
            .nonce(Nonce::String(nonce.into()))
            .enforce_nonce(true);
        let mut sending = pin!(self.greeting.channel.send_message(self.http, message));
        for _ in 0..CHECKS {
            match timeout(CHECK, &mut sending).await {
                // Discord aceptó el mensaje, aunque la respuesta no se entienda. No repetirlo.
                Ok(Ok(_) | Err(serenity::Error::Json(_))) => return Some(Ok(())),
                Ok(Err(error)) => return Some(Err(error)),
                // Serenity puede estar esperando para reenviar. Hay que respetar una baja.
                Err(_) if self.allowed(people).await.len() < people.len() => return None,
                Err(_) => {}
            }
        }
        None
    }

    /// Publica un saludo reservado. Solo anula la reserva si es seguro que no salió.
    async fn publish(&self, people: &[UserId], nonce: &str) -> serenity::Result<()> {
        match self.attempt(people, nonce).await {
            Some(Ok(())) => return Ok(()),
            Some(Err(error)) if was_rejected(&error) => {
                if let Err(error) = self.vault.release(people, self.day).await {
                    eprintln!("{error}");
                }
                return Err(error);
            }
            _ => sleep(RETRY).await,
        }
        // Conserva el valor. Si el primero llegó, Discord no publica otro.
        let people = self.allowed(people).await;
        let result = if people.is_empty() {
            None
        } else {
            self.attempt(&people, nonce).await
        };
        if !matches!(result, Some(Ok(()))) {
            eprintln!("No pude confirmar un saludo de cumpleaños. No lo repito porque pudo salir.");
        }
        result.unwrap_or(Ok(()))
    }
}

async fn greet(
    http: &Http,
    guild: GuildId,
    store: &Store,
    vault: &Vault,
    time: Timestamp,
    dispatches: &Dispatches,
) -> serenity::Result<()> {
    let Some(greeting) = store.get().await.birthdays else {
        return Ok(());
    };
    let Some(now) = local(time, greeting.offset) else {
        return Ok(());
    };
    if !now.greeting_due(greeting.hour, greeting.greeted.as_deref()) {
        return Ok(());
    }
    let id = now.day_id();
    let today = |date: Birthday| date.is_today(&now);
    let people = present(http, guild, vault, &now).await?;
    if !people.is_empty() {
        // Solo puede ocurrir si se editó el archivo de ajustes a mano.
        if greeting.text.matches(PEOPLE).count() != 1 {
            eprintln!("El texto de cumpleaños tiene que incluir {PEOPLE} una sola vez. No saludé.");
            return Ok(());
        }
        let server = http.get_guild(guild).await?.name;
        let round = Round {
            http,
            store,
            vault,
            greeting: &greeting,
            now: &now,
            day: &id,
            server: &server,
        };
        for people in people.chunks(PER_MESSAGE) {
            // Si cambió la configuración, el resto sale con la nueva en la próxima revisión.
            if !round.unchanged().await {
                return Ok(());
            }
            let Some(nonce) = unique() else {
                eprintln!("El sistema no generó un valor aleatorio. No publiqué el saludo.");
                return Ok(());
            };
            // Durante el cierre, el resto queda pendiente y el día abierto.
            let Some(_permit) = dispatches.begin() else {
                return Ok(());
            };
            match vault.claim(people, &id, today).await {
                Ok(people) if people.is_empty() => {}
                Ok(people) => round.publish(&people, &nonce).await?,
                Err(error) => {
                    eprintln!("{error}");
                    return Ok(());
                }
            }
        }
    }
    // Alguien pudo guardar su fecha durante el envío. Sin cumpleaños, el día sigue abierto.
    if !vault.pending(&id, today).await.is_empty() || vault.matching(today).await.is_empty() {
        return Ok(());
    }
    let saved = store.change(|settings| {
        // El cierre solo vale para la configuración con la que se saludó.
        if let Some(current) = &mut settings.birthdays
            && *current == greeting
        {
            current.greeted = Some(id);
        }
    });
    if let Err(error) = saved.await {
        eprintln!("{error}");
    }
    Ok(())
}

/// Una revisión. Las bajas pendientes no dependen de los saludos ni de su pausa.
async fn daily(
    http: &Http,
    guild: GuildId,
    store: &Store,
    vault: &Vault,
    time: Timestamp,
    resume: &mut Instant,
    dispatches: &Dispatches,
) {
    if let Err(error) = vault.flush().await {
        eprintln!("{error}");
    }
    if Instant::now() < *resume {
        return;
    }
    if let Err(error) = greet(http, guild, store, vault, time, dispatches).await {
        if matches!(&error, serenity::Error::Http(http)
            if http.status_code().is_some_and(|status| status.is_client_error()))
        {
            *resume = Instant::now() + PAUSE;
        }
        report("saludar por los cumpleaños", error);
    }
}

pub async fn greet_daily(
    http: &Http,
    guild: GuildId,
    store: &Store,
    vault: Option<&Vault>,
    dispatches: &Dispatches,
) -> Infallible {
    let Some(vault) = vault else {
        return std::future::pending().await;
    };
    let mut resume = Instant::now();
    loop {
        sleep(Duration::from_secs(60)).await;
        daily(
            http,
            guild,
            store,
            vault,
            Timestamp::now(),
            &mut resume,
            dispatches,
        )
        .await;
    }
}
