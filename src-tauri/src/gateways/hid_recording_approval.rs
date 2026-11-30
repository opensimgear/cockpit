use super::*;
use osg_controller_input::HidRecordingDiscard;

pub(super) const DISCARD: &str = "controller_hid_record_discard";

impl GatewayManager {
    pub(crate) fn mcp_hid_recording_discard_preview(
        &self,
        request: &Value,
        authorization: &McpAuthorization,
    ) -> Result<HidRecordingDiscard, String> {
        self.check_hid_recording_approval(authorization)?;
        self.controllers.prepare_hid_recording_discard(request)
    }

    pub(crate) fn mcp_approved_hid_recording_discard(
        &self,
        plan: HidRecordingDiscard,
        authorization: McpAuthorization,
    ) -> Value {
        let _admission = self.profile_admission.read().unwrap_or_else(|p| p.into_inner());
        let result = self.controllers.discard_approved_hid_recording(plan, || {
            self.check_hid_recording_approval(&authorization)
        });
        match result {
            Ok(receipt) => json!({"ok":true,"state":{"controllers":receipt}}),
            Err(error) => self.error(&error, None),
        }
    }

    fn check_hid_recording_approval(&self, authorization: &McpAuthorization) -> Result<(), String> {
        if self.closed.load(Ordering::Acquire) {
            return Err("Cockpit closed before HID recording discard.".into());
        }
        self.check_mcp_authorization(Some(authorization))
    }
}

#[cfg(test)]
#[test]
fn direct_mcp_routes_cannot_discard_hid_recordings() {
    let manager = GatewayManager::mcp_test_manager();
    let request = json!({
        "command": DISCARD,
        "clientId": "hid-approval-native-test",
        "interfaceId": "fixture",
        "generation": "generation",
    });
    for response in [
        manager.mcp_request(request.clone()),
        {
            manager.mcp_authorize_client("hid-approval-native-test", true);
            manager.request(request.clone())
        },
    ] {
        assert_eq!(response["ok"], false, "{response}");
        assert!(response["error"].as_str().unwrap().contains("desktop approval"), "{response}");
    }
    let mut desktop = request;
    desktop["clientId"] = json!("debug-hid-desktop");
    let trusted = manager.request(desktop);
    assert_eq!(trusted["ok"], false, "{trusted}");
    assert!(!trusted["error"].as_str().unwrap().contains("desktop approval"), "{trusted}");
}
