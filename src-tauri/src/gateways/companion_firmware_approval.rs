use super::*;
use crate::companion_host::FlashApproval;

struct FirmwareAdmission {
    profile: Arc<RwLock<()>>,
    shutdown: Arc<Mutex<()>>,
    clients: Arc<Mutex<BTreeMap<String, McpClientAuthorization>>>,
    closed: Arc<AtomicBool>,
    games: Arc<crate::games::GamesRuntime>,
}

impl GatewayManager {
    pub(crate) fn mcp_companion_firmware_preview(
        &self,
        request: &Value,
        authorization: &McpAuthorization,
    ) -> Result<FlashApproval, String> {
        if request["command"] != "companion_usb_flash"
            || request["clientId"].as_str() != Some(authorization.client.as_str())
        {
            return Err("MCP authorization does not match the firmware request.".into());
        }
        let admission = self.companion_firmware_admission();
        admission.run(authorization, || Ok(()))?;
        let plan = self.companion_host.firmware_approval_preview(request)?;
        admission.run(authorization, || Ok(()))?;
        Ok(plan)
    }

    pub(crate) fn mcp_approved_companion_firmware_flash(
        &self,
        plan: &FlashApproval,
        authorization: McpAuthorization,
    ) -> Value {
        let result = (|| {
            if plan.requester() != authorization.client {
                return Err("MCP authorization does not match the firmware requester.".into());
            }
            let admission = self.companion_firmware_admission();
            admission.run(&authorization, || Ok(()))?;
            self.companion_host.firmware_flash_admitted(
                plan,
                || Ok(()),
                Arc::new(move |effect| admission.run(&authorization, effect)),
            )
        })();
        match result {
            Ok(receipt) => json!({"ok":true,"state":{"companions":receipt}}),
            Err(error) => self.error(&error, None),
        }
    }

    fn companion_firmware_admission(&self) -> FirmwareAdmission {
        // The worker must not retain the gateway or drop its last owner while
        // holding the serial lock. Gateway shutdown marks this shared state.
        FirmwareAdmission {
            profile: self.profile_admission.clone(),
            shutdown: self.storage_commit.clone(),
            clients: self.mcp_clients.clone(),
            closed: self.closed.clone(),
            games: self.games.clone(),
        }
    }
}

impl FirmwareAdmission {
    fn run<T>(
        &self,
        authorization: &McpAuthorization,
        effect: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        // Do not wait for policy admission while holding the serial operation
        // lock. Once admitted, retain authority through the native effect.
        let _profile = self
            .profile
            .try_read()
            .map_err(|_| "Cockpit policy changed before firmware installation.")?;
        let _shutdown = self
            .shutdown
            .try_lock()
            .map_err(|_| "Cockpit storage admission changed before firmware installation.")?;
        if self.closed.load(Ordering::Acquire) {
            return Err("Cockpit closed before firmware installation.".into());
        }
        GatewayManager::check_mcp_registry(&self.clients, Some(authorization))?;
        self.games.guard_profile_takeover()?;
        effect()
    }
}

#[cfg(test)]
#[test]
fn generic_mcp_routes_cannot_flash_companion_usb_firmware() {
    let manager = GatewayManager::mcp_test_manager();
    let client = "companion-flash-approval-native";
    let mut request = json!({"command":"companion_usb_flash","clientId":client,
        "companion":{"port":"unobserved","profile":"invalid-test-profile"}});
    let external = manager.mcp_request(request.clone());
    assert!(
        external["error"]
            .as_str()
            .unwrap()
            .contains("desktop approval"),
        "{external}"
    );
    manager.mcp_authorize_client(client, true);
    let registered = manager.request(request.clone());
    assert!(
        registered["error"]
            .as_str()
            .unwrap()
            .contains("desktop approval"),
        "{registered}"
    );
    request["clientId"] = json!("trusted-desktop-test");
    let desktop = manager.request(request);
    assert!(
        desktop["error"]
            .as_str()
            .unwrap()
            .contains("supported board profile"),
        "{desktop}"
    );
}

#[cfg(test)]
#[test]
fn companion_firmware_approval_rechecks_generation_expiry_and_shutdown() {
    let manager = GatewayManager::mcp_test_manager();
    let client = "companion-flash-authority-test";
    manager.mcp_authorize_client(client, true);
    let original = manager.mcp_approval_authorization(client).unwrap();
    let admission = manager.companion_firmware_admission();
    assert_eq!(
        admission
            .run(&original, || {
                assert!(manager.profile_admission.try_write().is_err());
                assert!(manager.storage_commit.try_lock().is_err());
                Ok(42)
            })
            .unwrap(),
        42
    );
    let expired = original.clone().valid_until(std::time::Instant::now());
    assert!(admission
        .run::<()>(&expired, || panic!("expired authorization dispatched"))
        .unwrap_err()
        .contains("expired"));
    {
        let _policy = manager.profile_admission.write().unwrap();
        assert!(admission
            .run::<()>(&original, || panic!("busy policy dispatched"))
            .unwrap_err()
            .contains("policy changed"));
    }
    {
        let _shutdown = manager.storage_commit.lock().unwrap();
        assert!(admission
            .run::<()>(&original, || panic!("busy storage dispatched"))
            .unwrap_err()
            .contains("storage admission"));
    }
    manager.mcp_authorize_client(client, false);
    manager.mcp_authorize_client(client, true);
    assert!(admission
        .run::<()>(&original, || panic!("revoked authorization dispatched"))
        .unwrap_err()
        .contains("authorization"));
    let current = manager.mcp_approval_authorization(client).unwrap();
    drop(manager);
    assert!(admission
        .run::<()>(&current, || panic!("closed Cockpit dispatched"))
        .unwrap_err()
        .contains("closed"));
}
