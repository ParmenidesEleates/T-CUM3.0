// SPDX-License-Identifier: AGPL-3.0-only
//! Contrato común. Cada adaptador verifica el origen y traduce sus permisos
//! efectivos a capacidades antes de llamar a la aplicación.

use access::{Function, Granted};
use bot_core::Diagnostics;
pub use bot_core::{
    Snapshot, absences, access, activity, admission, antispam, appeals, automod, calculator,
    calendar, catalog, colors, community, containment, diagnostics, directory, drawing, event_time,
    faq, fold, forms, history, integrity, invites, loans, modules, raid, review, sanctions,
    schedule, support, units, warnings, zones,
};
use community::CommunityAction;
use drawing::DrawAction;
use event_time::TimeAction;
use modules::{Module, Modules};
use schedule::ScheduleAction;
use support::Scope;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Operation {
    /// Cada adaptador arma la lista con sus propias acciones.
    GetHelp,
    CheckHealth,
    ReadDiagnostics,
    GetSource,
    /// Conversión privada sin crear eventos, recordatorios ni suscripciones.
    EventTime(TimeAction),
    /// Solo autoriza. El adaptador conoce a las personas y ejecuta la acción.
    Moderate(Moderation),
    Configure(Setting),
    /// Una persona elige un rol que la administración ya ofreció.
    ChooseRole,
    /// Una persona guarda, consulta o borra su propio cumpleaños.
    OwnBirthday,
    /// Consultar, activar o pausar funciones. Nunca depende de un módulo.
    ManageModules,
    /// Recuentos agregados de actividad, sin personas.
    ReadProtection,
    /// Configura la vigilancia de mensajes en un canal.
    AntiSpam,
    /// Solo el equipo de moderación puede gestionar advertencias ajenas.
    ReviewWarnings,
    /// Leer las propias sigue disponible durante las pausas de moderación.
    MyWarnings,
    Community(CommunityAction),
    Schedule(ScheduleAction),
    Draw(DrawAction),
    /// Casos privados. El alcance separa a quien consulta de quien atiende.
    Support(Scope),
    /// Explica por qué falla una función. Solo lee y nunca depende de un módulo.
    Diagnose,
    /// Cada persona consulta qué puede usar con sus propios permisos.
    OwnAccess,
    /// Conceder o quitar funciones a otras personas. Solo la administración.
    ManageAccess,
    /// Datos del servidor que cualquier miembro ya puede ver.
    Info,
    /// Cada persona consulta, descarga o borra lo que el bot guarda sobre ella.
    OwnData,
    /// Preparar varios ajustes juntos y aplicarlos después de revisarlos.
    Draft,
    /// Decidir qué acciones de moderación se guardan y por cuánto tiempo.
    ManageRecord,
    /// Consultar y corregir los casos guardados. Sigue disponible durante una pausa.
    ReviewCases,
    /// Denuncias privadas. El adaptador separa a quien denuncia de quien revisa.
    Reports,
    /// Apelaciones de una sanción, con la misma separación.
    Appeals,
    /// Sanciones con vencimiento o programadas.
    Penalties(PenaltyAction),
    /// Restringir un canal o devolverlo a su estado anterior.
    Channels(Containment),
    /// Vigilar oleadas de ingresos y contenerlas.
    AntiRaid(Containment),
    /// Inventario del servidor y sus cambios. Nombra canales que no todas las personas ven.
    Integrity,
    /// Aceptar las reglas de la comunidad y decidir quién entra.
    Verification(VerificationAction),
    /// Paneles, reglas entre roles y roles con vencimiento.
    Roles(RoleAction),
    /// Borrar un conjunto de mensajes que la persona revisó antes.
    Purge,
    /// Reglas nativas de moderación automática.
    AutoMod(Containment),
    /// Guía de la comunidad. Cualquiera la consulta y solo la administración la carga.
    Directory(DirectoryAction),
    /// Invitaciones que creó el bot y recuento de orígenes. Nunca depende de un módulo.
    Invites,
    /// Cada persona marca su ausencia o consulta la de otra.
    Absence,
    /// Cuentas, conversiones y otras utilidades privadas.
    Utility,
    /// Postulaciones y solicitudes. El adaptador comprueba el rol que lee las respuestas.
    Forms(FormAction),
    /// Preguntas frecuentes, que cualquiera busca y solo el equipo publica.
    Faq(FaqAction),
}

impl Operation {
    /// Función opcional a la que pertenece. `None` si siempre está disponible.
    pub const fn module(self) -> Option<Module> {
        match self {
            Self::Moderate(_)
            | Self::AntiSpam
            | Self::ReviewWarnings
            | Self::Penalties(PenaltyAction::Create)
            | Self::Channels(Containment::Start)
            | Self::AntiRaid(Containment::Start)
            | Self::Purge
            | Self::AutoMod(Containment::Start) => Some(Module::Moderation),
            Self::Configure(Setting::Notices) => Some(Module::Notices),
            Self::Configure(Setting::Roles)
            | Self::ChooseRole
            | Self::Roles(RoleAction::Start)
            | Self::Verification(
                VerificationAction::Accept
                | VerificationAction::Approve
                | VerificationAction::Configure,
            ) => Some(Module::Roles),
            Self::Community(action) => Some(action.module()),
            Self::Utility => Some(Module::Utilities),
            Self::Draw(_) => Some(Module::Draws),
            Self::Schedule(ScheduleAction::Create) => Some(Module::Reminders),
            Self::GetHelp
            | Self::CheckHealth
            | Self::EventTime(_)
            | Self::ReadDiagnostics
            | Self::GetSource
            | Self::Configure(Setting::Messages)
            | Self::OwnBirthday
            | Self::ManageModules
            | Self::ReadProtection
            | Self::MyWarnings
            | Self::Diagnose
            | Self::OwnAccess
            | Self::ManageAccess
            | Self::Info
            | Self::OwnData
            | Self::Draft
            | Self::ManageRecord
            | Self::ReviewCases
            // Pausar la moderación no debe impedir denunciar ni apelar.
            | Self::Reports
            | Self::Appeals
            | Self::Penalties(PenaltyAction::Manage)
            // Pausar la moderación nunca debe dejar un canal cerrado.
            | Self::Channels(Containment::Manage)
            | Self::AntiRaid(Containment::Manage)
            | Self::Integrity
            // Pausar los roles no debe impedir consultar, rechazar, apagar ni terminar un plazo.
            | Self::Roles(RoleAction::Manage)
            | Self::Verification(
                VerificationAction::Own | VerificationAction::Staff | VerificationAction::Manage,
            )
            // Las reglas nativas siguen activas durante una pausa. Hay que poder apagarlas.
            | Self::AutoMod(Containment::Manage)
            // Durante una pausa hay que poder revisar y cancelar lo pendiente.
            | Self::Schedule(ScheduleAction::Agenda)
            // La recepción se pausa desde /soporte, sin impedir leer ni borrar.
            | Self::Support(_)
            | Self::Directory(_)
            | Self::Invites
            | Self::Absence
            // Cada formulario se cierra por separado, sin impedir retirar lo propio.
            | Self::Forms(_)
            | Self::Faq(_) => None,
        }
    }

    /// Función que la administración puede conceder a quien no gestiona el servidor.
    pub const fn grantable(self) -> Option<Function> {
        match self {
            Self::Community(CommunityAction::Poll) => Some(Function::Polls),
            Self::Draw(DrawAction::Raffle) => Some(Function::Raffles),
            Self::Schedule(_) => Some(Function::Reminders),
            Self::Support(Scope::Staff) => Some(Function::Support),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Setting {
    /// Consulta general y saludos de cumpleaños.
    Messages,
    /// Avisos de ingreso y salida.
    Notices,
    Roles,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Moderation {
    Timeout,
    Kick,
    Ban,
    ManageMessages,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PenaltyAction {
    /// Aplicar o programar una sanción.
    Create,
    /// Consultar, revisar o cancelar las pendientes. Sigue disponible durante una pausa.
    Manage,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Containment {
    /// Aplicar una restricción nueva.
    Start,
    /// Consultar, configurar los avisos o deshacer. Sigue disponible durante una pausa.
    Manage,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VerificationAction {
    /// Cada persona consulta su propia situación.
    Own,
    /// Aceptar las reglas.
    Accept,
    /// El equipo consulta o rechaza los pedidos.
    Staff,
    /// El equipo entrega el acceso.
    Approve,
    /// Escribir las reglas, elegir el rol o publicar el panel.
    Configure,
    /// Consultar los ajustes o apagarla.
    Manage,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RoleAction {
    /// Publicar paneles, cambiar reglas o entregar roles.
    Start,
    /// Consultar, borrar un panel o terminar un plazo. Sigue disponible durante una pausa.
    Manage,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DirectoryAction {
    Read,
    /// Cargar, cambiar o quitar contenido.
    Manage,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FormAction {
    /// Responder, retirar lo propio o leer las respuestas que recibe un rol.
    Use,
    /// Crear, editar, publicar, cerrar o borrar.
    Manage,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FaqAction {
    /// Buscar o sugerir.
    Use,
    /// Publicar, editar, retirar o revisar sugerencias.
    Manage,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Capabilities {
    pub inspect_runtime: bool,
    pub timeout_members: bool,
    pub kick_members: bool,
    pub ban_members: bool,
    pub manage_messages: bool,
    pub manage_channels: bool,
    pub configure_messages: bool,
    pub configure_roles: bool,
    /// Módulos, protección, encuestas, recordatorios, sorteos y soporte.
    pub manage_community: bool,
    /// Administración completa del servidor.
    pub administer: bool,
}

impl Capabilities {
    fn allows(self, operation: Operation) -> bool {
        match operation {
            Operation::GetHelp
            | Operation::CheckHealth
            | Operation::EventTime(_)
            | Operation::GetSource
            | Operation::ChooseRole
            | Operation::OwnBirthday
            | Operation::MyWarnings
            | Operation::OwnAccess
            | Operation::Info
            | Operation::OwnData
            | Operation::Reports
            | Operation::Appeals
            | Operation::Community(
                CommunityAction::Dice | CommunityAction::Coin | CommunityAction::Pick,
            )
            | Operation::Draw(DrawAction::Teams)
            | Operation::Support(Scope::Personal)
            | Operation::Directory(DirectoryAction::Read)
            | Operation::Absence
            | Operation::Utility
            | Operation::Forms(FormAction::Use)
            | Operation::Faq(FaqAction::Use)
            | Operation::Verification(VerificationAction::Own | VerificationAction::Accept) => true,
            Operation::Verification(VerificationAction::Staff | VerificationAction::Approve) => {
                self.timeout_members
            }
            Operation::Verification(VerificationAction::Configure | VerificationAction::Manage) => {
                self.manage_community && self.configure_roles
            }
            Operation::Roles(_) => self.configure_roles,
            Operation::ManageModules
            | Operation::ReadProtection
            | Operation::Diagnose
            | Operation::Draft
            | Operation::ManageRecord
            | Operation::Community(CommunityAction::Poll)
            | Operation::Schedule(_)
            | Operation::Draw(DrawAction::Raffle)
            | Operation::Support(Scope::Staff)
            | Operation::Directory(DirectoryAction::Manage)
            | Operation::Forms(FormAction::Manage)
            | Operation::Faq(FaqAction::Manage)
            | Operation::Invites => self.manage_community,
            Operation::ManageAccess | Operation::Integrity => self.administer,
            Operation::Channels(_) => self.manage_channels,
            Operation::AntiRaid(Containment::Manage) | Operation::AutoMod(_) => {
                self.manage_community
            }
            Operation::AntiRaid(Containment::Start) => {
                self.manage_community && self.manage_channels
            }
            Operation::Configure(Setting::Messages | Setting::Notices) => self.configure_messages,
            Operation::Configure(Setting::Roles) => self.configure_roles,
            Operation::ReadDiagnostics => self.inspect_runtime,
            Operation::AntiSpam => self.manage_community && self.manage_messages,
            Operation::ReviewWarnings | Operation::ReviewCases => self.timeout_members,
            Operation::Moderate(Moderation::Timeout) => self.timeout_members,
            Operation::Moderate(Moderation::Kick) => self.kick_members,
            Operation::Moderate(Moderation::Ban) | Operation::Penalties(_) => self.ban_members,
            Operation::Moderate(Moderation::ManageMessages) | Operation::Purge => {
                self.manage_messages
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Denial {
    Forbidden,
    /// La persona tiene permiso, pero la comunidad pausó la función.
    Paused(Module),
}

/// Lo que se sabe de una solicitud: los permisos de la persona, lo que le concedieron y los
/// módulos de su comunidad.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Access {
    pub capabilities: Capabilities,
    pub granted: Granted,
    pub modules: Modules,
}

impl Access {
    /// Única política, tanto para ejecutar una operación como para mostrarla.
    /// Quien no tiene permiso no se entera de qué está en pausa.
    pub fn check(self, operation: Operation) -> Result<(), Denial> {
        let granted = operation
            .grantable()
            .is_some_and(|function| self.granted.contains(function));
        if !granted && !self.capabilities.allows(operation) {
            return Err(Denial::Forbidden);
        }
        match operation.module() {
            Some(module) if !self.modules.enabled(module) => Err(Denial::Paused(module)),
            _ => Ok(()),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SessionEvent {
    Started,
    Resumed,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Reply {
    /// Acceso con el que el adaptador filtra sus acciones mediante `check`.
    Help(Access),
    Alive,
    Diagnostics(Snapshot),
    Source,
    /// El adaptador puede resolver la consulta con el calendario y su reloj local.
    EventTime(TimeAction),
    Authorized,
    Denied(Denial),
}

#[derive(Default)]
pub struct Application {
    stats: Diagnostics,
}

impl Application {
    pub fn observe(&self, event: SessionEvent) {
        match event {
            SessionEvent::Started => self.stats.record_session(),
            SessionEvent::Resumed => self.stats.record_recovery(),
        }
    }

    /// Decide y contabiliza un pedido de rol. El adaptador se ocupa de asignarlo o retirarlo.
    pub fn authorize_role(&self, access: Access) -> Result<(), Denial> {
        self.authorize(Operation::ChooseRole, access)
    }

    fn authorize(&self, operation: Operation, access: Access) -> Result<(), Denial> {
        // La política se evalúa en cada solicitud, incluso si el cliente ocultó la acción.
        let decision = access.check(operation);
        if decision.is_ok() {
            self.stats.record_accepted();
        } else {
            self.stats.record_denied();
        }
        decision
    }

    pub fn execute(&self, operation: Operation, access: Access) -> Reply {
        if let Err(denial) = self.authorize(operation, access) {
            return Reply::Denied(denial);
        }
        match operation {
            Operation::GetHelp => Reply::Help(access),
            Operation::CheckHealth => Reply::Alive,
            Operation::ReadDiagnostics => Reply::Diagnostics(self.stats.snapshot()),
            Operation::GetSource => Reply::Source,
            Operation::EventTime(action) => Reply::EventTime(action),
            Operation::Moderate(_)
            | Operation::Configure(_)
            | Operation::ChooseRole
            | Operation::OwnBirthday
            | Operation::ManageModules
            | Operation::ReadProtection
            | Operation::Community(_)
            | Operation::Schedule(_)
            | Operation::Draw(_)
            | Operation::Support(_)
            | Operation::AntiSpam
            | Operation::ReviewWarnings
            | Operation::MyWarnings
            | Operation::Diagnose
            | Operation::OwnAccess
            | Operation::ManageAccess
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
            | Operation::Faq(_) => Reply::Authorized,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Operation::*;

    const FORBIDDEN: Reply = Reply::Denied(Denial::Forbidden);

    /// Todos los módulos activos.
    fn with(capabilities: Capabilities) -> Access {
        Access {
            capabilities,
            granted: Granted::NONE,
            modules: Modules::ALL_ENABLED,
        }
    }

    const EVERYTHING: Capabilities = Capabilities {
        inspect_runtime: true,
        timeout_members: true,
        kick_members: true,
        ban_members: true,
        manage_messages: true,
        manage_channels: true,
        configure_messages: true,
        configure_roles: true,
        manage_community: true,
        administer: true,
    };

    const OPERATIONS: [Operation; 67] = [
        Operation::Forms(FormAction::Use),
        Operation::Forms(FormAction::Manage),
        Operation::Faq(FaqAction::Use),
        Operation::Faq(FaqAction::Manage),
        Directory(DirectoryAction::Read),
        Directory(DirectoryAction::Manage),
        Invites,
        Absence,
        Utility,
        Verification(VerificationAction::Own),
        Verification(VerificationAction::Accept),
        Verification(VerificationAction::Staff),
        Verification(VerificationAction::Approve),
        Verification(VerificationAction::Configure),
        Verification(VerificationAction::Manage),
        Roles(RoleAction::Start),
        Roles(RoleAction::Manage),
        Purge,
        AutoMod(Containment::Start),
        AutoMod(Containment::Manage),
        Channels(Containment::Start),
        Channels(Containment::Manage),
        AntiRaid(Containment::Start),
        AntiRaid(Containment::Manage),
        Integrity,
        ManageRecord,
        ReviewCases,
        Reports,
        Appeals,
        Penalties(PenaltyAction::Create),
        Penalties(PenaltyAction::Manage),
        ManageAccess,
        Info,
        OwnData,
        Draft,
        Diagnose,
        OwnAccess,
        EventTime(TimeAction::Date),
        EventTime(TimeAction::Countdown),
        AntiSpam,
        ReviewWarnings,
        MyWarnings,
        GetHelp,
        CheckHealth,
        ReadDiagnostics,
        GetSource,
        Moderate(Moderation::Timeout),
        Moderate(Moderation::Kick),
        Moderate(Moderation::Ban),
        Moderate(Moderation::ManageMessages),
        Configure(Setting::Messages),
        Configure(Setting::Notices),
        Configure(Setting::Roles),
        ChooseRole,
        OwnBirthday,
        ManageModules,
        ReadProtection,
        Community(CommunityAction::Poll),
        Community(CommunityAction::Dice),
        Community(CommunityAction::Coin),
        Community(CommunityAction::Pick),
        Schedule(ScheduleAction::Create),
        Schedule(ScheduleAction::Agenda),
        Draw(DrawAction::Raffle),
        Draw(DrawAction::Teams),
        Support(Scope::Personal),
        Support(Scope::Staff),
    ];

    #[test]
    fn antispam_requires_both_permissions_and_a_pause_preserves_personal_access() {
        for mask in 0..8 {
            let mut access = with(Capabilities {
                manage_community: mask & 1 != 0,
                manage_messages: mask & 2 != 0,
                timeout_members: mask & 4 != 0,
                ..Capabilities::default()
            });
            assert_eq!(access.check(AntiSpam).is_ok(), mask & 3 == 3);
            assert_eq!(access.check(ReviewWarnings).is_ok(), mask & 4 != 0);
            assert!(access.check(MyWarnings).is_ok());
            access.modules.set(Module::Moderation, false);
            for (action, allowed) in [(AntiSpam, mask & 3 == 3), (ReviewWarnings, mask & 4 != 0)] {
                let why = if allowed {
                    Denial::Paused(Module::Moderation)
                } else {
                    Denial::Forbidden
                };
                assert_eq!(access.check(action), Err(why));
            }
            assert!(access.check(MyWarnings).is_ok());
        }
    }

    #[test]
    fn role_decisions_follow_the_current_pause_and_count_once() {
        let app = Application::default();
        let mut access = with(Capabilities::default());
        assert_eq!(app.authorize_role(access), Ok(()));
        access.modules.set(Module::Roles, false);
        assert_eq!(
            app.authorize_role(access),
            Err(Denial::Paused(Module::Roles))
        );
        access.modules.set(Module::Roles, true);
        assert_eq!(app.authorize_role(access), Ok(()));
        let Reply::Diagnostics(stats) = app.execute(ReadDiagnostics, with(EVERYTHING)) else {
            panic!("Se esperaba el diagnóstico de la instancia");
        };
        assert_eq!((stats.accepted, stats.denied), (3, 1));
    }

    #[test]
    fn event_times_are_private_queries_independent_of_optional_modules() {
        let app = Application::default();
        let mut access = with(Capabilities::default());
        for module in Module::ALL {
            access.modules.set(module, false);
        }
        for action in [TimeAction::Date, TimeAction::Countdown] {
            assert_eq!(
                app.execute(EventTime(action), access),
                Reply::EventTime(action)
            );
        }
        let Reply::Diagnostics(stats) = app.execute(ReadDiagnostics, with(EVERYTHING)) else {
            panic!("Se esperaba el diagnóstico de la instancia");
        };
        assert_eq!((stats.accepted, stats.denied), (3, 0));
    }

    #[test]
    fn source_and_health_need_no_privileges() {
        let app = Application::default();
        assert_eq!(
            app.execute(GetSource, with(Capabilities::default())),
            Reply::Source
        );
        assert_eq!(
            app.execute(CheckHealth, with(Capabilities::default())),
            Reply::Alive
        );
    }

    #[test]
    fn each_moderation_action_needs_its_own_capability() {
        let none = Capabilities::default();
        let grants = [
            (
                Moderation::Timeout,
                Capabilities {
                    timeout_members: true,
                    ..none
                },
            ),
            (
                Moderation::Kick,
                Capabilities {
                    kick_members: true,
                    ..none
                },
            ),
            (
                Moderation::Ban,
                Capabilities {
                    ban_members: true,
                    ..none
                },
            ),
            (
                Moderation::ManageMessages,
                Capabilities {
                    manage_messages: true,
                    ..none
                },
            ),
        ];
        let app = Application::default();
        for (action, _) in grants {
            assert_eq!(app.execute(Moderate(action), with(none)), FORBIDDEN);
            for (granted, capabilities) in grants {
                let expected = if granted == action {
                    Reply::Authorized
                } else {
                    FORBIDDEN
                };
                assert_eq!(app.execute(Moderate(action), with(capabilities)), expected);
            }
        }
    }

    #[test]
    fn each_setting_needs_its_own_capability_and_personal_choices_need_none() {
        let none = Capabilities::default();
        let messages = Capabilities {
            configure_messages: true,
            ..none
        };
        let roles = Capabilities {
            configure_roles: true,
            ..none
        };
        let app = Application::default();
        for (setting, granted, other) in [
            (Setting::Messages, messages, roles),
            (Setting::Notices, messages, roles),
            (Setting::Roles, roles, messages),
        ] {
            assert_eq!(
                app.execute(Configure(setting), with(granted)),
                Reply::Authorized
            );
            assert_eq!(app.execute(Configure(setting), with(other)), FORBIDDEN);
            assert_eq!(app.execute(Configure(setting), with(none)), FORBIDDEN);
        }
        assert_eq!(app.execute(ChooseRole, with(none)), Reply::Authorized);
        assert_eq!(app.execute(OwnBirthday, with(none)), Reply::Authorized);
    }

    #[test]
    fn help_reports_what_execution_would_allow() {
        let none = Capabilities::default();
        let limited = Capabilities {
            manage_messages: true,
            ..none
        };
        for capabilities in [none, limited, EVERYTHING] {
            let app = Application::default();
            let Reply::Help(granted) = app.execute(GetHelp, with(capabilities)) else {
                panic!("La ayuda no requiere permisos");
            };
            for operation in OPERATIONS {
                let executed = app.execute(operation, with(capabilities)) != FORBIDDEN;
                assert_eq!(granted.check(operation).is_ok(), executed, "{operation:?}");
            }
        }
    }

    #[test]
    fn help_counts_once_regardless_of_how_many_actions_it_checks() {
        let app = Application::default();
        let inspector = Capabilities {
            inspect_runtime: true,
            ..Capabilities::default()
        };
        let Reply::Help(granted) = app.execute(GetHelp, with(inspector)) else {
            panic!("La ayuda no requiere permisos");
        };
        assert!(granted.check(ReadDiagnostics).is_ok());
        assert!(granted.check(Moderate(Moderation::Ban)).is_err());
        let Reply::Diagnostics(stats) = app.execute(ReadDiagnostics, with(inspector)) else {
            panic!("Se esperaba una muestra autorizada");
        };
        assert_eq!((stats.accepted, stats.denied), (2, 0));
    }

    #[test]
    fn access_is_checked_on_every_request_and_events_are_separate() {
        let app = Application::default();
        let inspector = Capabilities {
            inspect_runtime: true,
            ..Capabilities::default()
        };
        app.observe(SessionEvent::Started);
        app.observe(SessionEvent::Resumed);
        assert!(matches!(
            app.execute(ReadDiagnostics, with(inspector)),
            Reply::Diagnostics(_)
        ));
        assert_eq!(
            app.execute(ReadDiagnostics, with(Capabilities::default())),
            FORBIDDEN
        );
        let Reply::Diagnostics(stats) = app.execute(ReadDiagnostics, with(inspector)) else {
            panic!("Se esperaba una muestra autorizada");
        };
        assert_eq!((stats.sessions, stats.recoveries), (1, 1));
        assert_eq!((stats.accepted, stats.denied), (2, 1));
    }

    #[test]
    fn community_management_needs_its_own_capability_and_games_need_none() {
        let app = Application::default();
        let none = Capabilities::default();
        let manager = Capabilities {
            manage_community: true,
            ..none
        };
        let others = Capabilities {
            manage_community: false,
            ..EVERYTHING
        };
        for operation in [
            ManageModules,
            ReadProtection,
            Diagnose,
            Draft,
            Community(CommunityAction::Poll),
            Schedule(ScheduleAction::Create),
            Schedule(ScheduleAction::Agenda),
            Draw(DrawAction::Raffle),
            Support(Scope::Staff),
            Operation::Forms(FormAction::Manage),
            Operation::Faq(FaqAction::Manage),
            Directory(DirectoryAction::Manage),
            Invites,
        ] {
            assert_eq!(app.execute(operation, with(manager)), Reply::Authorized);
            assert_eq!(app.execute(operation, with(none)), FORBIDDEN);
            assert_eq!(app.execute(operation, with(others)), FORBIDDEN);
        }
        for operation in [
            Community(CommunityAction::Dice),
            Community(CommunityAction::Coin),
            Community(CommunityAction::Pick),
            Draw(DrawAction::Teams),
            Support(Scope::Personal),
            Operation::Forms(FormAction::Use),
            Operation::Faq(FaqAction::Use),
            OwnAccess,
            Info,
            OwnData,
            Directory(DirectoryAction::Read),
            Absence,
            Utility,
        ] {
            assert_eq!(app.execute(operation, with(none)), Reply::Authorized);
        }
    }

    #[test]
    fn a_paused_module_stops_only_its_operations_and_counts_one_denial() {
        for module in Module::ALL {
            let mut modules = Modules::ALL_ENABLED;
            modules.set(module, false);
            let access = Access {
                capabilities: EVERYTHING,
                granted: Granted::NONE,
                modules,
            };
            let paused: &[Operation] = match module {
                Module::Moderation => &[
                    AntiSpam,
                    ReviewWarnings,
                    Penalties(PenaltyAction::Create),
                    Channels(Containment::Start),
                    AntiRaid(Containment::Start),
                    Purge,
                    AutoMod(Containment::Start),
                    Moderate(Moderation::Timeout),
                    Moderate(Moderation::Kick),
                    Moderate(Moderation::Ban),
                    Moderate(Moderation::ManageMessages),
                ],
                Module::Notices => &[Configure(Setting::Notices)],
                Module::Roles => &[
                    Configure(Setting::Roles),
                    ChooseRole,
                    Roles(RoleAction::Start),
                    Verification(VerificationAction::Accept),
                    Verification(VerificationAction::Approve),
                    Verification(VerificationAction::Configure),
                ],
                Module::Polls => &[Community(CommunityAction::Poll)],
                Module::Draws => &[Draw(DrawAction::Raffle), Draw(DrawAction::Teams)],
                Module::Reminders => &[Schedule(ScheduleAction::Create)],
                Module::Utilities => &[
                    Community(CommunityAction::Dice),
                    Community(CommunityAction::Coin),
                    Community(CommunityAction::Pick),
                    Utility,
                ],
            };
            let app = Application::default();
            for operation in OPERATIONS {
                let denied =
                    app.execute(operation, access) == Reply::Denied(Denial::Paused(module));
                assert_eq!(denied, paused.contains(&operation), "{operation:?}");
            }
            let Reply::Diagnostics(stats) = app.execute(ReadDiagnostics, access) else {
                panic!("El diagnóstico no depende de los módulos");
            };
            assert_eq!(stats.denied, paused.len() as u64);
        }
    }

    #[test]
    fn without_permission_the_reply_does_not_reveal_what_is_paused() {
        let mut modules = Modules::ALL_ENABLED;
        modules.set(Module::Moderation, false);
        let access = Access {
            capabilities: Capabilities::default(),
            granted: Granted::NONE,
            modules,
        };
        let reply = Application::default().execute(Moderate(Moderation::Ban), access);
        assert_eq!(reply, FORBIDDEN);
    }

    #[test]
    fn a_pause_stops_new_penalties_but_not_their_review_nor_reports() {
        let mut access = with(Capabilities {
            ban_members: true,
            ..Capabilities::default()
        });
        access.modules.set(Module::Moderation, false);
        assert_eq!(
            access.check(Penalties(PenaltyAction::Create)),
            Err(Denial::Paused(Module::Moderation))
        );
        assert!(access.check(Penalties(PenaltyAction::Manage)).is_ok());
        // Banear es el único permiso que habilita las sanciones con vencimiento.
        let others = Capabilities {
            ban_members: false,
            ..EVERYTHING
        };
        for action in [PenaltyAction::Create, PenaltyAction::Manage] {
            let denied = with(others).check(Penalties(action));
            assert_eq!(denied, Err(Denial::Forbidden));
            assert_eq!(Penalties(action).grantable(), None);
        }
        access.capabilities = Capabilities::default();
        assert!(access.check(Reports).is_ok() && access.check(Appeals).is_ok());
    }

    #[test]
    fn verification_separates_members_the_team_and_the_administration() {
        use VerificationAction::*;
        let none = Capabilities::default();
        let staff = Capabilities {
            timeout_members: true,
            ..none
        };
        let roles = Capabilities {
            configure_roles: true,
            ..none
        };
        let owner = Capabilities {
            manage_community: true,
            ..roles
        };
        for (capabilities, allowed) in [
            (none, [true, true, false, false, false, false]),
            (staff, [true, true, true, true, false, false]),
            (roles, [true, true, false, false, false, false]),
            (owner, [true, true, false, false, true, true]),
        ] {
            let access = with(capabilities);
            let all = [Own, Accept, Staff, Approve, Configure, Manage];
            for (action, allowed) in all.into_iter().zip(allowed) {
                let result = access.check(Verification(action));
                assert_eq!(result.is_ok(), allowed, "{action:?}");
                assert_eq!(Verification(action).grantable(), None);
            }
            for action in [RoleAction::Start, RoleAction::Manage] {
                let allowed = capabilities.configure_roles;
                assert_eq!(access.check(Operation::Roles(action)).is_ok(), allowed);
            }
        }
    }

    #[test]
    fn a_grant_opens_only_its_function_and_respects_the_pause() {
        for function in Function::ALL {
            let mut granted = Granted::NONE;
            granted.set(function, true);
            let mut access = Access {
                granted,
                ..with(Capabilities::default())
            };
            let without = with(Capabilities::default());
            for operation in OPERATIONS {
                let opened = operation.grantable() == Some(function);
                let expected = opened || without.check(operation).is_ok();
                assert_eq!(access.check(operation).is_ok(), expected, "{operation:?}");
            }
            for module in Module::ALL {
                access.modules.set(module, false);
            }
            let paused = access.check(Community(CommunityAction::Poll));
            let expected = if function == Function::Polls {
                Denial::Paused(Module::Polls)
            } else {
                Denial::Forbidden
            };
            assert_eq!(paused, Err(expected));
        }
    }

    #[test]
    fn only_the_administration_manages_access() {
        let app = Application::default();
        let mut manager = EVERYTHING;
        manager.administer = false;
        assert_eq!(app.execute(ManageAccess, with(manager)), FORBIDDEN);
        assert_eq!(
            app.execute(ManageAccess, with(EVERYTHING)),
            Reply::Authorized
        );
        assert_eq!(ManageAccess.grantable(), None);
    }
}
