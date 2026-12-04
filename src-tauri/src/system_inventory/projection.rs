//! Compact absolute inventory state for passive output settings readers.
use super::*;

pub(super) fn unsupported() -> Value {
    let mut value = compose(Default::default(), Ok(vec![]), Ok((vec![], vec![])));
    value["drivers"] = installed::unsupported();
    value["controllerAssociations"] = json!([]);
    value
}

pub(super) fn payload(value: Option<&Value>) -> Value {
    let rows = value.and_then(|value| value["virtualDevices"].as_array()).map(|rows| {
        rows.iter().map(|row| json!({
            "id":row["id"], "name":row["name"], "status":row["status"], "owner":row["owner"],
        })).collect::<Vec<_>>()
    }).unwrap_or_default();
    json!({
        "ready":value.is_some(), "observedAt":value.map(|value| &value["observedAt"]),
        "virtualDevices":rows,
        "diagnostics":value.and_then(|value| value["diagnostics"].as_array()).map(|issues| issues.iter()
            .filter(|issue| issue.as_str().is_some_and(|text| {
                let text = text.to_ascii_lowercase(); text.contains("virtual") || text.contains("vjoy")
            })).cloned().collect::<Vec<_>>()).unwrap_or_default(),
    })
}

impl Runtime {
    // Caller holds snapshot ownership, so an older commit cannot overtake a
    // newer baseline between updating the cached page and publishing its state.
    pub(super) fn publish_inventory(&self, value: Option<&Value>) {
        let payload = self.inventory_payload(value);
        let slot = self.publishers.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(publishers) = slot.as_ref() {
            let publisher = &publishers.inventory;
            if publisher.publish_latest_state(publisher.generation(), payload,
                publishers.observations.captured_us(), TOPIC).is_err() { publisher.close(); }
        }
    }
}

#[cfg(test)]
mod tests;
