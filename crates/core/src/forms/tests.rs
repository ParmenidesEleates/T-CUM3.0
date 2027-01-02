// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

const NOW: i64 = 1_800_000_000;

fn field(name: &str, required: bool) -> Field {
    Field {
        name: name.into(),
        max: 20,
        required,
    }
}

fn open() -> (Forms, (u64, u32)) {
    let mut forms = Forms::default();
    forms
        .create(1, "Equipo de eventos", "Sumate", 20, 10)
        .unwrap();
    forms
        .set_field("equipo de EVENTOS", field("¿Por qué?", true), NOW)
        .unwrap();
    forms
        .set_field("Equipo de eventos", field("Horario", false), NOW)
        .unwrap();
    let form = forms.publish("Equipo de eventos").unwrap();
    (forms, (form.id, form.version))
}

fn answers(one: &str, two: &str) -> [String; 2] {
    [one.into(), two.into()]
}

#[test]
fn one_answer_per_person_can_be_replaced_or_withdrawn() {
    let (mut forms, seen) = open();
    assert_eq!(
        forms.submit(seen, 7, &answers(" Porque sí ", ""), NOW),
        Ok(false)
    );
    assert_eq!(
        forms.submit(seen, 7, &answers("Otra", "Tarde"), NOW + 1),
        Ok(true)
    );
    assert_eq!(
        forms.submit(seen, 8, &answers("Yo", "\u{200b}"), NOW),
        Ok(false)
    );
    let form = forms.find(seen.0).unwrap();
    assert_eq!(form.replies.len(), 2);
    assert_eq!(form.reply_of(7).unwrap().answers, ["Otra", "Tarde"]);
    assert_eq!(form.reply_of(8).unwrap().answers, ["Yo", ""]);
    forms.close("equipo de eventos").unwrap();
    assert_eq!(
        forms.submit(seen, 7, &answers("Otra", ""), NOW),
        Err(Error::Closed)
    );
    // Cerrarlo no impide retirar lo propio.
    assert_eq!(forms.withdraw(seen.0, 7), Ok(()));
    assert_eq!(forms.withdraw(seen.0, 7), Err(Error::NotFound));
    assert_eq!(
        forms.publish("Equipo de eventos").err(),
        Some(Error::Closed)
    );
    assert_eq!(forms.remove("Equipo de eventos"), Ok(1));
    assert_eq!(
        forms.submit(seen, 7, &answers("Otra", ""), NOW),
        Err(Error::NotFound)
    );
    // El número de uno borrado no vuelve.
    forms.create(2, "Otro", "Sumate", 20, 10).unwrap();
    assert_ne!(forms.named("otro").unwrap().id, seen.0);
}

#[test]
fn an_edited_form_rejects_what_was_written_for_the_previous_version() {
    let (mut forms, seen) = open();
    forms
        .set_field("Equipo de eventos", field("horario", true), NOW)
        .unwrap();
    assert_eq!(forms.find(seen.0).unwrap().fields.len(), 2);
    assert_eq!(
        forms.submit(seen, 7, &answers("a", "b"), NOW),
        Err(Error::Stale)
    );
    let now = (seen.0, forms.find(seen.0).unwrap().version);
    assert_eq!(
        forms.submit(now, 7, &answers("a", "b"), NOW),
        Err(Error::Draft)
    );
    forms.publish("Equipo de eventos").unwrap();
    assert_eq!(
        forms.submit(now, 7, &answers("a", ""), NOW),
        Err(Error::Missing(1))
    );
    assert_eq!(
        forms.submit(now, 7, &answers("a", &"🍰".repeat(11)), NOW),
        Err(Error::TooLong(1))
    );
    assert_eq!(forms.submit(now, 7, &["a".into()], NOW), Err(Error::Stale));
    assert_eq!(
        forms.submit(now, 7, &answers("a", "b"), 0),
        Err(Error::Clock)
    );
    forms.submit(now, 7, &answers("a", "b"), NOW).unwrap();
    let edit = forms.set_field("Equipo de eventos", field("Edad", true), NOW);
    assert_eq!(edit, Err(Error::HasReplies));
    // Cuando vencen las respuestas se puede volver a editar.
    let later = NOW + 10 * DAY;
    forms
        .drop_field("Equipo de eventos", "HORARIO", later)
        .unwrap();
    assert_eq!(forms.find(seen.0).unwrap().fields.len(), 1);
}

#[test]
fn answers_expire_and_leave_with_the_person() {
    let (mut forms, seen) = open();
    for person in [7, 8, 9] {
        let at = NOW + i64::try_from(person).unwrap();
        forms.submit(seen, person, &answers("a", ""), at).unwrap();
    }
    assert!(!forms.expire(NOW + 7 + 10 * DAY - 1));
    assert!(forms.expire(NOW + 7 + 10 * DAY));
    assert!(!forms.depart(8, NOW + 7) && forms.depart(8, NOW + 8));
    assert_eq!(forms.find(seen.0).unwrap().replies.len(), 1);
}

#[test]
fn secrets_cannot_be_asked() {
    for name in [
        "Contraseña",
        "tu CONTRASENIA de Discord",
        "Password",
        "Clave de la cuenta",
        "Discord-token",
        "Código de verificación",
        "Número de tarjeta",
        "pin",
        "Frase semilla",
    ] {
        assert!(asks_for_a_secret(name), "{name}");
        let (mut forms, _) = open();
        let result = forms.set_field("Equipo de eventos", field(name, true), NOW);
        assert_eq!(result, Err(Error::Secret), "{name}");
    }
    for name in ["Pingüinos", "Tu código postal", "Opinión", "Experiencia"] {
        assert!(!asks_for_a_secret(name), "{name}");
    }
}

#[test]
fn limits_and_impossible_data_are_rejected() {
    let (forms, seen) = open();
    let all = forms.entries();
    assert!(Forms::restore(all.to_vec()).is_ok());
    let broken: [fn(&mut Form); 8] = [
        |form| form.role = 0,
        |form| form.version = 0,
        |form| form.days = MAX_DAYS + 1,
        |form| form.name = " a".into(),
        |form| form.fields.clear(),
        |form| form.fields[1] = form.fields[0].clone(),
        |form| form.fields[0].max = MAX_ANSWER + 1,
        |form| {
            form.replies.push(Reply {
                person: 1,
                at: 1,
                answers: vec![],
            });
        },
    ];
    for edit in broken {
        let mut all = all.to_vec();
        edit(&mut all[0]);
        assert!(Forms::restore(all).is_err());
    }
    assert!(Forms::restore([all, all].concat()).is_err());

    let mut forms = Forms::default();
    assert_eq!(forms.create(1, "a", "b", 1, 0), Err(Error::InvalidTerm));
    assert_eq!(forms.create(1, "", "b", 1, 1), Err(Error::InvalidName));
    for index in 0..MAX_FORMS {
        forms
            .create(index as u64 + 1, &format!("F{index}"), "b", 1, 1)
            .unwrap();
    }
    assert_eq!(forms.create(1, "f0", "b", 1, 1), Err(Error::Taken));
    assert_eq!(forms.create(1, "otro", "b", 1, 1), Err(Error::Full));
    assert_eq!(forms.publish("f0").err(), Some(Error::NoFields));
    for index in 0..MAX_FIELDS {
        forms
            .set_field("f0", field(&format!("c{index}"), false), NOW)
            .unwrap();
    }
    assert_eq!(
        forms.set_field("f0", field("más", false), NOW),
        Err(Error::Full)
    );
    let (mut forms, _) = open();
    for person in 1..=MAX_REPLIES as u64 {
        forms.submit(seen, person, &answers("a", ""), NOW).unwrap();
    }
    assert_eq!(
        forms.submit(seen, 999, &answers("a", ""), NOW),
        Err(Error::Full)
    );
    assert_eq!(forms.submit(seen, 1, &answers("b", ""), NOW), Ok(true));
}
