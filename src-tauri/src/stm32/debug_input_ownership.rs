//! Short-lived ownership for MCP-fed Pico debug inputs.
use super::*;

pub(super) const TTL: Duration = Duration::from_secs(5);

#[derive(Clone, Debug)]
pub(super) struct Lease {
    pub(super) gateway_serial: String,
    pub(super) epoch: u64,
    pub(super) module_id: String,
    pub(super) boot: u64,
    pub(super) client: String,
    pub(super) generation: u64,
    pub(super) expires: Instant,
}

impl Lease {
    pub(super) fn new(
        state: &Value,
        module_id: &str,
        boot: u64,
        client: &str,
        generation: u64,
        now: Instant,
    ) -> Result<Self, String> {
        let gateway_serial = state["gatewaySerial"]
            .as_str()
            .filter(|value| !value.is_empty())
            .ok_or("Pico debug gateway identity is unavailable.")?;
        let epoch = state["epoch"]
            .as_u64()
            .filter(|value| *value > 0)
            .ok_or("Pico debug gateway epoch is unavailable.")?;
        Ok(Self {
            gateway_serial: gateway_serial.into(),
            epoch,
            module_id: module_id.into(),
            boot,
            client: client.into(),
            generation,
            expires: now + TTL,
        })
    }

    pub(super) fn owned_by(&self, client: &str, generation: u64) -> bool {
        self.client == client && self.generation == generation
    }

    pub(super) fn pins(&self, state: &Value, module_id: &str, boot: u64) -> bool {
        self.module_id == module_id
            && self.boot == boot
            && state["gatewaySerial"] == self.gateway_serial
            && state["epoch"].as_u64() == Some(self.epoch)
            && state["debug"]["devices"]
                .as_array()
                .is_some_and(|devices| devices.iter().any(|device| {
                    device["id"] == self.module_id
                        && device["boot"].as_u64() == Some(self.boot)
                        && device["online"] == true
                }))
    }

    pub(super) fn renew(&mut self, now: Instant) {
        self.expires = now + TTL;
    }
}

pub(super) fn generation(request: &Value) -> Result<Option<u64>, String> {
    match request.get("_mcpDebugGeneration") {
        None => Ok(None),
        Some(value) => value
            .as_u64()
            .filter(|generation| *generation > 0)
            .map(Some)
            .ok_or_else(|| "MCP debug input generation must be a positive integer.".into()),
    }
}

pub(super) fn is_input(operation: &str) -> bool {
    matches!(operation, "contact" | "axis" | "turn" | "hat" | "selector" | "expansion")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> Value {
        json!({
            "gatewaySerial":"OSG-PICO-0123456789abcdef",
            "epoch":12,
            "debug":{"devices":[{"id":"0123456789abcdef0123456789abcdef","boot":44,"online":true}]}
        })
    }

    #[test]
    fn lease_pins_gateway_epoch_module_boot_and_mcp_generation() {
        let now = Instant::now();
        let mut lease = Lease::new(&state(), "0123456789abcdef0123456789abcdef", 44, "client", 7, now).unwrap();
        assert!(lease.owned_by("client", 7));
        assert!(!lease.owned_by("client", 8));
        assert!(lease.pins(&state(), "0123456789abcdef0123456789abcdef", 44));
        let mut changed = state();
        changed["epoch"] = json!(13);
        assert!(!lease.pins(&changed, "0123456789abcdef0123456789abcdef", 44));
        changed = state();
        changed["debug"]["devices"][0]["boot"] = json!(45);
        assert!(!lease.pins(&changed, "0123456789abcdef0123456789abcdef", 44));
        assert!(!lease.pins(&state(), "fedcba9876543210fedcba9876543210", 44));
        assert!(lease.expires <= now + TTL && lease.expires > now);
        lease.renew(now + Duration::from_secs(1));
        assert!(lease.expires > now + TTL);
    }

    #[test]
    fn generation_is_optional_for_desktop_and_rejects_zero_or_wrong_types() {
        assert_eq!(generation(&json!({})).unwrap(), None);
        assert_eq!(generation(&json!({"_mcpDebugGeneration":7})).unwrap(), Some(7));
        assert!(generation(&json!({"_mcpDebugGeneration":0})).is_err());
        assert!(generation(&json!({"_mcpDebugGeneration":"7"})).is_err());
    }
}
