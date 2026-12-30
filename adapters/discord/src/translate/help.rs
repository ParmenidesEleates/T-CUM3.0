// SPDX-License-Identifier: AGPL-3.0-only
//! Ayuda armada con el catálogo registrado, los permisos de la persona y lo que ofrece la instancia.
use bot_application::{Access, Denial, Operation};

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
}

pub const PRIVATE_AGENDA: &str = "Los recordatorios no funcionan en la prueba privada.";

/// Quien va a escribir tiene que saber antes quién lo puede leer.
const READERS: &str = "🔒 Soporte: leen los casos quienes tengan **Gestionar servidor** y quien controla el equipo del bot. Para abrir uno, tiene que estar activado.";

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
            Needs::Greetings => self.acts && self.saves && self.birthdays,
        }
    }
}

pub fn text(access: Access, mode: &Mode, features: &Features) -> String {
    let commands: Vec<_> = COMMANDS
        .iter()
        .filter(|command| {
            access.check(command.operation).is_ok()
                && features.offers(command.needs)
                && (command.needs != Needs::PublicGateway || matches!(mode, Mode::Public(_)))
        })
        .collect();
    let notes = notes(access, &commands, mode, features);
    let mark = |command: &Command| {
        if command.needs == Needs::Notices && !features.warning.is_empty() {
            " ⚠️"
        } else {
            ""
        }
    };
    let render = |separator: &str, describe: bool| {
        let lines: Vec<_> = commands
            .iter()
            .map(|command| {
                let name = format!("`/{}`{}", command.name, mark(command));
                if describe {
                    format!("{name} · {}", command.description)
                } else {
                    name
                }
            })
            .collect();
        format!(
            "**Comandos que podés usar**\n{}{notes}",
            lines.join(separator)
        )
    };
    let detailed = render("\n", true);
    if length(&detailed) <= room(mode) {
        return detailed;
    }
    // Discord ya muestra cada descripción al escribir el comando.
    render(", ", false)
}

fn notes(access: Access, commands: &[&Command], mode: &Mode, features: &Features) -> String {
    // Los motivos de una ausencia solo le sirven a quien podría usar el comando.
    let allowed = |needs| {
        COMMANDS
            .iter()
            .any(|command| command.needs == needs && access.check(command.operation).is_ok())
    };
    let mut notes = String::new();
    let mut add = |note: &str| {
        notes.push('\n');
        notes.push_str(note);
    };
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
    if features.saves && allowed(Needs::Notices) {
        // El aviso ya empieza en una línea nueva y explica la marca ⚠️.
        notes.push_str(features.warning);
    }
    notes
}
