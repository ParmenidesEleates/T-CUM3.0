// SPDX-License-Identifier: AGPL-3.0-only
//! Coordina el cierre con las reservas de envíos automáticos. La espera
//! comprende la reserva y el pedido de red, nunca la pausa entre revisiones.
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::{RwLock, RwLockReadGuard};

#[derive(Default)]
pub struct Dispatches {
    closing: AtomicBool,
    active: RwLock<()>,
}

impl Dispatches {
    /// Mantener el permiso desde antes de retirar el aviso hasta que termine
    /// el envío. Si comenzó el cierre, dejarlo en disco para otra sesión.
    pub fn begin(&self) -> Option<RwLockReadGuard<'_, ()>> {
        let guard = self.active.try_read().ok()?;
        (!self.closing.load(Ordering::Acquire)).then_some(guard)
    }

    /// El Gateway sigue avanzando los envíos mientras espera esta barrera.
    pub async fn drain(&self) {
        self.closing.store(true, Ordering::Release);
        drop(self.active.write().await);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::FutureExt;

    #[tokio::test]
    async fn shutdown_waits_for_both_senders_and_never_reopens() {
        let dispatches = Dispatches::default();
        let notice = dispatches.begin().unwrap();
        let greeting = dispatches.begin().unwrap();
        let drain = dispatches.drain();
        tokio::pin!(drain);
        assert!(drain.as_mut().now_or_never().is_none());
        assert!(dispatches.begin().is_none());
        drop(notice);
        assert!(drain.as_mut().now_or_never().is_none());
        drop(greeting);
        drain.await;
        assert!(dispatches.begin().is_none());
    }

    #[tokio::test]
    async fn cancelling_the_wait_does_not_allow_more_reservations() {
        let dispatches = Dispatches::default();
        let pending = dispatches.begin().unwrap();
        assert!(dispatches.drain().now_or_never().is_none());
        drop(pending);
        assert!(dispatches.begin().is_none());
    }
}
