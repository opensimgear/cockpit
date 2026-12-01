use super::{Entry, Preferences};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

const CHANGED: &str = "The remembered gateway history changed. Inspect the current inventory again.";

struct Plan {
    retained: Vec<Value>,
    removed: BTreeMap<String, Value>,
    changed: BTreeMap<String, Value>,
    sources: BTreeSet<String>,
    modules: BTreeSet<String>,
    removed_modules: BTreeSet<String>,
}

fn owns_gateway(target: &Value, id: &str) -> bool {
    target["gatewayId"].as_str().is_some_and(|gateway|
        gateway == id || format!("gateway:{gateway}") == id)
}

fn plan(entry: &Entry, id: &str) -> Result<Plan, String> {
    if !id.starts_with("gateway:") || id.len() <= 8 || id.len() > 512 || id.chars().any(char::is_control) {
        return Err("Choose an exact remembered gateway identity.".into());
    }
    let rows = entry.value["components"].as_array().ok_or(CHANGED)?;
    let root = rows.iter().find(|row| row["id"] == id && row["type"] == "gateway").ok_or(CHANGED)?;
    if root["hidden"] == true { return Err("A hidden gateway cannot have its history removed.".into()); }
    // This approval covers one gateway graph. Other tombstones are reconciled
    // independently and cannot add unrelated rows to this cleanup.
    let gateways = BTreeSet::from([id.to_owned()]);
    let mut suppressed = gateways.clone();
    let mut retained = rows.clone();
    let mut removed = BTreeMap::new();
    let originals: BTreeMap<_, _> = rows.iter().map(|row| (row["id"].as_str().unwrap(), row)).collect();
    loop {
        let mut orphaned = false;
        let mut next = Vec::new();
        for mut row in retained {
            let row_id = row["id"].as_str().unwrap().to_owned();
            if suppressed.contains(&row_id) {
                removed.insert(row_id, row);
                continue;
            }
            let connections: Vec<_> = row["connections"].as_array().unwrap().iter()
                .filter(|connection| !["from", "to"].iter().any(|key|
                    suppressed.contains(connection[*key].as_str().unwrap())))
                .cloned().collect();
            let targets: Vec<_> = row["targets"].as_array().unwrap().iter().filter(|target|
                target["gatewayId"].as_str().is_none_or(|gateway|
                    !gateways.contains(gateway) && !gateways.contains(&format!("gateway:{gateway}"))))
                .cloned().collect();
            if connections.len() == row["connections"].as_array().unwrap().len()
                && targets.len() == row["targets"].as_array().unwrap().len() {
                next.push(row);
                continue;
            }
            if connections.is_empty() && targets.is_empty() {
                suppressed.insert(row_id.clone());
                removed.insert(row_id, row);
                orphaned = true;
                continue;
            }
            let evidence: Vec<_> = row["evidence"].as_array().unwrap().iter().filter(|evidence|
                !gateways.iter().any(|gateway| evidence.as_str().unwrap()
                    .starts_with(&format!("route:{}/", gateway.strip_prefix("gateway:").unwrap_or(gateway)))))
                .cloned().collect();
            if row["provider"] == "gateways" && !targets.iter().any(|target| target["kind"] == "module") {
                if targets.iter().any(|target| target["kind"] == "usb") { row["provider"] = json!("usb"); }
                else if targets.iter().any(|target| target["kind"] == "controller") { row["provider"] = json!("controllers"); }
            }
            row["connections"] = json!(connections);
            row["targets"] = json!(targets);
            row["evidence"] = json!(evidence);
            next.push(row);
        }
        retained = next;
        if !orphaned { break; }
    }
    for (row_id, row) in &mut removed {
        *row = (*originals[row_id.as_str()]).clone();
        if row["hidden"] == true {
            return Err("A hidden child still depends on this gateway. Refresh its visibility before removing gateway history.".into());
        }
    }
    let changed: BTreeMap<_, _> = retained.iter().filter(|row|
        originals[row["id"].as_str().unwrap()] != *row)
        .map(|row| (row["id"].as_str().unwrap().to_owned(), row.clone())).collect();
    let mut sources = BTreeSet::new();
    let mut modules = BTreeSet::new();
    let mut removed_modules = BTreeSet::new();
    for row_id in removed.keys().chain(changed.keys()) {
        let row = originals[row_id.as_str()];
        sources.insert(row_id.clone());
        if let Some(resource) = row_id.strip_prefix("resource:") { sources.insert(resource.into()); }
        for target in row["targets"].as_array().unwrap() {
            let source = target["id"].as_str().unwrap();
            sources.insert(source.into());
            if target["kind"] == "module" && owns_gateway(target, id) {
                modules.insert(source.into());
                if removed.contains_key(row_id) { removed_modules.insert(source.into()); }
            }
        }
        for evidence in row["evidence"].as_array().unwrap() {
            if let Some(source) = evidence.as_str().unwrap().strip_prefix("binding-source:") {
                if !source.is_empty() { sources.insert(source.into()); }
            }
        }
    }
    Ok(Plan { retained, removed, changed, sources, modules, removed_modules })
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
        json!({"id":id,"name":id,"type":kind,"role":"","presence":"offline",
            "hidden":false,"enabled":true,"owner":null,"capture":"unknown","status":"Disconnected",
            "diagnostics":[],"connections":[],"targets":[],"evidence":[],"references":[],
            "firstSeen":10,"lastSeen":20,"observedAt":30,"provider":"gateways","stale":true,
            "forget":{"allowed":true,"reason":"","effect":"Local metadata"}})
    }
    fn connection(id: &str, from: &str, to: &str, transport: &str) -> Value {
        json!({"id":id,"from":from,"to":to,"transport":transport,"current":false})
    }
    fn gateway() -> Value {
        let mut row = row("gateway:old", "gateway");
        row["targets"] = json!([{"kind":"gateway","id":"old"}]);
        row["connections"] = json!([connection("gateway-usb", "host", "gateway:old", "usb")]);
        row
    }
    fn child(id: &str, module: &str) -> Value {
        let mut row = row(id, "osg");
        row["targets"] = json!([{"kind":"module","id":module,"gatewayId":"old"}]);
        row["connections"] = json!([connection("panel-can", "gateway:old", id, "can")]);
        row["evidence"] = json!([format!("route:old/{module}"),"physical-identity","binding-source:facade"]);
        row["references"] = json!([{"kind":"binding","id":"saved/radio","name":"Flight / radio"}]);
        row
    }

    #[test]
    fn gateway_history_recursively_prunes_orphans_in_one_cas_and_reopens_local_tombstones() {
        let (_root, database, preferences) = setup();
        let mut downstream = row("software:dependent", "integration");
        downstream["connections"] = json!([connection("dependent", "module:old/sole", "software:dependent", "software")]);
        let existing = json!({"signature":"unchanged","sawAbsent":false,"type":"controller","provider":"controllers"});
        preferences.write("remembered", 0, json!({"components":[downstream,child("module:old/sole","sole"),
            gateway(),row("unrelated","controller")],"forgotten":{"existing":existing}})).unwrap();
        let preview = preferences.gateway_history_preview("gateway:old").unwrap();
        assert_eq!(preview["removedIds"], json!(["gateway:old","module:old/sole","software:dependent"]));
        assert_eq!(preview["retainedIds"], json!([]));
        assert_eq!(preview["relatedModuleIds"], json!(["sole"]));
        assert_eq!(preview["removedModuleIds"], json!(["sole"]));
        assert_eq!(preview["relatedSourceIds"], json!(["facade","gateway:old","module:old/sole","old","software:dependent","sole"]));
        assert_eq!(database.revision("inventory","remembered").unwrap(), 1);
        let receipt = preferences.remove_gateway_history("gateway:old", 1).unwrap();
        assert_eq!(receipt["removedIds"], preview["removedIds"]);
        assert_eq!(receipt["revision"], 2);
        assert_eq!(receipt["removed"], true);
        let reopened = Preferences::from_database(Ok(database));
        let memory = reopened.read("remembered").unwrap();
        assert_eq!(memory.value["components"].as_array().unwrap().len(), 1);
        assert_eq!(memory.value["components"][0]["id"], "unrelated");
        assert_eq!(memory.value["components"][0]["presence"], "unknown");
        assert_eq!(memory.value["forgotten"]["existing"], existing);
        for id in preview["removedIds"].as_array().unwrap() {
            let stone = &memory.value["forgotten"][id.as_str().unwrap()];
            assert_eq!(stone["sawAbsent"], true);
            assert_eq!(stone["activityRecorded"], true);
            assert!(stone["signature"].is_string());
        }
        assert!(reopened.remove_gateway_history("gateway:old", 1).unwrap_err().contains("changed"));
    }

    #[test]
    fn gateway_history_preserves_independent_usb_and_other_gateway_routes_and_binding_references() {
        let (_root, _, preferences) = setup();
        let mut usb = child("resource:physical", "panel");
        usb["targets"].as_array_mut().unwrap().extend([
            json!({"kind":"usb","id":"serial"}),json!({"kind":"controller","id":"hid-interface"})]);
        usb["connections"].as_array_mut().unwrap().push(connection("panel-usb","host","resource:physical","usb"));
        usb["evidence"].as_array_mut().unwrap().push(json!("usb-serial"));
        let mut dual = child("resource:dual", "first-module");
        dual["targets"][0]["gatewayId"] = json!("gateway:old");
        dual["targets"].as_array_mut().unwrap().push(json!({"kind":"module","id":"other-module","gatewayId":"other"}));
        dual["connections"].as_array_mut().unwrap().push(connection("other-can","gateway:other","resource:dual","can"));
        let mut other = row("gateway:other", "gateway");
        other["targets"] = json!([{"kind":"gateway","id":"other"}]);
        preferences.write("remembered",0,json!({"components":[gateway(),other,usb.clone(),dual.clone(),
            row("unrelated","controller")],"forgotten":{}})).unwrap();
        let preview = preferences.gateway_history_preview("gateway:old").unwrap();
        assert_eq!(preview["removedIds"], json!(["gateway:old"]));
        assert_eq!(preview["retainedIds"], json!(["resource:dual","resource:physical"]));
        assert_eq!(preview["relatedModuleIds"], json!(["first-module","panel"]));
        assert_eq!(preview["removedModuleIds"], json!([]));
        for source in ["physical","dual","facade","serial","hid-interface","other-module"] {
            assert!(preview["relatedSourceIds"].as_array().unwrap().contains(&json!(source)));
        }
        preferences.remove_gateway_history("gateway:old",1).unwrap();
        let memory = preferences.read("remembered").unwrap().value;
        let rows = memory["components"].as_array().unwrap();
        let retained = rows.iter().find(|row|row["id"]=="resource:physical").unwrap();
        assert_eq!(retained["provider"], "usb");
        assert_eq!(retained["connections"],json!([connection("panel-usb","host","resource:physical","usb")]));
        assert_eq!(retained["targets"], json!([{"kind":"usb","id":"serial"},{"kind":"controller","id":"hid-interface"}]));
        assert_eq!(retained["evidence"],json!(["physical-identity","binding-source:facade","usb-serial"]));
        assert_eq!(retained["references"],usb["references"]);
        let retained = rows.iter().find(|row|row["id"]=="resource:dual").unwrap();
        assert_eq!(retained["targets"],json!([{"kind":"module","id":"other-module","gatewayId":"other"}]));
        assert_eq!(retained["references"],dual["references"]);
        assert_eq!(retained["provider"],"gateways");
        assert_eq!(memory["forgotten"].as_object().unwrap().len(),1);
    }

    #[test]
    fn gateway_history_rejects_stale_cas_hidden_orphans_and_non_gateway_rows_without_writing() {
        for hidden in ["gateway:old", "resource:panel"] {
            let (_root,database,preferences)=setup();
            let mut rows=vec![gateway(),child("resource:panel","panel")];
            rows.iter_mut().find(|row|row["id"]==hidden).unwrap()["hidden"]=json!(true);
            preferences.write("remembered",0,json!({"components":rows,"forgotten":{}})).unwrap();
            assert!(preferences.gateway_history_preview("gateway:old").unwrap_err().contains("hidden"));
            assert!(preferences.remove_gateway_history("gateway:old",1).is_err());
            assert_eq!(database.revision("inventory","remembered").unwrap(),1);
        }
        let (_root,database,preferences)=setup();
        preferences.write("remembered",0,json!({"components":[gateway(),row("gateway:fake","controller"),
            row("bare","gateway")],"forgotten":{}})).unwrap();
        preferences.write("remembered",1,preferences.read("remembered").unwrap().value).unwrap();
        assert!(preferences.remove_gateway_history("gateway:old",1).unwrap_err().contains("changed"));
        for id in ["gateway:fake","bare","gateway:","gateway:missing","", "gateway:\n"] {
            assert!(preferences.gateway_history_preview(id).is_err());
            assert!(preferences.remove_gateway_history(id,2).is_err());
        }
        assert_eq!(database.revision("inventory","remembered").unwrap(),2);
    }

    #[test]
    fn gateway_history_preserves_unrelated_tombstoned_graphs_and_hidden_independent_routes() {
        let (_root,_,preferences)=setup();
        let mut retained=child("resource:controller","selected-module");
        retained["hidden"]=json!(true);
        retained["targets"].as_array_mut().unwrap().push(json!({"kind":"controller","id":"hid"}));
        let mut previous=child("module:previous/panel","previous-module");
        previous["targets"]=json!([{"kind":"module","id":"previous-module","gatewayId":"previous"}]);
        previous["connections"]=json!([connection("previous-can","gateway:previous","module:previous/panel","can")]);
        let mut bare=child("module:bare/panel","bare-module");
        bare["targets"]=json!([{"kind":"module","id":"bare-module","gatewayId":"bare-retired"}]);
        bare["connections"]=json!([connection("bare-can","bare-retired","module:bare/panel","can")]);
        let mut previous_gateway=row("gateway:previous","gateway");
        previous_gateway["targets"]=json!([{"kind":"gateway","id":"previous"}]);
        preferences.write("remembered",0,json!({"components":[gateway(),retained,previous.clone(),bare.clone(),previous_gateway.clone()],"forgotten":{
            "gateway:previous":{"signature":"previous","sawAbsent":false},
            "bare-retired":{"signature":"bare","sawAbsent":false,"type":"gateway"}}})).unwrap();
        let preview=preferences.gateway_history_preview("gateway:old").unwrap();
        assert_eq!(preview["removedIds"],json!(["gateway:old"]));
        assert_eq!(preview["retainedIds"],json!(["resource:controller"]));
        assert_eq!(preview["relatedModuleIds"],json!(["selected-module"]));
        assert_eq!(preview["removedModuleIds"],json!([]));
        preferences.remove_gateway_history("gateway:old",1).unwrap();
        let saved=preferences.read("remembered").unwrap().value;
        assert_eq!(saved["components"][0]["provider"],"controllers");
        assert_eq!(saved["components"][0]["hidden"],true);
        assert_eq!(saved["components"][0]["references"],json!([{"kind":"binding","id":"saved/radio","name":"Flight / radio"}]));
        assert_eq!(saved["forgotten"]["gateway:previous"],json!({"signature":"previous","sawAbsent":false}));
        assert_eq!(saved["forgotten"]["bare-retired"],json!({"signature":"bare","sawAbsent":false,"type":"gateway"}));
        let rows=saved["components"].as_array().unwrap();
        for expected in [previous,bare,previous_gateway] {
            let actual=rows.iter().find(|row|row["id"]==expected["id"]).unwrap();
            // The common validator only clears transient observed state.
            assert_eq!(actual["targets"],expected["targets"]);
            assert_eq!(actual["connections"],expected["connections"]);
            assert_eq!(actual["references"],expected["references"]);
            assert!(!preview["relatedSourceIds"].as_array().unwrap().contains(&expected["id"]));
        }
    }
}

impl Plan {
    fn preview(&self, id: &str, revision: u64) -> Value {
        json!({"id":id,"revision":revision,"removedIds":self.removed.keys().collect::<Vec<_>>(),
            "retainedIds":self.changed.keys().collect::<Vec<_>>(),"relatedSourceIds":self.sources,
            "relatedModuleIds":self.modules,"removedModuleIds":self.removed_modules})
    }
}

impl Preferences {
    pub(crate) fn gateway_history_preview(&self, id: &str) -> Result<Value, String> {
        let entry = self.read("remembered")?;
        Ok(plan(&entry, id)?.preview(id, entry.revision))
    }

    pub(crate) fn remove_gateway_history(&self, id: &str, expected: u64) -> Result<Value, String> {
        let mut entry = self.read("remembered")?;
        if entry.revision != expected { return Err(CHANGED.into()); }
        let plan = plan(&entry, id)?;
        let mut receipt = plan.preview(id, expected + 1);
        let forgotten = entry.value["forgotten"].as_object_mut().unwrap();
        for (row_id, row) in &plan.removed {
            forgotten.insert(row_id.clone(), json!({"signature":format!("history:{}:{}",expected,row["lastSeen"]),
                "sawAbsent":true,"type":row["type"],"provider":row["provider"],"activityRecorded":true}));
        }
        entry.value["components"] = json!(plan.retained);
        self.write("remembered", expected, entry.value).map_err(|error|
            if error.contains("revision conflict") { CHANGED.to_owned() } else { error })?;
        receipt["removed"] = json!(true);
        Ok(receipt)
    }
}
