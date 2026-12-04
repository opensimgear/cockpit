//! Issued immutable Devices pages. Reads never inspect providers or source state.
use super::*;
use crate::game_read_models::{PageLimits, RecordPages};

const MAX_BYTES: usize = 32 * 1024 * 1024;
const MAX_BLOB_BYTES: usize = 8 * 1024 * 1024;
const SCOPE: &str = "system-inventory";

#[derive(Default)]
struct Prepared {
    virtual_source: Option<Value>,
    topology_source: Option<Value>,
    virtual_wire: Value,
    topology_wire: Value,
    failed: bool,
}
pub(super) struct Owner {
    pages: RecordPages,
    prepared: Mutex<Prepared>,
}
impl Default for Owner {
    fn default() -> Self {
        Self::with_limits(PageLimits { bytes: MAX_BYTES, blobs: 2048, blob_bytes: MAX_BLOB_BYTES, scopes: 1 })
    }
}
fn pending(error: Option<String>) -> Value {
    json!({"ready":false,"error":error,"observedAt":null,"visibilityInspected":false,
        "virtual":null,"topology":null})
}
fn domain_error(error: String) -> String {
    if let Some(detail) = error.strip_prefix("Game ") { format!("Devices {detail}") }
    else if let Some(detail) = error.strip_prefix("Invalid game page") { format!("Invalid Devices page{detail}") }
    else { error }
}
impl Owner {
    fn with_limits(limits: PageLimits) -> Self {
        Self { pages: RecordPages::with_limits(limits), prepared: Mutex::default() }
    }
    fn prepare(&self, value: Option<&Value>) -> Value {
        let Some(value) = value else { return pending(None); };
        let mut prepared = self.prepared.lock().unwrap_or_else(|p| p.into_inner());
        match self.prepare_current(value, &mut prepared) {
            Ok(wire) => { prepared.failed = false; wire }
            Err(error) => {
                self.pages.release(SCOPE);
                *prepared = Prepared { failed: true, ..Default::default() };
                pending(Some(domain_error(error)))
            }
        }
    }
    fn prepare_current(&self, value: &Value, prepared: &mut Prepared) -> Result<Value, String> {
        if value["observedAt"].as_u64().is_none_or(|at| at == 0)
            || ["virtualDevices","hiddenDevices","controllerAssociations","diagnostics"].iter()
                .any(|key| !value[key].is_array()) {
            return Err("The committed Devices inventory is incomplete.".into());
        }
        if value["virtualDevices"].as_array().unwrap().len() > 16
            || value["hiddenDevices"].as_array().unwrap().len()
                + value["controllerAssociations"].as_array().unwrap().len() > 4096 {
            return Err("The committed Devices inventory exceeds its row bound.".into());
        }
        // Compare original source materials before cloning, encoding or hashing.
        let same_virtual = prepared.virtual_source.as_ref().is_some_and(|old|
            old["virtualDevices"] == value["virtualDevices"] && old["diagnostics"] == value["diagnostics"]);
        let same_topology = prepared.topology_source.as_ref().is_some_and(|old|
            old["hiddenDevices"] == value["hiddenDevices"] && old["controllerAssociations"] == value["controllerAssociations"]);
        let mut projection = self.pages.begin();
        let virtual_source = (!same_virtual).then(|| json!({"virtualDevices":value["virtualDevices"],"diagnostics":value["diagnostics"]}));
        let topology_source = (!same_topology).then(|| json!({"hiddenDevices":value["hiddenDevices"],"controllerAssociations":value["controllerAssociations"]}));
        let virtual_wire = match &virtual_source {
            Some(source) => projection.document(source)?,
            None => projection.encode(&prepared.virtual_wire)?,
        };
        let topology_wire = match &topology_source {
            Some(source) => projection.document(source)?,
            None => projection.encode(&prepared.topology_wire)?,
        };
        // Pin both replacement roots before releasing any previous baseline.
        projection.commit(SCOPE)?;
        if let Some(source) = virtual_source { prepared.virtual_source = Some(source); }
        if let Some(source) = topology_source { prepared.topology_source = Some(source); }
        prepared.virtual_wire = virtual_wire.clone(); prepared.topology_wire = topology_wire.clone();
        Ok(json!({"ready":true,"error":null,"observedAt":value["observedAt"],
            "visibilityInspected":value["visibilityInspected"] == true,
            "virtual":virtual_wire,"topology":topology_wire}))
    }
}

impl Runtime {
    pub(super) fn inventory_payload(&self, value: Option<&Value>) -> Value {
        let mut wire = projection::payload(value);
        wire["devices"] = self.read_model.prepare(value);
        wire
    }
    pub(super) fn retry_inventory_projection(&self) {
        let snapshot = self.snapshot.lock().unwrap_or_else(|p| p.into_inner());
        let failed = self.read_model.prepared.lock().unwrap_or_else(|p| p.into_inner()).failed;
        if failed { self.publish_inventory(snapshot.as_ref().map(|snapshot| &snapshot.value)); }
    }
    pub(crate) fn read_model_page(&self, request: &Value) -> Result<Value, String> {
        if self.stopped.load(Ordering::Acquire) || request.to_string().len() > 512
            || request.as_object().is_none_or(|object| object.len() != 3
                || object.keys().any(|key| !["command","id","offset"].contains(&key.as_str())))
            || request["command"] != "system_inventory_read_model_page" {
            return Err("Invalid Devices page request or closed inventory.".into());
        }
        let id = request["id"].as_str().ok_or("Missing issued Devices page identity.")?;
        let offset = request["offset"].as_u64().filter(|offset| *offset <= MAX_BLOB_BYTES as u64)
            .ok_or("Invalid Devices page offset.")?;
        self.read_model.pages.get(id, offset).map_err(domain_error)
    }
}

#[cfg(test)]
mod tests;
