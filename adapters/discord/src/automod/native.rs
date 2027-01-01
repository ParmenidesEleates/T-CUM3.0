// SPDX-License-Identifier: AGPL-3.0-only
//! Reglas nativas tal como las describe Discord. Serenity 0.12.5 descarta algunos campos, y un
//! cambio hecho a mano en ellos pasaría inadvertido.
use bot_application::automod::{INVITES, Kind, LINKS, Stage};
use hyper::header::{HeaderMap, HeaderValue};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};
use serenity::all::{
    ChannelId, GuildId, Http, LightMethod, Request, RoleId, Route, RuleId, UserId,
};

use crate::channels::limited;

pub const KEYWORD: u8 = 1;
pub const SPAM: u8 = 3;
pub const PRESET: u8 = 4;
pub const MENTIONS: u8 = 5;
const PROFILE: u8 = 6;

const BLOCK: u8 = 1;
const ALERT: u8 = 2;

/// Topes de Discord por regla.
pub const MAX_ROLES: usize = 20;
pub const MAX_CHANNELS: usize = 50;

/// Reglas de cada tipo que Discord admite por servidor.
pub fn most(trigger: u8) -> usize {
    if trigger == KEYWORD { 6 } else { 1 }
}

/// Discord envía `null` en lugar de omitir algunos campos.
fn nullable<'de, D: Deserializer<'de>, T: Deserialize<'de> + Default>(
    input: D,
) -> Result<T, D::Error> {
    Ok(Option::deserialize(input)?.unwrap_or_default())
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Metadata {
    #[serde(deserialize_with = "nullable")]
    keyword_filter: Vec<String>,
    #[serde(deserialize_with = "nullable")]
    regex_patterns: Vec<String>,
    #[serde(deserialize_with = "nullable")]
    allow_list: Vec<String>,
    #[serde(deserialize_with = "nullable")]
    presets: Vec<u8>,
    mention_total_limit: Option<u8>,
    #[serde(deserialize_with = "nullable")]
    mention_raid_protection_enabled: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct ActionMetadata {
    channel_id: Option<ChannelId>,
    duration_seconds: Option<u32>,
    custom_message: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
struct NativeAction {
    #[serde(rename = "type")]
    kind: u8,
    #[serde(default, deserialize_with = "nullable")]
    metadata: ActionMetadata,
}

/// Respuesta de Discord.
#[derive(Clone, Debug, Deserialize)]
pub struct Native {
    id: RuleId,
    guild_id: GuildId,
    name: String,
    creator_id: UserId,
    event_type: u8,
    trigger_type: u8,
    #[serde(default, deserialize_with = "nullable")]
    trigger_metadata: Metadata,
    actions: Vec<NativeAction>,
    enabled: bool,
    exempt_roles: Vec<RoleId>,
    exempt_channels: Vec<ChannelId>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Action {
    pub kind: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<ChannelId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

impl Action {
    pub fn alert(channel: ChannelId) -> Self {
        Self {
            kind: ALERT,
            channel: Some(channel),
            seconds: None,
            message: None,
        }
    }

    pub fn block() -> Self {
        Self {
            kind: BLOCK,
            channel: None,
            seconds: None,
            message: None,
        }
    }

    fn body(&self) -> Value {
        let mut metadata = serde_json::Map::new();
        if let Some(channel) = self.channel {
            metadata.insert("channel_id".into(), json!(channel));
        }
        if let Some(seconds) = self.seconds {
            metadata.insert("duration_seconds".into(), json!(seconds));
        }
        if let Some(message) = &self.message {
            metadata.insert("custom_message".into(), json!(message));
        }
        json!({ "type": self.kind, "metadata": metadata })
    }
}

/// Lo que se compara y se guarda de una regla. Las listas van ordenadas, porque Discord no
/// asegura el orden.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shape {
    pub id: RuleId,
    pub name: String,
    event: u8,
    pub trigger: u8,
    pub words: Vec<String>,
    pub patterns: Vec<String>,
    pub allowed: Vec<String>,
    presets: Vec<u8>,
    pub mentions: Option<u8>,
    raid: bool,
    pub actions: Vec<Action>,
    pub enabled: bool,
    pub roles: Vec<RoleId>,
    pub channels: Vec<ChannelId>,
}

fn sorted<T: Ord>(mut values: Vec<T>) -> Vec<T> {
    values.sort_unstable();
    values.dedup();
    values
}

impl From<Native> for Shape {
    fn from(rule: Native) -> Self {
        let data = rule.trigger_metadata;
        let actions = rule.actions.into_iter().map(|action| Action {
            kind: action.kind,
            channel: action.metadata.channel_id,
            seconds: action.metadata.duration_seconds,
            message: action.metadata.custom_message,
        });
        Self {
            id: rule.id,
            name: rule.name,
            event: rule.event_type,
            trigger: rule.trigger_type,
            words: sorted(data.keyword_filter),
            patterns: sorted(data.regex_patterns),
            allowed: sorted(data.allow_list),
            presets: sorted(data.presets),
            mentions: data.mention_total_limit,
            raid: data.mention_raid_protection_enabled,
            actions: sorted(actions.collect()),
            enabled: rule.enabled,
            roles: sorted(rule.exempt_roles),
            channels: sorted(rule.exempt_channels),
        }
    }
}

impl Shape {
    /// `None` si no pertenece al catálogo del bot.
    pub fn kind(&self) -> Option<Kind> {
        let same = |list: &[&str]| {
            let mut list = list.to_vec();
            list.sort_unstable();
            self.words == list
        };
        match self.trigger {
            SPAM => Some(Kind::Spam),
            MENTIONS => Some(Kind::Mentions),
            KEYWORD if !self.patterns.is_empty() => None,
            KEYWORD if same(&INVITES) => Some(Kind::Invites),
            KEYWORD if same(&LINKS) => Some(Kind::Links),
            KEYWORD => Some(Kind::Words),
            _ => None,
        }
    }

    pub fn stage(&self) -> Stage {
        if !self.enabled {
            Stage::Off
        } else if self.actions.iter().all(|action| action.kind == ALERT) {
            Stage::Observing
        } else {
            Stage::Protecting
        }
    }

    /// El bot solo administra avisos y bloqueos. Nunca una sanción.
    pub fn sanctions(&self) -> bool {
        self.actions
            .iter()
            .any(|action| !matches!(action.kind, BLOCK | ALERT))
    }

    pub fn alert(&self) -> Option<ChannelId> {
        self.actions
            .iter()
            .find(|action| action.kind == ALERT)?
            .channel
    }

    /// Reconoce lo mismo, aunque actúe distinto.
    pub fn detects_like(&self, other: &Self) -> bool {
        self.event == other.event
            && self.trigger == other.trigger
            && self.words == other.words
            && self.patterns == other.patterns
            && self.allowed == other.allowed
            && self.presets == other.presets
            && self.mentions == other.mentions
            && self.raid == other.raid
    }

    /// Partes distintas, con palabras para la persona.
    pub fn differences(&self, other: &Self) -> Vec<&'static str> {
        [
            (self.name != other.name, "nombre"),
            (!self.detects_like(other), "qué reconoce"),
            (self.actions != other.actions, "acciones"),
            (self.enabled != other.enabled, "encendido"),
            (self.roles != other.roles, "roles exentos"),
            (self.channels != other.channels, "canales exentos"),
        ]
        .into_iter()
        .filter_map(|(differs, what)| differs.then_some(what))
        .collect()
    }

    fn metadata(&self) -> Value {
        match self.trigger {
            KEYWORD => json!({
                "keyword_filter": self.words,
                "regex_patterns": self.patterns,
                "allow_list": self.allowed,
            }),
            PRESET => json!({ "presets": self.presets, "allow_list": self.allowed }),
            MENTIONS => json!({
                "mention_total_limit": self.mentions,
                "mention_raid_protection_enabled": self.raid,
            }),
            _ => json!({}),
        }
    }

    pub fn actions_body(actions: &[Action]) -> Value {
        actions.iter().map(Action::body).collect()
    }

    /// Todo lo que se puede volver a escribir en una regla existente.
    pub fn body(&self) -> Value {
        json!({
            "name": self.name,
            "event_type": self.event,
            "trigger_metadata": self.metadata(),
            "actions": Self::actions_body(&self.actions),
            "enabled": self.enabled,
            "exempt_roles": self.roles,
            "exempt_channels": self.channels,
        })
    }

    /// Una regla nueva, siempre apagada y con un aviso como única acción. Si alguien la enciende
    /// a mano, solo avisa.
    pub fn draft(&self, alert: ChannelId) -> Value {
        let mut body = self.body();
        body["trigger_type"] = json!(self.trigger);
        body["enabled"] = json!(false);
        body["actions"] = Self::actions_body(&[Action::alert(alert)]);
        body
    }

    /// Molde de una regla del catálogo. El número lo asigna Discord al crearla.
    pub fn new(kind: Kind, words: Vec<String>, mentions: u8) -> Self {
        let list = |words: &[&str]| words.iter().map(ToString::to_string).collect();
        let (name, trigger, words) = match kind {
            Kind::Words => ("Palabras", KEYWORD, words),
            Kind::Mentions => ("Menciones", MENTIONS, Vec::new()),
            Kind::Invites => ("Invitaciones", KEYWORD, list(&INVITES)),
            Kind::Links => ("Enlaces", KEYWORD, list(&LINKS)),
            Kind::Spam => ("Spam", SPAM, Vec::new()),
        };
        Self {
            id: RuleId::default(),
            name: format!("T-CUM3.0 · {name}"),
            event: 1,
            trigger,
            words,
            patterns: Vec::new(),
            allowed: Vec::new(),
            presets: Vec::new(),
            mentions: (kind == Kind::Mentions).then_some(mentions),
            raid: false,
            actions: Vec::new(),
            enabled: false,
            roles: Vec::new(),
            channels: Vec::new(),
        }
    }

    pub fn is_profile(&self) -> bool {
        self.trigger == PROFILE
    }
}

/// Una regla del bot, como la dejó él.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Saved {
    pub rule: Shape,
    /// Ya estuvo en observación reconociendo lo mismo. Recién entonces puede bloquear.
    pub observed: bool,
}

/// Una regla del servidor y si la creó el bot.
#[derive(Clone, Debug)]
pub struct Live {
    pub rule: Shape,
    pub own: bool,
}

fn headers(audit: &str) -> serenity::Result<HeaderMap> {
    let reason = utf8_percent_encode(audit, NON_ALPHANUMERIC).to_string();
    let reason =
        HeaderValue::try_from(reason).map_err(|_| serenity::Error::Other("Motivo inválido."))?;
    let mut headers = HeaderMap::new();
    headers.insert("x-audit-log-reason", reason);
    Ok(headers)
}

pub async fn list(http: &Http, guild_id: GuildId, bot: UserId) -> serenity::Result<Vec<Live>> {
    let route = Route::GuildAutomodRules { guild_id };
    let request = Request::new(route, LightMethod::Get);
    let mut rules: Vec<_> = limited(http.fire::<Vec<Native>>(request))
        .await?
        .into_iter()
        .map(|rule| Live {
            own: rule.creator_id == bot && rule.guild_id == guild_id,
            rule: rule.into(),
        })
        .collect();
    rules.sort_by_key(|live| (!live.own, live.rule.id));
    Ok(rules)
}

async fn write(
    http: &Http,
    route: Route<'_>,
    method: LightMethod,
    body: &Value,
    audit: &str,
) -> serenity::Result<Shape> {
    let request = Request::new(route, method)
        .headers(Some(headers(audit)?))
        .body(Some(body.to_string().into_bytes()));
    limited(http.fire::<Native>(request)).await.map(Shape::from)
}

pub async fn create(
    http: &Http,
    guild_id: GuildId,
    body: &Value,
    audit: &str,
) -> serenity::Result<Shape> {
    let route = Route::GuildAutomodRules { guild_id };
    write(http, route, LightMethod::Post, body, audit).await
}

/// Quien llama comprueba antes, con datos actuales, que la regla sea del bot.
pub async fn edit(
    http: &Http,
    guild_id: GuildId,
    rule_id: RuleId,
    body: &Value,
    audit: &str,
) -> serenity::Result<Shape> {
    let route = Route::GuildAutomodRule { guild_id, rule_id };
    write(http, route, LightMethod::Patch, body, audit).await
}
