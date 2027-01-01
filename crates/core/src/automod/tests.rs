// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

#[test]
fn a_list_of_words_is_cleaned_and_risky_ones_are_refused() {
    assert_eq!(
        words(" Hola , *spam*,hola\nfrase completa,, ").unwrap(),
        ["hola", "*spam*", "frase completa"]
    );
    for (text, error) in [
        ("", WordsError::Empty),
        (" , \n", WordsError::Empty),
        ("*", WordsError::TooShort),
        ("*a*", WordsError::TooShort),
        ("**", WordsError::TooShort),
        ("!!", WordsError::TooShort),
        ("ho*la", WordsError::Wildcard),
        ("***hola", WordsError::Wildcard),
    ] {
        assert_eq!(words(text), Err(error), "{text}");
    }
    let long = "ñ".repeat(MAX_WORD);
    assert!(words(&long).is_ok());
    assert_eq!(words(&format!("{long}ñ")), Err(WordsError::TooLong));
    let many: Vec<_> = (10..10 + MAX_WORDS).map(|n| format!("p{n}")).collect();
    assert_eq!(words(&many.join(",")).unwrap().len(), MAX_WORDS);
    assert_eq!(
        words(&format!("{},otra", many.join(","))),
        Err(WordsError::TooMany)
    );
}

#[test]
fn wildcards_follow_the_documented_examples() {
    for (keyword, phrase, expected) in [
        ("cat", "a CAT here", Match::Yes),
        ("cat", "cat", Match::Yes),
        ("cat", "catch", Match::No),
        ("cat", "¡cat!", Match::Maybe),
        ("cat*", "catch", Match::Yes),
        ("cat*", "wildcat", Match::No),
        ("*cat", "wildcat", Match::Yes),
        ("*cat", "catch", Match::No),
        ("*cat*", "location", Match::Yes),
        ("the mat", "on the mat now", Match::Yes),
        ("the mat", "the mattress", Match::No),
        // La primera aparición no sirve y la siguiente se superpone.
        ("ana ana", "xana ana ana", Match::Yes),
        ("ñandú", "un ÑANDÚ", Match::Yes),
        ("*", "algo", Match::No),
        ("", "algo", Match::No),
    ] {
        assert_eq!(matches(keyword, phrase), expected, "{keyword} · {phrase}");
    }
}

#[test]
fn the_catalog_recognizes_invites_and_links() {
    let any = |list: &[&str], phrase: &str| list.iter().any(|k| matches(k, phrase) == Match::Yes);
    for phrase in ["entrá a discord.gg/abc", "(https://Discord.com/invite/abc)"] {
        assert!(any(&INVITES, phrase), "{phrase}");
    }
    assert!(!any(&INVITES, "hablemos en discord.com"));
    assert!(any(&LINKS, "mirá HTTPS://example.org"));
    assert!(!any(&LINKS, "mirá example.org"));
    for keyword in INVITES.iter().chain(&LINKS) {
        assert_eq!(words(keyword).unwrap(), [*keyword]);
    }
}

#[test]
fn mentions_are_counted_once_and_only_when_well_formed() {
    assert_eq!(mentions("<@1> <@!1> <@&1> <@2>"), 3);
    assert_eq!(mentions("@everyone <@> <@a> <@1 <#3>"), 0);
    assert_eq!(mentions("sin nada"), 0);
}
