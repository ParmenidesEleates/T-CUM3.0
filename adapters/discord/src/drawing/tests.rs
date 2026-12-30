// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::{
    Mode,
    fake::{self, Discord},
    gateway::explain,
    translate::with_footer,
};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

const PATH: &str = "POST /api/v10/channels/102/messages ";

fn command(action: DrawAction, options: Value) -> CommandInteraction {
    let name = match action {
        DrawAction::Raffle => "sorteo",
        DrawAction::Teams => "equipos",
    };
    fake::command(name, options, json!({}))
}

fn people(value: &str) -> Value {
    json!({"name": "participantes", "type": 3, "value": value})
}

fn number(name: &str, value: i64) -> Value {
    json!({"name": name, "type": 4, "value": value})
}

/// Resultado del comando, mensajes publicados y cantidad de pedidos que recibió Discord.
async fn run(
    status: u16,
    action: DrawAction,
    options: Value,
    source: impl FnMut() -> Option<u32>,
) -> (serenity::Result<String>, Vec<String>, usize) {
    let requests = Arc::new(AtomicUsize::new(0));
    let counter = requests.clone();
    let discord = Discord::start(move |_: &str, _: &str| {
        counter.fetch_add(1, Ordering::SeqCst);
        let failure = json!({"code": 0, "message": "x"});
        (
            status,
            if status == 200 {
                fake::message()
            } else {
                failure
            },
        )
    })
    .await;
    let command = command(action, options);
    let result = execute(&discord.http, &command, action, source).await;
    (result, discord.changes(), requests.load(Ordering::SeqCst))
}

fn sent(change: &str) -> Value {
    let body = change.strip_prefix(PATH);
    serde_json::from_str(body.unwrap_or_else(|| panic!("{change}")).trim_end()).unwrap()
}

#[tokio::test]
async fn a_raffle_publishes_only_its_winners_once_and_without_mentions() {
    let options = json!([
        number("ganadores", 2),
        people("Ana, Beto | @everyone | <@300> | **Caro**\\ | [d](https://example.org)")
    ]);
    // El segundo de cinco y después el cuarto de los que quedan.
    let mut values = [1, 3].into_iter();
    let (result, changes, requests) =
        run(200, DrawAction::Raffle, options, move || values.next()).await;
    assert_eq!(
        result.unwrap(),
        "Publiqué el sorteo en este canal: 2 personas ganadoras entre 5 participantes."
    );
    assert_eq!((changes.len(), requests), (1, 1), "{changes:?}");
    let body = sent(&changes[0]);
    // Los nombres van como código: Discord no los interpreta ni los convierte en menciones.
    assert_eq!(
        body["content"],
        "🎉 **Sorteo entre 5 participantes**\nGanaron:\n• `@everyone`\n• `[d](https://example.org)`"
    );
    assert_eq!(body["allowed_mentions"]["parse"], json!([]));
    for list in ["users", "roles"] {
        let allowed = &body["allowed_mentions"][list];
        assert!(allowed.is_null() || *allowed == json!([]), "{body}");
    }
    // Si Discord entrega dos veces la interacción, publica un solo resultado.
    assert_eq!(body["nonce"], "9000000000000000000");
    assert_eq!(body["enforce_nonce"], true);
}

#[tokio::test]
async fn one_person_wins_by_default() {
    let options = json!([people("Ana | Beto")]);
    let (result, changes, _) = run(200, DrawAction::Raffle, options, || Some(1)).await;
    assert_eq!(
        result.unwrap(),
        "Publiqué el sorteo en este canal: 1 persona ganadora entre 2 participantes."
    );
    assert_eq!(
        sent(&changes[0])["content"],
        "🎉 **Sorteo entre 2 participantes**\nGanó `Beto`"
    );
}

#[tokio::test]
async fn teams_are_private_and_never_contact_discord() {
    let options = json!([people("Ana|Beto|Caro|Dani|Eva"), number("cantidad", 2)]);
    let (result, _, requests) = run(200, DrawAction::Teams, options, || Some(0)).await;
    assert_eq!(
        result.unwrap(),
        "🧩 **5 participantes en 2 equipos**\n**Equipo 1** (3): `Ana`, `Caro`, `Eva`\n**Equipo 2** (2): `Beto`, `Dani`"
    );
    assert_eq!(requests, 0);
}

#[tokio::test]
async fn the_system_source_draws_real_results() {
    let discord = Discord::start(|_: &str, _: &str| (200, fake::message())).await;
    let teams = command(
        DrawAction::Teams,
        json!([people("Ana|Beto"), number("cantidad", 2)]),
    );
    let answer = super::run(&discord.http, &teams, DrawAction::Teams).await;
    let answer = answer.unwrap();
    assert!(
        answer.contains("`Ana`") && answer.contains("`Beto`"),
        "{answer}"
    );
    assert!(discord.changes().is_empty());
    let raffle = command(DrawAction::Raffle, json!([people("Ana|Beto")]));
    super::run(&discord.http, &raffle, DrawAction::Raffle)
        .await
        .unwrap();
    assert_eq!(discord.changes().len(), 1);
}

#[tokio::test]
async fn a_broken_random_source_publishes_nothing() {
    for (action, options) in [
        (DrawAction::Raffle, json!([people("Ana|Beto")])),
        (
            DrawAction::Teams,
            json!([people("Ana|Beto"), number("cantidad", 2)]),
        ),
    ] {
        let (result, _, requests) = run(200, action, options, || None).await;
        assert_eq!(result.unwrap(), NO_RANDOM);
        assert_eq!(requests, 0, "{action:?}");
    }
}

#[tokio::test]
async fn network_failures_are_reported_and_not_retried() {
    for (status, expected) in [
        (400, "No pude confirmar"),
        (403, "Discord no me lo permitió"),
        (500, "No pude confirmar"),
    ] {
        let options = json!([people("Ana|Beto")]);
        let (result, changes, _) = run(status, DrawAction::Raffle, options, || Some(0)).await;
        assert!(
            explain(result.unwrap_err()).starts_with(expected),
            "{status}"
        );
        assert_eq!(changes.len(), 1, "{status}: {changes:?}");
    }
}

#[tokio::test]
async fn invalid_options_are_rejected_without_contacting_discord() {
    use DrawAction::{Raffle, Teams};
    let (list, winners, teams) = (
        people("Ana|Beto|Caro"),
        number("ganadores", 1),
        number("cantidad", 2),
    );
    let mut cases = vec![
        // Faltan datos obligatorios.
        (Raffle, json!([])),
        (Raffle, json!([winners])),
        (Teams, json!([list])),
        (Teams, json!([teams])),
        // Un tipo distinto del registrado.
        (Raffle, json!([number("participantes", 1)])),
        (
            Raffle,
            json!([list, {"name": "ganadores", "type": 3, "value": "1"}]),
        ),
        (
            Teams,
            json!([list, {"name": "cantidad", "type": 10, "value": 2.0}]),
        ),
        (
            Teams,
            json!([{"name": "participantes", "type": 1, "options": [list]}, teams]),
        ),
    ];
    // Opciones repetidas, desconocidas o del otro comando.
    for extra in [&list, &winners, &teams, &number("otro", 1)] {
        cases.push((Raffle, json!([list, winners, extra])));
        cases.push((Teams, json!([list, teams, extra])));
    }
    for (action, options) in cases {
        let (result, _, requests) = run(200, action, options.clone(), || Some(0)).await;
        assert_eq!(result.unwrap(), INVALID, "{action:?} {options}");
        assert_eq!(requests, 0, "{action:?} {options}");
    }

    // Listas y cantidades que se explican para poder corregirlas.
    let long = format!("a|{}", "x".repeat(41));
    let thirty_one: Vec<String> = (0..31).map(|n| n.to_string()).collect();
    for (names, count, expected) in [
        ("Ana", 2, "Escribí entre 2 y 30 nombres"),
        (&thirty_one.join("|"), 2, "Escribí entre 2 y 30 nombres"),
        ("Ana||Beto", 2, "Hay un nombre vacío"),
        ("Ana|ana", 2, "Hay nombres repetidos"),
        ("Ana|Ana \u{200d}", 2, "Hay nombres repetidos"),
        ("Ana|\u{200d} Ana", 2, "Hay nombres repetidos"),
        ("Ana Lee|Ana \u{200d} Lee", 2, "Hay nombres repetidos"),
        (&long, 2, "Cada nombre admite hasta 40 unidades UTF-16"),
        (
            &format!("a|b{}", " ".repeat(398)),
            2,
            "La lista admite hasta 400 unidades UTF-16",
        ),
        // 15 letras y 13 emojis son 28 caracteres, pero ocupan 41 unidades.
        (
            &format!("a|{}{}", "x".repeat(15), "🎲".repeat(13)),
            2,
            "Cada nombre admite hasta 40 unidades UTF-16",
        ),
        ("Ana|\u{200d}", 2, "Hay caracteres invisibles"),
        ("Ana\n• `Beto`|Caro", 2, "Hay caracteres invisibles"),
        ("Ana`, `Beto|Caro", 2, "Los nombres no pueden llevar"),
        ("Ana|Beto", 3, "Hay menos participantes"),
        ("Ana|Beto", 0, INVALID),
        ("Ana|Beto", 11, INVALID),
        ("Ana|Beto", i64::MIN, INVALID),
    ] {
        for (action, quantity) in [(Raffle, "ganadores"), (Teams, "cantidad")] {
            let options = json!([people(names), number(quantity, count)]);
            let (result, _, requests) = run(200, action, options, || Some(0)).await;
            let answer = result.unwrap();
            assert!(answer.starts_with(expected), "{names:?} {count}: {answer}");
            assert_eq!(requests, 0, "{names:?} {count}");
        }
    }
}

#[tokio::test]
async fn the_longest_results_fit_in_one_message() {
    // 30 nombres que ocupan las 400 unidades de la lista, junto con el pie más largo.
    let names: Vec<String> = (0..30)
        .map(|n| format!("{n:02}{}", "x".repeat(if n < 11 { 11 } else { 10 })))
        .collect();
    let list = names.join("|");
    assert_eq!(list.len(), 400);
    let options = json!([people(&list), number("cantidad", 10)]);
    let (result, _, _) = run(200, DrawAction::Teams, options, || Some(0)).await;
    let answer = result.unwrap();
    let mut url = String::from("https://example.org/");
    url.push_str(&"a".repeat(1024 - url.len()));
    let full = with_footer(answer.clone(), &Mode::Public(url.parse().unwrap()));
    assert!(full.starts_with(&answer), "{full}");
    assert!(full.encode_utf16().count() <= 2000);

    let wide: Vec<String> = (0..9).map(|n| format!("{n}{}", "x".repeat(39))).collect();
    let options = json!([people(&wide.join("|")), number("ganadores", 9)]);
    let (_, changes, _) = run(200, DrawAction::Raffle, options, || Some(0)).await;
    let content = sent(&changes[0])["content"].as_str().unwrap().to_owned();
    assert!(wide.iter().all(|name| content.contains(name.as_str())));
    assert!(content.encode_utf16().count() <= 2000);
}

#[test]
fn registered_options_match_what_is_accepted() {
    let thirty: Vec<String> = (0..30).map(|n| n.to_string()).collect();
    for action in [DrawAction::Raffle, DrawAction::Teams] {
        let registered = json!(options(action));
        let registered = registered.as_array().unwrap();
        for option in registered {
            let description = option["description"].as_str().unwrap();
            assert!(description.chars().count() <= 100, "{description}");
        }
        // Discord exige que las opciones obligatorias vayan primero.
        assert!(registered.is_sorted_by_key(|option| option["required"] != true));
        assert_eq!(registered[0]["max_length"], 400);
        for limit in ["min_value", "max_value"] {
            let count = registered[1][limit].as_i64().unwrap();
            let name = registered[1]["name"].as_str().unwrap();
            let sent = json!([people(&thirty.join("|")), number(name, count)]);
            assert!(
                parse(&command(action, sent), action).is_ok(),
                "{name} {count}"
            );
        }
    }
}
