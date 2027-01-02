// SPDX-License-Identifier: AGPL-3.0-only
//! Opciones y textos para conceder y quitar funciones. La aplicación ya comprobó que quien
//! hace el pedido administra el servidor.
use bot_application::access::{
    Error, Function, Grant, Granted, Holder, MAX_DAYS, MAX_GRANTS, Requester,
};
use serenity::all::{
    ChannelId, ChannelType, CommandDataOptionValue, CommandInteraction, CommandOptionType,
    CreateCommandOption, GuildId, Permissions, RoleId, UserId,
};

use crate::access_store::AccessStore;

#[cfg(test)]
mod tests;

const PER_PAGE: usize = 10;
const INVALID: &str = "Revisá los datos del comando.";
pub const UNAVAILABLE: &str = "Los accesos no están disponibles en esta instalación. Hacen falta una carpeta y una clave de datos. La ventana o el registro del bot indica el motivo.";
/// Discord decide qué comandos muestra. El bot no puede cambiarlo.
const MENU: &str = "\nDiscord puede seguir ocultando el comando. Habilitalo en **Ajustes del servidor → Integraciones**, en este bot.";
const READS_CASES: &str = "\n🔒 Va a poder leer y responder los casos sin área, también los anteriores. Los de un área los atienden los roles que elijas con `/soporte colas`.";

/// Clave guardada en disco y elegida en el menú.
pub fn key(function: Function) -> &'static str {
    match function {
        Function::Polls => "encuestas",
        Function::Raffles => "sorteos",
        Function::Reminders => "recordatorios",
        Function::Support => "soporte",
    }
}

pub fn function(key: &str) -> Option<Function> {
    Function::ALL.into_iter().find(|f| self::key(*f) == key)
}

pub fn label(function: Function) -> &'static str {
    match function {
        Function::Polls => "Encuestas",
        Function::Raffles => "Sorteos",
        Function::Reminders => "Recordatorios y agenda",
        Function::Support => "Atención de soporte",
    }
}

/// Subcomandos de `/acceso` que administran. `comprobar` es para cualquier persona.
pub fn options() -> Vec<CreateCommandOption> {
    use CommandOptionType::{Channel, Integer, Role, String, SubCommand, User};
    let action = |name: &str, text: &str| CreateCommandOption::new(SubCommand, name, text);
    let function = |text: &str| {
        let option = CreateCommandOption::new(String, "funcion", text);
        Function::ALL.into_iter().fold(option, |option, function| {
            option.add_string_choice(label(function), key(function))
        })
    };
    let role = || CreateCommandOption::new(Role, "rol", "Rol del servidor.").required(true);
    let person = || CreateCommandOption::new(User, "persona", "Persona.").required(true);
    let channel = || {
        CreateCommandOption::new(Channel, "canal", "Único canal. Si no elegís, todos.")
            .channel_types(vec![ChannelType::Text, ChannelType::News])
    };
    let days = |text: &str| {
        CreateCommandOption::new(Integer, "dias", text)
            .min_int_value(1)
            .max_int_value(MAX_DAYS as u64)
    };
    vec![
        action("listar", "Administración: consultá los accesos concedidos.").add_sub_option(
            CreateCommandOption::new(Integer, "pagina", "Número de página.").min_int_value(1),
        ),
        action("asignar", "Administración: concedé una función a un rol.")
            .add_sub_option(function("Función que va a poder usar.").required(true))
            .add_sub_option(role())
            .add_sub_option(channel())
            .add_sub_option(days("Días hasta que venza. Si no elegís, no vence.")),
        action("quitar", "Administración: quitale una función a un rol.")
            .add_sub_option(function("Función que deja de usar.").required(true))
            .add_sub_option(role()),
        action(
            "delegar",
            "Administración: concedé una función a una persona por unos días.",
        )
        .add_sub_option(function("Función que va a poder usar.").required(true))
        .add_sub_option(person())
        .add_sub_option(days("Días hasta que venza.").required(true))
        .add_sub_option(channel()),
        action(
            "revocar",
            "Administración: quitale a una persona lo que le delegaste.",
        )
        .add_sub_option(person())
        .add_sub_option(function("Función. Si no elegís, todas.")),
    ]
}

/// El pedido administra accesos, en lugar de consultar el propio.
pub fn manages(command: &CommandInteraction) -> bool {
    let action = command.data.options.first();
    command.data.name == "acceso" && action.is_some_and(|action| action.name != "comprobar")
}

enum Action {
    List(usize),
    Give {
        holder: Holder,
        function: Function,
        channel: Option<ChannelId>,
        days: Option<i64>,
    },
    Take(Holder, Option<Function>),
}

#[derive(Default)]
struct Arguments {
    function: Option<Function>,
    role: Option<RoleId>,
    person: Option<UserId>,
    channel: Option<ChannelId>,
    days: Option<i64>,
    page: Option<i64>,
}

/// Acepta solo lo que ofrece el registro. Una opción repetida, ajena o de otro tipo anula todo.
fn parse(command: &CommandInteraction, guild: GuildId) -> Result<Action, &'static str> {
    use CommandDataOptionValue::{Channel, Integer, Role, String, SubCommand, User};
    let data = &command.data;
    let [action] = data.options.as_slice() else {
        return Err(INVALID);
    };
    let SubCommand(options) = &action.value else {
        return Err(INVALID);
    };
    let mut found = Arguments::default();
    for option in options {
        let repeated = match (option.name.as_str(), &option.value) {
            ("funcion", String(key)) => {
                let chosen = function(key).ok_or(INVALID)?;
                found.function.replace(chosen).is_some()
            }
            ("rol", Role(id)) if data.resolved.roles.contains_key(id) => {
                found.role.replace(*id).is_some()
            }
            ("persona", User(id)) if data.resolved.users.contains_key(id) => {
                found.person.replace(*id).is_some()
            }
            ("canal", Channel(id)) if data.resolved.channels.contains_key(id) => {
                found.channel.replace(*id).is_some()
            }
            ("dias", Integer(days)) => found.days.replace(*days).is_some(),
            ("pagina", Integer(page)) => found.page.replace(*page).is_some(),
            _ => return Err(INVALID),
        };
        if repeated {
            return Err(INVALID);
        }
    }
    if found.role.is_some_and(|role| role.get() == guild.get()) {
        return Err("No concedo funciones a todo el servidor. Elegí un rol con menos personas.");
    }
    let bot = |id: &UserId| data.resolved.users.get(id).is_some_and(|user| user.bot);
    if action.name == "delegar" && found.person.as_ref().is_some_and(bot) {
        return Err("Los accesos son para personas, no para bots.");
    }
    let role = found.role.map(|id| Holder::Role(id.get()));
    let person = found.person.map(|id| Holder::Person(id.get()));
    let Arguments {
        function,
        channel,
        days,
        page,
        ..
    } = found;
    // Cada subcomando enumera todas las opciones, también las que no admite.
    match (
        action.name.as_str(),
        function,
        role,
        person,
        channel,
        days,
        page,
    ) {
        ("listar", None, None, None, None, None, page) => {
            let page = usize::try_from(page.unwrap_or(1)).ok();
            page.filter(|page| *page > 0)
                .map(Action::List)
                .ok_or(INVALID)
        }
        ("asignar", Some(function), Some(holder), None, channel, days, None)
        | ("delegar", Some(function), None, Some(holder), channel, days @ Some(_), None) => {
            Ok(Action::Give {
                holder,
                function,
                channel,
                days,
            })
        }
        ("quitar", function @ Some(_), Some(holder), None, None, None, None)
        | ("revocar", function, None, Some(holder), None, None, None) => {
            Ok(Action::Take(holder, function))
        }
        _ => Err(INVALID),
    }
}

fn mention(holder: Holder) -> String {
    match holder {
        Holder::Role(id) => format!("<@&{id}>"),
        Holder::Person(id) => format!("<@{id}>"),
    }
}

fn describe(grant: &Grant) -> String {
    let place = match grant.channel {
        Some(id) => format!("en <#{id}>"),
        None => "en todos los canales".into(),
    };
    let term = match grant.expires {
        Some(end) => format!("vence <t:{end}:R>"),
        None => "sin vencimiento".into(),
    };
    let (holder, function) = (mention(grant.holder), label(grant.function));
    format!("{holder} · {function} · {place} · {term}")
}

fn list(store: &AccessStore, page: usize, now: i64) -> String {
    let mut grants = bot_application::access::Grants::clone(&store.current());
    grants.expire(now);
    let entries = grants.entries();
    if entries.is_empty() {
        return "No hay accesos concedidos. Cada función usa los permisos de Discord.".into();
    }
    let pages = entries.len().div_ceil(PER_PAGE);
    let Some(shown) = entries.chunks(PER_PAGE).nth(page - 1) else {
        return format!("Esa página no existe. Hay {pages}.");
    };
    let mut text = format!("**Accesos concedidos: {} de {MAX_GRANTS}**", entries.len());
    for grant in shown {
        text.push_str(&format!("\n- {}", describe(grant)));
    }
    if pages > 1 {
        text.push_str(&format!("\nPágina {page} de {pages}"));
    }
    text
}

fn explain(error: Error) -> String {
    match error {
        Error::Own => "No podés delegarte una función. Ya administrás el servidor.".into(),
        Error::Full => {
            format!("Ya hay {MAX_GRANTS} accesos concedidos. Quitá uno antes de agregar otro.")
        }
        Error::InvalidTerm => format!("Elegí un plazo de 1 a {MAX_DAYS} días."),
        Error::Corrupt => INVALID.into(),
    }
}

pub async fn run(
    command: &CommandInteraction,
    guild: GuildId,
    store: Option<&AccessStore>,
    now: i64,
) -> String {
    let Some(store) = store else {
        return UNAVAILABLE.into();
    };
    match parse(command, guild) {
        Err(reason) => reason.into(),
        Ok(Action::List(page)) => list(store, page, now),
        Ok(Action::Give {
            holder,
            function,
            channel,
            days,
        }) => {
            let channel = channel.map(ChannelId::get);
            let given = store.give(command.user.id, holder, function, channel, days, now);
            match given.await {
                Err(error) => error.into(),
                Ok(Err(error)) => explain(error),
                Ok(Ok(grant)) => {
                    let reads = if function == Function::Support {
                        READS_CASES
                    } else {
                        ""
                    };
                    format!("**Acceso concedido**\n{}{reads}{MENU}", describe(&grant))
                }
            }
        }
        Ok(Action::Take(holder, function)) => match store.take(holder, function).await {
            Err(error) => error.into(),
            Ok(0) => "No había nada concedido con esos datos.".into(),
            Ok(_) => {
                let what = function.map_or("todas las funciones".into(), |function| {
                    format!("**{}**", label(function))
                });
                format!(
                    "Listo. {} ya no tiene {what} por `/acceso`. Lo que le permitan sus permisos de Discord no cambia.",
                    mention(holder)
                )
            }
        },
    }
}

/// Canal del pedido y, si es un hilo, el que lo contiene.
pub fn channels(command: &CommandInteraction) -> Vec<u64> {
    use ChannelType::{NewsThread, PrivateThread, PublicThread};
    let channel = command.channel.as_ref();
    let thread = channel.filter(|c| matches!(c.kind, NewsThread | PrivateThread | PublicThread));
    let mut channels = vec![command.channel_id.get()];
    channels.extend(thread.and_then(|c| c.parent_id).map(ChannelId::get));
    channels
}

/// Funciones concedidas a quien hace el pedido. No reemplaza los permisos para escribir ahí.
pub fn granted(store: Option<&AccessStore>, command: &CommandInteraction, now: i64) -> Granted {
    let (Some(store), Some(member)) = (store, &command.member) else {
        return Granted::NONE;
    };
    use ChannelType::{NewsThread, PrivateThread, PublicThread};
    let thread = command
        .channel
        .as_ref()
        .filter(|c| matches!(c.kind, NewsThread | PrivateThread | PublicThread));
    let channels = self::channels(command);
    let roles: Vec<_> = member.roles.iter().map(|role| role.get()).collect();
    let requester = Requester {
        person: command.user.id.get(),
        roles: &roles,
        channels: &channels,
    };
    let mut granted = store.current().granted(&requester, now);
    let own = member.permissions.unwrap_or(Permissions::empty());
    let write = if thread.is_some() {
        Permissions::SEND_MESSAGES_IN_THREADS
    } else {
        Permissions::SEND_MESSAGES
    };
    // El bot no publica en nombre de quien no podría hacerlo.
    if !own.administrator() {
        for function in [Function::Polls, Function::Raffles, Function::Reminders] {
            let needed = if function == Function::Polls {
                write | Permissions::SEND_POLLS
            } else {
                write
            };
            if !own.contains(needed) {
                granted.set(function, false);
            }
        }
    }
    granted
}
