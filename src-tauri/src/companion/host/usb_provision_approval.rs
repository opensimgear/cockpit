use super::{
    usb_forget_approval::{paired_esp32, PairedEsp32},
    *,
};
use osg_companion_serial::{FlashAuthorization, UsbProvisionApproval as SerialApproval};

#[derive(Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Selection {
    companion_id: String,
    name: String,
    mode: Mode,
    ssid: Option<String>,
    #[serde(default)]
    keep_wifi_password: bool,
    publication_hash: Option<String>,
}

#[derive(Clone, Copy, PartialEq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum Mode {
    Wifi,
    Serial,
}

impl Selection {
    fn parse(payload: Value) -> Result<Self, String> {
        let selection: Self = serde_json::from_value(payload)
            .map_err(|_| "Provide valid USB companion connection settings.")?;
        if selection.name.trim().is_empty()
            || selection.name.len() > 80
            || selection.name.chars().any(char::is_control)
        {
            return Err("Enter a valid companion name.".into());
        }
        match selection.mode {
            Mode::Wifi
                if !selection.ssid.as_ref().is_some_and(|ssid| {
                    !ssid.is_empty() && ssid.len() <= 32 && !ssid.chars().any(char::is_control)
                }) =>
            {
                return Err("Choose a Wi-Fi network.".into())
            }
            Mode::Serial if selection.ssid.is_some() || selection.keep_wifi_password => {
                return Err("Direct USB does not accept Wi-Fi settings.".into());
            }
            _ => {}
        }
        Ok(selection)
    }

    fn needs_password(&self) -> bool {
        self.mode == Mode::Wifi && !self.keep_wifi_password
    }
}

pub(crate) struct UsbProvisionApproval {
    runtime: String,
    requester: String,
    paired: PairedEsp32,
    serial: SerialApproval,
    selection: Selection,
    listener: Option<Value>,
}

impl UsbProvisionApproval {
    pub(crate) fn requester(&self) -> &str {
        &self.requester
    }
    pub(crate) fn companion_id(&self) -> &str {
        &self.paired.companion_id
    }
    pub(crate) fn preview(&self) -> Value {
        json!({"companionId":self.paired.companion_id,"port":self.serial.port(),
            "mode":if self.selection.mode == Mode::Wifi { "wifi" } else { "serial" },
            "needsLocalPassword":self.selection.needs_password()})
    }
    pub(crate) fn summary(&self) -> String {
        let port = self.serial.port();
        let connection = match self.selection.mode {
            Mode::Serial => "Direct USB".to_owned(),
            Mode::Wifi => format!(
                "Wi-Fi network {} ({})",
                self.selection
                    .ssid
                    .as_deref()
                    .unwrap_or_default()
                    .escape_debug(),
                if self.selection.keep_wifi_password {
                    "reuse saved password"
                } else {
                    "enter password locally"
                }
            ),
        };
        let mut summary = format!(
            "{} ({}) on {}\nSave as {} using {}.",
            self.paired.name.escape_debug(),
            self.paired.companion_id,
            port.escape_debug(),
            self.selection.name.escape_debug(),
            connection
        );
        if let Some(hash) = &self.selection.publication_hash {
            summary.push_str(&format!("\nAssign saved panel {}.", hash.escape_debug()));
        }
        summary
    }
}

impl Runtime {
    pub(crate) fn usb_provision_approval_preview(
        &self,
        request: &Value,
    ) -> Result<UsbProvisionApproval, String> {
        if request["command"] != "companion_usb_provision" {
            return Err("Unsupported USB companion change.".into());
        }
        let requester = request["clientId"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or("Missing local operator identity.")?;
        let selection = Selection::parse(request["companion"].clone())?;
        let services = self.usb_approval_services()?;
        let paired = paired_esp32(&services.hub, &selection.companion_id)?;
        let serial = services
            .usb
            .prepare_usb_provision_approval(&services.hub, &selection.companion_id)?;
        let device = serial.device();
        if selection.keep_wifi_password
            && (device["wifiPasswordSaved"] != true
                || device["ssid"].as_str() != selection.ssid.as_deref())
        {
            return Err("The selected screen has no saved password for that Wi-Fi network.".into());
        }
        let listener = if selection.mode == Mode::Wifi {
            let payload = services.server.pairing_payload("", 0)?;
            Some(
                serde_json::to_value(payload)
                    .map_err(|_| "Could not capture the companion listener.")?,
            )
        } else {
            None
        };
        if let Some(hash) = &selection.publication_hash {
            let render_profile = usb_render_profile(&json!({"device":device}));
            let mut client =
                json!({"kind":"esp32","connected":true,"renderProfile":render_profile});
            if !device["renderProfile"].is_null() && client["renderProfile"].is_null() {
                client["renderProfileError"] =
                    json!("The USB renderer report does not match its firmware identity.");
            }
            let firmware =
                json!({"version":device["firmwareVersion"],"profile":device["boardProfile"]});
            validate_target_panel(&services.hub, hash, &client, &firmware)?;
        }
        if paired_esp32(&services.hub, &selection.companion_id)? != paired {
            return Err("Paired companion changed during preview. Request approval again.".into());
        }
        Ok(UsbProvisionApproval {
            runtime: self.listener_owner.clone(),
            requester: requester.into(),
            paired,
            serial,
            selection,
            listener,
        })
    }

    pub(crate) fn usb_provision_admitted(
        &self,
        plan: &UsbProvisionApproval,
        password: Option<String>,
        authorize: FlashAuthorization,
    ) -> Result<Value, String> {
        let services = self.usb_approval_services()?;
        if plan.runtime != self.listener_owner
            || paired_esp32(&services.hub, plan.companion_id())? != plan.paired
        {
            return Err("Paired companion changed after preview. Request approval again.".into());
        }
        if plan.selection.needs_password() != password.is_some()
            || password.as_ref().is_some_and(|value| value.len() > 64)
        {
            return Err(
                "Enter the Wi-Fi password in Cockpit, or leave it empty for an open network."
                    .into(),
            );
        }
        let selection = plan.selection.clone();
        let hub = services.hub.clone();
        let server = services.server.clone();
        let expected_host_token = plan.paired.host_token.clone();
        let expected_listener = plan.listener.clone();
        let pairing_authorization = authorize.clone();
        let record = Box::new(move || {
            let mut pairing = if selection.mode == Mode::Wifi {
                Some(server.pairing_payload("", 0)?)
            } else {
                None
            };
            if let Some(pairing) = &pairing {
                let current = serde_json::to_value(pairing)
                    .map_err(|_| "Could not recheck the companion listener.")?;
                if expected_listener.as_ref() != Some(&current) {
                    return Err(
                        "The companion listener changed after preview. Request approval again."
                            .into(),
                    );
                }
            }
            let offer = hub.usb_provision_offer(
                &expected_host_token,
                &selection.companion_id,
                &selection.name,
                pairing_authorization,
            )?;
            let secret = offer["secret"]
                .as_str()
                .ok_or("Missing native pairing offer.")?;
            let mut record = if let Some(pairing) = &mut pairing {
                pairing.secret = secret.into();
                pairing.expires_at_ms = offer["expiresAtMs"]
                    .as_u64()
                    .ok_or("Missing native pairing expiry.")?;
                json!({"command":"provision","ssid":selection.ssid,"password":password.unwrap_or_default(),
                    "keepWifiPassword":selection.keep_wifi_password,"pairing":pairing,"unixMs":hub.now_ms(),"persist":true})
            } else {
                json!({"command":"provision-direct","hostId":offer["hostId"],"secret":secret})
            };
            record["name"] = json!(selection.name);
            record["companionId"] = json!(selection.companion_id);
            record["_offerRequest"] = offer["requestId"].clone();
            if let Some(hash) = selection.publication_hash {
                record["_assignment"] =
                    json!({"publicationHash":hash,"instanceId":uuid::Uuid::new_v4().to_string()});
            }
            Ok(record)
        });
        services
            .usb
            .usb_provision_approved(&plan.serial, authorize, record)
    }
}
