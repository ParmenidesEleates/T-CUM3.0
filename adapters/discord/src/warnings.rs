// SPDX-License-Identifier: AGPL-3.0-only
//! Advertencias temporales, privadas y solo en memoria. No guarda quién moderó, no escribe
//! identidades en el registro y no envía mensajes a nadie.
use std::{
    num::NonZeroU64,
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use bot_application::{
    modules::Module,
    warnings::{Error, LIFETIME, Ledger, MAX_PER_PERSON, REVIEW_FROM, Reason, Ticket, Warning},
};
use serenity::all::{
    CommandDataOption, CommandDataOptionValue, CommandInteraction, CommandOptionType,
    CreateCommandOption, GuildId, Http, InteractionId, UserId,
};
use tokio::time::timeout;

use crate::{
    moderation::{self, Standing},
    settings::Store,
};

#[cfg(test)]
pub mod tests;

/// Etiqueta y valor de cada motivo. Son los únicos que se aceptan.
const REASONS: &[(&str, &str, Reason)] = &[
    ("Spam", "spam", Reason::Spam),
    ("Acoso", "acoso", Reason::Harassment),
    ("Insultos", "insultos", Reason::Insults),
    ("Otro", "otro", Reason::Other),
];
/// Cifras del identificador más largo posible.
const MAX_ID: u16 = 20;
/// Plazo de todas las consultas. Evita decidir con permisos leídos hace mucho.
const CONSULT: Duration = Duration::from_secs(10);

const INVALID: &str = "Revisá los datos del comando.";
const PAUSED: &str =
    "La administración pausó la moderación mientras atendía el pedido. No hice ningún cambio.";
const NO_BOTS: &str = "Las advertencias son para personas, no para bots.";
const REFUSED: &str = "No podés gestionar las advertencias de esa persona. Su rol más alto iguala o supera al tuyo, o no pude comprobarlo.";
const NO_PERMISSION: &str = "Ya no tenés permiso para aislar temporalmente a miembros.";
const ABSENT: &str = "Esa persona no está en el servidor. No conservo advertencias suyas.";

#[derive(Clone, Copy)]
enum Action {
    Add(Reason),
    View,
    Retire(InteractionId),
}

pub fn options() -> Vec<CreateCommandOption> {
    let subcommand = |name, description, extra: Option<CreateCommandOption>| {
        let user = CreateCommandOption::new(
            CommandOptionType::User,
            "usuario",
            "Persona del servidor con un rol inferior al tuyo.",
        )
        .required(true);
        let command = CreateCommandOption::new(CommandOptionType::SubCommand, name, description)
            .add_sub_option(user);
        match extra {
            Some(option) => command.add_sub_option(option.required(true)),
            None => command,
        }
    };
    let reason = REASONS.iter().fold(
        CreateCommandOption::new(CommandOptionType::String, "motivo", "Motivo general."),
        |option, (label, value, _)| option.add_string_choice(*label, *value),
    );
    let id = CreateCommandOption::new(
        CommandOptionType::String,
        "id",
        "ID que muestra /advertencias ver.",
    )
    .max_length(MAX_ID);
    vec![
        subcommand(
            "agregar",
            "Agregá una advertencia que vence en 24 horas.",
            Some(reason),
        ),
        subcommand("ver", "Consultá las advertencias vigentes.", None),
        subcommand("retirar", "Retirá una advertencia por su ID.", Some(id)),
    ]
}

/// Solo cifras, sin signos, espacios ni ceros a la izquierda.
fn parse_id(text: &str) -> Option<InteractionId> {
    if text.len() > MAX_ID.into()
        || text.starts_with('0')
        || !text.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    text.parse::<NonZeroU64>().ok().map(InteractionId::from)
}

/// Acepta solo lo que ofrece el registro. Una opción repetida, ajena o de otro tipo anula todo.
fn parse(command: &CommandInteraction) -> Option<(UserId, Action)> {
    use CommandDataOptionValue::{String, SubCommand, User};
    let [
        CommandDataOption {
            name,
            value: SubCommand(options),
            ..
        },
    ] = command.data.options.as_slice()
    else {
        return None;
    };
    let (mut user, mut reason, mut id) = (None, None, None);
    for option in options {
        let repeated = match (option.name.as_str(), &option.value) {
            ("usuario", User(value)) if command.data.resolved.users.contains_key(value) => {
                user.replace(*value).is_some()
            }
            ("motivo", String(text)) => {
                let (_, _, value) = REASONS.iter().find(|(_, value, _)| value == text)?;
                reason.replace(*value).is_some()
            }
            ("id", String(text)) => id.replace(parse_id(text)?).is_some(),
            _ => return None,
        };
        if repeated {
            return None;
        }
    }
    let action = match (name.as_str(), reason, id) {
        ("agregar", Some(reason), None) => Action::Add(reason),
        ("ver", None, None) => Action::View,
        ("retirar", None, Some(id)) => Action::Retire(id),
        _ => return None,
    };
    Some((user?, action))
}

/// Redondea hacia arriba para no anunciar cero minutos en algo vigente.
fn time_left(remaining: Duration) -> String {
    let minutes = remaining.as_nanos().div_ceil(60_000_000_000);
    match (minutes / 60, minutes % 60) {
        (0, minutes) => format!("{minutes} min"),
        (hours, 0) => format!("{hours} h"),
        (hours, minutes) => format!("{hours} h {minutes} min"),
    }
}

pub fn label(reason: Reason) -> &'static str {
    let found = REASONS.iter().find(|(_, _, other)| *other == reason);
    found.map_or("Otro", |(label, _, _)| label)
}

fn describe(warnings: &[Warning<InteractionId>]) -> String {
    warnings
        .iter()
        .map(|warning| {
            let label = label(warning.reason);
            let left = time_left(warning.remaining);
            format!("\n• `{}` · {label} · vence en {left}", warning.id)
        })
        .collect()
}

/// Sugerencia para quien modera. Nunca se aplica una sanción automática.
fn review(count: usize) -> &'static str {
    if count >= REVIEW_FROM {
        "\n👀 Conviene que el equipo revise la situación. No apliqué ninguna sanción."
    } else {
        ""
    }
}

fn explain(error: Error) -> String {
    match error {
        Error::Busy => {
            "Estoy comprobando demasiados pedidos a la vez. No hice ningún cambio. Probá de nuevo."
                .into()
        }
        Error::Saturated => {
            "Recibí demasiados pedidos de advertencias en la última hora. No agregué otra. Probá más tarde."
                .into()
        }
        Error::Duplicate => "Ya había recibido ese pedido. No agregué otra advertencia.".into(),
        Error::Departed => {
            "Esa persona salió del servidor mientras lo comprobaba. No hice ningún cambio.".into()
        }
        Error::PersonFull => format!(
            "Esa persona ya tiene {MAX_PER_PERSON} advertencias vigentes. No agregué otra."
        ),
        Error::Full => {
            "Llegué al límite de advertencias de esta instalación. No agregué otra. Probá más tarde."
                .into()
        }
        Error::NotFound => "Esa persona no tiene una advertencia vigente con ese ID.".into(),
    }
}

type Book = Ledger<UserId, InteractionId>;
type Clock = Box<dyn Fn() -> Duration + Send + Sync>;

// No implementar Debug. Contiene datos personales.
pub struct Warnings {
    /// Nunca se retiene durante una consulta a Discord.
    book: Mutex<Book>,
    /// Tiempo desde el inicio. No depende de la hora del equipo.
    clock: Clock,
    /// Plazo de las consultas. Solo las pruebas lo cambian.
    consult_timeout: Duration,
}

impl Default for Warnings {
    fn default() -> Self {
        let started = Instant::now();
        Self::with_clock(Box::new(move || started.elapsed()))
    }
}

/// Anula el pedido si no se completa, también cuando se cancela la tarea.
struct Reservation<'a> {
    warnings: &'a Warnings,
    ticket: Ticket,
}

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        self.warnings.book().0.cancel(self.ticket);
    }
}

impl Warnings {
    fn with_clock(clock: Clock) -> Self {
        Self {
            book: Mutex::default(),
            clock,
            consult_timeout: CONSULT,
        }
    }

    /// La hora se lee con el registro retenido, para que los cambios queden en orden.
    fn book(&self) -> (MutexGuard<'_, Book>, Duration) {
        let book = self.book.lock().unwrap_or_else(PoisonError::into_inner);
        let now = (self.clock)();
        (book, now)
    }

    fn reserve(&self, user: UserId) -> Result<Reservation<'_>, Error> {
        let ticket = self.book().0.begin(user)?;
        Ok(Reservation {
            warnings: self,
            ticket,
        })
    }

    /// Atiende `/advertencias` y `/mis-avisos` después de que la aplicación los autorizó.
    pub async fn run(
        &self,
        http: &Http,
        command: &CommandInteraction,
        guild: GuildId,
        store: &Store,
    ) -> serenity::Result<String> {
        match command.data.name.as_str() {
            "mis-avisos" if command.data.options.is_empty() => Ok(self.own(command.user.id)),
            "advertencias" => match parse(command) {
                Some((user, action)) => {
                    self.manage(http, command, guild, store, user, action).await
                }
                None => Ok(INVALID.into()),
            },
            _ => Ok(INVALID.into()),
        }
    }

    /// Advertencias vigentes de una persona.
    pub fn current(&self, user: UserId) -> Vec<Warning<InteractionId>> {
        let (mut book, now) = self.book();
        book.list(now, user)
    }

    fn own(&self, user: UserId) -> String {
        let warnings = self.current(user);
        if warnings.is_empty() {
            return "No tenés advertencias vigentes.".into();
        }
        format!("**Tus advertencias vigentes**{}", describe(&warnings))
    }

    async fn manage(
        &self,
        http: &Http,
        command: &CommandInteraction,
        guild: GuildId,
        store: &Store,
        user: UserId,
        action: Action,
    ) -> serenity::Result<String> {
        let resolved = command.data.resolved.users.get(&user);
        if user.get() == command.application_id.get() || resolved.is_none_or(|user| user.bot) {
            return Ok(NO_BOTS.into());
        }
        // Se reserva antes de consultar para notar una salida simultánea. Las repeticiones y
        // los límites se comprueban después de autorizar.
        let reservation = match self.reserve(user) {
            Ok(reservation) => reservation,
            Err(error) => return Ok(explain(error)),
        };
        let consulted = moderation::consult(http, guild, command.user.id, user);
        let standing = timeout(self.consult_timeout, consulted)
            .await
            .map_err(|_| serenity::Error::Other("Se agotó el plazo de las consultas."))??;
        let refusal = match &standing {
            Standing::Protected => Some(REFUSED),
            Standing::Absent(actor) | Standing::Present { actor, .. } if !actor.can_time_out => {
                Some(NO_PERMISSION)
            }
            Standing::Absent(_) => {
                // Discord confirmó la ausencia. Puede faltar el aviso de salida.
                self.book().0.depart(user);
                Some(ABSENT)
            }
            Standing::Present { bot: true, .. } => Some(NO_BOTS),
            Standing::Present { outranked, .. } => (!outranked).then_some(REFUSED),
        };
        if let Some(refusal) = refusal {
            return Ok(refusal.into());
        }
        let (mut book, now) = self.book();
        // La pausa pudo llegar durante las consultas.
        let text = if !store.status().modules.enabled(Module::Moderation) {
            PAUSED.into()
        } else {
            match action {
                Action::Add(reason) => {
                    match book.commit(now, reservation.ticket, command.id, reason) {
                        Ok(count) => format!(
                            "Agregué la advertencia `{}`. Vence en {}. Esa persona tiene {count} de {MAX_PER_PERSON} vigentes.{}",
                            command.id,
                            time_left(LIFETIME),
                            review(count)
                        ),
                        Err(error) => explain(error),
                    }
                }
                Action::View => match book.list(now, user).as_slice() {
                    [] => "Esa persona no tiene advertencias vigentes.".into(),
                    warnings => format!(
                        "**Advertencias vigentes: {} de {MAX_PER_PERSON}**{}{}",
                        warnings.len(),
                        describe(warnings),
                        review(warnings.len())
                    ),
                },
                Action::Retire(id) => match book.retire(now, user, id) {
                    Ok(()) => format!("Retiré la advertencia `{id}`."),
                    Err(error) => explain(error),
                },
            }
        };
        // La reserva vuelve a pedir el registro al descartarse.
        drop(book);
        drop(reservation);
        Ok(text)
    }

    /// Borra las advertencias de quien dejó el servidor.
    pub async fn depart(&self, user: UserId) {
        self.book().0.depart(user);
    }

    /// Quita de la memoria lo vencido. Las consultas nunca lo muestran, aunque no se llame.
    pub async fn cleanup(&self) {
        let (mut book, now) = self.book();
        book.expire(now);
    }
}
