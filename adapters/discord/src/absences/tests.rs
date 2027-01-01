// SPDX-License-Identifier: AGPL-3.0-only
use std::fs;

use serde_json::{Value, json};
use serenity::all::GuildId;

use super::*;
use crate::fake::{TestDir, command};

const NOW: i64 = 1_800_000_000;

async fn send(store: &CommunityStore, action: &str, options: Value, now: i64) -> String {
    let options = json!([{"name": action, "type": 1, "options": options}]);
    let users = json!({"users": {
        "104": {"id": "104", "username": "x"}, "300": {"id": "300", "username": "x"}
    }});
    run(&command("ausente", options, users), store, now).await
}

fn start(minutes: i64, reason: &str) -> Value {
    json!([
        {"name": "tiempo", "type": 4, "value": minutes},
        {"name": "motivo", "type": 3, "value": reason}
    ])
}

fn person(id: u64) -> Value {
    json!([{"name": "persona", "type": 6, "value": id.to_string()}])
}

#[tokio::test]
async fn an_absence_is_shown_until_it_ends_or_the_person_returns() {
    let dir = TestDir::new("ausente");
    let store = CommunityStore::open(&dir, GuildId::new(42), [7; 32]).unwrap();
    let text = send(
        &store,
        "activar",
        start(60, "Viaje **largo** @everyone"),
        NOW,
    )
    .await;
    assert!(
        text.contains("Cualquiera del servidor puede consultarlo"),
        "{text}"
    );
    let text = send(&store, "estado", person(104), NOW).await;
    assert!(
        text.contains("Viaje \\*\\*largo\\*\\* \\@everyone"),
        "{text}"
    );
    let none = send(&store, "estado", person(300), NOW).await;
    assert!(none.contains("no avisó ninguna ausencia"), "{none}");
    let late = send(&store, "estado", json!([]), NOW + 3600).await;
    assert_eq!(late, "No figurás ausente.");

    assert!(
        send(&store, "volver", json!([]), NOW)
            .await
            .starts_with("Listo")
    );
    assert_eq!(
        send(&store, "volver", json!([]), NOW).await,
        "No figurabas ausente."
    );
    for options in [start(61, "x"), start(60, &"🎂".repeat(51)), json!([])] {
        assert_eq!(send(&store, "activar", options, NOW).await, INVALID);
    }
    fs::create_dir(dir.join("comunidad-42.tmp")).unwrap();
    let text = send(&store, "activar", start(60, ""), NOW).await;
    assert_eq!(text, crate::community_store::FAILED);
    assert_eq!(
        send(&store, "estado", json!([]), NOW).await,
        "No figurás ausente."
    );
}
