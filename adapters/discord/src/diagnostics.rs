// SPDX-License-Identifier: AGPL-3.0-only
//! Opciones y textos de `/diagnostico` y `/acceso`. La aplicación ya comprobó el permiso.
use bot_application::{
    Access, Denial,
    diagnostics::{Check, Fact, Outcome},
    modules::Module,
};
use serenity::all::{
    ChannelId, ChannelType, CommandDataOptionValue, CommandInteraction, CommandOptionType,
    CreateCommandOption, GuildId, Http, Permissions, RoleId,
};

use crate::{
    admin, birthdays,
    diagnostic_checks::{
        self, ChannelFinding, Feature, Finding, Instance, ModuleFinding, ModuleState, Rejection,
    },
    gateway::NEEDS_INTENT,
    instance_report,
    settings::UNSAVED,
    translate,
};

#[cfg(test)]
mod tests;

const CHANNELS: [ChannelType; 2] = [ChannelType::Text, ChannelType::News];

const INVALID: &str = "Revisá los datos del comando.";
const ROLE_ELSEWHERE: &str =
    "La opción `rol` solo sirve para revisar `panel-roles`. Quitala o elegí esa función.";
const UNVERIFIED: &str = "\n**Sin verificar**";
const OWN_SCOPE: &str = "\nEsto cubre tus permisos en este canal. No comprueba al bot.";

/// Nombres con los que Discord muestra cada permiso en español.
const NAMES: [(Permissions, &str); 11] = [
    (Permissions::VIEW_CHANNEL, "Ver canal"),
    (Permissions::SEND_MESSAGES, "Enviar mensajes"),
    (
        Permissions::SEND_MESSAGES_IN_THREADS,
        "Enviar mensajes en hilos",
    ),
    (Permissions::SEND_POLLS, "Crear encuestas"),
    (
        Permissions::READ_MESSAGE_HISTORY,
        "Leer el historial de mensajes",
    ),
    (Permissions::MANAGE_GUILD, "Gestionar servidor"),
    (Permissions::MANAGE_MESSAGES, "Gestionar mensajes"),
    (Permissions::MANAGE_ROLES, "Gestionar roles"),
    (
        Permissions::MODERATE_MEMBERS,
        "Aislar temporalmente a miembros",
    ),
    (Permissions::KICK_MEMBERS, "Expulsar miembros"),
    (Permissions::BAN_MEMBERS, "Banear miembros"),
];

/// Permisos que se otorgan en el rol del bot. Los demás se corrigen en el canal.
const BY_ROLE: Permissions = Permissions::MANAGE_GUILD
    .union(Permissions::MANAGE_ROLES)
    .union(Permissions::MODERATE_MEMBERS)
    .union(Permissions::KICK_MEMBERS)
    .union(Permissions::BAN_MEMBERS);

/// Permisos del canal que usa alguna función, con los comandos que dependen de cada uno.
const IN_CHANNEL: [(Permissions, &[Feature]); 4] = [
    (
        Permissions::SEND_MESSAGES,
        &[
            Feature::RolePanel,
            Feature::Welcome,
            Feature::Farewell,
            Feature::Birthdays,
            Feature::Reminder,
            Feature::Poll,
            Feature::Raffle,
        ],
    ),
    (Permissions::SEND_POLLS, &[Feature::Poll]),
    (Permissions::READ_MESSAGE_HISTORY, &[Feature::Purge]),
    (
        Permissions::MANAGE_MESSAGES,
        &[Feature::Purge, Feature::AntiSpam],
    ),
];

/// Lo que ofrece esta instalación, sin el almacén, para armar los textos.
#[derive(Clone, Copy, Debug)]
struct Installation {
    saves: bool,
    sees_members: bool,
    birthdays: bool,
}

impl From<&Instance<'_>> for Installation {
    fn from(instance: &Instance<'_>) -> Self {
        Self {
            saves: instance.store.can_save(),
            sees_members: instance.sees_members,
            birthdays: instance.birthdays,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Request {
    Feature(Feature, Option<ChannelId>, Option<RoleId>),
    Channel(Option<ChannelId>),
    Modules,
    Server,
    Latency,
    Storage,
}

fn subcommand(name: &str, description: &str) -> CreateCommandOption {
    CreateCommandOption::new(CommandOptionType::SubCommand, name, description)
}

fn feature_option(description: &str) -> CreateCommandOption {
    let option = CreateCommandOption::new(CommandOptionType::String, "funcion", description);
    Feature::ALL.into_iter().fold(option, |option, feature| {
        option.add_string_choice(feature.command(), feature.command())
    })
}

fn channel_option(description: &str) -> CreateCommandOption {
    CreateCommandOption::new(CommandOptionType::Channel, "canal", description)
        .channel_types(CHANNELS.to_vec())
}

/// Subcomandos de `/diagnostico`.
pub fn options() -> Vec<CreateCommandOption> {
    vec![
        subcommand("permisos", "Averiguá por qué falla una función.")
            .add_sub_option(feature_option("Función que querés revisar.").required(true))
            .add_sub_option(channel_option(
                "Dónde revisarla. Si no elegís, el configurado o este.",
            ))
            .add_sub_option(CreateCommandOption::new(
                CommandOptionType::Role,
                "rol",
                "Solo para panel-roles: el rol que querés ofrecer.",
            )),
        subcommand("canal", "Consultá qué permisos tiene el bot en un canal.").add_sub_option(
            channel_option("Canal que querés revisar. Si no elegís, este."),
        ),
        subcommand("modulos", "Consultá si cada módulo está listo para usar."),
        subcommand("servidor", "Consultá los permisos y la jerarquía del bot."),
        subcommand("latencia", "Medí la conexión del bot con Discord."),
        subcommand(
            "almacenamiento",
            "Consultá si el bot puede guardar sus datos.",
        ),
    ]
}

/// Subcomandos de `/acceso`.
pub fn access_options() -> Vec<CreateCommandOption> {
    vec![
        subcommand("comprobar", "Consultá qué podés usar en este canal.").add_sub_option(
            feature_option("Función que querés consultar. Si no elegís, todas."),
        ),
    ]
}

#[derive(Default)]
struct Arguments {
    feature: Option<Feature>,
    channel: Option<ChannelId>,
    role: Option<RoleId>,
}

/// Lee el único subcomando. Una opción repetida, desconocida o de otro tipo anula todo.
fn arguments<'a>(command: &'a CommandInteraction, name: &str) -> Option<(&'a str, Arguments)> {
    use CommandDataOptionValue::{Channel, Role, String, SubCommand};
    let data = &command.data;
    let [action] = data.options.as_slice() else {
        return None;
    };
    let SubCommand(options) = &action.value else {
        return None;
    };
    if data.name != name {
        return None;
    }
    let offered = |id| {
        let channel = data.resolved.channels.get(id);
        channel.is_some_and(|channel| CHANNELS.contains(&channel.kind))
    };
    let mut found = Arguments::default();
    for option in options {
        let repeated = match (option.name.as_str(), &option.value) {
            ("funcion", String(key)) => {
                let feature = Feature::ALL.into_iter().find(|f| f.command() == key)?;
                found.feature.replace(feature).is_some()
            }
            ("canal", Channel(id)) if offered(id) => found.channel.replace(*id).is_some(),
            ("rol", Role(id)) if data.resolved.roles.contains_key(id) => {
                found.role.replace(*id).is_some()
            }
            _ => return None,
        };
        if repeated {
            return None;
        }
    }
    Some((&action.name, found))
}

/// El error es para la persona.
fn parse(command: &CommandInteraction) -> Result<Request, &'static str> {
    let (action, found) = arguments(command, "diagnostico").ok_or(INVALID)?;
    // Cada subcomando enumera todas las opciones, también las que no admite.
    match (action, found.feature, found.channel, found.role) {
        ("permisos", Some(feature), _, Some(_)) if feature != Feature::RolePanel => {
            Err(ROLE_ELSEWHERE)
        }
        ("permisos", Some(feature), channel, role) => Ok(Request::Feature(feature, channel, role)),
        ("canal", None, channel, None) => Ok(Request::Channel(channel)),
        ("modulos", None, None, None) => Ok(Request::Modules),
        ("servidor", None, None, None) => Ok(Request::Server),
        ("latencia", None, None, None) => Ok(Request::Latency),
        ("almacenamiento", None, None, None) => Ok(Request::Storage),
        _ => Err(INVALID),
    }
}

/// `Some(None)` pide todas las funciones.
fn parse_access(command: &CommandInteraction) -> Option<Option<Feature>> {
    match arguments(command, "acceso")? {
        (
            "comprobar",
            Arguments {
                feature,
                channel: None,
                role: None,
            },
        ) => Some(feature),
        _ => None,
    }
}

/// La misma etiqueta que en `/modulos`.
fn module_name(module: Module) -> &'static str {
    admin::describe(module).1
}

pub fn join(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [only] => only.clone(),
        [start @ .., last] => format!("{} y {last}", start.join(", ")),
    }
}

/// Nombres en negrita. Vacío si no se reconoce ninguno.
pub fn names(permissions: Permissions) -> Vec<String> {
    NAMES
        .iter()
        .filter(|(permission, _)| permissions.contains(*permission))
        .map(|(_, name)| format!("**{name}**"))
        .collect()
}

pub fn mention(feature: Feature) -> String {
    format!("`/{}`", feature.command())
}

/// Permiso que necesita la persona.
fn required(feature: Feature) -> String {
    let operation = translate::operation(feature.command());
    let permissions = operation.and_then(translate::required);
    join(&names(permissions.unwrap_or(Permissions::empty())))
}

/// Causas de la instalación que afectan a una función.
fn lacking(feature: Feature, installation: Installation) -> Vec<&'static str> {
    use Feature::{AutoRole, Birthdays, Farewell, Reminder, Welcome};
    let arrivals = matches!(feature, AutoRole | Welcome | Farewell);
    let saved = arrivals || matches!(feature, Birthdays | Reminder);
    let mut causes = Vec::new();
    if saved && !installation.saves {
        causes.push(UNSAVED);
    }
    if arrivals && !installation.sees_members {
        // Otras respuestas lo agregan al final, con su propio salto de línea.
        causes.push(NEEDS_INTENT.trim_start());
    }
    if feature == Birthdays && !installation.birthdays {
        causes.push(birthdays::UNAVAILABLE);
    }
    causes
}

/// Lo guardado también deja de servir si se borra el canal o el rol.
fn setup(feature: Feature) -> String {
    let what = match feature {
        Feature::AutoRole => "rol",
        Feature::Welcome | Feature::Farewell | Feature::Birthdays => "canal",
        _ => return "Falta completar su configuración.".into(),
    };
    format!(
        "No tiene un {what} válido. Usá `/{} activar`.",
        feature.command()
    )
}

/// Correcciones para los permisos del bot, separadas según dónde se otorgan.
fn grants(missing: Permissions, place: &str, hidden: bool) -> Vec<String> {
    // La falta de acceso al canal ya figura como un problema propio.
    let missing = if hidden {
        missing - Permissions::VIEW_CHANNEL
    } else {
        missing
    };
    let lack = |names: &[String]| {
        let (verb, fix) = if names.len() == 1 {
            ("falta", "Activalo")
        } else {
            ("faltan", "Activalos")
        };
        (format!("Al bot le {verb} {}", join(names)), fix)
    };
    let mut lines = Vec::new();
    let by_role = names(missing & BY_ROLE);
    if !by_role.is_empty() {
        let (lack, fix) = lack(&by_role);
        lines.push(format!("{lack}. {fix} en los ajustes de su rol."));
    }
    let in_channel = names(missing - BY_ROLE);
    if !in_channel.is_empty() {
        let (lack, fix) = lack(&in_channel);
        lines.push(format!("{lack} en {place}. {fix} en ese canal."));
    }
    if lines.is_empty() && !(hidden && missing.is_empty()) {
        lines.push("Al bot le falta un permiso para esta función. Revisá los de su rol.".into());
    }
    lines
}

fn problems(finding: &Finding, checks: &[Check], installation: Installation) -> Vec<String> {
    let feature = finding.feature;
    let place = finding
        .channel
        .map_or("el canal de esta función".into(), |id| format!("<#{id}>"));
    let role = finding.role.map(|id| format!("<@&{id}>"));
    // En moderación, la jerarquía se compara con una persona.
    let target = role.clone().unwrap_or_else(|| {
        if by_person(feature) {
            "la persona elegida".into()
        } else {
            "ese rol".into()
        }
    });
    let hidden = checks.contains(&Check::ChannelVisible);
    let explain = |check: &Check| match check {
        Check::Active => {
            let module = translate::operation(feature.command()).and_then(|o| o.module());
            let name = module.map_or(String::new(), |m| format!(" **{}**", module_name(m)));
            vec![format!(
                "El módulo{name} está en pausa. Reanudalo con `/modulos activar`."
            )]
        }
        Check::Dependency => {
            let causes = lacking(feature, installation);
            if causes.is_empty() {
                vec!["A esta instalación le falta algo. Consultá a quien mantiene el bot.".into()]
            } else {
                causes.into_iter().map(Into::into).collect()
            }
        }
        Check::Configured => vec![setup(feature)],
        Check::ChannelKind => vec![format!(
            "{} no funciona en {place}. Elegí un canal de texto o de anuncios.",
            mention(feature)
        )],
        Check::ChannelVisible => vec![format!(
            "El bot no ve {place}. Dale **Ver canal** en los permisos del canal."
        )],
        Check::BotPermission => grants(finding.missing, &place, hidden),
        Check::RoleAllowed => {
            let role = role.as_deref().unwrap_or("Ese rol");
            vec![format!(
                "{role} no se puede repartir: tiene permisos sensibles o lo administra Discord. Elegí otro."
            )]
        }
        Check::BotRank => vec![format!(
            "El rol del bot no supera a {target}. Subilo en **Ajustes del servidor → Roles**."
        )],
        Check::ActorRank => vec![format!(
            "Tu rol más alto no supera a {target}. Pedile ayuda a alguien con un rol superior."
        )],
    };
    checks.iter().flat_map(explain).collect()
}

/// La función actúa sobre una persona, que recién se elige al usarla.
fn by_person(feature: Feature) -> bool {
    matches!(feature, Feature::Timeout | Feature::Kick | Feature::Ban)
}

/// Datos sin comprobar y si conviene reintentar. Lo que depende de una elección no cambia al hacerlo.
fn pending(finding: &Finding, unverified: &[Check]) -> (Vec<&'static str>, bool) {
    let hint = if by_person(finding.feature) {
        Some(
            "la jerarquía: depende de la persona elegida. El rol del bot y el tuyo tienen que estar por encima.",
        )
    } else if finding.feature == Feature::RolePanel && finding.role.is_none() {
        Some("la jerarquía y si el rol se puede repartir: repetí la consulta con la opción `rol`.")
    } else {
        None
    };
    let hierarchy = [Check::RoleAllowed, Check::BotRank, Check::ActorRank];
    let checks = unverified
        .iter()
        .filter(|check| hint.is_none() || !hierarchy.contains(check));
    let mut lines: Vec<_> = checks
        .map(|check| match check {
            Check::Active => "si el módulo está activo",
            Check::Dependency => "si la instalación tiene lo necesario",
            Check::Configured => "la configuración guardada",
            Check::ChannelKind => "si el tipo de canal sirve",
            Check::ChannelVisible => "si el bot ve el canal",
            Check::BotPermission => "los permisos del bot",
            Check::RoleAllowed => "si el rol se puede repartir",
            Check::BotRank => "si el rol del bot está por encima",
            Check::ActorRank => "si tu rol está por encima",
        })
        .collect();
    let retry = !lines.is_empty();
    lines.extend(hint);
    (lines, retry)
}

fn describe_feature(finding: &Finding, installation: Installation) -> String {
    let name = mention(finding.feature);
    let (checks, unverified) = match &finding.outcome {
        Outcome::Forbidden => {
            let needed = required(finding.feature);
            return format!("**No tenés permiso para usar {name}.** Necesitás {needed}.");
        }
        Outcome::Unconfirmed => return describe_rejection(Rejection::Unconfirmed).into(),
        Outcome::Checked {
            problems,
            unverified,
        } => (problems, unverified),
    };
    let problems = problems(finding, checks, installation);
    let (pending, retry) = pending(finding, unverified);
    let mut text = match (problems.len(), pending.is_empty()) {
        (0, true) => format!("**No encontré problemas en {name}.**"),
        (0, false) => {
            format!("**No encontré problemas en {name}, pero quedó algo sin verificar.**")
        }
        (1, _) => format!("**{name} tiene 1 problema por resolver.**"),
        (count, _) => format!("**{name} tiene {count} problemas por resolver.**"),
    };
    let reviewed: Vec<_> = [
        finding.channel.map(|id| format!("<#{id}>")),
        finding.role.map(|id| format!("<@&{id}>")),
    ]
    .into_iter()
    .flatten()
    // Los problemas ya nombran lo que revisan.
    .filter(|mention| !problems.iter().any(|problem| problem.contains(mention)))
    .collect();
    if !reviewed.is_empty() {
        text.push_str(&format!("\nRevisé {}.", join(&reviewed)));
    }
    for (index, problem) in problems.iter().enumerate() {
        text.push_str(&format!("\n{}. {problem}", index + 1));
    }
    if !pending.is_empty() {
        text.push_str(UNVERIFIED);
        for line in pending {
            text.push_str(&format!("\n- {line}"));
        }
        if retry {
            text.push_str("\nSin verificar no significa denegado. Probá de nuevo.");
        }
    }
    text
}

/// El comando se escribió en un hilo. Las opciones no permiten elegir otro.
fn in_thread(command: &CommandInteraction) -> bool {
    use ChannelType::{NewsThread, PrivateThread, PublicThread};
    let channel = command.channel.as_ref();
    channel.is_some_and(|c| matches!(c.kind, NewsThread | PrivateThread | PublicThread))
}

/// Permisos que usan las funciones en ese canal, con los comandos que dependen de cada uno.
fn relevant(thread: bool) -> Vec<(Permissions, Vec<Feature>)> {
    use Feature::{AntiSpam, Birthdays, Farewell, Welcome};
    // Estas funciones no admiten hilos.
    let excluded =
        |feature: &Feature| thread && matches!(feature, Welcome | Farewell | Birthdays | AntiSpam);
    IN_CHANNEL
        .iter()
        .map(|(needed, features)| {
            let needed = if thread && *needed == Permissions::SEND_MESSAGES {
                Permissions::SEND_MESSAGES_IN_THREADS
            } else {
                *needed
            };
            let features = features.iter().copied().filter(|f| !excluded(f));
            (needed, features.collect())
        })
        .collect()
}

fn describe_channel(finding: &ChannelFinding, thread: bool) -> String {
    let place = format!("<#{}>", finding.channel);
    let mut text = match finding.visible {
        Fact::Yes => format!("**El bot ve {place}.**"),
        Fact::No => format!(
            "**El bot no ve {place}.** Para usarlo acá, dale **Ver canal** en los permisos del canal."
        ),
        Fact::Unknown => format!("**No pude comprobar si el bot ve {place}.**"),
    };
    // Sin ver el canal no rige ningún permiso, y los datos no dicen cuáles están otorgados.
    let hidden = finding.visible == Fact::No;
    if let Some(granted) = finding.granted.filter(|_| !hidden) {
        let (has, lacks): (Vec<_>, Vec<_>) = relevant(thread)
            .into_iter()
            .partition(|(needed, _)| granted.administrator() || granted.contains(*needed));
        if !has.is_empty() {
            let has: Vec<_> = has.iter().flat_map(|(needed, _)| names(*needed)).collect();
            text.push_str(&format!("\nTiene: {}.", join(&has).replace("**", "")));
        }
        if !lacks.is_empty() {
            text.push_str("\nLe falta:");
            for (needed, features) in &lacks {
                let affected: Vec<_> = features.iter().copied().map(mention).collect();
                text.push_str(&format!(
                    "\n- {} · afecta a {}",
                    join(&names(*needed)),
                    join(&affected)
                ));
            }
            text.push_str("\nSolo hace falta si usás esas funciones en este canal.");
        }
    }
    if hidden {
        text.push_str(UNVERIFIED);
        text.push_str("\n- los demás permisos: repetí la consulta cuando el bot lo vea.");
        return text;
    }
    let unknown = [
        (finding.visible == Fact::Unknown).then_some("si el bot ve el canal"),
        finding.granted.is_none().then_some("los permisos del bot"),
    ];
    if unknown.iter().any(Option::is_some) {
        text.push_str(UNVERIFIED);
        for line in unknown.into_iter().flatten() {
            text.push_str(&format!("\n- {line}"));
        }
        text.push_str("\nProbá de nuevo en un momento.");
    }
    text
}

fn describe_modules(findings: &[ModuleFinding], installation: Installation) -> String {
    if findings.is_empty() {
        return "No pude consultar los módulos. Probá de nuevo en un momento.".into();
    }
    let total = findings.len();
    let count = |state| findings.iter().filter(|f| f.state == state).count();
    let ready = count(ModuleState::Ready);
    let mut text = if ready == total {
        format!("**Los {total} módulos están listos.**")
    } else {
        format!("**{ready} de {total} módulos listos.**")
    };
    let mut causes: Vec<&str> = Vec::new();
    for finding in findings {
        let state = match (finding.state, finding.module) {
            (ModuleState::Ready, _) => "listo",
            (ModuleState::Paused, _) => "en pausa",
            (ModuleState::MissingDependency, module) => {
                let feature = match module {
                    Module::Notices => Some(Feature::Welcome),
                    Module::Roles => Some(Feature::AutoRole),
                    Module::Reminders => Some(Feature::Reminder),
                    _ => None,
                };
                for cause in feature.map_or(Vec::new(), |f| lacking(f, installation)) {
                    if !causes.contains(&cause) {
                        causes.push(cause);
                    }
                }
                if module == Module::Roles {
                    "falta algo en la instalación para el rol automático"
                } else {
                    "falta algo en la instalación"
                }
            }
            (ModuleState::Unconfigured, Module::Notices) => {
                "sin configurar. Usá `/bienvenida activar` o `/despedida activar`"
            }
            (ModuleState::Unconfigured, Module::Roles) => {
                "sin configurar. Usá `/rol-automatico activar`"
            }
            (ModuleState::Unconfigured, _) => "sin configurar",
        };
        text.push_str(&format!("\n{} · {state}", module_name(finding.module)));
    }
    if count(ModuleState::Paused) > 0 {
        text.push_str("\nPara reanudar uno, usá `/modulos activar`.");
    }
    for cause in causes {
        text.push_str(&format!("\n{cause}"));
    }
    text.push_str(UNVERIFIED);
    text.push_str(
        "\n- los permisos del bot, los saludos de cumpleaños y si todavía existen los canales y roles guardados. Usá `/diagnostico permisos`.",
    );
    text
}

/// No distingue si el recurso existe.
fn describe_rejection(rejection: Rejection) -> &'static str {
    match rejection {
        Rejection::Channel => {
            "No puedo revisar ese canal. Elegí uno de texto o de anuncios que puedas ver."
        }
        Rejection::Role => "No puedo revisar ese rol. Elegí otro de este servidor.",
        Rejection::Access => "No puedo mostrarte el resultado con tus permisos actuales.",
        Rejection::Unconfirmed => {
            "No pude confirmar tu acceso y no muestro ningún resultado. Probá de nuevo en un momento."
        }
    }
}

/// Atiende `/diagnostico`. Los fallos de Discord forman parte del resultado. `received` es la
/// llegada del pedido, en milisegundos Unix.
pub async fn run(
    http: &Http,
    command: &CommandInteraction,
    guild: GuildId,
    instance: &Instance<'_>,
    received: i64,
) -> String {
    let result = match parse(command) {
        Err(reason) => return reason.into(),
        Ok(Request::Feature(feature, channel, role)) => {
            diagnostic_checks::feature(http, command, guild, instance, feature, channel, role)
                .await
                .map(|finding| describe_feature(&finding, instance.into()))
        }
        Ok(Request::Channel(channel)) => diagnostic_checks::channel(http, command, guild, channel)
            .await
            .map(|finding| describe_channel(&finding, channel.is_none() && in_thread(command))),
        Ok(Request::Modules) => {
            let findings = diagnostic_checks::modules(instance).await;
            Ok(describe_modules(&findings, instance.into()))
        }
        Ok(Request::Server) => diagnostic_checks::server(http, command, guild)
            .await
            .map(|finding| instance_report::server(&finding)),
        Ok(Request::Latency) => {
            let waited = instance_report::waited(command, received);
            Ok(instance_report::latency(http, guild, waited).await)
        }
        Ok(Request::Storage) => Ok(instance_report::storage(instance).await),
    };
    result.unwrap_or_else(|rejection| describe_rejection(rejection).into())
}

/// Quien no tiene permiso no se entera de una pausa.
fn check(feature: Feature, access: Access) -> Result<(), Denial> {
    let operation = translate::operation(feature.command()).ok_or(Denial::Forbidden)?;
    access.check(operation)
}

fn describe_access(feature: Feature, access: Access) -> String {
    let name = mention(feature);
    match check(feature, access) {
        Ok(()) => format!("**Podés usar {name}.**"),
        Err(Denial::Paused(_)) => {
            format!("**{name} está en pausa.** Tenés permiso, pero la administración la pausó.")
        }
        Err(Denial::Forbidden) => format!(
            "**No tenés permiso para usar {name}.** Necesitás {}.",
            required(feature)
        ),
    }
}

fn describe_all_access(access: Access) -> String {
    let (mut available, mut paused) = (Vec::new(), Vec::new());
    // Se agrupan por permiso para no repetirlo en cada función.
    let mut denied: Vec<(String, Vec<String>)> = Vec::new();
    for feature in Feature::ALL {
        let name = mention(feature);
        match check(feature, access) {
            Ok(()) => available.push(name),
            Err(Denial::Paused(_)) => paused.push(name),
            Err(Denial::Forbidden) => {
                let needed = required(feature);
                match denied.iter_mut().find(|(other, _)| *other == needed) {
                    Some((_, names)) => names.push(name),
                    None => denied.push((needed, vec![name])),
                }
            }
        }
    }
    let mut text = match available.len() {
        0 => "**No podés usar ninguna de estas funciones.**".into(),
        count => format!(
            "**Podés usar {count} de {} funciones.**",
            Feature::ALL.len()
        ),
    };
    for (title, names) in [("Disponibles", available), ("En pausa", paused)] {
        if !names.is_empty() {
            text.push_str(&format!("\n{title}: {}", names.join(", ")));
        }
    }
    if !denied.is_empty() {
        text.push_str("\nTe falta permiso para:");
        for (needed, names) in denied {
            text.push_str(&format!("\n- {needed}: {}", names.join(", ")));
        }
    }
    text
}

/// Atiende `/acceso` con los permisos que Discord envió junto al pedido. No consulta la red.
pub fn own_access(command: &CommandInteraction, access: Access) -> String {
    let Some(feature) = parse_access(command) else {
        return INVALID.into();
    };
    let text = match feature {
        Some(feature) => describe_access(feature, access),
        None => describe_all_access(access),
    };
    text + OWN_SCOPE
}
