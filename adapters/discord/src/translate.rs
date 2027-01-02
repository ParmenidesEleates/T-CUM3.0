// SPDX-License-Identifier: AGPL-3.0-only
//! Traducción sin red. El mismo catálogo define el registro y la recepción.
use crate::{
    Mode, absences, access_admin, admin, antiraid, antispam, appeals, automod, birthdays, channels,
    community, configure, diagnostics, directory, draft, drawing, event_time, faq, forms, info,
    inventory, invitations, moderation, privacy, purge, record, reminders, role_admin, sanctions,
    tickets, utilities, verification, warnings,
};
use bot_application::{
    Capabilities, Containment, Denial, DirectoryAction, FaqAction, FormAction, Moderation,
    Operation, PenaltyAction, Reply, RoleAction, Setting, VerificationAction,
    community::CommunityAction, drawing::DrawAction, event_time::TimeAction, modules::Module,
    schedule::ScheduleAction, support::Scope,
};
use serenity::all::{
    CommandInteraction, CommandType, CreateAllowedMentions, CreateCommand,
    CreateInteractionResponse, CreateInteractionResponseMessage, GuildId, InteractionContext,
    Permissions,
};

mod help;
#[cfg(test)]
pub mod tests;

use help::Needs;
pub use help::{Features, PRIVATE_AGENDA, without_support};

const TOKENLESS: &str = "Esta función necesita una instalación con token y acá no está disponible. Consultá `/ayuda` para ver qué podés usar.";

const PAUSED: &str = "La administración pausó esta función en el servidor. No hice ningún cambio.";

struct Command {
    name: &'static str,
    description: &'static str,
    operation: Operation,
    needs: Needs,
}

const COMMANDS: &[Command] = &[
    Command {
        name: "antispam",
        description: "Observá o frená ráfagas en este canal.",
        operation: Operation::AntiSpam,
        needs: Needs::PublicGateway,
    },
    Command {
        name: "advertencias",
        description: "Gestioná advertencias temporales.",
        operation: Operation::ReviewWarnings,
        needs: Needs::PublicGateway,
    },
    Command {
        name: "mis-avisos",
        description: "Consultá tus advertencias en privado.",
        operation: Operation::MyWarnings,
        needs: Needs::PublicGateway,
    },
    Command {
        name: "ayuda",
        description: "Consultá los comandos que podés usar.",
        operation: Operation::GetHelp,
        needs: Needs::Nothing,
    },
    Command {
        name: "fuente",
        description: "Consultá el código fuente, su licencia, la política de privacidad y los términos.",
        operation: Operation::GetSource,
        needs: Needs::Nothing,
    },
    Command {
        name: "ping",
        description: "Comprobá si el bot responde.",
        operation: Operation::CheckHealth,
        needs: Needs::Nothing,
    },
    Command {
        name: "fecha",
        description: "Convertí el horario de un evento a la hora local de quien lo lea.",
        operation: Operation::EventTime(TimeAction::Date),
        needs: Needs::Nothing,
    },
    Command {
        name: "cuenta-atras",
        description: "Consultá cuánto falta para un evento o cuánto tiempo pasó.",
        operation: Operation::EventTime(TimeAction::Countdown),
        needs: Needs::Nothing,
    },
    Command {
        name: "estado",
        description: "Consultá el tiempo de actividad y las solicitudes de esta instancia.",
        operation: Operation::ReadDiagnostics,
        needs: Needs::Nothing,
    },
    Command {
        name: "diagnostico",
        description: "Averiguá por qué falla una función y qué permiso falta.",
        operation: Operation::Diagnose,
        needs: Needs::PublicGateway,
    },
    Command {
        name: "acceso",
        description: "Consultá qué podés usar o administrá los accesos.",
        operation: Operation::OwnAccess,
        needs: Needs::PublicGateway,
    },
    Command {
        name: "privacidad",
        description: "Consultá, descargá o borrá lo que el bot guarda sobre vos.",
        operation: Operation::OwnData,
        needs: Needs::PublicGateway,
    },
    Command {
        name: "info",
        description: "Consultá datos del servidor, una cuenta, un rol, un canal o un emoji.",
        operation: Operation::Info,
        needs: Needs::Token,
    },
    Command {
        name: "configurar",
        description: "Prepará varios ajustes, revisalos y aplicalos juntos.",
        operation: Operation::Draft,
        needs: Needs::Notices,
    },
    Command {
        name: "registro",
        description: "Elegí si se guardan las sanciones y por cuánto tiempo.",
        operation: Operation::ManageRecord,
        needs: Needs::History,
    },
    Command {
        name: "caso",
        description: "Buscá, completá o corregí los casos de moderación.",
        operation: Operation::ReviewCases,
        needs: Needs::History,
    },
    Command {
        name: "denuncia",
        description: "Avisá en privado al equipo de moderación y seguí tu denuncia.",
        operation: Operation::Reports,
        needs: Needs::Reviews,
    },
    Command {
        name: "apelacion",
        description: "Pedí que otra persona revise una sanción que recibiste.",
        operation: Operation::Appeals,
        needs: Needs::Reviews,
    },
    Command {
        name: "moderacion",
        description: "Aplicá baneos temporales y revisá los que están pendientes.",
        // La consulta sigue durante una pausa. `request` distingue las altas.
        operation: Operation::Penalties(PenaltyAction::Manage),
        needs: Needs::Penalties,
    },
    Command {
        name: "canal",
        description: "Poné modo lento o cerrá un canal, con vuelta atrás.",
        // Deshacer sigue durante una pausa. `request` distingue las restricciones nuevas.
        operation: Operation::Channels(Containment::Manage),
        needs: Needs::Containment,
    },
    Command {
        name: "antiraid",
        description: "Recibí avisos de oleadas de ingresos y contené varios canales.",
        operation: Operation::AntiRaid(Containment::Manage),
        needs: Needs::Containment,
    },
    Command {
        name: "integridad",
        description: "Vigilá los cambios de roles, canales, bots y webhooks.",
        operation: Operation::Integrity,
        needs: Needs::Containment,
    },
    Command {
        name: "purga",
        description: "Buscá mensajes con filtros, revisalos y borralos.",
        operation: Operation::Purge,
        needs: Needs::PublicGateway,
    },
    Command {
        name: "automod",
        description: "Creá, probá y activá reglas nativas de Discord.",
        // Consultar y apagar siguen durante una pausa. `request` distingue lo demás.
        operation: Operation::AutoMod(Containment::Manage),
        needs: Needs::PublicGateway,
    },
    Command {
        name: "silenciar",
        description: "Impedí que una persona escriba o hable durante un tiempo.",
        operation: Operation::Moderate(Moderation::Timeout),
        needs: Needs::Token,
    },
    Command {
        name: "desilenciar",
        description: "Quitá el silencio de una persona antes de tiempo.",
        operation: Operation::Moderate(Moderation::Timeout),
        needs: Needs::Token,
    },
    Command {
        name: "expulsar",
        description: "Expulsá a una persona. Puede volver con una invitación.",
        operation: Operation::Moderate(Moderation::Kick),
        needs: Needs::Token,
    },
    Command {
        name: "banear",
        description: "Impedí que una persona vuelva a entrar al servidor.",
        operation: Operation::Moderate(Moderation::Ban),
        needs: Needs::Token,
    },
    Command {
        name: "desbanear",
        description: "Permití que una persona baneada vuelva a entrar.",
        operation: Operation::Moderate(Moderation::Ban),
        needs: Needs::Token,
    },
    Command {
        name: "limpiar",
        description: "Borrá mensajes recientes de este canal.",
        operation: Operation::Moderate(Moderation::ManageMessages),
        needs: Needs::Token,
    },
    Command {
        name: "bienvenida",
        description: "Configurá el mensaje para quienes entran al servidor.",
        operation: Operation::Configure(Setting::Notices),
        needs: Needs::Notices,
    },
    Command {
        name: "despedida",
        description: "Configurá el mensaje para cuando alguien se va del servidor.",
        operation: Operation::Configure(Setting::Notices),
        needs: Needs::Notices,
    },
    Command {
        name: "cumple",
        description: "Guardá tu cumpleaños y consultá el calendario.",
        operation: Operation::OwnBirthday,
        needs: Needs::Vault,
    },
    Command {
        name: "cumple-avisos",
        description: "Configurá el saludo de cumpleaños.",
        operation: Operation::Configure(Setting::Messages),
        needs: Needs::Greetings,
    },
    Command {
        name: "ajustes",
        description: "Consultá los mensajes, los saludos y el rol automático configurados.",
        operation: Operation::Configure(Setting::Messages),
        needs: Needs::Token,
    },
    Command {
        name: "rol-automatico",
        description: "Configurá el rol que recibe cada persona nueva.",
        operation: Operation::Configure(Setting::Roles),
        needs: Needs::Notices,
    },
    Command {
        name: "panel-roles",
        description: "Publicá en este canal un mensaje con botones para elegir roles.",
        operation: Operation::Configure(Setting::Roles),
        needs: Needs::Token,
    },
    Command {
        name: "verificacion",
        description: "Aceptá las reglas para recibir un rol o consultá tu estado.",
        // Cada acción exige lo suyo. `request` las distingue.
        operation: Operation::Verification(VerificationAction::Own),
        needs: Needs::Entry,
    },
    Command {
        name: "roles",
        description: "Publicá paneles, combiná reglas y entregá roles con vencimiento.",
        // Consultar y terminar un plazo sigue durante una pausa.
        operation: Operation::Roles(RoleAction::Manage),
        needs: Needs::Entry,
    },
    Command {
        name: "directorio",
        description: "Consultá reglas, canales, equipo y recursos.",
        // Cargarlo exige otro permiso. `request` lo distingue por las opciones.
        operation: Operation::Directory(DirectoryAction::Read),
        needs: Needs::Community,
    },
    Command {
        name: "invitaciones",
        description: "Creá y caducá invitaciones del bot.",
        operation: Operation::Invites,
        needs: Needs::Community,
    },
    Command {
        name: "ausente",
        description: "Avisá que no estás o consultá a otra persona.",
        operation: Operation::Absence,
        needs: Needs::Community,
    },
    Command {
        name: "utilidad",
        description: "Hacé cuentas, conversiones y más.",
        operation: Operation::Utility,
        needs: Needs::Token,
    },
    Command {
        name: "modulos",
        description: "Consultá, activá o pausá las funciones de esta comunidad.",
        operation: Operation::ManageModules,
        needs: Needs::Token,
    },
    Command {
        name: "proteccion",
        description: "Consultá si hubo ráfagas recientes de comandos o ingresos.",
        operation: Operation::ReadProtection,
        needs: Needs::Token,
    },
    Command {
        name: "encuesta",
        description: "Publicá una encuesta en este canal.",
        operation: Operation::Community(CommunityAction::Poll),
        needs: Needs::Token,
    },
    Command {
        name: "dado",
        description: "Tirá uno o varios dados.",
        operation: Operation::Community(CommunityAction::Dice),
        needs: Needs::Token,
    },
    Command {
        name: "moneda",
        description: "Tirá una moneda.",
        operation: Operation::Community(CommunityAction::Coin),
        needs: Needs::Token,
    },
    Command {
        name: "elegir",
        description: "Elegí al azar entre varias opciones.",
        operation: Operation::Community(CommunityAction::Pick),
        needs: Needs::Token,
    },
    Command {
        name: "recordatorio",
        description: "Programá un aviso en este canal.",
        operation: Operation::Schedule(ScheduleAction::Create),
        needs: Needs::Agenda,
    },
    Command {
        name: "agenda",
        description: "Consultá o cancelá los avisos pendientes de este canal.",
        operation: Operation::Schedule(ScheduleAction::Agenda),
        needs: Needs::Agenda,
    },
    Command {
        name: "sorteo",
        description: "Sorteá ganadores entre una lista y publicalos en este canal.",
        operation: Operation::Draw(DrawAction::Raffle),
        needs: Needs::Token,
    },
    Command {
        name: "equipos",
        description: "Armá equipos al azar con una lista.",
        operation: Operation::Draw(DrawAction::Teams),
        needs: Needs::Token,
    },
    Command {
        name: "ticket",
        description: "Abrí y seguí tus casos privados de soporte.",
        operation: Operation::Support(Scope::Personal),
        needs: Needs::Support,
    },
    Command {
        name: "soporte",
        description: "Activá o pausá el soporte y atendé los casos.",
        operation: Operation::Support(Scope::Staff),
        needs: Needs::Support,
    },
    Command {
        name: "formulario",
        description: "Respondé formularios del servidor o administralos.",
        // Administrarlos exige otro permiso. `request` lo distingue por la acción.
        operation: Operation::Forms(FormAction::Use),
        needs: Needs::Attention,
    },
    Command {
        name: "faq",
        description: "Buscá en las preguntas frecuentes o sugerí una.",
        operation: Operation::Faq(FaqAction::Use),
        needs: Needs::Attention,
    },
];

fn setting_permission(setting: Setting) -> Permissions {
    match setting {
        Setting::Messages | Setting::Notices => Permissions::MANAGE_GUILD,
        Setting::Roles => Permissions::MANAGE_ROLES,
    }
}

/// Permiso que Discord exige para mostrar el comando. `None` si es para todas las personas.
pub fn required(operation: Operation) -> Option<Permissions> {
    match operation {
        Operation::AntiSpam => Some(Permissions::MANAGE_GUILD | Permissions::MANAGE_MESSAGES),
        Operation::ReviewWarnings | Operation::ReviewCases => Some(Permissions::MODERATE_MEMBERS),
        Operation::MyWarnings | Operation::OwnAccess | Operation::Info | Operation::OwnData => None,
        Operation::Reports | Operation::Appeals => None,
        Operation::Directory(DirectoryAction::Read) | Operation::Absence | Operation::Utility => {
            None
        }
        Operation::Forms(FormAction::Use) | Operation::Faq(FaqAction::Use) => None,
        Operation::Directory(DirectoryAction::Manage)
        | Operation::Invites
        | Operation::Forms(FormAction::Manage)
        | Operation::Faq(FaqAction::Manage) => Some(Permissions::MANAGE_GUILD),
        Operation::Verification(VerificationAction::Own | VerificationAction::Accept) => None,
        Operation::Verification(VerificationAction::Staff | VerificationAction::Approve) => {
            Some(Permissions::MODERATE_MEMBERS)
        }
        Operation::Verification(VerificationAction::Configure | VerificationAction::Manage) => {
            Some(Permissions::MANAGE_GUILD | Permissions::MANAGE_ROLES)
        }
        Operation::Roles(_) => Some(setting_permission(Setting::Roles)),
        Operation::Penalties(_) => Some(permission(Moderation::Ban)),
        Operation::ManageAccess | Operation::Integrity => Some(Permissions::ADMINISTRATOR),
        Operation::Channels(_) => Some(Permissions::MANAGE_CHANNELS),
        Operation::AntiRaid(Containment::Manage) | Operation::AutoMod(_) => {
            Some(Permissions::MANAGE_GUILD)
        }
        Operation::Purge => Some(permission(Moderation::ManageMessages)),
        Operation::AntiRaid(Containment::Start) => {
            Some(Permissions::MANAGE_GUILD | Permissions::MANAGE_CHANNELS)
        }
        Operation::ReadDiagnostics
        | Operation::ManageModules
        | Operation::ReadProtection
        | Operation::Diagnose
        | Operation::Draft
        | Operation::ManageRecord
        | Operation::Community(CommunityAction::Poll)
        | Operation::Schedule(_)
        | Operation::Draw(DrawAction::Raffle)
        | Operation::Support(Scope::Staff) => Some(Permissions::MANAGE_GUILD),
        Operation::Moderate(action) => Some(permission(action)),
        Operation::Configure(setting) => Some(setting_permission(setting)),
        Operation::GetHelp
        | Operation::CheckHealth
        | Operation::EventTime(_)
        | Operation::GetSource
        | Operation::ChooseRole
        | Operation::OwnBirthday
        | Operation::Community(
            CommunityAction::Dice | CommunityAction::Coin | CommunityAction::Pick,
        )
        | Operation::Draw(DrawAction::Teams)
        | Operation::Support(Scope::Personal) => None,
    }
}

/// Permiso de Discord que habilita cada acción, tanto para la persona como para el bot.
pub fn permission(action: Moderation) -> Permissions {
    match action {
        Moderation::Timeout => Permissions::MODERATE_MEMBERS,
        Moderation::Kick => Permissions::KICK_MEMBERS,
        Moderation::Ban => Permissions::BAN_MEMBERS,
        Moderation::ManageMessages => Permissions::MANAGE_MESSAGES,
    }
}

pub fn definitions() -> impl Iterator<Item = CreateCommand> {
    COMMANDS.iter().map(|command| {
        let definition = CreateCommand::new(command.name)
            .kind(CommandType::ChatInput)
            .description(command.description)
            .set_options(match command.operation {
                Operation::GetHelp => help::options(),
                Operation::EventTime(_) => event_time::options(),
                Operation::AntiSpam => antispam::options(),
                Operation::ReviewWarnings => warnings::options(),
                Operation::Moderate(_) => moderation::options(command.name),
                Operation::Configure(_) => configure::options(command.name),
                Operation::OwnBirthday => birthdays::options(),
                Operation::ManageModules => admin::options(),
                Operation::Community(action) => community::options(action),
                Operation::Schedule(action) => reminders::options(action),
                Operation::Draw(action) => drawing::options(action),
                Operation::Support(scope) => tickets::options(scope),
                Operation::Diagnose => diagnostics::options(),
                Operation::OwnAccess => {
                    let mut options = diagnostics::access_options();
                    options.extend(access_admin::options());
                    options
                }
                Operation::Info => info::options(),
                Operation::OwnData => privacy::options(),
                Operation::Draft => draft::options(),
                Operation::ManageRecord => record::options(),
                Operation::ReviewCases => record::case_options(),
                Operation::Reports | Operation::Appeals => appeals::options(command.name),
                Operation::Penalties(_) => sanctions::options(),
                Operation::Channels(_) => channels::options(),
                Operation::AntiRaid(_) => antiraid::options(),
                Operation::Integrity => inventory::options(),
                Operation::Verification(_) => verification::options(),
                Operation::Roles(_) => role_admin::options(),
                Operation::Purge => purge::options(),
                Operation::AutoMod(_) => automod::options(),
                Operation::Directory(_) => directory::options(),
                Operation::Invites => invitations::options(),
                Operation::Absence => absences::options(),
                Operation::Utility => utilities::options(),
                Operation::Forms(_) => forms::options(),
                Operation::Faq(_) => faq::options(),
                _ => Vec::new(),
            });
        match required(command.operation) {
            Some(permissions) => definition.default_member_permissions(permissions),
            None => definition,
        }
    })
}

pub fn request(command: &CommandInteraction, guild: GuildId) -> Option<(Operation, Capabilities)> {
    if command.guild_id != Some(guild)
        || command.data.guild_id != Some(guild)
        || command
            .context
            .is_some_and(|ctx| ctx != InteractionContext::Guild)
        || command.data.kind != CommandType::ChatInput
    {
        return None;
    }
    let spec = COMMANDS
        .iter()
        .find(|spec| spec.name == command.data.name)?;
    // Los datos se validan por separado, después de autorizar la operación.
    if !matches!(
        spec.operation,
        Operation::GetHelp
            | Operation::EventTime(_)
            | Operation::AntiSpam
            | Operation::ReviewWarnings
            | Operation::Moderate(_)
            | Operation::Configure(_)
            | Operation::OwnBirthday
            | Operation::ManageModules
            | Operation::Community(_)
            | Operation::Schedule(_)
            | Operation::Draw(_)
            | Operation::Support(_)
            | Operation::Diagnose
            | Operation::OwnAccess
            | Operation::Info
            | Operation::OwnData
            | Operation::Draft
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
            | Operation::Utility
            | Operation::Forms(_)
            | Operation::Faq(_)
    ) && !command.data.options.is_empty()
    {
        return None;
    }
    // Los permisos de la aplicación no describen a la persona que invocó el comando.
    let permissions = command
        .member
        .as_ref()
        .and_then(|member| member.permissions)
        .unwrap_or(Permissions::empty());
    // `/acceso` reúne una consulta propia y la administración, con permisos distintos.
    let operation = if access_admin::manages(command) {
        Operation::ManageAccess
    } else if spec.operation == Operation::Penalties(PenaltyAction::Manage) {
        Operation::Penalties(penalty(command))
    } else {
        match spec.operation {
            Operation::Channels(_) => Operation::Channels(containment(command)),
            Operation::AntiRaid(_) => Operation::AntiRaid(containment(command)),
            Operation::Verification(_) => Operation::Verification(verification::action(command)),
            Operation::Roles(_) if role_admin::starts(command) => {
                Operation::Roles(RoleAction::Start)
            }
            Operation::AutoMod(_) => Operation::AutoMod(containment(command)),
            Operation::Directory(_) => Operation::Directory(directory::action(command)),
            Operation::Forms(_) => Operation::Forms(forms::action(command)),
            Operation::Faq(_) => Operation::Faq(faq::action(command)),
            operation => operation,
        }
    };
    Some((operation, capabilities(permissions)))
}

/// Solo lo que se sabe que no crea sanciones sigue disponible durante una pausa.
fn penalty(command: &CommandInteraction) -> PenaltyAction {
    match command.data.options.as_slice() {
        [action]
            if matches!(
                action.name.as_str(),
                "cancelar" | "pendientes" | "revisar" | "historial"
            ) =>
        {
            PenaltyAction::Manage
        }
        _ => PenaltyAction::Create,
    }
}

/// Solo lo que se sabe que no restringe nada sigue disponible durante una pausa.
fn containment(command: &CommandInteraction) -> Containment {
    // Sin acción se consulta el permiso general del catálogo. El manejador rechaza el pedido vacío.
    if command.data.options.is_empty() {
        return Containment::Manage;
    }
    let Some((action, mut args)) = crate::args::Args::of(command) else {
        return Containment::Start;
    };
    match (command.data.name.as_str(), action) {
        ("canal", "desbloquear" | "reabrir" | "revisar")
        | ("antiraid", "observar" | "umbrales" | "alertas" | "estado" | "levantar") => {
            Containment::Manage
        }
        ("automod", "listar" | "probar" | "desactivar") => Containment::Manage,
        // Comparar no cambia nada. Elegir qué versión vale, sí.
        ("automod", "sincronizar") if args.text("accion").is_none() && args.finish().is_some() => {
            Containment::Manage
        }
        _ => Containment::Start,
    }
}

/// Capacidades que otorgan los permisos efectivos de una persona.
pub fn capabilities(permissions: Permissions) -> Capabilities {
    let has = |required| permissions.intersects(required | Permissions::ADMINISTRATOR);
    Capabilities {
        inspect_runtime: has(Permissions::MANAGE_GUILD),
        timeout_members: has(permission(Moderation::Timeout)),
        kick_members: has(permission(Moderation::Kick)),
        ban_members: has(permission(Moderation::Ban)),
        manage_messages: has(permission(Moderation::ManageMessages)),
        manage_channels: has(Permissions::MANAGE_CHANNELS),
        configure_messages: has(setting_permission(Setting::Messages)),
        configure_roles: has(setting_permission(Setting::Roles)),
        manage_community: has(Permissions::MANAGE_GUILD),
        administer: permissions.administrator(),
    }
}

/// Operación de un comando registrado.
pub fn operation(name: &str) -> Option<Operation> {
    let command = COMMANDS.iter().find(|command| command.name == name)?;
    Some(command.operation)
}

/// Comandos que se detienen al pausar un módulo.
pub fn commands_of(module: Module) -> impl Iterator<Item = &'static str> {
    let own = COMMANDS
        .iter()
        .filter(move |command| command.operation.module() == Some(module));
    own.map(|command| command.name)
}

/// Límite de Discord para el contenido de un mensaje.
const MAX_MESSAGE: usize = 2000;
pub const SHORTENED: &str =
    "\n✂️ Recorté esta vista por el límite de Discord. Los textos guardados no cambian.";
/// Renglón más largo que se conserva entero, por ejemplo un aviso.
const MAX_FIXED: usize = 200;
/// Un texto recortado a menos de esto no se entiende.
const MIN_BLOCK: usize = 40;
/// Una secuencia más larga sin espacios se corta en cualquier parte.
const MAX_WORD: usize = 40;

/// Cuenta como Discord en el peor caso, con dos unidades por emoji.
fn length(text: &str) -> usize {
    text.encode_utf16().count()
}

fn footer(mode: &Mode) -> String {
    match mode {
        Mode::Public(source) => format!("\nCódigo fuente · AGPL-3.0-only · <{source}>"),
        Mode::Private(_) => "\nPrueba privada · AGPL-3.0-only".into(),
    }
}

/// Espacio que el pie deja para el contenido.
fn room(mode: &Mode) -> usize {
    MAX_MESSAGE.saturating_sub(length(&footer(mode)))
}

/// Recorta en el final de una palabra, sin separar los caracteres de un mismo emoji.
fn shorten(text: &str, max: usize) -> String {
    if length(text) <= max {
        return text.into();
    }
    let mut used = length("…");
    let mut kept: Vec<char> = text
        .chars()
        .take_while(|character| {
            used += character.len_utf16();
            used <= max
        })
        .collect();
    let mut next = text.chars().nth(kept.len());
    while next.is_some_and(|next| continues(&kept, next)) {
        next = kept.pop();
    }
    if !next.is_some_and(char::is_whitespace)
        && let Some(space) = kept.iter().rposition(|c| c.is_whitespace())
        && kept.len() - space <= MAX_WORD
    {
        kept.truncate(space);
    }
    let kept: String = kept.into_iter().collect();
    format!("{}…", kept.trim_end())
}

/// Indica que `next` se dibuja junto con lo anterior: tonos de piel, uniones y banderas.
fn continues(previous: &[char], next: char) -> bool {
    let flag = |c: &char| ('\u{1f1e6}'..='\u{1f1ff}').contains(c);
    let flags = previous.iter().rev().take_while(|c| flag(c)).count();
    previous.last() == Some(&'\u{200d}')
        || matches!(next, '\u{200d}' | '\u{20e3}' | '\u{300}'..='\u{36f}')
        || matches!(next, '\u{fe00}'..='\u{fe0f}' | '\u{1f3fb}'..='\u{1f3ff}')
        || (flag(&next) && flags % 2 == 1)
}

/// Reparte el recorte entre los textos largos. Conserva el resultado, los títulos y el aviso final.
fn fit(content: String, room: usize) -> String {
    if length(&content) <= room {
        return content;
    }
    let room = room.saturating_sub(length(SHORTENED));
    let lines: Vec<_> = content.split('\n').collect();
    // Si el texto de una persona imita demasiados títulos, solo se aseguran el inicio y el final.
    for keep_titles in [true, false] {
        let mut blocks: Vec<(bool, String)> = Vec::new();
        for (index, line) in lines.iter().enumerate() {
            let edge = index == 0 || index + 2 >= lines.len();
            let fixed =
                length(line) <= MAX_FIXED && (edge || keep_titles && line.starts_with("**"));
            match blocks.last_mut() {
                Some((false, block)) if !fixed => {
                    block.push('\n');
                    block.push_str(line);
                }
                _ => blocks.push((fixed, (*line).to_owned())),
            }
        }
        let lengths: Vec<_> = blocks.iter().map(|(_, block)| length(block)).collect();
        let total = |max: usize| {
            let sizes = blocks.iter().zip(&lengths);
            let sizes = sizes.map(|((fixed, _), size)| if *fixed { *size } else { max.min(*size) });
            sizes.sum::<usize>() + blocks.len() - 1
        };
        if let Some(max) = (MIN_BLOCK..=room).rev().find(|max| total(*max) <= room) {
            let blocks: Vec<_> = blocks
                .iter()
                .map(|(fixed, block)| shorten(block, if *fixed { MAX_FIXED } else { max }))
                .collect();
            return blocks.join("\n") + SHORTENED;
        }
    }
    shorten(&content, room) + SHORTENED
}

/// Toda respuesta ofrece las fuentes. El contenido se recorta antes que el pie.
pub fn with_footer(content: String, mode: &Mode) -> String {
    fit(content, room(mode)) + &footer(mode)
}

/// Respuesta inmediata a un comando. `now` son los segundos Unix al recibirlo.
pub fn response(
    command: &CommandInteraction,
    reply: Reply,
    mode: &Mode,
    features: &Features,
    now: u64,
) -> CreateInteractionResponse {
    let content = match reply {
        Reply::Help(access) => help::text(command, access, mode, features),
        Reply::EventTime(action) => event_time::render(command, action, now),
        Reply::Alive => "Pong. El bot está activo.".into(),
        Reply::Diagnostics(stats) => {
            let mut text = format!(
                "**Estado de la instancia**\nActividad: {} s\nSolicitudes aceptadas: {} · denegadas: {}",
                stats.uptime.as_secs(),
                stats.accepted,
                stats.denied,
            );
            // El modo HTTP no abre sesiones del Gateway.
            if stats.sessions > 0 {
                text.push_str(&format!(
                    "\nSesiones: {} · reanudaciones: {}",
                    stats.sessions, stats.recoveries
                ));
            }
            text
        }
        Reply::Source => match mode {
            Mode::Public(_) => {
                "Descargá gratis el código fuente de esta versión, bajo GNU AGPL v3.".into()
            }
            Mode::Private(_) => {
                "Código local en crates/ y adapters/. Consultá LICENSE en el proyecto.".into()
            }
        },
        // El Gateway ejecuta la acción. El modo HTTP no tiene el token necesario.
        Reply::Authorized => TOKENLESS.into(),
        Reply::Denied(Denial::Paused(_)) if command.data.name == "automod" => {
            format!("{PAUSED}\n{}", automod::STILL_ACTIVE)
        }
        Reply::Denied(denial) => return refusal(denial, mode),
    };
    let mut content = with_footer(content, mode);
    if matches!(reply, Reply::Source) {
        content.push_str(concat!(
            "\n[Privacidad](https://github.com/ParmenidesEleates/T-CUM3.0/blob/main/PRIVACY.md)",
            " · [Términos](https://github.com/ParmenidesEleates/T-CUM3.0/blob/main/TERMS.md)",
            "\nSoporte por mensaje privado a la administración del servidor.",
        ));
    }
    private(content)
}

/// Rechazo de un comando o de un botón.
pub fn refusal(denial: Denial, mode: &Mode) -> CreateInteractionResponse {
    let content = match denial {
        Denial::Forbidden => {
            "No tenés el permiso de Discord que hace falta para usar este comando."
        }
        Denial::Paused(_) => PAUSED,
    };
    private(with_footer(content.into(), mode))
}

/// Respuesta inmediata y privada con un texto del bot.
pub fn told(text: String, mode: &Mode) -> CreateInteractionResponse {
    private(with_footer(text, mode))
}

/// Solo la ve quien hizo el pedido y no menciona a nadie.
fn private(content: String) -> CreateInteractionResponse {
    let message = CreateInteractionResponseMessage::new()
        .content(content)
        .ephemeral(true)
        .allowed_mentions(CreateAllowedMentions::new());
    CreateInteractionResponse::Message(message)
}
