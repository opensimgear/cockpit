use super::{Entry, Preferences};
use serde_json::{json, Value};

fn component<'a>(entry: &'a Entry, id: &str) -> Result<&'a Value, String> {
    if id.is_empty() || id.len() > 512 || id.chars().any(char::is_control) {
        return Err("Invalid remembered device identity.".into());
    }
    let row = entry.value["components"].as_array()
        .and_then(|rows| rows.iter().find(|row| row["id"] == id))
        .ok_or("The remembered device history changed. Inspect the current inventory again.")?;
    if matches!(row["type"].as_str(), Some("host" | "gateway")) || id.starts_with("gateway:") {
        return Err("This device requires topology cleanup before its history can be removed.".into());
    }
    Ok(row)
}

impl Preferences {
    pub(crate) fn device_history_preview(&self, id: &str) -> Result<Value, String> {
        let entry = self.read("remembered")?;
        let row = component(&entry, id)?;
        Ok(json!({"id":row["id"],"name":row["name"],"type":row["type"],
            "provider":row["provider"],"revision":entry.revision,"lastSeen":row["lastSeen"]}))
    }

    pub(crate) fn remove_device_history(&self, id: &str, expected: u64) -> Result<Value, String> {
        let mut entry = self.read("remembered")?;
        if entry.revision != expected {
            return Err("The remembered device history changed. Inspect the current inventory again.".into());
        }
        let row = component(&entry, id)?.clone();
        // A fresh connected sighting always clears this local-history tombstone.
        // The stored row is stale and cannot establish current provider presence.
        let signature = format!("history:{}:{}", entry.revision, row["lastSeen"]);
        let tombstone = json!({"signature":signature,"sawAbsent":true,"type":row["type"],
            "provider":row["provider"],"activityRecorded":true});
        entry.value["components"].as_array_mut().expect("validated inventory")
            .retain(|component| component["id"] != id);
        entry.value["forgotten"].as_object_mut().expect("validated inventory")
            .insert(id.into(), tombstone);
        let committed = self.write("remembered", expected, entry.value)?;
        Ok(json!({"id":id,"removed":true,"revision":committed.revision}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::persistence::ui::Database;

    fn setup() -> (tempfile::TempDir, Database, Preferences) {
        let root = crate::test_directory();
        let database = Database::for_namespace(&root.path().join("config.json")).unwrap();
        let preferences = Preferences::from_database(Ok(database.clone()));
        (root, database, preferences)
    }

    fn row(id: &str, kind: &str) -> Value {
        json!({"id":id,"name":"Remembered device","type":kind,"role":"","presence":"offline",
            "hidden":false,"enabled":true,"owner":null,"capture":"unknown","status":"Disconnected",
            "diagnostics":[],"connections":[],"targets":[],"evidence":["test:history"],"references":[],
            "firstSeen":10,"lastSeen":20,"observedAt":30,"provider":"controllers","stale":true,
            "forget":{"allowed":false,"reason":"Refresh first","effect":"Local metadata"}})
    }

    #[test]
    fn preview_removal_preserves_other_history_and_persists_a_reappearance_tombstone() {
        let (_root, database, preferences) = setup();
        let original_tombstone = json!({"signature":"existing","sawAbsent":false,"type":"controller","provider":"controllers"});
        preferences.write("remembered", 0, json!({"components":[row("selected", "controller"),row("retained", "controller")],
            "forgotten":{"old":original_tombstone}})).unwrap();
        assert_eq!(preferences.device_history_preview("selected").unwrap(), json!({"id":"selected",
            "name":"Remembered device","type":"controller","provider":"controllers","revision":1,"lastSeen":20}));
        let before = preferences.read("remembered").unwrap();
        assert_eq!(before.value["components"][0]["presence"], "unknown");
        assert_eq!(preferences.remove_device_history("selected", 1).unwrap(), json!({"id":"selected","removed":true,"revision":2}));
        let reopened = Preferences::from_database(Ok(database));
        let after = reopened.read("remembered").unwrap();
        assert_eq!(after.value["components"], json!([before.value["components"][1]]));
        assert_eq!(after.value["forgotten"]["old"], original_tombstone);
        assert_eq!(after.value["forgotten"]["selected"]["sawAbsent"], true);
        assert_eq!(after.value["forgotten"]["selected"]["activityRecorded"], true);
        assert!(after.value["forgotten"]["selected"]["signature"].is_string());
        assert!(reopened.device_history_preview("selected").unwrap_err().contains("changed"));
    }

    #[test]
    fn history_removal_rejects_stale_revision_and_aggregate_rows_before_writing() {
        let (_root, database, preferences) = setup();
        preferences.write("remembered", 0, json!({"components":[row("selected", "controller"),
            row("aggregate", "gateway"),row("host", "host"),row("gateway:fixed", "controller")],"forgotten":{}})).unwrap();
        preferences.write("remembered", 1, preferences.read("remembered").unwrap().value).unwrap();
        assert!(preferences.remove_device_history("selected", 1).unwrap_err().contains("changed"));
        for id in ["aggregate", "host", "gateway:fixed"] {
            assert!(preferences.device_history_preview(id).is_err());
            assert!(preferences.remove_device_history(id, 2).is_err());
        }
        for id in ["", "\n", "missing"] {
            assert!(preferences.device_history_preview(id).is_err());
            assert!(preferences.remove_device_history(id, 2).is_err());
        }
        assert_eq!(database.revision("inventory", "remembered").unwrap(), 2);
        assert_eq!(preferences.read("remembered").unwrap().value["components"].as_array().unwrap().len(), 4);
    }
}
