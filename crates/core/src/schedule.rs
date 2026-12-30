// SPDX-License-Identifier: AGPL-3.0-only
//! Agenda acotada de una comunidad. El adaptador aporta el reloj en segundos
//! desde el epoch Unix, la identidad de cada pedido y el destino opaco.

pub const MAX_PENDING: usize = 50;
pub const MAX_MINUTES: i64 = 30 * 24 * 60;
pub const MAX_TEXT: usize = 400;
/// Después de una hora, publicar un aviso atrasado podría confundir al canal.
pub const GRACE_SECONDS: i64 = 3_600;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScheduleAction {
    Create,
    Agenda,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScheduleError {
    InvalidTime,
    InvalidText,
    Duplicate,
    Full,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Reminder<Id, Channel> {
    pub id: Id,
    pub channel: Channel,
    pub due: i64,
    pub text: String,
}

/// Orden estable entre avisos que vencen al mismo tiempo. Una cola por comunidad.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Schedule<Id, Channel> {
    entries: Vec<Reminder<Id, Channel>>,
}

impl<Id, Channel> Default for Schedule<Id, Channel> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
        }
    }
}

impl<Id: Eq, Channel: Eq> Schedule<Id, Channel> {
    pub fn entries(&self) -> &[Reminder<Id, Channel>] {
        &self.entries
    }

    /// Valida también los avisos persistidos. El adaptador valida los identificadores.
    pub fn restore(&mut self, item: Reminder<Id, Channel>) -> Result<(), ScheduleError> {
        if item.due <= 0 {
            return Err(ScheduleError::InvalidTime);
        }
        if item.text.trim().is_empty() || item.text.encode_utf16().count() > MAX_TEXT {
            return Err(ScheduleError::InvalidText);
        }
        if self.entries.iter().any(|old| old.id == item.id) {
            return Err(ScheduleError::Duplicate);
        }
        if self.entries.len() >= MAX_PENDING {
            return Err(ScheduleError::Full);
        }
        let at = self.entries.partition_point(|old| old.due <= item.due);
        self.entries.insert(at, item);
        Ok(())
    }

    pub fn schedule(
        &mut self,
        id: Id,
        channel: Channel,
        now: i64,
        minutes: i64,
        text: &str,
    ) -> Result<i64, ScheduleError> {
        if now < 0 || !(1..=MAX_MINUTES).contains(&minutes) {
            return Err(ScheduleError::InvalidTime);
        }
        let due = now
            .checked_add(minutes * 60)
            .ok_or(ScheduleError::InvalidTime)?;
        self.restore(Reminder {
            id,
            channel,
            due,
            text: text.trim().to_owned(),
        })?;
        Ok(due)
    }

    pub fn for_channel<'a>(
        &'a self,
        channel: &'a Channel,
    ) -> impl Iterator<Item = &'a Reminder<Id, Channel>> {
        self.entries
            .iter()
            .filter(move |item| &item.channel == channel)
    }

    /// Se usa un ID estable. Un índice cambiaría al vencer o cancelar otro aviso.
    pub fn cancel(&mut self, channel: &Channel, id: &Id) -> bool {
        let Some(index) = self
            .entries
            .iter()
            .position(|item| &item.channel == channel && &item.id == id)
        else {
            return false;
        };
        self.entries.remove(index);
        true
    }

    /// La pausa detiene los envíos pero no prolonga el tiempo de conservación.
    pub fn expire(&mut self, now: i64) -> usize {
        let cutoff = now.saturating_sub(GRACE_SECONDS);
        let count = self.entries.partition_point(|item| item.due < cutoff);
        self.entries.drain(..count);
        count
    }

    /// Sacar solo uno por vez. El adaptador debe confirmar el cambio en disco
    /// antes de publicar y nunca enviar un aviso si falla ese guardado.
    pub fn claim(&mut self, now: i64, enabled: bool) -> Option<Reminder<Id, Channel>> {
        self.expire(now);
        if enabled && self.entries.first()?.due <= now {
            return Some(self.entries.remove(0));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ScheduleError::*;

    #[test]
    fn invalid_input_and_overflow_leave_the_queue_intact() {
        let mut list = Schedule::default();
        for (now, delay) in [(-1, 1), (1, 0), (1, MAX_MINUTES + 1), (i64::MAX, 1)] {
            assert_eq!(list.schedule(1, 'a', now, delay, "jugar"), Err(InvalidTime));
        }
        for text in [" \t", &"🪙".repeat(MAX_TEXT / 2 + 1)] {
            assert_eq!(list.schedule(1, 'a', 0, 1, text), Err(InvalidText));
        }
        assert!(list.entries().is_empty());
        assert_eq!(
            list.schedule(1, 'a', 1, MAX_MINUTES, &"🪙".repeat(MAX_TEXT / 2)),
            Ok(1 + MAX_MINUTES * 60)
        );
        assert_eq!(list.schedule(1, 'b', 1, 1, "otro"), Err(Duplicate));
        assert_eq!(list.entries().len(), 1);
    }

    #[test]
    fn restored_entries_are_validated_sorted_and_stable() {
        let mut list = Schedule::default();
        let item = |id, due| Reminder {
            id,
            channel: 'a',
            due,
            text: String::from("torneo"),
        };
        assert_eq!(list.restore(item(0, 0)), Err(InvalidTime));
        for id in 1..=MAX_PENDING {
            list.restore(item(id, if id == 1 { 100 } else { 30 }))
                .unwrap();
        }
        assert_eq!(list.restore(item(0, 1)), Err(Full));
        assert_eq!(list.claim(29, true), None);
        assert_eq!(list.claim(30, true), Some(item(2, 30)));
        assert_eq!(list.claim(30, true), Some(item(3, 30)));
        assert_eq!(list.entries().last(), Some(&item(1, 100)));
    }

    #[test]
    fn channel_scope_survives_reordering_and_cancel_is_idempotent() {
        let mut list = Schedule::default();
        list.schedule("uno", 'a', 10, 2, "  torneo ").unwrap();
        list.schedule("dos", 'b', 10, 1, "chat").unwrap();
        assert!(!list.cancel(&'b', &"uno"));
        assert_eq!(
            list.for_channel(&'a')
                .map(|item| item.id)
                .collect::<Vec<_>>(),
            ["uno"]
        );
        assert!(list.cancel(&'b', &"dos"));
        assert!(!list.cancel(&'b', &"dos"));
        assert_eq!(list.claim(130, true).unwrap().text, "torneo");
        assert!(list.claim(130, true).is_none());
    }

    #[test]
    fn paused_items_expire_and_reactivation_obeys_the_grace_period() {
        let mut list = Schedule::default();
        list.schedule(1, 'a', 0, 1, "viejo").unwrap();
        list.schedule(2, 'a', 0, 2, "actual").unwrap();
        assert_eq!(list.claim(60, false), None);
        assert_eq!(list.entries().len(), 2);
        let now = 120 + GRACE_SECONDS;
        assert_eq!(list.claim(now, false), None);
        assert_eq!(list.entries().len(), 1);
        assert_eq!(list.claim(now, true).unwrap().id, 2);
        assert!(list.entries().is_empty());
    }
}
