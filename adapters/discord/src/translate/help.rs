// SPDX-License-Identifier: AGPL-3.0-only
//! Ayuda armada con el catálogo registrado, los permisos de la persona y lo que ofrece la instancia.
use bot_application::{Access, Denial, Operation};
use serenity::all::{
    CommandDataOptionValue, CommandInteraction, CommandOptionType, CreateCommandOption,
};

use super::{COMMANDS, Command, length, room};
use crate::{Mode, birthdays, settings::UNSAVED};

/// Lo que un comando necesita de la instancia, además del permiso de la persona.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Needs {
    PublicGateway,
    Nothing,
    /// Actuar sobre el servidor o consultar sus ajustes.
    Token,
    /// Guardar ajustes. Solo tienen efecto si el bot se entera de quién entra y sale.
    Notices,
    /// Un almacén cifrado para las fechas.
    Vault,
    /// Guardar ajustes y el almacén de fechas.
    Greetings,
    /// Guardar avisos y publicarlos. La prueba privada no lo hace.
    Agenda,
    /// Un almacén cifrado para los casos. La prueba privada no lo abre.
    Support,
    /// Un almacén cifrado para el historial. La prueba privada no lo abre.
    History,
    /// El historial y el almacén de denuncias y apelaciones.
    Reviews,
    /// El historial y el almacén de sanciones con vencimiento.
    Penalties,
    /// El almacén de restricciones de canales. La prueba privada no lo abre.
    Containment,
    /// El almacén de verificación y roles. La prueba privada no lo abre.
    Entry,
    /// El almacén del directorio, las invitaciones y las ausencias. La prueba privada no lo abre.
    Community,
    /// El almacén de los formularios y las preguntas. La prueba privada no lo abre.
    Attention,
}

const TITLE: &str = "**Comandos que podés usar**";
const PAGE: &str = "pagina";
const INVALID_PAGE: &str = "Esa página no es válida. Elegí un número entero desde 1.";

pub const PRIVATE_AGENDA: &str = "Los recordatorios no funcionan en la prueba privada.";

/// Quien va a escribir tiene que saber antes quién lo puede leer.
const READERS: &str = "🔒 Soporte: leen los casos quienes tengan **Gestionar servidor**, quienes la administración autorice y quien controla el equipo del bot. Para abrir uno, tiene que estar activado.";

/// Motivo por el que no hay soporte. No distingue la causa para no exponer la instalación.
pub fn without_support(mode: &Mode) -> &'static str {
    match mode {
        Mode::Public(_) => "El soporte privado no está disponible en esta instalación.",
        Mode::Private(_) => "El soporte no funciona en la prueba privada.",
    }
}

/// Funciones disponibles en esta instancia. Sin token no hay ninguna.
#[derive(Default)]
pub struct Features {
    pub acts: bool,
    /// Los ajustes se pueden guardar.
    pub saves: bool,
    /// Existe el almacén cifrado para las fechas.
    pub birthdays: bool,
    /// Los avisos programados se guardan y se publican.
    pub agenda: bool,
    /// Existe el almacén cifrado para los casos, aunque la recepción esté en pausa.
    pub support: bool,
    /// Existe el almacén cifrado del historial, aunque el registro esté en pausa.
    pub history: bool,
    /// Se pueden recibir y revisar denuncias y apelaciones.
    pub reviews: bool,
    /// Se pueden guardar y vencer sanciones temporales.
    pub penalties: bool,
    /// Se pueden guardar y deshacer restricciones de canales.
    pub containment: bool,
    /// Se pueden guardar la verificación, los paneles y los roles con vencimiento.
    pub entry: bool,
    /// Se pueden guardar el directorio, las invitaciones y las ausencias.
    pub community: bool,
    /// Se pueden guardar los formularios y las preguntas frecuentes.
    pub attention: bool,
    /// La administración activó los saludos de cumpleaños.
    pub greetings: bool,
    /// Motivo por el que no actúa cuando entra o sale gente.
    pub warning: &'static str,
}

impl Features {
    fn offers(&self, needs: Needs) -> bool {
        match needs {
            Needs::Nothing => true,
            Needs::Token | Needs::PublicGateway => self.acts,
            Needs::Notices => self.acts && self.saves,
            Needs::Vault => self.acts && self.birthdays,
            Needs::Agenda => self.acts && self.agenda,
            Needs::Support => self.acts && self.support,
            Needs::History => self.acts && self.history,
            Needs::Reviews => self.acts && self.reviews,
            Needs::Penalties => self.acts && self.penalties,
            Needs::Containment => self.acts && self.containment,
            Needs::Entry => self.acts && self.entry,
            Needs::Community => self.acts && self.community,
            Needs::Attention => self.acts && self.attention,
            Needs::Greetings => self.acts && self.saves && self.birthdays,
        }
    }
}

/// Página pedida. Sin opciones, la primera. No acepta nada más que lo registrado.
fn requested(command: &CommandInteraction) -> Option<usize> {
    match command.data.options.as_slice() {
        [] => Some(1),
        [option] if option.name == PAGE => match option.value {
            CommandDataOptionValue::Integer(page) => {
                usize::try_from(page).ok().filter(|page| *page > 0)
            }
            _ => None,
        },
        _ => None,
    }
}

pub fn options() -> Vec<CreateCommandOption> {
    vec![
        CreateCommandOption::new(
            CommandOptionType::Integer,
            PAGE,
            "Número de página. Si no elegís, la primera.",
        )
        .min_int_value(1),
    ]
}

pub fn text(
    command: &CommandInteraction,
    access: Access,
    mode: &Mode,
    features: &Features,
) -> String {
    let Some(page) = requested(command) else {
        return INVALID_PAGE.into();
    };
    let commands: Vec<_> = COMMANDS
        .iter()
        .filter(|command| {
            access.check(command.operation).is_ok()
                && features.offers(command.needs)
                && (command.needs != Needs::PublicGateway || matches!(mode, Mode::Public(_)))
        })
        .collect();
    let lines = commands.iter().map(|command| {
        let mark = if command.needs == Needs::Notices && !features.warning.is_empty() {
            " ⚠️"
        } else {
            ""
        };
        format!("`/{}`{mark} · {}", command.name, command.description)
    });
    let notes = notes(access, &commands, mode, features);
    let lines: Vec<_> = lines.chain(notes.into_iter().map(Into::into)).collect();
    let pages = paginate(&lines, room(mode));
    match page.checked_sub(1).and_then(|index| pages.get(index)) {
        Some(text) => text.clone(),
        None if pages.len() == 1 => "Esa página no existe. Tu ayuda tiene una sola página.".into(),
        None => format!(
            "Esa página no existe. Tu ayuda tiene {} páginas.",
            pages.len()
        ),
    }
}

/// Reparte los renglones sin cortar ninguno. Solo numera las páginas si hay más de una.
fn paginate(lines: &[String], room: usize) -> Vec<String> {
    let single = format!("{TITLE}\n{}", lines.join("\n"));
    if length(&single) <= room {
        return vec![single];
    }
    // El comando va sin comillas de código porque no es otra entrada de la lista.
    let position = |page: usize, total: usize| {
        let next = if page < total {
            format!(" · Para seguir: /ayuda {PAGE}:{}", page + 1)
        } else {
            String::new()
        };
        format!("\nPágina {page} de {total}{next}")
    };
    // Cada página ocupa un renglón como mínimo. Ninguna posición puede ser más larga que esta.
    let widest = 10_usize.pow(lines.len().max(1).ilog10() + 1);
    let room = room.saturating_sub(length(&position(widest - 1, widest)));
    let mut pages: Vec<String> = Vec::new();
    for line in lines {
        match pages.last_mut() {
            Some(last) if length(last) + 1 + length(line) <= room => {
                last.push('\n');
                last.push_str(line);
            }
            _ => pages.push(format!("{TITLE}\n{line}")),
        }
    }
    let total = pages.len();
    for (index, page) in pages.iter_mut().enumerate() {
        page.push_str(&position(index + 1, total));
    }
    pages
}

/// Avisos que acompañan a la lista, uno por renglón.
fn notes(
    access: Access,
    commands: &[&Command],
    mode: &Mode,
    features: &Features,
) -> Vec<&'static str> {
    // Los motivos de una ausencia solo le sirven a quien podría usar el comando.
    let allowed = |needs| {
        COMMANDS
            .iter()
            .any(|command| command.needs == needs && access.check(command.operation).is_ok())
    };
    let mut notes = Vec::new();
    let mut add = |note| notes.push(note);
    if commands
        .iter()
        .any(|command| matches!(command.operation, Operation::Moderate(_)))
    {
        add("Para moderar necesito permisos y jerarquía.");
    }
    if !features.acts {
        add(
            "Esta instalación funciona sin token. Los demás comandos del servidor no están disponibles acá.",
        );
        return notes;
    }
    let paused =
        |command: &Command| matches!(access.check(command.operation), Err(Denial::Paused(_)));
    if access.check(Operation::ManageModules).is_ok() && COMMANDS.iter().any(paused) {
        add("⏸️ Esta lista omite los módulos en pausa.");
    }
    if !features.saves && (allowed(Needs::Notices) || allowed(Needs::Greetings)) {
        add(UNSAVED);
    }
    if !features.birthdays {
        add(match mode {
            Mode::Public(_) => birthdays::UNAVAILABLE,
            Mode::Private(_) => "Los cumpleaños no funcionan en la prueba privada.",
        });
        // La baja solo necesita guardar los ajustes.
        if features.greetings && features.saves && allowed(Needs::Greetings) {
            add("Con `/cumple-avisos` solo podés desactivar los saludos.");
        }
    } else if !features.greetings {
        add("Para guardar un cumpleaños, la administración tiene que activar antes los saludos.");
    }
    // Sin almacenamiento, el motivo ya figura más arriba.
    if matches!(mode, Mode::Private(_)) && allowed(Needs::Agenda) {
        add(PRIVATE_AGENDA);
    }
    add(if features.support {
        READERS
    } else {
        without_support(mode)
    });
    if !features.warning.is_empty() && features.saves && allowed(Needs::Notices) {
        // Explica la marca ⚠️. Otras respuestas lo agregan al final, con su propio salto de línea.
        add(features.warning.trim_start());
    }
    notes
}
