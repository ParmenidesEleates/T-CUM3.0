// SPDX-License-Identifier: AGPL-3.0-only
//! Observación agregada con memoria constante. No recibe identidades ni contenidos.
use std::{sync::Mutex, time::Instant};

pub const COMMAND_WINDOW: usize = 10;
pub const JOIN_WINDOW: usize = 60;
pub const COMMAND_THRESHOLD: u32 = 30;
pub const JOIN_THRESHOLD: u32 = 10;

#[derive(Clone, Copy)]
pub enum ActivityEvent {
    Command,
    Join,
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Counts {
    pub commands: u32,
    pub joins: u32,
}

impl Counts {
    pub fn command_burst(self) -> bool {
        self.commands >= COMMAND_THRESHOLD
    }

    pub fn join_burst(self) -> bool {
        self.joins >= JOIN_THRESHOLD
    }
}

#[derive(Clone, Copy, Default)]
struct Bucket {
    second: u64,
    counts: Counts,
}

const CAPACITY: usize = if JOIN_WINDOW > COMMAND_WINDOW {
    JOIN_WINDOW
} else {
    COMMAND_WINDOW
};

struct Window([Bucket; CAPACITY]);

impl Window {
    fn record(&mut self, second: u64, event: ActivityEvent) {
        let slot = &mut self.0[(second % CAPACITY as u64) as usize];
        if slot.second != second {
            *slot = Bucket {
                second,
                ..Bucket::default()
            };
        }
        let count = match event {
            ActivityEvent::Command => &mut slot.counts.commands,
            ActivityEvent::Join => &mut slot.counts.joins,
        };
        *count = count.saturating_add(1);
    }

    fn snapshot(&self, second: u64) -> Counts {
        let mut counts = Counts::default();
        for bucket in &self.0 {
            let Some(age) = second.checked_sub(bucket.second) else {
                continue;
            };
            if age < COMMAND_WINDOW as u64 {
                counts.commands = counts.commands.saturating_add(bucket.counts.commands);
            }
            if age < JOIN_WINDOW as u64 {
                counts.joins = counts.joins.saturating_add(bucket.counts.joins);
            }
        }
        counts
    }
}

/// Una instancia por comunidad. El reloj monotónico se lee dentro del bloqueo
/// para que un evento demorado no reemplace una muestra más reciente.
pub struct Activity {
    start: Instant,
    window: Mutex<Window>,
}

impl Default for Activity {
    fn default() -> Self {
        Self {
            start: Instant::now(),
            window: Mutex::new(Window([Bucket::default(); CAPACITY])),
        }
    }
}

impl Activity {
    pub fn observe(&self, event: ActivityEvent) {
        let mut window = self.window.lock().unwrap_or_else(|e| e.into_inner());
        window.record(self.start.elapsed().as_secs(), event);
    }

    pub fn snapshot(&self) -> Counts {
        let window = self.window.lock().unwrap_or_else(|e| e.into_inner());
        window.snapshot(self.start.elapsed().as_secs())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bursts_expire_and_slots_are_reused_without_carrying_old_counts() {
        let mut window = Window([Bucket::default(); CAPACITY]);
        for _ in 1..COMMAND_THRESHOLD {
            window.record(1, ActivityEvent::Command);
        }
        assert!(!window.snapshot(1).command_burst());
        window.record(2, ActivityEvent::Command);
        for _ in 0..JOIN_THRESHOLD {
            window.record(1, ActivityEvent::Join);
        }
        assert!(window.snapshot(10).command_burst());
        assert_eq!(window.snapshot(11).commands, 1);
        assert!(window.snapshot(60).join_burst());
        window.record(61, ActivityEvent::Command);
        assert_eq!(
            window.snapshot(61),
            Counts {
                commands: 1,
                joins: 0
            }
        );
        assert_eq!(window.snapshot(10_000), Counts::default());
    }

    #[test]
    fn events_do_not_cross_communities() {
        let first = Activity::default();
        let second = Activity::default();
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    for _ in 0..100 {
                        first.observe(ActivityEvent::Command);
                    }
                });
            }
        });
        assert_eq!(first.snapshot().commands, 400);
        assert_eq!(second.snapshot(), Counts::default());
    }
}
