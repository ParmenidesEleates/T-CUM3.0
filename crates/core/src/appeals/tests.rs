// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::history::Act;

const NOW: i64 = 1_800_000_000;
const VICTIM: u64 = 1;
const TARGET: u64 = 2;
const AUTHOR: u64 = 3;
const OTHER: Actor = Actor { id: 4, staff: true };
const THIRD: Actor = Actor { id: 5, staff: true };

fn staff(id: u64) -> Actor {
    Actor { id, staff: true }
}

fn member(id: u64) -> Actor {
    Actor { id, staff: false }
}

fn complaint(event: u64, target: u64) -> Complaint {
    Complaint {
        event,
        target,
        category: Reason::Spam,
        link: None,
    }
}

fn link(message: u64) -> Link {
    Link {
        channel: 9,
        message,
    }
}

fn case(id: u32, target: u64) -> Case {
    Case {
        id,
        act: Act {
            event: 1000 + u64::from(id),
            kind: Kind::Ban,
            target: Some(target),
            author: AUTHOR,
            channel: 9,
            at: NOW,
        },
        outcome: Outcome::Done,
        reason: Reason::Spam,
        resolved: false,
        notes: Vec::new(),
        links: Vec::new(),
        changes: Vec::new(),
    }
}

fn contest(reviews: &mut Reviews, event: u64, actor: Actor, case: &Case) -> Result<u32, Error> {
    reviews.contest(event, actor, TARGET, case, Ground::Context, NOW)
}

fn say(event: u64, statement: Statement) -> Answer {
    Answer {
        event,
        statement,
        link: None,
    }
}

fn restore(reviews: &Reviews) -> Result<Reviews, Error> {
    let ((r, reports), (a, appeals)) = (reviews.reports(), reviews.appeals());
    Reviews::restore((r, reports.to_vec()), (a, appeals.to_vec()))
}

#[test]
fn a_report_is_hidden_from_its_target_and_judged_by_someone_else() {
    let mut reviews = Reviews::default();
    let id = reviews.file(VICTIM, complaint(1, TARGET), NOW).unwrap();
    // La persona denunciada no distingue la denuncia de un número inexistente.
    for number in [id, 99] {
        assert!(matches!(
            reviews.report(number, staff(TARGET), NOW),
            Err(Error::Unknown)
        ));
        let taken = reviews.take(number, staff(TARGET), NOW);
        assert_eq!(taken, Err(Error::Unknown));
        let done = reviews.resolve(number, staff(TARGET), Finding::NoAction, None, NOW);
        assert_eq!(done, Err(Error::Unknown));
        assert_eq!(reviews.withdraw(number, TARGET, NOW), Err(Error::Unknown));
    }
    assert_eq!(reviews.report_queue(staff(TARGET), NOW).count(), 0);
    assert_eq!(reviews.report_queue(staff(VICTIM), NOW).count(), 0);
    assert_eq!(reviews.report_queue(member(4), NOW).count(), 0);
    assert_eq!(reviews.take(id, staff(VICTIM), NOW), Err(Error::Conflict));
    assert_eq!(reviews.take(id, member(4), NOW), Err(Error::Forbidden));

    let action = Finding::Action;
    let early = reviews.resolve(id, OTHER, action, None, NOW);
    assert_eq!(early, Err(Error::Unassigned));
    reviews.take(id, OTHER, NOW).unwrap();
    assert_eq!(reviews.take(id, OTHER, NOW), Err(Error::Same));
    // Otra persona puede relevarla.
    reviews.take(id, THIRD, NOW).unwrap();
    let relieved = reviews.resolve(id, OTHER, action, None, NOW);
    assert_eq!(relieved, Err(Error::Unassigned));
    let foreign = reviews.resolve(id, THIRD, action, Some(&case(1, 77)), NOW);
    assert_eq!(foreign, Err(Error::Mismatch));
    let mut failed = case(1, TARGET);
    failed.outcome = Outcome::Failed;
    let failed = reviews.resolve(id, THIRD, action, Some(&failed), NOW);
    assert_eq!(failed, Err(Error::Mismatch));
    let own = case(1, TARGET);
    let odd = reviews.resolve(id, THIRD, Finding::NoAction, Some(&own), NOW);
    assert_eq!(odd, Err(Error::Invalid));
    reviews.resolve(id, THIRD, action, Some(&own), NOW).unwrap();
    for closed in [
        reviews.resolve(id, THIRD, action, None, NOW),
        reviews.take(id, OTHER, NOW),
        reviews.extend(id, VICTIM, link(1), NOW),
        reviews.withdraw(id, VICTIM, NOW),
    ] {
        assert_eq!(closed, Err(Error::Closed));
    }
    assert!(restore(&reviews).is_ok_and(|again| again == reviews));
}

#[test]
fn reports_are_idempotent_and_limited_even_after_withdrawing() {
    let mut reviews = Reviews::default();
    assert_eq!(reviews.file(VICTIM, complaint(1, 10), NOW), Ok(1));
    assert_eq!(reviews.file(VICTIM, complaint(1, 10), NOW), Ok(1));
    assert_eq!(reviews.file(77, complaint(1, 10), NOW), Err(Error::Invalid));
    assert_eq!(
        reviews.file(VICTIM, complaint(2, 10), NOW),
        Err(Error::Existing(1))
    );
    assert_eq!(
        reviews.file(VICTIM, complaint(2, VICTIM), NOW),
        Err(Error::Invalid)
    );
    assert_eq!(reviews.file(VICTIM, complaint(2, 10), 0), Err(Error::Clock));
    for target in 11..13 {
        let new = complaint(target, target);
        reviews.file(VICTIM, new, NOW).unwrap();
    }
    let many = reviews.file(VICTIM, complaint(20, 20), NOW);
    assert_eq!(many, Err(Error::Limit));
    // Otra persona no se ve afectada.
    assert_eq!(reviews.file(50, complaint(21, 10), NOW), Ok(4));

    for message in 1..=MAX_LINKS as u64 {
        reviews.extend(1, VICTIM, link(message), NOW).unwrap();
    }
    assert_eq!(reviews.extend(1, VICTIM, link(1), NOW), Err(Error::Same));
    assert_eq!(reviews.extend(1, VICTIM, link(9), NOW), Err(Error::Limit));
    assert_eq!(reviews.extend(1, 50, link(9), NOW), Err(Error::Unknown));

    for id in 1..=3 {
        reviews.withdraw(id, VICTIM, NOW).unwrap();
    }
    assert!(reviews.reports().1[0].links.is_empty());
    assert!(matches!(reviews.report(1, OTHER, NOW), Err(Error::Unknown)));
    for event in 30..32 {
        reviews.file(VICTIM, complaint(event, event), NOW).unwrap();
    }
    let daily = reviews.file(VICTIM, complaint(40, 40), NOW);
    assert_eq!(daily, Err(Error::Limit));
    // Al día siguiente lo retirado ya no existe y el número no se reutiliza.
    assert_eq!(reviews.file(VICTIM, complaint(40, 40), NOW + DAY), Ok(7));
    assert_eq!(reviews.reports().1[0].id, 4);
}

#[test]
fn only_the_sanctioned_person_or_uninvolved_staff_can_appeal_once() {
    let mut reviews = Reviews::default();
    let ban = case(1, TARGET);
    let own = member(TARGET);
    let foreign = reviews.contest(1, member(9), 9, &ban, Ground::Other, NOW);
    assert_eq!(foreign, Err(Error::Unknown));
    assert_eq!(
        contest(&mut reviews, 1, member(9), &ban),
        Err(Error::Forbidden)
    );
    assert_eq!(
        contest(&mut reviews, 1, staff(AUTHOR), &ban),
        Err(Error::Conflict)
    );
    let mut wrong = ban.clone();
    wrong.act.kind = Kind::Unban;
    assert_eq!(contest(&mut reviews, 1, own, &wrong), Err(Error::Invalid));
    for outcome in [Outcome::Pending, Outcome::Failed] {
        let mut wrong = ban.clone();
        wrong.outcome = outcome;
        assert_eq!(contest(&mut reviews, 1, own, &wrong), Err(Error::Invalid));
    }
    let mut old = ban.clone();
    old.act.at = NOW - APPEAL_DAYS * DAY;
    assert_eq!(contest(&mut reviews, 1, own, &old), Err(Error::Late));
    assert!(!appealable(&old, NOW) && appealable(&ban, NOW));

    assert_eq!(contest(&mut reviews, 1, own, &ban), Ok(1));
    assert_eq!(contest(&mut reviews, 1, own, &ban), Ok(1));
    assert_eq!(contest(&mut reviews, 2, own, &ban), Err(Error::Existing(1)));
    // Desistir no permite apelar otra vez, ni siquiera cuando vence.
    reviews.close(1, own, NOW).unwrap();
    assert_eq!(contest(&mut reviews, 2, own, &ban), Err(Error::Existing(1)));
    let later = NOW + DONE_DAYS * DAY;
    let again = reviews.contest(2, own, TARGET, &ban, Ground::Other, later);
    assert_eq!(again, Err(Error::Late));
    assert!(reviews.appeals().1.is_empty());

    for id in 2..5 {
        contest(&mut reviews, id, OTHER, &case(id as u32, TARGET)).unwrap();
    }
    assert_eq!(
        contest(&mut reviews, 5, own, &case(5, TARGET)),
        Err(Error::Limit)
    );
}

#[test]
fn whoever_sanctioned_never_reviews() {
    let mut reviews = Reviews::default();
    let ban = case(1, TARGET);
    let id = contest(&mut reviews, 1, member(TARGET), &ban).unwrap();
    let decision = Decision::Lift;
    for involved in [staff(AUTHOR), staff(TARGET)] {
        assert_eq!(reviews.appeal_queue(involved, NOW).count(), 0);
        for denied in [
            reviews.assign(id, involved, involved.id, NOW),
            reviews.assign(id, OTHER, involved.id, NOW),
            reviews.assign(id, involved, OTHER.id, NOW),
            reviews.decide(id, involved, decision, None, NOW),
        ] {
            assert_eq!(denied, Err(Error::Conflict));
        }
    }
    let hidden = reviews.appeal(id, staff(AUTHOR), NOW);
    assert!(matches!(hidden, Err(Error::Conflict)));
    assert!(matches!(
        reviews.appeal(id, member(9), NOW),
        Err(Error::Unknown)
    ));
    assert_eq!(reviews.assign(id, member(9), 9, NOW), Err(Error::Forbidden));
    let early = reviews.decide(id, OTHER, decision, Some(&ban), NOW);
    assert_eq!(early, Err(Error::Unassigned));
    reviews.assign(id, OTHER, THIRD.id, NOW).unwrap();
    let early = reviews.decide(id, OTHER, decision, Some(&ban), NOW);
    assert_eq!(early, Err(Error::Unassigned));
    assert_eq!(reviews.close(id, THIRD, NOW), Err(Error::Undecided));
    // Perder el permiso corta la revisión.
    let lost = reviews.decide(id, member(THIRD.id), decision, Some(&ban), NOW);
    assert_eq!(lost, Err(Error::Forbidden));
    // Un historial restaurado puede tener otro caso con el mismo número.
    let mut reused = ban.clone();
    reused.act.event += 1;
    for changed in [reused, case(1, 77)] {
        let result = reviews.decide(id, THIRD, decision, Some(&changed), NOW);
        assert_eq!(result, Err(Error::Mismatch));
    }
    reviews.decide(id, THIRD, decision, None, NOW).unwrap();
    let twice = reviews.decide(id, THIRD, Decision::Uphold, None, NOW);
    assert_eq!(twice, Err(Error::Closed));
    assert_eq!(reviews.assign(id, OTHER, 6, NOW), Err(Error::Closed));
    assert_eq!(reviews.close(id, OTHER, NOW), Err(Error::Unassigned));
    reviews.close(id, THIRD, NOW + 1).unwrap();
    assert_eq!(reviews.close(id, THIRD, NOW), Err(Error::Same));
    let appeal = &reviews.appeals().1[0];
    // Cerrar no alarga el plazo de la decisión.
    assert!(appeal.finished == Some(NOW) && appeal.decision == Some(decision));
    assert!(restore(&reviews).is_ok_and(|again| again == reviews));
}

#[test]
fn each_side_uses_its_own_answers() {
    use Statement::{Context, Deny, NeedLink, NeedTime};
    let mut reviews = Reviews::default();
    let own = member(TARGET);
    let id = contest(&mut reviews, 1, own, &case(1, TARGET)).unwrap();
    assert_eq!(
        reviews.reply(id, own, say(2, NeedLink), NOW),
        Err(Error::Invalid)
    );
    assert_eq!(
        reviews.reply(id, OTHER, say(2, Deny), NOW),
        Err(Error::Invalid)
    );
    assert_eq!(
        reviews.reply(id, OTHER, say(2, NeedLink), NOW),
        Err(Error::Unassigned)
    );
    reviews.assign(id, OTHER, OTHER.id, NOW).unwrap();
    let linked = Answer {
        link: Some(link(1)),
        ..say(2, NeedLink)
    };
    assert_eq!(reviews.reply(id, OTHER, linked, NOW), Err(Error::Invalid));
    let linked = Answer {
        link: Some(link(1)),
        ..say(10, Context)
    };
    // El mismo pedido repetido no agrega otra respuesta.
    for _ in 0..2 {
        reviews.reply(id, own, linked, NOW).unwrap();
    }
    assert_eq!(reviews.appeals().1[0].replies.len(), 1);
    for event in 11..14 {
        reviews.reply(id, own, say(event, Deny), NOW).unwrap();
    }
    assert_eq!(
        reviews.reply(id, own, say(14, Deny), NOW),
        Err(Error::Limit)
    );
    // Agotar las propias no impide responder a la otra parte.
    reviews.reply(id, OTHER, say(15, NeedTime), NOW).unwrap();
    reviews.close(id, own, NOW).unwrap();
    assert_eq!(
        reviews.reply(id, OTHER, say(16, NeedTime), NOW),
        Err(Error::Closed)
    );
    assert!(restore(&reviews).is_ok_and(|again| again == reviews));
}

#[test]
fn entries_become_overdue_and_then_expire() {
    let mut reviews = Reviews::default();
    reviews.file(VICTIM, complaint(1, 10), NOW).unwrap();
    reviews.file(VICTIM, complaint(2, 11), NOW).unwrap();
    contest(&mut reviews, 3, member(TARGET), &case(1, TARGET)).unwrap();
    reviews.take(2, OTHER, NOW).unwrap();
    let none = Finding::NoAction;
    reviews.resolve(2, OTHER, none, None, NOW).unwrap();
    let week = NOW + REVIEW_DAYS * DAY;
    let report = &reviews.reports().1[0];
    assert!(!report.overdue(week - 1) && report.overdue(week));
    assert!(!reviews.reports().1[1].overdue(week));
    assert!(reviews.appeals().1[0].overdue(week));

    let done = NOW + DONE_DAYS * DAY;
    assert!(!reviews.expire(done - 1) && !reviews.expire(0));
    // Una consulta no muestra lo vencido aunque todavía no se haya borrado.
    assert_eq!(reviews.reported_by(VICTIM, done).count(), 1);
    assert!(reviews.expire(done));
    let end = NOW + OPEN_DAYS * DAY;
    assert_eq!(reviews.appealed_by(TARGET, end - 1).count(), 1);
    assert_eq!(reviews.appealed_by(TARGET, end).count(), 0);
    assert_eq!(reviews.report_queue(OTHER, end).count(), 0);
    assert!(reviews.expire(end));
    assert!(reviews.reports() == (2, &[]) && reviews.appeals() == (1, &[]));
    assert_eq!(reviews.file(VICTIM, complaint(9, 10), end), Ok(3));
}

#[test]
fn both_kinds_share_the_capacity() {
    let mut reviews = Reviews::default();
    for event in 1..MAX_ENTRIES as u64 {
        reviews.file(event, complaint(event, 1 << 40), NOW).unwrap();
    }
    let ban = case(1, TARGET);
    contest(&mut reviews, 5000, member(TARGET), &ban).unwrap();
    let full = reviews.file(9000, complaint(9000, 1), NOW);
    assert_eq!(full, Err(Error::Full));
    let full = contest(&mut reviews, 9001, OTHER, &case(2, TARGET));
    assert_eq!(full, Err(Error::Full));
    assert!(restore(&reviews).is_ok());
}

#[test]
fn an_inconsistent_file_is_rejected() {
    let mut reviews = Reviews::default();
    reviews.file(VICTIM, complaint(1, TARGET), NOW).unwrap();
    reviews.file(VICTIM, complaint(2, 10), NOW).unwrap();
    contest(&mut reviews, 3, member(TARGET), &case(1, TARGET)).unwrap();
    contest(&mut reviews, 4, member(TARGET), &case(2, TARGET)).unwrap();
    assert!(restore(&reviews).is_ok());

    let damage: [fn(&mut Reviews); 17] = [
        |r| r.last_report = 1,
        |r| r.last_appeal = 0,
        |r| r.reports.swap(0, 1),
        |r| r.reports[1].event = 3,
        |r| r.reports[0].target = VICTIM,
        |r| r.reports[0].reviewer = Some(TARGET),
        |r| r.reports[0].reviewer = Some(VICTIM),
        |r| r.reports[0].links = vec![link(1); 2],
        |r| r.reports[0].category = Reason::Unspecified,
        |r| {
            r.reports[0].resolution = Some(Resolution {
                finding: Finding::Action,
                case: None,
                at: NOW,
            });
        },
        |r| r.reports[0].at = 0,
        |r| r.appeals[1].sanction.event = 1001,
        |r| r.appeals[0].reviewer = Some(AUTHOR),
        |r| r.appeals[0].filed_by = AUTHOR,
        |r| r.appeals[0].closed = true,
        |r| r.appeals[0].finished = Some(NOW),
        |r| {
            r.appeals[0].decision = Some(Decision::Lift);
            r.appeals[0].finished = Some(NOW);
        },
    ];
    for (index, damage) in damage.into_iter().enumerate() {
        let mut damaged = reviews.clone();
        damage(&mut damaged);
        assert!(
            restore(&damaged).is_err_and(|e| e == Error::Corrupt),
            "{index}"
        );
    }
    // Una fecha extrema no desborda.
    reviews.reports[0].at = i64::MAX;
    assert!(restore(&reviews).is_ok() && !reviews.expire(NOW));
}
