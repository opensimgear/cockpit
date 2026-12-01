use super::*;

#[test]
fn external_clients_operate_cockpit_without_starting_nested_assistants() {
    let tools = Tools::new(Arc::new(GatewayManager::mcp_test_manager()));
    let catalogue = catalogue();
    for name in [
        "assistant_api_models",
        "assistant_api_connection_get",
        "assistant_api_connection_enroll",
        "assistant_api_connection_remove",
        "assistant_api_connection_probe",
        "assistant_api_connection_probe_draft",
        "assistant_ollama_models",
        "assistant_ollama_settings_get",
        "assistant_ollama_settings_save",
        "assistant_ollama_probe",
        "assistant_turn_start",
        "assistant_turn_status",
        "assistant_turn_stop",
        "assistant_conversation_get",
        "assistant_conversation_clear",
    ] {
        assert!(catalogue.iter().all(|tool| tool["name"] != name), "{name}");
        assert_eq!(
            tools.call(name, json!({}), CLIENT)["error"]["code"],
            "unknown_tool",
            "{name}"
        );
    }
    for name in [
        "profile_status",
        "profiles_list",
        "assistant_provider_get",
        "assistant_provider_select",
    ] {
        assert!(catalogue.iter().any(|tool| tool["name"] == name), "{name}");
    }
    assert_eq!(tools.call("profiles_list", json!({}), CLIENT)["ok"], true);
    let selection = catalogue
        .iter()
        .find(|tool| tool["name"] == "assistant_provider_select")
        .unwrap();
    assert_eq!(
        selection["inputSchema"]["properties"]["provider"]["enum"],
        json!([
            "off",
            "acpClaude",
            "acpCodex",
            "acpGemini",
            "acpOpenCode",
            "acpPi"
        ])
    );
}
