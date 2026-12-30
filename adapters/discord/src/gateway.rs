// SPDX-License-Identifier: AGPL-3.0-only
//! Conexión permanente con Discord. Recibe comandos, botones e ingresos de miembros.
use std::{collections::HashSet, sync::Arc, time::Duration};

use bot_application::{Application, Capabilities, Operation, Reply, SessionEvent};
use serenity::all::{
    ClientBuilder, CommandInteraction, ComponentInteraction, Context, CreateAllowedMentions,
    EditInteractionResponse, EventHandler, GatewayError, GatewayIntents, GuildId,
    GuildMemberUpdateEvent, Http, Interaction, Member, Ready, ResumedEvent, StatusCode, User,
    UserId,
};
use serenity::async_trait;
use tokio::{sync::Mutex, time::timeout};

use crate::{
    Mode, birthdays, config, config::Config, configure, members, moderation, report, roles,
    settings::Store,
};
use crate::{settings, settings::Settings, translate, vault::Vault};

#[cfg(test)]
mod tests;

struct Gateway {
    app: Application,
    guild: GuildId,
    mode: Mode,
    store: Store,
    /// Solo existe en modo servidor y con una clave.
    vault: Option<Arc<Vault>>,
    /// Discord solo avisa quién entra y sale si la aplicación tiene habilitado ese permiso.
    sees_members: bool,
    /// Personas que todavía no aceptaron las reglas. Reciben el rol automático al hacerlo.
    screening: Mutex<HashSet<UserId>>,
}

/// Avisa a Discord que la respuesta va a demorar. Si falla, no se debe actuar.
async fn acknowledged(deferral: impl Future<Output = serenity::Result<()>>) -> bool {
    match timeout(Duration::from_millis(2500), deferral).await {
        Ok(Ok(())) => return true,
        Ok(Err(error)) => report("responder a la interacción", error),
        Err(_) => eprintln!("Se agotó el plazo local de respuesta."),
    }
    false
}

pub fn explain(error: serenity::Error) -> String {
    let forbidden = matches!(&error, serenity::Error::Http(http)
        if http.status_code() == Some(StatusCode::FORBIDDEN));
    report("ejecutar la acción", error);
    if forbidden {
        "Discord no me lo permitió. Revisá mis permisos y que mi rol esté por encima de la persona o del rol elegido."
    } else {
        "No pude confirmar la acción. Revisá el resultado en el servidor antes de repetirla."
    }
    .into()
}

impl Gateway {
    /// Explica por qué los ajustes todavía no tendrían efecto.
    fn warning(&self) -> &'static str {
        match self.mode {
            Mode::Private(_) => "\n⚠️ En la prueba privada no actúo cuando entra o sale gente.",
            Mode::Public(_) if !self.sees_members => {
                "\n⚠️ Todavía no va a funcionar. Activá **Server Members Intent** en el portal de Discord, en tu aplicación → Bot, y reiniciá el bot."
            }
            Mode::Public(_) => "",
        }
    }

    fn edit(&self, result: serenity::Result<String>) -> EditInteractionResponse {
        let text = result.unwrap_or_else(explain);
        EditInteractionResponse::new()
            .content(translate::with_footer(text, &self.mode))
            .allowed_mentions(CreateAllowedMentions::new())
    }

    async fn on_command(&self, http: &Http, command: &CommandInteraction) {
        let Some((operation, capabilities)) = translate::request(command, self.guild) else {
            return;
        };
        let reply = self.app.execute(operation, capabilities);
        if reply != Reply::Authorized {
            // Estas respuestas son inmediatas. Las acciones avisan antes que van a demorar.
            let response = translate::response(reply, &self.mode);
            acknowledged(command.create_response(http, response)).await;
            return;
        }
        if !acknowledged(command.defer_ephemeral(http)).await {
            return;
        }
        let result = match operation {
            Operation::Moderate(_) => moderation::run(http, command, self.guild).await,
            Operation::OwnBirthday => {
                Ok(birthdays::run(command, &self.store, self.vault.as_deref()).await)
            }
            _ => {
                let birthdays = self.vault.is_some();
                let (store, warning) = (&self.store, self.warning());
                configure::run(http, command, self.guild, store, warning, birthdays).await
            }
        };
        if let Err(error) = command.edit_response(http, self.edit(result)).await {
            report("informar el resultado", error);
        }
    }

    async fn on_button(&self, http: &Http, button: &ComponentInteraction) {
        if button.guild_id != Some(self.guild) {
            return;
        }
        let Some(role) = roles::from_button(&button.data.custom_id) else {
            return;
        };
        let reply = self
            .app
            .execute(Operation::ChooseRole, Capabilities::default());
        if reply != Reply::Authorized || !acknowledged(button.defer_ephemeral(http)).await {
            return;
        }
        let result = roles::toggle(http, self.guild, button, role).await;
        if let Err(error) = button.edit_response(http, self.edit(result)).await {
            report("informar el resultado", error);
        }
    }

    /// Ajustes que corresponde aplicar a un aviso de miembros. La prueba privada los ignora.
    async fn member_settings(&self, guild: GuildId, user: &User) -> Option<Settings> {
        let applies = guild == self.guild && !user.bot && matches!(self.mode, Mode::Public(_));
        if applies {
            Some(self.store.get().await)
        } else {
            None
        }
    }

    async fn on_join(&self, http: &Http, member: &Member) {
        let Some(settings) = self.member_settings(member.guild_id, &member.user).await else {
            return;
        };
        if member.pending && settings.auto_role.is_some() {
            self.screening.lock().await.insert(member.user.id);
        }
        members::joined(http, &settings, member).await;
    }

    async fn on_update(&self, http: &Http, event: &GuildMemberUpdateEvent) {
        if event.pending || !self.screening.lock().await.remove(&event.user.id) {
            return;
        }
        if let Some(settings) = self.member_settings(event.guild_id, &event.user).await {
            members::accepted_rules(http, &settings, self.guild, event.user.id).await;
        }
    }

    async fn on_leave(&self, http: &Http, guild: GuildId, user: &User) {
        if guild != self.guild {
            return;
        }
        self.screening.lock().await.remove(&user.id);
        if let Some(vault) = &self.vault
            && let Err(error) = vault.remove(user.id).await
        {
            eprintln!("{error}");
        }
        if let Some(settings) = self.member_settings(guild, user).await {
            members::left(http, &settings, guild, user).await;
        }
    }
}

#[async_trait]
impl EventHandler for Gateway {
    async fn ready(&self, _: Context, _: Ready) {
        self.app.observe(SessionEvent::Started);
        println!("Sesión iniciada.");
    }

    async fn resume(&self, _: Context, _: ResumedEvent) {
        self.app.observe(SessionEvent::Resumed);
        println!("Sesión reanudada.");
    }

    async fn interaction_create(&self, ctx: Context, interaction: Interaction) {
        match interaction {
            Interaction::Command(command) if self.mode.allows(command.user.id) => {
                self.on_command(&ctx.http, &command).await;
            }
            Interaction::Component(button) if self.mode.allows(button.user.id) => {
                self.on_button(&ctx.http, &button).await;
            }
            _ => {}
        }
    }

    async fn guild_member_addition(&self, ctx: Context, member: Member) {
        self.on_join(&ctx.http, &member).await;
    }

    async fn guild_member_update(
        &self,
        ctx: Context,
        _: Option<Member>,
        _: Option<Member>,
        event: GuildMemberUpdateEvent,
    ) {
        self.on_update(&ctx.http, &event).await;
    }

    async fn guild_member_removal(
        &self,
        ctx: Context,
        guild: GuildId,
        user: User,
        _: Option<Member>,
    ) {
        self.on_leave(&ctx.http, guild, &user).await;
    }
}

async fn private_owner(token: &str) -> serenity::Result<UserId> {
    let app = Http::new(token).get_current_application_info().await?;
    app.team
        .map(|team| team.owner_user_id)
        .or_else(|| app.owner.map(|user| user.id))
        .ok_or(serenity::Error::Other(
            "No se pudo identificar al propietario.",
        ))
}

pub async fn run(config: Config, store: Store) -> serenity::Result<()> {
    let mode = match config.source {
        Some(url) => Mode::Public(url),
        None => Mode::Private(private_owner(&config.token).await?),
    };
    let vault = match mode {
        Mode::Public(_) => open_vault(config.guild)
            .inspect_err(|reason| eprintln!("{reason} Continúo sin los cumpleaños."))
            .ok(),
        Mode::Private(_) => None,
    };
    let http = || Http::new(&config.token);
    stay_connected(http, config.guild, &mode, &store, vault).await
}

fn open_vault(guild: GuildId) -> Result<Arc<Vault>, &'static str> {
    let directory = settings::directory().ok_or("Falta definir BOT_DATA_DIR.")?;
    Vault::open(&directory, guild, config::data_key()?).map(Arc::new)
}

async fn stay_connected(
    http: impl Fn() -> Http,
    guild: GuildId,
    mode: &Mode,
    store: &Store,
    vault: Option<Arc<Vault>>,
) -> serenity::Result<()> {
    let stop = tokio::signal::ctrl_c();
    tokio::pin!(stop);
    let mut sees_members = true;
    loop {
        let intents = if sees_members {
            GatewayIntents::GUILD_MEMBERS
        } else {
            GatewayIntents::empty()
        };
        let mut client = ClientBuilder::new_with_http(http(), intents)
            .event_handler(Gateway {
                app: Application::default(),
                guild,
                mode: mode.clone(),
                store: store.clone(),
                vault: vault.clone(),
                sees_members,
                screening: Mutex::default(),
            })
            .await?;
        let shards = client.shard_manager.clone();
        let http = client.http.clone();
        let result = tokio::select! {
            result = client.start() => result,
            never = birthdays::greet_daily(&http, guild, store, vault.as_deref()) => match never {},
            signal = &mut stop => {
                signal?;
                shards.shutdown_all().await;
                return Ok(());
            }
        };
        match result {
            // Un ajuste del portal no debe dejar al servidor sin moderación.
            Err(serenity::Error::Gateway(GatewayError::DisallowedGatewayIntents))
                if sees_members =>
            {
                eprintln!("Falta activar Server Members Intent en el portal de Discord.");
                eprintln!("Continúo sin bienvenida, despedida ni rol automático.");
                sees_members = false;
            }
            result => return result,
        }
    }
}
