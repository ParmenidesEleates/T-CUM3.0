// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

const ALL: [Check; 9] = [
    Check::Active,
    Check::Dependency,
    Check::Configured,
    Check::ChannelKind,
    Check::ChannelVisible,
    Check::BotPermission,
    Check::RoleAllowed,
    Check::BotRank,
    Check::ActorRank,
];

fn checked(checks: &[(Check, Fact)]) -> (Vec<Check>, Vec<Check>) {
    let facts = Facts {
        actor: Fact::Yes,
        checks: checks.to_vec(),
    };
    match evaluate(facts) {
        Outcome::Checked {
            problems,
            unverified,
        } => (problems, unverified),
        other => panic!("Se esperaba un resultado completo: {other:?}"),
    }
}

#[test]
fn without_confirmed_access_nothing_else_is_revealed() {
    for (actor, expected) in [
        (Fact::No, Outcome::Forbidden),
        (Fact::Unknown, Outcome::Unconfirmed),
    ] {
        for fact in [Fact::Yes, Fact::No, Fact::Unknown] {
            let checks = ALL.map(|check| (check, fact)).to_vec();
            assert_eq!(evaluate(Facts { actor, checks }), expected);
        }
    }
}

#[test]
fn each_state_is_reported_on_its_own() {
    assert_eq!(checked(&[]), (vec![], vec![]));
    for check in ALL {
        assert_eq!(checked(&[(check, Fact::Yes)]), (vec![], vec![]));
        assert_eq!(checked(&[(check, Fact::No)]), (vec![check], vec![]));
        assert_eq!(checked(&[(check, Fact::Unknown)]), (vec![], vec![check]));
    }
}

#[test]
fn several_reasons_keep_the_order_in_which_to_fix_them() {
    let mut reversed = ALL.map(|check| (check, Fact::No));
    reversed.reverse();
    assert_eq!(checked(&reversed), (ALL.to_vec(), vec![]));
}

#[test]
fn a_confirmed_problem_wins_over_a_failed_query_in_any_order() {
    let mut facts = [
        (Check::BotRank, Fact::Unknown),
        (Check::BotRank, Fact::No),
        (Check::BotRank, Fact::Yes),
        (Check::Active, Fact::Unknown),
        (Check::Active, Fact::Unknown),
    ];
    let expected = (vec![Check::BotRank], vec![Check::Active]);
    assert_eq!(checked(&facts), expected);
    facts.reverse();
    assert_eq!(checked(&facts), expected);
}

#[test]
fn only_a_higher_position_outranks() {
    assert_eq!(outranks(Some(2.cmp(&1))), Fact::Yes);
    assert_eq!(outranks(Some(1.cmp(&1))), Fact::No);
    assert_eq!(outranks(Some(1.cmp(&2))), Fact::No);
    assert_eq!(outranks(None), Fact::Unknown);
}
