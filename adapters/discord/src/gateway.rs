// SPDX-License-Identifier: AGPL-3.0-only
//! Conexión permanente con Discord. Recibe comandos, botones, ingresos y avisos de mensajes.
use std::{collections::HashSet, convert::Infallible, io, sync::Arc, time::Duration};

use bot_application::{
    Access, Application, Capabilities, DirectoryAction, FormAction, Operation, Reply, SessionEvent,
    Setting, VerificationAction,
    access::{Function, Granted, Holder},
    activity::{Activity, ActivityEvent},
    modules::Module,
};
use serenity::all::{
    ClientBuilder, CommandInteraction, ComponentInteraction, Context, CreateAllowedMentions,
    EditInteractionResponse, EventHandler, GatewayError, GatewayIntents, GuildId,
    GuildMemberUpdateEvent, Http, Interaction, Member, Message, ModalInteraction, Ready,
    ResumedEvent, StatusCode, Timestamp, User, UserId,
};
use serenity::async_trait;
use tokio::{
    sync::{Mutex, Notify},
    time::{sleep, timeout},
};

use crate::{
    Mode, absences, access_admin, access_store::AccessStore, admin, antiraid, antispam::AntiSpam,
    appeals, appeals::Inbox, attention_store::AttentionStore, automod, birthdays, case_notices,
    cases::CaseStore, channels, community, community_store::CommunityStore, config, config::Config,
    configure, containment_store::ContainmentStore, diagnostic_checks::Instance, diagnostics,
    directory, draft::Drafts, drawing, entry_store, entry_store::EntryStore, faq, forms,
    history_store::HistoryStore, info, instance_report, inventory, invitations, member_roles,
    member_roles::Press, members, moderation, notices, privacy, purge, record, reminders, report,
    role_admin, roles, sanctions, sanctions::Jobs, settings::Store,
};
use crate::{
    dispatch::Dispatches,
    settings,
    settings::Settings,
    tickets,
    translate::{self, Features},
    utilities,
    vault::Vault,
    verification,
    warnings::Warnings,
};

#[cfg(test)]
mod tests;

pub const NEEDS_INTENT: &str = "\n⚠️ Todavía no va a funcionar. Activá **Server Members Intent** en el portal de Discord, en tu aplicación → Bot, y reiniciá el bot.";

const PAUSED: &str = "\n⏸️ Bienvenida, despedida o roles están en pausa. Consultá `/modulos ver`.";

const PRIVATE_SAFETY: &str = "El antispam y las advertencias no funcionan en la prueba privada.";

const PRIVATE_DIAGNOSTICS: &str = "El diagnóstico no funciona en la prueba privada.";

const PRIVATE_DATA: &str =
    "Los accesos, el historial y los datos personales no se usan en la prueba privada.";

const NO_REVIEWS: &str = "Las denuncias y apelaciones no están disponibles en esta instalación. Contactá por otro medio a la administración del servidor.";

const NO_PENALTIES: &str = "Las sanciones temporales no están disponibles en esta instalación. Hacen falta una carpeta y una clave de datos. La ventana o el registro del bot indica el motivo.";

const NO_CONTAINMENT: &str = "Las restricciones de canales no están disponibles en esta instalación. Hacen falta una carpeta y una clave de datos. La ventana o el registro del bot indica el motivo.";

const NO_ENTRY: &str = "La verificación y los paneles de `/roles` no están disponibles en esta instalación. Hacen falta una carpeta y una clave de datos. La ventana o el registro del bot indica el motivo.";

const NO_COMMUNITY: &str = "El directorio, las invitaciones y las ausencias no están disponibles en esta instalación. Hacen falta una carpeta y una clave de datos. La ventana o el registro del bot indica el motivo.";

const NO_ATTENTION: &str = "Los formularios y las preguntas frecuentes no están disponibles en esta instalación. Hacen falta una carpeta y una clave de datos. La ventana o el registro del bot indica el motivo.";

/// Sin leer las reglas entre roles, un panel viejo podría dejar dos roles incompatibles.
const CLOSED_RULES: &str = "No puedo leer las reglas de los roles de esta comunidad, así que no cambié nada. Avisale a la administración.";

/// Margen para despedirse de Discord y terminar los envíos antes de guardar lo pendiente.
const CLOSING: Duration = Duration::from_secs(3);

/// Pausa entre dos limpiezas de los datos vencidos.
const UPKEEP: Duration = Duration::from_secs(60);

struct Gateway {
    app: Arc<Application>,
    /// Recuentos de esta comunidad. No guarda quién hizo cada cosa.
    activity: Arc<Activity>,
    /// Avisa que hubo una sesión. Recién entonces empiezan las tareas periódicas.
    ready: Arc<Notify>,
    guild: GuildId,
    mode: Mode,
    store: Store,
    /// Solo existe en modo servidor y con una clave.
    vault: Option<Arc<Vault>>,
    /// Casos privados de soporte, con las mismas condiciones.
    cases: Option<Arc<CaseStore>>,
    /// Funciones concedidas con `/acceso`, con las mismas condiciones.
    grants: Option<Arc<AccessStore>>,
    /// Historial de moderación, con las mismas condiciones.
    history: Option<Arc<HistoryStore>>,
    /// Denuncias y apelaciones, con las mismas condiciones.
    inbox: Option<Arc<Inbox>>,
    /// Sanciones con vencimiento, con las mismas condiciones.
    jobs: Option<Arc<Jobs>>,
    /// Restricciones de canales y vigilancia del servidor, con las mismas condiciones.
    containment: Option<Arc<ContainmentStore>>,
    /// Verificación, paneles y roles con vencimiento, con las mismas condiciones.
    entry: Option<Arc<EntryStore>>,
    /// Directorio, invitaciones y ausencias, con las mismas condiciones.
    community: Option<Arc<CommunityStore>>,
    /// Formularios y preguntas frecuentes, con las mismas condiciones.
    attention: Option<Arc<AttentionStore>>,
    /// Discord solo avisa quién entra y sale si la aplicación tiene habilitado ese permiso.
    sees_members: bool,
    /// Personas que todavía no aceptaron las reglas. Reciben el rol automático al hacerlo.
    screening: Mutex<HashSet<UserId>>,
    safety: Safety,
}

/// Estado temporal de moderación y borradores de ajustes. Se conserva al reconectar y nunca se escribe en el disco.
#[derive(Clone, Default)]
struct Safety {
    departures: Arc<crate::attendance::Departures>,
    antispam: Arc<AntiSpam>,
    warnings: Arc<Warnings>,
    drafts: Arc<Drafts>,
    watch: Arc<antiraid::Watch>,
    /// Vistas previas de `/purga` sin confirmar.
    purges: Arc<purge::Plans>,
    rules: Arc<automod::Board>,
}

impl Safety {
    async fn depart(&self, user: UserId) {
        self.antispam.depart(user);
        self.warnings.depart(user).await;
        self.drafts.depart(user);
        self.purges.retain(|(owner, _)| *owner != user);
        self.rules.tidy(Some(user));
    }

    /// Retira los datos vencidos de forma periódica. No necesita una sesión.
    async fn tidy(&self, every: Duration) -> Infallible {
        loop {
            sleep(every).await;
            self.departures
                .tidy(instance_report::millis(Timestamp::now()));
            self.antispam.cleanup();
            self.warnings.cleanup().await;
            self.purges.retain(|_| true);
            self.rules.tidy(None);
        }
    }
}

/// Los mensajes llegan sin su texto. La prueba privada no los pide.
fn intents(mode: &Mode, sees_members: bool) -> GatewayIntents {
    let mut intents = GatewayIntents::empty();
    intents.set(GatewayIntents::GUILD_MEMBERS, sees_members);
    intents.set(
        GatewayIntents::GUILD_MESSAGES,
        matches!(mode, Mode::Public(_)),
    );
    intents
}

/// La prueba privada no lee, modifica ni publica la agenda.
fn keeps_agenda(mode: &Mode, store: &Store) -> bool {
    matches!(mode, Mode::Public(_)) && store.can_save()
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
            Mode::Public(_) if !self.sees_members => NEEDS_INTENT,
            Mode::Public(_) => "",
        }
    }

    fn features(&self) -> Features {
        Features {
            acts: true,
            saves: self.store.can_save(),
            birthdays: self.vault.is_some(),
            agenda: keeps_agenda(&self.mode, &self.store),
            support: self.desk().is_some(),
            history: self.history().is_some(),
            reviews: self.reviews().is_some(),
            penalties: self.penalties().is_some(),
            containment: self.containment().is_some(),
            entry: self.entry().is_some(),
            community: self.community().is_some(),
            attention: self.attention().is_some(),
            greetings: self.store.status().greets,
            warning: self.warning(),
        }
    }

    /// La prueba privada no atiende casos, aunque exista el almacén.
    fn desk(&self) -> Option<&CaseStore> {
        self.cases
            .as_deref()
            .filter(|_| matches!(self.mode, Mode::Public(_)))
    }

    /// La prueba privada tampoco usa accesos concedidos.
    fn grants(&self) -> Option<&AccessStore> {
        self.grants
            .as_deref()
            .filter(|_| matches!(self.mode, Mode::Public(_)))
    }

    fn access(&self, capabilities: Capabilities, granted: Granted) -> Access {
        Access {
            capabilities,
            granted,
            modules: self.store.status().modules,
        }
    }

    /// La prueba privada no guarda casos.
    fn history(&self) -> Option<&HistoryStore> {
        self.history
            .as_deref()
            .filter(|_| matches!(self.mode, Mode::Public(_)))
    }

    /// Denuncias y apelaciones. Necesitan el historial para saber quién sancionó.
    fn reviews(&self) -> Option<(&Inbox, &HistoryStore)> {
        self.inbox.as_deref().zip(self.history())
    }

    /// Sanciones con vencimiento. Cada una pertenece a un caso del historial.
    fn penalties(&self) -> Option<(&Jobs, &HistoryStore)> {
        self.jobs.as_deref().zip(self.history())
    }

    /// La prueba privada no restringe canales ni vigila el servidor.
    fn containment(&self) -> Option<&ContainmentStore> {
        self.containment
            .as_deref()
            .filter(|_| matches!(self.mode, Mode::Public(_)))
    }

    /// La prueba privada no guarda paneles ni verifica a nadie.
    fn entry(&self) -> Option<&EntryStore> {
        self.entry
            .as_deref()
            .filter(|_| matches!(self.mode, Mode::Public(_)))
    }

    /// La prueba privada no guarda el directorio, las invitaciones ni las ausencias.
    fn community(&self) -> Option<&CommunityStore> {
        self.community
            .as_deref()
            .filter(|_| matches!(self.mode, Mode::Public(_)))
    }

    /// La prueba privada no guarda formularios ni preguntas.
    fn attention(&self) -> Option<&AttentionStore> {
        self.attention
            .as_deref()
            .filter(|_| matches!(self.mode, Mode::Public(_)))
    }

    /// Discord avisa los ingresos de esta comunidad y el bot los atiende.
    fn follows(&self, guild: GuildId, user: &User) -> bool {
        guild == self.guild && !user.bot && matches!(self.mode, Mode::Public(_))
    }

    fn sees_joins(&self) -> bool {
        self.sees_members && matches!(self.mode, Mode::Public(_))
    }

    fn edit(&self, result: serenity::Result<String>) -> EditInteractionResponse {
        let text = result.unwrap_or_else(explain);
        EditInteractionResponse::new()
            .content(translate::with_footer(text, &self.mode))
            .allowed_mentions(CreateAllowedMentions::new())
    }

    async fn on_command(&self, http: &Http, command: &CommandInteraction) {
        // Antes de esperar nada, para que la cuenta parta del momento del pedido.
        let arrival = instance_report::millis(Timestamp::now());
        let received = now().max(0).unsigned_abs();
        let Some((operation, capabilities)) = translate::request(command, self.guild) else {
            return;
        };
        self.activity.observe(ActivityEvent::Command);
        let mut granted = access_admin::granted(self.grants(), command, now());
        // Un rol de un área atiende sus casos. Cada pedido vuelve a comprobar cuáles.
        if let (Some(cases), Some(member)) = (self.desk(), &command.member)
            && cases.attends(member.roles.iter().map(|role| role.get()))
        {
            granted.set(Function::Support, true);
        }
        if tickets::switches(command) {
            // Una concesión permite atender los casos, no abrir ni cerrar el servicio.
            granted.set(Function::Support, false);
        }
        let access = self.access(capabilities, granted);
        let reply = self.app.execute(operation, access);
        if reply != Reply::Authorized {
            // Estas respuestas son inmediatas. Las acciones avisan antes que van a demorar.
            let features = self.features();
            let response = translate::response(command, reply, &self.mode, &features, received);
            acknowledged(command.create_response(http, response)).await;
            return;
        }
        if !acknowledged(command.defer_ephemeral(http)).await {
            return;
        }
        let mut attachment = None;
        let (mut embed, mut button) = (None, None);
        let result = match operation {
            Operation::Moderate(_) | Operation::Purge if matches!(self.mode, Mode::Public(_))
                && self.history().is_none()
                && missing_history_blocks(settings::directory().as_deref(), self.guild) => {
                Ok("No pude abrir el historial existente. No apliqué la medida. Revisá el archivo y la clave de datos.".into())
            }
            Operation::Moderate(_) => {
                moderation::run(http, command, self.guild, self.history()).await
            }
            Operation::OwnBirthday => {
                let vault = self.vault.as_deref();
                let time = Timestamp::now();
                Ok(birthdays::run(http, self.guild, command, &self.store, vault, time).await)
            }
            Operation::ManageModules => Ok(admin::run(command, &self.store).await),
            Operation::ReadProtection => {
                Ok(admin::report(self.activity.snapshot(), self.sees_joins()))
            }
            Operation::Community(action) => community::run(http, command, action).await,
            Operation::Draw(action) => drawing::run(http, command, action).await,
            Operation::Schedule(_) if !keeps_agenda(&self.mode, &self.store) => {
                Ok(match self.mode {
                    Mode::Private(_) => translate::PRIVATE_AGENDA.into(),
                    Mode::Public(_) => settings::UNSAVED.into(),
                })
            }
            Operation::Schedule(action) => Ok(reminders::run(command, action, &self.store).await),
            Operation::Support(scope) => Ok(match self.desk() {
                Some(store) => {
                    let desk = tickets::Desk {
                        departures: &self.safety.departures,
                        http,
                        command,
                        guild: self.guild,
                        store,
                        grants: self.grants(),
                    };
                    let answer = Box::pin(desk.run(scope)).await;
                    attachment = answer.file;
                    answer.text
                }
                None => translate::without_support(&self.mode).into(),
            }),
            Operation::AntiSpam | Operation::ReviewWarnings | Operation::MyWarnings
                if matches!(self.mode, Mode::Private(_)) =>
            {
                Ok(PRIVATE_SAFETY.into())
            }
            Operation::Diagnose | Operation::OwnAccess if matches!(self.mode, Mode::Private(_)) => {
                Ok(PRIVATE_DIAGNOSTICS.into())
            }
            Operation::ManageAccess
            | Operation::OwnData
            | Operation::ManageRecord
            | Operation::ReviewCases
            | Operation::Reports
            | Operation::Appeals
            | Operation::Penalties(_)
            | Operation::Channels(_)
            | Operation::AntiRaid(_)
            | Operation::Integrity
            | Operation::Verification(_)
            | Operation::Roles(_)
            | Operation::Purge
            | Operation::AutoMod(_)
            | Operation::Directory(_)
            | Operation::Invites
            | Operation::Absence
            | Operation::Forms(_)
            | Operation::Faq(_)
                if matches!(self.mode, Mode::Private(_)) =>
            {
                Ok(PRIVATE_DATA.into())
            }
            Operation::ManageAccess => {
                Ok(access_admin::run(command, self.guild, self.grants(), now()).await)
            }
            Operation::ManageRecord => Ok(record::run(command, self.history(), now()).await),
            Operation::ReviewCases => Ok(record::cases(command, self.history(), now()).await),
            Operation::Reports | Operation::Appeals => Ok(match self.reviews() {
                Some((inbox, history)) => {
                    // Cualquier persona puede escribir. Solo el equipo revisa.
                    let staff = capabilities.timeout_members;
                    appeals::run(command, inbox, history, staff, now()).await
                }
                None => NO_REVIEWS.into(),
            }),
            Operation::Penalties(_) => match self.penalties() {
                Some((jobs, history)) => {
                    sanctions::run(http, command, self.guild, jobs, history, now()).await
                }
                None => Ok(NO_PENALTIES.into()),
            },
            Operation::Channels(_) | Operation::AntiRaid(_) | Operation::Integrity => {
                match self.containment() {
                    Some(store) => {
                        let desk = channels::Desk {
                            http,
                            command,
                            guild: self.guild,
                            store,
                            now: now(),
                        };
                        let watch = &self.safety.watch;
                        // Fuera de la pila. Atienden varios canales y ocupan mucho lugar.
                        match operation {
                            Operation::Channels(_) => Box::pin(channels::run(&desk)).await,
                            Operation::Integrity => Box::pin(inventory::run(&desk)).await,
                            _ => Box::pin(antiraid::run(&desk, watch, self.sees_joins())).await,
                        }
                    }
                    None => Ok(NO_CONTAINMENT.into()),
                }
            }
            Operation::Verification(_) | Operation::Roles(_) => match self.entry() {
                Some(store) if matches!(operation, Operation::Roles(_)) => {
                    let desk = role_admin::Desk {
                        http,
                        command,
                        guild: self.guild,
                        store,
                        now: now(),
                    };
                    Box::pin(role_admin::run(&desk)).await
                }
                Some(store) => {
                    let desk = verification::Desk {
                        http,
                        command,
                        guild: self.guild,
                        store,
                        containment: self.containment(),
                        now: now(),
                    };
                    Box::pin(verification::run(&desk)).await
                }
                None => Ok(NO_ENTRY.into()),
            },
            Operation::Purge => {
                let desk = purge::Desk {
                    http,
                    command,
                    guild: self.guild,
                    store: &self.store,
                    history: self.history(),
                    plans: &self.safety.purges,
                };
                Box::pin(purge::run(&desk)).await
            }
            Operation::AutoMod(_) => {
                let desk = automod::Desk {
                    http,
                    command,
                    guild: self.guild,
                    store: &self.store,
                    board: &self.safety.rules,
                };
                Box::pin(automod::run(&desk)).await
            }
            Operation::Directory(_) | Operation::Invites | Operation::Absence => {
                Ok(match self.community() {
                    Some(store) => match operation {
                        Operation::Invites => {
                            let desk = invitations::Desk {
                                http,
                                command,
                                guild: self.guild,
                                store,
                                sees_joins: self.sees_joins(),
                                now: now(),
                            };
                            Box::pin(desk.run()).await
                        }
                        Operation::Absence => absences::run(command, store, now()).await,
                        _ => Box::pin(self.guide(http, store).run(command)).await,
                    },
                    None => NO_COMMUNITY.into(),
                })
            }
            Operation::Forms(_) | Operation::Faq(_) => Ok(match self.attention() {
                Some(store) if matches!(operation, Operation::Forms(_)) => {
                    let desk = forms::Desk {
                        departures: &self.safety.departures,
                        http,
                        command,
                        guild: self.guild,
                        store,
                        now: now(),
                    };
                    let shown = Box::pin(desk.run()).await;
                    embed = shown.embed;
                    shown.text
                }
                Some(store) => {
                    let desk = faq::Desk {
                        departures: &self.safety.departures,
                        http,
                        command,
                        guild: self.guild,
                        store,
                        now: now(),
                    };
                    Box::pin(desk.run()).await
                }
                None => NO_ATTENTION.into(),
            }),
            Operation::Utility => {
                Ok(Box::pin(utilities::run(http, self.guild, command, now())).await)
            }
            Operation::Configure(Setting::Notices) if notices::handles(command) => {
                let (guide, warning) = (self.community().is_some(), self.warning());
                let shown =
                    notices::run(http, command, self.guild, &self.store, guide, warning).await;
                shown.map(|shown| {
                    (embed, button) = (shown.embed, shown.button);
                    shown.text
                })
            }
            Operation::Info => info::run(http, command, self.guild).await,
            Operation::OwnData => {
                let sources = privacy::Sources {
                    vault: self.vault.as_deref(),
                    cases: self.desk(),
                    access: self.grants(),
                    history: self.history(),
                    entry: self.entry(),
                    community: self.community(),
                    attention: self.attention(),
                    warnings: &self.safety.warnings,
                };
                let (text, file) = Box::pin(privacy::run(http, command, self.guild, &sources, now())).await;
                attachment = file;
                Ok(text)
            }
            Operation::Draft => {
                let roles = capabilities.configure_roles;
                let (drafts, warning) = (&self.safety.drafts, self.warning());
                let store = &self.store;
                drafts
                    .run(http, command, self.guild, store, roles, warning)
                    .await
            }
            Operation::Diagnose => {
                let instance = Instance {
                    store: &self.store,
                    sees_members: self.sees_members,
                    birthdays: self.vault.is_some(),
                    cases: self.desk().is_some(),
                    history: self.history().is_some(),
                    grants: self.grants().map(|grants| grants.valid(now())),
                };
                Ok(diagnostics::run(http, command, self.guild, &instance, arrival).await)
            }
            Operation::OwnAccess => Ok(diagnostics::own_access(command, access)),
            Operation::AntiSpam => {
                let antispam = &self.safety.antispam;
                antispam.run(http, command, self.guild, &self.store).await
            }
            Operation::ReviewWarnings | Operation::MyWarnings => {
                let warnings = &self.safety.warnings;
                warnings.run(http, command, self.guild, &self.store).await
            }
            _ => {
                let birthdays = self.vault.is_some();
                let modules = self.store.status().modules;
                let mut warning = self.warning().to_owned();
                // La consulta general muestra ajustes que pueden estar en pausa.
                if operation == Operation::Configure(Setting::Messages)
                    && !(modules.enabled(Module::Notices) && modules.enabled(Module::Roles))
                {
                    warning.push_str(PAUSED);
                }
                configure::run(http, command, self.guild, &self.store, &warning, birthdays).await
            }
        };
        let mut answer = self.edit(result);
        if let Some(file) = attachment {
            answer = answer.new_attachment(file);
        }
        if let Some(embed) = embed {
            answer = answer.embed(embed);
        }
        if let Some(button) = button {
            answer = answer.components(vec![button]);
        }
        if let Err(error) = command.edit_response(http, answer).await {
            report("informar el resultado", error);
        }
    }

    async fn on_button(&self, http: &Http, button: &ComponentInteraction) {
        if button.guild_id != Some(self.guild) {
            return;
        }
        if directory::pressed(button) {
            self.on_guide(http, button).await;
            return;
        }
        if let Some(seen) = forms::pressed(button) {
            self.on_form(http, button, seen).await;
            return;
        }
        let Some(press) = member_roles::pressed(button) else {
            return;
        };
        let access = self.access(Capabilities::default(), Granted::NONE);
        let allowed = match press {
            Press::Accept { .. } => {
                let accept = Operation::Verification(VerificationAction::Accept);
                match self.app.execute(accept, access) {
                    Reply::Denied(denial) => Err(denial),
                    _ => Ok(()),
                }
            }
            _ => self.app.authorize_role(access),
        };
        if let Err(denial) = allowed {
            let response = translate::refusal(denial, &self.mode);
            acknowledged(button.create_response(http, response)).await;
            return;
        }
        if !acknowledged(button.defer_ephemeral(http)).await {
            return;
        }
        let result = Box::pin(self.press(http, button, press)).await;
        if let Err(error) = button.edit_response(http, self.edit(result)).await {
            report("informar el resultado", error);
        }
    }

    fn guide<'a>(&self, http: &'a Http, store: &'a CommunityStore) -> directory::Desk<'a> {
        directory::Desk {
            http,
            guild: self.guild,
            store,
        }
    }

    /// Botón de la bienvenida. Muestra el directorio en privado, sin mensajes directos.
    async fn on_guide(&self, http: &Http, button: &ComponentInteraction) {
        let access = self.access(Capabilities::default(), Granted::NONE);
        let read = Operation::Directory(DirectoryAction::Read);
        if let Reply::Denied(denial) = self.app.execute(read, access) {
            let response = translate::refusal(denial, &self.mode);
            acknowledged(button.create_response(http, response)).await;
            return;
        }
        if !acknowledged(button.defer_ephemeral(http)).await {
            return;
        }
        let text = match self.community() {
            Some(store) => Box::pin(self.guide(http, store).guide(button)).await,
            None => NO_COMMUNITY.into(),
        };
        if let Err(error) = button.edit_response(http, self.edit(Ok(text))).await {
            report("informar el resultado", error);
        }
    }

    /// Botón de un formulario. La ventana tiene que ser la primera respuesta, así que no espera a
    /// Discord: lo que falte comprobar se comprueba al enviarla.
    async fn on_form(&self, http: &Http, button: &ComponentInteraction, seen: (u64, u32)) {
        let access = self.access(Capabilities::default(), Granted::NONE);
        let refused = match self.app.execute(Operation::Forms(FormAction::Use), access) {
            Reply::Denied(denial) => Some(translate::refusal(denial, &self.mode)),
            _ => None,
        };
        let response = match (refused, self.attention()) {
            (Some(refusal), _) => refusal,
            (None, Some(store)) => match forms::window(store, seen) {
                Ok(window) => window,
                Err(text) => translate::told(text, &self.mode),
            },
            (None, None) => translate::told(NO_ATTENTION.into(), &self.mode),
        };
        acknowledged(button.create_response(http, response)).await;
    }

    async fn on_modal(&self, http: &Http, modal: &ModalInteraction) {
        if modal.guild_id != Some(self.guild) {
            return;
        }
        let Some((seen, answers)) = forms::submitted(modal) else {
            return;
        };
        let access = self.access(Capabilities::default(), Granted::NONE);
        if let Reply::Denied(denial) = self.app.execute(Operation::Forms(FormAction::Use), access) {
            let response = translate::refusal(denial, &self.mode);
            acknowledged(modal.create_response(http, response)).await;
            return;
        }
        if !acknowledged(modal.defer_ephemeral(http)).await {
            return;
        }
        let text = match self.attention() {
            Some(store) if crate::attendance::present(http, self.guild, modal.user.id).await => {
                forms::submit(
                    store,
                    seen,
                    modal.user.id.get(),
                    answers,
                    now(),
                    (&self.safety.departures, modal.id),
                )
                .await
            }
            Some(_) => crate::attendance::UNCHECKED.into(),
            None => NO_ATTENTION.into(),
        };
        if let Err(error) = modal.edit_response(http, self.edit(Ok(text))).await {
            report("informar el resultado", error);
        }
    }

    async fn press(
        &self,
        http: &Http,
        button: &ComponentInteraction,
        press: Press,
    ) -> serenity::Result<String> {
        let Some(store) = self.entry() else {
            return match press {
                // El archivo existe y no se pudo abrir. Puede tener reglas que respetar.
                Press::Old(_) if self.missing_entry(settings::directory().as_deref()) => {
                    Ok(CLOSED_RULES.into())
                }
                Press::Old(role) => roles::toggle(http, self.guild, button, role).await,
                _ => Ok(NO_ENTRY.into()),
            };
        };
        let place = member_roles::Place {
            http,
            guild: self.guild,
            store,
            own: UserId::new(button.application_id.get()),
            now: now(),
        };
        match press {
            Press::Old(role) => place.pick(button, None, role).await,
            Press::Pick {
                panel,
                version,
                role: Some(role),
            } => place.pick(button, Some((panel, version)), role).await,
            Press::Pick { role: None, .. } => Ok(
                "No elegiste ningún rol, así que no cambié nada. Para quitarte los de este panel usá **Quitarme estos roles**.".into(),
            ),
            Press::Clear { panel, version } => place.clear(button, (panel, version)).await,
            Press::Accept { version } => {
                let person = button.user.id;
                verification::accept(&place, self.containment(), person, Some((button, version)))
                    .await
            }
        }
    }

    fn missing_entry(&self, directory: Option<&std::path::Path>) -> bool {
        matches!(self.mode, Mode::Public(_))
            && directory.is_some_and(|dir| exists(&dir.join(entry_store::file_name(self.guild))))
    }

    /// El rol automático no se suma a uno incompatible que la persona ya eligió.
    async fn without_rivals(&self, http: &Http, settings: &mut Settings, user: UserId) {
        let (Some(store), Some(role)) = (self.entry(), settings.auto_role) else {
            return;
        };
        let rivals: Vec<_> = store
            .read(|book| book.catalog.rivals(role.get()).collect())
            .await;
        if rivals.is_empty() {
            return;
        }
        let clash = match member_roles::member(http, self.guild, user).await {
            Ok(Some(member)) => member.roles.iter().any(|own| rivals.contains(&own.get())),
            // Sin poder saberlo no se entrega.
            Ok(None) => true,
            Err(error) => {
                report("consultar a una persona", error);
                true
            }
        };
        if clash {
            settings.auto_role = None;
        }
    }

    /// Ajustes que corresponde aplicar a un aviso de miembros, sin las funciones en pausa.
    /// La prueba privada los ignora.
    async fn member_settings(&self, guild: GuildId, user: &User) -> Option<Settings> {
        if !self.follows(guild, user) {
            return None;
        }
        let mut settings = self.store.get().await;
        if !settings.modules.enabled(Module::Notices) {
            settings.welcome = None;
            settings.farewell = None;
        }
        if !settings.modules.enabled(Module::Roles) {
            settings.auto_role = None;
        }
        Some(settings)
    }

    async fn on_join(&self, http: &Http, member: &Member) {
        let store = self
            .community()
            .filter(|_| self.follows(member.guild_id, &member.user));
        let Some(store) = store else {
            return self.welcome(http, member).await;
        };
        // Se anota antes de cualquier espera, para notar si dos personas entran a la vez.
        let arrival = invitations::arrived(http, self.guild, store);
        let forget = async {
            // Un aviso de salida perdido no deja una ausencia para el ingreso siguiente.
            let Some(joined) = member.joined_at else {
                return;
            };
            let (person, before) = (member.user.id.get(), joined.unix_timestamp() - 1);
            let forgotten = store.force(|book| book.absences.depart(person, before));
            if let Err(error) = forgotten.await {
                eprintln!("{error}");
            }
        };
        tokio::join!(
            Box::pin(self.welcome(http, member)),
            Box::pin(arrival),
            forget
        );
    }

    async fn welcome(&self, http: &Http, member: &Member) {
        if self.follows(member.guild_id, &member.user) {
            self.activity.observe(ActivityEvent::Join);
            if let Some(store) = self.containment() {
                self.safety.watch.joined(http, store, member, now()).await;
            }
            if let Some(store) = self.entry() {
                // Un aviso de salida perdido no deja un pedido para el ingreso siguiente.
                let place = self.place(http, store);
                place.forget_previous(member).await;
            }
        }
        let Some(mut settings) = self.member_settings(member.guild_id, &member.user).await else {
            return;
        };
        let user = member.user.id;
        let _turn = match self.entry().filter(|_| settings.auto_role.is_some()) {
            Some(store) => store.patient_turn(user).await,
            None => None,
        };
        if !member.pending {
            self.without_rivals(http, &mut settings, user).await;
        }
        if let Some(notice) = &mut settings.welcome {
            // Sin el directorio, el botón no mostraría nada.
            notice.guide &= self.community().is_some();
        }
        if member.pending && settings.auto_role.is_some() {
            self.screening.lock().await.insert(member.user.id);
        }
        members::joined(http, &settings, member).await;
    }

    async fn on_update(&self, http: &Http, event: &GuildMemberUpdateEvent) {
        if event.guild_id == self.guild
            && let Some(store) = self.entry()
        {
            let watched = self.place(http, store);
            watched.watch(event.user.id, &event.roles).await;
        }
        // Otra comunidad con la misma persona no debe consumir la espera de esta.
        if event.guild_id != self.guild
            || event.pending
            || !self.screening.lock().await.remove(&event.user.id)
        {
            return;
        }
        if let Some(mut settings) = self.member_settings(event.guild_id, &event.user).await {
            let user = event.user.id;
            // Pudo pulsar un panel apenas aceptó las reglas.
            let _turn = match self.entry() {
                Some(store) => store.patient_turn(user).await,
                None => None,
            };
            self.without_rivals(http, &mut settings, user).await;
            members::accepted_rules(http, &settings, self.guild, event.user.id).await;
        }
    }

    /// Para avisos de miembros. No usan los datos de la cuenta del bot.
    fn place<'a>(&self, http: &'a Http, store: &'a EntryStore) -> member_roles::Place<'a> {
        member_roles::Place {
            http,
            guild: self.guild,
            store,
            own: UserId::new(1),
            now: now(),
        }
    }

    async fn on_message(&self, http: &Http, message: &Message) {
        if matches!(self.mode, Mode::Public(_)) {
            let antispam = &self.safety.antispam;
            antispam
                .receive(http, message, self.guild, &self.store)
                .await;
        }
    }

    /// Después de un corte, la cuenta de invitaciones necesita otro punto de partida.
    async fn survey(&self, http: &Http) {
        if let Some(store) = self.community().filter(|_| self.sees_members) {
            invitations::baseline(http, self.guild, store).await;
        }
    }

    async fn on_leave(&self, http: &Http, guild: GuildId, user: &User) {
        if guild != self.guild {
            return;
        }
        let left = now();
        self.safety
            .departures
            .record(user.id, instance_report::millis(Timestamp::now()));
        self.screening.lock().await.remove(&user.id);
        self.safety.depart(user.id).await;
        if let Some(vault) = &self.vault
            && let Err(error) = vault.remove_departed(user.id).await
        {
            eprintln!("{error}");
        }
        if let Some(cases) = self.desk()
            && let Err(error) = cases.depart(user.id).await
        {
            eprintln!("{error}");
        }
        if let Some(grants) = self.grants()
            && let Err(error) = grants.take(Holder::Person(user.id.get()), None).await
        {
            eprintln!("{error}");
        }
        if let Some(store) = self.community() {
            let gone = store.force(|book| book.absences.depart(user.id.get(), left));
            if let Err(error) = gone.await {
                eprintln!("{error}");
            }
        }
        if let Some(store) = self.attention() {
            let gone = store.force(|book| book.depart(user.id.get(), left));
            if let Err(error) = gone.await {
                eprintln!("{error}");
            }
        }
        if let Some(settings) = self.member_settings(guild, user).await {
            members::left(http, &settings, guild, user).await;
        }
        if let Some(entry) = self.entry() {
            // Una operación en curso puede anotar algo todavía. Va al final para no demorar el resto.
            let _turn = entry.patient_turn(user.id).await;
            let gone = entry.force(|book| book.depart(user.id.get(), left));
            if let Err(error) = gone.await {
                eprintln!("{error}");
            }
        }
    }
}

#[async_trait]
impl EventHandler for Gateway {
    async fn ready(&self, ctx: Context, _: Ready) {
        self.app.observe(SessionEvent::Started);
        self.ready.notify_one();
        println!("Sesión iniciada.");
        self.survey(&ctx.http).await;
    }

    async fn resume(&self, ctx: Context, _: ResumedEvent) {
        self.app.observe(SessionEvent::Resumed);
        println!("Sesión reanudada.");
        self.survey(&ctx.http).await;
    }

    async fn interaction_create(&self, ctx: Context, interaction: Interaction) {
        match interaction {
            Interaction::Command(command) if self.mode.allows(command.user.id) => {
                self.on_command(&ctx.http, &command).await;
            }
            Interaction::Component(button) if self.mode.allows(button.user.id) => {
                self.on_button(&ctx.http, &button).await;
            }
            Interaction::Modal(modal) if self.mode.allows(modal.user.id) => {
                self.on_modal(&ctx.http, &modal).await;
            }
            _ => {}
        }
    }

    async fn message(&self, ctx: Context, message: Message) {
        self.on_message(&ctx.http, &message).await;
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
    // Cada almacén falla por separado. Uno dañado no impide usar el otro.
    let private = match mode {
        Mode::Public(_) => Private {
            vault: open_vault(config.guild)
                .inspect_err(|reason| eprintln!("{reason} Continúo sin los cumpleaños."))
                .ok(),
            cases: open_cases(config.guild)
                .inspect_err(|reason| eprintln!("{reason} Continúo sin el soporte privado."))
                .ok(),
            grants: open_grants(config.guild)
                .inspect_err(|reason| eprintln!("{reason} Continúo sin los accesos concedidos."))
                .ok(),
            history: open_history(config.guild)
                .inspect_err(|reason| {
                    eprintln!(
                        "{reason} Historial no disponible. Si ya hay un archivo, quedan bloqueadas las medidas manuales del bot."
                    )
                })
                .ok(),
            inbox: open_inbox(config.guild)
                .inspect_err(|reason| {
                    eprintln!("{reason} Continúo sin las denuncias ni las apelaciones.")
                })
                .ok(),
            jobs: open_jobs(config.guild)
                .inspect_err(|reason| {
                    eprintln!(
                        "{reason} Continúo sin las sanciones temporales. Las que estaban pendientes no van a vencer solas."
                    )
                })
                .ok(),
            containment: open_containment(config.guild)
                .inspect_err(|reason| {
                    eprintln!(
                        "{reason} Continúo sin las restricciones de canales. Si había alguna abierta, no va a deshacerse sola."
                    )
                })
                .ok(),
            entry: open_entry(config.guild)
                .inspect_err(|reason| {
                    eprintln!(
                        "{reason} Continúo sin la verificación ni los paneles de /roles. Los roles temporales pendientes no van a vencer solos."
                    )
                })
                .ok(),
            community: open_community(config.guild)
                .inspect_err(|reason| {
                    eprintln!("{reason} Continúo sin el directorio, las invitaciones ni las ausencias.")
                })
                .ok(),
            attention: open_attention(config.guild)
                .inspect_err(|reason| {
                    eprintln!("{reason} Continúo sin los formularios ni las preguntas frecuentes.")
                })
                .ok(),
        },
        Mode::Private(_) => Private::default(),
    };
    let http = || Http::new(&config.token);
    stay_connected(http, config.guild, &mode, &store, private, stop_requested()).await
}

/// Almacenes cifrados de la comunidad. Cada uno falta si no se pudo abrir.
#[derive(Clone, Default)]
struct Private {
    vault: Option<Arc<Vault>>,
    cases: Option<Arc<CaseStore>>,
    grants: Option<Arc<AccessStore>>,
    history: Option<Arc<HistoryStore>>,
    inbox: Option<Arc<Inbox>>,
    jobs: Option<Arc<Jobs>>,
    containment: Option<Arc<ContainmentStore>>,
    entry: Option<Arc<EntryStore>>,
    community: Option<Arc<CommunityStore>>,
    attention: Option<Arc<AttentionStore>>,
}

fn open_vault(guild: GuildId) -> Result<Arc<Vault>, &'static str> {
    let directory = settings::directory().ok_or("Falta definir BOT_DATA_DIR.")?;
    Vault::open(&directory, guild, config::data_key()?).map(Arc::new)
}

fn open_cases(guild: GuildId) -> Result<Arc<CaseStore>, &'static str> {
    let directory = settings::directory().ok_or("Falta definir BOT_DATA_DIR.")?;
    let key = config::optional_data_key()?.ok_or("Falta la clave de datos.")?;
    CaseStore::open(&directory, guild, key).map(Arc::new)
}

fn open_grants(guild: GuildId) -> Result<Arc<AccessStore>, &'static str> {
    let directory = settings::directory().ok_or("Falta definir BOT_DATA_DIR.")?;
    let key = config::optional_data_key()?.ok_or("Falta la clave de datos.")?;
    AccessStore::open(&directory, guild, key).map(Arc::new)
}

/// Sin clave y sin archivo se admite moderación básica. Si ya existe un historial
/// no se puede suponer que estaba desactivado. Un fallo de lectura también bloquea.
fn missing_history_blocks(directory: Option<&std::path::Path>, guild: GuildId) -> bool {
    directory.is_some_and(|dir| {
        let file = dir.join(format!("historial-{guild}.bin"));
        !matches!(std::fs::symlink_metadata(file), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
    })
}

fn open_history(guild: GuildId) -> Result<Arc<HistoryStore>, &'static str> {
    let directory = settings::directory().ok_or("Falta definir BOT_DATA_DIR.")?;
    let key = config::optional_data_key()?.ok_or("Falta la clave de datos.")?;
    HistoryStore::open(&directory, guild, key).map(Arc::new)
}

fn open_inbox(guild: GuildId) -> Result<Arc<Inbox>, &'static str> {
    let directory = settings::directory().ok_or("Falta definir BOT_DATA_DIR.")?;
    let key = config::optional_data_key()?.ok_or("Falta la clave de datos.")?;
    Inbox::open(&directory, guild, key).map(Arc::new)
}

fn open_jobs(guild: GuildId) -> Result<Arc<Jobs>, &'static str> {
    let directory = settings::directory().ok_or("Falta definir BOT_DATA_DIR.")?;
    let key = config::optional_data_key()?.ok_or("Falta la clave de datos.")?;
    Jobs::open(&directory, guild, key).map(Arc::new)
}

fn open_containment(guild: GuildId) -> Result<Arc<ContainmentStore>, &'static str> {
    let directory = settings::directory().ok_or("Falta definir BOT_DATA_DIR.")?;
    let key = config::optional_data_key()?.ok_or("Falta la clave de datos.")?;
    ContainmentStore::open(&directory, guild, key).map(Arc::new)
}

fn open_entry(guild: GuildId) -> Result<Arc<EntryStore>, &'static str> {
    let directory = settings::directory().ok_or("Falta definir BOT_DATA_DIR.")?;
    let key = config::optional_data_key()?.ok_or("Falta la clave de datos.")?;
    EntryStore::open(&directory, guild, key).map(Arc::new)
}

fn open_community(guild: GuildId) -> Result<Arc<CommunityStore>, &'static str> {
    let directory = settings::directory().ok_or("Falta definir BOT_DATA_DIR.")?;
    let key = config::optional_data_key()?.ok_or("Falta la clave de datos.")?;
    CommunityStore::open(&directory, guild, key).map(Arc::new)
}

fn open_attention(guild: GuildId) -> Result<Arc<AttentionStore>, &'static str> {
    let directory = settings::directory().ok_or("Falta definir BOT_DATA_DIR.")?;
    let key = config::optional_data_key()?.ok_or("Falta la clave de datos.")?;
    AttentionStore::open(&directory, guild, key).map(Arc::new)
}

/// Un fallo de lectura cuenta como que existe.
fn exists(file: &std::path::Path) -> bool {
    !matches!(std::fs::symlink_metadata(file), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
}

fn now() -> i64 {
    Timestamp::now().unix_timestamp()
}

/// Retira los accesos vencidos, que ya no valen, y reintenta lo pendiente.
async fn tidy_grants(grants: Option<&AccessStore>) -> Infallible {
    let Some(grants) = grants else {
        return std::future::pending().await;
    };
    let mut failing = false;
    loop {
        let result = grants.maintain(now()).await;
        if let Err(error) = result
            && !failing
        {
            eprintln!("{error}");
        }
        failing = result.is_err();
        sleep(UPKEEP).await;
    }
}

/// Retira los casos de moderación vencidos y reintenta lo pendiente.
async fn tidy_history(history: Option<&HistoryStore>) -> Infallible {
    let Some(history) = history else {
        return std::future::pending().await;
    };
    let mut failing = false;
    loop {
        let result = history.maintain(now()).await;
        if let Err(error) = result
            && !failing
        {
            eprintln!("{error}");
        }
        failing = result.is_err();
        sleep(UPKEEP).await;
    }
}

/// Retira las denuncias y apelaciones vencidas y reintenta lo pendiente.
async fn tidy_inbox(inbox: Option<&Inbox>) -> Infallible {
    let Some(inbox) = inbox else {
        return std::future::pending().await;
    };
    let mut failing = false;
    loop {
        let result = inbox.maintain(now());
        if let Err(error) = result
            && !failing
        {
            eprintln!("{error}");
        }
        failing = result.is_err();
        sleep(UPKEEP).await;
    }
}

/// Retira las sanciones terminadas hace mucho y reintenta lo pendiente, aun durante una pausa.
async fn tidy_jobs(private: &Private) -> Infallible {
    let stores = private.jobs.as_deref().zip(private.history.as_deref());
    let Some((jobs, history)) = stores else {
        return std::future::pending().await;
    };
    let mut failing = false;
    loop {
        let result = jobs.maintain(history, now()).await;
        if let Err(error) = result
            && !failing
        {
            eprintln!("{error}");
        }
        failing = result.is_err();
        sleep(UPKEEP).await;
    }
}

/// Atiende cada minuto las sanciones que vencen o empiezan. Pausar la moderación las detiene
/// sin perderlas: se retoman al volver a activarla.
async fn enforce(
    http: &Http,
    guild: GuildId,
    mode: &Mode,
    store: &Store,
    private: &Private,
    dispatches: &Dispatches,
) -> Infallible {
    let stores = private.jobs.as_deref().zip(private.history.as_deref());
    let Some((jobs, history)) = stores.filter(|_| matches!(mode, Mode::Public(_))) else {
        return std::future::pending().await;
    };
    loop {
        // El cierre espera la revisión en curso y no empieza otra.
        if store.status().modules.enabled(Module::Moderation)
            && let Some(_turn) = dispatches.begin()
        {
            sanctions::tick(http, guild, jobs, history, now()).await;
        }
        sleep(UPKEEP).await;
    }
}

/// Cada minuto deshace las restricciones vencidas y compara el servidor. No depende de los
/// módulos: una pausa no puede dejar un canal cerrado.
async fn restore(
    http: &Http,
    guild: GuildId,
    mode: &Mode,
    private: &Private,
    dispatches: &Dispatches,
) -> Infallible {
    let store = private.containment.as_deref();
    let Some(store) = store.filter(|_| matches!(mode, Mode::Public(_))) else {
        return std::future::pending().await;
    };
    let mut failing = false;
    loop {
        // El cierre espera la revisión en curso y no empieza otra.
        if let Some(_turn) = dispatches.begin() {
            Box::pin(channels::tick(http, guild, store, now())).await;
            let result = Box::pin(inventory::tick(http, guild, store, now())).await;
            if let Err(error) = &result
                && !failing
            {
                eprintln!("{error}");
            }
            failing = result.is_err();
        }
        sleep(UPKEEP).await;
    }
}

/// Cada minuto quita los roles temporales vencidos. No depende de los módulos: una pausa no
/// puede volver permanente un rol.
async fn return_roles(
    http: &Http,
    guild: GuildId,
    mode: &Mode,
    private: &Private,
    dispatches: &Dispatches,
) -> Infallible {
    let store = private.entry.as_deref();
    let Some(store) = store.filter(|_| matches!(mode, Mode::Public(_))) else {
        return std::future::pending().await;
    };
    loop {
        // El cierre espera la revisión en curso y no empieza otra.
        if let Some(_turn) = dispatches.begin() {
            Box::pin(member_roles::tick(http, guild, store, now())).await;
        }
        sleep(UPKEEP).await;
    }
}

/// Retira los pedidos vencidos y reintenta lo pendiente. No necesita una sesión.
async fn tidy_entry(entry: Option<&EntryStore>) -> Infallible {
    let Some(entry) = entry else {
        return std::future::pending().await;
    };
    let mut failing = false;
    loop {
        let result = entry.maintain(now()).await;
        if let Err(error) = result
            && !failing
        {
            eprintln!("{error}");
        }
        failing = result.is_err();
        sleep(UPKEEP).await;
    }
}

/// Retira las invitaciones y ausencias vencidas y reintenta lo pendiente.
async fn tidy_community(community: Option<&CommunityStore>) -> Infallible {
    let Some(community) = community else {
        return std::future::pending().await;
    };
    let mut failing = false;
    loop {
        let result = community.maintain(now()).await;
        if let Err(error) = result
            && !failing
        {
            eprintln!("{error}");
        }
        failing = result.is_err();
        sleep(UPKEEP).await;
    }
}

/// Retira las respuestas y sugerencias vencidas y reintenta lo pendiente.
async fn tidy_attention(attention: Option<&AttentionStore>) -> Infallible {
    let Some(attention) = attention else {
        return std::future::pending().await;
    };
    let mut failing = false;
    loop {
        let result = attention.maintain(now()).await;
        if let Err(error) = result
            && !failing
        {
            eprintln!("{error}");
        }
        failing = result.is_err();
        sleep(UPKEEP).await;
    }
}

/// Manda los avisos privados de los casos apenas hay uno, y cada minuto los que quedaron.
async fn notify_cases(
    http: &Http,
    guild: GuildId,
    mode: &Mode,
    private: &Private,
    dispatches: &Dispatches,
) -> Infallible {
    let store = private.cases.as_deref();
    let Some(store) = store.filter(|_| matches!(mode, Mode::Public(_))) else {
        return std::future::pending().await;
    };
    let mut failing = false;
    loop {
        let result = case_notices::tick(http, guild, store, now, dispatches).await;
        if let Err(error) = result
            && !failing
        {
            eprintln!("{error} Los avisos de soporte quedan en espera.");
        }
        failing = result.is_err();
        // El pedido que llega durante un envío también despierta la próxima vuelta.
        let _ = timeout(UPKEEP, store.wake.notified()).await;
    }
}

/// Retira los casos vencidos al iniciar y cada minuto. No necesita una sesión.
async fn tidy(cases: Option<&CaseStore>) -> Infallible {
    let Some(cases) = cases else {
        return std::future::pending().await;
    };
    let mut failing = false;
    loop {
        let result = cases.maintain(now()).await;
        // Un disco lleno no debe llenar también el registro.
        if let Err(error) = result
            && !failing
        {
            eprintln!("{error}");
        }
        failing = result.is_err();
        sleep(UPKEEP).await;
    }
}

/// Último intento de guardar las bajas y los vencimientos que el disco rechazó antes.
async fn save_pending(private: &Private) {
    if let Some(cases) = &private.cases
        && cases.maintain(now()).await.is_err()
    {
        eprintln!(
            "Quedó sin guardar el borrado de casos de soporte. Revisá la carpeta de datos antes de volver a iniciar."
        );
    }
    if let Some(grants) = &private.grants
        && grants.maintain(now()).await.is_err()
    {
        eprintln!(
            "Quedó sin guardar la baja de un acceso concedido. Al volver a iniciar, revisá /acceso listar."
        );
    }
    if let Some(history) = &private.history
        && history.maintain(now()).await.is_err()
    {
        eprintln!(
            "Quedó sin guardar un cambio del historial de moderación. Revisá la carpeta de datos. Al volver a iniciar, buscá los casos sin confirmar."
        );
    }
    if let Some(inbox) = &private.inbox
        && inbox.maintain(now()).is_err()
    {
        eprintln!(
            "Quedó sin guardar un cambio de las denuncias o apelaciones. Revisá la carpeta de datos antes de volver a iniciar."
        );
    }
    if let Some((jobs, history)) = private.jobs.as_ref().zip(private.history.as_ref())
        && jobs.maintain(history, now()).await.is_err()
    {
        eprintln!(
            "Quedó sin guardar un cambio de las sanciones temporales. Revisá la carpeta de datos. Al volver a iniciar, consultá /moderacion pendientes."
        );
    }
    if let Some(containment) = &private.containment
        && containment.maintain(now()).await.is_err()
    {
        eprintln!(
            "Quedó sin guardar un cambio de las restricciones de canales. Revisá la carpeta de datos. Al volver a iniciar, consultá /canal revisar."
        );
    }
    if let Some(entry) = &private.entry
        && entry.maintain(now()).await.is_err()
    {
        eprintln!(
            "Quedó sin guardar un cambio de la verificación o de los roles. Revisá la carpeta de datos. Al volver a iniciar, consultá /roles vencer."
        );
    }
    if let Some(community) = &private.community
        && community.maintain(now()).await.is_err()
    {
        eprintln!(
            "Quedó sin guardar un cambio de las invitaciones o las ausencias. Revisá la carpeta de datos antes de volver a iniciar."
        );
    }
    if let Some(attention) = &private.attention
        && attention.maintain(now()).await.is_err()
    {
        eprintln!(
            "Quedó sin guardar un borrado de los formularios o las sugerencias. Revisá la carpeta de datos antes de volver a iniciar."
        );
    }
    if let Some(vault) = &private.vault
        && vault.flush().await.is_err()
    {
        // Sin identificar a nadie. El motivo del almacén promete un reintento que ya no habrá.
        eprintln!(
            "Quedó sin guardar un cambio de cumpleaños. Revisá la carpeta de datos antes de volver a iniciar."
        );
    }
}

/// Espera un pedido de cierre de la consola o del sistema.
#[cfg(unix)]
async fn stop_requested() -> io::Result<()> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut terminate = signal(SignalKind::terminate())?;
    tokio::select! {
        result = tokio::signal::ctrl_c() => result,
        _ = terminate.recv() => Ok(()),
    }
}

/// Espera un pedido de cierre de la consola o del sistema.
#[cfg(windows)]
async fn stop_requested() -> io::Result<()> {
    use tokio::signal::windows::{ctrl_break, ctrl_close, ctrl_logoff, ctrl_shutdown};
    let (mut interrupt, mut close) = (ctrl_break()?, ctrl_close()?);
    let (mut logoff, mut shutdown) = (ctrl_logoff()?, ctrl_shutdown()?);
    tokio::select! {
        result = tokio::signal::ctrl_c() => result,
        _ = interrupt.recv() => Ok(()),
        _ = close.recv() => Ok(()),
        _ = logoff.recv() => Ok(()),
        _ = shutdown.recv() => Ok(()),
    }
}

async fn stay_connected(
    http: impl Fn() -> Http,
    guild: GuildId,
    mode: &Mode,
    store: &Store,
    private: Private,
    stop: impl Future<Output = io::Result<()>>,
) -> serenity::Result<()> {
    let result = connect(http, guild, mode, store, &private, stop).await;
    // También al terminar por un error, que se devuelve sin cambios.
    save_pending(&private).await;
    result
}

async fn connect(
    http: impl Fn() -> Http,
    guild: GuildId,
    mode: &Mode,
    store: &Store,
    private: &Private,
    stop: impl Future<Output = io::Result<()>>,
) -> serenity::Result<()> {
    tokio::pin!(stop);
    // Un reintento de conexión es la misma instancia. Conserva sus recuentos y sus tareas.
    let (app, activity) = (Arc::<Application>::default(), Arc::<Activity>::default());
    let ready = Arc::<Notify>::default();
    let safety = Safety::default();
    let api = http();
    let dispatches = Dispatches::default();
    let publications = async {
        // Antes de la primera sesión, un token o un permiso inválido haría perder un aviso.
        ready.notified().await;
        let deliveries = async {
            if keeps_agenda(mode, store) {
                reminders::deliver(&api, store, &dispatches).await
            } else {
                std::future::pending().await
            }
        };
        let vault = private.vault.as_deref();
        let greetings = birthdays::greet_daily(&api, guild, store, vault, &dispatches);
        let penalties = enforce(&api, guild, mode, store, private, &dispatches);
        let restorations = Box::pin(restore(&api, guild, mode, private, &dispatches));
        let notices = Box::pin(notify_cases(&api, guild, mode, private, &dispatches));
        let returns = Box::pin(return_roles(&api, guild, mode, private, &dispatches));
        tokio::select! { never = deliveries => never, never = greetings => never, never = penalties => never, never = restorations => never, never = returns => never, never = notices => never }
    };
    let tasks = async {
        let upkeep = tidy(private.cases.as_deref());
        let grants = tidy_grants(private.grants.as_deref());
        let history = tidy_history(private.history.as_deref());
        let inbox = tidy_inbox(private.inbox.as_deref());
        let jobs = tidy_jobs(private);
        let entry = tidy_entry(private.entry.as_deref());
        let community = tidy_community(private.community.as_deref());
        let attention = tidy_attention(private.attention.as_deref());
        tokio::select! { never = publications => never, never = upkeep => never, never = grants => never, never = history => never, never = inbox => never, never = jobs => never, never = entry => never, never = community => never, never = attention => never, never = safety.tidy(UPKEEP) => never }
    };
    tokio::pin!(tasks);
    let mut sees_members = true;
    // Toda salida definitiva pasa por el cierre de abajo. No usar `return` ni `?` acá.
    let (result, shards) = loop {
        let mut shards = None;
        let session = async {
            let mut client = ClientBuilder::new_with_http(http(), intents(mode, sees_members))
                .event_handler(Gateway {
                    app: app.clone(),
                    activity: activity.clone(),
                    ready: ready.clone(),
                    guild,
                    mode: mode.clone(),
                    store: store.clone(),
                    vault: private.vault.clone(),
                    cases: private.cases.clone(),
                    grants: private.grants.clone(),
                    history: private.history.clone(),
                    inbox: private.inbox.clone(),
                    jobs: private.jobs.clone(),
                    containment: private.containment.clone(),
                    entry: private.entry.clone(),
                    community: private.community.clone(),
                    attention: private.attention.clone(),
                    sees_members,
                    screening: Mutex::default(),
                    safety: safety.clone(),
                })
                .await?;
            shards = Some(client.shard_manager.clone());
            client.start().await
        };
        let result = tokio::select! {
            result = session => result,
            never = &mut tasks => match never {},
            signal = &mut stop => break (signal.map_err(Into::into), shards),
        };
        match result {
            // Un ajuste del portal no debe dejar al servidor sin moderación.
            Err(serenity::Error::Gateway(GatewayError::DisallowedGatewayIntents))
                if sees_members =>
            {
                eprintln!("Falta activar Server Members Intent en el portal de Discord.");
                eprintln!(
                    "Continúo sin bienvenida, despedida, rol automático ni detección de oleadas de ingresos."
                );
                sees_members = false;
            }
            // La conexión ya terminó. No queda de quién despedirse.
            result => break (result, None),
        }
    };
    let goodbye = async {
        if let Some(shards) = shards {
            shards.shutdown_all().await;
        }
    };
    let deliveries = async {
        tokio::select! {
            // Primero deja de aceptar envíos. Los que ya empezaron necesitan avanzar para terminar.
            biased;
            () = dispatches.drain() => {}
            never = &mut tasks => match never {},
        }
    };
    // Windows cierra el proceso a los pocos segundos de avisar.
    let closing = async { tokio::join!(deliveries, goodbye) };
    if timeout(CLOSING, closing).await.is_err() {
        eprintln!(
            "Se agotó el plazo de cierre. Si había un aviso en curso, revisá el canal antes de repetirlo."
        );
    }
    result
}
