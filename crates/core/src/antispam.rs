// SPDX-License-Identifier: AGPL-3.0-only
//! Ráfagas de mensajes por canal y persona, con memoria acotada. No recibe textos.
//! Decide qué mensaje excede el límite. Quien llama comprueba permisos y exenciones.
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    hash::Hash,
    ops::RangeInclusive,
    time::Duration,
};

#[cfg(test)]
mod tests;

/// Valores iniciales: mensajes de una persona que se admiten en un canal dentro de `WINDOW`.
pub const ALLOWED: usize = 8;
pub const WINDOW: Duration = Duration::from_secs(10);
/// Márgenes de un límite propio. Con menos mensajes, una conversación común sería una ráfaga.
/// La ventana no supera `SEEN_FOR`, para no contar dos veces una repetición.
pub const MESSAGES: RangeInclusive<u8> = 3..=20;
pub const SECONDS: RangeInclusive<u8> = 5..=60;
/// Vigencia de la protección. Después el canal vuelve a observación.
pub const PROTECTION: Duration = Duration::from_secs(15 * 60);
pub const MAX_CHANNELS: usize = 20;
/// Personas medidas a la vez en un canal.
pub const MAX_PEOPLE: usize = 256;
/// Excesos de un canal cuyos permisos se consultan dentro de `ATTEMPT_WINDOW`.
pub const MAX_CHECKS: usize = 40;
/// Intentos de borrado de un canal dentro de `ATTEMPT_WINDOW`.
pub const MAX_ATTEMPTS: usize = 20;
pub const ATTEMPT_WINDOW: Duration = Duration::from_secs(60);
/// Con todos los lugares ocupados, un canal en observación sin mensajes por este tiempo cede el suyo.
pub const IDLE: Duration = Duration::from_secs(24 * 60 * 60);

/// Tiempo que se recuerda el número de un mensaje para descartar repeticiones, sin su autor.
pub const SEEN_FOR: Duration = Duration::from_secs(60);
/// Números que se recuerdan a la vez en un canal.
pub const MAX_SEEN: usize = 4096;

/// Tiempo que se recuerda un canal cerrado, sin personas ni recuentos. Cubre la vigencia de sus
/// consultas e intentos de borrado.
pub const CLOSED_FOR: Duration = ATTEMPT_WINDOW;
/// Canales cerrados sin consultas ni intentos recientes que se recuerdan a la vez.
pub const MAX_CLOSED: usize = 20;

/// Pausa mínima entre dos búsquedas de lugar en un canal lleno.
const RECLAIM: Duration = Duration::from_secs(1);

/// Mensajes de una persona que se admiten en un canal, y en cuánto tiempo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limit {
    messages: u8,
    seconds: u8,
}

impl Default for Limit {
    fn default() -> Self {
        Self {
            messages: ALLOWED as u8,
            seconds: WINDOW.as_secs() as u8,
        }
    }
}

impl Limit {
    /// `None` fuera de los márgenes.
    pub fn new(messages: u8, seconds: u8) -> Option<Self> {
        (MESSAGES.contains(&messages) && SECONDS.contains(&seconds))
            .then_some(Self { messages, seconds })
    }

    pub const fn messages(self) -> u8 {
        self.messages
    }

    pub const fn seconds(self) -> u8 {
        self.seconds
    }

    fn window(self) -> Duration {
        Duration::from_secs(self.seconds.into())
    }

    /// Mensajes que se conservan por persona. El margen tolera entregas desordenadas.
    fn history(self) -> usize {
        2 * usize::from(self.messages)
    }
}

/// Datos de un mensaje, sin su texto.
#[derive(Clone, Copy, Debug)]
pub struct Arrival {
    /// Número que la plataforma asigna en orden creciente a mensajes y órdenes.
    pub sequence: u64,
    /// Hora de envío según la plataforma, desde un origen fijo. Una reconexión puede entregar
    /// juntos mensajes que se enviaron separados.
    pub sent: Duration,
}

#[derive(Clone, Copy)]
struct Entry {
    arrival: Arrival,
    received: Duration,
}

#[derive(Default)]
struct Track {
    /// Los mensajes con mayor número, en orden y como máximo `Limit::history`.
    recent: Vec<Entry>,
    /// Límite con el que se midió el último. La limpieza respeta su ventana.
    limit: Limit,
}

impl Track {
    fn expire(&mut self, now: Duration) {
        let window = self.limit.window();
        self.recent
            .retain(|entry| now.saturating_sub(entry.received) < window);
    }

    /// Anota el mensaje e indica si excede el límite. Solo cuentan los que se enviaron antes,
    /// aunque hayan llegado después otros posteriores.
    fn record(&mut self, arrival: Arrival, now: Duration) -> bool {
        let place = self
            .recent
            .partition_point(|entry| entry.arrival.sequence < arrival.sequence);
        let previous = self.recent[..place].iter().filter(|entry| {
            arrival
                .sent
                .checked_sub(entry.arrival.sent)
                .is_some_and(|age| age < self.limit.window())
        });
        let excess = previous.count() >= self.limit.messages.into();
        self.recent.insert(
            place,
            Entry {
                arrival,
                received: now,
            },
        );
        let extra = self.recent.len().saturating_sub(self.limit.history());
        self.recent.drain(..extra);
        excess
    }
}

/// Mensajes ya contados en un canal. No indica quién los envió.
#[derive(Default)]
struct Seen {
    recent: BTreeMap<u64, Duration>,
    /// Mayor número que ya no se recuerda. Uno igual o menor puede ser una repetición.
    floor: u64,
}

impl Seen {
    fn contains(&self, sequence: u64) -> bool {
        sequence <= self.floor || self.recent.contains_key(&sequence)
    }

    fn insert(&mut self, sequence: u64, now: Duration) {
        self.recent.insert(sequence, now);
        if self.recent.len() > MAX_SEEN
            && let Some((oldest, _)) = self.recent.pop_first()
        {
            self.floor = self.floor.max(oldest);
        }
    }

    fn clean(&mut self, now: Duration) {
        let floor = &mut self.floor;
        self.recent.retain(|sequence, received| {
            let kept = now.saturating_sub(*received) < SEEN_FOR;
            if !kept {
                *floor = (*floor).max(*sequence);
            }
            kept
        });
    }
}

/// Reservas recientes de un canal. Sobreviven a su desactivación.
#[derive(Default)]
struct Quota {
    checks: VecDeque<Duration>,
    attempts: VecDeque<Duration>,
}

impl Quota {
    fn expire(&mut self, now: Duration) {
        expire(&mut self.checks, now);
        expire(&mut self.attempts, now);
    }

    fn is_empty(&self) -> bool {
        self.checks.is_empty() && self.attempts.is_empty()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub messages: u64,
    pub excess: u64,
    pub deleted: u64,
    /// Excesos que se conservaron durante la protección, o cuyo borrado no se confirmó.
    pub kept: u64,
    /// Mensajes que no se midieron porque había demasiadas personas a la vez.
    pub unmeasured: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Observing,
    Protecting { remaining: Duration },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    pub mode: Mode,
    pub counts: Counts,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// No hay lugar para otro canal.
    Full,
    /// Antes de proteger hay que observar ese canal.
    NotObserved,
    /// Ya se aplicó esta orden u otra posterior.
    Stale,
}

/// Permite intentar un único borrado mientras siga vigente la protección que lo originó.
#[derive(Debug, PartialEq, Eq)]
pub struct Ticket<C> {
    pub channel: C,
    /// Orden que activó la protección.
    armed: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Verdict<C> {
    /// Canal sin vigilancia, mensaje repetido o sin lugar para medirlo.
    Ignored,
    Counted,
    /// Excede el límite, pero no corresponde borrarlo.
    Excess,
    /// Excede el límite de un canal protegido. Antes de borrarlo hay que reservar la consulta de
    /// permisos y, si corresponde, el intento.
    Remove(Ticket<C>),
}

struct Channel<U> {
    people: HashMap<U, Track>,
    seen: Seen,
    counts: Counts,
    /// Orden que empezó la observación.
    created: u64,
    last_order: u64,
    armed: Option<(u64, Duration)>,
    quota: Quota,
    active: Duration,
    reclaimed: Option<Duration>,
}

impl<U: Copy + Eq + Hash> Channel<U> {
    fn new(order: u64, quota: Quota, now: Duration) -> Self {
        Self {
            people: HashMap::new(),
            seen: Seen::default(),
            counts: Counts::default(),
            created: order,
            last_order: order,
            armed: None,
            quota,
            active: now,
            reclaimed: None,
        }
    }

    /// Vuelve a observar desde cero. Los cupos y los números de mensajes ya contados siguen.
    fn restart(&mut self, order: u64) {
        self.people.clear();
        self.counts = Counts::default();
        self.armed = None;
        self.created = order;
        self.last_order = order;
    }

    /// Orden vigente y tiempo restante.
    fn protection(&self, now: Duration) -> Option<(u64, Duration)> {
        let (order, until) = self.armed?;
        let remaining = until.checked_sub(now).filter(|left| !left.is_zero())?;
        Some((order, remaining))
    }

    fn clean(&mut self, now: Duration) {
        self.people.retain(|_, track| {
            track.expire(now);
            !track.recent.is_empty()
        });
        self.seen.clean(now);
        self.quota.expire(now);
    }

    /// Busca lugar para otra persona. Con el canal lleno no recorre todo en cada mensaje.
    fn has_room(&mut self, now: Duration) -> bool {
        if self.people.len() < MAX_PEOPLE {
            return true;
        }
        if self
            .reclaimed
            .is_some_and(|at| now.saturating_sub(at) < RECLAIM)
        {
            return false;
        }
        self.reclaimed = Some(now);
        self.clean(now);
        self.people.len() < MAX_PEOPLE
    }
}

/// Lo que queda de un canal desactivado. Impide que un pedido viejo lo reactive y que un ciclo
/// de desactivar y proteger renueve las consultas o los intentos de borrado.
struct Closed {
    last_order: u64,
    quota: Quota,
    at: Duration,
}

/// Canales vigilados de una comunidad. `now` siempre proviene del mismo reloj monotónico.
pub struct Guard<C, U> {
    channels: HashMap<C, Channel<U>>,
    closed: HashMap<C, Closed>,
    /// Mayor orden de los canales que ya no están en `closed`. Una orden igual o anterior no
    /// puede abrir un canal. No indica a cuál correspondía.
    floor: u64,
}

impl<C, U> Default for Guard<C, U> {
    fn default() -> Self {
        Self {
            channels: HashMap::new(),
            closed: HashMap::new(),
            floor: 0,
        }
    }
}

impl<C: Copy + Eq + Hash, U: Copy + Eq + Hash> Guard<C, U> {
    /// Empieza a medir un canal o termina su protección. Conserva los recuentos.
    pub fn observe(&mut self, channel: C, order: u64, now: Duration) -> Result<(), Refusal> {
        if let Some(state) = self.channels.get_mut(&channel) {
            if order <= state.last_order {
                return Err(Refusal::Stale);
            }
            state.last_order = order;
            state.armed = None;
            return Ok(());
        }
        let barrier = self.closed.get(&channel).map(|closed| closed.last_order);
        if order <= barrier.unwrap_or(self.floor) {
            return Err(Refusal::Stale);
        }
        self.clean_closed(now);
        if self.occupied(channel) >= MAX_CHANNELS {
            let floor = &mut self.floor;
            self.channels.retain(|_, state| {
                let kept =
                    state.protection(now).is_some() || now.saturating_sub(state.active) < IDLE;
                if !kept {
                    *floor = (*floor).max(state.last_order);
                }
                kept
            });
        }
        if self.occupied(channel) >= MAX_CHANNELS {
            return Err(Refusal::Full);
        }
        let quota = self.closed.remove(&channel).map(|closed| closed.quota);
        let state = Channel::new(order, quota.unwrap_or_default(), now);
        self.channels.insert(channel, state);
        Ok(())
    }

    /// Lugares en uso por otros canales. Uno cerrado conserva el suyo mientras tenga consultas
    /// o intentos recientes, para que ni ellos ni la memoria puedan exceder el límite.
    fn occupied(&self, channel: C) -> usize {
        let pending = self
            .closed
            .iter()
            .filter(|(other, closed)| **other != channel && !closed.quota.is_empty());
        self.channels.len() + pending.count()
    }

    fn clean_closed(&mut self, now: Duration) {
        let floor = &mut self.floor;
        self.closed.retain(|_, closed| {
            closed.quota.expire(now);
            let kept = !closed.quota.is_empty() || now.saturating_sub(closed.at) < CLOSED_FOR;
            if !kept {
                *floor = (*floor).max(closed.last_order);
            }
            kept
        });
    }

    /// Conserva la barrera de órdenes aunque el canal pierda su lugar en `closed`.
    fn limit_closed(&mut self) {
        let idle = |closed: &Closed| closed.quota.is_empty();
        while self.closed.values().filter(|closed| idle(closed)).count() > MAX_CLOSED {
            let oldest = self
                .closed
                .iter()
                .filter(|(_, closed)| idle(closed))
                .min_by_key(|(_, closed)| closed.last_order)
                .map(|(channel, closed)| (*channel, closed.last_order));
            let Some((channel, order)) = oldest else {
                return;
            };
            self.closed.remove(&channel);
            self.floor = self.floor.max(order);
        }
    }

    /// Activa o renueva la protección. Solo alcanza a mensajes posteriores a la orden.
    pub fn protect(&mut self, channel: C, order: u64, now: Duration) -> Result<(), Refusal> {
        let state = self
            .channels
            .get_mut(&channel)
            .ok_or(Refusal::NotObserved)?;
        if order <= state.last_order {
            return Err(Refusal::Stale);
        }
        state.last_order = order;
        state.armed = Some((order, now.saturating_add(PROTECTION)));
        Ok(())
    }

    /// Deja de medir el canal y olvida sus personas y recuentos. Indica si estaba vigilado.
    /// También rechaza las órdenes anteriores que sigan en curso, aunque no lo estuviera.
    pub fn disable(&mut self, channel: C, order: u64, now: Duration) -> Result<bool, Refusal> {
        if order <= self.last_order(&channel) {
            return Err(Refusal::Stale);
        }
        Ok(self.close(channel, order, now))
    }

    /// El canal dejó de medirse por decisión de la administración. Rige aunque otra orden
    /// posterior se haya adelantado, y no revive la protección si vuelve a medirse.
    pub fn exclude(&mut self, channel: C, order: u64, now: Duration) {
        let order = order.max(self.last_order(&channel));
        self.close(channel, order, now);
    }

    fn last_order(&self, channel: &C) -> u64 {
        match (self.channels.get(channel), self.closed.get(channel)) {
            (Some(state), _) => state.last_order,
            (None, Some(closed)) => closed.last_order,
            (None, None) => self.floor,
        }
    }

    /// Indica si estaba vigilado. Conserva los cupos.
    fn close(&mut self, channel: C, order: u64, now: Duration) -> bool {
        self.clean_closed(now);
        let state = self.channels.remove(&channel);
        let watched = state.is_some();
        let previous = self.closed.remove(&channel);
        let mut closed = Closed {
            last_order: order,
            quota: state
                .map(|state| state.quota)
                .or(previous.map(|closed| closed.quota))
                .unwrap_or_default(),
            at: now,
        };
        closed.quota.expire(now);
        self.closed.insert(channel, closed);
        self.limit_closed();
        watched
    }

    /// Cambió el límite de un canal. Lo medido con el anterior no sirve para borrar, así que vuelve
    /// a observación. Indica si estaba vigilado.
    pub fn reconfigure(&mut self, channel: C, order: u64) -> Result<bool, Refusal> {
        let Some(state) = self.channels.get_mut(&channel) else {
            return Ok(false);
        };
        if order <= state.last_order {
            return Err(Refusal::Stale);
        }
        state.restart(order);
        Ok(true)
    }

    /// Lo mismo en todos los canales vigilados, incluidos los que recibieron una orden posterior.
    pub fn reconfigure_all(&mut self, order: u64) {
        for state in self.channels.values_mut() {
            state.restart(order.max(state.last_order));
        }
    }

    /// Canales vigilados, sin un orden definido.
    pub fn watched(&self) -> impl Iterator<Item = C> + '_ {
        self.channels.keys().copied()
    }

    pub fn watches(&self, channel: C) -> bool {
        self.channels.contains_key(&channel)
    }

    pub fn report(&self, channel: C, now: Duration) -> Option<Report> {
        let state = self.channels.get(&channel)?;
        let mode = match state.protection(now) {
            Some((_, remaining)) => Mode::Protecting { remaining },
            None => Mode::Observing,
        };
        Some(Report {
            mode,
            counts: state.counts,
        })
    }

    /// Personas medidas en un canal desde la última limpieza.
    pub fn people(&self, channel: C) -> usize {
        self.channels
            .get(&channel)
            .map_or(0, |state| state.people.len())
    }

    pub fn receive(
        &mut self,
        channel: C,
        person: U,
        arrival: Arrival,
        limit: Limit,
        now: Duration,
    ) -> Verdict<C> {
        let Some(state) = self.channels.get_mut(&channel) else {
            return Verdict::Ignored;
        };
        if state.seen.contains(arrival.sequence) {
            return Verdict::Ignored;
        }
        state.active = now;
        if !state.people.contains_key(&person) && !state.has_room(now) {
            add(&mut state.counts.unmeasured);
            return Verdict::Ignored;
        }
        let track = state.people.entry(person).or_default();
        track.limit = limit;
        track.expire(now);
        let excess = track.record(arrival, now);
        state.seen.insert(arrival.sequence, now);
        add(&mut state.counts.messages);
        if !excess {
            return Verdict::Counted;
        }
        add(&mut state.counts.excess);
        let Some((armed, _)) = state.protection(now) else {
            return Verdict::Excess;
        };
        if arrival.sequence <= armed {
            add(&mut state.counts.kept);
            return Verdict::Excess;
        }
        Verdict::Remove(Ticket { channel, armed })
    }

    /// Reserva una consulta de permisos. Con los intentos agotados no tendría utilidad.
    pub fn reserve_check(&mut self, ticket: &Ticket<C>, now: Duration) -> bool {
        self.valid_quota(ticket, now).is_some_and(|quota| {
            quota.expire(now);
            quota.attempts.len() < MAX_ATTEMPTS && reserve(&mut quota.checks, MAX_CHECKS, now)
        })
    }

    /// Reserva un intento de borrado si la protección sigue vigente. Usar justo antes de borrar,
    /// con los permisos ya comprobados. La reserva se conserva aunque el borrado falle.
    pub fn reserve_deletion(&mut self, ticket: &Ticket<C>, now: Duration) -> bool {
        self.valid_quota(ticket, now)
            .is_some_and(|quota| reserve(&mut quota.attempts, MAX_ATTEMPTS, now))
    }

    fn valid_quota(&mut self, ticket: &Ticket<C>, now: Duration) -> Option<&mut Quota> {
        if !self.is_valid(ticket, now) {
            return None;
        }
        let state = self.channels.get_mut(&ticket.channel)?;
        Some(&mut state.quota)
    }

    /// Comprueba que siga vigente la misma protección.
    pub fn is_valid(&self, ticket: &Ticket<C>, now: Duration) -> bool {
        self.channels
            .get(&ticket.channel)
            .and_then(|state| state.protection(now))
            .is_some_and(|(armed, _)| armed == ticket.armed)
    }

    /// Anota cómo terminó un intento. No afecta a un canal que se reinició mientras tanto.
    pub fn settle(&mut self, ticket: Ticket<C>, deleted: bool) {
        if let Some(state) = self.channels.get_mut(&ticket.channel)
            && state.created < ticket.armed
        {
            add(if deleted {
                &mut state.counts.deleted
            } else {
                &mut state.counts.kept
            });
        }
    }

    /// Olvida a quien se fue de la comunidad. Los números de sus mensajes quedan sin autor, para
    /// descartar repeticiones.
    pub fn forget(&mut self, person: U) {
        for state in self.channels.values_mut() {
            state.people.remove(&person);
        }
    }

    /// Retira los identificadores y los canales cerrados que vencieron.
    pub fn clean(&mut self, now: Duration) {
        for state in self.channels.values_mut() {
            state.clean(now);
        }
        self.clean_closed(now);
    }
}

/// Lo que habría pasado con mensajes ya enviados.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Simulation {
    pub messages: usize,
    pub excess: usize,
    /// Personas con al menos un exceso.
    pub people: usize,
}

/// Aplica un límite a mensajes ya enviados, en cualquier orden. No cambia ningún canal.
pub fn simulate<U: Copy + Eq + Hash>(mut sent: Vec<(U, Arrival)>, limit: Limit) -> Simulation {
    sent.sort_unstable_by_key(|(_, arrival)| arrival.sequence);
    sent.dedup_by_key(|(_, arrival)| arrival.sequence);
    let mut people: HashMap<U, (Track, bool)> = HashMap::new();
    let mut result = Simulation {
        messages: sent.len(),
        ..Simulation::default()
    };
    for (person, arrival) in sent {
        let (track, exceeded) = people.entry(person).or_default();
        track.limit = limit;
        track.expire(arrival.sent);
        if track.record(arrival, arrival.sent) {
            result.excess += 1;
            *exceeded = true;
        }
    }
    result.people = people.values().filter(|(_, exceeded)| *exceeded).count();
    result
}

/// Descarta las reservas que ya no cuentan.
fn expire(reservations: &mut VecDeque<Duration>, now: Duration) {
    while reservations
        .front()
        .is_some_and(|at| now.saturating_sub(*at) >= ATTEMPT_WINDOW)
    {
        reservations.pop_front();
    }
}

fn reserve(reservations: &mut VecDeque<Duration>, limit: usize, now: Duration) -> bool {
    expire(reservations, now);
    let allowed = reservations.len() < limit;
    if allowed {
        reservations.push_back(now);
    }
    allowed
}

fn add(count: &mut u64) {
    *count = count.saturating_add(1);
}
