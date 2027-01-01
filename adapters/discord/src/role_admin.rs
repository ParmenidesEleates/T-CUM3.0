// SPDX-License-Identifier: AGPL-3.0-only
//! `/roles`: paneles, reglas entre roles, roles con vencimiento y cambios en lote.
use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

use bot_application::{
    catalog::{self, Look, MAX_GROUPS, MAX_NEEDS, MAX_PANELS, MAX_ROLES, Panel},
    loans::{self, End, Loan, MAX_LOANS, Order, Stage, Why},
};
use serenity::all::{
    ButtonStyle, ChannelId, ChannelType, CommandInteraction, CommandOptionType, CreateActionRow,
    CreateAllowedMentions, CreateButton, CreateCommandOption, CreateMessage, CreateSelectMenu,
    CreateSelectMenuKind, CreateSelectMenuOption, EditMessage, GuildId, Http, Member, Message,
    MessageId, PartialGuild, Permissions, Role, RoleId, UserId,
};

use crate::{
    args::{Args, INVALID},
    channels::{INCOMPLETE, MAX_FAILURES, Scene, limited},
    configure::{self, MAX_TEXT, cannot_write},
    diagnostic_checks::{Place as Found, permissions, read_channel},
    entry_store::EntryStore,
    member_roles::{BUSY, Finished, Place, Sent, above, clear_id, member, menu_id, pick_id},
    moderation::{offered, refused, with_choices},
    report, roles,
};

#[cfg(test)]
mod tests;

/// Plazos que se ofrecen, en minutos.
const TERMS: &[(&str, i32)] = &[
    ("30 minutos", 30),
    ("1 hora", 60),
    ("3 horas", 3 * 60),
    ("12 horas", 12 * 60),
    ("1 día", 24 * 60),
    ("3 días", 3 * 24 * 60),
    ("1 semana", 7 * 24 * 60),
    ("2 semanas", 14 * 24 * 60),
    ("30 días", 30 * 24 * 60),
    ("90 días", 90 * 24 * 60),
];
/// Cuánto vale la vista previa de un lote.
const PREVIEW: Duration = Duration::from_secs(120);
/// Personas que alcanza cada orden.
const MAX_BATCH: usize = 100;
/// Miembros por consulta y consultas como máximo.
const PAGE: u64 = 1000;
const PAGES: usize = 10;
/// Cada cuántas personas se vuelve a comprobar a quien dio la orden.
const RECHECK: usize = 10;
/// Discord deja editar la respuesta durante 15 minutos.
const BATCH_LIMIT: Duration = Duration::from_secs(12 * 60);

const NOT_ALLOWED: &str = "No hice la acción. Ya no tenés el permiso **Gestionar roles**.";
const NO_INTENT: &str = "Discord no me deja consultar la lista de miembros. Activá **Server Members Intent** en el portal de Discord, en tu aplicación → Bot, y reiniciá el bot. No hice ningún cambio.";
const EXPIRED: &str = "No hay una vista previa vigente. Dura dos minutos. Repetí el comando sin `confirmar` para revisar otra vez a quiénes alcanza.";
const WORKING: &str = "Hay otro cambio de paneles o de roles en curso. Probá de nuevo en un rato.";
const UNKNOWN_PANEL: &str = "No existe ese panel. Consultalos con `/roles eliminar`.";
const UNKNOWN_TASK: &str =
    "No existe esa tarea, ya terminó o cambió recién. Consultá `/roles vencer`.";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Change {
    Give,
    Take,
}

/// Lo que se vio antes de confirmar. No se vuelve a buscar a nadie más.
struct Plan {
    /// Comando que la mostró.
    event: u64,
    change: Change,
    role: RoleId,
    having: RoleId,
    people: Vec<UserId>,
    seen: Instant,
}

/// Vistas previas vigentes, una por persona. Nunca se escriben en el disco.
#[derive(Default)]
pub struct Previews(Mutex<HashMap<UserId, Plan>>);

impl Previews {
    fn keep(&self, user: UserId, plan: Plan) {
        let mut plans = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        plans.retain(|_, plan| plan.seen.elapsed() < PREVIEW);
        plans.insert(user, plan);
    }

    /// Solo confirma la misma orden, y una sola vez.
    fn take(
        &self,
        user: UserId,
        event: u64,
        (change, role, having): (Change, RoleId, RoleId),
    ) -> Option<Plan> {
        let mut plans = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let plan = plans.get(&user)?;
        let same = (plan.change, plan.role, plan.having) == (change, role, having);
        // Un pedido atrasado no puede confirmar una vista previa posterior.
        if !same || plan.event >= event {
            return None;
        }
        plans
            .remove(&user)
            .filter(|plan| plan.seen.elapsed() < PREVIEW)
    }
}

/// Todo lo que necesita una orden.
pub struct Desk<'a> {
    pub http: &'a Http,
    pub command: &'a CommandInteraction,
    pub guild: GuildId,
    pub store: &'a EntryStore,
    pub now: i64,
}

/// Lo que hay que comprobar antes de cambiar una regla.
#[derive(Default)]
struct Check<'a> {
    /// Roles que el bot va a repartir o quitar.
    offered: &'a [RoleId],
    /// Rol que queda sin regla.
    freed: Option<RoleId>,
    /// Rol que solo se consulta.
    needed: Option<RoleId>,
}

fn refusal(error: catalog::Error) -> String {
    use catalog::Error;
    match error {
        Error::Invalid => {
            "Revisá los roles: no se pueden repetir. Un grupo incompatible necesita al menos dos."
                .into()
        }
        Error::Full => format!(
            "Llegaste al máximo: {MAX_PANELS} paneles, {MAX_GROUPS} grupos incompatibles y {MAX_NEEDS} requisitos."
        ),
        Error::Unknown => UNKNOWN_PANEL.into(),
        Error::Grouped(role) => format!(
            "<@&{role}> ya está en otro grupo incompatible. Deshacelo antes con `/roles exclusivos quitar`."
        ),
        Error::Cycle(role) => {
            format!("Así, para tener <@&{role}> haría falta tenerlo antes. No guardé el cambio.")
        }
        Error::Contradiction(role) => format!(
            "Así nadie podría elegir <@&{role}>, porque pide un rol incompatible. No guardé el cambio."
        ),
        Error::Unreachable { panel, role } => format!(
            "Con el máximo del panel `{panel}` nadie podría elegir <@&{role}> junto con lo que pide. No guardé el cambio."
        ),
    }
}

/// Botones o lista de un panel. La versión viaja en cada componente.
fn components(panel: &Panel, offered: &[&Role]) -> Vec<CreateActionRow> {
    let label = |role: &Role, max| role.name.chars().take(max).collect::<String>();
    match panel.look {
        Look::Buttons => offered
            .chunks(5)
            .map(|row| {
                let buttons = row.iter().map(|role| {
                    CreateButton::new(pick_id(panel, role.id))
                        .label(label(role, 80))
                        .style(ButtonStyle::Secondary)
                });
                CreateActionRow::Buttons(buttons.collect())
            })
            .collect(),
        Look::Menu => {
            let options = offered
                .iter()
                .map(|role| CreateSelectMenuOption::new(label(role, 100), role.id.to_string()));
            let kind = CreateSelectMenuKind::String {
                options: options.collect(),
            };
            let menu = CreateSelectMenu::new(menu_id(panel), kind)
                .placeholder("Elegí un rol")
                .min_values(0)
                .max_values(1);
            // Discord no avisa si alguien vuelve a elegir lo que la lista ya muestra elegido.
            let clear = CreateButton::new(clear_id(panel))
                .label("Quitarme estos roles")
                .style(ButtonStyle::Secondary);
            vec![
                CreateActionRow::SelectMenu(menu),
                CreateActionRow::Buttons(vec![clear]),
            ]
        }
    }
}

fn link(guild: GuildId, channel: u64, message: u64) -> String {
    format!("https://discord.com/channels/{guild}/{channel}/{message}")
}

/// Una página de renglones, con su título y cómo seguir.
fn paged(title: &str, lines: &[String], per: usize, page: usize, command: &str) -> String {
    let pages = lines.len().div_ceil(per).max(1);
    if !(1..=pages).contains(&page) {
        return format!("Esa página no existe. Consultá `{command}`.");
    }
    let shown: Vec<_> = lines
        .iter()
        .skip((page - 1) * per)
        .take(per)
        .cloned()
        .collect();
    let mut text = format!("{title}\n{}", shown.join("\n"));
    if pages > 1 {
        text.push_str(&format!("\nPágina {page} de {pages}"));
        if page < pages {
            text.push_str(&format!(" · `{command} pagina:{}`", page + 1));
        }
    }
    text
}

pub fn state(stage: Stage) -> &'static str {
    match stage {
        Stage::Giving => "entregando",
        Stage::Active => "vigente",
        Stage::Unconfirmed => "⚠️ sin confirmar",
        Stage::Taking => "quitando",
        Stage::Review(Why::Refused) => "⚠️ Discord no me dejó quitarlo",
        Stage::Review(Why::Doubtful) => "⚠️ no sé si lo entregué yo",
        Stage::Closed(End::Taken) => "terminado",
        Stage::Closed(End::Removed) => "la persona ya no lo tenía",
        Stage::Closed(End::Kept) => "quedó sin vencimiento",
        Stage::Closed(End::Rejected) => "no se entregó",
    }
}

fn row(loan: &Loan) -> String {
    let order = &loan.order;
    format!(
        "`{}` · <@{}> · <@&{}> · <t:{}:f> · {}",
        loan.id,
        order.person,
        order.role,
        order.due,
        state(loan.stage)
    )
}

/// Quien puede escribir en el canal, y si es un canal donde se publican paneles.
pub async fn publishable(
    http: &Http,
    scene: &Scene,
    channel: ChannelId,
) -> serenity::Result<Option<String>> {
    let found = limited(read_channel(http, scene.guild.id, channel)).await?;
    let Found::Read(found) = found else {
        return Ok(Some(
            "Publicá el panel en un canal del servidor que yo pueda ver, no en un hilo.".into(),
        ));
    };
    if !matches!(
        found.kind,
        ChannelType::Text | ChannelType::News | ChannelType::Voice
    ) {
        return Ok(Some(
            "Publicá el panel en un canal de texto, no en un hilo.".into(),
        ));
    }
    let needed = Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES;
    if !permissions(&scene.guild, Some(&found), &scene.bot).contains(needed) {
        return Ok(Some(cannot_write(channel)));
    }
    if !permissions(&scene.guild, Some(&found), &scene.actor).contains(needed) {
        return Ok(Some(
            "No podés escribir en ese canal, así que no publico un panel ahí.".into(),
        ));
    }
    Ok(None)
}

/// Publica un mensaje del bot. `Err` si no se pudo o no se sabe.
pub async fn publish(
    http: &Http,
    channel: ChannelId,
    text: &str,
    rows: Vec<CreateActionRow>,
) -> Result<Message, Sent> {
    let message = CreateMessage::new()
        .content(text)
        .allowed_mentions(CreateAllowedMentions::new())
        .components(rows);
    limited(channel.send_message(http, message))
        .await
        .map_err(|error| {
            let sent = if refused(&error) {
                Sent::Refused
            } else {
                Sent::Lost
            };
            report("publicar un panel", error);
            sent
        })
}

/// Borra un mensaje del bot. `true` si ya no está.
pub async fn unpublish(http: &Http, channel: u64, message: u64) -> bool {
    let (channel, message) = (ChannelId::new(channel), MessageId::new(message));
    let request = http.delete_message(channel, message, Some("Panel reemplazado"));
    match limited(request).await {
        Ok(()) => true,
        Err(error) => {
            let gone = matches!(&error, serenity::Error::Http(http)
                if http.status_code() == Some(serenity::all::StatusCode::NOT_FOUND));
            if !gone {
                report("borrar un panel", error);
            }
            gone
        }
    }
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

    /// Datos frescos, si quien da la orden conserva su permiso.
    async fn scene(&self) -> serenity::Result<Result<Scene, &'static str>> {
        let Some(scene) = Scene::new(self.http, self.guild, self.command).await? else {
            return Ok(Err(INCOMPLETE));
        };
        Ok(
            if permissions(&scene.guild, None, &scene.actor).manage_roles() {
                Ok(scene)
            } else {
                Err(NOT_ALLOWED)
            },
        )
    }

    async fn publish(
        &self,
        look: Look,
        text: String,
        chosen: Vec<RoleId>,
    ) -> serenity::Result<String> {
        let Ok(_desk) = self.store.desk.try_lock() else {
            return Ok(WORKING.into());
        };
        let scene = match self.scene().await? {
            Ok(scene) => scene,
            Err(text) => return Ok(text.into()),
        };
        let mut offered = Vec::new();
        for role in &chosen {
            match offerable(&scene, *role) {
                Ok(role) => offered.push(role),
                Err(reason) => return Ok(format!("<@&{role}>: {reason}")),
            }
        }
        let channel = self.command.channel_id;
        if let Some(reason) = publishable(self.http, &scene, channel).await? {
            return Ok(reason);
        }
        // Se anota antes de publicar: un botón sin panel guardado no haría nada.
        let ids = chosen.iter().map(|role| role.get()).collect();
        let added = self.store.change(|book| {
            let id = book.catalog.add(look, channel.get(), text.clone(), ids)?;
            book.catalog
                .panel(id)
                .cloned()
                .ok_or(catalog::Error::Unknown)
        });
        let panel = match added.await {
            Ok(Ok(panel)) => panel,
            Ok(Err(error)) => return Ok(refusal(error)),
            Err(error) => return Ok(error.into()),
        };
        let id = panel.id;
        let sent = publish(self.http, channel, &text, components(&panel, &offered)).await;
        Ok(match sent {
            Ok(message) => {
                let message = message.id.get();
                let saved = self
                    .place()
                    .settle(|book| book.catalog.published(id, message))
                    .await;
                format!(
                    "Publiqué el panel `{id}`.{saved} Podés cambiarlo con `/roles editar`, limitarlo con `/roles maximo` y quitarlo con `/roles eliminar`."
                )
            }
            Err(Sent::Refused) => {
                let saved = self
                    .place()
                    .settle(|book| book.catalog.remove(id).is_some())
                    .await;
                format!(
                    "Discord no me dejó publicar el panel. Revisá mis permisos en este canal.{saved}"
                )
            }
            Err(_) => format!(
                "Discord no confirmó la publicación. Mirá el canal. Si el panel `{id}` apareció, ya funciona. Si no, borralo con `/roles eliminar`."
            ),
        })
    }

    async fn edit(
        &self,
        id: u32,
        text: Option<String>,
        chosen: Vec<RoleId>,
    ) -> serenity::Result<String> {
        let Ok(_desk) = self.store.desk.try_lock() else {
            return Ok(WORKING.into());
        };
        let Some(old) = self.store.read(|b| b.catalog.panel(id).cloned()).await else {
            return Ok(UNKNOWN_PANEL.into());
        };
        let Some(message) = old.message else {
            return Ok("Discord no confirmó dónde quedó ese panel. Si está publicado, pulsá uno de sus botones y volvé a intentarlo. Si no, borralo con `/roles eliminar`.".into());
        };
        let scene = match self.scene().await? {
            Ok(scene) => scene,
            Err(text) => return Ok(text.into()),
        };
        // Sin una lista nueva quedan los mismos roles, y también se revisan.
        let chosen: Vec<_> = if chosen.is_empty() {
            old.roles.iter().map(|id| RoleId::new(*id)).collect()
        } else {
            chosen
        };
        let mut offered = Vec::new();
        for role in &chosen {
            match offerable(&scene, *role) {
                Ok(role) => offered.push(role),
                Err(reason) => {
                    return Ok(format!("<@&{role}>: {reason} Elegí otra lista de roles."));
                }
            }
        }
        let channel = ChannelId::new(old.channel);
        if let Some(reason) = publishable(self.http, &scene, channel).await? {
            return Ok(reason);
        }
        let ids = chosen.iter().map(|role| role.get()).collect();
        let changed = self.store.change(|book| {
            book.catalog.redraw(id, text, Some(ids))?;
            book.catalog
                .panel(id)
                .cloned()
                .ok_or(catalog::Error::Unknown)
        });
        let panel = match changed.await {
            Ok(Ok(panel)) => panel,
            Ok(Err(error)) => return Ok(refusal(error)),
            Err(error) => return Ok(error.into()),
        };
        let edit = EditMessage::new()
            .content(&panel.text)
            .allowed_mentions(CreateAllowedMentions::new())
            .components(components(&panel, &offered));
        let request = channel.edit_message(self.http, MessageId::new(message), edit);
        Ok(match limited(request).await {
            Ok(_) => {
                format!(
                    "Actualicé el panel `{id}`. Los botones de la versión anterior ya no valen."
                )
            }
            Err(error) if refused(&error) => {
                report("editar un panel", error);
                let version = panel.version;
                let saved = self
                    .place()
                    .settle(|book| book.catalog.revert(old, version))
                    .await;
                format!(
                    "Discord no me dejó editar el mensaje. El panel sigue como estaba.{saved} Si borraste el mensaje, usá `/roles eliminar` y publicá otro."
                )
            }
            Err(error) => {
                report("editar un panel", error);
                format!(
                    "Discord no confirmó el cambio. Si el mensaje no se actualizó, sus botones no van a funcionar hasta que repitas `/roles editar panel:{id}`."
                )
            }
        })
    }

    /// Borra un panel. Sus botones dejan de valer aunque el mensaje no se pueda borrar.
    async fn remove(&self, id: u32) -> serenity::Result<String> {
        let Ok(_desk) = self.store.desk.try_lock() else {
            return Ok(WORKING.into());
        };
        if let Err(text) = self.scene().await? {
            return Ok(text.into());
        }
        let panel = match self.store.change(|book| book.catalog.remove(id)).await {
            Ok(Some(panel)) => panel,
            Ok(None) => return Ok(UNKNOWN_PANEL.into()),
            Err(error) => return Ok(error.into()),
        };
        let gone = match panel.message {
            Some(message) => unpublish(self.http, panel.channel, message).await,
            None => false,
        };
        Ok(if gone {
            format!("Borré el panel `{id}`. Nadie perdió los roles que ya tenía.")
        } else {
            format!(
                "El panel `{id}` ya no funciona, pero no pude borrar el mensaje en <#{}>. Borralo a mano. Nadie perdió los roles que ya tenía.",
                panel.channel
            )
        })
    }

    async fn panels(&self, page: usize) -> String {
        let read = self.store.read(|book| book.catalog.parts().panels.to_vec());
        let lines: Vec<_> = read
            .await
            .iter()
            .map(|panel| {
                let place = match panel.message {
                    Some(message) => {
                        format!("[mensaje](<{}>)", link(self.guild, panel.channel, message))
                    }
                    None => "⚠️ publicación sin confirmar".into(),
                };
                let max = panel
                    .max
                    .map_or(String::new(), |max| format!(" · máximo {max}"));
                format!(
                    "`{}` · <#{}> · {place} · {} roles{max}",
                    panel.id,
                    panel.channel,
                    panel.roles.len()
                )
            })
            .collect();
        if lines.is_empty() {
            return "No hay paneles publicados con `/roles`. Los de `/panel-roles` se quitan borrando su mensaje.".into();
        }
        let title = format!(
            "**Paneles: {}**\nPara borrar uno usá `/roles eliminar panel:número`.",
            lines.len()
        );
        paged(&title, &lines, 5, page, "/roles eliminar")
    }

    /// Cambia las reglas después de comprobar que la persona pueda manejar cada rol.
    async fn rule(
        &self,
        check: Check<'_>,
        edit: impl FnOnce(&mut catalog::Catalog) -> Result<(), catalog::Error>,
        done: &str,
    ) -> serenity::Result<String> {
        let scene = match self.scene().await? {
            Ok(scene) => scene,
            Err(text) => return Ok(text.into()),
        };
        for role in check.offered {
            if let Err(reason) = offerable(&scene, *role) {
                return Ok(format!("<@&{role}>: {reason}"));
            }
        }
        if let Some(Err(reason)) = check.freed.map(|role| manageable(&scene, role)) {
            return Ok(reason.into());
        }
        if let Some(role) = check.needed
            && (role.get() == self.guild.get() || !scene.guild.roles.contains_key(&role))
        {
            return Ok("Elegí un rol que exista y que no sea @everyone.".into());
        }
        let changed = self.store.change(|book| edit(&mut book.catalog)).await;
        Ok(match changed {
            Ok(Ok(())) => done.into(),
            Ok(Err(error)) => refusal(error),
            Err(error) => error.into(),
        })
    }

    async fn groups(&self, page: usize) -> String {
        let read = self.store.read(|book| book.catalog.parts().groups.to_vec());
        let lines: Vec<_> = read
            .await
            .iter()
            .map(|group| {
                let roles: Vec<_> = group.iter().map(|role| format!("<@&{role}>")).collect();
                format!("• {}", roles.join(" · "))
            })
            .collect();
        if lines.is_empty() {
            return "No hay roles incompatibles. Elegí dos o más con `/roles exclusivos` para que cada persona tenga uno solo.".into();
        }
        let title = "**Roles incompatibles**\nDe cada grupo se puede tener uno solo.";
        paged(title, &lines, 3, page, "/roles exclusivos")
    }

    async fn needs(&self, page: usize) -> String {
        let read = self.store.read(|book| book.catalog.parts().needs.to_vec());
        let lines: Vec<_> = read
            .await
            .iter()
            .map(|(role, needed)| format!("• <@&{role}> pide tener <@&{needed}>"))
            .collect();
        if lines.is_empty() {
            return "Ningún rol pide otro. Usá `/roles requisitos` con `rol` y `pide`.".into();
        }
        let title = "**Requisitos**\nSe comprueban al elegir un rol en un panel.";
        paged(title, &lines, 10, page, "/roles requisitos")
    }

    async fn limit(&self, id: u32, max: Option<u8>) -> serenity::Result<String> {
        let done = match max {
            Some(max) => format!(
                "Listo. Cada persona puede tener hasta {max} roles del panel `{id}`. No le quité roles a nadie."
            ),
            None => format!("Listo. El panel `{id}` ya no tiene un máximo."),
        };
        self.rule(Check::default(), |catalog| catalog.limit(id, max), &done)
            .await
    }

    async fn lend(&self, person: UserId, role: RoleId, minutes: i64) -> serenity::Result<String> {
        let place = self.place();
        let Some(mut turn) = self.store.turn(person) else {
            return Ok(BUSY.into());
        };
        let scene = match self.scene().await? {
            Ok(scene) => scene,
            Err(text) => return Ok(text.into()),
        };
        if let Err(reason) = offerable(&scene, role) {
            return Ok(reason.into());
        }
        let Some(target) = member(self.http, self.guild, person).await? else {
            return Ok("Esa persona no está en el servidor.".into());
        };
        if target.user.bot {
            return Ok("No entrego roles temporales a bots.".into());
        }
        if target.pending {
            return Ok(
                "Esa persona todavía no aceptó las reglas en Discord. No le di el rol.".into(),
            );
        }
        place.forget_previous(&target).await;
        if target.roles.contains(&role) {
            return Ok(format!(
                "<@{person}> ya tiene <@&{role}>. No le pongo vencimiento a un rol que no entregué yo en este momento. Si ya era temporal, usá `/roles renovar`."
            ));
        }
        let order = Order {
            event: self.command.id.get(),
            person: person.get(),
            role: role.get(),
            author: self.command.user.id.get(),
            at: self.now,
            due: self.now.saturating_add(minutes * 60),
        };
        let held: Vec<_> = target.roles.iter().map(|role| role.get()).collect();
        // Los datos son recientes: sin el rol, un plazo confirmado ya había terminado.
        let reserved = self.store.change(|book| {
            if let Some(rival) = book.catalog.rivals(role.get()).find(|r| held.contains(r)) {
                return Err(format!(
                    "<@{person}> tiene <@&{rival}>, que es incompatible. No hice ningún cambio."
                ));
            }
            let settled = book
                .loans
                .watching(person.get(), role.get())
                .is_some_and(|loan| matches!(loan.stage, Stage::Active | Stage::Review(_)));
            if settled {
                book.loans.removed(person.get(), role.get(), self.now);
            }
            book.loans.reserve(order).map_err(|error| match error {
                loans::Error::Clock => {
                    "La hora del equipo del bot es incorrecta. No hice la acción.".into()
                }
                loans::Error::Repeated(id) => {
                    format!("Ese pedido ya creó la tarea `{id}`. No repetí la acción.")
                }
                loans::Error::Taken(id) => format!(
                    "Ya existe la tarea `{id}` para esa persona y ese rol. Consultala con `/roles vencer`."
                ),
                loans::Error::Full => {
                    format!("Ya hay {MAX_LOANS} roles temporales, el máximo.")
                }
                loans::Error::Invalid | loans::Error::Corrupt => INVALID.into(),
            })
        });
        let task = match reserved.await {
            Ok(Ok(task)) => task,
            Ok(Err(text)) => return Ok(text),
            Err(error) => return Ok(error.into()),
        };
        let audit = format!("Rol temporal pedido por {}, tarea {task}", order.author);
        let (stage, text) = match place.give(&mut turn, person, role, &audit).await {
            Sent::Done => (
                Stage::Active,
                format!(
                    "Le di <@&{role}> a <@{person}> hasta <t:{}:f>. Tarea `{task}`.",
                    order.due
                ),
            ),
            Sent::Refused => (
                Stage::Closed(End::Rejected),
                "Discord no me dejó dar ese rol. Revisá mis permisos y que mi rol esté por encima."
                    .into(),
            ),
            Sent::Lost => (
                Stage::Unconfirmed,
                format!(
                    "Discord no confirmó la entrega. Voy a comprobarla en un minuto. Tarea `{task}`. Consultala con `/roles vencer`."
                ),
            ),
        };
        let saved = place
            .settle(|book| book.loans.advance(task, stage, self.now))
            .await;
        Ok(text + saved)
    }

    /// Tarea abierta y datos frescos, si quien da la orden puede manejar ese rol.
    async fn task(&self, id: u32) -> serenity::Result<Result<(Loan, Scene), &'static str>> {
        let found = self.store.read(|book| book.loans.find(id).copied()).await;
        let Some(loan) = found.filter(|loan| loan.stage.open()) else {
            return Ok(Err(UNKNOWN_TASK));
        };
        let scene = match self.scene().await? {
            Ok(scene) => scene,
            Err(text) => return Ok(Err(text)),
        };
        Ok(match manageable(&scene, RoleId::new(loan.order.role)) {
            Ok(()) => Ok((loan, scene)),
            Err(text) => Err(text),
        })
    }

    async fn renew(&self, id: u32, minutes: i64) -> serenity::Result<String> {
        let (loan, scene) = match self.task(id).await? {
            Ok(found) => found,
            Err(text) => return Ok(text.into()),
        };
        let role = RoleId::new(loan.order.role);
        if let Err(reason) = offerable(&scene, role) {
            return Ok(reason.into());
        }
        let extended = self
            .store
            .change(|book| book.loans.extend(id, minutes * 60, self.now));
        Ok(match extended.await {
            Ok(Some(due)) => format!(
                "Listo. <@{}> conserva <@&{role}> hasta <t:{due}:f>.",
                loan.order.person
            ),
            Ok(None) => "No pude extender esa tarea. Tiene que estar vigente y no puede pasar de 90 días desde hoy.".into(),
            Err(error) => error.into(),
        })
    }

    async fn finish(&self, id: u32, keep: bool) -> serenity::Result<String> {
        let loan = match self.task(id).await? {
            Ok((loan, _)) => loan,
            Err(text) => return Ok(text.into()),
        };
        let (person, role) = (loan.order.person, loan.order.role);
        if keep {
            let kept = self
                .store
                .change(|book| book.loans.advance(id, Stage::Closed(End::Kept), self.now));
            return Ok(match kept.await {
                Ok(true) => format!(
                    "Cerré la tarea `{id}`. <@{person}> conserva <@&{role}> sin vencimiento."
                ),
                Ok(false) => UNKNOWN_TASK.into(),
                Err(error) => error.into(),
            });
        }
        Ok(match self.place().finish(id, true).await {
            Finished::Moved(Stage::Closed(End::Taken)) => {
                format!("Le quité <@&{role}> a <@{person}>. Cerré la tarea `{id}`.")
            }
            Finished::Moved(Stage::Closed(_)) => {
                format!("<@{person}> no tiene ese rol. Cerré la tarea `{id}`.")
            }
            Finished::Moved(Stage::Review(Why::Refused)) => {
                "Discord no me dejó quitar el rol. Revisá mis permisos y que mi rol esté por encima. Voy a reintentarlo cada hora.".into()
            }
            Finished::Moved(Stage::Review(Why::Doubtful)) | Finished::Stays(_) => format!(
                "No puedo saber si ese rol lo entregué yo, así que no lo quito. Quitalo a mano si corresponde, o repetí el comando con `conservar` en verdadero para cerrar la tarea `{id}`."
            ),
            Finished::Moved(_) | Finished::Unknown => UNKNOWN_TASK.into(),
            Finished::Busy => BUSY.into(),
            Finished::Gone => {
                "Esa persona no está en el servidor o volvió a entrar. Cerré la tarea.".into()
            }
            Finished::Lost => {
                "Discord no respondió. Si no se llegó a quitar, voy a reintentarlo cuando venza la tarea. Consultá `/roles vencer`.".into()
            }
            Finished::Unsaved(error) => error.into(),
        })
    }

    async fn tasks(&self, page: usize) -> String {
        let open = self.store.read(|book| book.loans.open()).await;
        if open.is_empty() {
            return "No hay roles temporales vigentes. Entregá uno con `/roles temporal`.".into();
        }
        let lines: Vec<_> = open.iter().map(row).collect();
        let title = format!(
            "**Roles temporales: {}**\nPara terminar uno antes usá `/roles vencer tarea:número`.",
            lines.len()
        );
        paged(&title, &lines, 5, page, "/roles vencer")
    }

    /// Miembros del servidor, hasta el máximo. `true` si faltan.
    async fn members(&self) -> serenity::Result<(Vec<Member>, bool)> {
        let mut all: Vec<Member> = Vec::new();
        for _ in 0..PAGES {
            let after = all.last().map(|member| member.user.id.get());
            let request = self.http.get_guild_members(self.guild, Some(PAGE), after);
            let page = limited(request).await?;
            let last = (page.len() as u64) < PAGE;
            all.extend(page);
            if last {
                return Ok((all, false));
            }
        }
        Ok((all, true))
    }

    async fn preview(
        &self,
        change: Change,
        role: RoleId,
        having: RoleId,
    ) -> serenity::Result<String> {
        let scene = match self.scene().await? {
            Ok(scene) => scene,
            Err(text) => return Ok(text.into()),
        };
        if let Err(reason) = batchable(&scene, role, having) {
            return Ok(reason.into());
        }
        let (members, partial) = match self.members().await {
            Ok(found) => found,
            Err(error) if refused(&error) => {
                report("consultar los miembros", error);
                return Ok(NO_INTENT.into());
            }
            Err(error) => return Err(error),
        };
        let rivals: Vec<_> = self
            .store
            .read(|book| book.catalog.rivals(role.get()).collect())
            .await;
        let mut people = Vec::new();
        let (mut clashing, mut waiting) = (0, 0);
        for member in members {
            match fits(&member, change, role, having, &rivals) {
                Fit::Yes => people.push(member.user.id),
                Fit::Clash => clashing += 1,
                Fit::Screening => waiting += 1,
                Fit::No => {}
            }
        }
        let total = people.len();
        if total == 0 {
            let mut text = "Ese cambio no alcanza a nadie.".to_owned();
            if clashing > 0 {
                text.push_str(&format!(" {clashing} tienen un rol incompatible."));
            }
            return Ok(text);
        }
        people.truncate(MAX_BATCH);
        let shown: Vec<_> = people
            .iter()
            .take(10)
            .map(|person| format!("<@{person}>"))
            .collect();
        let verb = match change {
            Change::Give => "dar",
            Change::Take => "quitar",
        };
        let mut text = format!(
            "**Vista previa. Todavía no cambié nada.**\nVoy a {verb} <@&{role}> a {} personas que tienen <@&{having}>.\n{}",
            people.len(),
            shown.join(" ")
        );
        if people.len() > shown.len() {
            text.push_str(&format!(" y {} más.", people.len() - shown.len()));
        }
        if total > people.len() {
            text.push_str(&format!(
                "\nHay {total} en total. Cada orden alcanza a {MAX_BATCH}. Después repetí el comando para seguir."
            ));
        }
        if clashing > 0 {
            text.push_str(&format!(
                "\nNo incluí a {clashing} que tienen un rol incompatible."
            ));
        }
        if waiting > 0 {
            text.push_str(&format!(
                "\nNo incluí a {waiting} que no aceptaron las reglas en Discord."
            ));
        }
        if partial {
            text.push_str(&format!(
                "\n⚠️ Solo revisé los primeros {} miembros.",
                PAGES as u64 * PAGE
            ));
        }
        text.push_str("\nPara aplicarlo exactamente a esas personas, repetí el comando con `confirmar` en verdadero antes de dos minutos.");
        let plan = Plan {
            event: self.command.id.get(),
            change,
            role,
            having,
            people,
            seen: Instant::now(),
        };
        self.store.previews.keep(self.command.user.id, plan);
        Ok(text)
    }

    async fn apply(
        &self,
        change: Change,
        role: RoleId,
        having: RoleId,
    ) -> serenity::Result<String> {
        let Ok(_desk) = self.store.desk.try_lock() else {
            return Ok(WORKING.into());
        };
        let user = self.command.user.id;
        let event = self.command.id.get();
        let plan = self
            .store
            .previews
            .take(user, event, (change, role, having));
        let Some(plan) = plan else {
            return Ok(EXPIRED.into());
        };
        let place = self.place();
        let started = Instant::now();
        let audit = format!("Cambio en lote pedido por {user}");
        let (mut done, mut skipped, mut busy) = (0, 0, 0);
        let (mut rejected, mut lost, mut tried) = (0, 0, 0);
        let mut stopped = None;
        for (index, person) in plan.people.iter().copied().enumerate() {
            if index % RECHECK == 0 {
                // Quien dio la orden o el rol pudieron cambiar durante el lote.
                let reason = match self.scene().await {
                    Ok(Ok(scene)) => batchable(&scene, role, having).err(),
                    Ok(Err(reason)) => Some(reason),
                    Err(error) => {
                        report("comprobar un lote", error);
                        Some("Discord no respondió al volver a comprobar los permisos.")
                    }
                };
                if reason.is_some() {
                    stopped = reason;
                    break;
                }
            }
            if started.elapsed() > BATCH_LIMIT {
                stopped = Some("Se agotó el tiempo de la orden.");
                break;
            }
            tried += 1;
            let Some(mut turn) = self.store.turn(person) else {
                busy += 1;
                continue;
            };
            let sent = match member(self.http, self.guild, person).await {
                Ok(Some(found)) => {
                    let (rivals, watched) = self
                        .store
                        .read(|book| {
                            let rivals: Vec<_> = book.catalog.rivals(role.get()).collect();
                            let watched = book.loans.watching(person.get(), role.get());
                            (rivals, watched.is_some())
                        })
                        .await;
                    // Con un plazo sin cerrar, un rol permanente terminaría quitándose.
                    let unsettled = change == Change::Give && watched;
                    if unsettled || fits(&found, change, role, having, &rivals) != Fit::Yes {
                        skipped += 1;
                        continue;
                    }
                    match change {
                        Change::Give => place.give(&mut turn, person, role, &audit).await,
                        Change::Take => place.take(&mut turn, person, role, &audit).await,
                    }
                }
                Ok(None) => {
                    skipped += 1;
                    continue;
                }
                Err(error) => {
                    report("consultar a una persona", error);
                    Sent::Lost
                }
            };
            match sent {
                Sent::Done => done += 1,
                Sent::Refused => rejected += 1,
                Sent::Lost => lost += 1,
            }
            if lost == MAX_FAILURES || rejected == MAX_FAILURES {
                stopped = Some("Discord falló varias veces.");
                break;
            }
        }
        let verb = match change {
            Change::Give => "Di",
            Change::Take => "Quité",
        };
        let mut text = format!(
            "**Resultado del lote**\n{verb} <@&{role}> a {done} de {} personas.",
            plan.people.len()
        );
        for (count, what) in [
            (skipped, "ya no cumplían las condiciones"),
            (busy, "tenían otra operación en curso"),
            (rejected, "no me dejó cambiarlas Discord"),
            (lost, "quedaron sin confirmar"),
            (plan.people.len() - tried, "no llegué a intentarlas"),
        ] {
            if count > 0 {
                text.push_str(&format!("\n• {count}: {what}."));
            }
        }
        if let Some(reason) = stopped {
            text.push_str(&format!("\nMe detuve antes de terminar. {reason}"));
        }
        if done < plan.people.len() {
            text.push_str("\nRepetí el comando sin `confirmar` para ver a quiénes les falta.");
        }
        Ok(text)
    }
}

/// Rol que se puede ofrecer ahora, con los datos de quien da la orden y del bot.
pub fn offerable(scene: &Scene, role: RoleId) -> Result<&Role, &'static str> {
    let actor = (scene.actor.user.id, scene.actor.roles.as_slice());
    roles::offerable(&scene.guild, role, actor, &scene.bot.roles)?;
    roles::deliverable(&scene.guild, role, &scene.bot)
}

/// Quitar una regla o un plazo no exige que el rol todavía se pueda repartir. Si ya no existe,
/// no afecta a nadie.
fn manageable(scene: &Scene, role: RoleId) -> Result<(), &'static str> {
    match scene.guild.roles.get(&role) {
        Some(role) if !above(&scene.guild, &scene.actor, role) => {
            Err("Ese rol no está por debajo del tuyo. No hice la acción.")
        }
        _ => Ok(()),
    }
}

fn batchable(scene: &Scene, role: RoleId, having: RoleId) -> Result<(), &'static str> {
    let guild: &PartialGuild = &scene.guild;
    if having.get() == guild.id.get() || !guild.roles.contains_key(&having) {
        return Err("Elegí un rol que exista y que no sea @everyone para saber a quiénes alcanza.");
    }
    offerable(scene, role).map(drop)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Fit {
    Yes,
    No,
    /// Tiene un rol incompatible.
    Clash,
    /// No aceptó las reglas en Discord.
    Screening,
}

fn fits(member: &Member, change: Change, role: RoleId, having: RoleId, rivals: &[u64]) -> Fit {
    let holds = member.roles.contains(&role);
    let wanted = match change {
        Change::Give => !holds,
        Change::Take => holds,
    };
    if member.user.bot || !member.roles.contains(&having) || !wanted {
        return Fit::No;
    }
    if change == Change::Take {
        return Fit::Yes;
    }
    if member.pending {
        return Fit::Screening;
    }
    if member.roles.iter().any(|own| rivals.contains(&own.get())) {
        return Fit::Clash;
    }
    Fit::Yes
}

fn role_name(number: usize) -> String {
    format!("rol{number}")
}

pub fn options() -> Vec<CreateCommandOption> {
    use CommandOptionType::{Boolean, Integer, Role, String, SubCommand, User};
    let sub = |name: &str, text: &str| CreateCommandOption::new(SubCommand, name, text);
    let text = || {
        CreateCommandOption::new(
            String,
            "texto",
            "Mensaje del panel. Usá \\n para saltar de línea.",
        )
        .max_length(MAX_TEXT)
    };
    let with_roles = |mut option: CreateCommandOption, required: usize| {
        for number in 1..=MAX_ROLES {
            option = option.add_sub_option(
                CreateCommandOption::new(Role, role_name(number), "Rol sin permisos especiales.")
                    .required(number <= required),
            );
        }
        option
    };
    let number = |name: &str, text: &str| CreateCommandOption::new(Integer, name, text);
    let page = || number("pagina", "Página de la lista.").min_int_value(1);
    let panel = || number("panel", "Número del panel.").min_int_value(1);
    let task = || number("tarea", "Número de la tarea.").min_int_value(1);
    let term = |text: &str| with_choices(number("tiempo", text).required(true), TERMS);
    vec![
        with_roles(
            sub("panel", "Publicá en este canal botones para elegir roles.")
                .add_sub_option(text().required(true)),
            1,
        ),
        with_roles(
            sub("menu", "Publicá en este canal una lista para elegir roles.")
                .add_sub_option(text().required(true)),
            1,
        ),
        with_roles(
            sub(
                "editar",
                "Cambiá el texto o los roles de un panel publicado.",
            )
            .add_sub_option(panel().required(true))
            .add_sub_option(text()),
            0,
        ),
        sub("eliminar", "Consultá los paneles o borrá uno.")
            .add_sub_option(panel())
            .add_sub_option(page()),
        with_roles(
            sub(
                "exclusivos",
                "Elegí roles que nadie puede tener juntos, o consultalos.",
            ),
            0,
        )
        .add_sub_option(CreateCommandOption::new(
            Role,
            "quitar",
            "Deshacé el grupo que incluye este rol.",
        ))
        .add_sub_option(page()),
        sub(
            "requisitos",
            "Pedí tener un rol antes de elegir otro, o consultalos.",
        )
        .add_sub_option(CreateCommandOption::new(
            Role,
            "rol",
            "Rol que se elige. Solo, le quita el requisito.",
        ))
        .add_sub_option(CreateCommandOption::new(
            Role,
            "pide",
            "Rol que hay que tener antes.",
        ))
        .add_sub_option(page()),
        sub(
            "maximo",
            "Limitá cuántos roles de un panel puede tener cada persona.",
        )
        .add_sub_option(panel().required(true))
        .add_sub_option(
            number("cantidad", "Máximo de roles. Con 0 no hay límite.")
                .required(true)
                .min_int_value(0)
                .max_int_value(MAX_ROLES as u64),
        ),
        sub("temporal", "Dale a una persona un rol con vencimiento.")
            .add_sub_option(
                CreateCommandOption::new(User, "persona", "Quién recibe el rol.").required(true),
            )
            .add_sub_option(
                CreateCommandOption::new(Role, "rol", "Rol sin permisos especiales.")
                    .required(true),
            )
            .add_sub_option(term("Cuánto dura. Después lo quito.")),
        sub("renovar", "Extendé un rol temporal vigente.")
            .add_sub_option(task().required(true))
            .add_sub_option(term("Cuánto sumar al vencimiento actual.")),
        sub(
            "vencer",
            "Consultá los roles temporales o terminá uno antes.",
        )
        .add_sub_option(task())
        .add_sub_option(CreateCommandOption::new(
            Boolean,
            "conservar",
            "Verdadero para cerrar la tarea sin quitar el rol.",
        ))
        .add_sub_option(page()),
        sub(
            "lote",
            "Dá o quitá un rol a quienes tengan otro. Primero muestra a quiénes.",
        )
        .add_sub_option(
            CreateCommandOption::new(String, "accion", "Qué hacer con el rol.")
                .required(true)
                .add_string_choice("Dar", "dar")
                .add_string_choice("Quitar", "quitar"),
        )
        .add_sub_option(
            CreateCommandOption::new(Role, "rol", "Rol que se da o se quita.").required(true),
        )
        .add_sub_option(
            CreateCommandOption::new(Role, "tienen", "Alcanza a quienes tengan este rol.")
                .required(true),
        )
        .add_sub_option(CreateCommandOption::new(
            Boolean,
            "confirmar",
            "Verdadero para aplicar la vista previa.",
        )),
    ]
}

/// Solo lo que se sabe que no entrega ni publica nada sigue disponible durante una pausa.
pub fn starts(command: &CommandInteraction) -> bool {
    // Sin acción se consulta el permiso general. El manejador rechaza el pedido vacío.
    if command.data.options.is_empty() {
        return false;
    }
    let Some((action, mut args)) = Args::of(command) else {
        return true;
    };
    match action {
        "eliminar" | "vencer" => false,
        // Consultar es el mismo comando, sin nada que cambiar.
        "exclusivos" | "requisitos" => {
            args.number("pagina");
            args.finish().is_none()
        }
        _ => true,
    }
}

fn chosen(args: &mut Args) -> Vec<RoleId> {
    (1..=MAX_ROLES)
        .filter_map(|number| args.role(&role_name(number)))
        .collect()
}

fn positive(args: &mut Args, name: &str) -> Option<Option<u32>> {
    match args.number(name) {
        Some(number) => Some(Some(u32::try_from(number).ok().filter(|n| *n > 0)?)),
        None => Some(None),
    }
}

fn page(args: &mut Args) -> Option<usize> {
    let page = positive(args, "pagina")?;
    usize::try_from(page.unwrap_or(1)).ok()
}

/// Lee y valida la orden completa antes de consultar a Discord. `None` si algo no corresponde.
async fn attend(desk: &Desk<'_>) -> Option<serenity::Result<String>> {
    let (action, mut args) = Args::of(desk.command)?;
    let term = |args: &mut Args| {
        let minutes = args.number("tiempo")?;
        offered(TERMS, minutes).then_some(minutes)
    };
    Some(match action {
        "panel" | "menu" => {
            let text = configure::text(args.text("texto")?)?;
            let roles = chosen(&mut args);
            args.finish()?;
            if roles.is_empty() {
                return None;
            }
            let look = if action == "menu" {
                Look::Menu
            } else {
                Look::Buttons
            };
            desk.publish(look, text, roles).await
        }
        "editar" => {
            let panel = positive(&mut args, "panel")??;
            let text = match args.text("texto") {
                Some(text) => Some(configure::text(text)?),
                None => None,
            };
            let roles = chosen(&mut args);
            args.finish()?;
            desk.edit(panel, text, roles).await
        }
        "eliminar" => {
            let panel = positive(&mut args, "panel")?;
            let page = page(&mut args)?;
            args.finish()?;
            match panel {
                Some(panel) => desk.remove(panel).await,
                None => Ok(desk.panels(page).await),
            }
        }
        "exclusivos" => {
            let roles = chosen(&mut args);
            let undo = args.role("quitar");
            let page = page(&mut args)?;
            args.finish()?;
            match undo {
                Some(_) if !roles.is_empty() => return None,
                Some(role) => {
                    let edit = |catalog: &mut catalog::Catalog| {
                        catalog.ungroup(role.get());
                        Ok(())
                    };
                    let done = "Listo. Ese rol ya no es incompatible con ninguno. No le cambié los roles a nadie.";
                    let check = Check {
                        freed: Some(role),
                        ..Check::default()
                    };
                    desk.rule(check, edit, done).await
                }
                None if roles.is_empty() => Ok(desk.groups(page).await),
                None => {
                    let ids = roles.iter().map(|role| role.get()).collect();
                    let done = "Listo. Al elegir uno, primero quito el otro. No le cambié los roles a quien ya tiene varios.";
                    let check = Check {
                        offered: &roles,
                        ..Check::default()
                    };
                    desk.rule(check, |catalog| catalog.group(ids), done).await
                }
            }
        }
        "requisitos" => {
            let role = args.role("rol");
            let needed = args.role("pide");
            let page = page(&mut args)?;
            args.finish()?;
            match (role, needed) {
                (Some(role), Some(needed)) => {
                    let edit =
                        |catalog: &mut catalog::Catalog| catalog.require(role.get(), needed.get());
                    let done = format!(
                        "Listo. Para elegir <@&{role}> en un panel hay que tener <@&{needed}>."
                    );
                    let check = Check {
                        offered: &[role],
                        needed: Some(needed),
                        freed: None,
                    };
                    desk.rule(check, edit, &done).await
                }
                (Some(role), None) => {
                    let edit = |catalog: &mut catalog::Catalog| {
                        catalog.free(role.get());
                        Ok(())
                    };
                    let check = Check {
                        freed: Some(role),
                        ..Check::default()
                    };
                    desk.rule(check, edit, "Listo. Ese rol ya no pide otro.")
                        .await
                }
                (None, Some(_)) => return None,
                (None, None) => Ok(desk.needs(page).await),
            }
        }
        "maximo" => {
            let panel = positive(&mut args, "panel")??;
            let amount = u8::try_from(args.number("cantidad")?).ok()?;
            args.finish()?;
            if usize::from(amount) > MAX_ROLES {
                return None;
            }
            desk.limit(panel, (amount > 0).then_some(amount)).await
        }
        "temporal" => {
            let person = args.person("persona")?;
            let role = args.role("rol")?;
            let minutes = term(&mut args)?;
            args.finish()?;
            desk.lend(person, role, minutes).await
        }
        "renovar" => {
            let task = positive(&mut args, "tarea")??;
            let minutes = term(&mut args)?;
            args.finish()?;
            desk.renew(task, minutes).await
        }
        "vencer" => {
            let task = positive(&mut args, "tarea")?;
            let keep = args.flag("conservar");
            let page = page(&mut args)?;
            args.finish()?;
            match task {
                Some(task) => desk.finish(task, keep.unwrap_or(false)).await,
                None if keep.is_some() => return None,
                None => Ok(desk.tasks(page).await),
            }
        }
        "lote" => {
            let change = match args.text("accion")? {
                "dar" => Change::Give,
                "quitar" => Change::Take,
                _ => return None,
            };
            let role = args.role("rol")?;
            let having = args.role("tienen")?;
            let confirm = args.flag("confirmar").unwrap_or(false);
            args.finish()?;
            if change == Change::Give && role == having {
                return Some(Ok("Elegí dos roles distintos.".into()));
            }
            if confirm {
                desk.apply(change, role, having).await
            } else {
                desk.preview(change, role, having).await
            }
        }
        _ => return None,
    })
}

pub async fn run(desk: &Desk<'_>) -> serenity::Result<String> {
    attend(desk).await.unwrap_or_else(|| Ok(INVALID.into()))
}
