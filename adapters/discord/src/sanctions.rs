// SPDX-License-Identifier: AGPL-3.0-only
//! `/moderacion`: baneos con vencimiento, cifrados en disco. Solo se levanta el baneo que lleva
//! la marca de su tarea. Un pedido sin respuesta clara no se repite.
use std::{path::Path, time::Duration};

use bot_application::{
    history::{self, Act, Kind, Outcome, Reason, Reserved},
    sanctions::{Agenda, End, Error, Job, MAX_JOBS, Order, Stage, Why},
};
use serde::{Deserialize, Serialize};
use serenity::all::{
    CommandInteraction, CommandOptionType, CreateCommandOption, GuildId, Http, HttpError,
    StatusCode, UserId,
};
use tokio::{sync::Mutex, time::timeout};

use crate::{
    args::{Args, INVALID},
    gateway::explain,
    history_store::HistoryStore,
    moderation::{self, BAN_DELETE_DAYS, MAX_REASON, Standing},
    record, report,
    sealed::{Failure, Sealed},
};

#[cfg(test)]
mod tests;

/// Únicos plazos que se ofrecen y se aceptan, en minutos.
const TERMS: &[(&str, i32)] = &[
    ("1 hora", 60),
    ("6 horas", 6 * 60),
    ("12 horas", 12 * 60),
    ("1 día", 24 * 60),
    ("3 días", 3 * 24 * 60),
    ("1 semana", 7 * 24 * 60),
    ("2 semanas", 14 * 24 * 60),
    ("30 días", 30 * 24 * 60),
    ("90 días", 90 * 24 * 60),
];
const PER_PAGE: usize = 10;
/// Plazo de cada pedido a Discord.
const LIMIT: Duration = Duration::from_secs(30);
/// Máximo por revisión. El resto queda para el minuto siguiente.
const BATCH: usize = 50;
/// Consultas fallidas que terminan una revisión.
const MAX_FAILURES: usize = 3;
/// Distingue el caso del vencimiento del pedido que creó la tarea. Discord no usa ese bit.
const AUTOMATIC: u64 = 1 << 63;

const UNREADABLE: &str = "No se pudieron descifrar las sanciones temporales. No las modifiqué.";
const FAILED: &str = "No pude guardar el cambio en el equipo del bot. No hice la acción.";
const PENDING: &str =
    "Un cambio de las sanciones temporales no llegó al disco. Voy a reintentarlo.";
const UNKNOWN: &str = "No existe esa tarea o ya venció su plazo de conservación.";
const BUSY: &str = "Esa tarea está en curso y ya no se puede cancelar. Consultala en un momento con `/moderacion revisar`.";
const NO_RECORD: &str = "Para programar un vencimiento, el registro tiene que guardar los baneos de este canal. La administración lo activa con `/registro activar`. No hice la acción.";
const NOT_ALLOWED: &str = "No podés moderar a esa persona. Te falta el permiso para banear, su rol más alto iguala o supera al tuyo, o no pude comprobarlo.";

// Formato del archivo. No implementar Debug. Puede identificar a personas.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    last: u32,
    jobs: Vec<SavedJob>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedJob {
    id: u32,
    event: u64,
    target: u64,
    author: u64,
    channel: u64,
    marker: u64,
    at: i64,
    due: i64,
    stage: String,
    changed: i64,
    by: Option<u64>,
}

const STAGES: [(Stage, &str); 12] = [
    (Stage::Applying, "aplicando"),
    (Stage::Scheduled, "programada"),
    (Stage::Unconfirmed, "sin-confirmar"),
    (Stage::Lifting, "levantando"),
    (Stage::Review(Why::Changed), "revisar-otro-baneo"),
    (Stage::Review(Why::Refused), "revisar-rechazo"),
    (Stage::Review(Why::Doubtful), "revisar-duda"),
    (Stage::Review(Why::Unrecorded), "revisar-historial"),
    (Stage::Closed(End::Lifted), "levantada"),
    (Stage::Closed(End::Gone), "sin-baneo"),
    (Stage::Closed(End::Cancelled), "cancelada"),
    (Stage::Closed(End::Rejected), "rechazada"),
];

fn encode(agenda: &Agenda) -> Option<Vec<u8>> {
    let (last, jobs) = agenda.entries();
    let jobs = jobs.iter().map(|job| {
        let (_, stage) = STAGES.iter().find(|(stage, _)| *stage == job.stage)?;
        Some(SavedJob {
            id: job.id,
            event: job.order.event,
            target: job.order.target,
            author: job.order.author,
            channel: job.order.channel,
            marker: job.order.marker,
            at: job.order.at,
            due: job.order.due,
            stage: (*stage).into(),
            changed: job.changed,
            by: job.by,
        })
    });
    let jobs = jobs.collect::<Option<_>>()?;
    serde_json::to_vec(&Saved { last, jobs }).ok()
}

/// El núcleo vuelve a validar los límites.
fn decode(data: &[u8]) -> Option<Agenda> {
    let saved: Saved = serde_json::from_slice(data).ok()?;
    let jobs = saved.jobs.into_iter().map(|job| {
        // Un identificador nulo no existe en Discord.
        if [job.target, job.author, job.channel].contains(&0) {
            return None;
        }
        let (stage, _) = STAGES.iter().find(|(_, key)| *key == job.stage)?;
        Some(Job {
            id: job.id,
            order: Order {
                event: job.event,
                target: job.target,
                author: job.author,
                channel: job.channel,
                marker: job.marker,
                at: job.at,
                due: job.due,
            },
            stage: *stage,
            changed: job.changed,
            by: job.by,
        })
    });
    Agenda::restore(saved.last, jobs.collect::<Option<_>>()?).ok()
}

// No implementar Debug. Puede identificar a personas.
#[derive(Default)]
struct State {
    agenda: Agenda,
    /// La memoria tiene algo que no llegó al disco.
    unsaved: bool,
}

// No implementar Debug. Contiene la clave y datos personales.
pub struct Jobs {
    file: Sealed,
    state: Mutex<State>,
}

impl Jobs {
    /// Sin tareas no crea el archivo.
    pub fn open(directory: &Path, guild: GuildId, key: [u8; 32]) -> Result<Self, &'static str> {
        let file = Sealed::new(directory, "sanciones", guild, &key).ok_or(UNREADABLE)?;
        let agenda = match file.read() {
            Ok(Some(data)) => decode(&data).ok_or(UNREADABLE)?,
            Ok(None) => Agenda::default(),
            Err(Failure::Undecipherable) => return Err(UNREADABLE),
            Err(Failure::Unreadable) => {
                return Err("No se pudo leer el archivo de las sanciones temporales.");
            }
        };
        Ok(Self {
            file,
            state: Mutex::new(State {
                agenda,
                unsaved: false,
            }),
        })
    }

    fn save(&self, agenda: &Agenda) -> Option<()> {
        self.file.write(encode(agenda)?)
    }

    async fn read<T>(&self, look: impl FnOnce(&Agenda) -> T) -> T {
        look(&self.state.lock().await.agenda)
    }

    /// Un cambio solo vale después de guardarlo.
    async fn change<T>(&self, edit: impl FnOnce(&mut Agenda) -> T) -> Result<T, &'static str> {
        let mut state = self.state.lock().await;
        let mut next = state.agenda.clone();
        let result = edit(&mut next);
        if next != state.agenda {
            self.save(&next).ok_or(FAILED)?;
            *state = State {
                agenda: next,
                unsaved: false,
            };
        }
        Ok(result)
    }

    /// El hecho ya ocurrió, así que vale aunque falle el disco. `maintain` lo reintenta.
    async fn force(&self, edit: impl FnOnce(&mut Agenda) -> bool) -> Result<(), &'static str> {
        let mut state = self.state.lock().await;
        state.unsaved |= edit(&mut state.agenda);
        if state.unsaved {
            self.save(&state.agenda).ok_or(PENDING)?;
            state.unsaved = false;
        }
        Ok(())
    }

    /// Retira lo que cumplió el plazo del registro y reintenta lo pendiente. No usa la red, así
    /// que sirve también durante una pausa. Sin cambios no escribe.
    pub async fn maintain(&self, history: &HistoryStore, now: i64) -> Result<(), &'static str> {
        let days = history.read(|h| h.rules().days).await;
        self.force(|agenda| agenda.expire(days, now)).await
    }
}

pub fn options() -> Vec<CreateCommandOption> {
    use CommandOptionType::{Boolean, Integer, String, SubCommand, User};
    let sub = |name: &str, text: &str| CreateCommandOption::new(SubCommand, name, text);
    let person = |text: &str| CreateCommandOption::new(User, "persona", text);
    let term = |text: &str| {
        let option = CreateCommandOption::new(Integer, "tiempo", text).required(true);
        moderation::with_choices(option, TERMS)
    };
    let task = || {
        CreateCommandOption::new(Integer, "tarea", "Número de la tarea.")
            .min_int_value(1)
            .required(true)
    };
    let page = || {
        CreateCommandOption::new(Integer, "pagina", "Número de página.")
            .min_int_value(1)
            .max_int_value(MAX_JOBS.div_ceil(PER_PAGE) as u64)
    };
    vec![
        sub("ban-temporal", "Baneá a una persona durante un tiempo.")
            .add_sub_option(person("A quién banear. También acepta un ID.").required(true))
            .add_sub_option(term("Cuánto dura el baneo."))
            .add_sub_option(
                CreateCommandOption::new(
                    String,
                    "motivo",
                    "Queda en el registro de auditoría de Discord.",
                )
                .max_length(MAX_REASON),
            )
            .add_sub_option(moderation::with_choices(
                CreateCommandOption::new(
                    Integer,
                    "borrar",
                    "Mensajes recientes de esa persona que se borran.",
                ),
                BAN_DELETE_DAYS,
            )),
        sub(
            "programar",
            "Poné fecha de fin a un baneo hecho con el bot.",
        )
        .add_sub_option(person("ID de la persona baneada.").required(true))
        .add_sub_option(term("Cuánto falta para levantarlo, desde ahora.")),
        sub(
            "cancelar",
            "Cancelá un vencimiento. El baneo queda sin fecha de fin.",
        )
        .add_sub_option(task()),
        sub(
            "pendientes",
            "Consultá los vencimientos y lo que falta revisar.",
        )
        .add_sub_option(page()),
        sub("revisar", "Compará una tarea con el baneo actual.")
            .add_sub_option(task())
            .add_sub_option(CreateCommandOption::new(
                Boolean,
                "levantar",
                "Verdadero para levantar ahora el baneo de la tarea.",
            )),
        sub("historial", "Consultá los vencimientos terminados.")
            .add_sub_option(person("Persona afectada. También acepta un ID."))
            .add_sub_option(page()),
    ]
}

/// Sin respuesta en el plazo, no se sabe si el pedido tuvo efecto.
async fn limited<T>(request: impl Future<Output = serenity::Result<T>>) -> serenity::Result<T> {
    timeout(LIMIT, request)
        .await
        .unwrap_or(Err(serenity::Error::Other("Se agotó el plazo.")))
}

/// Comparación del baneo vigente con la marca de una tarea.
enum Current {
    Gone,
    Same,
    /// Sin marca o con otra. No se puede probar que sea el mismo.
    Other,
}

async fn compare(http: &Http, guild: GuildId, job: &Job) -> serenity::Result<Current> {
    let target = UserId::new(job.order.target);
    let ban = limited(moderation::banned(http, guild, target)).await?;
    Ok(match ban {
        None => Current::Gone,
        Some(ban) => {
            let marker = ban.reason.as_deref().and_then(moderation::marker);
            if marker == Some(job.order.marker) {
                Current::Same
            } else {
                Current::Other
            }
        }
    })
}

/// Comprueba el permiso y la jerarquía vigentes de quien modera.
async fn allowed(
    http: &Http,
    guild: GuildId,
    command: &CommandInteraction,
    target: UserId,
) -> serenity::Result<bool> {
    if target.get() == command.application_id.get() {
        return Ok(false);
    }
    let standing = moderation::consult(http, guild, command.user.id, target);
    Ok(match limited(standing).await? {
        Standing::Protected => false,
        Standing::Absent(actor) => actor.can_ban,
        Standing::Present {
            actor, outranked, ..
        } => actor.can_ban && outranked,
    })
}

enum Unnoted {
    /// Puede resolverse solo.
    Disk(&'static str),
    Rule(&'static str),
    Repeated,
}

/// Anota un caso antes de actuar. `None` si el registro está en pausa o excluye la acción.
async fn note(history: &HistoryStore, act: Act) -> Result<Option<u32>, Unnoted> {
    let reserved = history.change(|h| h.reserve(act, Reason::Unspecified));
    match reserved.await {
        Ok(Ok(Reserved::Skipped)) => Ok(None),
        Ok(Ok(Reserved::New(case))) => Ok(Some(case)),
        Ok(Ok(Reserved::Repeated(_))) => Err(Unnoted::Repeated),
        Ok(Err(history::Error::Full)) => Err(Unnoted::Rule(
            "El historial está lleno y no tiene casos resueltos para reemplazar.",
        )),
        Ok(Err(_)) => Err(Unnoted::Rule("La hora del equipo del bot es incorrecta.")),
        Err(error) => Err(Unnoted::Disk(error)),
    }
}

/// Anota cómo terminó la acción en la tarea y en su caso. Devuelve lo que falta decir.
async fn conclude(
    http: &Http,
    jobs: &Jobs,
    history: &HistoryStore,
    (job, stage, by): (u32, Stage, Option<u64>),
    (case, outcome): (Option<u32>, Outcome),
    now: i64,
) -> String {
    let mut text = format!("\nTarea `{job}`.");
    let mut saved = jobs.force(|a| a.advance(job, stage, by, now)).await;
    if let Some(case) = case {
        let settled = history.force(|h| h.settle(case, outcome)).await;
        saved = saved.and(settled);
        record::announce(http, history, case, now).await;
        text.push_str(&format!(" Caso `{case}`."));
    }
    if saved.is_err() {
        text.push_str(" No pude guardar el resultado. Voy a reintentarlo. No repitas la acción.");
    }
    text
}

fn outcome<T>(result: &serenity::Result<T>) -> Outcome {
    match result {
        Ok(_) => Outcome::Done,
        Err(error) if moderation::refused(error) => Outcome::Failed,
        Err(_) => Outcome::Uncertain,
    }
}

/// Levanta un baneo cuya marca se acaba de comprobar. Reserva antes de pedirlo.
async fn lift(
    http: &Http,
    guild: GuildId,
    jobs: &Jobs,
    history: &HistoryStore,
    job: &Job,
    // Pedido, responsable y canal de una orden manual.
    manual: Option<(u64, u64, u64)>,
    now: i64,
) -> String {
    let by = manual.map(|(_, author, _)| author);
    match jobs
        .change(|a| a.advance(job.id, Stage::Lifting, by, now))
        .await
    {
        Ok(true) => {}
        Ok(false) => return "La tarea cambió mientras la revisaba. No hice la acción.".into(),
        Err(error) => return error.into(),
    }
    let order = &job.order;
    let (event, author, channel) =
        manual.unwrap_or((order.event ^ AUTOMATIC, order.author, order.channel));
    let act = Act {
        event,
        kind: Kind::Unban,
        target: Some(order.target),
        author,
        channel,
        at: now,
    };
    let case = match note(history, act).await {
        Ok(case) => case,
        Err(problem) => {
            let (stage, reason) = match problem {
                Unnoted::Disk(error) => (job.stage, error),
                Unnoted::Rule(error) => (Stage::Review(Why::Unrecorded), error),
                Unnoted::Repeated => (
                    Stage::Review(Why::Doubtful),
                    "Ese pedido ya tenía un caso en el historial.",
                ),
            };
            if let Err(error) = jobs.force(|a| a.advance(job.id, stage, by, now)).await {
                eprintln!("{error}");
            }
            return format!("No levanté el baneo. {reason}");
        }
    };
    let audit = match by {
        Some(author) => format!("Vencimiento adelantado por {author}, tarea {}", job.id),
        None => format!("Vencimiento del baneo, tarea {}", job.id),
    };
    let target = UserId::new(order.target);
    let result = limited(http.remove_ban(guild, target, Some(&audit))).await;
    let (stage, text) = match &result {
        Ok(()) => (
            Stage::Closed(End::Lifted),
            format!("Levanté el baneo de <@{target}>. Ya puede volver a entrar."),
        ),
        Err(error) if moderation::not_banned(error) => (
            Stage::Closed(End::Gone),
            "Esa persona ya no estaba baneada.".into(),
        ),
        Err(error) if moderation::refused(error) => (Stage::Review(Why::Refused), String::new()),
        Err(_) => (Stage::Review(Why::Doubtful), String::new()),
    };
    let outcome = outcome(&result);
    let text = match result {
        Err(error) if text.is_empty() => explain(error),
        _ => text,
    };
    text + &conclude(
        http,
        jobs,
        history,
        (job.id, stage, by),
        (case, outcome),
        now,
    )
    .await
}

/// Atiende lo vencido y conserva el archivo. No supone que el módulo siga activo: eso lo decide
/// quien llama.
pub async fn tick(http: &Http, guild: GuildId, jobs: &Jobs, history: &HistoryStore, now: i64) {
    if let Err(error) = jobs.maintain(history, now).await {
        eprintln!("{error}");
        // Sin poder reservar no se levanta ningún baneo.
        return;
    }
    let mut failures = 0;
    for job in jobs.read(|a| a.due(now)).await.iter().take(BATCH) {
        let stage = match compare(http, guild, job).await {
            Ok(Current::Same) => {
                lift(http, guild, jobs, history, job, None, now).await;
                continue;
            }
            Ok(Current::Gone) => Stage::Closed(End::Gone),
            Ok(Current::Other) => Stage::Review(Why::Changed),
            Err(error) if forbidden(&error) => {
                report("comprobar un baneo temporal", error);
                Stage::Review(Why::Refused)
            }
            // Solo se consultó, así que se puede volver a intentar.
            Err(error) => {
                report("comprobar un baneo temporal", error);
                failures += 1;
                if failures == MAX_FAILURES {
                    break;
                }
                continue;
            }
        };
        if let Err(error) = jobs.force(|a| a.advance(job.id, stage, None, now)).await {
            eprintln!("{error}");
        }
    }
}

fn forbidden(error: &serenity::Error) -> bool {
    matches!(error, serenity::Error::Http(HttpError::UnsuccessfulRequest(response))
        if response.status_code == StatusCode::FORBIDDEN)
}

fn refusal(error: Error) -> String {
    match error {
        Error::Clock => "La hora del equipo del bot es incorrecta. No hice la acción.".into(),
        Error::Repeated(id) => {
            format!("Ese pedido ya creó la tarea `{id}`. No repetí la acción.")
        }
        Error::Taken(id) => format!(
            "Esa persona ya tiene la tarea `{id}` abierta. Consultala con `/moderacion revisar`, o cancelala antes de crear otra."
        ),
        Error::Full => format!(
            "Ya hay {MAX_JOBS} tareas abiertas, el máximo. Cancelá alguna que no haga falta."
        ),
        Error::Time | Error::Corrupt => INVALID.into(),
    }
}

/// El registro tiene que admitir baneos en este canal.
async fn recorded(history: &HistoryStore, command: &CommandInteraction) -> bool {
    let channel = command.channel_id.get();
    let look = |h: &history::History| {
        let rules = h.rules();
        rules.enabled && !rules.ignored.contains(&Kind::Ban) && !rules.excluded.contains(&channel)
    };
    history.read(look).await
}

fn order(
    command: &CommandInteraction,
    target: UserId,
    marker: u64,
    minutes: i64,
    now: i64,
) -> Order {
    Order {
        event: command.id.get(),
        target: target.get(),
        author: command.user.id.get(),
        channel: command.channel_id.get(),
        marker,
        at: now,
        due: now.saturating_add(minutes * 60),
    }
}

/// Todo lo que necesita una orden.
struct Desk<'a> {
    http: &'a Http,
    command: &'a CommandInteraction,
    guild: GuildId,
    jobs: &'a Jobs,
    history: &'a HistoryStore,
    now: i64,
}

impl Desk<'_> {
    async fn ban(
        &self,
        target: UserId,
        minutes: i64,
        reason: &str,
        delete_days: i64,
    ) -> serenity::Result<String> {
        let &Self {
            http,
            command,
            guild,
            jobs,
            history,
            now,
        } = self;
        if !recorded(history, command).await {
            return Ok(NO_RECORD.into());
        }
        if !allowed(http, guild, command, target).await? {
            return Ok(NOT_ALLOWED.into());
        }
        let observed = jobs.read(|agenda| agenda.active(target.get())).await;
        if limited(moderation::banned(http, guild, target))
            .await?
            .is_some()
        {
            return Ok("Esa persona ya está baneada. No cambié nada. Para ponerle fecha de fin usá `/moderacion programar`.".into());
        }
        // La marca es el propio pedido, que Discord nunca repite.
        let event = command.id.get();
        let order = order(command, target, event, minutes, now);
        let reserved = jobs.change(|agenda| agenda.reserve_absent(order, observed));
        let job = match reserved.await {
            Ok(Ok(job)) => job,
            Ok(Err(error)) => return Ok(refusal(error)),
            Err(error) => return Ok(error.into()),
        };
        let by = Some(order.author);
        let act = Act {
            event,
            kind: Kind::Ban,
            target: Some(order.target),
            author: order.author,
            channel: order.channel,
            at: now,
        };
        let case = match note(history, act).await {
            Ok(Some(case)) => case,
            other => {
                let rejected = Stage::Closed(End::Rejected);
                if let Err(error) = jobs.force(|a| a.advance(job, rejected, by, now)).await {
                    eprintln!("{error}");
                }
                return Ok(match other {
                    Err(Unnoted::Disk(error) | Unnoted::Rule(error)) => {
                        format!(
                            "No hice la acción, porque no pude anotarla en el historial. {error}"
                        )
                    }
                    Err(Unnoted::Repeated) => {
                        "Ese pedido ya tiene un caso en el historial. No repetí la acción.".into()
                    }
                    // Las reglas cambiaron después de comprobarlas.
                    Ok(_) => NO_RECORD.into(),
                });
            }
        };
        let audit = format!("{} ({}): {reason}", command.user.name, command.user.id);
        let audit = moderation::mark(&audit, event);
        let result = limited(moderation::ban(http, guild, target, delete_days, &audit)).await;
        let outcome = outcome(&result);
        let stage = match outcome {
            Outcome::Done => Stage::Scheduled,
            Outcome::Failed => Stage::Closed(End::Rejected),
            _ => Stage::Unconfirmed,
        };
        let mut text = match result {
            Ok(()) => format!("Baneaste a <@{target}> hasta <t:{}:f>.", order.due),
            Err(error) => explain(error),
        };
        if stage == Stage::Unconfirmed {
            text.push_str(
                " Si el baneo se hizo, igual va a vencer. Comprobalo con `/moderacion revisar`.",
            );
        }
        let case = (Some(case), outcome);
        text += &conclude(http, jobs, history, (job, stage, by), case, now).await;
        Ok(text)
    }

    async fn schedule(&self, target: UserId, minutes: i64) -> serenity::Result<String> {
        let &Self {
            http,
            command,
            guild,
            jobs,
            now,
            ..
        } = self;
        if !recorded(self.history, command).await {
            return Ok(NO_RECORD.into());
        }
        if !allowed(http, guild, command, target).await? {
            return Ok(NOT_ALLOWED.into());
        }
        let Some(ban) = limited(moderation::banned(http, guild, target)).await? else {
            return Ok("Esa persona no está baneada. No programé nada.".into());
        };
        let Some(marker) = ban.reason.as_deref().and_then(moderation::marker) else {
            return Ok("Ese baneo no tiene la marca del bot, así que después no podría distinguirlo de otro. No programé nada. Se puede quitar con `/desbanear` y aplicar uno nuevo con `/moderacion ban-temporal`.".into());
        };
        let order = order(command, target, marker, minutes, now);
        let reserved = jobs.change(|agenda| agenda.reserve(order, Stage::Scheduled));
        Ok(match reserved.await {
            Ok(Ok(job)) => format!(
                "El baneo de <@{target}> vence el <t:{}:f>.\nTarea `{job}`. Para dejarlo sin fecha de fin usá `/moderacion cancelar`.",
                order.due
            ),
            Ok(Err(error)) => refusal(error),
            Err(error) => error.into(),
        })
    }

    /// No consulta a Discord. Tiene que servir aunque no responda.
    async fn cancel(&self, id: u32) -> String {
        let by = Some(self.command.user.id.get());
        let cancelled = Stage::Closed(End::Cancelled);
        let changed = self.jobs.change(|agenda| {
            let Some(job) = agenda.find(id).copied() else {
                return UNKNOWN.into();
            };
            if agenda.advance(id, cancelled, by, self.now) {
                format!(
                    "Cancelé la tarea `{id}`. No voy a levantar el baneo de <@{}>. Para levantarlo usá `/desbanear`.",
                    job.order.target
                )
            } else if job.stage.busy() {
                BUSY.into()
            } else {
                format!("La tarea `{id}` ya había terminado: {}.", label(job.stage))
            }
        });
        changed.await.unwrap_or_else(|error| match error {
            FAILED => {
                "No pude guardar la cancelación en el equipo del bot. La tarea sigue pendiente."
                    .into()
            }
            error => error.into(),
        })
    }

    async fn review(&self, id: u32, lifting: bool) -> serenity::Result<String> {
        let days = self.history.read(|h| h.rules().days).await;
        let found = self.jobs.read(|agenda| agenda.find(id).copied()).await;
        // Una cerrada que pasó su plazo ya no se muestra, aunque falte retirarla.
        let Some(job) = found.filter(|job| job.visible(days, self.now)) else {
            return Ok(UNKNOWN.into());
        };
        if !job.stage.open() || job.stage.busy() {
            let mut text = describe(&job);
            if lifting {
                text.push_str("\nNo hice la acción.");
            }
            return Ok(text);
        }
        let target = UserId::new(job.order.target);
        if lifting && !allowed(self.http, self.guild, self.command, target).await? {
            return Ok(NOT_ALLOWED.into());
        }
        let by = Some(self.command.user.id.get());
        let (stage, verdict) = match compare(self.http, self.guild, &job).await? {
            Current::Same if lifting => {
                let manual = (
                    self.command.id.get(),
                    self.command.user.id.get(),
                    self.command.channel_id.get(),
                );
                let Self {
                    http,
                    jobs,
                    history,
                    ..
                } = self;
                let done = lift(
                    http,
                    self.guild,
                    jobs,
                    history,
                    &job,
                    Some(manual),
                    self.now,
                );
                return Ok(done.await);
            }
            Current::Same if matches!(job.stage, Stage::Review(_)) => (
                job.stage,
                "El baneo de esta tarea sigue vigente. Para levantarlo ahora, repetí el comando con `levantar` en verdadero. Para dejarlo sin fecha de fin usá `/moderacion cancelar`.",
            ),
            Current::Same => (
                Stage::Scheduled,
                "El baneo de esta tarea sigue vigente y va a vencer en esa fecha.",
            ),
            Current::Gone => (
                Stage::Closed(End::Gone),
                "Esa persona ya no está baneada. Cerré la tarea.",
            ),
            Current::Other => (
                Stage::Review(Why::Changed),
                "El baneo actual no es el de esta tarea, así que no lo levanto. Si corresponde quitarlo usá `/desbanear`. Para cerrar la tarea usá `/moderacion cancelar`.",
            ),
        };
        let changed = self.jobs.change(|agenda| {
            // Pudo cambiar durante la consulta.
            let current = agenda.find(id).copied();
            if current.is_some_and(|current| current.stage == job.stage) && stage != job.stage {
                agenda.advance(id, stage, by, self.now);
            }
            agenda.find(id).copied()
        });
        Ok(match changed.await {
            Ok(Some(current)) if current.stage == stage => {
                format!("{}\n{verdict}", describe(&current))
            }
            Ok(Some(current)) => describe(&current),
            Ok(None) => UNKNOWN.into(),
            Err(_) => format!("{verdict}\nNo pude guardar el cambio en el equipo del bot."),
        })
    }
}

fn label(stage: Stage) -> &'static str {
    match stage {
        Stage::Applying => "aplicando el baneo",
        Stage::Scheduled => "programada",
        Stage::Unconfirmed => "⚠️ baneo sin confirmar",
        Stage::Lifting => "levantando el baneo",
        Stage::Review(Why::Changed) => "⚠️ para revisar, hay otro baneo",
        Stage::Review(Why::Refused) => "⚠️ para revisar, Discord no lo permitió",
        Stage::Review(Why::Doubtful) => "⚠️ para revisar, resultado sin confirmar",
        Stage::Review(Why::Unrecorded) => "⚠️ para revisar, el historial no admitió el caso",
        Stage::Closed(End::Lifted) => "baneo levantado",
        Stage::Closed(End::Gone) => "ya no había baneo",
        Stage::Closed(End::Cancelled) => "cancelada, el baneo no vence",
        Stage::Closed(End::Rejected) => "no se hizo el baneo",
    }
}

fn describe(job: &Job) -> String {
    let order = &job.order;
    let by = job.by.map_or("automático".into(), |id| format!("<@{id}>"));
    format!(
        "**Tarea {} · {}**\nPersona: <@{}>\nResponsable: <@{}>\nCreada: <t:{}:f>\nVencimiento: <t:{}:f>\nÚltimo cambio: <t:{}:f> · {by}",
        job.id,
        label(job.stage),
        order.target,
        order.author,
        order.at,
        order.due,
        job.changed,
    )
}

fn listed(title: &str, empty: &str, jobs: &[Job], page: usize) -> String {
    if jobs.is_empty() {
        return empty.into();
    }
    let pages = jobs.len().div_ceil(PER_PAGE);
    let shown = page.checked_sub(1);
    let Some(shown) = shown.and_then(|page| jobs.chunks(PER_PAGE).nth(page)) else {
        return format!("Esa página no existe. Hay {pages}.");
    };
    let mut text = format!("**{title}: {}**", jobs.len());
    for job in shown {
        // De una terminada importa cuándo terminó.
        let time = if job.stage.open() {
            job.order.due
        } else {
            job.changed
        };
        text.push_str(&format!(
            "\n`{}` · <@{}> · <t:{time}:f> · {}",
            job.id,
            job.order.target,
            label(job.stage)
        ));
    }
    if pages > 1 {
        text.push_str(&format!("\nPágina {page} de {pages}"));
    }
    text
}

/// Lee y valida la orden completa antes de consultar a Discord. `None` si algo no corresponde.
async fn attend(desk: &Desk<'_>) -> Option<serenity::Result<String>> {
    let (action, mut args) = Args::of(desk.command)?;
    let term = |args: &mut Args| {
        let minutes = args.number("tiempo")?;
        moderation::offered(TERMS, minutes).then_some(minutes)
    };
    let task = |args: &mut Args| u32::try_from(args.number("tarea")?).ok();
    let page = |args: &mut Args| usize::try_from(args.number("pagina").unwrap_or(1)).ok();
    Some(match action {
        "ban-temporal" => {
            let target = args.person("persona")?;
            let minutes = term(&mut args)?;
            let reason = args.text("motivo").unwrap_or_default();
            let days = args.number("borrar").unwrap_or(0);
            args.finish()?;
            if reason.chars().count() > MAX_REASON.into()
                || !moderation::offered(BAN_DELETE_DAYS, days)
            {
                return None;
            }
            let reason = match reason.trim() {
                "" => "sin motivo",
                text => text,
            };
            desk.ban(target, minutes, reason, days).await
        }
        "programar" => {
            let target = args.person("persona")?;
            let minutes = term(&mut args)?;
            args.finish()?;
            desk.schedule(target, minutes).await
        }
        "cancelar" => {
            let id = task(&mut args)?;
            args.finish()?;
            Ok(desk.cancel(id).await)
        }
        "pendientes" => {
            let page = page(&mut args)?;
            args.finish()?;
            let open = desk.jobs.read(Agenda::pending).await;
            Ok(listed(
                "Vencimientos pendientes",
                "No hay vencimientos pendientes.",
                &open,
                page,
            ))
        }
        "revisar" => {
            let id = task(&mut args)?;
            let lifting = args.flag("levantar") == Some(true);
            args.finish()?;
            desk.review(id, lifting).await
        }
        "historial" => {
            let person = args.person("persona").map(UserId::get);
            let page = page(&mut args)?;
            args.finish()?;
            let days = desk.history.read(|h| h.rules().days).await;
            let closed = desk.jobs.read(|a| a.closed(person, days, desk.now)).await;
            Ok(listed(
                "Vencimientos terminados",
                "No hay vencimientos terminados con esas condiciones.",
                &closed,
                page,
            ))
        }
        _ => return None,
    })
}

/// Atiende `/moderacion`. La aplicación ya comprobó el permiso para banear.
pub async fn run(
    http: &Http,
    command: &CommandInteraction,
    guild: GuildId,
    jobs: &Jobs,
    history: &HistoryStore,
    now: i64,
) -> serenity::Result<String> {
    let desk = Desk {
        http,
        command,
        guild,
        jobs,
        history,
        now,
    };
    attend(&desk).await.unwrap_or_else(|| Ok(INVALID.into()))
}
