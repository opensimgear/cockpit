use super::*;

impl Hub {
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
