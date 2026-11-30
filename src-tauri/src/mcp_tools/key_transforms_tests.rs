use super::*;

#[test]
fn keyboard_transforms_are_discoverable_with_their_native_parameters() {
    let result = operation_catalogue(&json!({"search":"repeat"}));
    let builtin = result["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["kind"] == "builtin")
        .unwrap();
    assert!(builtin["description"]
        .as_str()
        .unwrap()
        .contains("frequencyHz"));
    let rule_schema = &builtin["parametersSchema"]["properties"]["rule"];
    for rule in [
        json!({"kind":"tap","edge":"press"}),
        json!({"kind":"tap","edge":"release"}),
        json!({"kind":"repeat","frequencyHz":7.5}),
    ] {
        super::super::definitions::validate(rule_schema, &rule, "rule").unwrap();
        let native: osg_mapping::rules::Rule = serde_json::from_value(rule.clone()).unwrap();
        assert_eq!(
            native
                .validate(&[osg_mapping::profile::Kind::Button])
                .unwrap(),
            osg_mapping::profile::Kind::Button
        );
        assert_eq!(serde_json::to_value(native).unwrap(), rule);
    }
    for rule in [
        json!({"kind":"hold"}),
        json!({"kind":"hold","edge":"press"}),
        json!({"kind":"tap","edge":"change"}),
        json!({"kind":"repeat"}),
        json!({"kind":"repeat","frequencyHz":"fast"}),
        json!({"kind":"repeat","frequencyHz":0}),
        json!({"kind":"repeat","frequencyHz":61}),
    ] {
        assert!(
            super::super::definitions::validate(rule_schema, &rule, "rule").is_err(),
            "{rule}"
        );
    }
}
