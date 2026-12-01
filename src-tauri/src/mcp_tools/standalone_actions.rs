use super::{controller_lifecycle::{canonical_gateway_id, canonical_module_id, native_sha256}, *};

pub(super) fn validate_arguments(name: &str, args: &Value) -> Result<(), Value> {
    let target = &args["target"];
    if target["kind"] == "gateway"
        && (!canonical_gateway_id(text(target, "gatewayId")?, true) || !canonical_module_id(text(target, "moduleId")?))
    {
        return Err(failure("invalid_arguments", "Provide a canonical gateway ID and CAN module ID.", false));
    }
    if name == "device_actions_state" && !native_sha256(text(args, "expectedRouteHash")?) {
        return Err(failure("invalid_arguments", "Use the SHA-256 route fingerprint returned by device_actions_list.", false));
    }
    Ok(())
}

pub(super) fn page(mut data: Value, name: &str, args: &Value) -> Result<Value, Value> {
    let (field, unused) = if name == "device_actions_list" { ("actions", "states") } else { ("states", "actions") };
    let object = data.as_object_mut().ok_or_else(||
        failure("invalid_native_result", "The native action result has no typed data.", false))?;
    object.remove(unused);
    object.insert("target".into(), args["target"].clone());
    page_array(&mut data, field, args)?;
    Ok(data)
}
