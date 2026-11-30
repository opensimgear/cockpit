use super::*;

pub type UsbProvisionAuthorization =
    Arc<dyn Fn(&mut dyn FnMut() -> Result<(), String>) -> Result<(), String> + Send + Sync>;

impl Hub {
    /// Create an offer reachable only through native provisioning admission.
    /// The offer can replace only the original paired ESP32 credential.
    pub fn usb_provision_offer(
        &self,
        expected_host_token: &str,
        companion_id: &str,
        name: &str,
        authorize: UsbProvisionAuthorization,
    ) -> Result<Value, String> {
        ensure(label(name), "Enter a valid companion name.")?;
        let mut inner = self.mutation();
        let now = self.now_ms().max(inner.last_now);
        self.expire(&mut inner, now)?;
        ensure(self.snapshot_token() == expected_host_token, "The companion host changed after preview.")?;
        ensure(!inner.offer.as_ref().is_some_and(|offer| !offer.consumed), "Finish the current companion pairing offer first.")?;
        let credential = inner.record.credentials.iter().find(|credential| {
            credential.companion_id == companion_id && credential.kind == "esp32"
        }).ok_or("The paired ESP32 companion changed after preview.")?;
        let request_id = uuid::Uuid::new_v4().to_string();
        let secret = random_secret()?;
        let expires = now.saturating_add(PAIRING_MS);
        inner.offer = Some(Offer {
            id: uuid::Uuid::new_v4().to_string(),
            secret_hash: hash(secret.as_bytes()), expires, consumed: false, auto_approve: true,
            kind: "esp32".into(),
            provision: Some(UsbProvisionOffer {
                companion_id: companion_id.into(), name: name.into(),
                credential_hash: credential.token_hash.clone(), request_id: request_id.clone(), authorize,
            }),
        });
        Ok(json!({"secret":secret,"expiresAtMs":expires,"hostId":inner.record.host_id,"requestId":request_id}))
    }

    /// Return the revision of the paired credential created by this request.
    /// The caller must pass it to the assignment command's atomic revision check.
    pub fn usb_provision_pairing_token(&self, request_id: &str, companion_id: &str) -> Option<String> {
        let inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let pending = inner.pending.get(request_id)?;
        if pending.companion_id != companion_id || pending.kind != "esp32"
            || pending.expires <= self.now_ms().max(inner.last_now)
        {
            return None;
        }
        let token_hash = hash(pending.token.as_ref()?.as_bytes());
        inner.record.credentials.iter().any(|credential| {
            credential.companion_id == companion_id && credential.kind == "esp32"
                && equal_hash(&credential.token_hash, &token_hash)
        }).then(|| self.snapshot_token())
    }

    /// Keep a paired ESP32 credential from being revoked or replaced between
    /// the final approval check and the short native USB write.
    pub fn with_paired_esp32<T>(
        &self,
        expected_host_token: &str,
        companion_id: &str,
        effect: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        let inner = self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        ensure(
            self.snapshot_token() == expected_host_token
                && inner.record.credentials.iter().any(|credential| {
                    credential.companion_id == companion_id && credential.kind == "esp32"
                }),
            "The paired ESP32 companion changed after preview. Request approval again.",
        )?;
        effect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };

    fn pair(hub: &Hub, companion_id: &str, kind: &str) -> String {
        let offer = hub
            .command(&json!({"command":"companion_pair_offer","kind":kind}))
            .unwrap();
        let secret = offer["secret"].as_str().unwrap().to_owned();
        let request = hub.handle_wire(
            json!({"type":"pair","secret":secret,"companionId":companion_id,"name":"Fixture"}),
            "usb-forget-test",
            hub.now_ms(),
        );
        let approval = hub
            .pairing_approval_preview(request["requestId"].as_str().unwrap(), companion_id)
            .unwrap();
        hub.pairing_approve_admitted(&approval, || Ok(())).unwrap();
        secret
    }

    #[test]
    fn provision_offer_accepts_only_the_reviewed_identity_and_retains_no_reusable_offer() {
        let hub = Hub::new("provision-offer-host".into(), Arc::new(NullSourceSink));
        pair(&hub, "screen", "esp32");
        let current = hub.command(&json!({"command":"companion_status"})).unwrap();
        let token = current["snapshotToken"].as_str().unwrap();
        let authorize: UsbProvisionAuthorization = Arc::new(|effect| effect());
        assert!(hub.usb_provision_offer("old:1", "screen", "Renamed", authorize.clone()).is_err());
        assert!(hub.usb_provision_offer(token, "missing", "Renamed", authorize.clone()).is_err());
        let offer = hub.usb_provision_offer(token, "screen", "Renamed", authorize).unwrap();
        let request = |id, name| hub.handle_wire(json!({"type":"pair","secret":offer["secret"],
            "companionId":id,"name":name,"approvalInReply":true}), "usb-provision", hub.now_ms());
        assert_eq!(request("different", "Renamed")["ok"], false);
        assert_eq!(request("screen", "Different")["ok"], false);
        let paired = request("screen", "Renamed");
        assert_eq!(paired["type"], "paired", "{paired}");
        assert_eq!(paired["requestId"], offer["requestId"]);
        let request_id = offer["requestId"].as_str().unwrap();
        assert!(hub.usb_provision_pairing_token(request_id, "screen").is_some());
        assert!(hub.usb_provision_pairing_token(request_id, "different").is_none());
        assert_eq!(request("screen", "Renamed")["ok"], false);

        let current = hub.command(&json!({"command":"companion_status"})).unwrap();
        let token = current["snapshotToken"].as_str().unwrap();
        let rejected = hub.usb_provision_offer(token, "screen", "Blocked", Arc::new(|_| Err("Native approval expired.".into()))).unwrap();
        let reply = hub.handle_wire(json!({"type":"pair","secret":rejected["secret"], "companionId":"screen",
            "name":"Blocked", "approvalInReply":true}), "usb-provision-expired", hub.now_ms());
        assert_eq!(reply["ok"], false);
        let after = hub.command(&json!({"command":"companion_status"})).unwrap();
        assert_eq!(after["clients"],current["clients"]);
        assert!(!after["pending"].as_array().unwrap().iter().any(|row| row["requestId"] == rejected["requestId"]));
    }

    #[test]
    fn fence_admits_only_current_paired_esp32_and_runs_closure_inside_scope() {
        let hub = Hub::new("forget-fence-host".into(), Arc::new(NullSourceSink));
        let secret = pair(&hub, "screen", "esp32");
        pair(&hub, "desktop", "desktop");
        let status = hub.command(&json!({"command":"companion_status"})).unwrap();
        let token = status["snapshotToken"].as_str().unwrap();

        let called = AtomicBool::new(false);
        let accepted = hub.with_paired_esp32(token, "screen", || {
            called.store(true, Ordering::SeqCst);
            Ok("written")
        });
        assert_eq!(accepted.unwrap(), "written");
        assert!(called.load(Ordering::SeqCst));

        for (host_token, companion) in [("stale:0", "screen"), (token, "unknown"), (token, "desktop")] {
            let called = AtomicBool::new(false);
            let rejected = hub.with_paired_esp32(host_token, companion, || {
                called.store(true, Ordering::SeqCst);
                Ok(())
            });
            let error = rejected.unwrap_err();
            assert!(!called.load(Ordering::SeqCst));
            assert!(!error.contains(secret.as_str()));
        }

        let called = AtomicBool::new(false);
        let denied = hub.with_paired_esp32(token, "screen", || {
            called.store(true, Ordering::SeqCst);
            Err::<(), _>("native write denied".into())
        });
        assert_eq!(denied.unwrap_err(), "native write denied");
        assert!(called.load(Ordering::SeqCst));
    }
}
