// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use Actor::Member;
use Request::*;

type Book = Desk<u32, u32>;

const STAFF: Actor<u32> = Actor::Staff(Agent {
    person: 900,
    manages: true,
    general: false,
    roles: &[],
});

fn active() -> Book {
    let mut desk = Book::default();
    assert!(matches!(
        desk.execute(STAFF, 1, 1, Enable(true)),
        Ok(Response::Enabled(true))
    ));
    desk
}

fn open(desk: &mut Book, owner: u32, id: u32) {
    assert!(
        matches!(desk.execute(Member(owner), id, 10, Open(" Ayuda ".into())), Ok(Response::Opened(n)) if n==id)
    );
}

fn reply(id: u32) -> Request<u32, u32> {
    Reply {
        id,
        text: "Respuesta".into(),
    }
}

fn remove(id: u32) -> Request<u32, u32> {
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
    assert!(next.execute(STAFF, 45, 11, List(1)).is_ok());
    assert!(!next.depart(8));
    assert_eq!(next.cases().as_ptr(), current.cases().as_ptr());
    assert!(next.execute(STAFF, 46, 11, reply(43)).is_ok());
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
    assert!(desk.execute(STAFF, 3, 2, Enable(true)).is_ok());
    open(&mut desk, 1, 4);
    assert_eq!(
        desk.execute(STAFF, 5, 11, remove(4)).err(),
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
    assert!(desk.execute(STAFF, 21, 11, reply(20)).is_ok());
    assert_eq!(
        desk.execute(STAFF, 21, 11, reply(20)).err(),
        Some(Error::Duplicate)
    );
    assert!(desk.execute(STAFF, 22, 12, Enable(false)).is_ok());
    let mut desk =
        Book::restore(desk.enabled(), Service::default(), desk.cases().to_vec()).unwrap();
    for actor in [STAFF, Member(10)] {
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
        matches!(desk.execute(STAFF,26,13,List(1)),Ok(Response::Listed {items,..}) if items.is_empty())
    );
    assert!(desk.execute(Member(10), 27, 13, remove(20)).is_ok());
}

#[test]
fn expiration_is_absolute_and_departure_also_erases_closed_cases() {
    let mut desk = active();
    open(&mut desk, 1, 11);
    assert!(desk.execute(STAFF, 12, 11, Close(11)).is_ok());
    open(&mut desk, 1, 13);
    open(&mut desk, 2, 14);
    assert!(desk.depart(1));
    assert!(!desk.depart(1));
    assert_eq!(desk.cases().len(), 1);
    let end = 10 + RETENTION_SECONDS;
    assert!(desk.execute(STAFF, 15, end - 1, reply(14)).is_ok());
    assert_eq!(
        desk.execute(STAFF, 16, end, Read { id: 14, page: None })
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
        matches!(desk.execute(STAFF,123,11,List(MAX_CASES/PAGE_SIZE)), Ok(Response::Listed{items,..}) if items.len()==PAGE_SIZE)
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
    assert!(desk.execute(STAFF, 301, 11, Close(0)).is_ok());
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
    assert!(Book::restore(true, Service::default(), vec![damaged]).is_err());
    for (owner, id) in [(1, 2), (2, 1)] {
        let mut other = original.clone();
        other.owner = owner;
        other.notes[0].id = id;
        assert!(Book::restore(true, Service::default(), vec![original.clone(), other]).is_err());
    }
}

/// Áreas 1 (rol 10) y 2 (rol 20). La segunda recibe lo que se escala.
fn with_areas() -> Book {
    let mut desk = active();
    for (name, role) in [("Pagos", 10), ("Técnica", 20)] {
        let role = Some(role);
        let add = AreaEdit::Add {
            name: name.into(),
            role,
        };
        assert!(desk.execute(STAFF, 2, 2, EditArea(add)).is_ok());
    }
    let edit = AreaEdit::Escalation("TECNICA".into());
    assert!(desk.execute(STAFF, 2, 2, EditArea(edit)).is_ok());
    desk
}

fn agent(person: u32, roles: &[u64]) -> Actor<'_, u32> {
    Actor::Staff(Agent {
        person,
        manages: false,
        general: false,
        roles,
    })
}

fn colleague(person: u32, roles: &[u64]) -> Colleague<u32> {
    Colleague {
        person,
        manages: false,
        general: false,
        roles: roles.to_vec(),
    }
}

fn error(desk: &mut Book, actor: Actor<u32>, request: Request<u32, u32>) -> Option<Error> {
    desk.execute(actor, 999, 50, request).err()
}

fn take(id: u32) -> Request<u32, u32> {
    Take { id, lapsed: None }
}

#[test]
fn an_area_is_read_only_with_one_of_its_roles() {
    let mut desk = with_areas();
    open(&mut desk, 1, 11);
    // Sin área, los roles de un área no alcanzan.
    let read = || Read { id: 11, page: None };
    assert_eq!(
        error(&mut desk, agent(5, &[10]), read()),
        Some(Error::NotFound)
    );
    let general = Actor::Staff(Agent {
        person: 6,
        manages: false,
        general: true,
        roles: &[],
    });
    assert_eq!(error(&mut desk, general, read()), None);
    assert_eq!(
        error(&mut desk, Member(1), Categorize("pagos".into(), None)),
        None
    );
    assert_eq!(error(&mut desk, agent(5, &[10]), read()), None);
    assert_eq!(error(&mut desk, agent(5, &[10]), take(11)), None);
    // Le quitaron el rol. El caso asignado deja de existir, igual que cualquier otro.
    for request in [read(), reply(11), Close(11), take(11), Escalate(11)] {
        assert_eq!(
            error(&mut desk, agent(5, &[20]), request),
            Some(Error::NotFound)
        );
    }
    assert_eq!(error(&mut desk, general, read()), Some(Error::NotFound));
    // Un área retirada no vuelve más visible el caso.
    let drop = EditArea(AreaEdit::Delete("Pagos".into()));
    assert_eq!(
        error(
            &mut desk,
            agent(5, &[10]),
            EditArea(AreaEdit::Delete("Pagos".into()))
        ),
        Some(Error::Forbidden)
    );
    assert_eq!(error(&mut desk, STAFF, drop), None);
    assert_eq!(
        error(&mut desk, agent(5, &[10]), read()),
        Some(Error::NotFound)
    );
    assert_eq!(error(&mut desk, general, read()), Some(Error::NotFound));
    assert_eq!(error(&mut desk, STAFF, read()), None);
    assert!(Book::restore(true, desk.service().clone(), desk.cases().to_vec()).is_ok());
}

#[test]
fn one_person_holds_a_case_and_only_the_administration_takes_it_away() {
    let mut desk = with_areas();
    open(&mut desk, 1, 11);
    assert_eq!(
        error(&mut desk, Member(1), Categorize("Pagos".into(), None)),
        None
    );
    let (one, two) = (agent(5, &[10]), agent(6, &[10]));
    assert_eq!(error(&mut desk, one, take(11)), None);
    assert_eq!(error(&mut desk, one, take(11)), Some(Error::Same));
    let urgent = || Prioritize {
        id: 11,
        priority: Priority::Urgent,
    };
    let give = |person, roles: &[u64], area: Option<&str>| Transfer {
        id: 11,
        to: Some(colleague(person, roles)),
        area: area.map(Into::into),
    };
    for request in [
        take(11),
        reply(11),
        Close(11),
        Escalate(11),
        urgent(),
        give(6, &[10], None),
    ] {
        assert_eq!(error(&mut desk, two, request), Some(Error::Held));
    }
    // Se puede leer igual.
    assert_eq!(error(&mut desk, two, Read { id: 11, page: None }), None);
    assert_eq!(
        error(&mut desk, one, give(6, &[20], None)),
        Some(Error::Unreachable)
    );
    assert_eq!(
        error(&mut desk, one, give(6, &[10], Some("tecnica"))),
        Some(Error::Unreachable)
    );
    assert_eq!(error(&mut desk, one, give(6, &[10], None)), None);
    assert_eq!(error(&mut desk, one, reply(11)), Some(Error::Held));
    let assign = |person, roles: &[u64]| Assign {
        id: 11,
        to: colleague(person, roles),
    };
    assert_eq!(
        error(&mut desk, two, assign(5, &[10])),
        Some(Error::Forbidden)
    );
    assert_eq!(
        error(&mut desk, STAFF, assign(5, &[20])),
        Some(Error::Unreachable)
    );
    assert_eq!(error(&mut desk, STAFF, assign(5, &[10])), None);
    // Si quien lo tenía ya no atiende el área, otra persona lo puede tomar.
    let lapsed = Take {
        id: 11,
        lapsed: Some(CheckedHolder {
            assignment: desk.holder(11).unwrap(),
            current: None,
        }),
    };
    assert_eq!(error(&mut desk, two, lapsed), None);
    assert_eq!(error(&mut desk, two, urgent()), None);
    assert_eq!(error(&mut desk, two, Escalate(11)), None);
    assert_eq!(
        error(&mut desk, two, Read { id: 11, page: None }),
        Some(Error::NotFound)
    );
    let track = &desk.cases()[0].track;
    assert!(track.holder.is_none() && track.area == Some(2));
    let steps: Vec<_> = track.moves.iter().map(|one| one.step).collect();
    use Step::*;
    assert_eq!(
        steps,
        [
            Moved,
            Taken,
            Transferred,
            Assigned,
            Taken,
            Prioritized,
            Escalated
        ]
    );

    // Irse del equipo suelta los casos y borra el nombre de los movimientos.
    assert_eq!(error(&mut desk, agent(7, &[20]), take(11)), None);
    assert!(desk.depart(7) && desk.depart(6) && !desk.depart(6));
    let track = &desk.cases()[0].track;
    assert!(track.holder.is_none());
    assert!(!track.involves(6) && !track.involves(7) && track.involves(5));
}

#[test]
fn there_is_one_notice_until_the_person_looks() {
    let mut desk = active();
    assert_eq!(
        error(&mut desk, Member(1), Alerts(true)),
        Some(Error::NoneOpen)
    );
    open(&mut desk, 1, 11);
    let reply_at = |desk: &mut Book, event, at| {
        assert!(desk.execute(STAFF, event, at, reply(11)).is_ok());
    };
    // Empieza apagado.
    reply_at(&mut desk, 12, 11);
    assert!(desk.claim(12).is_none());
    assert_eq!(error(&mut desk, Member(1), Alerts(true)), None);
    // Lo propio no avisa.
    assert!(desk.execute(Member(1), 13, 51, reply(11)).is_ok());
    assert!(!desk.has_notices());
    reply_at(&mut desk, 14, 52);
    reply_at(&mut desk, 15, 53);
    assert!(desk.claim(54) == Some((1, 11, 1)) && desk.claim(54).is_none());
    assert!(desk.settle(11, 1, Delivery::Failed) && !desk.settle(11, 1, Delivery::Sent));
    reply_at(&mut desk, 16, 55);
    assert!(desk.claim(56).is_none());
    // La marca se ve y se retira al mirar. Después puede haber otro aviso.
    let read = || Read { id: 11, page: None };
    let Ok(Response::Read { case, looked, .. }) = desk.execute(Member(1), 17, 57, read()) else {
        panic!("Se esperaba un mensaje");
    };
    assert!(looked && case.notice == Notice::Failed);
    reply_at(&mut desk, 18, 58);
    // Mirar antes del envío lo cancela.
    assert!(desk.execute(Member(1), 19, 59, read()).is_ok());
    assert!(desk.claim(60).is_none());
    reply_at(&mut desk, 20, 61);
    assert!(desk.claim(62).is_some());
    // Un corte después de reservarlo. No se repite.
    assert!(desk.resume() && !desk.resume());
    assert!(desk.claim(63).is_none() && !desk.settle(11, 1, Delivery::Sent));
    assert!(desk.cases()[0].track.notice == Notice::Unsure);
    assert!(desk.execute(Member(1), 21, 64, read()).is_ok());
    reply_at(&mut desk, 22, 65);
    // Uno atrasado no se manda.
    assert!(desk.claim(65 + NOTICE_SECONDS).is_none());
    assert!(desk.cases()[0].track.notice == Notice::Failed);
}

#[test]
fn leaving_expiring_and_pausing_stop_pending_notices() {
    let pending = || {
        let mut desk = active();
        open(&mut desk, 1, 11);
        assert!(desk.execute(Member(1), 12, 11, Alerts(true)).is_ok());
        assert!(desk.execute(STAFF, 13, 12, reply(11)).is_ok());
        assert!(desk.has_notices());
        desk
    };
    let mut desk = pending();
    assert!(desk.depart(1) && desk.claim(13).is_none());
    assert!(pending().claim(10 + RETENTION_SECONDS).is_none());
    let mut desk = pending();
    assert!(desk.execute(STAFF, 14, 13, Enable(false)).is_ok());
    assert!(desk.claim(13).is_none() && desk.has_notices());
    let mut desk = pending();
    assert!(desk.execute(Member(1), 14, 13, Alerts(false)).is_ok());
    assert!(desk.claim(13).is_none());
    // Una copia no conserva avisos, responsables ni accesos.
    let mut desk = with_areas();
    open(&mut desk, 1, 11);
    for (actor, request) in [
        (Member(1), Alerts(true)),
        (Member(1), Categorize("Pagos".into(), None)),
        (agent(5, &[10]), take(11)),
        (agent(5, &[10]), reply(11)),
    ] {
        assert_eq!(error(&mut desk, actor, request), None);
    }
    desk.relocate();
    assert!(!desk.has_notices() && desk.holder(11).is_none());
    assert_eq!(
        error(&mut desk, agent(5, &[10]), reply(11)),
        Some(Error::NotFound)
    );
    assert_eq!(desk.cases()[0].track.area, Some(1));
}

#[test]
fn a_closed_case_can_be_rated_and_reopened_within_its_term() {
    let mut desk = active();
    open(&mut desk, 1, 11);
    let rate = |score| Rate { id: 11, score };
    assert_eq!(error(&mut desk, Member(1), rate(5)), Some(Error::StillOpen));
    assert_eq!(
        error(&mut desk, Member(1), Reopen(11)),
        Some(Error::StillOpen)
    );
    assert_eq!(error(&mut desk, Member(1), Close(11)), None);
    for score in [0, 6] {
        assert_eq!(
            error(&mut desk, Member(1), rate(score)),
            Some(Error::InvalidScore)
        );
    }
    assert_eq!(error(&mut desk, Member(1), rate(5)), None);
    assert_eq!(error(&mut desk, STAFF, rate(1)), Some(Error::Forbidden));
    assert_eq!(error(&mut desk, Member(2), rate(1)), Some(Error::NotFound));
    open(&mut desk, 1, 12);
    assert_eq!(
        error(&mut desk, Member(1), Reopen(11)),
        Some(Error::Pending)
    );
    assert_eq!(error(&mut desk, Member(1), Close(12)), None);
    assert_eq!(error(&mut desk, Member(1), Reopen(11)), None);
    assert!(desk.cases()[0].track.score.is_none());
    // Conserva el vencimiento de la apertura.
    let end = 10 + RETENTION_SECONDS;
    assert_eq!(
        desk.execute(Member(1), 13, end, Reopen(12)).err(),
        Some(Error::NotFound)
    );
    assert!(desk.cases().is_empty());
}

#[test]
fn r14_statistics_hide_small_groups_and_scores() {
    let mut desk = with_areas();
    let stats = |desk: &mut Book| match desk.execute(STAFF, 999, 40, Stats) {
        Ok(Response::Stats(stats)) => stats,
        _ => panic!("Se esperaban estadísticas"),
    };
    for id in 0..4 {
        open(&mut desk, 100 + id, 200 + id);
    }
    assert!(stats(&mut desk).is_none());
    for id in 4..11 {
        open(&mut desk, 100 + id, 200 + id);
    }
    for id in 0..5 {
        let owner = Member(100 + id);
        assert!(
            desk.execute(owner, 999, 20, Categorize("Pagos".into(), None))
                .is_ok()
        );
    }
    for id in 0..4 {
        assert!(desk.execute(STAFF, 300 + id, 20, reply(200 + id)).is_ok());
        assert!(desk.execute(STAFF, 999, 20, Close(200 + id)).is_ok());
        let rate = Rate {
            id: 200 + id,
            score: 5,
        };
        assert!(desk.execute(Member(100 + id), 999, 20, rate).is_ok());
    }
    let shown = stats(&mut desk).unwrap();
    assert_eq!((shown.total, shown.split), (11, None));
    assert_eq!(shown.places.len(), 2);
    assert!(shown.pace.is_none() && shown.ratings.is_none());
    assert!(desk.execute(STAFF, 304, 20, reply(204)).is_ok());
    assert!(desk.execute(STAFF, 999, 20, Close(204)).is_ok());
    let rate = Rate { id: 204, score: 1 };
    assert!(desk.execute(Member(104), 999, 20, rate).is_ok());
    let shown = stats(&mut desk).unwrap();
    assert_eq!(shown.split, Some((6, 5)));
    assert_eq!((shown.pace, shown.ratings), (Some(Pace::Hour), Some(5)));
    // Con cinco se ve la cantidad. Mover un caso deja un grupo chico y oculta el desglose.
    assert!(
        desk.execute(Member(110), 999, 20, Categorize("tecnica".into(), None))
            .is_ok()
    );
    assert!(stats(&mut desk).unwrap().places.is_empty());
}

#[test]
fn templates_and_areas_have_limits() {
    let mut desk = with_areas();
    let save = |name: &str, text: &str| SaveTemplate {
        name: name.into(),
        text: text.into(),
    };
    assert_eq!(
        error(&mut desk, agent(5, &[10]), save("a", "b")),
        Some(Error::Forbidden)
    );
    assert_eq!(error(&mut desk, STAFF, save("Saludo", "Hola")), None);
    assert_eq!(error(&mut desk, STAFF, save("SALUDO", "Buenas")), None);
    assert_eq!(desk.service().templates.len(), 1);
    open(&mut desk, 1, 11);
    let send = |name: &str| SendTemplate {
        id: 11,
        name: name.into(),
    };
    assert_eq!(
        error(&mut desk, agent(5, &[10]), send("nada")),
        Some(Error::NotFound)
    );
    assert_eq!(
        error(&mut desk, STAFF, send("nada")),
        Some(Error::NoTemplate)
    );
    assert_eq!(error(&mut desk, STAFF, send("saludo")), None);
    assert_eq!(&*desk.cases()[0].notes[1].text, "Buenas");
    for index in 1..MAX_TEMPLATES {
        assert_eq!(
            error(&mut desk, STAFF, save(&format!("t{index}"), "b")),
            None
        );
    }
    assert_eq!(
        error(&mut desk, STAFF, save("otra", "b")),
        Some(Error::TooMany)
    );
    assert_eq!(error(&mut desk, STAFF, DropTemplate("t1".into())), None);

    let add = |name: &str, role| {
        EditArea(AreaEdit::Add {
            name: name.into(),
            role,
        })
    };
    assert_eq!(
        error(&mut desk, STAFF, add("General", None)),
        Some(Error::InvalidName)
    );
    assert_eq!(
        error(&mut desk, STAFF, add("pagos", Some(10))),
        Some(Error::Same)
    );
    for role in 11..20 {
        assert_eq!(error(&mut desk, STAFF, add("pagos", Some(role))), None);
    }
    assert_eq!(
        error(&mut desk, STAFF, add("pagos", Some(99))),
        Some(Error::TooMany)
    );
    for index in 2..MAX_AREAS {
        assert_eq!(
            error(&mut desk, STAFF, add(&format!("a{index}"), None)),
            None
        );
    }
    assert_eq!(
        error(&mut desk, STAFF, add("otra", None)),
        Some(Error::TooMany)
    );
    let valid = desk.service().clone();
    assert!(Book::restore(true, valid.clone(), Vec::new()).is_ok());
    let broken: [fn(&mut Service); 5] = [
        |s| s.last_area = 1,
        |s| s.areas[1].name = "PAGOS".into(),
        |s| s.escalation = Some(99),
        |s| s.templates[0].text = " a".into(),
        |s| s.areas[0].roles = vec![1, 1],
    ];
    for edit in broken {
        let mut service = valid.clone();
        edit(&mut service);
        assert!(Book::restore(true, service, Vec::new()).is_err());
    }
}

#[test]
fn r14_templates_need_current_access() {
    let mut desk = with_areas();
    assert_eq!(
        error(
            &mut desk,
            STAFF,
            SaveTemplate {
                name: "Hola".into(),
                text: "Texto".into()
            }
        ),
        None
    );
    for request in [Templates, Template("Hola".into())] {
        assert_eq!(
            error(&mut desk, agent(4, &[]), request),
            Some(Error::Forbidden)
        );
    }
}

#[test]
fn r14_take_cannot_reuse_a_check_in_another_area() {
    let mut desk = with_areas();
    open(&mut desk, 1, 11);
    assert_eq!(
        error(&mut desk, Member(1), Categorize("Pagos".into(), None)),
        None
    );
    assert_eq!(error(&mut desk, agent(5, &[10]), take(11)), None);
    let stale = Take {
        id: 11,
        lapsed: Some(CheckedHolder {
            assignment: desk.holder(11).unwrap(),
            current: None,
        }),
    };
    assert_eq!(
        error(
            &mut desk,
            STAFF,
            Transfer {
                id: 11,
                to: Some(colleague(5, &[20])),
                area: Some("Técnica".into())
            }
        ),
        None
    );
    assert_eq!(error(&mut desk, agent(6, &[20]), stale), Some(Error::Held));
}

#[test]
fn r14_alert_toggle_does_not_reset_delivery() {
    for delivery in [Delivery::Sent, Delivery::Unsure] {
        let mut desk = active();
        open(&mut desk, 1, 11);
        assert!(desk.execute(Member(1), 12, 11, Alerts(true)).is_ok());
        assert!(desk.execute(STAFF, 13, 12, reply(11)).is_ok());
        assert!(desk.claim(13).is_some() && desk.settle(11, 1, delivery));
        for on in [false, true] {
            assert!(desk.execute(Member(1), 14, 14, Alerts(on)).is_ok());
        }
        assert!(desk.execute(STAFF, 15, 15, reply(11)).is_ok());
        assert!(desk.claim(16).is_none());
    }
}

#[test]
fn r14_category_keeps_a_holder_with_access_to_both_areas() {
    let mut desk = with_areas();
    open(&mut desk, 1, 11);
    assert_eq!(
        error(&mut desk, Member(1), Categorize("Pagos".into(), None)),
        None
    );
    assert_eq!(error(&mut desk, agent(5, &[10, 20]), take(11)), None);
    let check = CheckedHolder {
        assignment: desk.holder(11).unwrap(),
        current: Some(colleague(5, &[10, 20])),
    };
    assert_eq!(
        error(
            &mut desk,
            Member(1),
            Categorize("Técnica".into(), Some(check))
        ),
        None
    );
    assert_eq!(desk.holder(11).unwrap().person, 5);
}
