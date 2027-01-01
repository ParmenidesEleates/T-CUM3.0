// SPDX-License-Identifier: AGPL-3.0-only
//! `/purga`: busca mensajes con un filtro, muestra qué borraría y borra solo ese conjunto. El
//! contenido se mira en memoria durante la orden. No se guarda ni se registra.
use bot_application::modules::Module;
use serde_json::Value;
use serenity::all::{
    ChannelId, ChannelType, CommandInteraction, CommandOptionType, CreateCommandOption,
    GetMessages, GuildId, Http, LightMethod, Message, MessageId, MessageType, Permissions, Request,
    Route, Timestamp, UserId,
};

use crate::{
    args::{Args, INVALID},
    channels::{INCOMPLETE, Scene, limited},
    diagnostic_checks::{Place, permissions, read_channel},
    history_store::HistoryStore,
    moderation::{self, MAX_AGE},
    previews::Previews,
    report,
    settings::Store,
};

#[cfg(test)]
mod tests;

/// Mensajes que se revisan como máximo, en páginas de `PAGE`.
const REVIEWED: usize = 500;
const PAGE: u8 = 100;
/// Mensajes que Discord admite en un borrado en lote.
const AMOUNT: std::ops::RangeInclusive<i64> = 1..=100;
/// Catorce días, en minutos. Discord no borra en lote lo anterior.
const MINUTES: i32 = 14 * 24 * 60;

/// Marcas de la aplicación. La segunda es la de las que están en menos de 100 servidores.
const MESSAGE_CONTENT: u64 = 1 << 18;
const MESSAGE_CONTENT_LIMITED: u64 = 1 << 19;

const NO_PREVIEW: &str = "No hay una vista previa tuya para confirmar en este canal, o ya pasaron 2 minutos. No borré nada. Pedila de nuevo con `/purga prever`.";
const NOT_ALLOWED: &str = "No borré nada. En este canal necesitás **Ver canal**, **Leer el historial de mensajes** y **Gestionar mensajes**.";
const BOT_LACKS: &str = "No borré nada. En este canal me hacen falta **Ver canal**, **Leer el historial de mensajes** y **Gestionar mensajes**.";
const NOT_HERE: &str =
    "`/purga` funciona en canales de texto, de anuncios y de voz. En un hilo usá `/limpiar`.";
const NO_CONTENT: &str = "No puedo buscar enlaces ni adjuntos, porque Discord no me entrega el contenido de los mensajes. No significa que no haya. Para usar esos dos filtros hay que activar **Message Content Intent** en el portal de Discord, en la aplicación → Bot. Los demás filtros funcionan igual.";
const UNKNOWN_CONTENT: &str = "No pude comprobar si Discord me entrega el contenido de los mensajes, así que no busqué enlaces ni adjuntos. Probá de nuevo o usá otro filtro.";
const PAUSED: &str = "La moderación quedó en pausa. No borré nada.";

/// Conjunto exacto que la persona vio.
pub struct Plan {
    messages: Vec<MessageId>,
    author: Option<UserId>,
}

/// Una vista previa por persona y canal.
pub type Plans = Previews<(UserId, ChannelId), Plan>;

pub struct Desk<'a> {
    pub http: &'a Http,
    pub command: &'a CommandInteraction,
    pub guild: GuildId,
    pub store: &'a Store,
    pub history: Option<&'a HistoryStore>,
    pub plans: &'a Plans,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Filter {
    author: Option<UserId>,
    bots: bool,
    links: bool,
    files: bool,
    /// Entre hace cuántos minutos. El segundo es el más reciente.
    span: Option<(i64, i64)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
    /// No cumple el filtro.
    Other,
    Chosen,
    Pinned,
    Old,
    /// Discord no deja borrarlo.
    System,
    /// Cumple lo demás, pero llegó sin datos para saber si tiene enlaces o adjuntos.
    Blank,
}

fn has_link(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    ["http://", "https://", "discord.gg/"]
        .iter()
        .any(|start| text.contains(start))
}

fn is_blank(message: &Message) -> bool {
    message.content.is_empty()
        && message.attachments.is_empty()
        && message.embeds.is_empty()
        && message.components.is_empty()
        && message.sticker_items.is_empty()
        && message.message_snapshots.is_empty()
        && message.poll.is_none()
}

impl Filter {
    fn reads_content(&self) -> bool {
        self.links || self.files
    }

    fn judge(&self, message: &Message, now: i64) -> Verdict {
        let sent = message.timestamp.unix_timestamp();
        let inside = self
            .span
            .is_none_or(|(from, to)| (now - from * 60..=now - to * 60).contains(&sent));
        let is_bot = message.author.bot || message.webhook_id.is_some();
        if self
            .author
            .is_some_and(|author| author != message.author.id)
            || (self.bots && !is_bot)
            || !inside
        {
            return Verdict::Other;
        }
        if self.reads_content() {
            let written = matches!(
                message.kind,
                MessageType::Regular
                    | MessageType::InlineReply
                    | MessageType::ChatInputCommand
                    | MessageType::ContextMenuCommand
            );
            if written && is_blank(message) {
                return Verdict::Blank;
            }
            if (self.links && !has_link(&message.content))
                || (self.files && message.attachments.is_empty())
            {
                return Verdict::Other;
            }
        }
        if message.pinned {
            Verdict::Pinned
        } else if sent <= now - MAX_AGE {
            Verdict::Old
        } else if message.kind == MessageType::ThreadStarterMessage {
            Verdict::System
        } else {
            Verdict::Chosen
        }
    }

    fn describe(&self) -> String {
        let mut parts = Vec::new();
        if let Some(author) = self.author {
            parts.push(format!("de <@{author}>"));
        }
        if self.bots {
            parts.push("de bots y webhooks".into());
        }
        if self.links {
            parts.push("con enlaces".into());
        }
        if self.files {
            parts.push("con adjuntos".into());
        }
        match self.span {
            Some((from, 0)) => parts.push(format!("de los últimos {from} min")),
            Some((from, to)) => parts.push(format!("de entre {from} y {to} min atrás")),
            None => {}
        }
        if parts.is_empty() {
            "todos".into()
        } else {
            parts.join(", ")
        }
    }
}

/// Mensajes anteriores a la orden, del más nuevo al más viejo. Deja de pedir páginas cuando `stop`
/// indica que ya alcanza.
pub async fn recent(
    http: &Http,
    command: &CommandInteraction,
    stop: impl Fn(&[Message]) -> bool,
) -> serenity::Result<Vec<Message>> {
    let mut before = MessageId::new(command.id.get());
    let mut found: Vec<Message> = Vec::new();
    while found.len() < REVIEWED {
        let page = GetMessages::new().before(before).limit(PAGE);
        let page = limited(command.channel_id.messages(http, page)).await?;
        let complete = page.len() < usize::from(PAGE);
        // Una página que no avanza se repetiría sin fin.
        let Some(oldest) = page.iter().map(|message| message.id).min() else {
            break;
        };
        if oldest >= before {
            break;
        }
        before = oldest;
        found.extend(page);
        if complete || stop(&found) {
            break;
        }
    }
    found.truncate(REVIEWED);
    Ok(found)
}

/// Discord entrega el contenido por HTTP solo si la aplicación lo tiene activado en el portal.
/// `None` si no se pudo saber.
async fn sees_content(http: &Http) -> Option<bool> {
    let request = Request::new(Route::Oauth2ApplicationCurrent, LightMethod::Get);
    match limited(http.fire::<Value>(request)).await {
        Ok(application) => {
            let flags = application.get("flags")?.as_u64()?;
            Some(flags & (MESSAGE_CONTENT | MESSAGE_CONTENT_LIMITED) != 0)
        }
        Err(error) => {
            report("consultar la aplicación", error);
            None
        }
    }
}

fn plural(count: usize) -> String {
    match count {
        1 => "1 mensaje".into(),
        count => format!("{count} mensajes"),
    }
}

impl Desk<'_> {
    /// Permisos actuales de la persona y del bot en este canal. `Some` es el impedimento.
    async fn obstacle(&self) -> serenity::Result<Option<&'static str>> {
        let (scene, place) = tokio::try_join!(
            Scene::new(self.http, self.guild, self.command),
            limited(read_channel(self.http, self.guild, self.command.channel_id)),
        )?;
        let Some(scene) = scene else {
            return Ok(Some(INCOMPLETE));
        };
        let Place::Read(channel) = place else {
            return Ok(Some(NOT_HERE));
        };
        if !matches!(
            channel.kind,
            ChannelType::Text | ChannelType::News | ChannelType::Voice
        ) {
            return Ok(Some(NOT_HERE));
        }
        let needed = Permissions::VIEW_CHANNEL
            | Permissions::READ_MESSAGE_HISTORY
            | Permissions::MANAGE_MESSAGES;
        let lacks = |member| !permissions(&scene.guild, Some(&channel), member).contains(needed);
        Ok(if lacks(&scene.actor) {
            Some(NOT_ALLOWED)
        } else if lacks(&scene.bot) {
            Some(BOT_LACKS)
        } else if !self.store.status().modules.enabled(Module::Moderation) {
            Some(PAUSED)
        } else {
            None
        })
    }

    fn key(&self) -> (UserId, ChannelId) {
        (self.command.user.id, self.command.channel_id)
    }

    async fn preview(&self, filter: Filter, amount: usize) -> serenity::Result<String> {
        let event = self.command.id.get();
        // Un intento nuevo, aunque falle, deja sin efecto la vista anterior.
        self.plans.take(&self.key(), event);
        if let Some(text) = self.obstacle().await? {
            return Ok(text.into());
        }
        if filter.reads_content() {
            match sees_content(self.http).await {
                Some(true) => {}
                Some(false) => return Ok(NO_CONTENT.into()),
                None => return Ok(UNKNOWN_CONTENT.into()),
            }
        }
        let now = Timestamp::now().unix_timestamp();
        let limit = filter
            .span
            .map_or(MAX_AGE, |(from, _)| MAX_AGE.min(from * 60));
        let found = recent(self.http, self.command, |found| {
            let chosen = found
                .iter()
                .filter(|message| filter.judge(message, now) == Verdict::Chosen);
            let reached = found
                .last()
                .is_some_and(|message| message.timestamp.unix_timestamp() < now - limit);
            reached || chosen.count() >= amount
        })
        .await?;
        let mut chosen: Vec<&Message> = Vec::new();
        let (mut pinned, mut old, mut system, mut blank) = (0, 0, 0, 0);
        let mut reviewed = 0;
        for message in &found {
            if chosen.len() == amount {
                break;
            }
            reviewed += 1;
            match filter.judge(message, now) {
                Verdict::Other => {}
                Verdict::Chosen => chosen.push(message),
                Verdict::Pinned => pinned += 1,
                Verdict::Old => old += 1,
                Verdict::System => system += 1,
                Verdict::Blank => blank += 1,
            }
        }
        let mut text = format!(
            "**Vista previa de la purga**\nFiltro · {}\nRevisé · {}\n",
            filter.describe(),
            plural(reviewed)
        );
        if let (Some(newest), Some(oldest)) = (chosen.first(), chosen.last()) {
            text.push_str(&format!(
                "Borraría · {}, entre <t:{}:f> y <t:{}:f>",
                plural(chosen.len()),
                oldest.timestamp.unix_timestamp(),
                newest.timestamp.unix_timestamp()
            ));
        } else {
            text.push_str("Borraría · ninguno");
        }
        let skipped: Vec<_> = [
            (pinned, "fijados"),
            (old, "con casi 14 días o más"),
            (system, "de sistema"),
            (blank, "sin datos para comprobar el filtro"),
        ]
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, why)| format!("{count} {why}"))
        .collect();
        if !skipped.is_empty() {
            text.push_str(&format!("\nDescarto · {}", skipped.join(", ")));
        }
        // Sin este aviso, «ninguno» parecería una búsqueda completa.
        let pending = found
            .last()
            .is_some_and(|message| message.timestamp.unix_timestamp() >= now - limit);
        if reviewed == REVIEWED && chosen.len() < amount && pending {
            text.push_str(&format!(
                "\nLlegué al máximo de {REVIEWED} mensajes. Puede haber otros más viejos que no revisé."
            ));
        }
        if chosen.is_empty() {
            text.push_str("\nNo hay nada para confirmar.");
            return Ok(text);
        }
        if chosen.len() == amount {
            text.push_str("\nLlegué a la cantidad pedida. Puede haber más.");
        }
        let plan = Plan {
            messages: chosen.iter().map(|message| message.id).collect(),
            author: filter.author,
        };
        if !self.plans.keep(self.key(), event, plan) {
            return Ok(
                "Ese pedido es anterior o repetido. Conservé la vista previa vigente.".into(),
            );
        }
        text.push_str("\nPara borrar exactamente estos, usá `/purga ejecutar` en este canal antes de 2 minutos. No se pueden recuperar.");
        Ok(text)
    }

    async fn execute(&self) -> serenity::Result<String> {
        let Some(plan) = self.plans.take(&self.key(), self.command.id.get()) else {
            return Ok(NO_PREVIEW.into());
        };
        if let Some(text) = self.obstacle().await? {
            return Ok(text.into());
        }
        moderation::erase(
            self.http,
            self.guild,
            self.command,
            self.history,
            plan.author,
            &plan.messages,
        )
        .await
    }

    /// Lee y valida la orden completa antes de consultar a Discord.
    async fn attend(&self) -> Option<serenity::Result<String>> {
        let (action, mut args) = Args::of(self.command)?;
        if action == "ejecutar" {
            args.finish()?;
            return Some(self.execute().await);
        }
        let mut filter = Filter::default();
        match action {
            "prever" => {
                filter.author = args.person("persona");
                filter.bots = args.flag("bots").unwrap_or(false);
                filter.links = args.flag("enlaces").unwrap_or(false);
                filter.files = args.flag("adjuntos").unwrap_or(false);
            }
            "bots" => filter.bots = true,
            "enlaces" => filter.links = true,
            "adjuntos" => filter.files = true,
            "autor" => filter.author = Some(args.person("persona")?),
            "intervalo" => {}
            _ => return None,
        }
        if matches!(action, "prever" | "intervalo") {
            let from = args.number("desde");
            let to = args.number("hasta");
            filter.span = match (from, to) {
                (None, None) if action == "prever" => None,
                (Some(from), to) => {
                    let to = to.unwrap_or(0);
                    if !(1..=i64::from(MINUTES)).contains(&from) || to < 0 {
                        return None;
                    }
                    if to >= from {
                        return Some(Ok("`desde` tiene que ser mayor que `hasta`. Por ejemplo, `desde:60 hasta:30` busca entre hace una hora y hace media hora. No borré nada.".into()));
                    }
                    Some((from, to))
                }
                (None, _) => {
                    return Some(Ok(
                        "Falta `desde`: hace cuántos minutos empieza el intervalo. No borré nada."
                            .into(),
                    ));
                }
            };
        }
        let amount = args.number("cantidad").unwrap_or(*AMOUNT.end());
        args.finish()?;
        if !AMOUNT.contains(&amount) {
            return None;
        }
        let amount = usize::try_from(amount).ok()?;
        Some(self.preview(filter, amount).await)
    }
}

pub async fn run(desk: &Desk<'_>) -> serenity::Result<String> {
    desk.attend().await.unwrap_or_else(|| Ok(INVALID.into()))
}

pub fn options() -> Vec<CreateCommandOption> {
    use CommandOptionType::{Boolean, Integer, SubCommand, User};
    let sub = |name: &str, text: &str| CreateCommandOption::new(SubCommand, name, text);
    let flag = |name: &str, text: &str| CreateCommandOption::new(Boolean, name, text);
    let amount = || {
        CreateCommandOption::new(
            Integer,
            "cantidad",
            "Cuántos mensajes como máximo. Si no elegís, 100.",
        )
        .min_int_value(1)
        .max_int_value(100)
    };
    let from = || {
        CreateCommandOption::new(
            Integer,
            "desde",
            "Hace cuántos minutos empieza el intervalo.",
        )
        .min_int_value(1)
        .max_int_value(MINUTES as u64)
    };
    let to = || {
        CreateCommandOption::new(
            Integer,
            "hasta",
            "Hace cuántos minutos termina. Si no elegís, ahora.",
        )
        .min_int_value(0)
        .max_int_value(MINUTES as u64)
    };
    let person = |text: &str| CreateCommandOption::new(User, "persona", text);
    vec![
        sub(
            "prever",
            "Combiná filtros y mirá qué se borraría, sin borrar nada.",
        )
        .add_sub_option(person("Solo mensajes de esta persona."))
        .add_sub_option(flag("bots", "Verdadero para buscar bots y webhooks."))
        .add_sub_option(flag("enlaces", "Verdadero para buscar enlaces."))
        .add_sub_option(flag("adjuntos", "Verdadero para buscar archivos adjuntos."))
        .add_sub_option(from())
        .add_sub_option(to())
        .add_sub_option(amount()),
        sub("bots", "Buscá mensajes de bots y webhooks.").add_sub_option(amount()),
        sub("enlaces", "Buscá mensajes con enlaces.").add_sub_option(amount()),
        sub("adjuntos", "Buscá mensajes con archivos.").add_sub_option(amount()),
        sub("autor", "Buscá mensajes de una persona.")
            .add_sub_option(person("De quién.").required(true))
            .add_sub_option(amount()),
        sub("intervalo", "Buscá mensajes entre dos momentos.")
            .add_sub_option(from().required(true))
            .add_sub_option(to())
            .add_sub_option(amount()),
        sub(
            "ejecutar",
            "Borrá exactamente lo que mostró tu última vista previa.",
        ),
    ]
}
