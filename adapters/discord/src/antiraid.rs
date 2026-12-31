// SPDX-License-Identifier: AGPL-3.0-only
//! `/antiraid`: observa los ingresos y avisa. Nunca sanciona ni restringe por su cuenta. Contener
//! es una orden de una persona, con vista previa y vuelta atrás.
use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

use bot_application::{
    containment::Stage,
    integrity::{Difference, What},
    raid::{Detector, Grade, Rules, Signal},
};
use serde_json::json;
use serenity::all::{
    ChannelId, ChannelType, CommandOptionType, CreateCommandOption, GuildChannel, GuildId, Http,
    Member, PartialGuild, Permissions, Timestamp, UserId,
};

use crate::{
    args::{Args, INVALID},
    channels::{
        self, Desk, INCOMPLETE, MAX_FAILURES, Measure, Scene, TERMS, WRITING, alert, anyone, lift,
        limited,
    },
    containment_store::{ContainmentStore, Invites},
    diagnostic_checks::{Place, permissions, read_channel},
    instance_report::millis,
    moderation::{offered, refused, with_choices},
    report,
};

#[cfg(test)]
mod tests;

/// Tiempo para confirmar una vista previa.
const PREVIEW: Duration = Duration::from_secs(2 * 60);
const MAX_CHANNELS: usize = 25;
const CHOICES: [&str; 5] = ["canal-1", "canal-2", "canal-3", "canal-4", "canal-5"];
const DEFAULT_TERM: i64 = 60;
/// Modo lento de una contención, en segundos.
const PACE: u16 = 30;
/// Discord admite 24 horas. El margen cubre un reloj local adelantado.
const MAX_PAUSE: i64 = 24 * 60 * 60 - 60;
const SLOW: &str = "lento";
const LOCK: &str = "cerrar";

const NO_PREVIEW: &str = "No hay una vista previa tuya para confirmar, o ya pasaron 2 minutos. Usá `/antiraid contener` sin `confirmar` para verla de nuevo.";
const NEEDS_MANAGER: &str =
    "Para contener una oleada necesitás **Gestionar servidor**. No hice cambios.";
const NEEDS_INVITES: &str =
    "Para pausar las invitaciones, vos y el bot necesitan **Gestionar servidor**.";

/// Lo que la persona vio antes de confirmar.
struct Plan {
    event: u64,
    channels: Vec<ChannelId>,
    minutes: i64,
    pace: Option<u16>,
    invites: bool,
    seen: Instant,
}

/// Estado temporal. Se conserva al reconectar y nunca se escribe en el disco.
#[derive(Default)]
pub struct Watch {
    detector: Mutex<Detector>,
    plans: Mutex<HashMap<UserId, Plan>>,
    // Una sola operación por servidor. Evita que dos órdenes vean la misma pausa
    // y que un levantamiento se cruce con una contención a medio aplicar.
    operation: tokio::sync::Mutex<()>,
}

impl Watch {
    /// Cuenta un ingreso y avisa si forma parte de una oleada. No guarda quién entró.
    pub async fn joined(&self, http: &Http, store: &ContainmentStore, member: &Member, now: i64) {
        let (rules, channel) = store.read(|book| (book.rules, book.raid_alerts)).await;
        let joined = member.joined_at.map(millis);
        let created = Some(millis(member.user.id.created_at()));
        let signal = self
            .detector
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .observe(joined, created, rules);
        let Some(signal) = signal else {
            return;
        };
        let wave = Difference {
            id: 0,
            name: String::new(),
            what: What::Wave {
                joins: signal.joins,
                young: signal.young,
            },
        };
        if let Err(error) = store.change(|book| book.record.note([wave], now)).await {
            eprintln!("{error}");
        }
        alert(http, member.guild_id, channel, &warning(signal, rules)).await;
    }

    fn keep(&self, user: UserId, plan: Plan) -> bool {
        let mut plans = self.plans.lock().unwrap_or_else(PoisonError::into_inner);
        plans.retain(|_, plan| plan.seen.elapsed() < PREVIEW);
        let std::collections::hash_map::Entry::Vacant(slot) = plans.entry(user) else {
            return false;
        };
        slot.insert(plan);
        true
    }

    /// Un pedido repetido o atrasado no puede confirmar una vista previa posterior.
    fn take(&self, user: UserId, event: u64) -> Option<Plan> {
        let mut plans = self.plans.lock().unwrap_or_else(PoisonError::into_inner);
        if plans.get(&user)?.event >= event {
            return None;
        }
        plans
            .remove(&user)
            .filter(|plan| plan.seen.elapsed() < PREVIEW)
    }
}

fn warning(signal: Signal, rules: Rules) -> String {
    let title = match signal.grade {
        Grade::Possible => "**Posible oleada de ingresos**",
        Grade::Probable => "**⚠️ Oleada con muchas cuentas nuevas**",
        Grade::Repeated => "**⚠️ Otra oleada en menos de una hora**",
    };
    format!(
        "{title}\nEntraron {} cuentas en {} segundos. {} se crearon hace menos de 7 días.\nTambién pasa con un evento o una publicación. No restringí nada ni sancioné a nadie.\nPara cerrar canales por un tiempo usá `/antiraid contener`.",
        signal.joins, rules.seconds, signal.young
    )
}

/// Canal que sirve para avisos privados del equipo. El error es para la persona.
pub async fn staff_channel(desk: &Desk<'_>, id: ChannelId) -> serenity::Result<Result<(), String>> {
    let Some(scene) = desk.scene().await? else {
        return Ok(Err(INCOMPLETE.into()));
    };
    let place = limited(read_channel(desk.http, desk.guild, id)).await?;
    let Place::Read(channel) = place else {
        return Ok(Err(
            "No puedo leer ese canal. Revisá que me deje **Ver canal**.".into(),
        ));
    };
    let writes = Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES;
    Ok(if anyone(&scene.guild, &channel).view_channel() {
        Err("Ese canal lo puede ver cualquiera. Elegí uno que solo vea el equipo.".into())
    } else if !permissions(&scene.guild, Some(&channel), &scene.actor).view_channel() {
        Err("No podés ver ese canal. Elegí otro.".into())
    } else if !permissions(&scene.guild, Some(&channel), &scene.bot).contains(writes) {
        Err("En ese canal me hacen falta **Ver canal** y **Enviar mensajes**.".into())
    } else {
        Ok(())
    })
}

/// Hasta cuándo están pausadas las invitaciones según Discord.
fn paused(guild: &PartialGuild, now: i64) -> Option<i64> {
    let data = guild.incidents_data?;
    let until = data.invites_disabled_until?.unix_timestamp();
    (until > now).then_some(until)
}

/// Cambia solo las invitaciones. Enviar los dos campos anularía la pausa de mensajes directos.
async fn set_invites(http: &Http, guild: GuildId, until: Option<i64>) -> serenity::Result<()> {
    let until = match until {
        Some(until) => Some(
            Timestamp::from_unix_timestamp(until)
                .map_err(|_| serenity::Error::Other("Fecha inválida."))?,
        ),
        None => None,
    };
    let body = json!({ "invites_disabled_until": until });
    limited(http.edit_guild_incident_actions(guild, &body))
        .await
        .map(drop)
}

fn manages(scene: &Scene) -> bool {
    [&scene.actor, &scene.bot]
        .iter()
        .all(|member| permissions(&scene.guild, None, member).manage_guild())
}

/// Lo pedido en una contención, ya validado.
struct Wanted {
    channels: Vec<ChannelId>,
    minutes: i64,
    pace: Option<u16>,
    invites: bool,
}

struct Raid<'a> {
    desk: &'a Desk<'a>,
    watch: &'a Watch,
}

impl Raid<'_> {
    async fn configure(&self, edit: impl FnOnce(&mut Rules), text: String) -> String {
        let changed = self.desk.store.change(|book| edit(&mut book.rules));
        match changed.await {
            Ok(()) => text,
            Err(error) => error.into(),
        }
    }

    async fn alerts(&self, channel: Option<ChannelId>) -> serenity::Result<String> {
        if let Some(id) = channel
            && let Err(text) = staff_channel(self.desk, id).await?
        {
            return Ok(text);
        }
        let changed = self
            .desk
            .store
            .change(|book| book.raid_alerts = channel.map(ChannelId::get));
        Ok(match (changed.await, channel) {
            (Err(error), _) => error.into(),
            (Ok(()), Some(id)) => format!(
                "Voy a avisar en <#{id}> las oleadas de ingresos y el fin de cada restricción de canales. No nombro a nadie."
            ),
            (Ok(()), None) => {
                "Dejé de avisar en un canal. `/antiraid estado` sigue mostrando los ingresos."
                    .into()
            }
        })
    }

    async fn state(&self, sees_joins: bool) -> serenity::Result<String> {
        let read = self.desk.store.read(|book| {
            let open = book.ledger.open();
            (book.rules, book.raid_alerts, open, book.invites)
        });
        let (rules, channel, open, invites) = read.await;
        let now = self.desk.now;
        let counts = self
            .watch
            .detector
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .counts(now.saturating_mul(1000), rules);
        let mut text = format!(
            "**Observación de ingresos: {}**\nAviso: {} ingresos en {} segundos\nCanal: {}\nEn esa ventana: {}, {} con cuentas nuevas\nÚltima hora: {} · 24 horas anteriores: {}",
            if rules.enabled { "activa" } else { "apagada" },
            rules.joins,
            rules.seconds,
            channel.map_or("ninguno".into(), |id| format!("<#{id}>")),
            counts.joins,
            counts.young,
            counts.hour,
            counts.day,
        );
        text.push_str("\nCuento desde que inició el bot.");
        if counts.undated > 0 {
            text.push_str(&format!(" {} ingresos llegaron sin hora.", counts.undated));
        }
        if !sees_joins {
            text.push_str("\n⚠️ No recibo los ingresos. Hay que activar **Server Members Intent** en el portal de Discord.");
        }
        let waiting = open
            .iter()
            .filter(|entry| matches!(entry.stage, Stage::Review(_) | Stage::Unconfirmed));
        text.push_str(&format!(
            "\n**Canales restringidos: {}**\nCon esta contención: {}\nPara revisar: {}",
            open.len(),
            open.iter().filter(|entry| entry.order.grouped).count(),
            waiting.count()
        ));
        if !open.is_empty() {
            text.push_str("\nEl detalle está en `/canal revisar`.");
        }
        let guild = limited(self.desk.http.get_guild(self.desk.guild)).await;
        text.push_str(&match guild.map(|guild| paused(&guild, now)) {
            Ok(Some(until)) => {
                let own = invites.is_some_and(|own| own.until == until);
                let who = if own { "" } else { " No las pausó el bot." };
                format!("\nInvitaciones: en pausa hasta <t:{until}:f>.{who}")
            }
            Ok(None) => "\nInvitaciones: habilitadas".into(),
            Err(error) => {
                report("consultar las invitaciones", error);
                "\nInvitaciones: sin datos".into()
            }
        });
        Ok(text)
    }

    /// Muestra qué se haría. No cambia nada.
    async fn preview(&self, wanted: Wanted) -> serenity::Result<String> {
        let desk = self.desk;
        // Un intento nuevo, aunque falle, deja sin efecto la vista anterior.
        self.watch.take(desk.command.user.id, desk.command.id.get());
        let Some(scene) = desk.scene().await? else {
            return Ok(INCOMPLETE.into());
        };
        if !permissions(&scene.guild, None, &scene.actor).manage_guild() {
            return Ok(NEEDS_MANAGER.into());
        }
        let mut channels = limited(desk.http.get_channels(desk.guild)).await?;
        channels.sort_by_key(|channel| (channel.position, channel.id));
        let measure = Measure {
            pace: wanted.pace,
            due: None,
            grouped: true,
        };
        let kind = measure.kind();
        let read = desk.store.read(|book| {
            let taken = book.ledger.open().into_iter();
            let taken = taken.filter(|entry| entry.kind() == kind);
            let taken: Vec<_> = taken.map(|entry| entry.order.channel).collect();
            (taken, [book.raid_alerts, book.integrity_alerts])
        });
        let (taken, private) = read.await;
        let chosen = !wanted.channels.is_empty();
        let ready = |channel: &GuildChannel| {
            channels::supports(kind, channel.kind)
                && !taken.contains(&channel.id.get())
                && !measure.already(channels::value(channel, kind))
        };
        let public = Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES;
        let (mut included, mut skipped) = (Vec::new(), 0);
        for channel in &channels {
            if (chosen && !wanted.channels.contains(&channel.id))
                || private.contains(&Some(channel.id.get()))
                || !anyone(&scene.guild, channel).contains(public)
            {
                continue;
            }
            if ready(channel) && scene.may(channel, kind) && scene.lacks(channel, kind).is_none() {
                included.push(channel);
            } else if chosen || channels::supports(kind, channel.kind) {
                skipped += 1;
            }
        }
        if chosen {
            // Incluye lo elegido que es privado, recibe avisos o el bot no puede ver.
            let mut asked = wanted.channels.clone();
            asked.sort_unstable();
            asked.dedup();
            skipped = asked.len() - included.len();
        }
        let extra = included.len().saturating_sub(MAX_CHANNELS);
        included.truncate(MAX_CHANNELS);
        if wanted.invites && !manages(&scene) {
            return Ok(NEEDS_INVITES.into());
        }
        if included.is_empty() && !wanted.invites {
            return Ok("No hay canales para contener. Solo incluyo canales públicos donde cualquiera puede escribir, fuera de los de avisos. Revisá las restricciones y los permisos de ambos para gestionar canales y permisos.".into());
        }
        let text = previewed(&included, skipped, extra, &wanted);
        let kept = self.watch.keep(
            desk.command.user.id,
            Plan {
                event: desk.command.id.get(),
                channels: included.iter().map(|channel| channel.id).collect(),
                minutes: wanted.minutes,
                pace: wanted.pace,
                invites: wanted.invites,
                seen: Instant::now(),
            },
        );
        if !kept {
            return Ok(
                "Ese pedido es anterior o repetido. Conservé la vista previa vigente.".into(),
            );
        }
        Ok(text)
    }

    async fn contain(&self) -> serenity::Result<String> {
        let desk = self.desk;
        let Some(plan) = self.watch.take(desk.command.user.id, desk.command.id.get()) else {
            return Ok(NO_PREVIEW.into());
        };
        let Some(scene) = desk.scene().await? else {
            return Ok(INCOMPLETE.into());
        };
        if !permissions(&scene.guild, None, &scene.actor).manage_guild() {
            return Ok(NEEDS_MANAGER.into());
        }
        let due = desk.now.saturating_add(plan.minutes * 60);
        let measure = Measure {
            pace: plan.pace,
            due: Some(due),
            grouped: true,
        };
        // Usar la lectura reciente de la pausa antes de recorrer hasta 25 canales.
        let invites = if plan.invites {
            Some(self.pause_invites(&scene, due).await)
        } else {
            None
        };
        let (mut done, mut failed) = (0, Vec::new());
        let (mut lost, mut pending) = (0, plan.channels.len());
        for id in &plan.channels {
            let outcome = desk.apply(&scene, *id, measure).await;
            pending -= 1;
            if outcome.done {
                done += 1;
            } else {
                failed.push(format!("<#{id}>: {}", outcome.text));
            }
            lost += usize::from(outcome.lost);
            if lost == MAX_FAILURES {
                break;
            }
        }
        let total = plan.channels.len();
        let mut text = format!("**Contención: {done} de {total} canales**");
        if done > 0 {
            text.push_str(&format!("\nTermina sola el <t:{due}:f>."));
        }
        if !failed.is_empty() {
            text.push_str(&format!("\nSin aplicar:\n{}", listed(&failed)));
        }
        if pending > 0 {
            text.push_str(&format!(
                "\nDiscord no está respondiendo, así que no seguí con {pending} canales."
            ));
        }
        if let Some(invites) = invites {
            text.push('\n');
            text.push_str(&invites);
        }
        text.push_str("\nPara deshacer todo usá `/antiraid levantar`.");
        Ok(text)
    }

    async fn pause_invites(&self, scene: &Scene, until: i64) -> String {
        let desk = self.desk;
        if !manages(scene) {
            return NEEDS_INVITES.into();
        }
        if let Some(until) = paused(&scene.guild, desk.now) {
            return format!(
                "Las invitaciones ya estaban en pausa hasta <t:{until}:f>. No cambié eso."
            );
        }
        let until = until.min(desk.now.saturating_add(MAX_PAUSE));
        let own = Invites {
            until,
            by: desk.command.user.id.get(),
        };
        // Se anota antes, para poder reconocerla después.
        if let Err(error) = desk.store.change(|book| book.invites = Some(own)).await {
            return format!("No pausé las invitaciones. {error}");
        }
        match set_invites(desk.http, desk.guild, Some(until)).await {
            Ok(()) => format!("Invitaciones en pausa hasta <t:{until}:f>."),
            Err(error) if refused(&error) => {
                report("pausar las invitaciones", error);
                let undone = desk.store.force(|book| book.invites.take().is_some());
                if let Err(error) = undone.await {
                    eprintln!("{error}");
                }
                "Discord no me dejó pausar las invitaciones.".into()
            }
            Err(error) => {
                report("pausar las invitaciones", error);
                "Discord no confirmó la pausa de invitaciones. Comprobala con `/antiraid estado`."
                    .into()
            }
        }
    }

    /// Solo termina una pausa puesta por el bot.
    async fn resume_invites(&self, scene: &Scene) -> Option<String> {
        let desk = self.desk;
        let own = desk.store.read(|book| book.invites).await?;
        let text = match paused(&scene.guild, desk.now) {
            Some(until) if until == own.until => {
                if !manages(scene) {
                    return Some(NEEDS_INVITES.into());
                }
                match set_invites(desk.http, desk.guild, None).await {
                    Ok(()) => "Volví a habilitar las invitaciones.",
                    Err(error) => {
                        report("habilitar las invitaciones", error);
                        return Some("No pude confirmar que las invitaciones estén habilitadas. Repetí el comando o revisalo en los ajustes del servidor.".into());
                    }
                }
            }
            Some(_) => "Alguien cambió la pausa de invitaciones después, así que no la toqué.",
            None => "Las invitaciones ya estaban habilitadas.",
        };
        let forgotten = desk.store.force(|book| book.invites.take().is_some());
        if let Err(error) = forgotten.await {
            eprintln!("{error}");
        }
        Some(text.into())
    }

    async fn lift(&self) -> serenity::Result<String> {
        let desk = self.desk;
        let read = desk.store.read(|book| (book.ledger.open(), book.invites));
        let (open, invites) = read.await;
        let open: Vec<_> = open.iter().filter(|entry| entry.order.grouped).collect();
        if open.is_empty() && invites.is_none() {
            return Ok("No hay ninguna contención para levantar. Los canales restringidos de a uno están en `/canal revisar`.".into());
        }
        let Some(scene) = desk.scene().await? else {
            return Ok(INCOMPLETE.into());
        };
        let invites = self.resume_invites(&scene).await;
        let (mut done, mut failed, mut lost) = (0, Vec::new(), 0);
        for entry in &open {
            let lifted = lift(
                desk.http,
                desk.guild,
                desk.store,
                entry,
                Some(&scene),
                desk.now,
            );
            let (_, outcome) = lifted.await;
            if outcome.done {
                done += 1;
            } else {
                failed.push(format!(
                    "<#{}> · tarea `{}`: {}",
                    entry.order.channel, entry.id, outcome.text
                ));
            }
            lost += usize::from(outcome.lost);
            if lost == MAX_FAILURES {
                break;
            }
        }
        let mut text = format!("**Canales restaurados: {done} de {}**", open.len());
        if !failed.is_empty() {
            text.push_str(&format!("\nSin restaurar:\n{}", listed(&failed)));
        }
        let rest = open.len() - done - failed.len();
        if rest > 0 {
            text.push_str(&format!(
                "\nDiscord no está respondiendo, así que no seguí con {rest} canales. Se van a restaurar en su fecha."
            ));
        }
        if let Some(invites) = invites {
            text.push('\n');
            text.push_str(&invites);
        }
        Ok(text)
    }
}

/// Deja espacio para el resumen, la pausa, los pendientes y la vía de recuperación.
fn listed(lines: &[String]) -> String {
    let mut text = String::new();
    for (index, line) in lines.iter().enumerate() {
        if text.encode_utf16().count() + line.encode_utf16().count() > 450 {
            text.push_str(&format!(
                "…y {} más. Revisá `/canal revisar`.",
                lines.len() - index
            ));
            break;
        }
        text.push_str(line);
        text.push('\n');
    }
    text.trim_end().into()
}

fn previewed(included: &[&GuildChannel], skipped: usize, extra: usize, wanted: &Wanted) -> String {
    let what = match wanted.pace {
        Some(seconds) => format!("Modo lento de {}", channels::pace(seconds)),
        None => "Cierre de la escritura".into(),
    };
    let (term, _) = TERMS
        .iter()
        .find(|(_, minutes)| i64::from(*minutes) == wanted.minutes)
        .unwrap_or(&TERMS[0]);
    let mut text = format!(
        "**Vista previa**\n{what} durante {term} en {} canales.",
        included.len()
    );
    if wanted.invites {
        text.push_str(" Pauso invitaciones.");
    }
    let names: Vec<_> = included.iter().map(|c| format!("<#{}>", c.id)).collect();
    text.push_str(&format!("\n{}", names.join(" ")));
    if extra > 0 || skipped > 0 {
        text.push_str(&format!(
            "\nFuera del límite de {MAX_CHANNELS}: {extra}. Privados, sin permisos o ya restringidos: {skipped}."
        ));
    }
    if wanted.pace.is_some() {
        text.push_str("\nQuien gestiona mensajes o canales no espera.");
    } else {
        text.push_str("\nAdministradores exentos.");
        let mut writers: Vec<_> = included
            .iter()
            .flat_map(|channel| excepted(channel))
            .collect();
        writers.sort_unstable();
        writers.dedup();
        if !writers.is_empty() {
            text.push_str(&format!(" Roles con permiso propio: {}.", writers.len()));
            for id in writers.iter().take(10) {
                let role = format!(" <@&{id}>");
                if text.len() + role.len() + CONFIRM.len() > 910 {
                    break;
                }
                text.push_str(&role);
            }
        }
    }
    const CONFIRM: &str =
        "\nAntes de 2 min: `/antiraid contener confirmar:True`. Deshacer: `/antiraid levantar`.";
    text.push_str(CONFIRM);
    text
}

/// Roles que conservan la escritura por una regla propia del canal.
fn excepted(channel: &GuildChannel) -> impl Iterator<Item = u64> + '_ {
    use serenity::all::PermissionOverwriteType::Role;
    channel.permission_overwrites.iter().filter_map(|rule| {
        let Role(id) = rule.kind else {
            return None;
        };
        let everyone = id.get() == channel.guild_id.get();
        (!everyone && rule.allow.intersects(WRITING)).then_some(id.get())
    })
}

pub fn options() -> Vec<CreateCommandOption> {
    use CommandOptionType::{Boolean, Channel, Integer, String, SubCommand};
    let sub = |name: &str, text: &str| CreateCommandOption::new(SubCommand, name, text);
    let number = |name: &str, text: &str, min, max| {
        CreateCommandOption::new(Integer, name, text)
            .min_int_value(min)
            .max_int_value(max)
            .required(true)
    };
    let kinds = |name: &str, text: &str, kinds: &[ChannelType]| {
        CreateCommandOption::new(Channel, name, text).channel_types(kinds.to_vec())
    };
    let contain = CHOICES.iter().fold(
        sub(
            "contener",
            "Restringí varios canales por un tiempo. Primero muestra qué haría.",
        )
        .add_sub_option(
            CreateCommandOption::new(String, "medida", "Si no elegís, cierra la escritura.")
                .add_string_choice("Cerrar la escritura", LOCK)
                .add_string_choice("Modo lento de 30 segundos", SLOW),
        )
        .add_sub_option(with_choices(
            CreateCommandOption::new(Integer, "tiempo", "Si no elegís, 1 hora."),
            TERMS,
        ))
        .add_sub_option(CreateCommandOption::new(
            Boolean,
            "invitaciones",
            "Verdadero para pausar también las invitaciones.",
        ))
        .add_sub_option(CreateCommandOption::new(
            Boolean,
            "confirmar",
            "Verdadero, sin otras opciones, para aplicar la última vista previa.",
        )),
        |option, name| {
            option.add_sub_option(kinds(
                name,
                "Canal. Sin ninguno, los que puede escribir cualquiera.",
                &[
                    ChannelType::Text,
                    ChannelType::News,
                    ChannelType::Forum,
                    ChannelType::Voice,
                ],
            ))
        },
    );
    vec![
        sub(
            "observar",
            "Activá o apagá el aviso de oleadas de ingresos.",
        )
        .add_sub_option(
            CreateCommandOption::new(Boolean, "activo", "Verdadero para activarlo.").required(true),
        ),
        sub(
            "umbrales",
            "Elegí cuántos ingresos juntos disparan el aviso.",
        )
        .add_sub_option(number("ingresos", "Cantidad de ingresos.", 3, 500))
        .add_sub_option(number("segundos", "En cuántos segundos.", 10, 600)),
        sub(
            "alertas",
            "Elegí un canal privado del equipo para los avisos.",
        )
        .add_sub_option(kinds(
            "canal",
            "Canal del equipo. Si no elegís, deja de avisar.",
            &[ChannelType::Text],
        )),
        sub(
            "estado",
            "Consultá los ingresos, los canales restringidos y las invitaciones.",
        ),
        contain,
        sub(
            "levantar",
            "Deshacé la contención y habilitá las invitaciones.",
        ),
    ]
}

/// Lee y valida la orden completa antes de consultar a Discord. `None` si algo no corresponde.
async fn attend(raid: &Raid<'_>, sees_joins: bool) -> Option<serenity::Result<String>> {
    let (action, mut args) = Args::of(raid.desk.command)?;
    let _operation = if matches!(action, "contener" | "levantar") {
        let Ok(guard) = raid.watch.operation.try_lock() else {
            return Some(Ok(
                "Hay otra operación de contención en curso. Volvé a intentarlo cuando termine."
                    .into(),
            ));
        };
        Some(guard)
    } else {
        None
    };
    Some(match action {
        "observar" => {
            let enabled = args.flag("activo")?;
            args.finish()?;
            let mut text = if enabled {
                "**Observación activa**\nAviso cuando entran muchas cuentas juntas. No sanciono ni restrinjo nada.\nPara recibir los avisos elegí un canal con `/antiraid alertas`.".to_owned()
            } else {
                "Observación apagada. Las restricciones de canales siguen con su fecha de fin."
                    .into()
            };
            if enabled && !sees_joins {
                text.push_str("\n⚠️ Todavía no recibo los ingresos. Activá **Server Members Intent** en el portal de Discord y reiniciá el bot.");
            }
            Ok(raid.configure(|rules| rules.enabled = enabled, text).await)
        }
        "umbrales" => {
            let joins = u16::try_from(args.number("ingresos")?).ok()?;
            let seconds = u16::try_from(args.number("segundos")?).ok()?;
            args.finish()?;
            let new = Rules {
                enabled: false,
                joins,
                seconds,
            };
            if !new.valid() {
                return None;
            }
            let edit = |rules: &mut Rules| {
                *rules = Rules {
                    enabled: rules.enabled,
                    ..new
                };
            };
            let text = format!("Voy a avisar con {joins} ingresos en {seconds} segundos.");
            Ok(raid.configure(edit, text).await)
        }
        "alertas" => {
            let channel = args.channel("canal");
            args.finish()?;
            raid.alerts(channel).await
        }
        "estado" => {
            args.finish()?;
            raid.state(sees_joins).await
        }
        "contener" => {
            let confirm = args.flag("confirmar");
            let channels: Vec<_> = CHOICES
                .iter()
                .filter_map(|name| args.channel(name))
                .collect();
            let term = args.number("tiempo");
            let measure = args.text("medida");
            let invites = args.flag("invitaciones");
            args.finish()?;
            if confirm == Some(true) {
                // Otras opciones podrían contradecir la vista previa.
                if !channels.is_empty() || term.is_some() || measure.is_some() || invites.is_some()
                {
                    return Some(Ok("Para confirmar usá solo la opción `confirmar`. Se aplica la última vista previa.".into()));
                }
                return Some(raid.contain().await);
            }
            let minutes = term.unwrap_or(DEFAULT_TERM);
            let pace = match measure {
                None | Some(LOCK) => None,
                Some(SLOW) => Some(PACE),
                Some(_) => return None,
            };
            if !offered(TERMS, minutes) {
                return None;
            }
            raid.preview(Wanted {
                channels,
                minutes,
                pace,
                invites: invites.unwrap_or(false),
            })
            .await
        }
        "levantar" => {
            args.finish()?;
            raid.lift().await
        }
        _ => return None,
    })
}

pub async fn run(desk: &Desk<'_>, watch: &Watch, sees_joins: bool) -> serenity::Result<String> {
    attend(&Raid { desk, watch }, sees_joins)
        .await
        .unwrap_or_else(|| Ok(INVALID.into()))
}
