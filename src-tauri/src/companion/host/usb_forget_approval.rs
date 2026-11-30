use super::*;
use osg_companion_serial::{FlashAuthorization, UsbForgetApproval as SerialForgetApproval};

/// Native approval binds the caller, this Runtime, the paired ESP32 record,
/// and the serial manager's exact already-owned link.
#[derive(Clone)]
pub(crate) struct UsbForgetApproval {
    owner: String,
    requester: String,
    paired: PairedEsp32,
    serial: SerialForgetApproval,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PairedEsp32 {
    pub(super) host_token: String,
    host_id: String,
    pub(super) companion_id: String,
    pub(super) name: String,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ForgetSelection {
    companion_id: String,
}

impl ForgetSelection {
    fn parse(request: &Value) -> Result<Self, String> {
        if request["command"] != "companion_usb_forget" {
            return Err("Unsupported USB companion change.".into());
        }
        let selection: Self = serde_json::from_value(request["companion"].clone())
            .map_err(|_| "Choose one paired USB companion to forget.")?;
        if selection.companion_id.is_empty()
            || selection.companion_id.len() > 64
            || !selection
                .companion_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        {
            return Err("Choose a valid paired USB companion.".into());
        }
        Ok(selection)
    }
}

pub(super) fn paired_esp32(hub: &Hub, companion_id: &str) -> Result<PairedEsp32, String> {
    let status = hub.command(&json!({"command":"companion_status"}))?;
    let client = status["clients"]
        .as_array()
        .and_then(|clients| {
            clients.iter().find(|client| {
                client["companionId"] == companion_id && client["kind"] == "esp32"
            })
        })
        .ok_or("Choose a currently paired ESP32 companion.")?;
    Ok(PairedEsp32 {
        host_token: status["snapshotToken"]
            .as_str()
            .ok_or("Companion host identity is unavailable.")?
            .into(),
        host_id: status["hostId"]
            .as_str()
            .ok_or("Companion host identity is unavailable.")?
            .into(),
        companion_id: companion_id.into(),
        name: client["name"].as_str().unwrap_or(companion_id).into(),
    })
}

impl UsbForgetApproval {
    pub(crate) fn requester(&self) -> &str {
        &self.requester
    }

    pub(crate) fn companion_id(&self) -> &str {
        &self.paired.companion_id
    }

    pub(crate) fn preview(&self) -> Value {
        json!({
            "companionId": self.paired.companion_id,
            "companionName": self.paired.name,
            "usb": self.serial.summary(),
            "effect": "Forget the paired USB companion and erase its saved setup credentials"
        })
    }

    pub(crate) fn summary(&self) -> String {
        let serial = self.serial.summary();
        let port = serial["port"].as_str().unwrap_or("USB");
        let device = serial["device"].as_str().unwrap_or("ESP32");
        format!(
            "Forget paired USB companion {} ({})\n{} on {}\nErase its saved setup credentials.",
            self.paired.name.escape_debug(),
            self.paired.companion_id,
            device.escape_debug(),
            port.escape_debug()
        )
    }
}

impl Runtime {
    pub(crate) fn usb_forget_approval_preview(
        &self,
        request: &Value,
    ) -> Result<UsbForgetApproval, String> {
        let requester = request["clientId"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or("Missing local operator identity.")?
            .to_owned();
        let selection = ForgetSelection::parse(request)?;
        let services = self.usb_approval_services()?;
        let paired = paired_esp32(&services.hub, &selection.companion_id)?;
        let serial = services
            .usb
            .prepare_usb_forget_approval(&services.hub, &selection.companion_id)?;
        if paired_esp32(&services.hub, &selection.companion_id)? != paired {
            return Err("Paired companion changed during preview. Request approval again.".into());
        }
        Ok(UsbForgetApproval {
            owner: self.listener_owner.clone(),
            requester,
            paired,
            serial,
        })
    }

    pub(crate) fn usb_forget_admitted(
        &self,
        plan: &UsbForgetApproval,
        authorize: FlashAuthorization,
    ) -> Result<Value, String> {
        let services = self.usb_approval_services()?;
        if plan.owner != self.listener_owner {
            return Err("USB forget approval belongs to another runtime.".into());
        }
        if paired_esp32(&services.hub, &plan.paired.companion_id)? != plan.paired {
            return Err("Paired companion changed after preview. Request approval again.".into());
        }
        let hub = services.hub.clone();
        let paired = plan.paired.clone();
        let scoped_authorize: FlashAuthorization = Arc::new(move |effect| {
            hub.with_paired_esp32(&paired.host_token, &paired.companion_id, || {
                authorize(effect)
            })
        });
        let receipt = services
            .usb
            .usb_forget_approved(&plan.serial, scoped_authorize)?;
        if receipt["forgotten"] != true {
            return Err(format!(
                "{} The device did not confirm settings deletion.",
                osg_companion_serial::USB_FORGET_OUTCOME_UNCERTAIN
            ));
        }
        Ok(json!({
            "companionId": plan.paired.companion_id,
            "forgotten": true,
            "port": receipt["port"],
            "setupSaved": receipt["setupSaved"]
        }))
    }
}

#[cfg(test)]
#[path = "tests/usb_forget_approval.rs"]
mod tests;
