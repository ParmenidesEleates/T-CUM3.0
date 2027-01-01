// SPDX-License-Identifier: AGPL-3.0-only
//! `/verificacion`: aceptar las reglas de la comunidad para recibir un rol. Es independiente de
//! la espera de reglas propia de Discord. Nunca expulsa ni pide datos.
use bot_application::{
    VerificationAction,
    admission::{Facts as Known, Mode, Refusal, Route},
    review::{self, MAX_WAITING, Topic},
};
use serenity::all::{
    ButtonStyle, CommandInteraction, CommandOptionType, ComponentInteraction, CreateActionRow,
    CreateButton, CreateCommandOption, GuildId, Http, RoleId, UserId,
};

use crate::{
    args::{Args, INVALID},
    channels::{INCOMPLETE, Scene},
    containment_store::ContainmentStore,
    diagnostic_checks::permissions,
    entry_store::{EntryStore, MAX_RULES},
    member_roles::{BUSY, Facts, Place, SCREENING, Sent, Source, accept_id, member},
    role_admin::{offerable, publish, publishable, unpublish},
};

#[cfg(test)]
mod tests;

const OFF: &str = "La verificación está apagada en este servidor. No hice ningún cambio.";
const OLD_PANEL: &str =
    "Las reglas cambiaron después de ese panel. Buscá el panel actual y leelas antes de aceptar.";
const UNKNOWN: &str = "No existe ese pedido o ya se resolvió. Consultá `/verificacion revisar`.";
const NOT_STAFF: &str =
    "No hice la acción. Ya no tenés el permiso **Aislar temporalmente a miembros**.";
const NOT_ADMIN: &str =
    "No hice la acción. Hacen falta **Gestionar servidor** y **Gestionar roles**.";
const SHOWN: usize = 10;

/// Hay canales cerrados por una oleada o una pausa de invitaciones pedida por el bot. Si no se
/// puede saber, también.
pub async fn contained(store: Option<&ContainmentStore>, now: i64) -> bool {
    let Some(store) = store else {
        return true;
    };
    store
        .read(|book| {
            let open = book.ledger.open();
            open.iter().any(|entry| entry.order.grouped)
                || book.invites.is_some_and(|pause| pause.until > now)
        })
        .await
}

fn deny(refusal: Refusal) -> String {
    match refusal {
        Refusal::Off => OFF.into(),
        Refusal::Screening => SCREENING.into(),
        Refusal::Admitted => "Ya estás dentro. No hace falta que hagas nada más.".into(),
        Refusal::Waiting(id) => format!(
            "Tu pedido `{id}` ya espera al equipo. No hace falta que lo repitas. Consultalo con `/verificacion estado`."
        ),
        Refusal::Cooling(until) => format!(
            "El equipo no aprobó tu pedido anterior. Podés volver a intentarlo <t:{until}:R>."
        ),
    }
}

const FROM_RULES: Source = Source {
    panel: None,
    audit: "Verificación",
};

/// Atiende el botón del panel o `/verificacion aceptar`. `version` falta en el comando.
pub async fn accept(
    place: &Place<'_>,
    containment: Option<&ContainmentStore>,
    person: UserId,
    button: Option<(&ComponentInteraction, u32)>,
) -> serenity::Result<String> {
    let store = place.store;
    // Antes de consultar a Discord, para no gastar pedidos con la función apagada.
    if !store.read(|book| book.rules.enabled).await {
        return Ok(OFF.into());
    }
    let Some(mut turn) = store.turn(person) else {
        return Ok(BUSY.into());
    };
    let facts = match place.facts(person).await? {
        Ok(facts) => facts,
        Err(missing) => return Ok(missing.text().into()),
    };
    place.forget_previous(&facts.person).await;
    let screening = match button {
        Some((button, _)) => place.screening(button, &facts),
        None => facts.person.pending,
    };
    // Se consulta al final. Una contención pudo empezar durante las esperas anteriores.
    let contained = contained(containment, place.now).await;
    let id = person.get();
    let decided = store.change(|book| {
        if button.is_some_and(|(_, version)| version != book.rules.version) {
            return Err(OLD_PANEL.to_owned());
        }
        let Some(role) = book.rules.role else {
            return Err(OFF.to_owned());
        };
        let known = Known {
            enabled: book.rules.enabled,
            mode: book.rules.mode,
            screening,
            admitted: facts.person.roles.contains(&RoleId::new(role)),
            contained,
        };
        match book.admissions.decide(id, known, place.now) {
            Ok(Route::Deliver) => {
                book.admissions.deliver(id, place.now);
                Ok((role, None))
            }
            Ok(Route::Review) => match book.admissions.ask(id, place.now) {
                Ok(case) => Ok((role, Some(case))),
                Err(review::Error::Full) => Err(format!(
                    "Hay {MAX_WAITING} pedidos en espera, el máximo. Probá más tarde."
                )),
                Err(review::Error::Taken(case)) => Err(deny(Refusal::Waiting(case))),
                Err(review::Error::Clock | review::Error::Corrupt) => {
                    Err("La hora del equipo del bot es incorrecta. No hice la acción.".into())
                }
            },
            Err(refusal) => Err(deny(refusal)),
        }
    });
    let role = match decided.await {
        Ok(Ok((role, None))) => RoleId::new(role),
        Ok(Ok((_, Some(case)))) => {
            return Ok(format!(
                "Aceptaste las reglas. El equipo tiene que revisar tu pedido `{case}`. Consultalo con `/verificacion estado`. Vence a los 14 días."
            ));
        }
        Ok(Err(text)) => return Ok(text),
        Err(error) => return Ok(error.into()),
    };
    let delivery = place.acquire(&mut turn, &facts, role, FROM_RULES).await;
    let saved = close(place, id, delivery.sent).await;
    Ok(match delivery.sent {
        Sent::Done => format!(
            "Aceptaste las reglas. Te di el rol <@&{role}>.{}{saved}",
            delivery.text
        ),
        Sent::Refused => format!(
            "No pude darte el acceso. {} Avisale a la administración.{saved}",
            delivery.text
        ),
        Sent::Lost => format!("{}{saved}", delivery.text),
    })
}

/// Anota cómo terminó una entrega reservada. Sin respuesta queda sin confirmar.
async fn close(place: &Place<'_>, person: u64, sent: Sent) -> &'static str {
    place
        .settle(|book| match sent {
            Sent::Done => book.admissions.admitted(person),
            Sent::Refused => book.admissions.undelivered(person),
            Sent::Lost => false,
        })
        .await
}

/// Todo lo que necesita una orden.
pub struct Desk<'a> {
    pub http: &'a Http,
    pub command: &'a CommandInteraction,
    pub guild: GuildId,
    pub store: &'a EntryStore,
    /// Falta si no se pudo abrir. Entonces hay que revisar cada pedido.
    pub containment: Option<&'a ContainmentStore>,
    pub now: i64,
}

impl<'a> Desk<'a> {
    fn place(&self) -> Place<'a> {
        Place {
            http: self.http,
            guild: self.guild,
            store: self.store,
            own: UserId::new(self.command.application_id.get()),
            now: self.now,
        }
    }

    /// Datos frescos, si quien da la orden conserva los permisos.
    async fn scene(&self, admin: bool) -> serenity::Result<Result<Scene, &'static str>> {
        let Some(scene) = Scene::new(self.http, self.guild, self.command).await? else {
            return Ok(Err(INCOMPLETE));
        };
        let own = permissions(&scene.guild, None, &scene.actor);
        Ok(match admin {
            true if !(own.manage_guild() && own.manage_roles()) => Err(NOT_ADMIN),
            false if !own.moderate_members() => Err(NOT_STAFF),
            _ => Ok(scene),
        })
    }

    async fn settings(&self) -> String {
        let rules = self.store.read(|book| book.rules.clone()).await;
        let state = if rules.enabled { "activa" } else { "apagada" };
        let mode = match rules.mode {
            Mode::Direct => "entrega directa al aceptar",
            Mode::Review => "revisión del equipo",
        };
        let role = rules
            .role
            .map_or("sin elegir".into(), |role| format!("<@&{role}>"));
        let panel = rules.panel.map_or("sin publicar".into(), |(channel, id)| {
            format!(
                "[mensaje](<https://discord.com/channels/{}/{channel}/{id}>)",
                self.guild
            )
        });
        let text = if rules.text.is_empty() {
            "sin escribir".into()
        } else {
            format!("\n{}", rules.text)
        };
        let mut answer =
            format!("**Verificación {state}**\nModo: {mode}\nRol: {role}\nPanel: {panel}\n");
        if contained(self.containment, self.now).await {
            answer.push_str(
                "⚠️ Hay una contención abierta o no la puedo consultar. Todos los pedidos esperan al equipo.\n",
            );
        }
        answer + "Reglas: " + &text
    }

    async fn configure(
        &self,
        text: Option<String>,
        role: Option<RoleId>,
        mode: Option<Mode>,
    ) -> serenity::Result<String> {
        let Ok(_desk) = self.store.desk.try_lock() else {
            return Ok("Hay otro cambio de paneles o de roles en curso. Probá de nuevo.".into());
        };
        let scene = match self.scene(true).await? {
            Ok(scene) => scene,
            Err(text) => return Ok(text.into()),
        };
        if let Some(role) = role
            && let Err(reason) = offerable(&scene, role)
        {
            return Ok(format!("<@&{role}>: {reason}"));
        }
        let changed = self.store.change(|book| {
            let rules = &mut book.rules;
            if let Some(role) = role {
                rules.role = Some(role.get());
            }
            if let Some(mode) = mode {
                rules.mode = mode;
            }
            let mut dropped = None;
            if let Some(text) = text
                && text != rules.text
            {
                rules.text = text;
                rules.version = rules.version.checked_add(1)?;
                rules.enabled = false;
                // Quien esperaba había aceptado otro texto.
                let (_, waiting) = book.admissions.queue.entries();
                let people: Vec<_> = waiting.iter().map(|case| case.person).collect();
                for person in &people {
                    book.admissions.queue.depart(*person, i64::MAX);
                }
                dropped = Some(people.len());
            }
            Some(dropped)
        });
        Ok(match changed.await {
            Ok(Some(Some(dropped))) => {
                let mut text = "Guardé las reglas. La verificación queda apagada hasta que publiques el panel con `/verificacion panel`.".to_owned();
                if dropped > 0 {
                    text.push_str(&format!(
                        " Quité {dropped} pedidos en espera, porque habían aceptado el texto anterior."
                    ));
                }
                text
            }
            Ok(Some(None)) => {
                "Guardé el cambio. Vale desde ahora y no cambia a quienes ya entraron.".into()
            }
            Ok(None) => "Llegaste al máximo de cambios de las reglas.".into(),
            Err(error) => error.into(),
        })
    }

    async fn publish(&self) -> serenity::Result<String> {
        let Ok(_desk) = self.store.desk.try_lock() else {
            return Ok("Hay otro cambio de paneles o de roles en curso. Probá de nuevo.".into());
        };
        let rules = self.store.read(|book| book.rules.clone()).await;
        let (Some(role), false) = (rules.role, rules.text.is_empty()) else {
            return Ok(
                "Antes escribí las reglas y elegí el rol con `/verificacion reglas`.".into(),
            );
        };
        let scene = match self.scene(true).await? {
            Ok(scene) => scene,
            Err(text) => return Ok(text.into()),
        };
        if let Err(reason) = offerable(&scene, RoleId::new(role)) {
            return Ok(format!("<@&{role}>: {reason}"));
        }
        let channel = self.command.channel_id;
        if let Some(reason) = publishable(self.http, &scene, channel).await? {
            return Ok(reason);
        }
        let button = CreateButton::new(accept_id(rules.version))
            .label("Acepto las reglas")
            .style(ButtonStyle::Success);
        let rows = vec![CreateActionRow::Buttons(vec![button])];
        let message = match publish(self.http, channel, &rules.text, rows).await {
            Ok(message) => message.id.get(),
            Err(Sent::Refused) => {
                return Ok(
                    "Discord no me dejó publicar el panel. Revisá mis permisos en este canal."
                        .into(),
                );
            }
            Err(_) => {
                return Ok("Discord no confirmó la publicación, así que no activé nada. Mirá el canal, borrá el panel si apareció y repetí el comando.".into());
            }
        };
        let place = (channel.get(), message);
        let saved = self.store.change(|book| {
            // Pudo apagarse mientras se publicaba, pero publicar el panel es lo que la activa.
            book.rules.enabled = true;
            book.rules.panel = Some(place);
        });
        if let Err(error) = saved.await {
            // Un panel que no quedó guardado no puede seguir a la vista.
            let gone = unpublish(self.http, place.0, place.1).await;
            let rest = if gone {
                ""
            } else {
                " Borrá a mano el mensaje que publiqué."
            };
            return Ok(format!("{error}{rest}"));
        }
        let mut text = format!(
            "Publiqué el panel y activé la verificación. Quien acepte recibe <@&{role}>{}.",
            match rules.mode {
                Mode::Direct => "",
                Mode::Review => " cuando el equipo apruebe el pedido",
            }
        );
        if let Some(old) = rules.panel
            && !unpublish(self.http, old.0, old.1).await
        {
            text.push_str(" No pude borrar el panel anterior. Borralo a mano.");
        }
        Ok(text)
    }

    async fn turn_off(&self) -> String {
        let off = self
            .store
            .change(|book| std::mem::take(&mut book.rules.enabled));
        match off.await {
            Ok(true) => "Apagué la verificación. El panel ya no entrega el rol. Los pedidos en espera se conservan hasta que venzan. Para activarla, publicá otro panel.".into(),
            Ok(false) => "La verificación ya estaba apagada.".into(),
            Err(error) => error.into(),
        }
    }

    /// Lo que se sabe de quien pregunta. Usa los roles que Discord envió con el comando.
    async fn own(&self) -> String {
        let person = self.command.user.id.get();
        let member = self.command.member.as_deref();
        let roles = member.map(|member| member.roles.as_slice()).unwrap_or(&[]);
        let read = self.store.read(|book| {
            (
                book.rules.clone(),
                book.admissions.waiting(person).copied(),
                book.admissions.cooling(person, self.now),
                book.admissions.delivering(person),
                book.loans.of(person).copied().collect::<Vec<_>>(),
            )
        });
        let (rules, waiting, cooling, delivering, loans) = read.await;
        let inside = rules
            .role
            .is_some_and(|role| roles.contains(&RoleId::new(role)));
        let mut text = "**Tu situación**\n".to_owned();
        if inside {
            text.push_str("Tenés el rol de quienes aceptaron las reglas.");
        } else if member.is_some_and(|member| member.pending) {
            text.push_str(SCREENING);
        } else if let Some(case) = waiting {
            text.push_str(&format!(
                "Tu pedido `{}` espera al equipo desde <t:{}:f>. Vence <t:{}:R>.",
                case.id,
                case.at,
                case.at.saturating_add(review::TERM)
            ));
        } else if let Some(until) = cooling {
            text.push_str(&deny(Refusal::Cooling(until)));
        } else if delivering.is_some() {
            text.push_str(
                "Aceptaste las reglas, pero Discord no confirmó la entrega del rol. Volvé a aceptar.",
            );
        } else if !rules.enabled {
            text.push_str("La verificación está apagada en este servidor.");
        } else {
            text.push_str("Todavía no aceptaste las reglas de la comunidad.");
            if let Some((channel, message)) = rules.panel {
                text.push_str(&format!(
                    " Leelas en [este panel](<https://discord.com/channels/{}/{channel}/{message}>).",
                    self.guild
                ));
            }
        }
        for loan in loans.iter().take(5) {
            text.push_str(&format!(
                "\nRol temporal: <@&{}> hasta <t:{}:f>",
                loan.order.role, loan.order.due
            ));
        }
        if loans.len() > 5 {
            text.push_str(&format!("\n…y {} más.", loans.len() - 5));
        }
        text
    }

    async fn queue(&self, page: usize) -> String {
        let read = self.store.read(|book| {
            let cases = book.admissions.queue.list(Topic::Admission);
            cases.copied().collect::<Vec<_>>()
        });
        let cases = read.await;
        if cases.is_empty() {
            return "No hay pedidos en espera.".into();
        }
        let pages = cases.len().div_ceil(SHOWN);
        if !(1..=pages).contains(&page) {
            return "Esa página no existe. Consultá `/verificacion revisar`.".into();
        }
        let mut text = format!(
            "**Pedidos en espera: {}**\nResolvelos con `/verificacion aprobar` o `/verificacion rechazar`.",
            cases.len()
        );
        for case in cases.iter().skip((page - 1) * SHOWN).take(SHOWN) {
            let created = UserId::new(case.person).created_at().unix_timestamp();
            text.push_str(&format!(
                "\n`{}` · <@{}> · <t:{}:R> · cuenta creada <t:{created}:R>",
                case.id, case.person, case.at
            ));
        }
        if pages > 1 {
            text.push_str(&format!("\nPágina {page} de {pages}"));
            if page < pages {
                text.push_str(&format!(" · `/verificacion revisar pagina:{}`", page + 1));
            }
        }
        text
    }

    /// Persona de un pedido en espera, si no es quien decide.
    async fn case(&self, id: u32) -> Result<UserId, &'static str> {
        let found = self
            .store
            .read(|book| {
                let queue = &book.admissions.queue;
                queue.find(Topic::Admission, id).map(|case| case.person)
            })
            .await;
        match found {
            Some(person) if person == self.command.user.id.get() => {
                Err("No podés decidir sobre tu propio pedido. Tiene que hacerlo otra persona.")
            }
            Some(person) => Ok(UserId::new(person)),
            None => Err(UNKNOWN),
        }
    }

    async fn approve(&self, id: u32) -> serenity::Result<String> {
        let place = self.place();
        let person = match self.case(id).await {
            Ok(person) => person,
            Err(text) => return Ok(text.into()),
        };
        let Some(mut turn) = self.store.turn(person) else {
            return Ok(BUSY.into());
        };
        let scene = match self.scene(false).await? {
            Ok(scene) => scene,
            Err(text) => return Ok(text.into()),
        };
        let Some(found) = member(self.http, self.guild, person).await? else {
            let forget = place.settle(|book| book.depart(person.get(), i64::MAX));
            let saved = forget.await;
            return Ok(format!(
                "Esa persona ya no está en el servidor. Borré su pedido.{saved}"
            ));
        };
        if !crate::diagnostic_checks::is_complete(&scene.guild, &found, person) {
            return Ok(INCOMPLETE.into());
        }
        // Si volvió a entrar, el pedido era de su ingreso anterior.
        place.forget_previous(&found).await;
        if found.pending {
            return Ok(
                "Esa persona todavía no aceptó las reglas en Discord. El pedido sigue en espera."
                    .into(),
            );
        }
        let reserved = self.store.change(|book| {
            if !book.rules.enabled {
                return Err(OFF);
            }
            let case = book.admissions.queue.find(Topic::Admission, id);
            if case.map(|case| case.person) != Some(person.get()) {
                return Err(UNKNOWN);
            }
            let role = book.rules.role.ok_or(OFF)?;
            book.admissions.deliver(person.get(), self.now);
            Ok(role)
        });
        let role = match reserved.await {
            Ok(Ok(role)) => RoleId::new(role),
            Ok(Err(text)) => return Ok(text.into()),
            Err(error) => return Ok(error.into()),
        };
        if found.roles.contains(&role) {
            let saved = close(&place, person.get(), Sent::Done).await;
            return Ok(format!(
                "<@{person}> ya tenía <@&{role}>. Cerré el pedido `{id}`.{saved}"
            ));
        }
        let facts = Facts {
            guild: scene.guild,
            bot: scene.bot,
            person: found,
        };
        let delivery = place.acquire(&mut turn, &facts, role, FROM_RULES).await;
        let saved = close(&place, person.get(), delivery.sent).await;
        Ok(match delivery.sent {
            Sent::Done => format!(
                "Aprobé el pedido `{id}`. <@{person}> recibió <@&{role}>.{}{saved}",
                delivery.text
            ),
            _ => format!("{} El pedido `{id}` sigue en espera.{saved}", delivery.text),
        })
    }

    async fn reject(&self, id: u32) -> serenity::Result<String> {
        let person = match self.case(id).await {
            Ok(person) => person,
            Err(text) => return Ok(text.into()),
        };
        // Una aprobación en curso termina primero.
        let Some(_turn) = self.store.turn(person) else {
            return Ok(BUSY.into());
        };
        if let Err(text) = self.scene(false).await? {
            return Ok(text.into());
        }
        let refused = self.store.change(|book| {
            let refused = book.admissions.refuse(id, self.now);
            if refused.is_some() {
                book.admissions.undelivered(person.get());
            }
            refused
        });
        Ok(match refused.await {
            Ok(Some(person)) => format!(
                "Rechacé el pedido `{id}`. <@{person}> sigue en el servidor sin el rol y puede volver a intentarlo en 10 minutos."
            ),
            Ok(None) => UNKNOWN.into(),
            Err(error) => error.into(),
        })
    }
}

pub fn options() -> Vec<CreateCommandOption> {
    use CommandOptionType::{Boolean, Integer, Role, String, SubCommand};
    let sub = |name: &str, text: &str| CreateCommandOption::new(SubCommand, name, text);
    let case = || {
        CreateCommandOption::new(Integer, "pedido", "Número del pedido.")
            .min_int_value(1)
            .required(true)
    };
    vec![
        sub(
            "panel",
            "Publicá las reglas con un botón para aceptarlas, o apagá la función.",
        )
        .add_sub_option(CreateCommandOption::new(
            Boolean,
            "apagar",
            "Verdadero para dejar de aceptar pedidos.",
        )),
        sub(
            "reglas",
            "Escribí las reglas y elegí el rol y el modo, o consultalos.",
        )
        .add_sub_option(
            CreateCommandOption::new(
                String,
                "texto",
                "Reglas que se aceptan. Usá \\n para saltar de línea.",
            )
            .max_length(MAX_RULES as u16),
        )
        .add_sub_option(CreateCommandOption::new(
            Role,
            "rol",
            "Rol sin permisos especiales que recibe quien acepta.",
        ))
        .add_sub_option(
            CreateCommandOption::new(String, "modo", "Qué pasa al aceptar.")
                .add_string_choice("Entregar el rol", "directo")
                .add_string_choice("Esperar al equipo", "revision"),
        ),
        sub("aceptar", "Aceptá las reglas sin usar el botón del panel."),
        sub("revisar", "Consultá los pedidos que esperan al equipo.").add_sub_option(
            CreateCommandOption::new(Integer, "pagina", "Página de la lista.").min_int_value(1),
        ),
        sub("aprobar", "Aprobá un pedido y entregá el rol.").add_sub_option(case()),
        sub("rechazar", "Rechazá un pedido. No expulsa a nadie.").add_sub_option(case()),
        sub(
            "estado",
            "Consultá tu propia verificación y tus roles temporales.",
        ),
    ]
}

/// Qué permiso y qué pausa corresponden. Lo desconocido exige el mayor.
pub fn action(command: &CommandInteraction) -> VerificationAction {
    // Sin acción se consulta el permiso general. El manejador rechaza el pedido vacío.
    if command.data.options.is_empty() {
        return VerificationAction::Own;
    }
    let Some((action, mut args)) = Args::of(command) else {
        return VerificationAction::Configure;
    };
    match action {
        "estado" => VerificationAction::Own,
        "aceptar" => VerificationAction::Accept,
        "revisar" | "rechazar" => VerificationAction::Staff,
        "aprobar" => VerificationAction::Approve,
        "panel" if args.flag("apagar") == Some(true) => VerificationAction::Manage,
        "reglas" if args.finish().is_some() => VerificationAction::Manage,
        _ => VerificationAction::Configure,
    }
}

/// Texto de las reglas, con el límite de lo que entra en un mensaje.
fn rules_text(value: &str) -> Option<String> {
    let value = value.replace("\\n", "\n").trim().to_owned();
    (!value.is_empty() && value.encode_utf16().count() <= MAX_RULES).then_some(value)
}

/// Lee y valida la orden completa antes de consultar a Discord. `None` si algo no corresponde.
async fn attend(desk: &Desk<'_>) -> Option<serenity::Result<String>> {
    let (action, mut args) = Args::of(desk.command)?;
    let case = |args: &mut Args| {
        let id = u32::try_from(args.number("pedido")?).ok()?;
        (id > 0).then_some(id)
    };
    Some(match action {
        "panel" => {
            let off = args.flag("apagar").unwrap_or(false);
            args.finish()?;
            if off {
                Ok(desk.turn_off().await)
            } else {
                desk.publish().await
            }
        }
        "reglas" => {
            let text = match args.text("texto") {
                Some(text) => Some(rules_text(text)?),
                None => None,
            };
            let role = args.role("rol");
            let mode = match args.text("modo") {
                Some("directo") => Some(Mode::Direct),
                Some("revision") => Some(Mode::Review),
                Some(_) => return None,
                None => None,
            };
            args.finish()?;
            if text.is_none() && role.is_none() && mode.is_none() {
                Ok(desk.settings().await)
            } else {
                desk.configure(text, role, mode).await
            }
        }
        "aceptar" => {
            args.finish()?;
            accept(&desk.place(), desk.containment, desk.command.user.id, None).await
        }
        "estado" => {
            args.finish()?;
            Ok(desk.own().await)
        }
        "revisar" => {
            let page = usize::try_from(args.number("pagina").unwrap_or(1)).ok()?;
            args.finish()?;
            Ok(desk.queue(page).await)
        }
        "aprobar" => {
            let id = case(&mut args)?;
            args.finish()?;
            desk.approve(id).await
        }
        "rechazar" => {
            let id = case(&mut args)?;
            args.finish()?;
            desk.reject(id).await
        }
        _ => return None,
    })
}

pub async fn run(desk: &Desk<'_>) -> serenity::Result<String> {
    attend(desk).await.unwrap_or_else(|| Ok(INVALID.into()))
}
