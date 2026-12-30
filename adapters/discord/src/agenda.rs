// SPDX-License-Identifier: AGPL-3.0-only
//! Persistencia de la agenda. Solo el adaptador conoce el formato de los IDs.
use std::sync::Arc;

use bot_application::schedule::{Reminder, Schedule};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};
use serenity::all::{ChannelId, InteractionId};

pub type Agenda = Schedule<InteractionId, ChannelId>;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    id: InteractionId,
    channel: ChannelId,
    due: i64,
    text: String,
}

pub fn serialize<S: Serializer>(agenda: &Agenda, output: S) -> Result<S::Ok, S::Error> {
    output.collect_seq(agenda.entries().iter().map(|entry| Saved {
        id: entry.id,
        channel: entry.channel,
        due: entry.due,
        text: entry.text.clone(),
    }))
}

pub fn deserialize<'de, D: Deserializer<'de>>(input: D) -> Result<Arc<Agenda>, D::Error> {
    let mut agenda = Agenda::default();
    for entry in Vec::<Saved>::deserialize(input)? {
        agenda
            .restore(Reminder {
                id: entry.id,
                channel: entry.channel,
                due: entry.due,
                text: entry.text,
            })
            .map_err(|_| D::Error::custom("Aviso duplicado, inválido o fuera de límite"))?;
    }
    Ok(Arc::new(agenda))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{fake::TestDir, settings::Store};
    use serenity::all::GuildId;
    use std::fs;

    #[tokio::test]
    async fn legacy_settings_accept_reminders_and_reject_corruption_without_overwriting() {
        let folder = TestDir::new("agenda");
        let file = folder.join("ajustes-42.json");
        fs::write(&file, r#"{"auto_role":"7"}"#).unwrap();
        let open = |id| Store::at(Some(&folder), GuildId::new(id));
        let store = open(42).unwrap();
        let snapshot = store.get().await;
        let id = InteractionId::new(u64::MAX);
        let channel = ChannelId::new(88);
        store
            .change(|settings| {
                Arc::make_mut(&mut settings.reminders)
                    .schedule(id, channel, 100, 3, "Torneo")
                    .unwrap();
            })
            .await
            .unwrap();
        assert!(snapshot.reminders.entries().is_empty());
        assert!(open(43).unwrap().get().await.reminders.entries().is_empty());
        let reopened = open(42).unwrap().get().await;
        assert_eq!(reopened.auto_role, snapshot.auto_role);
        assert_eq!(
            reopened.reminders.entries(),
            &[Reminder {
                id,
                channel,
                due: 280,
                text: "Torneo".into()
            }]
        );
        let mut json: serde_json::Value =
            serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        let saved = json["reminders"][0].clone();
        json["reminders"][0]["id"] = serde_json::json!("0");
        for bad in [json["reminders"].clone(), serde_json::json!([saved, saved])] {
            json["reminders"] = bad;
            let bytes = serde_json::to_vec(&json).unwrap();
            fs::write(&file, &bytes).unwrap();
            assert!(open(42).is_err());
            assert_eq!(fs::read(&file).unwrap(), bytes);
        }
    }
}
