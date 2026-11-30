use super::*;
use std::sync::Weak;
use crate::companion_host::{FlashApproval, UsbForgetApproval, UsbProvisionApproval};

struct CompanionUsbAdmission {
    command: &'static str,
    profile: Arc<RwLock<()>>,
    coordinator: Weak<
        Mutex<crate::profile_session::Coordinator<crate::profile_session_host::NativeProfileHost>>,
    >,
    epoch: Arc<AtomicU64>,
    activations: Arc<profile_activation_progress::Tracker>,
    learning: Arc<crate::profile_input_learning::Runtime>,
    shutdown: Arc<Mutex<()>>,
    clients: Arc<Mutex<BTreeMap<String, McpClientAuthorization>>>,
    closed: Arc<AtomicBool>,
    games: Weak<crate::games::GamesRuntime>,
}

impl GatewayManager {
    pub(crate) fn mcp_companion_usb_provision_preview(
        &self,
        request: &Value,
        authorization: &McpAuthorization,
    ) -> Result<UsbProvisionApproval, String> {
        if request["command"] != "companion_usb_provision"
            || request["clientId"].as_str() != Some(authorization.client.as_str())
            || authorization.epoch.is_none()
        {
            return Err("MCP authorization does not match the USB settings request.".into());
        }
        let admission = self.companion_usb_admission("companion_usb_provision");
        admission.run(authorization, || Ok(()))?;
        let plan = self.companion_host.usb_provision_approval_preview(request)?;
        admission.run(authorization, || Ok(()))?;
        Ok(plan)
    }

    pub(crate) fn mcp_approved_companion_usb_provision(
        &self,
        plan: &UsbProvisionApproval,
        password: Option<String>,
        authorization: McpAuthorization,
    ) -> Value {
        let result = (|| {
            if plan.requester() != authorization.client || authorization.epoch.is_none() {
                return Err("MCP authorization does not match the USB settings requester.".into());
            }
            let admission = self.companion_usb_admission("companion_usb_provision");
            admission.run(&authorization, || Ok(()))?;
            self.companion_host.usb_provision_admitted(plan, password, admission.scope(authorization))
        })();
        match result {
            Ok(receipt) => json!({"ok":true,"state":{"companions":receipt}}),
            Err(error) => self.error(&error, None),
        }
    }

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
        let admission = self.companion_usb_admission("companion_usb_flash");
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
            let admission = self.companion_usb_admission("companion_usb_flash");
            admission.run(&authorization, || Ok(()))?;
            self.companion_host.firmware_flash_admitted(
                plan,
                || Ok(()),
                admission.scope(authorization),
            )
        })();
        match result {
            Ok(receipt) => json!({"ok":true,"state":{"companions":receipt}}),
            Err(error) => self.error(&error, None),
        }
    }

    pub(crate) fn mcp_companion_usb_forget_preview(
        &self,
        request: &Value,
        authorization: &McpAuthorization,
    ) -> Result<UsbForgetApproval, String> {
        if request["command"] != "companion_usb_forget"
            || request["clientId"].as_str() != Some(authorization.client.as_str())
            || authorization.epoch.is_none()
        {
            return Err("MCP authorization does not match the USB settings request.".into());
        }
        let admission = self.companion_usb_admission("companion_usb_forget");
        admission.run(authorization, || Ok(()))?;
        let plan = self.companion_host.usb_forget_approval_preview(request)?;
        admission.run(authorization, || Ok(()))?;
        Ok(plan)
    }

    pub(crate) fn mcp_approved_companion_usb_forget(
        &self,
        plan: &UsbForgetApproval,
        authorization: McpAuthorization,
    ) -> Value {
        let result = (|| {
            if plan.requester() != authorization.client || authorization.epoch.is_none() {
                return Err("MCP authorization does not match the USB settings requester.".into());
            }
            let admission = self.companion_usb_admission("companion_usb_forget");
            admission.run(&authorization, || Ok(()))?;
            self.companion_host
                .usb_forget_admitted(plan, admission.scope(authorization))
        })();
        match result {
            Ok(receipt) => json!({"ok":true,"state":{"companions":receipt}}),
            Err(error) => self.error(&error, None),
        }
    }

    fn companion_usb_admission(&self, command: &'static str) -> CompanionUsbAdmission {
        // The worker must not retain the gateway or drop its last owner while
        // holding the serial lock. Gateway shutdown marks this shared state.
        CompanionUsbAdmission {
            command,
            profile: self.profile_admission.clone(),
            coordinator: Arc::downgrade(&self.profile_session),
            epoch: self.profile_admission_epoch.clone(),
            activations: self.profile_activations.clone(),
            learning: self.profile_learning.clone(),
            shutdown: self.storage_commit.clone(),
            clients: self.mcp_clients.clone(),
            closed: self.closed.clone(),
            games: Arc::downgrade(&self.games),
        }
    }
}

impl CompanionUsbAdmission {
    fn scope(self, authorization: McpAuthorization) -> osg_companion_serial::FlashAuthorization {
        let interrupted = AtomicBool::new(false);
        Arc::new(move |effect| {
            self.run(&authorization, || {
                if !interrupted.swap(true, Ordering::AcqRel) {
                    self.epoch.fetch_add(1, Ordering::AcqRel);
                    if let Some(games) = self.games.upgrade() {
                        games.read_model_signal().wake_profile_admission();
                    }
                    self.activations.admission_changed();
                    self.learning.invalidate("A native control/output request cancelled input learning. Restart explicitly when outputs are idle.");
                }
                effect()
            })
        })
    }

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
            .map_err(|_| "Cockpit policy changed before the companion USB operation.")?;
        let _shutdown = self
            .shutdown
            .try_lock()
            .map_err(|_| "Cockpit storage admission changed before the companion USB operation.")?;
        if self.closed.load(Ordering::Acquire) {
            return Err("Cockpit closed before the companion USB operation.".into());
        }
        GatewayManager::check_mcp_registry(&self.clients, Some(authorization))?;
        self.games.upgrade().ok_or("Cockpit closed before the companion USB operation.")?.guard_profile_takeover()?;
        let coordinator = self.coordinator.upgrade().ok_or("Cockpit closed before the companion USB operation.")?;
        let coordinator = coordinator
            .try_lock()
            .map_err(|_| "The profile runtime is busy. Request companion USB approval again.")?;
        coordinator.guard_request(self.command)?;
        drop(coordinator);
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
fn generic_mcp_routes_cannot_clear_companion_usb_settings() {
    let manager = GatewayManager::mcp_test_manager();
    let client = "companion-forget-approval-native";
    let request = json!({"command":"companion_usb_forget","clientId":client,
        "companion":{"companionId":"missing-companion"}});
    let external = manager.mcp_request(request.clone());
    assert!(
        external["error"]
            .as_str()
            .unwrap()
            .contains("desktop approval"),
        "{external}"
    );
    manager.mcp_authorize_client(client, true);
    let registered = manager.request(request);
    assert!(
        registered["error"]
            .as_str()
            .unwrap()
            .contains("desktop approval"),
        "{registered}"
    );
}

#[cfg(test)]
#[test]
fn companion_firmware_approval_rechecks_generation_expiry_and_shutdown() {
    let manager = GatewayManager::mcp_test_manager();
    let client = "companion-flash-authority-test";
    manager.mcp_authorize_client(client, true);
    let original = manager.mcp_approval_authorization(client).unwrap();
    let admission = manager.companion_usb_admission("companion_usb_flash");
    {
        let _coordinator = manager.profile_session.lock().unwrap();
        assert!(admission
            .run::<()>(&original, || panic!("busy profile dispatched"))
            .unwrap_err()
            .contains("profile runtime is busy"));
    }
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
    let before = manager.profile_admission_epoch.load(Ordering::Acquire);
    let scoped = manager
        .companion_usb_admission("companion_usb_forget")
        .scope(original.clone());
    scoped(&mut || Ok(())).unwrap();
    scoped(&mut || Ok(())).unwrap();
    assert_eq!(
        manager.profile_admission_epoch.load(Ordering::Acquire),
        before + 1
    );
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
