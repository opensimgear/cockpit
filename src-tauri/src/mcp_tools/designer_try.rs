use super::{definitions, json, Value};

fn id() -> Value {
    json!({"type":"string","minLength":1,"maxLength":64,"pattern":"^[A-Za-z][A-Za-z0-9_-]*$"})
}
fn stable_id() -> Value {
    json!({"type":"string","minLength":1,"maxLength":64,"pattern":"^[A-Za-z0-9][A-Za-z0-9_-]*$"})
}

fn uuid() -> Value {
    json!({"type":"string","minLength":36,"maxLength":36,"format":"uuid"})
}

fn events() -> Value {
    let scalar =
        json!({"type":["boolean","number","string"],"minimum":-1e9,"maximum":1e9,"maxLength":120});
    let sample = json!({"type":"object","additionalProperties":false,"required":["status"],"properties":{
        "status":{"enum":["fresh","unknown","stale","disconnected"]},"value":scalar,
        "sourceAgeMs":{"type":"integer","minimum":0,"maximum":86400000},
        "provenance":{"enum":["requested","local","host-accepted","host-submitted","game-confirmed"]},
        "sourceKind":{"enum":["simulator","host","script"]}
    }});
    json!({"type":"array","minItems":1,"maxItems":64,"items":{"oneOf":[
        {"type":"object","additionalProperties":false,"required":["kind","event"],"properties":{
            "kind":{"const":"input"},"widgetId":stable_id(),"event":id(),
            "updates":{"type":"object","maxProperties":32,"propertyNames":id(),"additionalProperties":scalar}}},
        {"type":"object","additionalProperties":false,"required":["kind","channelId","sample"],"properties":{
            "kind":{"const":"feedback"},"channelId":stable_id(),"sample":sample}},
        {"type":"object","additionalProperties":false,"required":["kind","pageId"],"properties":{
            "kind":{"const":"page"},"pageId":stable_id()}}
    ]}})
}

pub(super) fn catalogue() -> Vec<Value> {
    use definitions::tool;
    let hash =
        json!({"type":"string","pattern":"^sha256:[a-f0-9]{64}$","minLength":71,"maxLength":71});
    vec![
        tool("designer_try_begin","Start a private local simulation of the exact compiled Browser widget or panel. Return its initial regions and simulator sequence. The simulation makes no device, cockpit, or publication changes.",
            vec![("artifactId",uuid()),("expectedHash",hash),("pageId",stable_id())], &["artifactId","expectedHash"]),
        tool("designer_try_step","Advance a private Try session using declared inputs, synthetic feedback or a local page selection. Use the exact returned sequence. Outputs are requested simulation values. Synthetic provenance affects only the simulator.",
            vec![("tryId",uuid()),("expectedSequence",json!({"type":"integer","minimum":0,"maximum":9_007_199_254_740_991u64})),
                ("events",events()),("advanceMs",json!({"type":"integer","minimum":0,"maximum":1000}))],
            &["tryId","expectedSequence","events","advanceMs"]),
        tool("designer_try_end","End your exact local Try session and retire its state.",vec![("tryId",uuid())],&["tryId"]),
    ]
}

#[cfg(test)]
#[test]
fn designer_try_catalogue_requires_typed_bounded_simulator_events() {
    let catalogue = catalogue();
    assert_eq!(catalogue.len(), 3);
    let mut args = json!({"tryId":uuid::Uuid::new_v4(),"operationId":uuid::Uuid::new_v4(),
        "expectedSequence":0,"advanceMs":40,"events":[{"kind":"input","event":"press","updates":{"amount":1}},
        {"kind":"feedback","channelId":"confirm","sample":{"status":"fresh","value":true}},
        {"kind":"page","pageId":"main"}]});
    let step = &catalogue[1]["inputSchema"];
    assert!(definitions::validate(step, &args, "arguments").is_ok());
    args["events"][0]["command"] = json!("send");
    assert!(definitions::validate(step, &args, "arguments").is_err());
    assert!(definitions::is_mutation("designer_try_step"));
}
