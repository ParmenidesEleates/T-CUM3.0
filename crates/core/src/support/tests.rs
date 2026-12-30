// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use Actor::{Member, Staff};
use Request::*;

type Book = Desk<u32, u32>;

fn active() -> Book {
    let mut desk = Book::default();
    assert!(matches!(
        desk.execute(Staff, 1, 1, Enable(true)),
        Ok(Response::Enabled(true))
    ));
    desk
}

fn open(desk: &mut Book, owner: u32, id: u32) {
    assert!(
        matches!(desk.execute(Member(owner), id, 10, Open(" Ayuda ".into())), Ok(Response::Opened(n)) if n==id)
    );
}

fn reply(id: u32) -> Request<u32> {
    Reply {
        id,
        text: "Respuesta".into(),
    }
}

fn remove(id: u32) -> Request<u32> {
    Delete {
        id,
        confirmed: true,
    }
}

#[test]
fn reads_share_the_snapshot_and_a_failed_commit_can_be_discarded() {
    let mut current = active();
    open(&mut current, 7, 43);
    let mut next = current.clone();
    let read = Read { id: 43, page: None };
    assert!(next.execute(Member(7), 44, 11, read).is_ok());
    assert!(next.execute(Staff, 45, 11, List(1)).is_ok());
    assert!(!next.depart(8));
    assert_eq!(next.cases().as_ptr(), current.cases().as_ptr());
    assert!(next.execute(Staff, 46, 11, reply(43)).is_ok());
    assert_eq!(current.cases()[0].notes.len(), 1);
    assert_eq!(next.cases()[0].notes.len(), 2);
    let mut expired = current.clone();
    assert!(expired.expire(10 + RETENTION_SECONDS));
    assert!(expired.cases().is_empty());
    assert_eq!(current.cases().len(), 1);
}

#[test]
fn only_staff_can_opt_in_and_only_the_owner_can_erase() {
    let mut desk = Book::default();
    let owner = Member(1);
    assert_eq!(
        desk.execute(owner, 1, 1, Enable(true)).err(),
        Some(Error::Forbidden)
    );
    assert_eq!(
        desk.execute(owner, 2, 1, Open("hola".into())).err(),
        Some(Error::Disabled)
    );
    assert!(desk.execute(Staff, 3, 2, Enable(true)).is_ok());
    open(&mut desk, 1, 4);
    assert_eq!(
        desk.execute(Staff, 5, 11, remove(4)).err(),
        Some(Error::Forbidden)
    );
    assert_eq!(
        desk.execute(
            owner,
            6,
            11,
            Delete {
                id: 4,
                confirmed: false
            }
        )
        .err(),
        Some(Error::Unconfirmed)
    );
    for id in [4, 333] {
        for request in [Read { id, page: None }, reply(id), Close(id), remove(id)] {
            assert_eq!(
                desk.execute(Member(2), 7, 11, request).err(),
                Some(Error::NotFound)
            );
        }
    }
    assert!(
        matches!(desk.execute(Member(2),8,11,List(1)),Ok(Response::Listed {items,..}) if items.is_empty())
    );
    assert!(desk.execute(owner, 9, 11, remove(4)).is_ok());
    assert!(desk.cases().is_empty());
}

#[test]
fn a_round_trip_preserves_pages_and_the_pause_keeps_data_accessible() {
    let mut desk = active();
    open(&mut desk, 10, 20);
    assert!(desk.execute(Staff, 21, 11, reply(20)).is_ok());
    assert_eq!(
        desk.execute(Staff, 21, 11, reply(20)).err(),
        Some(Error::Duplicate)
    );
    assert!(desk.execute(Staff, 22, 12, Enable(false)).is_ok());
    let mut desk = Book::restore(desk.enabled(), desk.cases().to_vec()).unwrap();
    for actor in [Staff, Member(10)] {
        assert_eq!(
            desk.execute(actor, 23, 12, reply(20)).err(),
            Some(Error::Disabled)
        );
        for (page, expected) in [(Some(1), "Ayuda"), (None, "Respuesta")] {
            let result = desk.execute(actor, 24, 12, Read { id: 20, page }).unwrap();
            assert!(!result.changed());
            assert!(matches!(result,Response::Read { note,.. } if &*note.text==expected));
        }
    }
    assert!(desk.execute(Member(10), 25, 13, Close(20)).is_ok());
    assert!(
        matches!(desk.execute(Staff,26,13,List(1)),Ok(Response::Listed {items,..}) if items.is_empty())
    );
    assert!(desk.execute(Member(10), 27, 13, remove(20)).is_ok());
}

#[test]
fn expiration_is_absolute_and_departure_also_erases_closed_cases() {
    let mut desk = active();
    open(&mut desk, 1, 11);
    assert!(desk.execute(Staff, 12, 11, Close(11)).is_ok());
    open(&mut desk, 1, 13);
    open(&mut desk, 2, 14);
    assert!(desk.depart(1));
    assert!(!desk.depart(1));
    assert_eq!(desk.cases().len(), 1);
    let end = 10 + RETENTION_SECONDS;
    assert!(desk.execute(Staff, 15, end - 1, reply(14)).is_ok());
    assert_eq!(
        desk.execute(Staff, 16, end, Read { id: 14, page: None })
            .err(),
        Some(Error::NotFound)
    );
    assert!(desk.cases().is_empty());
}

#[test]
fn limits_keep_close_and_delete_available() {
    let mut desk = active();
    let member = Member(0);
    for id in 0..MAX_CASES as u32 {
        open(&mut desk, id, id);
    }
    assert_eq!(
        desk.execute(member, 121, 11, Open("X".into())).err(),
        Some(Error::Pending)
    );
    assert_eq!(
        desk.execute(Member(200), 122, 11, Open("X".into())).err(),
        Some(Error::Full)
    );
    assert!(
        matches!(desk.execute(Staff,123,11,List(MAX_CASES/PAGE_SIZE)), Ok(Response::Listed{items,..}) if items.len()==PAGE_SIZE)
    );
    for page in [0, usize::MAX] {
        assert_eq!(
            desk.execute(member, 124, 11, List(page)).err(),
            Some(Error::InvalidPage)
        );
        assert_eq!(
            desk.execute(
                member,
                124,
                11,
                Read {
                    id: 0,
                    page: Some(page)
                }
            )
            .err(),
            Some(Error::InvalidPage)
        );
    }
    for id in 1..MAX_NOTES as u32 {
        assert!(desk.execute(member, 200 + id, 11, reply(0)).is_ok());
    }
    assert_eq!(
        desk.execute(member, 300, 11, reply(0)).err(),
        Some(Error::ThreadFull)
    );
    assert!(desk.execute(Staff, 301, 11, Close(0)).is_ok());
    assert_eq!(
        desk.execute(member, 302, 11, reply(0)).err(),
        Some(Error::Closed)
    );
    assert!(desk.execute(member, 303, 11, remove(0)).is_ok());
    open(&mut desk, 0, 304);
}

#[test]
fn empty_messages_duplicates_and_corrupt_state_are_rejected() {
    let mut desk = active();
    for text in [" ".to_string(), "🍰".repeat(201)] {
        assert_eq!(
            desk.execute(Member(1), 1, 10, Open(text)).err(),
            Some(Error::InvalidText)
        );
    }
    assert!(
        desk.execute(Member(1), 1, 10, Open("🍰".repeat(200)))
            .is_ok()
    );
    let original = desk.cases()[0].clone();
    let mut damaged = original.clone();
    damaged.notes.clear();
    assert!(Book::restore(true, vec![damaged]).is_err());
    for (owner, id) in [(1, 2), (2, 1)] {
        let mut other = original.clone();
        other.owner = owner;
        other.notes[0].id = id;
        assert!(Book::restore(true, vec![original.clone(), other]).is_err());
    }
}
