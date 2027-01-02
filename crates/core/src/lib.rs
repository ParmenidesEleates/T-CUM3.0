// SPDX-License-Identifier: AGPL-3.0-only
//! Reglas compartidas y diagnóstico, sin E/S ni protocolos de plataforma.

pub mod absences;
pub mod access;
pub mod activity;
pub mod admission;
pub mod antispam;
pub mod appeals;
pub mod automod;
pub mod calculator;
pub mod calendar;
pub mod catalog;
pub mod colors;
pub mod community;
pub mod containment;
pub mod diagnostics;
pub mod directory;
pub mod drawing;
pub mod event_time;
pub mod faq;
pub mod fold;
pub mod forms;
pub mod history;
pub mod integrity;
pub mod invites;
pub mod loans;
pub mod modules;
pub mod raid;
pub mod review;
pub mod sanctions;
pub mod schedule;
pub mod support;
pub mod units;
pub mod warnings;
pub mod zones;

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub uptime: Duration,
    pub accepted: u64,
    pub denied: u64,
    pub sessions: u64,
    pub recoveries: u64,
}

pub struct Diagnostics {
    started: Instant,
    accepted: AtomicU64,
    denied: AtomicU64,
    sessions: AtomicU64,
    recoveries: AtomicU64,
}

impl Default for Diagnostics {
    fn default() -> Self {
        Self {
            started: Instant::now(),
            accepted: AtomicU64::new(0),
            denied: AtomicU64::new(0),
            sessions: AtomicU64::new(0),
            recoveries: AtomicU64::new(0),
        }
    }
}

impl Diagnostics {
    pub fn record_accepted(&self) {
        self.accepted.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_denied(&self) {
        self.denied.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_session(&self) {
        self.sessions.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_recovery(&self) {
        self.recoveries.fetch_add(1, Ordering::Relaxed);
    }

    /// Los contadores son independientes. Una muestra concurrente sirve para
    /// diagnóstico, nunca para tomar decisiones de autorización o contabilidad.
    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            uptime: self.started.elapsed(),
            accepted: self.accepted.load(Ordering::Relaxed),
            denied: self.denied.load(Ordering::Relaxed),
            sessions: self.sessions.load(Ordering::Relaxed),
            recoveries: self.recoveries.load(Ordering::Relaxed),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrent_updates_are_isolated_per_instance() {
        let stats = Diagnostics::default();
        let other = Diagnostics::default();
        let before = stats.snapshot();
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    for _ in 0..1000 {
                        stats.record_accepted();
                    }
                });
            }
        });
        let after = stats.snapshot();
        assert_eq!(after.accepted, 8000);
        assert!(after.uptime >= before.uptime);
        assert_eq!(other.snapshot().accepted, 0);
    }
}
