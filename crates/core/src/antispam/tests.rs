// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

type Sample = Guard<u8, u32>;

const CHANNEL: u8 = 1;
const PERSON: u32 = 7;

fn ms(value: u64) -> Duration {
    Duration::from_millis(value)
}

fn observed() -> Sample {
    let mut guard = Sample::default();
    guard.observe(CHANNEL, 1, ms(0)).unwrap();
    guard
}

fn protected() -> Sample {
    let mut guard = observed();
    guard.protect(CHANNEL, 2, ms(0)).unwrap();
    guard
}

/// Un mensaje que llega en el momento en que se envió.
fn send(guard: &mut Sample, person: u32, sequence: u64, at: u64) -> Verdict<u8> {
    let sent = ms(at);
    guard.receive(
        CHANNEL,
        person,
        Arrival { sequence, sent },
        Limit::default(),
        ms(at),
    )
}

fn fill(guard: &mut Sample, person: u32, first: u64, at: u64) {
    for sequence in first..first + ALLOWED as u64 {
        assert_eq!(send(guard, person, sequence, at), Verdict::Counted);
    }
}

/// Recorre un borrado completo, con permisos favorables.
fn removes(guard: &mut Sample, sequence: u64, at: u64) -> bool {
    let Verdict::Remove(ticket) = send(guard, PERSON, sequence, at) else {
        return false;
    };
    let now = ms(at);
    let deleted = guard.reserve_check(&ticket, now) && guard.reserve_deletion(&ticket, now);
    guard.settle(ticket, deleted);
    deleted
}

/// Un exceso pendiente de consulta.
fn pending(guard: &mut Sample) -> Ticket<u8> {
    fill(guard, PERSON, 10, 0);
    match send(guard, PERSON, 18, 0) {
        Verdict::Remove(ticket) => ticket,
        other => panic!("{other:?}"),
    }
}

fn counts(guard: &Sample) -> Counts {
    guard.report(CHANNEL, ms(0)).unwrap().counts
}

#[test]
fn only_the_message_over_the_limit_can_be_removed() {
    let mut guard = protected();
    fill(&mut guard, PERSON, 10, 0);
    assert!(matches!(
        send(&mut guard, PERSON, 18, 9_999),
        Verdict::Remove(_)
    ));
    // Otra persona y otro canal tienen su propia cuenta.
    assert_eq!(send(&mut guard, 8, 19, 9_999), Verdict::Counted);
    guard.observe(2, 3, ms(9_999)).unwrap();
    let arrival = Arrival {
        sequence: 20,
        sent: ms(9_999),
    };
    assert_eq!(
        guard.receive(2, PERSON, arrival, Limit::default(), ms(9_999)),
        Verdict::Counted
    );
    assert_eq!(
        guard.receive(3, PERSON, arrival, Limit::default(), ms(9_999)),
        Verdict::Ignored
    );
}

#[test]
fn the_window_ends_at_exactly_ten_seconds_and_slides() {
    let mut guard = protected();
    fill(&mut guard, PERSON, 10, 0);
    assert_eq!(send(&mut guard, PERSON, 18, 10_000), Verdict::Counted);

    // Uno por segundo y medio nunca acumula más de ocho en diez segundos.
    let mut guard = protected();
    for step in 0..40 {
        let verdict = send(&mut guard, PERSON, 10 + step, step * 1_500);
        assert_eq!(verdict, Verdict::Counted);
    }
    // Una ráfaga sostenida sigue excedida aunque los primeros mensajes venzan.
    let mut guard = protected();
    for step in 0..40 {
        let verdict = send(&mut guard, PERSON, 10 + step, step * 1_000);
        assert_eq!(
            verdict != Verdict::Counted,
            step >= ALLOWED as u64,
            "{step}"
        );
    }
}

#[test]
fn repeated_and_late_messages_are_not_counted_twice() {
    let mut guard = protected();
    fill(&mut guard, PERSON, 10, 0);
    for sequence in 10..18 {
        assert_eq!(send(&mut guard, PERSON, sequence, 1), Verdict::Ignored);
    }
    assert!(matches!(
        send(&mut guard, PERSON, 18, 2),
        Verdict::Remove(_)
    ));
    // Ni el que se borró ni uno que ya salió de los últimos ocho.
    for sequence in [18, 10] {
        assert_eq!(send(&mut guard, PERSON, sequence, 3), Verdict::Ignored);
    }
    guard.clean(ms(20_000));
    for sequence in [10, 18] {
        assert_eq!(send(&mut guard, PERSON, sequence, 20_000), Verdict::Ignored);
    }
    assert_eq!(counts(&guard).messages, 9);
}

#[test]
fn messages_delivered_together_after_an_outage_are_not_a_burst() {
    let mut guard = protected();
    for step in 0..30 {
        let arrival = Arrival {
            sequence: 10 + step,
            sent: ms(step * 5_000),
        };
        let verdict = guard.receive(CHANNEL, PERSON, arrival, Limit::default(), ms(200_000));
        assert_eq!(verdict, Verdict::Counted);
    }
}

#[test]
fn observing_measures_without_removing() {
    let mut guard = observed();
    fill(&mut guard, PERSON, 10, 0);
    assert_eq!(send(&mut guard, PERSON, 18, 0), Verdict::Excess);
    let report = guard.report(CHANNEL, ms(0)).unwrap();
    assert_eq!(report.mode, Mode::Observing);
    assert_eq!((report.counts.messages, report.counts.excess), (9, 1));
    assert_eq!((report.counts.deleted, report.counts.kept), (0, 0));
}

#[test]
fn protection_needs_observation_and_ends_after_fifteen_minutes() {
    let mut guard = Sample::default();
    assert_eq!(guard.protect(CHANNEL, 1, ms(0)), Err(Refusal::NotObserved));
    assert!(guard.report(CHANNEL, ms(0)).is_none());
    guard.observe(CHANNEL, 2, ms(0)).unwrap();
    guard.protect(CHANNEL, 3, ms(0)).unwrap();

    let last = PROTECTION - ms(1);
    fill(&mut guard, PERSON, 10, 899_000);
    let Verdict::Remove(ticket) = send(&mut guard, PERSON, 18, 899_999) else {
        panic!("La protección seguía vigente");
    };
    assert!(guard.is_valid(&ticket, last));
    let mode = guard.report(CHANNEL, last).unwrap().mode;
    assert_eq!(mode, Mode::Protecting { remaining: ms(1) });
    assert!(!guard.is_valid(&ticket, PROTECTION));
    let mode = guard.report(CHANNEL, PROTECTION).unwrap().mode;
    assert_eq!(mode, Mode::Observing);
    assert_eq!(send(&mut guard, PERSON, 19, 900_000), Verdict::Excess);
}

#[test]
fn a_ticket_only_serves_the_protection_that_created_it() {
    let burst = |guard: &mut Sample| {
        fill(guard, PERSON, 10, 0);
        match send(guard, PERSON, 18, 0) {
            Verdict::Remove(ticket) => ticket,
            other => panic!("{other:?}"),
        }
    };
    let mut guard = protected();
    let ticket = burst(&mut guard);
    assert!(guard.is_valid(&ticket, ms(0)));
    guard.observe(CHANNEL, 20, ms(0)).unwrap();
    assert!(!guard.is_valid(&ticket, ms(0)));
    guard.protect(CHANNEL, 21, ms(0)).unwrap();
    assert!(!guard.is_valid(&ticket, ms(0)));
    guard.settle(ticket, true);
    assert_eq!(counts(&guard).deleted, 1);

    let mut guard = protected();
    let ticket = burst(&mut guard);
    assert_eq!(guard.disable(CHANNEL, 19, ms(0)), Ok(true));
    assert!(!guard.is_valid(&ticket, ms(0)));
    guard.observe(CHANNEL, 20, ms(0)).unwrap();
    guard.settle(ticket, true);
    assert_eq!(counts(&guard), Counts::default());
}

#[test]
fn an_old_or_repeated_order_does_not_change_anything() {
    let mut guard = protected();
    assert_eq!(guard.protect(CHANNEL, 2, ms(500)), Err(Refusal::Stale));
    assert_eq!(guard.observe(CHANNEL, 1, ms(500)), Err(Refusal::Stale));
    let mode = guard.report(CHANNEL, ms(500)).unwrap().mode;
    let remaining = PROTECTION - ms(500);
    assert_eq!(mode, Mode::Protecting { remaining });
    // Una protección demorada no revierte la decisión posterior de solo observar.
    guard.observe(CHANNEL, 9, ms(500)).unwrap();
    assert_eq!(guard.protect(CHANNEL, 8, ms(500)), Err(Refusal::Stale));
}

#[test]
fn messages_sent_before_the_protection_are_kept() {
    let mut guard = observed();
    guard.protect(CHANNEL, 50, ms(0)).unwrap();
    fill(&mut guard, PERSON, 10, 0);
    assert_eq!(send(&mut guard, PERSON, 49, 0), Verdict::Excess);
    assert_eq!(counts(&guard).kept, 1);
    assert!(matches!(
        send(&mut guard, PERSON, 51, 0),
        Verdict::Remove(_)
    ));
}

#[test]
fn attempts_are_limited_per_channel_and_recover() {
    let mut guard = protected();
    fill(&mut guard, PERSON, 10, 0);
    let mut removals = 0;
    for sequence in 18..100 {
        removals += usize::from(removes(&mut guard, sequence, 0));
    }
    assert_eq!(removals, MAX_ATTEMPTS);
    assert_eq!(counts(&guard).kept, 82 - MAX_ATTEMPTS as u64);
    fill(&mut guard, PERSON, 100, 60_000);
    assert!(removes(&mut guard, 108, 60_000));
}

#[test]
fn a_crowd_does_not_grow_the_memory_or_lose_whoever_was_measured() {
    let mut guard = protected();
    let mut sequence = 10;
    for person in 0..MAX_PEOPLE as u32 + 50 {
        send(&mut guard, person, sequence, 0);
        sequence += 1;
    }
    assert_eq!(guard.channels[&CHANNEL].people.len(), MAX_PEOPLE);
    assert_eq!(counts(&guard).unmeasured, 50);
    // Al vencer los primeros hay lugar, sin esperar la limpieza periódica.
    assert_eq!(send(&mut guard, 9_999, sequence, 10_000), Verdict::Counted);
    assert_eq!(guard.channels[&CHANNEL].people.len(), 1);
    for _ in 0..1_000 {
        sequence += 1;
        send(&mut guard, 9_999, sequence, 10_000);
    }
    let track = &guard.channels[&CHANNEL].people[&9_999];
    assert_eq!(track.recent.len(), 2 * ALLOWED);
}

#[test]
fn channels_are_limited_and_only_idle_ones_give_up_their_place() {
    let mut guard = Sample::default();
    for channel in 0..MAX_CHANNELS as u8 {
        guard.observe(channel, 1, ms(0)).unwrap();
    }
    let later = IDLE - ms(1);
    assert_eq!(guard.observe(200, 1, later), Err(Refusal::Full));
    let arrival = Arrival {
        sequence: 5,
        sent: later,
    };
    guard.receive(3, PERSON, arrival, Limit::default(), later);
    guard.protect(4, 2, later).unwrap();
    guard.observe(200, 3, IDLE).unwrap();
    let mut kept: Vec<_> = guard.channels.keys().copied().collect();
    kept.sort_unstable();
    assert_eq!(kept, [3, 4, 200]);
    // Una orden repetida no recupera un canal que cedió su lugar.
    assert_eq!(guard.observe(0, 1, IDLE), Err(Refusal::Stale));
}

#[test]
fn identities_are_forgotten_on_departure_and_cleanup() {
    let mut guard = protected();
    fill(&mut guard, PERSON, 10, 0);
    send(&mut guard, 8, 20, 5_000);
    guard.forget(PERSON);
    assert!(!guard.channels[&CHANNEL].people.contains_key(&PERSON));
    guard.clean(ms(14_999));
    assert_eq!(guard.channels[&CHANNEL].people.len(), 1);
    guard.clean(ms(15_000));
    assert!(guard.channels[&CHANNEL].people.is_empty());
    assert_eq!(counts(&guard).messages, 9);
}

fn deliver(guard: &mut Sample, sequence: u64, sent: u64, received: u64) -> Verdict<u8> {
    let sent = ms(sent);
    let arrival = Arrival { sequence, sent };
    guard.receive(CHANNEL, PERSON, arrival, Limit::default(), ms(received))
}

#[test]
fn later_messages_do_not_condemn_an_earlier_one() {
    // El último en llegar es el primero que se envió, con otra hora o en el mismo instante.
    for step in [10, 0] {
        let mut guard = protected();
        for sequence in 11..=18 {
            let verdict = deliver(&mut guard, sequence, sequence * step, 1_000);
            assert_eq!(verdict, Verdict::Counted);
        }
        let late = deliver(&mut guard, 10, 10 * step, 1_000);
        assert_eq!(late, Verdict::Counted);
        // El siguiente sí tiene ocho anteriores.
        let next = deliver(&mut guard, 19, 19 * step, 1_000);
        assert!(matches!(next, Verdict::Remove(_)));
    }
}

#[test]
fn in_any_order_only_messages_with_eight_earlier_ones_can_be_removed() {
    let orders: [Vec<u64>; 4] = [
        (10..26).collect(),
        (10..26).rev().collect(),
        // De a pares invertidos, y primero los pares.
        (10..26).map(|n| n ^ 1).collect(),
        (10..26).step_by(2).chain((11..26).step_by(2)).collect(),
    ];
    for order in orders {
        let mut guard = protected();
        for (index, sequence) in order.iter().enumerate() {
            let earlier = order[..index].iter().filter(|n| *n < sequence).count();
            let removed = matches!(
                deliver(&mut guard, *sequence, 500, 1_000),
                Verdict::Remove(_)
            );
            assert_eq!(removed, earlier >= ALLOWED, "{order:?}: {sequence}");
        }
    }
}

#[test]
fn the_earlier_messages_must_belong_to_the_previous_ten_seconds() {
    for (sent, removed) in [(9_999, true), (10_000, false)] {
        let mut guard = protected();
        for sequence in 10..18 {
            deliver(&mut guard, sequence, 0, 9_000);
        }
        let verdict = deliver(&mut guard, 18, sent, 10_000);
        assert_eq!(matches!(verdict, Verdict::Remove(_)), removed);
    }
    // Una hora anterior a la de los demás es contradictoria. No alcanza para borrar.
    let mut guard = protected();
    for sequence in 10..18 {
        deliver(&mut guard, sequence, 5_000, 5_000);
    }
    assert_eq!(deliver(&mut guard, 18, 4_999, 5_000), Verdict::Counted);
}

#[test]
fn old_orders_cannot_undo_a_deactivation() {
    let mut guard = protected();
    assert_eq!(guard.disable(CHANNEL, 5, ms(0)), Ok(true));
    let retry = |guard: &mut Sample, now: Duration| {
        for order in 1..=5 {
            assert_eq!(guard.observe(CHANNEL, order, now), Err(Refusal::Stale));
            let refused = guard.protect(CHANNEL, order, now);
            assert_eq!(refused, Err(Refusal::NotObserved));
            assert_eq!(guard.disable(CHANNEL, order, now), Err(Refusal::Stale));
        }
        assert!(!guard.watches(CHANNEL));
    };
    retry(&mut guard, ms(0));
    // Tampoco cuando el canal cerrado ya no se recuerda.
    guard.clean(CLOSED_FOR);
    assert!(guard.closed.is_empty());
    retry(&mut guard, CLOSED_FOR);
    guard.observe(CHANNEL, 6, CLOSED_FOR).unwrap();

    // Desactivar un canal inactivo detiene la observación que todavía estaba en consulta.
    let mut guard = Sample::default();
    assert_eq!(guard.disable(CHANNEL, 2, ms(0)), Ok(false));
    assert_eq!(guard.observe(CHANNEL, 1, ms(0)), Err(Refusal::Stale));
    guard.observe(2, 1, ms(0)).unwrap();
}

#[test]
fn an_old_deactivation_does_not_cancel_a_later_protection() {
    let mut guard = observed();
    guard.protect(CHANNEL, 5, ms(0)).unwrap();
    for order in [3, 5] {
        assert_eq!(guard.disable(CHANNEL, order, ms(0)), Err(Refusal::Stale));
    }
    let mode = guard.report(CHANNEL, ms(0)).unwrap().mode;
    let remaining = PROTECTION;
    assert_eq!(mode, Mode::Protecting { remaining });
    // Ni la repetida después de volver a empezar.
    assert_eq!(guard.disable(CHANNEL, 6, ms(0)), Ok(true));
    guard.observe(CHANNEL, 7, ms(0)).unwrap();
    assert_eq!(guard.disable(CHANNEL, 6, ms(0)), Err(Refusal::Stale));
    assert!(guard.watches(CHANNEL));
}

/// Reinicia el canal y devuelve cuántos borrados admite una ráfaga nueva.
fn restarted(guard: &mut Sample, order: u64, at: u64) -> usize {
    guard.disable(CHANNEL, order, ms(at)).unwrap();
    guard.observe(CHANNEL, order + 1, ms(at)).unwrap();
    guard.protect(CHANNEL, order + 2, ms(at)).unwrap();
    assert_eq!(counts(guard), Counts::default());
    burst(guard, order + 10, at)
}

fn burst(guard: &mut Sample, first: u64, at: u64) -> usize {
    (first..first + 60)
        .filter(|sequence| removes(guard, *sequence, at))
        .count()
}

#[test]
fn restarting_a_channel_does_not_renew_its_attempts() {
    let mut guard = protected();
    assert_eq!(burst(&mut guard, 10, 0), MAX_ATTEMPTS);
    assert_eq!(restarted(&mut guard, 100, 1_000), 0);
    // Desactivar dos veces, o limpiar mientras está cerrado, tampoco los renueva.
    guard.disable(CHANNEL, 200, ms(2_000)).unwrap();
    guard.clean(ms(59_000));
    assert_eq!(restarted(&mut guard, 300, 59_999), 0);
    assert_eq!(restarted(&mut guard, 400, 60_000), MAX_ATTEMPTS);
}

#[test]
fn closed_channels_keep_neither_people_nor_counts_and_are_limited() {
    let mut guard = Sample::default();
    for channel in 0..200 {
        let order = 10 + u64::from(channel);
        assert_eq!(guard.disable(channel, order, ms(0)), Ok(false));
    }
    assert!(guard.channels.is_empty());
    assert_eq!(guard.closed.len(), MAX_CLOSED);
    // La barrera sigue para los que ya no se recuerdan. Una orden nueva se admite.
    assert_eq!(guard.observe(0, 10, ms(0)), Err(Refusal::Stale));
    guard.observe(0, 1_000, ms(0)).unwrap();
}

#[test]
fn a_closed_channel_with_recent_attempts_keeps_its_place() {
    let mut guard = Sample::default();
    let mut order = 0;
    let mut next = || {
        order += 100;
        order
    };
    for channel in 0..MAX_CHANNELS as u8 {
        guard.observe(channel, next(), ms(0)).unwrap();
        let armed = next();
        guard.protect(channel, armed, ms(0)).unwrap();
        for sequence in armed + 1..armed + 10 {
            let sent = ms(0);
            let arrival = Arrival { sequence, sent };
            if let Verdict::Remove(ticket) =
                guard.receive(channel, PERSON, arrival, Limit::default(), sent)
            {
                // Alcanza con una consulta, aunque no se haya intentado borrar.
                assert!(guard.reserve_check(&ticket, sent));
            }
        }
        guard.disable(channel, next(), ms(0)).unwrap();
    }
    // Más canales cerrados sin intentos no desplazan a los que sí tienen.
    for channel in 100..150 {
        guard.disable(channel, next(), ms(0)).unwrap();
    }
    assert_eq!(guard.closed.len(), MAX_CHANNELS + MAX_CLOSED);
    assert_eq!(guard.observe(200, next(), ms(59_999)), Err(Refusal::Full));
    // El propio canal puede volver a su lugar.
    guard.observe(0, next(), ms(59_999)).unwrap();
    guard.observe(200, next(), ms(60_000)).unwrap();
}

#[test]
fn a_departure_does_not_hide_earlier_messages_from_others() {
    let mut guard = protected();
    assert_eq!(send(&mut guard, PERSON, 1_000, 0), Verdict::Counted);
    guard.forget(PERSON);
    // Se envió antes y llegó después.
    assert_eq!(send(&mut guard, 8, 900, 0), Verdict::Counted);
    // Repetir un mensaje ya contado no vuelve a sumar ni a registrar a quien salió.
    assert_eq!(send(&mut guard, PERSON, 1_000, 1), Verdict::Ignored);
    assert_eq!(send(&mut guard, 8, 900, 1), Verdict::Ignored);
    assert!(!guard.channels[&CHANNEL].people.contains_key(&PERSON));
    assert_eq!(counts(&guard).messages, 2);
}

#[test]
fn cleaning_does_not_hide_earlier_messages_from_others() {
    let mut guard = protected();
    send(&mut guard, PERSON, 1_000, 0);
    guard.clean(ms(20_000));
    assert!(guard.channels[&CHANNEL].people.is_empty());
    assert_eq!(send(&mut guard, 8, 900, 20_000), Verdict::Counted);
    assert_eq!(send(&mut guard, PERSON, 1_000, 20_000), Verdict::Ignored);
}

#[test]
fn checks_and_deletions_have_separate_limits() {
    let mut guard = protected();
    let ticket = pending(&mut guard);
    for _ in 0..MAX_CHECKS {
        assert!(guard.reserve_check(&ticket, ms(0)));
    }
    assert!(!guard.reserve_check(&ticket, ms(59_999)));
    // Las consultas no gastan intentos.
    for _ in 0..MAX_ATTEMPTS {
        assert!(guard.reserve_deletion(&ticket, ms(0)));
    }
    assert!(!guard.reserve_deletion(&ticket, ms(59_999)));
    assert!(guard.reserve_check(&ticket, ms(60_000)));
    assert!(guard.reserve_deletion(&ticket, ms(60_000)));

    // Sin intentos disponibles no se gasta una consulta.
    let mut guard = protected();
    let ticket = pending(&mut guard);
    for _ in 0..MAX_ATTEMPTS {
        guard.reserve_deletion(&ticket, ms(0));
    }
    assert!(!guard.reserve_check(&ticket, ms(0)));
    assert!(guard.channels[&CHANNEL].quota.checks.is_empty());
}

#[test]
fn restarting_a_channel_does_not_renew_its_checks() {
    let mut guard = protected();
    let ticket = pending(&mut guard);
    for _ in 0..MAX_CHECKS {
        assert!(guard.reserve_check(&ticket, ms(0)));
    }
    assert_eq!(restarted(&mut guard, 100, 1_000), 0);
    // La consulta de una protección anterior no reserva nada en la nueva.
    assert!(!guard.reserve_check(&ticket, ms(60_000)));
    assert!(!guard.reserve_deletion(&ticket, ms(60_000)));
    assert_eq!(restarted(&mut guard, 200, 60_000), MAX_ATTEMPTS);
}

#[test]
fn an_expired_protection_reserves_nothing() {
    let mut guard = protected();
    let ticket = pending(&mut guard);
    assert!(!guard.reserve_check(&ticket, PROTECTION));
    assert!(!guard.reserve_deletion(&ticket, PROTECTION));
    assert!(guard.channels[&CHANNEL].quota.is_empty());
}

#[test]
fn counted_messages_are_remembered_without_people_and_within_a_limit() {
    let mut guard = observed();
    send(&mut guard, PERSON, 1_000, 0);
    guard.forget(PERSON);
    guard.clean(SEEN_FOR - ms(1));
    assert_eq!(send(&mut guard, 8, 900, 59_999), Verdict::Counted);
    // Después solo queda un número. Lo anterior a él se descarta, por si es una repetición.
    guard.clean(SEEN_FOR);
    for sequence in [1_000, 950, 900] {
        assert_eq!(send(&mut guard, 8, sequence, 60_000), Verdict::Ignored);
    }
    assert_eq!(send(&mut guard, 8, 1_001, 60_000), Verdict::Counted);

    let mut guard = observed();
    let total = MAX_SEEN as u64 + 10;
    for sequence in 100..100 + total {
        send(&mut guard, sequence as u32 % 5, sequence, 0);
    }
    let seen = &guard.channels[&CHANNEL].seen;
    assert_eq!((seen.recent.len(), seen.floor), (MAX_SEEN, 109));
    for sequence in [100, 109, 110, 99 + total] {
        assert_eq!(send(&mut guard, 9, sequence, 0), Verdict::Ignored);
    }
}

fn limit(messages: u8, seconds: u8) -> Limit {
    Limit::new(messages, seconds).unwrap()
}

#[test]
fn a_limit_stays_within_its_margins_and_starts_with_the_known_values() {
    assert_eq!(Limit::default(), limit(8, 10));
    assert_eq!(
        (usize::from(Limit::default().messages()), WINDOW),
        (ALLOWED, Limit::default().window())
    );
    for (messages, seconds) in [(2, 10), (21, 10), (8, 4), (8, 61), (0, 0)] {
        assert_eq!(Limit::new(messages, seconds), None);
    }
    // Una repetición se reconoce durante toda la ventana más larga.
    assert!(Duration::from_secs((*SECONDS.end()).into()) <= SEEN_FOR);
}

#[test]
fn each_channel_uses_its_own_limit() {
    for (messages, seconds) in [(3, 5), (20, 60)] {
        let own = limit(messages, seconds);
        let mut guard = protected();
        let mut send = |sequence: u64, at: u64| {
            let sent = ms(at);
            let arrival = Arrival { sequence, sent };
            guard.receive(CHANNEL, PERSON, arrival, own, ms(at))
        };
        let last = 10 + u64::from(messages);
        for sequence in 10..last {
            assert_eq!(send(sequence, 0), Verdict::Counted);
        }
        let end = u64::from(seconds) * 1000;
        assert!(matches!(send(last, end - 1), Verdict::Remove(_)));
        // Solo queda en la ventana el que se acaba de medir.
        assert_eq!(send(last + 1, end), Verdict::Counted);
    }
}

#[test]
fn a_new_limit_returns_to_observation_and_keeps_the_quotas() {
    let mut guard = protected();
    let ticket = pending(&mut guard);
    for _ in 0..MAX_ATTEMPTS {
        assert!(guard.reserve_check(&ticket, ms(0)));
        assert!(guard.reserve_deletion(&ticket, ms(0)));
    }
    assert_eq!(guard.reconfigure(CHANNEL, 2), Err(Refusal::Stale));
    assert!(guard.is_valid(&ticket, ms(0)));
    assert_eq!(guard.reconfigure(CHANNEL, 50), Ok(true));
    assert!(!guard.is_valid(&ticket, ms(0)));
    guard.settle(ticket, true);
    let report = guard.report(CHANNEL, ms(0)).unwrap();
    assert_eq!(
        (report.mode, report.counts),
        (Mode::Observing, Counts::default())
    );
    assert_eq!(guard.people(CHANNEL), 0);
    // Un mensaje ya contado sigue sin contarse dos veces.
    assert_eq!(send(&mut guard, PERSON, 18, 0), Verdict::Ignored);
    guard.protect(CHANNEL, 51, ms(0)).unwrap();
    fill(&mut guard, PERSON, 100, 0);
    let Verdict::Remove(ticket) = send(&mut guard, PERSON, 108, 0) else {
        panic!("Se esperaba un exceso");
    };
    assert!(!guard.reserve_check(&ticket, ms(0)));
    assert!(!guard.reserve_deletion(&ticket, ms(0)));
    assert_eq!(guard.reconfigure(9, 60), Ok(false));
}

#[test]
fn a_general_change_also_reaches_channels_with_a_later_order() {
    let mut guard = protected();
    guard.observe(2, 3, ms(0)).unwrap();
    guard.protect(2, 80, ms(0)).unwrap();
    guard.reconfigure_all(50);
    let mut watched: Vec<_> = guard.watched().collect();
    watched.sort_unstable();
    assert_eq!(watched, [CHANNEL, 2]);
    for channel in watched {
        assert_eq!(guard.report(channel, ms(0)).unwrap().mode, Mode::Observing);
    }
    assert_eq!(guard.protect(CHANNEL, 50, ms(0)), Err(Refusal::Stale));
    assert_eq!(guard.protect(2, 80, ms(0)), Err(Refusal::Stale));
    assert_eq!(guard.protect(2, 81, ms(0)), Ok(()));
}

#[test]
fn a_simulation_counts_like_the_guard_and_ignores_the_order() {
    let mut sent = Vec::new();
    let mut guard = observed();
    for step in 0..40_u64 {
        let person = (step % 3) as u32;
        // La persona 0 escribe mucho más seguido que las otras.
        let at = if person == 0 { step * 300 } else { step * 4000 };
        sent.push((person, at));
    }
    sent.sort_by_key(|(_, at)| *at);
    let sent: Vec<_> = sent
        .into_iter()
        .zip(10..)
        .map(|((person, at), sequence)| {
            let sent = ms(at);
            (person, Arrival { sequence, sent })
        })
        .collect();
    for (person, arrival) in &sent {
        guard.receive(CHANNEL, *person, *arrival, Limit::default(), arrival.sent);
    }
    let expected = simulate(sent.clone(), Limit::default());
    assert_eq!(expected.excess as u64, counts(&guard).excess);
    assert!(expected.excess > 0);
    assert_eq!((expected.messages, expected.people), (40, 1));
    let mut mixed: Vec<_> = sent.iter().rev().copied().collect();
    mixed.push(sent[3]);
    assert_eq!(simulate(mixed, Limit::default()), expected);
    assert_eq!(
        simulate(Vec::<(u32, _)>::new(), Limit::default()),
        Simulation::default()
    );
}
