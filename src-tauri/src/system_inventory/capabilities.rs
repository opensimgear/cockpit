//! Retained vJoy layout evidence on the existing visible-status demand topic.
use super::*;
use std::collections::BTreeSet;

fn integer(value: &Value, min: i64, max: i64) -> bool {
    value.as_i64().is_some_and(|number| (min..=max).contains(&number))
}
fn count(value: &Value, max: i64) -> Value {
    if integer(value, 0, max) { value.clone() } else { Value::Null }
}
fn axes(value: &Value) -> Value {
    let Some(rows) = value.as_array().filter(|rows| rows.len() <= 16) else { return Value::Null; };
    if !rows.iter().all(|row| row.is_object() && integer(&row["usage"], 0, 65535)
        && integer(&row["min"], i32::MIN.into(), i32::MAX.into())
        && integer(&row["max"], i32::MIN.into(), i32::MAX.into())) { return Value::Null; }
    json!(rows.iter().map(|row| json!({"usage":row["usage"],"min":row["min"],"max":row["max"]})).collect::<Vec<_>>())
}

pub(super) fn payload(value: Option<&Value>) -> Value {
    let current = value.filter(|value| value["observedAt"].as_u64().is_some_and(|at| at > 0)
        && value["virtualDevices"].is_array());
    let mut slots = BTreeSet::new();
    let mut devices = current.map(|value| value["virtualDevices"].as_array().unwrap().iter()
        .filter(|row| row["backend"] == "vjoy" && integer(&row["slot"], 1, 16)
            && slots.insert(row["slot"].as_u64().unwrap()))
        .map(|row| json!({
            "backend":"vjoy", "slot":row["slot"], "status":row["status"].as_str().unwrap_or("unknown"),
            "configured":row["configured"].as_bool(), "buttons":count(&row["buttons"], 128),
            "axes":axes(&row["axes"]), "continuousHats":count(&row["continuousHats"], 4),
            "discreteHats":count(&row["discreteHats"], 4), "forceFeedback":row["forceFeedback"].as_bool(),
        })).collect::<Vec<_>>()).unwrap_or_default();
    devices.sort_by_key(|row| row["slot"].as_u64().unwrap());
    json!({"ready":current.is_some(),"observedAt":current.map(|value| &value["observedAt"]),"virtualDevices":devices})
}

pub(super) fn changed(previous: Option<&Value>, next: &Value) -> bool {
    let mut before = payload(previous);
    let mut after = payload(Some(next));
    // Physical inventory and driver metadata can advance the shared capture
    // token without changing the layout or ownership evidence of any vJoy slot.
    before.as_object_mut().unwrap().remove("observedAt");
    after.as_object_mut().unwrap().remove("observedAt");
    before != after
}

impl Runtime {
    // The caller retains snapshot ownership, as for system.inventory publication.
    pub(super) fn publish_vjoy_capabilities(&self, value: Option<&Value>) {
        let slot = self.publishers.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(publishers) = slot.as_ref() {
            let publisher = &publishers.vjoy_demand;
            if publisher.publish_latest_state(publisher.generation(), payload(value),
                publishers.observations.captured_us(), VJOY_DEMAND).is_err() { publisher.close(); }
        }
    }
}

#[cfg(test)]
mod tests;
