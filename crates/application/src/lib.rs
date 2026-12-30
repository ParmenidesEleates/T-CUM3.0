// SPDX-License-Identifier: AGPL-3.0-only
//! Contrato común. Cada adaptador verifica el origen y traduce sus permisos
//! efectivos a capacidades antes de llamar a la aplicación.

use bot_core::Diagnostics;
pub use bot_core::Snapshot;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Operation {
    CheckHealth,
    ReadDiagnostics,
    GetSource,
    /// Solo autoriza. El adaptador conoce a las personas y ejecuta la acción.
    Moderate(Moderation),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Moderation {
    Timeout,
    Kick,
    Ban,
    ManageMessages,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Capabilities {
    pub inspect_runtime: bool,
    pub timeout_members: bool,
    pub kick_members: bool,
    pub ban_members: bool,
    pub manage_messages: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SessionEvent {
    Started,
    Resumed,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Reply {
    Alive,
    Diagnostics(Snapshot),
    Source,
    Authorized,
    Forbidden,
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

    pub fn execute(&self, operation: Operation, capabilities: Capabilities) -> Reply {
        // La política se evalúa en cada solicitud, incluso si el cliente ocultó la acción.
        let allowed = match operation {
            Operation::CheckHealth | Operation::GetSource => true,
            Operation::ReadDiagnostics => capabilities.inspect_runtime,
            Operation::Moderate(Moderation::Timeout) => capabilities.timeout_members,
            Operation::Moderate(Moderation::Kick) => capabilities.kick_members,
            Operation::Moderate(Moderation::Ban) => capabilities.ban_members,
            Operation::Moderate(Moderation::ManageMessages) => capabilities.manage_messages,
        };
        if !allowed {
            self.stats.record_denied();
            return Reply::Forbidden;
        }
        self.stats.record_accepted();
        match operation {
            Operation::CheckHealth => Reply::Alive,
            Operation::ReadDiagnostics => Reply::Diagnostics(self.stats.snapshot()),
            Operation::GetSource => Reply::Source,
            Operation::Moderate(_) => Reply::Authorized,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Operation::*;

    #[test]
    fn source_and_health_need_no_privileges() {
        let app = Application::default();
        assert_eq!(
            app.execute(GetSource, Capabilities::default()),
            Reply::Source
        );
        assert_eq!(
            app.execute(CheckHealth, Capabilities::default()),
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
            assert_eq!(app.execute(Moderate(action), none), Reply::Forbidden);
            for (granted, capabilities) in grants {
                let expected = if granted == action {
                    Reply::Authorized
                } else {
                    Reply::Forbidden
                };
                assert_eq!(app.execute(Moderate(action), capabilities), expected);
            }
        }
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
            app.execute(ReadDiagnostics, inspector),
            Reply::Diagnostics(_)
        ));
        assert_eq!(
            app.execute(ReadDiagnostics, Capabilities::default()),
            Reply::Forbidden
        );
        let Reply::Diagnostics(stats) = app.execute(ReadDiagnostics, inspector) else {
            panic!("Se esperaba una muestra autorizada");
        };
        assert_eq!((stats.sessions, stats.recoveries), (1, 1));
        assert_eq!((stats.accepted, stats.denied), (2, 1));
    }
}
