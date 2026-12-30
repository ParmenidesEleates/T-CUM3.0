// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

type Book = Ledger<u32, u32>;

const START: Duration = Duration::from_secs(100);
const INSTANT: Duration = Duration::from_nanos(1);

fn add(book: &mut Book, now: Duration, id: u32, user: u32) -> Result<usize, Error> {
    let ticket = book.begin(user)?;
    book.commit(now, ticket, id, Reason::Spam)
}

fn ids(book: &mut Book, now: Duration, user: u32) -> Vec<u32> {
    book.list(now, user).iter().map(|w| w.id).collect()
}

#[test]
fn a_warning_lasts_exactly_one_day() {
    let mut book = Book::default();
    assert_eq!(add(&mut book, START, 1, 7), Ok(1));
    let half = LIFETIME / 2;
    let expected = Warning {
        id: 1,
        reason: Reason::Spam,
        remaining: half,
    };
    assert_eq!(book.list(START + half, 7), [expected]);
    let last = book.list(START + LIFETIME - INSTANT, 7);
    assert_eq!(last[0].remaining, INSTANT);
    assert!(book.list(START + LIFETIME, 7).is_empty());
    assert!(book.active.is_empty());
}

#[test]
fn an_expired_warning_cannot_be_retired_and_frees_its_place() {
    let mut book = Book::default();
    for id in 0..5 {
        assert_eq!(add(&mut book, START, id, 7), Ok(id as usize + 1));
    }
    let before = START + LIFETIME - INSTANT;
    assert_eq!(add(&mut book, before, 10, 7), Err(Error::PersonFull));
    let after = START + LIFETIME;
    assert_eq!(book.retire(after, 7, 0), Err(Error::NotFound));
    assert_eq!(add(&mut book, after, 11, 7), Ok(1));
}

#[test]
fn the_limit_per_person_does_not_affect_others() {
    let mut book = Book::default();
    for id in 0..5 {
        add(&mut book, START, id, 7).unwrap();
    }
    assert_eq!(add(&mut book, START, 5, 7), Err(Error::PersonFull));
    assert_eq!(ids(&mut book, START, 7), [0, 1, 2, 3, 4]);
    assert!(book.pending.is_empty());
    assert_eq!(add(&mut book, START, 6, 8), Ok(1));
    book.retire(START, 7, 2).unwrap();
    // El pedido rechazado se recuerda. Hace falta otro para ocupar la plaza libre.
    let last = START + REPLAY_WINDOW - INSTANT;
    assert_eq!(add(&mut book, last, 5, 7), Err(Error::Duplicate));
    assert_eq!(ids(&mut book, last, 7), [0, 1, 3, 4]);
    assert_eq!(add(&mut book, last, 7, 7), Ok(5));
    book.retire(last, 7, 7).unwrap();
    assert_eq!(add(&mut book, START + REPLAY_WINDOW, 5, 7), Ok(5));
}

#[test]
fn the_instance_never_exceeds_its_limit() {
    let mut book = Book::default();
    let total = u32::try_from(MAX_ACTIVE).unwrap();
    // Con una sola plaza libre, dos pedidos simultáneos no pueden ocuparla.
    for id in 0..total - 1 {
        add(&mut book, START, id, id / 5).unwrap();
    }
    let first = book.begin(9000).unwrap();
    let second = book.begin(9001).unwrap();
    assert_eq!(book.commit(START, first, 5000, Reason::Other), Ok(1));
    let refused = book.commit(START, second, 5001, Reason::Other);
    assert_eq!(refused, Err(Error::Full));
    assert_eq!(book.active.len(), MAX_ACTIVE);
    book.depart(9000);
    let last = START + REPLAY_WINDOW - INSTANT;
    assert_eq!(add(&mut book, last, 5001, 9001), Err(Error::Duplicate));
    assert_eq!(book.active.len(), MAX_ACTIVE - 1);
    assert_eq!(add(&mut book, last, 5002, 9001), Ok(1));
    book.depart(9001);
    let after = START + REPLAY_WINDOW;
    assert_eq!(add(&mut book, after, 5001, 9001), Ok(1));
}

#[test]
fn reservations_are_bounded() {
    let mut book = Book::default();
    let tickets: Vec<_> = (0..MAX_PENDING).map(|_| book.begin(1).unwrap()).collect();
    assert_eq!(book.begin(2), Err(Error::Busy));
    book.cancel(tickets[0]);
    assert!(book.begin(2).is_ok());
    assert_eq!(book.pending.len(), MAX_PENDING);
}

#[test]
fn a_repeated_request_never_adds_twice() {
    let mut book = Book::default();
    // La reserva no avisa que el pedido se repite. Lo nota la evaluación.
    let first = book.begin(7).unwrap();
    let second = book.begin(7).unwrap();
    assert_eq!(book.commit(START, second, 1, Reason::Insults), Ok(1));
    let repeated = book.commit(START, first, 1, Reason::Insults);
    assert_eq!(repeated, Err(Error::Duplicate));
    assert_eq!(add(&mut book, START, 1, 7), Err(Error::Duplicate));
    book.retire(START, 7, 1).unwrap();
    // Se recuerda después del retiro, también si apunta a otra persona.
    let last = START + REPLAY_WINDOW - INSTANT;
    assert_eq!(add(&mut book, last, 1, 7), Err(Error::Duplicate));
    assert_eq!(add(&mut book, last, 1, 8), Err(Error::Duplicate));
    assert!(book.active.is_empty());
    book.expire(START + REPLAY_WINDOW);
    assert!(book.remembered.is_empty());
}

#[test]
fn an_active_warning_is_recognized_after_the_replay_window() {
    let mut book = Book::default();
    add(&mut book, START, 1, 7).unwrap();
    let later = START + REPLAY_WINDOW * 2;
    assert_eq!(add(&mut book, later, 1, 7), Err(Error::Duplicate));
}

#[test]
fn remembered_requests_are_bounded_without_forgetting_any() {
    let mut book = Book::default();
    let total = u32::try_from(MAX_REMEMBERED).unwrap();
    for id in 0..total {
        add(&mut book, START, id, 7).unwrap();
        book.retire(START, 7, id).unwrap();
    }
    assert_eq!(add(&mut book, START, total, 7), Err(Error::Saturated));
    assert!(book.active.is_empty());
    assert_eq!(add(&mut book, START, 0, 7), Err(Error::Duplicate));
    assert_eq!(book.remembered.len(), MAX_REMEMBERED);
    assert_eq!(add(&mut book, START + REPLAY_WINDOW, total, 7), Ok(1));
}

#[test]
fn only_the_named_recipient_loses_the_warning() {
    let mut book = Book::default();
    add(&mut book, START, 1, 7).unwrap();
    add(&mut book, START, 2, 8).unwrap();
    assert_eq!(book.retire(START, 7, 2), Err(Error::NotFound));
    assert_eq!(book.retire(START, 7, 3), Err(Error::NotFound));
    assert_eq!(ids(&mut book, START, 8), [2]);
    assert_eq!(book.retire(START, 8, 2), Ok(()));
    assert_eq!(book.retire(START, 8, 2), Err(Error::NotFound));
    assert_eq!(ids(&mut book, START, 7), [1]);
}

#[test]
fn leaving_erases_the_person_and_cancels_requests_in_progress() {
    let mut book = Book::default();
    add(&mut book, START, 1, 7).unwrap();
    add(&mut book, START, 2, 8).unwrap();
    let leaving = book.begin(7).unwrap();
    let staying = book.begin(8).unwrap();
    book.depart(7);
    assert_eq!(
        book.commit(START, leaving, 3, Reason::Harassment),
        Err(Error::Departed)
    );
    assert!(ids(&mut book, START, 7).is_empty());
    assert_eq!(book.commit(START, staying, 4, Reason::Harassment), Ok(2));
    // Volver a entrar no recupera nada, y tampoco se puede repetir el pedido anterior.
    assert_eq!(add(&mut book, START, 1, 7), Err(Error::Duplicate));
    assert!(ids(&mut book, START, 7).is_empty());
}

#[test]
fn a_cancelled_request_has_no_effect_and_can_be_retried() {
    let mut book = Book::default();
    let ticket = book.begin(7).unwrap();
    book.cancel(ticket);
    assert!(book.pending.is_empty() && book.remembered.is_empty());
    assert!(ids(&mut book, START, 7).is_empty());
    assert_eq!(add(&mut book, START, 1, 7), Ok(1));
    book.cancel(ticket);
    assert_eq!(ids(&mut book, START, 7), [1]);
}

#[test]
fn a_clock_that_goes_back_does_not_erase_or_extend() {
    let mut book = Book::default();
    add(&mut book, START, 1, 7).unwrap();
    let shown = book.list(Duration::ZERO, 7);
    assert_eq!(shown[0].remaining, LIFETIME);
    assert!(book.list(START + LIFETIME, 7).is_empty());
}

#[test]
fn requests_refused_by_a_limit_also_fill_the_bounded_memory() {
    let mut book = Book::default();
    for id in 0..5 {
        add(&mut book, START, id, 7).unwrap();
    }
    let total = u32::try_from(MAX_REMEMBERED).unwrap();
    for id in 5..total {
        assert_eq!(add(&mut book, START, id, 7), Err(Error::PersonFull));
    }
    // Con la memoria llena no se evalúa nada nuevo ni se olvida lo anterior.
    assert_eq!(add(&mut book, START, total, 8), Err(Error::Saturated));
    assert_eq!(add(&mut book, START, 5, 8), Err(Error::Duplicate));
    assert_eq!(book.remembered.len(), MAX_REMEMBERED);
    assert_eq!(ids(&mut book, START, 7), [0, 1, 2, 3, 4]);
    // El pedido saturado no se pudo recordar. Se acepta cuando vuelve a haber lugar.
    assert_eq!(add(&mut book, START + REPLAY_WINDOW, total, 8), Ok(1));
}
