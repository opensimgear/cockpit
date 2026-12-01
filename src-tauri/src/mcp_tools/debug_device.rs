use super::*;

fn integer(min: i64, max: i64) -> Value {
    json!({"type":"integer","minimum":min,"maximum":max})
}

fn variant(kind: &str, fields: &[(&str, Value)]) -> Value {
    let mut values = serde_json::Map::from_iter([("kind".into(), json!({"const":kind}))]);
    if kind != "add" {
        values.insert("moduleId".into(), json!({"type":"string","minLength":32,"maxLength":32,"pattern":"^[a-f0-9]{32}$"}));
        values.insert("boot".into(), integer(1, u32::MAX.into()));
    }
    for (name, value) in fields {
        values.insert((*name).into(), value.clone());
    }
    let required = values.keys().collect::<Vec<_>>();
    json!({"type":"object","properties":values,"required":required,"additionalProperties":false})
}

pub(super) fn change_schema() -> Value {
    let boolean = json!({"type":"boolean"});
    json!({"oneOf":[
        variant("add", &[("preset",json!({"type":"string","minLength":1,"maxLength":31}))]),
        variant("online", &[("enabled",boolean.clone())]),
        variant("direct", &[("enabled",boolean.clone())]),
        variant("reboot", &[]),
        variant("neutral", &[]),
        variant("keepalive", &[]),
        variant("contact", &[("index",integer(0,151)),("pressed",boolean.clone())]),
        variant("axis", &[("channel",integer(0,7)),("value",integer(0,4095))]),
        variant("hat", &[("index",integer(0,3)),("direction",integer(-1,7))]),
        variant("turn", &[("index",integer(0,7)),("steps",json!({"oneOf":[integer(-32,-1),integer(1,32)]}))]),
        variant("selector", &[("index",integer(0,7)),("position",integer(0,2))]),
        variant("expansion", &[("index",integer(0,7)),("enabled",boolean)]),
    ]})
}

fn gateway(args: &Value) -> Result<&str, Value> {
    let id = text(args, "gatewayId")?;
    if !id.strip_prefix("pico:").is_some_and(|serial| crate::gateways::canonical_id("pico", serial).as_deref() == Some(id)) {
        return Err(failure("invalid_arguments", "Choose an exact Pico debug gateway identity.", false));
    }
    Ok(id)
}

fn readback(state: &Value, id: &str) -> Option<Value> {
    if state["gatewayId"] != id || state["backend"] != "pico" {
        return None;
    }
    let devices = state["debug"]["devices"].as_array()?;
    let samples = state["modules"].as_array().into_iter().flatten().filter(|module| {
        module["online"] == true && devices.iter().any(|device| {
            device["online"] == true && device["id"] == module["id"] && device["boot"] == module["boot"]
        })
    }).map(|module| select(module, &["id", "boot", "buttons", "axes", "hats"])).collect::<Vec<_>>();
    let mut result = select(state, &["gatewayId", "gatewaySerial", "epoch", "connected", "reconnecting", "layoutPending", "debug"]);
    result["moduleSamples"] = json!(samples);
    Some(result)
}

impl Tools {
    pub(super) fn debug_devices_get(&self, args: &Value, client: &str) -> Result<Value, Value> {
        let id = gateway(args)?;
        let state = self.native("debug_describe", json!({"gatewayId":id}), client, None)?;
        readback(&state, id).ok_or_else(|| {
            failure("invalid_native_result", "The gateway returned no matching Pico debug state.", false)
        })
    }

    pub(super) fn debug_device_change(&self, args: &Value, client: &str) -> Result<Value, Value> {
        let id = gateway(args)?;
        let change = &args["change"];
        let kind = text(change, "kind")?;
        if change.get("moduleId").is_some() && !text(change, "moduleId")?.bytes().all(|byte|
            matches!(byte, b'0'..=b'9' | b'a'..=b'f')) {
            return Err(failure("invalid_arguments", "Use the exact lowercase debug device identity.", false));
        }
        let bit = |field: &str| u8::from(change[field] == true);
        let wire = match kind {
            "online" | "direct" => json!([bit("enabled")]),
            "contact" => json!([change["index"],bit("pressed")]),
            "axis" => json!([change["channel"],change["value"]]),
            "hat" => json!([change["index"],change["direction"]]),
            "turn" => json!([change["index"],change["steps"]]),
            "selector" => json!([change["index"],change["position"]]),
            "expansion" => json!([change["index"],bit("enabled")]),
            "add" | "neutral" | "reboot" | "keepalive" => json!([]),
            _ => return Err(failure("invalid_arguments", "Choose a typed Pico debug operation.", false)),
        };
        let mut fields = select(change, &["moduleId", "boot", "preset"]);
        fields["gatewayId"] = json!(id);
        fields["debugOperation"] = json!(kind);
        fields["debugArgs"] = wire;
        let state = self.guarded("debug_invoke", fields, client, &args["expectedActiveOwner"], None)?;
        readback(&state, id).ok_or_else(|| {
            failure("outcome_uncertain", "The change returned no matching Pico debug state. Refresh inventory before issuing a new operation.", false)
        })
    }
}
