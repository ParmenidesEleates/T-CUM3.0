// SPDX-License-Identifier: AGPL-3.0-only
//! Varios ajustes preparados juntos, que se revisan antes de aplicarlos. El borrador y la
//! posibilidad de revertir solo están en memoria.
use std::{
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use bot_application::modules::{Module, Modules};
use serenity::all::{
    ChannelId, ChannelType, CommandDataOptionValue, CommandInteraction, CommandOptionType,
    CreateCommandOption, GuildId, Http, RoleId, UserId,
};

use crate::{
    admin,
    configure::{self, FAREWELL, MAX_TEXT, Server, WELCOME},
    settings::{Notice, Settings, Store, UNSAVED},
};

#[cfg(test)]
mod tests;

const LIFETIME: Duration = Duration::from_secs(15 * 60);
const UNDO: Duration = Duration::from_secs(24 * 3600);
const MAX_DRAFTS: usize = 20;
const PREVIEW: usize = 200;

const INVALID: &str = "Revisá los datos del comando.";
const EMPTY: &str = "Elegí al menos un ajuste para cambiar.";
const NONE: &str =
    "No tenés un borrador vigente. Empezá uno con `/configurar iniciar`. Vence a los 15 minutos.";
const CONFLICT: &str = "Los ajustes cambiaron desde que empezaste el borrador. No apliqué nada. Empezá otro con `/configurar iniciar`.";
const NEEDS_ROLES: &str =
    "Para cambiar el rol automático también necesitás **Gestionar roles**. No hice ningún cambio.";
const NOTHING: &str = "No hay cambios de `/configurar` para revertir. Se pueden revertir durante 24 horas, si el bot no se reinició.";
const CHANGED: &str =
    "Los ajustes volvieron a cambiar después de aplicar el borrador. No revertí nada.";

/// Ajustes que admite un borrador. Los demás no cambian.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Config {
    welcome: Option<Notice>,
    farewell: Option<Notice>,
    auto_role: Option<RoleId>,
}

impl From<&Settings> for Config {
    fn from(settings: &Settings) -> Self {
        Self {
            welcome: settings.welcome.clone(),
            farewell: settings.farewell.clone(),
            auto_role: settings.auto_role,
        }
    }
}

impl Config {
    fn write(self, settings: &mut Settings) {
        settings.welcome = self.welcome;
        settings.farewell = self.farewell;
        settings.auto_role = self.auto_role;
    }
}

#[derive(Clone)]
struct Draft {
    owner: UserId,
    base: Config,
    next: Config,
    started: Duration,
}

/// Último borrador aplicado.
#[derive(Clone, PartialEq, Eq)]
struct Applied {
    before: Config,
    after: Config,
    at: Duration,
}

#[derive(Default)]
struct State {
    drafts: Vec<Draft>,
    applied: Option<Applied>,
}

pub struct Drafts {
    /// Nunca se retiene durante una consulta a Discord.
    state: Mutex<State>,
    clock: Box<dyn Fn() -> Duration + Send + Sync>,
}

impl Default for Drafts {
    fn default() -> Self {
        let started = Instant::now();
        Self {
            state: Mutex::default(),
            clock: Box::new(move || started.elapsed()),
        }
    }
}

pub fn options() -> Vec<CreateCommandOption> {
    use CommandOptionType::{Channel, Role, String, SubCommand};
    let action = |name: &str, text: &str| CreateCommandOption::new(SubCommand, name, text);
    let channel = |name: &str, text: &str| {
        CreateCommandOption::new(Channel, name, text)
            .channel_types(vec![ChannelType::Text, ChannelType::News])
    };
    let content = |name: &str| {
        CreateCommandOption::new(
            String,
            name,
            "Podés usar {persona}, {servidor}, {cantidad} y \\n. Sin texto, conserva el anterior.",
        )
        .max_length(MAX_TEXT)
    };
    let off = CreateCommandOption::new(String, "desactivar", "Función que querés desactivar.");
    let off = OFF
        .iter()
        .fold(off, |option, name| option.add_string_choice(*name, *name));
    vec![
        action("iniciar", "Prepará varios ajustes sin aplicarlos.")
            .add_sub_option(channel("bienvenida", "Canal para la bienvenida."))
            .add_sub_option(content("texto-bienvenida"))
            .add_sub_option(channel("despedida", "Canal para la despedida."))
            .add_sub_option(content("texto-despedida"))
            .add_sub_option(CreateCommandOption::new(
                Role,
                "rol-automatico",
                "Rol para cada persona nueva.",
            ))
            .add_sub_option(off),
        action("revisar", "Compará tu borrador con los ajustes actuales."),
        action(
            "probar",
            "Comprobá si el borrador va a funcionar, sin aplicarlo.",
        ),
        action("aplicar", "Aplicá tu borrador."),
        action(
            "revertir",
            "Volvé a los ajustes anteriores al último borrador aplicado.",
        ),
    ]
}

const OFF: [&str; 3] = ["bienvenida", "despedida", "rol-automatico"];

#[derive(Default)]
struct Wanted {
    welcome: Option<ChannelId>,
    welcome_text: Option<String>,
    farewell: Option<ChannelId>,
    farewell_text: Option<String>,
    role: Option<RoleId>,
    off: Option<String>,
}

enum Action {
    Start(Wanted),
    Review,
    Test,
    Apply,
    Undo,
}

/// Acepta solo lo que ofrece el registro. Una opción repetida, ajena o de otro tipo anula todo.
fn parse(command: &CommandInteraction) -> Option<Action> {
    use CommandDataOptionValue::{Channel, Role, String, SubCommand};
    let data = &command.data;
    let [action] = data.options.as_slice() else {
        return None;
    };
    let SubCommand(options) = &action.value else {
        return None;
    };
    if action.name != "iniciar" {
        return match (action.name.as_str(), options.as_slice()) {
            ("revisar", []) => Some(Action::Review),
            ("probar", []) => Some(Action::Test),
            ("aplicar", []) => Some(Action::Apply),
            ("revertir", []) => Some(Action::Undo),
            _ => None,
        };
    }
    let offered = |id: &ChannelId| {
        let channel = data.resolved.channels.get(id);
        channel.is_some_and(|c| matches!(c.kind, ChannelType::Text | ChannelType::News))
    };
    let mut wanted = Wanted::default();
    for option in options {
        let repeated = match (option.name.as_str(), &option.value) {
            ("bienvenida", Channel(id)) if offered(id) => wanted.welcome.replace(*id).is_some(),
            ("despedida", Channel(id)) if offered(id) => wanted.farewell.replace(*id).is_some(),
            ("texto-bienvenida", String(value)) => {
                let text = configure::text(value)?;
                wanted.welcome_text.replace(text).is_some()
            }
            ("texto-despedida", String(value)) => {
                let text = configure::text(value)?;
                wanted.farewell_text.replace(text).is_some()
            }
            ("rol-automatico", Role(id)) if data.resolved.roles.contains_key(id) => {
                wanted.role.replace(*id).is_some()
            }
            ("desactivar", String(value)) if OFF.contains(&value.as_str()) => {
                wanted.off.replace(value.clone()).is_some()
            }
            _ => return None,
        };
        if repeated {
            return None;
        }
    }
    Some(Action::Start(wanted))
}

impl Wanted {
    /// Ajustes resultantes. El error es para la persona.
    fn over(self, base: &Config) -> Result<Config, &'static str> {
        const TWICE: &str = "No podés cambiar y desactivar lo mismo en un borrador.";
        const PLACE: &str = "Para cambiar solo el texto, el mensaje tiene que estar activado. Si no, elegí también el canal.";
        let notice = |old: &Option<Notice>,
                      channel: Option<ChannelId>,
                      text: Option<String>,
                      default: &str|
         -> Result<Option<Notice>, &'static str> {
            if channel.is_none() && text.is_none() {
                return Ok(old.clone());
            }
            let channel = channel.or(old.as_ref().map(|old| old.channel));
            let text = text.or_else(|| old.as_ref().map(|old| old.text.clone()));
            let channel = channel.ok_or(PLACE)?;
            let fresh = text.unwrap_or_else(|| default.into());
            // Conserva la imagen y el botón.
            Ok(Some(match old {
                Some(old) if old.text == fresh => Notice {
                    channel,
                    ..old.clone()
                },
                Some(old) => Notice {
                    channel,
                    ..old.clone().with_text(fresh)
                },
                None => Notice::new(channel, fresh),
            }))
        };
        let touched = match self.off.as_deref() {
            Some("bienvenida") => self.welcome.is_some() || self.welcome_text.is_some(),
            Some("despedida") => self.farewell.is_some() || self.farewell_text.is_some(),
            Some(_) => self.role.is_some(),
            None => false,
        };
        if touched {
            return Err(TWICE);
        }
        let mut next = Config {
            welcome: notice(&base.welcome, self.welcome, self.welcome_text, WELCOME)?,
            farewell: notice(&base.farewell, self.farewell, self.farewell_text, FAREWELL)?,
            auto_role: self.role.or(base.auto_role),
        };
        match self.off.as_deref() {
            Some("bienvenida") => next.welcome = None,
            Some("despedida") => next.farewell = None,
            Some(_) => next.auto_role = None,
            None => {}
        }
        Ok(next)
    }
}

/// Una pausa también impide cambiar los ajustes, como en los comandos directos.
fn paused(modules: Modules, from: &Config, to: &Config) -> Option<String> {
    let notices = from.welcome != to.welcome || from.farewell != to.farewell;
    let touched = [
        (Module::Notices, notices),
        (Module::Roles, from.auto_role != to.auto_role),
    ];
    let (module, _) = touched
        .into_iter()
        .find(|(module, touched)| *touched && !modules.enabled(*module))?;
    let name = admin::describe(module).1;
    Some(format!(
        "**{name}** está en pausa. No hice ningún cambio. Reactivalo primero con `/modulos activar`."
    ))
}

/// Lo que cambia entre dos configuraciones, un renglón por ajuste.
fn compare(from: &Config, to: &Config) -> String {
    let place = |notice: &Option<Notice>| match notice {
        Some(notice) => format!("<#{}>", notice.channel),
        None => "desactivada".into(),
    };
    let role = |role: Option<RoleId>| match role {
        Some(role) => format!("<@&{role}>"),
        None => "desactivado".into(),
    };
    let mut text = String::new();
    for (name, old, new) in [
        ("Bienvenida", &from.welcome, &to.welcome),
        ("Despedida", &from.farewell, &to.farewell),
    ] {
        if old == new {
            continue;
        }
        text.push_str(&format!("\n**{name}**: {} → {}", place(old), place(new)));
        let changed = old.as_ref().map(|n| &n.text) != new.as_ref().map(|n| &n.text);
        if let Some(new) = new
            && changed
        {
            let mut shown: String = new.text.chars().take(PREVIEW).collect();
            if shown.len() < new.text.len() {
                shown.push('…');
            }
            text.push_str(&format!("\nTexto: {}", shown.replace('\n', " ")));
        }
    }
    if from.auto_role != to.auto_role {
        let (old, new) = (role(from.auto_role), role(to.auto_role));
        text.push_str(&format!("\n**Rol automático**: {old} → {new}"));
    }
    text
}

/// Motivos por los que los ajustes nuevos no funcionarían. Solo consulta.
async fn problems(
    http: &Http,
    command: &CommandInteraction,
    guild: GuildId,
    from: &Config,
    to: &Config,
) -> serenity::Result<Vec<String>> {
    let server = Server::load(http, guild, command).await?;
    let mut problems = Vec::new();
    let mut channels: Vec<ChannelId> = Vec::new();
    for (old, new) in [(&from.welcome, &to.welcome), (&from.farewell, &to.farewell)] {
        if let Some(new) = new
            && old.as_ref() != Some(new)
            && !channels.contains(&new.channel)
        {
            channels.push(new.channel);
        }
    }
    for channel in channels {
        if !server.can_write(http, channel).await? {
            problems.push(configure::cannot_write(channel));
        }
    }
    if let Some(new) = &to.welcome
        && new.image.is_some()
        && from.welcome.as_ref() != Some(new)
        && !server.can_post(http, new.channel, true).await?
    {
        problems.push(format!(
            "La bienvenida lleva una imagen. Me hace falta **Insertar enlaces** en <#{}>.",
            new.channel
        ));
    }
    if let Some(role) = to.auto_role
        && from.auto_role != to.auto_role
    {
        let actor = http.get_member(guild, command.user.id).await?;
        if let Err(reason) = server.offerable(&actor, role) {
            problems.push(format!("<@&{role}>: {reason}"));
        }
    }
    Ok(problems)
}

fn listed(title: &str, problems: &[String]) -> String {
    let mut text = title.to_owned();
    for problem in problems {
        text.push_str(&format!("\n- {problem}"));
    }
    text
}

impl Drafts {
    #[cfg(test)]
    fn with_clock(clock: impl Fn() -> Duration + Send + Sync + 'static) -> Self {
        Self {
            state: Mutex::default(),
            clock: Box::new(clock),
        }
    }

    /// Descarta lo vencido antes de leer o cambiar nada.
    fn state(&self) -> (MutexGuard<'_, State>, Duration) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let now = (self.clock)();
        let fresh = |since: Duration, life| now.saturating_sub(since) < life;
        state.drafts.retain(|draft| fresh(draft.started, LIFETIME));
        if state.applied.as_ref().is_some_and(|a| !fresh(a.at, UNDO)) {
            state.applied = None;
        }
        (state, now)
    }

    fn find(&self, owner: UserId) -> Option<Draft> {
        let (state, _) = self.state();
        state.drafts.iter().find(|d| d.owner == owner).cloned()
    }

    /// Lo retira para que dos pedidos simultáneos no lo apliquen dos veces.
    fn take(&self, owner: UserId) -> Option<Draft> {
        let (mut state, _) = self.state();
        let index = state.drafts.iter().position(|d| d.owner == owner)?;
        Some(state.drafts.remove(index))
    }

    /// Devuelve un borrador que no se aplicó, salvo que ya haya otro más nuevo.
    fn put_back(&self, draft: Draft) {
        let (mut state, _) = self.state();
        if state.drafts.iter().all(|other| other.owner != draft.owner) {
            state.drafts.push(draft);
        }
    }

    pub fn depart(&self, user: UserId) {
        self.state().0.drafts.retain(|draft| draft.owner != user);
    }

    async fn start(
        &self,
        command: &CommandInteraction,
        store: &Store,
        wanted: Wanted,
        roles: bool,
    ) -> String {
        if !store.can_save() {
            return UNSAVED.into();
        }
        let base = Config::from(&store.get().await);
        let next = match wanted.over(&base) {
            Ok(next) => next,
            Err(reason) => return reason.into(),
        };
        if next == base {
            return format!("{EMPTY} Lo que indicaste ya está configurado así.");
        }
        if next.auto_role != base.auto_role && !roles {
            return NEEDS_ROLES.into();
        }
        if let Some(reason) = paused(store.status().modules, &base, &next) {
            return reason;
        }
        let owner = command.user.id;
        let changes = compare(&base, &next);
        let (mut state, started) = self.state();
        state.drafts.retain(|draft| draft.owner != owner);
        if state.drafts.len() >= MAX_DRAFTS {
            return "Hay demasiados borradores a la vez. Probá de nuevo en unos minutos.".into();
        }
        state.drafts.push(Draft {
            owner,
            base,
            next,
            started,
        });
        format!(
            "**Borrador listo. Todavía no cambié nada.**{changes}\nComprobalo con `/configurar probar` y aplicalo con `/configurar aplicar`. Vence en 15 minutos."
        )
    }

    async fn apply(
        &self,
        http: &Http,
        command: &CommandInteraction,
        guild: GuildId,
        store: &Store,
        roles: bool,
        warning: &str,
    ) -> serenity::Result<String> {
        let Some(draft) = self.take(command.user.id) else {
            return Ok(NONE.into());
        };
        if draft.base.auto_role != draft.next.auto_role && !roles {
            self.put_back(draft);
            return Ok(NEEDS_ROLES.into());
        }
        if let Some(reason) = paused(store.status().modules, &draft.base, &draft.next) {
            self.put_back(draft);
            return Ok(reason);
        }
        let found = problems(http, command, guild, &draft.base, &draft.next).await;
        match found {
            Ok(found) if found.is_empty() => {}
            Ok(found) => {
                self.put_back(draft);
                return Ok(listed("**No apliqué el borrador.**", &found));
            }
            Err(error) => {
                self.put_back(draft);
                return Err(error);
            }
        }
        let Draft { base, next, .. } = draft.clone();
        match replace(store, &base, &next).await {
            Err(error) => {
                self.put_back(draft);
                Ok(error.into())
            }
            Ok(false) => Ok(CONFLICT.into()),
            Ok(true) => {
                let changes = compare(&base, &next);
                let (mut state, at) = self.state();
                state.applied = Some(Applied {
                    before: base,
                    after: next,
                    at,
                });
                Ok(format!(
                    "**Listo. Apliqué el borrador.**{changes}\nPodés deshacerlo durante 24 horas con `/configurar revertir`.{warning}"
                ))
            }
        }
    }

    async fn undo(
        &self,
        http: &Http,
        command: &CommandInteraction,
        guild: GuildId,
        store: &Store,
        roles: bool,
    ) -> serenity::Result<String> {
        let Some(applied) = self.state().0.applied.clone() else {
            return Ok(NOTHING.into());
        };
        let Applied { before, after, .. } = &applied;
        if before.auto_role != after.auto_role && !roles {
            return Ok(NEEDS_ROLES.into());
        }
        if let Some(reason) = paused(store.status().modules, after, before) {
            return Ok(reason);
        }
        // Lo que antes servía puede haber dejado de servir.
        let found = problems(http, command, guild, after, before).await?;
        if !found.is_empty() {
            return Ok(listed("**No revertí los ajustes.**", &found));
        }
        match replace(store, after, before).await {
            Err(error) => Ok(error.into()),
            Ok(false) => Ok(CHANGED.into()),
            Ok(true) => {
                let (mut state, _) = self.state();
                if state.applied.as_ref() == Some(&applied) {
                    state.applied = None;
                }
                let changes = compare(after, before);
                Ok(format!(
                    "**Listo. Volví a los ajustes anteriores.**{changes}"
                ))
            }
        }
    }

    /// Atiende `/configurar`. `roles` indica si la persona puede gestionar roles.
    pub async fn run(
        &self,
        http: &Http,
        command: &CommandInteraction,
        guild: GuildId,
        store: &Store,
        roles: bool,
        warning: &str,
    ) -> serenity::Result<String> {
        match parse(command) {
            None => Ok(INVALID.into()),
            Some(Action::Start(wanted)) => Ok(self.start(command, store, wanted, roles).await),
            Some(Action::Review) => {
                let Some(draft) = self.find(command.user.id) else {
                    return Ok(NONE.into());
                };
                if Config::from(&store.get().await) != draft.base {
                    return Ok(CONFLICT.into());
                }
                let changes = compare(&draft.base, &draft.next);
                Ok(format!("**Cambios sin aplicar**{changes}"))
            }
            Some(Action::Test) => {
                let Some(draft) = self.find(command.user.id) else {
                    return Ok(NONE.into());
                };
                let found = problems(http, command, guild, &draft.base, &draft.next).await?;
                Ok(if found.is_empty() {
                    format!(
                        "**No encontré problemas en el borrador.** Todavía no lo apliqué.{warning}"
                    )
                } else {
                    listed("**El borrador tiene problemas.**", &found)
                })
            }
            Some(Action::Apply) => {
                self.apply(http, command, guild, store, roles, warning)
                    .await
            }
            Some(Action::Undo) => self.undo(http, command, guild, store, roles).await,
        }
    }
}

/// Cambia los ajustes solo si siguen siendo los esperados. Los demás no se tocan.
async fn replace(store: &Store, expected: &Config, next: &Config) -> Result<bool, &'static str> {
    store
        .update(|settings| {
            if Config::from(settings) != *expected {
                return (None, false);
            }
            let mut changed = settings.clone();
            next.clone().write(&mut changed);
            (Some(changed), true)
        })
        .await
}
