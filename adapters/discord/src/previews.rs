// SPDX-License-Identifier: AGPL-3.0-only
//! Vistas previas que una persona puede confirmar durante dos minutos. Viven en memoria.
use std::{
    collections::HashMap,
    hash::Hash,
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

pub const TERM: Duration = Duration::from_secs(2 * 60);

struct Shown<T> {
    /// Pedido que la generó. Discord los numera en orden.
    event: u64,
    at: Instant,
    plan: T,
}

/// Una vista por clave, que identifica a quien la pidió.
pub struct Previews<K, T>(Mutex<HashMap<K, Shown<T>>>);

impl<K, T> Default for Previews<K, T> {
    fn default() -> Self {
        Self(Mutex::default())
    }
}

impl<K: Eq + Hash, T> Previews<K, T> {
    fn lock(&self) -> MutexGuard<'_, HashMap<K, Shown<T>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Falla si ya hay una de un pedido igual o posterior.
    pub fn keep(&self, key: K, event: u64, plan: T) -> bool {
        let mut plans = self.lock();
        plans.retain(|_, shown| shown.at.elapsed() < TERM);
        if plans.get(&key).is_some_and(|shown| shown.event >= event) {
            return false;
        }
        let at = Instant::now();
        plans.insert(key, Shown { event, at, plan });
        true
    }

    /// Retira la vista para confirmarla una sola vez. Un pedido atrasado o repetido no puede
    /// confirmar una posterior, y tampoco la descarta.
    pub fn take(&self, key: &K, event: u64) -> Option<T> {
        let mut plans = self.lock();
        if plans.get(key)?.event >= event {
            return None;
        }
        let shown = plans.remove(key)?;
        (shown.at.elapsed() < TERM).then_some(shown.plan)
    }

    /// Retira las vencidas y las que no cumplen la condición.
    pub fn retain(&self, keep: impl Fn(&K) -> bool) {
        self.lock()
            .retain(|key, shown| shown.at.elapsed() < TERM && keep(key));
    }

    /// Vence todas, sin esperar.
    #[cfg(test)]
    pub fn expire(&self) {
        for shown in self.lock().values_mut() {
            shown.at = Instant::now().checked_sub(TERM).unwrap();
        }
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.lock().len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_latest_preview_can_be_confirmed_once_and_in_time() {
        let previews = Previews::default();
        assert!(previews.keep(1, 10, "a"));
        // Un pedido anterior o repetido no la reemplaza.
        assert!(!previews.keep(1, 10, "repetida"));
        assert!(!previews.keep(1, 9, "atrasada"));
        assert_eq!(previews.take(&1, 10), None);
        assert_eq!(previews.take(&2, 11), None);
        assert!(previews.keep(1, 12, "b"));
        assert_eq!(previews.take(&1, 11), None);
        assert_eq!(previews.take(&1, 13), Some("b"));
        assert_eq!(previews.take(&1, 14), None);

        previews.keep(1, 20, "c");
        previews.expire();
        assert_eq!(previews.take(&1, 21), None);
        previews.keep(1, 30, "d");
        previews.keep(2, 31, "e");
        previews.retain(|key| *key != 1);
        assert_eq!(previews.len(), 1);
        previews.expire();
        previews.retain(|_| true);
        assert_eq!(previews.len(), 0);
    }
}
