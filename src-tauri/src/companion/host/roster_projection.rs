//! Explicit public fields only; pairing material and input values never enter this DTO.
use super::*;

const MAX_BYTES: usize = 60 * 1024;
fn pick(value: &Value, fields: &[&str]) -> Value {
    Value::Object(
        fields
            .iter()
            .filter_map(|field| {
                value
                    .get(*field)
                    .map(|value| ((*field).into(), value.clone()))
            })
            .collect(),
    )
}
fn scalars(value: &Value, fields: &[&str]) -> Result<Value, String> {
    let result = pick(value, fields);
    if result
        .as_object()
        .unwrap()
        .values()
        .any(|value| value.is_array() || value.is_object())
    {
        return Err("Companion public metadata contains invalid scalar fields.".into());
    }
    Ok(result)
}
fn operation(value: &Value) -> Value {
    value["instanceId"]
        .as_str()
        .zip(value["publicationHash"].as_str())
        .and_then(|(instance, hash)| {
            osg_companion_service::operation::validate_panel_operation(value, instance, hash).ok()
        })
        .unwrap_or(Value::Null)
}
fn profile(value: &Value, profiles: &mut Vec<Value>) -> Value {
    let Ok(value) = osg_companion_service::render_profile::validate(value) else {
        return Value::Null;
    };
    let index = profiles
        .iter()
        .position(|old| old == &value)
        .unwrap_or_else(|| {
            profiles.push(value);
            profiles.len() - 1
        });
    json!(index)
}
fn reports(value: &Value) -> Result<Value, String> {
    let rows = value.as_array().cloned().unwrap_or_default();
    if rows.len() > 16 {
        return Err("Companion public display diagnostics exceed their bound.".into());
    }
    rows.iter()
        .map(|row| {
            let result = pick(
                row,
                &[
                    "publicationHash",
                    "pageId",
                    "panelWidth",
                    "panelHeight",
                    "displayWidth",
                    "displayHeight",
                    "warning",
                ],
            );
            for field in ["publicationHash", "pageId", "warning"] {
                if result.get(field).is_some_and(|value| {
                    !value.is_null()
                        && value.as_str().is_none_or(|text| {
                            text.len() > 512 || text.chars().any(char::is_control)
                        })
                }) {
                    return Err("Companion public display diagnostics are invalid.".into());
                }
            }
            for field in ["panelWidth", "panelHeight", "displayWidth", "displayHeight"] {
                if result.get(field).is_some_and(|value| {
                    !value.is_null() && value.as_u64().is_none_or(|number| number > 65536)
                }) {
                    return Err("Companion public display dimensions are invalid.".into());
                }
            }
            Ok(result)
        })
        .collect::<Result<Vec<_>, _>>()
        .map(Value::Array)
}
pub(super) fn empty(ready: bool, error: Option<&str>, revision: u64) -> Value {
    json!({"ready":ready,"error":error,"renderProfiles":[],"host":{"clients":[],"pending":[],"instances":[]},"firmware":{},
        "usb":{"connected":false,"devices":[]},"pairingReviewable":false,"pairingRevision":revision.to_string()})
}
pub(super) fn public(
    mut host: Value,
    firmware: Value,
    devices: &[Value],
    reviewable: bool,
    revision: u64,
) -> Result<Value, String> {
    let mut profiles = vec![];
    let clients = host["clients"]
        .as_array()
        .ok_or("Companion public roster is unavailable.")?;
    if clients.len() > 32
        || host["instances"]
            .as_array()
            .is_none_or(|rows| rows.len() > 32)
        || host["pending"]
            .as_array()
            .is_none_or(|rows| rows.len() > 64)
        || devices.len() > 32
    {
        return Err("Companion public roster exceeds its supported row bounds.".into());
    }
    let clients = clients
        .iter()
        .map(|client| {
            let mut row = pick(
                client,
                &[
                    "companionId",
                    "name",
                    "kind",
                    "connected",
                    "sessionConnected",
                    "transports",
                    "renderProfileError",
                    "panelError",
                    "connectionStatus",
                ],
            );
            if !client["screen"].is_null() {
                row["screen"] = scalars(&client["screen"], &["width", "height"])?;
            }
            row["renderProfile"] = profile(&client["renderProfile"], &mut profiles);
            row["operation"] = operation(&client["operation"]);
            row["displayReports"] = reports(&client["displayReports"])?;
            Ok(row)
        })
        .collect::<Result<Vec<_>, String>>()?;
    host["clients"] = json!(clients);
    host["pending"] = json!(host["pending"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| pick(row, &["key", "name", "approved"]))
        .collect::<Vec<_>>());
    host["instances"] = json!(host["instances"]
        .as_array()
        .unwrap()
        .iter()
        .map(|instance| {
            let mut row = pick(
                instance,
                &[
                    "instanceId",
                    "sourceId",
                    "companionId",
                    "name",
                    "publicationHash",
                    "connected",
                    "armed",
                    "transport",
                    "sessionId",
                    "generation",
                    "profileOwned",
                ],
            );
            row["operation"] = operation(&instance["operation"]);
            row
        })
        .collect::<Vec<_>>());
    let firmware = firmware
        .as_object()
        .map(|rows| {
            rows.iter()
                .filter(|(id, _)| {
                    clients
                        .iter()
                        .any(|client| client["companionId"] == id.as_str())
                })
                .map(|(id, value)| {
                    let mut row = pick(
                        value,
                        &["version", "profile", "connectionMode", "width", "height"],
                    );
                    if !value["renderProfile"].is_null() {
                        row["renderProfile"] = profile(&value["renderProfile"], &mut profiles);
                    }
                    (id.clone(), row)
                })
                .collect()
        })
        .unwrap_or_default();
    let devices = devices
        .iter()
        .map(|usb| {
            let mut row = scalars(
                usb,
                &[
                    "connected",
                    "ready",
                    "port",
                    "stage",
                    "deviceStatus",
                    "lastHostError",
                ],
            )?;
            if !usb["recovery"].is_null() {
                row["recovery"] = scalars(&usb["recovery"], &["phase", "attempt", "message"])?;
            }
            if !usb["device"].is_null() {
                let device = &usb["device"];
                let mut public = scalars(
                    device,
                    &[
                        "name",
                        "firmwareVersion",
                        "boardProfile",
                        "status",
                        "statusMessage",
                        "connectionMode",
                        "companionId",
                        "readyForArm",
                        "touchAvailable",
                        "setupSaved",
                        "wifiPasswordSaved",
                    ],
                )?;
                if !device["renderProfile"].is_null() {
                    public["renderProfile"] = profile(&device["renderProfile"], &mut profiles);
                }
                if !device["operation"].is_null() {
                    public["operation"] = operation(&device["operation"]);
                }
                row["device"] = public;
            }
            Ok(row)
        })
        .collect::<Result<Vec<_>, String>>()?;
    let wire = json!({"ready":true,"error":null,"renderProfiles":profiles,"host":pick(&host,&["clients","pending","instances"]),
        "firmware":Value::Object(firmware),"usb":{"connected":devices.iter().any(|row|row["connected"]==true),"devices":devices},
        "pairingReviewable":reviewable,"pairingRevision":revision.to_string()});
    if serde_json::to_vec(&wire)
        .map_err(|_| "Companion public roster encoding failed.")?
        .len()
        > MAX_BYTES
    {
        return Err("Companion public roster exceeds its 60 KiB budget.".into());
    }
    Ok(wire)
}

#[cfg(test)]
mod tests;
