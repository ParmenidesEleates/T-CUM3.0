// SPDX-License-Identifier: AGPL-3.0-only
//! Entrega y quita de roles. Decide con lo que Discord informa en ese momento, con una sola
//! operación a la vez por persona, y nunca entrega un rol antes de quitar el incompatible.
use bot_application::{
    catalog::{Choice, Obstacle, Panel},
    loans::{End, Loan, Stage, Step, Why},
};
use serenity::all::{
    ComponentInteraction, ComponentInteractionDataKind, GuildId, Http, Member, PartialGuild, Role,
    RoleId, UserId,
};

use crate::{
    channels::{INCOMPLETE, MAX_FAILURES, limited},
    diagnostic_checks::is_complete,
    entry_store::{Book, EntryStore, Turn},
    moderation::{not_member, refused},
    report, roles,
};

#[cfg(test)]
pub mod tests;

pub const BUSY: &str =
    "Hay otra operación en curso con los roles de esa cuenta. Probá de nuevo en un minuto.";
pub const SCREENING: &str = "Discord todavía espera que aceptes las reglas del servidor. Aceptalas en el aviso que aparece al entrar y probá de nuevo.";
pub const UNSAVED: &str = " No pude guardar el resultado. Voy a reintentarlo.";
const OUTDATED: &str =
    "Ese panel cambió o ya no está vigente. No hice ningún cambio. Buscá el panel actual.";
const UNFINISHED: &str = "Hay una entrega temporal de ese rol sin confirmar. Probá en unos minutos o consultá a la administración.";
/// Máximo por revisión. El resto queda para el minuto siguiente.
const BATCH: usize = 50;
/// Diferencia admitida entre el reloj del equipo y el de Discord.
const SKEW: i64 = 60;

/// Lo que se pulsó en un mensaje del bot.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Press {
    /// Panel de `/panel-roles`. No figura en el almacén.
    Old(RoleId),
    /// `None` si la lista quedó sin elección.
    Pick {
        panel: u32,
        version: u32,
        role: Option<RoleId>,
    },
    /// Quitarse todos los roles de un panel.
    Clear {
        panel: u32,
        version: u32,
    },
    Accept {
        version: u32,
    },
}

pub fn pick_id(panel: &Panel, role: RoleId) -> String {
    format!("rp:{}:{}:{role}", panel.id, panel.version)
}

pub fn menu_id(panel: &Panel) -> String {
    format!("rm:{}:{}", panel.id, panel.version)
}

pub fn clear_id(panel: &Panel) -> String {
    format!("rq:{}:{}", panel.id, panel.version)
}

pub fn accept_id(version: u32) -> String {
    format!("ver:{version}")
}

pub fn pressed(button: &ComponentInteraction) -> Option<Press> {
    let id = &button.data.custom_id;
    let role = |text: &str| Some(RoleId::from(text.parse::<std::num::NonZeroU64>().ok()?));
    let chosen = match &button.data.kind {
        ComponentInteractionDataKind::Button => None,
        ComponentInteractionDataKind::StringSelect { values } => Some(values.as_slice()),
        _ => return None,
    };
    let parts: Vec<_> = id.split(':').collect();
    Some(match (parts.as_slice(), chosen) {
        (["rol", _], None) => Press::Old(roles::from_button(id)?),
        (["rp", panel, version, id], None) => Press::Pick {
            panel: panel.parse().ok()?,
            version: version.parse().ok()?,
            role: Some(role(id)?),
        },
        (["rm", panel, version], Some(values)) => Press::Pick {
            panel: panel.parse().ok()?,
            version: version.parse().ok()?,
            role: match values {
                [] => None,
                [value] => Some(role(value)?),
                _ => return None,
            },
        },
        (["rq", panel, version], None) => Press::Clear {
            panel: panel.parse().ok()?,
            version: version.parse().ok()?,
        },
        (["ver", version], None) => Press::Accept {
            version: version.parse().ok()?,
        },
        _ => return None,
    })
}

/// Cómo terminó un pedido a Discord.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Sent {
    Done,
    Refused,
    /// No se sabe si tuvo efecto.
    Lost,
}

async fn sent(what: &str, request: impl Future<Output = serenity::Result<()>>) -> Sent {
    match limited(request).await {
        Ok(()) => Sent::Done,
        Err(error) => {
            let sent = if refused(&error) {
                Sent::Refused
            } else {
                Sent::Lost
            };
            report(what, error);
            sent
        }
    }
}

/// Datos recién consultados sobre una persona.
pub struct Facts {
    pub guild: PartialGuild,
    pub bot: Member,
    pub person: Member,
}

/// Motivo para no seguir, ya explicado.
pub enum Missing {
    Incomplete,
    /// La persona no está en el servidor.
    Gone,
}

impl Missing {
    pub fn text(&self) -> &'static str {
        match self {
            Self::Incomplete => INCOMPLETE,
            Self::Gone => "Esa cuenta ya no está en el servidor. No hice ningún cambio.",
        }
    }
}

/// Miembro actual, o `None` si Discord confirma que no está.
pub async fn member(http: &Http, guild: GuildId, id: UserId) -> serenity::Result<Option<Member>> {
    match limited(http.get_member(guild, id)).await {
        Ok(member) => Ok(Some(member)),
        Err(error) if not_member(&error) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Lugar y momento de una operación.
#[derive(Clone, Copy)]
pub struct Place<'a> {
    pub http: &'a Http,
    pub guild: GuildId,
    pub store: &'a EntryStore,
    /// Cuenta del bot.
    pub own: UserId,
    pub now: i64,
}

/// Resultado de entregar un rol.
pub struct Delivery {
    pub sent: Sent,
    pub text: String,
}

impl Delivery {
    fn no(text: impl Into<String>) -> Self {
        Self {
            sent: Sent::Refused,
            text: text.into(),
        }
    }
}

/// Qué reglas se aplican. Un panel suma su máximo y su versión.
#[derive(Clone, Copy)]
pub struct Source {
    pub panel: Option<(u32, u32)>,
    pub audit: &'static str,
}

fn ids(member: &Member) -> Vec<u64> {
    member.roles.iter().map(|role| role.get()).collect()
}

/// Panel vigente al que corresponde la pulsación.
fn current(book: &Book, (id, version): (u32, u32)) -> Option<&Panel> {
    let panel = book.catalog.panel(id)?;
    (panel.version == version).then_some(panel)
}

fn choose(book: &Book, source: Source, role: RoleId, held: &[u64]) -> Result<Choice, &'static str> {
    let panel = match source.panel {
        Some(id) => {
            let panel = current(book, id).ok_or(OUTDATED)?;
            if !panel.roles.contains(&role.get()) {
                return Err(OUTDATED);
            }
            Some(panel)
        }
        None => None,
    };
    book.catalog
        .choose(panel, role.get(), held)
        .map_err(|obstacle| match obstacle {
            Obstacle::Needs(_) => NEEDS,
            Obstacle::Limit(_) => "Ya tenés el máximo de roles de este panel. Quitate uno antes.",
        })
}

const NEEDS: &str = "Antes hace falta tener otro rol.";

impl Place<'_> {
    pub async fn facts(&self, person: UserId) -> serenity::Result<Result<Facts, Missing>> {
        let (guild, bot, member) = tokio::try_join!(
            limited(self.http.get_guild(self.guild)),
            limited(self.http.get_member(self.guild, self.own)),
            member(self.http, self.guild, person),
        )?;
        let Some(member) = member else {
            return Ok(Err(Missing::Gone));
        };
        let complete = guild.id == self.guild
            && is_complete(&guild, &bot, self.own)
            && is_complete(&guild, &member, person);
        Ok(if complete {
            Ok(Facts {
                guild,
                bot,
                person: member,
            })
        } else {
            Err(Missing::Incomplete)
        })
    }

    /// Lo anterior a este ingreso no vale. Discord ya quitó los roles al salir.
    pub async fn forget_previous(&self, person: &Member) {
        let Some(joined) = person.joined_at else {
            return;
        };
        let until = joined.unix_timestamp().saturating_sub(SKEW);
        let id = person.user.id.get();
        self.settle(|book| book.depart(id, until)).await;
    }

    /// Guarda un hecho que ya ocurrió. Devuelve el aviso si no llegó al disco.
    pub async fn settle(&self, edit: impl FnOnce(&mut Book) -> bool) -> &'static str {
        match self.store.force(edit).await {
            Ok(()) => "",
            Err(error) => {
                eprintln!("{error}");
                UNSAVED
            }
        }
    }

    /// Quita un rol y cierra su plazo, si tenía uno.
    pub async fn take(
        &self,
        turn: &mut Turn<'_>,
        person: UserId,
        role: RoleId,
        audit: &str,
    ) -> Sent {
        let request = self
            .http
            .remove_member_role(self.guild, person, role, Some(audit));
        let sent = sent("quitar un rol", request).await;
        match sent {
            Sent::Done => {
                let (person, role) = (person.get(), role.get());
                self.settle(|book| book.loans.removed(person, role, self.now))
                    .await;
            }
            Sent::Lost => turn.linger(),
            Sent::Refused => {}
        }
        sent
    }

    /// Entrega el rol que la persona no tiene. No comprueba reglas entre roles.
    pub async fn give(
        &self,
        turn: &mut Turn<'_>,
        person: UserId,
        role: RoleId,
        audit: &str,
    ) -> Sent {
        let request = self
            .http
            .add_member_role(self.guild, person, role, Some(audit));
        let sent = sent("dar un rol", request).await;
        if sent == Sent::Lost {
            turn.linger();
        }
        sent
    }

    /// Entrega un rol según las reglas vigentes. Primero quita los incompatibles.
    pub async fn acquire(
        &self,
        turn: &mut Turn<'_>,
        facts: &Facts,
        role: RoleId,
        source: Source,
    ) -> Delivery {
        let person = facts.person.user.id;
        let mut held = ids(&facts.person);
        let (choice, needed, watched) = self
            .store
            .read(|book| {
                (
                    choose(book, source, role, &held),
                    book.catalog.needed(role.get()),
                    book.loans
                        .watching(person.get(), role.get())
                        .map(|l| l.stage),
                )
            })
            .await;
        let replace = match choice {
            Ok(Choice::Give { replace }) => replace,
            Ok(Choice::Drop) => return Delivery::no("La cuenta ya tiene ese rol."),
            Err(NEEDS) => {
                let needed = needed.map_or(String::new(), |id| format!(" Falta <@&{id}>."));
                return Delivery::no(format!("{NEEDS}{needed}"));
            }
            Err(text) => return Delivery::no(text),
        };
        // Sin el rol, un plazo confirmado terminó. Uno en duda todavía puede aplicarse.
        match watched {
            Some(Stage::Active | Stage::Review(_)) => {
                let (person, role) = (person.get(), role.get());
                self.settle(|book| book.loans.removed(person, role, self.now))
                    .await;
            }
            Some(_) => return Delivery::no(UNFINISHED),
            None => {}
        }
        // Todo se comprueba antes de quitar algo.
        if let Err(reason) = roles::deliverable(&facts.guild, role, &facts.bot) {
            return Delivery::no(reason);
        }
        for rival in &replace {
            let id = RoleId::new(*rival);
            if roles::deliverable(&facts.guild, id, &facts.bot).is_err() {
                return Delivery::no(format!(
                    "<@&{role}> es incompatible con <@&{rival}>, y ese rol no lo puedo quitar. No hice ningún cambio."
                ));
            }
        }
        let mut removed = String::new();
        for rival in &replace {
            let taken = self
                .take(turn, person, RoleId::new(*rival), source.audit)
                .await;
            if taken != Sent::Done {
                let why = if taken == Sent::Refused {
                    "Discord no me dejó quitar"
                } else {
                    "Discord no confirmó que haya quitado"
                };
                return Delivery {
                    sent: taken,
                    text: format!(
                        "{why} <@&{rival}>, que es incompatible. No entregué <@&{role}>.{removed}"
                    ),
                };
            }
            held.retain(|id| id != rival);
            removed.push_str(&format!(" Quité <@&{rival}>."));
        }
        if !replace.is_empty() {
            // Pasó tiempo. El rol, la jerarquía o las reglas pudieron cambiar.
            let again = match limited(self.http.get_guild(self.guild)).await {
                Ok(guild) => roles::deliverable(&guild, role, &facts.bot).map(drop),
                Err(error) => {
                    report("consultar el servidor", error);
                    Err("No pude volver a comprobar el rol.")
                }
            };
            let same = self
                .store
                .read(|book| choose(book, source, role, &held))
                .await;
            let again = again.and(match same {
                Ok(Choice::Give { replace }) if replace.is_empty() => Ok(()),
                Ok(_) => Err("Las reglas de los roles cambiaron."),
                Err(text) => Err(text),
            });
            if let Err(reason) = again {
                let text = format!("{reason} No entregué <@&{role}>.{removed}");
                return Delivery::no(text);
            }
        }
        let sent = self.give(turn, person, role, source.audit).await;
        let text = match sent {
            Sent::Done => removed,
            Sent::Refused => {
                format!("Discord no me dejó entregar <@&{role}>. Revisá mis permisos.{removed}")
            }
            Sent::Lost => format!(
                "Discord no confirmó la entrega de <@&{role}>. Mirá tus roles antes de repetirla.{removed}"
            ),
        };
        Delivery { sent, text }
    }

    /// Atiende una elección en un panel. Elegir un rol que ya se tiene lo quita.
    pub async fn pick(
        &self,
        button: &ComponentInteraction,
        panel: Option<(u32, u32)>,
        role: RoleId,
    ) -> serenity::Result<String> {
        let person = button.user.id;
        let Some(mut turn) = self.store.turn(person) else {
            return Ok(BUSY.into());
        };
        let facts = match self.facts(person).await? {
            Ok(facts) => facts,
            Err(missing) => return Ok(missing.text().into()),
        };
        let source = Source {
            panel,
            audit: "Panel de roles",
        };
        if let Some(id) = panel
            && !self.confirm_panel(button, id).await
        {
            return Ok(OUTDATED.into());
        }
        let held = ids(&facts.person);
        let choice = self
            .store
            .read(|book| choose(book, source, role, &held))
            .await;
        // Quitarse un rol siempre es seguro.
        if choice == Ok(Choice::Drop) {
            let taken = self.take(&mut turn, person, role, source.audit).await;
            return Ok(match taken {
                Sent::Done => format!("Te quité el rol <@&{role}>."),
                Sent::Refused => {
                    format!("Discord no me dejó quitarte <@&{role}>. Avisale a la administración.")
                }
                Sent::Lost => format!(
                    "Discord no confirmó que te haya quitado <@&{role}>. Mirá tus roles antes de repetirlo."
                ),
            });
        }
        if self.screening(button, &facts) {
            return Ok(SCREENING.into());
        }
        self.forget_previous(&facts.person).await;
        let delivery = self.acquire(&mut turn, &facts, role, source).await;
        Ok(match delivery.sent {
            Sent::Done => format!("Te di el rol <@&{role}>.{}", delivery.text),
            _ => delivery.text,
        })
    }

    /// Discord puede omitir la espera en una de las dos respuestas.
    pub fn screening(&self, button: &ComponentInteraction, facts: &Facts) -> bool {
        facts.person.pending || button.member.as_ref().is_some_and(|member| member.pending)
    }

    /// El panel existe, con esa versión y en ese mensaje. Si la publicación quedó sin confirmar,
    /// la pulsación la confirma.
    async fn confirm_panel(&self, button: &ComponentInteraction, id: (u32, u32)) -> bool {
        let message = button.message.id.get();
        let known = self
            .store
            .read(|book| current(book, id).map(|panel| panel.message))
            .await;
        match known {
            Some(None) => {
                self.settle(|book| book.catalog.published(id.0, message))
                    .await;
                true
            }
            Some(known) => known == Some(message),
            None => false,
        }
    }

    /// Quita todos los roles de un panel. Se detiene en el primer fallo.
    pub async fn clear(
        &self,
        button: &ComponentInteraction,
        id: (u32, u32),
    ) -> serenity::Result<String> {
        let person = button.user.id;
        let Some(mut turn) = self.store.turn(person) else {
            return Ok(BUSY.into());
        };
        let Some(member) = member(self.http, self.guild, person).await? else {
            return Ok(Missing::Gone.text().into());
        };
        let known = self.confirm_panel(button, id).await;
        let panel = self
            .store
            .read(|book| current(book, id).map(|panel| panel.roles.clone()))
            .await;
        let Some(panel) = panel.filter(|_| known) else {
            return Ok(OUTDATED.into());
        };
        let own: Vec<_> = member
            .roles
            .iter()
            .filter(|role| panel.contains(&role.get()))
            .collect();
        if own.is_empty() {
            return Ok("No tenés ningún rol de este panel.".into());
        }
        let mut lines = Vec::new();
        for role in own {
            let taken = self.take(&mut turn, person, *role, "Panel de roles").await;
            lines.push(match taken {
                Sent::Done => format!("Te quité <@&{role}>."),
                Sent::Refused => format!("Discord no me dejó quitarte <@&{role}>."),
                Sent::Lost => format!("Discord no confirmó si te quité <@&{role}>."),
            });
            if taken != Sent::Done {
                lines.push("No seguí con los demás.".into());
                break;
            }
        }
        Ok(lines.join("\n"))
    }

    /// Termina un plazo si corresponde. Antes mira si la persona conserva el rol.
    pub async fn finish(&self, id: u32, asked: bool) -> Finished {
        let Some(loan) = self.store.read(|book| book.loans.find(id).copied()).await else {
            return Finished::Unknown;
        };
        let person = UserId::new(loan.order.person);
        let Some(mut turn) = self.store.turn(person) else {
            return Finished::Busy;
        };
        let found = match member(self.http, self.guild, person).await {
            Ok(found) => found,
            Err(error) => {
                report("consultar a una persona", error);
                return Finished::Lost;
            }
        };
        let Some(found) = found else {
            let gone = self.settle(|book| book.depart(loan.order.person, i64::MAX));
            gone.await;
            return Finished::Gone;
        };
        self.forget_previous(&found).await;
        let role = RoleId::new(loan.order.role);
        let holds = found.roles.contains(&role);
        // Una entrega sin confirmar puede resultar vigente y, además, vencida.
        for _ in 0..2 {
            let Some(loan) = self.store.read(|book| book.loans.find(id).copied()).await else {
                return Finished::Gone;
            };
            match loan.settle(holds, self.now) {
                Step::Wait => return Finished::Stays(loan.stage),
                Step::Move(stage) => {
                    self.settle(|book| book.loans.advance(id, stage, self.now))
                        .await;
                    if stage != Stage::Active {
                        return Finished::Moved(stage);
                    }
                }
                Step::Take if !asked && loan.order.due > self.now => {
                    return Finished::Moved(loan.stage);
                }
                Step::Take => return self.expire(&mut turn, loan, asked).await,
            }
        }
        Finished::Moved(Stage::Active)
    }

    async fn expire(&self, turn: &mut Turn<'_>, loan: Loan, asked: bool) -> Finished {
        let id = loan.id;
        let reserved = self.store.change(|book| {
            if asked {
                // Si Discord no responde, se sigue intentando sin esperar el plazo original.
                book.loans.hasten(id, self.now);
            }
            book.loans.advance(id, Stage::Taking, self.now)
        });
        match reserved.await {
            Ok(true) => {}
            Ok(false) => return Finished::Unknown,
            Err(error) => return Finished::Unsaved(error),
        }
        let person = UserId::new(loan.order.person);
        let role = RoleId::new(loan.order.role);
        let audit = format!("Rol temporal, tarea {id}");
        let request = self
            .http
            .remove_member_role(self.guild, person, role, Some(&audit));
        let sent = sent("quitar un rol temporal", request).await;
        let stage = match sent {
            Sent::Done => Stage::Closed(End::Taken),
            Sent::Refused => Stage::Review(Why::Refused),
            // Repetirlo es seguro, porque antes se vuelve a mirar qué tiene la persona.
            Sent::Lost => {
                turn.linger();
                Stage::Active
            }
        };
        self.settle(|book| book.loans.advance(id, stage, self.now))
            .await;
        if sent == Sent::Lost {
            Finished::Lost
        } else {
            Finished::Moved(stage)
        }
    }

    /// Discord avisó un cambio de roles. Un aviso atrasado no alcanza: se confirma antes.
    pub async fn watch(&self, person: UserId, now_has: &[RoleId]) {
        let missing: Vec<_> = self
            .store
            .read(|book| {
                let own = book.loans.of(person.get());
                own.filter(|loan| loan.stage == Stage::Active)
                    .map(|loan| loan.order.role)
                    .filter(|role| !now_has.contains(&RoleId::new(*role)))
                    .collect()
            })
            .await;
        if missing.is_empty() {
            return;
        }
        // Con otra operación en curso, el vencimiento lo va a resolver igual.
        let Some(_turn) = self.store.turn(person) else {
            return;
        };
        let Ok(Some(member)) = member(self.http, self.guild, person).await else {
            return;
        };
        for role in missing {
            if !member.roles.contains(&RoleId::new(role)) {
                self.settle(|book| book.loans.removed(person.get(), role, self.now))
                    .await;
            }
        }
    }
}

/// Cómo quedó un plazo.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Finished {
    Unknown,
    Busy,
    /// La persona no está o volvió a entrar.
    Gone,
    /// No hay nada que hacer solo.
    Stays(Stage),
    Moved(Stage),
    /// Discord no respondió.
    Lost,
    /// No se pudo reservar, así que no se hizo nada.
    Unsaved(&'static str),
}

/// Rol que quien da la orden puede manejar ahora. Quitar no exige que sea repartible.
pub fn above<'a>(guild: &'a PartialGuild, actor: &Member, role: &'a Role) -> bool {
    let highest = actor.roles.iter().filter_map(|id| guild.roles.get(id));
    actor.user.id == guild.owner_id || highest.max() > Some(role)
}

/// Termina los plazos vencidos. Sigue durante una pausa del módulo, para no dejar roles de más.
pub async fn tick(http: &Http, guild: GuildId, store: &EntryStore, now: i64) {
    if store.maintain(now).await.is_err() {
        // `tidy` ya lo informa. Sin poder reservar no se quita nada.
        return;
    }
    let place = Place {
        http,
        guild,
        store,
        // Quitar un rol no necesita consultar la cuenta del bot. Discord comprueba la jerarquía.
        own: UserId::new(1),
        now,
    };
    let due = store.read(|book| book.loans.due(now)).await;
    let mut failures = 0;
    for loan in due.iter().take(BATCH) {
        match place.finish(loan.id, false).await {
            Finished::Lost => failures += 1,
            Finished::Unsaved(_) => return,
            _ => {}
        }
        if failures == MAX_FAILURES {
            break;
        }
    }
}
