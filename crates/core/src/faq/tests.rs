// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

const NOW: i64 = 1_800_000_000;

fn write<'a>(question: &'a str, answer: &'a str) -> (Option<&'a str>, Option<&'a str>) {
    (Some(question), Some(answer))
}

#[test]
fn a_suggestion_is_published_only_when_the_team_approves_it() {
    let mut faq = Faq::default();
    faq.suggest(7, "¿Cómo entro?", None, NOW).unwrap();
    assert!(faq.search("entro").is_empty() && faq.entries().is_empty());
    let id = faq.suggestions()[0].id;
    // No propuso una respuesta. La tiene que escribir el equipo.
    assert_eq!(
        faq.create((None, None), Some(id), NOW),
        Err(Error::InvalidAnswer)
    );
    assert_eq!(faq.suggestions().len(), 1);
    let entry = faq
        .create((None, Some("Por la puerta")), Some(id), NOW)
        .unwrap();
    assert!(faq.suggestions().is_empty());
    assert_eq!(faq.entries()[0].question, "¿Cómo entro?");

    faq.suggest(7, "Entrar", Some("Por la ventana"), NOW)
        .unwrap();
    let id = faq.suggestions()[0].id;
    faq.edit(entry, (None, None), Some(id), NOW).unwrap();
    assert_eq!(faq.entries()[0].answer, "Por la ventana");
    assert_eq!(faq.entries()[0].question, "¿Cómo entro?");
    assert_eq!(
        faq.create((None, None), Some(id), NOW),
        Err(Error::NoSuggestion)
    );
    assert_eq!(faq.edit(entry, (None, None), None, NOW), Err(Error::Same));
    assert_eq!(
        faq.create(write("¿COMO entro?", "x"), None, NOW),
        Err(Error::Taken(entry))
    );
}

#[test]
fn the_search_ignores_case_and_accents_and_sorts_by_similarity() {
    let mut faq = Faq::default();
    faq.create(
        write("¿Dónde están las reglas?", "En el canal de información"),
        None,
        NOW,
    )
    .unwrap();
    faq.create(
        write("¿Cómo pido un rol?", "Leé las reglas y usá el panel"),
        None,
        NOW,
    )
    .unwrap();
    let found = |text: &str| faq.search(text).iter().map(|e| e.id).collect::<Vec<_>>();
    assert_eq!(found("REGLAS"), [1, 2]);
    assert_eq!(found("informacion"), [1]);
    assert_eq!(found("como pido"), [2]);
    assert_eq!(found(""), [1, 2]);
    assert!(found("pizza").is_empty() && found("???").is_empty());
}

#[test]
fn suggestions_have_a_limit_a_term_and_leave_with_the_person() {
    let mut faq = Faq::default();
    for index in 0..PER_PERSON {
        faq.suggest(7, &format!("P{index}"), None, NOW).unwrap();
    }
    assert_eq!(faq.suggest(7, "Otra", None, NOW), Err(Error::Patience));
    assert_eq!(faq.suggest(8, "Otra", None, 0), Err(Error::Clock));
    faq.suggest(8, "Otra", None, NOW + 1).unwrap();
    assert_eq!(
        faq.create((None, Some("a")), Some(4), NOW + 1 + TERM),
        Err(Error::NoSuggestion)
    );
    assert!(!faq.depart(7, NOW - 1) && faq.depart(7, NOW));
    assert!(!faq.expire(NOW + TERM) && faq.expire(NOW + 1 + TERM));
    for person in 1..=MAX_SUGGESTIONS as u64 {
        faq.suggest(person, "Otra", None, NOW).unwrap();
    }
    assert_eq!(faq.suggest(999, "Otra", None, NOW), Err(Error::Full));
}

#[test]
fn numbers_are_never_reused_and_impossible_data_is_rejected() {
    let mut faq = Faq::default();
    faq.create(write("a", "b"), None, NOW).unwrap();
    faq.remove(1).unwrap();
    assert_eq!(faq.remove(1), Err(Error::NotFound));
    assert_eq!(faq.create(write("a", "b"), None, NOW), Ok(2));
    assert_eq!(
        faq.create(write("c", ""), None, NOW),
        Err(Error::InvalidAnswer)
    );
    let long = "🍰".repeat(MAX_QUESTION / 2 + 1);
    assert_eq!(
        faq.create(write(&long, "b"), None, NOW),
        Err(Error::InvalidQuestion)
    );
    faq.suggest(7, "P", None, NOW).unwrap();
    let (entries, suggestions) = (faq.entries().to_vec(), faq.suggestions().to_vec());
    assert!(Faq::restore(3, entries.clone(), suggestions.clone()).is_ok());
    assert!(Faq::restore(2, entries.clone(), suggestions.clone()).is_err());
    let twice = [entries.clone(), entries.clone()].concat();
    assert!(Faq::restore(3, twice, Vec::new()).is_err());
    let mut clash = suggestions;
    clash[0].id = 2;
    assert!(Faq::restore(3, entries, clash).is_err());
    assert_eq!(faq.reject(3), Ok(()));
    assert_eq!(faq.reject(3), Err(Error::NoSuggestion));
}
