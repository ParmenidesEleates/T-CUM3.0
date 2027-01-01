// SPDX-License-Identifier: AGPL-3.0-only
//! `/directorio`: lo que necesita quien recién llega. La administración lo carga con opciones
//! del mismo subcomando. Cada persona ve solo los canales que Discord le muestra.
use bot_application::{
    DirectoryAction,
    community::clean,
    directory::{
        DEFAULT_LANGUAGE, Directory, Entry, Full, MAX_LINK, MAX_NAME, MAX_NOTE, MAX_RULES, Resource,
    },
};
use serenity::all::{
    ButtonStyle, ChannelId, CommandInteraction, CommandOptionType, ComponentInteraction,
    CreateActionRow, CreateButton, CreateCommandOption, GuildId, Http, RoleId, UserId,
};

use crate::{
    args::{Args, INVALID},
    channels::limited,
    community_store::CommunityStore,
    configure,
    info::escape,
    notices::web_address,
    report,
    visibility::{HIDDEN, KINDS, UNCHECKED, View, names_a_channel, paged, units},
};

#[cfg(test)]
mod tests;

const BUTTON: &str = "dir:guia";
/// Renglones por sección en el resumen del botón.
const BRIEF: usize = 4;
/// Espacio del resumen. Deja sitio para el pie de fuentes y los demás títulos.
const GUIDE: usize = 700;
/// Discord admite hasta 25 elecciones.
const LANGUAGES: [(&str, &str); 25] = [
    ("Español", "es"),
    ("English", "en"),
    ("Português", "pt"),
    ("Français", "fr"),
    ("Italiano", "it"),
    ("Deutsch", "de"),
    ("Nederlands", "nl"),
    ("Polski", "pl"),
    ("Русский", "ru"),
    ("Українська", "uk"),
    ("Türkçe", "tr"),
    ("Română", "ro"),
    ("日本語", "ja"),
    ("한국어", "ko"),
    ("简体中文", "zh-CN"),
    ("繁體中文", "zh-TW"),
    ("Svenska", "sv"),
    ("Norsk", "no"),
    ("Dansk", "da"),
    ("Suomi", "fi"),
    ("Magyar", "hu"),
    ("Čeština", "cs"),
    ("Ελληνικά", "el"),
    ("Български", "bg"),
    ("Hrvatski", "hr"),
];

const NOT_ALLOWED: &str = "No cambié nada. Ya no tenés el permiso **Gestionar servidor**.";
const UNCONFIRMED: &str =
    "Discord no informó todos los datos para comprobar los permisos. No cambié nada.";
const NAMES_A_CHANNEL: &str = "No cambié nada. El texto nombra o enlaza un canal, y lo leería también quien no lo ve. Cargá los canales con `/directorio canales`, que los muestra según los permisos de cada persona.";
const FULL: &str = "No queda lugar. Quitá algo antes de agregar otro.";
const ABSENT: &str = "Eso no estaba cargado. No cambié nada.";
const NO_LANGUAGE: &str = "Todavía no hay una orientación cargada.";

pub fn options() -> Vec<CreateCommandOption> {
    use CommandOptionType::{Boolean, Channel, Integer, Role, String, SubCommand};
    let sub = |name: &str, text: &str| CreateCommandOption::new(SubCommand, name, text);
    let text = |name: &str, about: &str, max: usize| {
        CreateCommandOption::new(String, name, about).max_length(u16::try_from(max).unwrap_or(1))
    };
    let note = || text("descripcion", "Para qué sirve, en una línea.", MAX_NOTE);
    let channel = || {
        CreateCommandOption::new(
            Channel,
            "canal",
            "Administración: canal para cargar o quitar.",
        )
        .channel_types(KINDS.to_vec())
    };
    let remove = || {
        CreateCommandOption::new(
            Boolean,
            "quitar",
            "Administración: elegí verdadero para quitarlo.",
        )
    };
    let page =
        || CreateCommandOption::new(Integer, "pagina", "Página de la lista.").min_int_value(1);
    let language = LANGUAGES.iter().fold(
        CreateCommandOption::new(String, "idioma", "Administración: idioma del texto."),
        |option, (name, key)| option.add_string_choice(*name, *key),
    );
    vec![
        sub("reglas", "Consultá las reglas de la comunidad.")
            .add_sub_option(text(
                "texto",
                "Administración: reglas. Usá \\n para saltar de línea.",
                MAX_RULES,
            ))
            .add_sub_option(channel())
            .add_sub_option(remove()),
        sub(
            "canales",
            "Consultá para qué sirve cada canal que podés ver.",
        )
        .add_sub_option(channel())
        .add_sub_option(note())
        .add_sub_option(remove())
        .add_sub_option(page()),
        sub("equipo", "Consultá qué roles atienden la comunidad.")
            .add_sub_option(CreateCommandOption::new(
                Role,
                "rol",
                "Administración: rol para cargar o quitar.",
            ))
            .add_sub_option(note())
            .add_sub_option(remove())
            .add_sub_option(page()),
        sub("recursos", "Consultá enlaces útiles.")
            .add_sub_option(text(
                "nombre",
                "Administración: nombre del recurso.",
                MAX_NAME,
            ))
            .add_sub_option(text(
                "enlace",
                "Administración: dirección que empieza con https.",
                MAX_LINK,
            ))
            .add_sub_option(remove())
            .add_sub_option(page()),
        sub("idioma", "Leé la orientación en el idioma de tu Discord.")
            .add_sub_option(language)
            .add_sub_option(text(
                "texto",
                "Administración: orientación en ese idioma. Usá \\n para saltar de línea.",
                MAX_RULES,
            ))
            .add_sub_option(remove()),
    ]
}

/// Sin opciones, o solo con la página, es una consulta. Lo demás exige el permiso.
pub fn action(command: &CommandInteraction) -> DirectoryAction {
    if command.data.options.is_empty() {
        return DirectoryAction::Read;
    }
    match Args::of(command) {
        Some((_, mut args)) => {
            args.number("pagina");
            if args.is_empty() {
                DirectoryAction::Read
            } else {
                DirectoryAction::Manage
            }
        }
        None => DirectoryAction::Manage,
    }
}

/// Un cambio ya leído, que falta autorizar con datos actuales.
enum Change {
    Rules(Option<String>, Option<ChannelId>),
    NoRules,
    Channel(ChannelId, String),
    NoChannel(ChannelId),
    Role(RoleId, String),
    NoRole(RoleId),
    Resource(Resource),
    NoResource(String),
    Language(&'static str, String),
    NoLanguage(&'static str),
}

enum Wish<'a> {
    Show(&'a str, usize),
    Change(Change),
}

/// Texto de varias líneas que no nombra canales.
fn long(value: &str) -> Result<String, &'static str> {
    let text = configure::text(value).filter(|text| units(text) <= MAX_RULES);
    let text = text.ok_or("No cambié nada. El texto está vacío o es demasiado largo.")?;
    if names_a_channel(&text) {
        return Err(NAMES_A_CHANNEL);
    }
    Ok(text)
}

/// Texto de una línea. Vacío si no se indicó.
fn short(value: Option<&str>, max: usize) -> Result<String, &'static str> {
    let text = value.and_then(clean).unwrap_or_default();
    if units(&text) > max {
        return Err("No cambié nada. El texto es demasiado largo.");
    }
    if names_a_channel(&text) {
        return Err(NAMES_A_CHANNEL);
    }
    Ok(text)
}

/// El error es para la persona.
fn parse(command: &CommandInteraction) -> Result<Wish<'_>, &'static str> {
    let (action, mut args) = Args::of(command).ok_or(INVALID)?;
    if args.is_empty() {
        return match action {
            "reglas" | "canales" | "equipo" | "recursos" | "idioma" => Ok(Wish::Show(action, 1)),
            _ => Err(INVALID),
        };
    }
    if matches!(action, "canales" | "equipo" | "recursos")
        && let Some(page) = args.number("pagina")
    {
        // La página solo acompaña a una consulta.
        args.finish().ok_or(INVALID)?;
        let page = usize::try_from(page).ok().filter(|page| *page > 0);
        return Ok(Wish::Show(action, page.ok_or(INVALID)?));
    }
    let remove = args.flag("quitar").unwrap_or(false);
    let change = match action {
        "reglas" => {
            let (text, channel) = (args.text("texto"), args.channel("canal"));
            match (remove, text, channel) {
                (true, None, None) => Change::NoRules,
                (false, None, None) | (true, ..) => return Err(INVALID),
                (false, text, channel) => Change::Rules(text.map(long).transpose()?, channel),
            }
        }
        "canales" => {
            let channel = args.channel("canal").ok_or(INVALID)?;
            let note = args.text("descripcion");
            match remove {
                true if note.is_some() => return Err(INVALID),
                true => Change::NoChannel(channel),
                false => Change::Channel(channel, short(note, MAX_NOTE)?),
            }
        }
        "equipo" => {
            let role = args.role("rol").ok_or(INVALID)?;
            let note = args.text("descripcion");
            match remove {
                true if note.is_some() => return Err(INVALID),
                true => Change::NoRole(role),
                false => Change::Role(role, short(note, MAX_NOTE)?),
            }
        }
        "recursos" => {
            let name = short(args.text("nombre"), MAX_NAME)?;
            let link = args.text("enlace");
            if name.is_empty() {
                return Err("No cambié nada. Falta el nombre del recurso.");
            }
            match (remove, link) {
                (true, None) => Change::NoResource(name),
                (false, Some(link)) => {
                    let link = web_address(link)?;
                    if names_a_channel(&link) {
                        return Err(NAMES_A_CHANNEL);
                    }
                    Change::Resource(Resource { name, link })
                }
                (false, None) => return Err("No cambié nada. Falta el enlace del recurso."),
                (true, Some(_)) => return Err(INVALID),
            }
        }
        "idioma" => {
            let wanted = args.text("idioma").ok_or(INVALID)?;
            let known = LANGUAGES.iter().find(|(_, key)| *key == wanted);
            let (_, language) = known.ok_or(INVALID)?;
            match (remove, args.text("texto")) {
                (true, None) => Change::NoLanguage(language),
                (false, Some(text)) => Change::Language(language, long(text)?),
                _ => return Err(INVALID),
            }
        }
        _ => return Err(INVALID),
    };
    args.finish().ok_or(INVALID)?;
    Ok(Wish::Change(change))
}

fn noted(name: String, note: &str) -> String {
    if note.is_empty() {
        name
    } else {
        format!("{name} · {}", escape(note))
    }
}

fn channel_lines(directory: &Directory, view: &View) -> Vec<String> {
    let seen = directory.channels.iter().filter(|e| view.sees(e.id));
    seen.map(|e| noted(format!("<#{}>", e.id), &e.note))
        .collect()
}

fn team_lines(directory: &Directory, exists: impl Fn(RoleId) -> bool) -> Vec<String> {
    let roles = directory.team.iter().filter(|e| exists(RoleId::new(e.id)));
    roles
        .map(|e| noted(format!("<@&{}>", e.id), &e.note))
        .collect()
}

fn resource_lines(directory: &Directory) -> Vec<String> {
    let line = |item: &Resource| format!("**{}**: <{}>", escape(&item.name), item.link);
    directory.resources.iter().map(line).collect()
}

fn rules(directory: &Directory, view: Option<&View>) -> String {
    let mut text = "**Reglas de la comunidad**".to_owned();
    if !directory.rules.is_empty() {
        text.push_str(&format!("\n{}", directory.rules));
    }
    let channel = directory
        .rules_channel
        .filter(|id| view.is_some_and(|view| view.sees(*id)));
    match (channel, view) {
        (Some(id), _) => text.push_str(&format!("\nCanal: <#{id}>")),
        // Con las reglas a la vista no hace falta nombrar lo que no se pudo comprobar.
        (None, None) if directory.rules.is_empty() => text.push_str(&format!("\n{UNCHECKED}")),
        (None, Some(_)) if directory.rules.is_empty() => {
            text.push_str("\nNo hay reglas cargadas para mostrarte.");
        }
        (None, _) => {}
    }
    text
}

/// Qué falta cargar se le dice igual a cualquiera, también si hay canales que no ve.
fn section(title: &str, lines: &[String], empty: &str, page: usize, command: &str) -> String {
    if lines.is_empty() {
        return format!("{title}\n{empty}");
    }
    paged(title, lines, page, command)
}

pub struct Desk<'a> {
    pub http: &'a Http,
    pub guild: GuildId,
    pub store: &'a CommunityStore,
}

impl Desk<'_> {
    async fn show(&self, command: &CommandInteraction, action: &str, page: usize) -> String {
        let directory = self.store.read(|book| book.directory.clone()).await;
        match action {
            "reglas" => {
                // Se consulta siempre, para que la demora no revele si hay un canal.
                let view = View::new(self.http, self.guild, command).await;
                rules(&directory, view.as_ref())
            }
            "canales" => {
                let title = "**Canales que podés ver**";
                match View::new(self.http, self.guild, command).await {
                    Some(view) => {
                        let lines = channel_lines(&directory, &view);
                        let empty = "No hay canales cargados para mostrarte.";
                        section(title, &lines, empty, page, "/directorio canales")
                    }
                    None => format!("{title}\n{UNCHECKED}"),
                }
            }
            "equipo" => {
                let guild = limited(self.http.get_guild(self.guild)).await;
                let guild = match guild {
                    Ok(guild) => guild,
                    Err(error) => {
                        report("consultar el servidor", error);
                        return "No pude consultar los roles. Probá de nuevo en un rato.".into();
                    }
                };
                let lines = team_lines(&directory, |id| guild.roles.contains_key(&id));
                let empty = "Todavía no hay roles cargados.";
                section(
                    "**Equipo de la comunidad**",
                    &lines,
                    empty,
                    page,
                    "/directorio equipo",
                )
            }
            "recursos" => section(
                "**Recursos**",
                &resource_lines(&directory),
                "Todavía no hay recursos cargados.",
                page,
                "/directorio recursos",
            ),
            _ => {
                let text = directory.orientation(&command.locale);
                format!("**Orientación**\n{}", text.unwrap_or(NO_LANGUAGE))
            }
        }
    }

    async fn change(&self, command: &CommandInteraction, change: Change) -> String {
        // El canal elegido viene del pedido. Los permisos se comprueban con datos actuales.
        let Some(view) = View::new(self.http, self.guild, command).await else {
            return UNCONFIRMED.into();
        };
        if !view.manages() {
            return NOT_ALLOWED.into();
        }
        let chosen = match &change {
            Change::Rules(_, channel) => *channel,
            Change::Channel(channel, _) | Change::NoChannel(channel) => Some(*channel),
            _ => None,
        };
        if chosen.is_some_and(|id| !view.sees(id.get())) {
            return HIDDEN.into();
        }
        let roles = &view.scene.guild.roles;
        if let Change::Role(role, _) = &change
            && (role.get() == self.guild.get() || !roles.contains_key(role))
        {
            return "No cambié nada. Elegí un rol que exista y que no sea @everyone.".into();
        }
        let saved = self.store.change(|book| {
            let directory = &mut book.directory;
            // Lo que ya no existe en Discord dejaría lugares ocupados que nadie puede elegir.
            directory.channels.retain(|e| !view.is_gone(e.id));
            directory.rules_channel = directory.rules_channel.filter(|id| !view.is_gone(*id));
            directory
                .team
                .retain(|e| roles.contains_key(&RoleId::new(e.id)));
            edit(directory, change)
        });
        match saved.await {
            Ok(Ok(text)) => text.into(),
            Ok(Err(reason)) => reason.into(),
            Err(error) => error.into(),
        }
    }

    pub async fn run(&self, command: &CommandInteraction) -> String {
        match parse(command) {
            Ok(Wish::Show(action, page)) => self.show(command, action, page).await,
            Ok(Wish::Change(change)) => self.change(command, change).await,
            Err(reason) => reason.into(),
        }
    }

    /// Lo que abre el botón de la bienvenida.
    pub async fn guide(&self, button: &ComponentInteraction) -> String {
        let own = UserId::new(button.application_id.get());
        let view = View::of(self.http, self.guild, own, button.user.id).await;
        let directory = self.store.read(|book| book.directory.clone()).await;
        let mut parts = Vec::new();
        if let Some(text) = directory.orientation(&button.locale) {
            parts.push(text.to_owned());
        }
        if !directory.rules.is_empty() {
            parts.push("**Reglas**: leelas con `/directorio reglas`.".into());
        }
        // Lo que no entra completo se reemplaza por el comando. Un enlace nunca se corta.
        let mut add = |title: &str, lines: Vec<String>, command: &str| {
            if lines.is_empty() {
                return;
            }
            let used: usize = parts.iter().map(|part| units(part) + 1).sum();
            let more = lines.len() > BRIEF;
            let shown: Vec<_> = lines.into_iter().take(BRIEF).collect();
            let text = format!("{title}\n{}", shown.join("\n"));
            parts.push(if used + units(&text) > GUIDE {
                format!("{title}: consultá `{command}`.")
            } else if more {
                format!("{text}\nMás en `{command}`.")
            } else {
                text
            });
        };
        if let Some(view) = &view {
            add(
                "**Canales**",
                channel_lines(&directory, view),
                "/directorio canales",
            );
            let roles = &view.scene.guild.roles;
            let team = team_lines(&directory, |id| roles.contains_key(&id));
            add("**Equipo**", team, "/directorio equipo");
        }
        add(
            "**Recursos**",
            resource_lines(&directory),
            "/directorio recursos",
        );
        if view.is_none() {
            parts.push(UNCHECKED.into());
        }
        if parts.is_empty() {
            return "Todavía no hay información cargada. Preguntale a la administración.".into();
        }
        parts.join("\n")
    }
}

/// Aplica un cambio autorizado. El error deja todo como estaba.
fn edit(directory: &mut Directory, change: Change) -> Result<&'static str, &'static str> {
    const DONE: &str = "Listo. Ya se ve en `/directorio`.";
    const REMOVED: &str = "Listo. Lo quité del directorio.";
    let full = |result: Result<(), Full>| result.map(|()| DONE).map_err(|Full| FULL);
    let removed = |changed: bool| changed.then_some(REMOVED).ok_or(ABSENT);
    match change {
        Change::Rules(text, channel) => {
            directory.rules = text.unwrap_or_else(|| std::mem::take(&mut directory.rules));
            if let Some(channel) = channel {
                directory.rules_channel = Some(channel.get());
            }
            Ok(DONE)
        }
        Change::NoRules => {
            let channel = directory.rules_channel.take().is_some();
            let text = !std::mem::take(&mut directory.rules).is_empty();
            removed(channel || text)
        }
        Change::Channel(id, note) => full(directory.put_channel(Entry { id: id.get(), note })),
        Change::NoChannel(id) => {
            let before = directory.channels.len();
            directory.channels.retain(|e| e.id != id.get());
            removed(directory.channels.len() != before)
        }
        Change::Role(id, note) => full(directory.put_role(Entry { id: id.get(), note })),
        Change::NoRole(id) => {
            let before = directory.team.len();
            directory.team.retain(|e| e.id != id.get());
            removed(directory.team.len() != before)
        }
        Change::Resource(resource) => full(directory.put_resource(resource)),
        Change::NoResource(name) => {
            let (before, name) = (directory.resources.len(), name.to_lowercase());
            directory
                .resources
                .retain(|r| r.name.to_lowercase() != name);
            removed(directory.resources.len() != before)
        }
        Change::Language(language, text) => {
            full(directory.put_language(language, text)).map(|done| {
                if directory.orientation(DEFAULT_LANGUAGE).is_some() {
                    done
                } else {
                    "Listo. Cargá también el texto en español, que es el que ven quienes usan otro idioma."
                }
            })
        }
        Change::NoLanguage(language) => {
            let before = directory.languages.len();
            directory.languages.retain(|(key, _)| key != language);
            removed(directory.languages.len() != before)
        }
    }
}

/// Botón que acompaña a la bienvenida.
pub fn button() -> CreateActionRow {
    CreateActionRow::Buttons(vec![
        CreateButton::new(BUTTON)
            .label("Ver la guía")
            .style(ButtonStyle::Secondary),
    ])
}

pub fn pressed(button: &ComponentInteraction) -> bool {
    button.data.custom_id == BUTTON
}
