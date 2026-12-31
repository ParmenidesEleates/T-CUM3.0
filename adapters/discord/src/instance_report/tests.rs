// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::{
    diagnostic_checks::{BotFinding, Feature},
    settings::{Settings, Store},
};
use serenity::all::Permissions;

fn finding(granted: Permissions, lacking: Vec<(Permissions, Vec<Feature>)>) -> ServerFinding {
    ServerFinding {
        bot: Some(BotFinding {
            granted,
            lacking,
            below: 3,
        }),
        roles: 7,
    }
}

#[test]
fn the_server_review_never_asks_for_administrator() {
    let unknown = server(&ServerFinding {
        bot: None,
        roles: 7,
    });
    assert!(unknown.contains("no significa denegado"), "{unknown}");
    let excessive = server(&finding(Permissions::ADMINISTRATOR, vec![]));
    assert!(excessive.contains("no lo necesita"), "{excessive}");
    let lacking = vec![(Permissions::BAN_MEMBERS, vec![Feature::Ban])];
    let text = server(&finding(Permissions::VIEW_CHANNEL, lacking));
    assert!(
        text.contains("**Banear miembros** · afecta a `/banear`"),
        "{text}"
    );
    assert!(text.contains("3 de 7 roles"), "{text}");
    let fine = server(&finding(Permissions::VIEW_CHANNEL, vec![]));
    assert!(fine.starts_with("**El bot tiene todos"), "{fine}");
}

#[test]
fn a_wrong_clock_is_not_reported_as_a_delay() {
    let fine = describe_latency(Some(80), 120);
    assert!(fine.contains("80 ms") && fine.contains("120 ms"), "{fine}");
    for waited in [-5, 3001, i64::MAX] {
        let text = describe_latency(Some(80), waited);
        assert!(text.contains("hora del equipo"), "{text}");
    }
    assert!(describe_latency(Some(1001), 0).contains("lenta"));
    let silent = describe_latency(None, 0);
    assert!(
        silent.contains("no respondió") && !silent.contains("Ida"),
        "{silent}"
    );
}

#[tokio::test]
async fn storage_reports_what_is_missing_without_paths() {
    let store = Store::fixed(Settings::default());
    let instance = Instance {
        store: &store,
        sees_members: true,
        birthdays: true,
        cases: false,
        history: false,
        grants: Some(4),
    };
    let text = storage(&instance).await;
    assert!(text.starts_with("**Falta una parte"), "{text}");
    assert!(text.contains("Soporte: no disponible"), "{text}");
    assert!(text.contains("disponible, 4 de 40"), "{text}");
    assert!(text.contains(crate::settings::UNSAVED), "{text}");
    assert!(text.contains("0 de 50"), "{text}");
}
