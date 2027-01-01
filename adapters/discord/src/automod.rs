// SPDX-License-Identifier: AGPL-3.0-only
//! `/automod`: administra las reglas nativas que creó el bot. Quien lee los mensajes y los bloquea
//! es Discord. El bot no recibe los avisos de cada coincidencia, porque traen el texto, y nunca
//! modifica una regla ajena.
use bot_application::{
    automod::{self as rules, Kind, MAX_MENTIONS, Match, Stage, WordsError},
    modules::Module,
};
use serde_json::{Value, json};
use serenity::all::{
    ChannelId, ChannelType, CommandInteraction, CommandOptionType, CreateCommandOption, GuildId,
    Http, Permissions, RoleId, RuleId, UserId,
};

use crate::{
    args::{Args, INVALID},
    channels::{INCOMPLETE, Scene, anyone, limited},
    diagnostic_checks::{Place, permissions, read_channel},
    info::escape,
    moderation::refused,
    previews::Previews,
    report,
    settings::{Store, UNSAVED},
};

pub mod native;
#[cfg(test)]
mod tests;

use native::{Action, KEYWORD, Live, MENTIONS, PRESET, SPAM, Saved, Shape};

/// Discord admite diez reglas en total. El resto son bajas hechas a mano que nadie revisó.
const MAX_SAVED: usize = 25;
/// Diferencias que se resuelven por vez. Todas entran en una respuesta, así nadie confirma algo
/// que no vio.
const SHOWN: usize = 4;
const DEFAULT_MENTIONS: i64 = 10;
/// Una frase de prueba tiene el largo de un mensaje común.
const MAX_PHRASE: u16 = 2000;
const MAX_LIST: u16 = 1500;
const MAX_NAME: usize = 40;

const KINDS: [(&str, &str, Kind); 5] = [
    ("Palabras", "palabras", Kind::Words),
    ("Menciones", "menciones", Kind::Mentions),
    ("Invitaciones", "invitaciones", Kind::Invites),
    ("Enlaces", "enlaces", Kind::Links),
    ("Spam", "spam", Kind::Spam),
];
const OBSERVE: &str = "observar";
const PROTECT: &str = "proteger";
const ADD: &str = "agregar";
const REMOVE: &str = "quitar";
const ADOPT: &str = "adoptar";
const RESTORE: &str = "restaurar";

const NOT_ALLOWED: &str = "No hice cambios. Necesitás **Gestionar servidor**.";
const BOT_LACKS: &str =
    "No hice cambios. Para usar las reglas de Discord me hace falta **Gestionar servidor**.";
const MISSING: &str =
    "No encontré esa regla en Discord. Copiá el número de `/automod listar`. No hice cambios.";
const FOREIGN: &str = "Esa regla no la creó el bot, así que no la toco. Cambiala en **Ajustes del servidor → AutoMod**.";
const DRIFTED: &str = "Alguien cambió esa regla en Discord, o no la tengo guardada. No hice cambios. Revisá las diferencias con `/automod sincronizar`.";
const STALE: &str = "Ya atendí ese pedido u otro posterior. No hice cambios. Consultá `/automod listar` y, si hace falta, repetilo.";
const NO_PREVIEW: &str = "No hay diferencias tuyas para confirmar, o ya pasaron 2 minutos. No hice cambios. Usá `/automod sincronizar` sin opciones para verlas de nuevo.";
const MOVED: &str = "Las reglas cambiaron desde que viste las diferencias. No hice cambios. Usá `/automod sincronizar` sin opciones para verlas de nuevo.";
const PAUSED: &str = "La moderación quedó en pausa. No hice cambios.";
const UNRECORDED: &str = "\n⚠️ Discord hizo el cambio, pero no pude guardarlo. Cuando se resuelva el problema del disco, usá `/automod sincronizar`.";
/// Una pausa del bot no puede hacer creer que el servidor quedó sin filtros.
pub const STILL_ACTIVE: &str = "Las reglas de AutoMod que ya estaban activas siguen funcionando en Discord. Consultalas con `/automod listar` y apagalas con `/automod desactivar`.";

/// Un archivo con reglas repetidas no se puede interpretar.
pub fn are_valid(saved: &[Saved]) -> bool {
    let mut ids: Vec<_> = saved.iter().map(|saved| saved.rule.id).collect();
    ids.sort_unstable();
    saved.len() <= MAX_SAVED && ids.windows(2).all(|pair| pair[0] != pair[1])
}

/// Diferencia entre lo guardado y lo que hay en Discord.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Gap {
    saved: Option<Saved>,
    live: Option<Shape>,
}

/// Estado temporal. Se conserva al reconectar y nunca se escribe en el disco.
#[derive(Default)]
pub struct Board {
    /// Un cambio a la vez. Guarda el último pedido que cambió algo, para descartar los repetidos.
    changes: tokio::sync::Mutex<u64>,
    gaps: Previews<UserId, Vec<Gap>>,
}

impl Board {
    /// Olvida las vistas previas vencidas y las de quien se fue.
    pub fn tidy(&self, gone: Option<UserId>) {
        self.gaps.retain(|user| Some(*user) != gone);
    }
}

pub struct Desk<'a> {
    pub http: &'a Http,
    pub command: &'a CommandInteraction,
    pub guild: GuildId,
    pub store: &'a Store,
    pub board: &'a Board,
}

fn title(rule: &Shape) -> &'static str {
    match rule.kind() {
        Some(kind) => KINDS
            .iter()
            .find(|(_, _, other)| *other == kind)
            .map_or("", |(title, _, _)| title),
        None if rule.trigger == KEYWORD => "Palabras y expresiones",
        None if rule.trigger == PRESET => "Listas de Discord",
        None if rule.is_profile() => "Perfiles",
        None => "Otro tipo",
    }
}

fn does(rule: &Shape) -> &'static str {
    match rule.stage() {
        Stage::Off => "apagada",
        Stage::Observing => "observa y avisa",
        Stage::Protecting if rule.sanctions() => "bloquea o sanciona",
        Stage::Protecting => "bloquea",
    }
}

/// Un nombre puesto a mano, corto y sin formato.
fn named(rule: &Shape) -> String {
    let short: String = rule.name.chars().take(MAX_NAME).collect();
    escape(&short)
}

fn line(live: &Live, saved: &[Saved]) -> String {
    let rule = &live.rule;
    let mut text = format!("`{}` · {} · {}", rule.id, title(rule), does(rule));
    match rule.kind() {
        Some(Kind::Words) => text.push_str(&format!(" · {} palabras", rule.words.len())),
        Some(Kind::Mentions) => {
            let most = rule.mentions.unwrap_or(0);
            text.push_str(&format!(" · más de {most} menciones"));
        }
        _ => {}
    }
    if !rule.roles.is_empty() || !rule.channels.is_empty() {
        text.push_str(&format!(
            " · exentos: {} roles, {} canales",
            rule.roles.len(),
            rule.channels.len()
        ));
    }
    if !live.own {
        text.push_str(&format!(" · «{}»", named(rule)));
    } else if !saved.iter().any(|saved| saved.rule == *rule) {
        text.push_str(" · ⚠️ cambió en Discord");
    }
    text
}

enum Trial {
    Hit,
    Clear,
    Doubt(&'static str),
}

/// Qué haría una regla con una frase. Lo que decide Discord queda en duda.
fn trial(rule: &Shape, phrase: &str) -> Trial {
    let best = |list: &[String]| {
        let found = list.iter().map(|word| rules::matches(word, phrase));
        found.max().unwrap_or(Match::No)
    };
    match rule.trigger {
        KEYWORD => match best(&rule.words) {
            Match::Yes | Match::Maybe if best(&rule.allowed) != Match::No => {
                Trial::Doubt("tiene textos permitidos")
            }
            Match::Yes => Trial::Hit,
            _ if !rule.patterns.is_empty() => Trial::Doubt("tiene expresiones que no evalúo"),
            Match::Maybe => Trial::Doubt("hay un signo pegado a la palabra"),
            Match::No => Trial::Clear,
        },
        MENTIONS => match rule.mentions {
            Some(most) if rules::mentions(phrase) > most.into() => Trial::Hit,
            _ => Trial::Clear,
        },
        SPAM => Trial::Doubt("Discord decide qué es spam"),
        PRESET => Trial::Doubt("usa listas de Discord"),
        _ if rule.is_profile() => Trial::Doubt("revisa perfiles, no mensajes"),
        _ => Trial::Doubt("no conozco ese tipo"),
    }
}

fn failed(error: serenity::Error) -> String {
    let rejected = refused(&error);
    report("cambiar una regla de AutoMod", error);
    if rejected {
        "Discord rechazó el cambio, así que la regla sigue igual. Revisá mis permisos, los canales y los roles elegidos."
    } else {
        "Discord no confirmó el cambio, así que pudo haberse hecho. Revisalo con `/automod sincronizar` antes de repetirlo."
    }
    .into()
}

fn gaps(live: &[Live], saved: &[Saved]) -> Vec<Gap> {
    let own = || live.iter().filter(|live| live.own).map(|live| &live.rule);
    let known = saved.iter().filter_map(|saved| {
        let current = own().find(|rule| rule.id == saved.rule.id);
        (current != Some(&saved.rule)).then(|| Gap {
            saved: Some(saved.clone()),
            live: current.cloned(),
        })
    });
    let unknown = own()
        .filter(|rule| !saved.iter().any(|saved| saved.rule.id == rule.id))
        .map(|rule| Gap {
            saved: None,
            live: Some(rule.clone()),
        });
    known.chain(unknown).collect()
}

fn describe(gap: &Gap) -> String {
    match (&gap.saved, &gap.live) {
        (Some(saved), Some(live)) => format!(
            "`{}` · {} · cambió: {}\nGuardada: {} · En Discord: {}",
            live.id,
            title(live),
            saved.rule.differences(live).join(", "),
            does(&saved.rule),
            does(live)
        ),
        (Some(saved), None) => format!(
            "`{}` · {} · ya no está en Discord",
            saved.rule.id,
            title(&saved.rule)
        ),
        (None, Some(live)) => format!(
            "`{}` · {} · {} · la creó el bot, pero no la tengo guardada",
            live.id,
            title(live),
            does(live)
        ),
        (None, None) => String::new(),
    }
}

impl Desk<'_> {
    /// Permisos actuales de las dos partes. El error es para la persona.
    async fn gate(&self) -> serenity::Result<Result<Scene, String>> {
        let Some(scene) = Scene::new(self.http, self.guild, self.command).await? else {
            return Ok(Err(INCOMPLETE.into()));
        };
        let manages = |member| permissions(&scene.guild, None, member).manage_guild();
        Ok(if !manages(&scene.actor) {
            Err(NOT_ALLOWED.into())
        } else if !manages(&scene.bot) {
            Err(BOT_LACKS.into())
        } else {
            Ok(scene)
        })
    }

    async fn live(&self) -> serenity::Result<Vec<Live>> {
        let bot = UserId::new(self.command.application_id.get());
        native::list(self.http, self.guild, bot).await
    }

    fn is_paused(&self) -> bool {
        !self.store.status().modules.enabled(Module::Moderation)
    }

    fn audit(&self) -> String {
        let user = &self.command.user;
        format!("{} ({}): regla de AutoMod", user.name, user.id)
    }

    async fn saved(&self) -> Vec<Saved> {
        self.store.get().await.automod.to_vec()
    }

    /// Guarda la lista modificada. El texto es lo que falta contar si el disco falla.
    async fn save(&self, change: impl FnOnce(&mut Vec<Saved>)) -> &'static str {
        let result = self
            .store
            .change(|settings| {
                let mut all = settings.automod.to_vec();
                change(&mut all);
                settings.automod = all.into();
            })
            .await;
        match result {
            Ok(()) => "",
            Err(error) => {
                eprintln!("{error}");
                UNRECORDED
            }
        }
    }

    /// Reemplaza una regla guardada, o la agrega.
    async fn remember(&self, rule: Shape, observed: bool) -> &'static str {
        self.save(|all| {
            all.retain(|saved| saved.rule.id != rule.id);
            all.push(Saved { rule, observed });
        })
        .await
    }

    /// Los avisos llevan el texto del mensaje, así que el canal tiene que ser del equipo.
    async fn staff_only(
        &self,
        scene: &Scene,
        id: ChannelId,
    ) -> serenity::Result<Result<(), &'static str>> {
        let place = limited(read_channel(self.http, self.guild, id)).await?;
        let Place::Read(channel) = place else {
            return Ok(Err(
                "No puedo leer el canal de avisos. Elegí otro con la opción `avisos`. No hice cambios.",
            ));
        };
        let sees = |member| permissions(&scene.guild, Some(&channel), member).view_channel();
        Ok(if channel.kind != ChannelType::Text {
            Err("El canal de avisos tiene que ser de texto. No hice cambios.")
        } else if anyone(&scene.guild, &channel).view_channel() {
            Err(
                "Los avisos muestran el texto de los mensajes y ese canal lo puede ver cualquiera. Elegí uno que solo vea el equipo. No hice cambios.",
            )
        } else if !sees(&scene.actor) {
            Err("No podés ver ese canal. Elegí otro. No hice cambios.")
        } else if !permissions(&scene.guild, Some(&channel), &scene.bot)
            .contains(Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES)
        {
            Err(
                "En el canal de avisos me hacen falta **Ver canal** y **Enviar mensajes**. No hice cambios.",
            )
        } else {
            Ok(())
        })
    }

    async fn list(&self) -> serenity::Result<String> {
        if let Err(text) = self.gate().await? {
            return Ok(text);
        }
        let live = self.live().await?;
        let saved = self.saved().await;
        let mut text = String::from("**Reglas del bot**\n");
        let part = |own: bool| {
            let lines = live.iter().filter(|live| live.own == own);
            let lines: Vec<_> = lines.map(|live| line(live, &saved)).collect();
            if lines.is_empty() {
                "ninguna".into()
            } else {
                lines.join("\n")
            }
        };
        text.push_str(&part(true));
        text.push_str("\n**Reglas de otras personas o aplicaciones**\n");
        text.push_str(&part(false));
        text.push_str("\nLas del segundo grupo se administran en los ajustes del servidor. El bot no las toca.\n**Protección propia**\nEl antispam mide ráfagas por canal, sin leer textos. Consultalo con `/antispam metricas`.");
        Ok(text)
    }

    async fn create(
        &self,
        kind: Kind,
        words: Vec<String>,
        mentions: u8,
        alert: ChannelId,
    ) -> serenity::Result<String> {
        if !self.store.can_save() {
            return Ok(UNSAVED.into());
        }
        let event = self.command.id.get();
        let mut last = self.board.changes.lock().await;
        if event <= *last {
            return Ok(STALE.into());
        }
        let scene = match self.gate().await? {
            Ok(scene) => scene,
            Err(text) => return Ok(text),
        };
        if let Err(text) = self.staff_only(&scene, alert).await? {
            return Ok(text.into());
        }
        let draft = Shape::new(kind, words, mentions);
        let live = self.live().await?;
        let twin = live
            .iter()
            .find(|live| live.own && live.rule.kind() == Some(kind));
        if let Some(twin) = twin
            && kind != Kind::Words
        {
            return Ok(format!(
                "El bot ya tiene una regla de ese tipo: `{}`. No creé otra.",
                twin.rule.id
            ));
        }
        let same = live
            .iter()
            .filter(|live| live.rule.trigger == draft.trigger)
            .count();
        let most = native::most(draft.trigger);
        if same >= most {
            return Ok(format!(
                "Discord admite {most} reglas de ese tipo por servidor y ya están ocupadas. Las de invitaciones y enlaces cuentan como palabras. No creé otra ni toqué las existentes."
            ));
        }
        if self.saved().await.len() >= MAX_SAVED {
            return Ok("Hay demasiadas reglas borradas sin revisar. Usá `/automod sincronizar` antes de crear otra.".into());
        }
        if self.is_paused() {
            return Ok(PAUSED.into());
        }
        *last = event;
        let (body, audit) = (draft.draft(alert), self.audit());
        let rule = match native::create(self.http, self.guild, &body, &audit).await {
            Ok(rule) => rule,
            Err(error) => return Ok(failed(error)),
        };
        let id = rule.id;
        let label = title(&rule);
        let unsaved = self.remember(rule, false).await;
        Ok(format!(
            "**Regla creada y apagada**\n`{id}` · {label}\nPodés ensayarla con `/automod probar`. Para empezar solo con avisos usá `/automod activar regla:{id} modo:Observar`.{unsaved}"
        ))
    }

    /// Una regla del bot que coincide con lo guardado. El error es para la persona.
    async fn own(&self, id: RuleId) -> serenity::Result<Result<Saved, &'static str>> {
        let live = self.live().await?;
        let Some(live) = live.into_iter().find(|live| live.rule.id == id) else {
            return Ok(Err(MISSING));
        };
        if !live.own {
            return Ok(Err(FOREIGN));
        }
        let saved = self.saved().await;
        let saved = saved.into_iter().find(|saved| saved.rule == live.rule);
        Ok(saved.ok_or(DRIFTED))
    }

    async fn activate(
        &self,
        id: RuleId,
        protect: bool,
        alert: Option<ChannelId>,
    ) -> serenity::Result<String> {
        if !self.store.can_save() {
            return Ok(UNSAVED.into());
        }
        let event = self.command.id.get();
        let mut last = self.board.changes.lock().await;
        if event <= *last {
            return Ok(STALE.into());
        }
        let scene = match self.gate().await? {
            Ok(scene) => scene,
            Err(text) => return Ok(text),
        };
        let saved = match self.own(id).await? {
            Ok(saved) => saved,
            Err(text) => return Ok(text.into()),
        };
        if protect && !saved.observed {
            return Ok(format!(
                "Antes de bloquear hay que observar esa regla. Usá `/automod activar regla:{id} modo:Observar`, revisá los avisos y después repetí este pedido. No hice cambios."
            ));
        }
        let Some(alert) = alert.or(saved.rule.alert()) else {
            return Ok(
                "Esa regla no tiene un canal de avisos. Elegí uno con la opción `avisos`. No hice cambios."
                    .into(),
            );
        };
        if let Err(text) = self.staff_only(&scene, alert).await? {
            return Ok(text.into());
        }
        let mut actions = vec![Action::alert(alert)];
        if protect {
            actions.insert(0, Action::block());
        }
        if saved.rule.enabled && saved.rule.actions == actions {
            return Ok("Esa regla ya está así. No hice cambios.".into());
        }
        if self.is_paused() {
            return Ok(PAUSED.into());
        }
        *last = event;
        let body = json!({ "enabled": true, "actions": Shape::actions_body(&actions) });
        let rule = match self.edit(id, &body).await {
            Ok(rule) => rule,
            Err(error) => return Ok(failed(error)),
        };
        let unsaved = self.remember(rule, true).await;
        Ok(if protect {
            format!(
                "**Regla activa: bloquea**\nDiscord impide publicar lo que coincide y avisa en <#{alert}>. No aplica sanciones.\nPara volver atrás usá `/automod activar regla:{id} modo:Observar` o `/automod desactivar regla:{id}`.{unsaved}"
            )
        } else {
            format!(
                "**Regla activa: observa**\nDiscord avisa en <#{alert}> lo que coincide y deja pasar el mensaje. El aviso muestra el texto y a su autor.\nCuando los avisos sean los esperados, usá `/automod activar regla:{id} modo:Proteger`.{unsaved}"
            )
        })
    }

    async fn edit(&self, id: RuleId, body: &Value) -> serenity::Result<Shape> {
        native::edit(self.http, self.guild, id, body, &self.audit()).await
    }

    /// Funciona durante una pausa y aunque la regla haya cambiado a mano: apagar nunca es un riesgo.
    async fn deactivate(&self, id: RuleId) -> serenity::Result<String> {
        let event = self.command.id.get();
        let mut last = self.board.changes.lock().await;
        if event <= *last {
            return Ok(STALE.into());
        }
        if let Err(text) = self.gate().await? {
            return Ok(text);
        }
        let live = self.live().await?;
        let Some(live) = live.into_iter().find(|live| live.rule.id == id) else {
            return Ok(MISSING.into());
        };
        if !live.own {
            return Ok(FOREIGN.into());
        }
        if !live.rule.enabled {
            return Ok("Esa regla ya está apagada.".into());
        }
        *last = event;
        if let Err(error) = self.edit(id, &json!({ "enabled": false })).await {
            return Ok(failed(error));
        }
        // Otros cambios hechos a mano siguen pendientes de revisión.
        let known = self.saved().await.iter().any(|saved| saved.rule.id == id);
        let unsaved = if known {
            self.save(|all| {
                for saved in all.iter_mut().filter(|saved| saved.rule.id == id) {
                    saved.rule.enabled = false;
                }
            })
            .await
        } else {
            ""
        };
        Ok(format!(
            "Regla `{id}` apagada. Conserva sus palabras y excepciones.{unsaved}"
        ))
    }

    async fn exempt(
        &self,
        id: RuleId,
        add: bool,
        role: Option<RoleId>,
        channel: Option<ChannelId>,
    ) -> serenity::Result<String> {
        if !self.store.can_save() {
            return Ok(UNSAVED.into());
        }
        let event = self.command.id.get();
        let mut last = self.board.changes.lock().await;
        if event <= *last {
            return Ok(STALE.into());
        }
        let scene = match self.gate().await? {
            Ok(scene) => scene,
            Err(text) => return Ok(text),
        };
        if let Some(role) = role {
            if role.get() == self.guild.get() {
                return Ok("Ese rol lo tienen todas las personas. Para que la regla no actúe, apagala. No hice cambios.".into());
            }
            if !scene.guild.roles.contains_key(&role) {
                return Ok("Ese rol ya no existe. No hice cambios.".into());
            }
        }
        if let Some(channel) = channel {
            let place = limited(read_channel(self.http, self.guild, channel)).await?;
            let visible = matches!(&place, Place::Read(channel)
                if permissions(&scene.guild, Some(channel), &scene.actor).view_channel());
            if !visible {
                return Ok("Elegí un canal que podamos ver vos y el bot. No hice cambios.".into());
            }
        }
        let saved = match self.own(id).await? {
            Ok(saved) => saved,
            Err(text) => return Ok(text.into()),
        };
        let (mut roles, mut channels) = (saved.rule.roles.clone(), saved.rule.channels.clone());
        if let Some(role) = role {
            roles.retain(|other| *other != role);
            if add {
                roles.push(role);
            }
        }
        if let Some(channel) = channel {
            channels.retain(|other| *other != channel);
            if add {
                channels.push(channel);
            }
        }
        roles.sort_unstable();
        channels.sort_unstable();
        if roles == saved.rule.roles && channels == saved.rule.channels {
            return Ok("Esa regla ya estaba así. No hice cambios.".into());
        }
        if roles.len() > native::MAX_ROLES || channels.len() > native::MAX_CHANNELS {
            return Ok(format!(
                "Discord admite hasta {} roles y {} canales exentos por regla. No hice cambios.",
                native::MAX_ROLES,
                native::MAX_CHANNELS
            ));
        }
        if self.is_paused() {
            return Ok(PAUSED.into());
        }
        *last = event;
        let body = json!({ "exempt_roles": roles, "exempt_channels": channels });
        let rule = match self.edit(id, &body).await {
            Ok(rule) => rule,
            Err(error) => return Ok(failed(error)),
        };
        let text = format!(
            "Excepciones de `{id}` actualizadas: {} roles y {} canales.",
            rule.roles.len(),
            rule.channels.len()
        );
        Ok(text + self.remember(rule, saved.observed).await)
    }

    async fn test(&self, phrase: &str) -> serenity::Result<String> {
        if let Err(text) = self.gate().await? {
            return Ok(text);
        }
        let live = self.live().await?;
        let lines: Vec<_> = live
            .iter()
            .filter(|live| live.own)
            .map(|live| {
                let rule = &live.rule;
                let result = match trial(rule, phrase) {
                    Trial::Hit => "coincide".into(),
                    Trial::Clear => "no coincide".into(),
                    Trial::Doubt(why) => format!("no lo puedo saber: {why}"),
                };
                format!(
                    "`{}` · {} ({}) · {result}",
                    rule.id,
                    title(rule),
                    does(rule)
                )
            })
            .collect();
        if lines.is_empty() {
            return Ok("El bot no tiene reglas para probar. Creá una con `/automod regla`.".into());
        }
        Ok(format!(
            "**Prueba de la frase**\n{}\nNo la publiqué ni la guardé. Es una aproximación: Discord puede reconocer variantes que acá no se ven, y no tuve en cuenta las excepciones de roles y canales.",
            lines.join("\n")
        ))
    }

    async fn compare(&self) -> serenity::Result<String> {
        let (user, event) = (self.command.user.id, self.command.id.get());
        // Una consulta nueva, aunque falle, deja sin efecto la anterior.
        self.board.gaps.take(&user, event);
        if let Err(text) = self.gate().await? {
            return Ok(text);
        }
        let mut found = gaps(&self.live().await?, &self.saved().await);
        let rest = found.len().saturating_sub(SHOWN);
        found.truncate(SHOWN);
        if found.is_empty() {
            return Ok("Lo guardado coincide con Discord. No hay nada para sincronizar.".into());
        }
        let lines: Vec<_> = found.iter().map(describe).collect();
        let rest = match rest {
            0 => String::new(),
            rest => format!("\nHay {rest} más. Las vas a ver después de resolver estas."),
        };
        let text = format!(
            "**Diferencias con Discord**\n{}{rest}\n**Para resolver estas, antes de 2 minutos**\n`/automod sincronizar accion:Adoptar` guarda lo que hay en Discord, sin cambiarlo.\n`/automod sincronizar accion:Restaurar` vuelve a poner lo guardado. Una regla borrada se crea de nuevo, apagada.",
            lines.join("\n")
        );
        if !self.board.gaps.keep(user, event, found) {
            return Ok(
                "Ese pedido es anterior o repetido. Conservé las diferencias vigentes.".into(),
            );
        }
        Ok(text)
    }

    async fn resolve(&self, adopt: bool) -> serenity::Result<String> {
        let event = self.command.id.get();
        let Some(shown) = self.board.gaps.take(&self.command.user.id, event) else {
            return Ok(NO_PREVIEW.into());
        };
        if !self.store.can_save() {
            return Ok(UNSAVED.into());
        }
        let mut last = self.board.changes.lock().await;
        if event <= *last {
            return Ok(STALE.into());
        }
        let scene = match self.gate().await? {
            Ok(scene) => scene,
            Err(text) => return Ok(text),
        };
        let live = self.live().await?;
        let mut current = gaps(&live, &self.saved().await);
        current.truncate(SHOWN);
        if current != shown {
            return Ok(MOVED.into());
        }
        if self.is_paused() {
            return Ok(PAUSED.into());
        }
        *last = event;
        if adopt {
            return Ok(self.adopt(shown).await);
        }
        let mut lines = Vec::new();
        for gap in &shown {
            let (text, sure) = self.restore(&scene, &live, gap).await;
            lines.push(text);
            if !sure {
                lines.push("No seguí con las demás. Volvé a comparar.".into());
                break;
            }
        }
        Ok(format!("**Restauración**\n{}", lines.join("\n")))
    }

    /// No cambia nada en Discord.
    async fn adopt(&self, shown: Vec<Gap>) -> String {
        let (mut done, mut skipped) = (0, Vec::new());
        let mut next = self.saved().await;
        for gap in shown {
            match gap.live {
                Some(rule) if rule.sanctions() => skipped.push(format!("`{}`", rule.id)),
                Some(rule) => {
                    let before = gap.saved.filter(|saved| saved.rule.detects_like(&rule));
                    let observed = rule.stage() == Stage::Observing
                        || before.is_some_and(|saved| saved.observed);
                    next.retain(|saved| saved.rule.id != rule.id);
                    next.push(Saved { rule, observed });
                    done += 1;
                }
                None => {
                    let gone = gap.saved.map(|saved| saved.rule.id);
                    next.retain(|saved| Some(saved.rule.id) != gone);
                    done += 1;
                }
            }
        }
        if next.len() > MAX_SAVED {
            return "Hay demasiadas reglas guardadas. No hice cambios.".into();
        }
        let changed = self
            .store
            .change(|settings| settings.automod = next.into())
            .await;
        if let Err(error) = changed {
            return format!("{error} No hice cambios.");
        }
        let mut text =
            format!("Guardé {done} diferencias como están en Discord. No cambié ninguna regla.");
        if !skipped.is_empty() {
            text.push_str(&format!(
                "\nNo adopté {}, porque aplica sanciones y el bot no las administra. Quitá esa acción en Discord o apagá la regla.",
                skipped.join(", ")
            ));
        }
        text
    }

    /// Resultado para la persona y si se sabe con certeza qué pasó.
    async fn restore(&self, scene: &Scene, live: &[Live], gap: &Gap) -> (String, bool) {
        let Some(saved) = &gap.saved else {
            let id = gap.live.as_ref().map(|rule| rule.id).unwrap_or_default();
            return (
                format!(
                    "`{id}` · sin cambios: no tengo una versión guardada. Podés adoptarla o apagarla."
                ),
                true,
            );
        };
        let id = saved.rule.id;
        if let Some(alert) = saved.rule.alert()
            && (gap.live.is_none() || saved.rule.enabled)
        {
            match self.staff_only(scene, alert).await {
                Ok(Ok(())) => {}
                Ok(Err(why)) => return (format!("`{id}` · {why}"), true),
                Err(error) => {
                    report("consultar el canal de avisos", error);
                    return (
                        format!("`{id}` · no pude comprobar el canal de avisos."),
                        true,
                    );
                }
            }
        }
        let answer = if gap.live.is_some() {
            self.edit(id, &saved.rule.body()).await
        } else {
            let Some(alert) = saved.rule.alert() else {
                return (
                    format!(
                        "`{id}` · no tiene un canal de avisos. Creala de nuevo con `/automod regla`."
                    ),
                    true,
                );
            };
            let trigger = saved.rule.trigger;
            let same = live.iter().filter(|live| live.rule.trigger == trigger);
            if same.count() >= native::most(trigger) {
                return (
                    format!("`{id}` · Discord no admite otra regla de ese tipo."),
                    true,
                );
            }
            native::create(
                self.http,
                self.guild,
                &saved.rule.draft(alert),
                &self.audit(),
            )
            .await
        };
        match answer {
            Ok(rule) => {
                let new = rule.id;
                let state = does(&rule);
                // Una regla creada de nuevo vuelve a empezar por la observación.
                let observed = saved.observed && new == id;
                let unsaved = self
                    .save(|all| {
                        all.retain(|saved| saved.rule.id != id && saved.rule.id != new);
                        all.push(Saved { rule, observed });
                    })
                    .await;
                (format!("`{new}` · restaurada · {state}{unsaved}"), true)
            }
            Err(error) => {
                let sure = refused(&error);
                (format!("`{id}` · {}", failed(error)), sure)
            }
        }
    }

    /// Lee y valida la orden completa antes de consultar a Discord.
    async fn attend(&self) -> Option<serenity::Result<String>> {
        let (action, mut args) = Args::of(self.command)?;
        Some(match action {
            "listar" => {
                args.finish()?;
                self.list().await
            }
            "regla" => {
                let kind = args.text("tipo")?;
                let (_, _, kind) = KINDS.iter().find(|(_, value, _)| *value == kind)?;
                let alert = args.channel("avisos")?;
                let words = args.text("palabras");
                let most = args.number("maximo");
                args.finish()?;
                if words.is_some() != (*kind == Kind::Words) {
                    return Some(Ok("La opción `palabras` es obligatoria para una regla de palabras y no sirve para las demás. No creé nada.".into()));
                }
                if most.is_some() && *kind != Kind::Mentions {
                    return Some(Ok(
                        "La opción `maximo` solo sirve para una regla de menciones. No creé nada."
                            .into(),
                    ));
                }
                let most = u8::try_from(most.unwrap_or(DEFAULT_MENTIONS)).ok()?;
                if !(1..=MAX_MENTIONS).contains(&most) {
                    return None;
                }
                let words = match words.map(rules::words).transpose() {
                    Ok(words) => words.unwrap_or_default(),
                    Err(error) => return Some(Ok(unusable(error))),
                };
                self.create(*kind, words, most, alert).await
            }
            "probar" => {
                let phrase = args.text("frase")?;
                args.finish()?;
                if phrase.chars().count() > MAX_PHRASE.into() {
                    return None;
                }
                self.test(phrase).await
            }
            "excepcion" => {
                let id = rule_id(args.text("regla")?);
                let add = match args.text("accion")? {
                    ADD => true,
                    REMOVE => false,
                    _ => return None,
                };
                let (role, channel) = (args.role("rol"), args.channel("canal"));
                args.finish()?;
                let Some(id) = id else {
                    return Some(Ok(MISSING.into()));
                };
                if role.is_none() && channel.is_none() {
                    return Some(Ok(
                        "Elegí un rol, un canal o los dos. No hice cambios.".into()
                    ));
                }
                self.exempt(id, add, role, channel).await
            }
            "activar" => {
                let id = rule_id(args.text("regla")?);
                let protect = match args.text("modo")? {
                    OBSERVE => false,
                    PROTECT => true,
                    _ => return None,
                };
                let alert = args.channel("avisos");
                args.finish()?;
                let Some(id) = id else {
                    return Some(Ok(MISSING.into()));
                };
                self.activate(id, protect, alert).await
            }
            "desactivar" => {
                let id = rule_id(args.text("regla")?);
                args.finish()?;
                let Some(id) = id else {
                    return Some(Ok(MISSING.into()));
                };
                self.deactivate(id).await
            }
            "sincronizar" => {
                let choice = args.text("accion");
                args.finish()?;
                match choice {
                    None => self.compare().await,
                    Some(ADOPT) => self.resolve(true).await,
                    Some(RESTORE) => self.resolve(false).await,
                    Some(_) => return None,
                }
            }
            _ => return None,
        })
    }
}

/// El número que muestra `/automod listar`.
fn rule_id(text: &str) -> Option<RuleId> {
    let id: u64 = text.trim().parse().ok()?;
    (id != 0 && id != u64::MAX).then(|| RuleId::new(id))
}

fn unusable(error: WordsError) -> String {
    let why = match error {
        WordsError::Empty => "Escribí al menos una palabra. Separalas con comas.".into(),
        WordsError::TooMany => format!("Se admiten hasta {} palabras por regla.", rules::MAX_WORDS),
        WordsError::TooLong => format!(
            "Cada palabra o frase puede tener hasta {} caracteres.",
            rules::MAX_WORD
        ),
        WordsError::TooShort => {
            "Cada palabra necesita al menos dos letras o números. Una más corta coincidiría con casi todo.".into()
        }
        WordsError::Wildcard => {
            "El asterisco solo va al principio o al final. Por ejemplo, `gat*` reconoce «gato» y `*gat*` también «regata».".into()
        }
    };
    format!("{why} No creé nada.")
}

pub async fn run(desk: &Desk<'_>) -> serenity::Result<String> {
    desk.attend().await.unwrap_or_else(|| Ok(INVALID.into()))
}

pub fn options() -> Vec<CreateCommandOption> {
    use CommandOptionType::{Channel, Integer, Role, String, SubCommand};
    let sub = |name: &str, text: &str| CreateCommandOption::new(SubCommand, name, text);
    let text = |name: &str, text: &str, max: u16| {
        CreateCommandOption::new(String, name, text).max_length(max)
    };
    let rule = || text("regla", "Número que muestra /automod listar.", 20).required(true);
    let alert = |help: &str| {
        CreateCommandOption::new(Channel, "avisos", help).channel_types(vec![ChannelType::Text])
    };
    let choices = |name: &str, help: &str, list: &[(&str, &str)]| {
        list.iter().fold(
            CreateCommandOption::new(String, name, help),
            |option, (label, value)| option.add_string_choice(*label, *value),
        )
    };
    vec![
        sub(
            "listar",
            "Consultá todas las reglas y quién las administra.",
        ),
        sub("regla", "Creá una regla de Discord. Queda apagada.")
            .add_sub_option(
                choices(
                    "tipo",
                    "Qué reconoce.",
                    &KINDS.map(|(label, value, _)| (label, value)),
                )
                .required(true),
            )
            .add_sub_option(alert("Canal privado del equipo donde Discord avisa.").required(true))
            .add_sub_option(text(
                "palabras",
                "Separadas por comas. Un * al principio o al final reconoce partes.",
                MAX_LIST,
            ))
            .add_sub_option(
                CreateCommandOption::new(
                    Integer,
                    "maximo",
                    "Menciones distintas que se admiten por mensaje. Si no elegís, 10.",
                )
                .min_int_value(1)
                .max_int_value(MAX_MENTIONS.into()),
            ),
        sub(
            "probar",
            "Compará una frase con las reglas del bot, en privado.",
        )
        .add_sub_option(text("frase", "No se publica ni se guarda.", MAX_PHRASE).required(true)),
        sub("excepcion", "Agregá o quitá roles y canales exentos.")
            .add_sub_option(rule())
            .add_sub_option(
                choices(
                    "accion",
                    "Agregar o quitar.",
                    &[("Agregar", ADD), ("Quitar", REMOVE)],
                )
                .required(true),
            )
            .add_sub_option(CreateCommandOption::new(Role, "rol", "Rol exento."))
            .add_sub_option(
                CreateCommandOption::new(Channel, "canal", "Canal exento.").channel_types(vec![
                    ChannelType::Text,
                    ChannelType::News,
                    ChannelType::Voice,
                    ChannelType::Forum,
                ]),
            ),
        sub("activar", "Observá con avisos o, después, bloqueá.")
            .add_sub_option(rule())
            .add_sub_option(
                choices(
                    "modo",
                    "Observar solo avisa. Proteger impide publicar.",
                    &[("Observar", OBSERVE), ("Proteger", PROTECT)],
                )
                .required(true),
            )
            .add_sub_option(alert("Canal privado del equipo. Si no elegís, el actual.")),
        sub("desactivar", "Apagá una regla del bot.").add_sub_option(rule()),
        sub(
            "sincronizar",
            "Compará lo guardado con Discord y elegí qué vale.",
        )
        .add_sub_option(choices(
            "accion",
            "Solo después de ver las diferencias.",
            &[("Adoptar", ADOPT), ("Restaurar", RESTORE)],
        )),
    ]
}
