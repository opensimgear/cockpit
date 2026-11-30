use super::*;
use osg_companion_serial::{FirmwareTarget, FlashApprovalEvidence, FlashAuthorization};

/// Neither USB evidence nor the artifact shown by the native prompt can be
/// reconstructed or replaced by an MCP caller.
#[derive(Clone)]
pub(crate) struct FlashApproval {
    owner: String,
    requester: String,
    selection: Selection,
    candidate: FlashApprovalEvidence,
    firmware: crate::firmware_releases::FirmwareApproval,
    paired: Option<PairedSelection>,
}

#[derive(Clone, serde::Deserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
struct Selection {
    port: String,
    profile: String,
    companion_id: Option<String>,
}

impl Selection {
    fn parse(request: &Value) -> Result<Self,String> {
        if request["command"] != "companion_usb_flash" {
            return Err("Unsupported companion firmware change.".into());
        }
        let selection: Self = serde_json::from_value(request["companion"].clone())
            .map_err(|_|"Choose a USB device, supported board profile and optional paired companion only.")?;
        if selection.port.is_empty() || selection.port.len()>128 || selection.port.chars().any(char::is_control) {
            return Err("Choose a valid USB device.".into());
        }
        selection.target()?;
        if selection.companion_id.as_ref().is_some_and(|id|id.is_empty() || id.len()>64
            || !id.bytes().all(|byte|byte.is_ascii_alphanumeric() || matches!(byte,b'-'|b'_'))) {
            return Err("Choose a valid paired companion.".into());
        }
        Ok(selection)
    }
    fn target(&self) -> Result<FirmwareTarget,String> {
        match self.profile.as_str() {
            "waveshare-lcd7-s3" => Ok(FirmwareTarget::Esp32s3),
            "sunton-3248s035r" => Ok(FirmwareTarget::Esp32),
            _ => Err("Choose a supported board profile.".into()),
        }
    }
}

#[derive(Clone)]
struct PairedSelection {
    host_token: String,
    name: String,
    firmware: Value,
}

/// Existing-layout reads never create a database, protected host identity, TLS
/// listener, serial connection or firmware cache during approval preparation.
fn retained_firmware(directory: &std::path::Path) -> Result<Value,String> {
    let Some(database) = osg_persistence::Database::existing_for_namespace(&directory.join("companion-settings"))? else {
        return Ok(json!({}));
    };
    let Some(record) = database.read("companion","firmware")? else { return Ok(json!({})); };
    if record.payload.len()>65536 { return Err("Retained companion firmware metadata exceeds budget.".into()); }
    let firmware: Value = serde_json::from_slice(&record.payload).map_err(|_|"Invalid retained companion firmware metadata.")?;
    if !firmware.is_object() { return Err("Invalid retained companion firmware metadata.".into()); }
    Ok(firmware)
}

fn paired_selection(services: &Services, selection: &Selection) -> Result<Option<PairedSelection>,String> {
    read_paired(&services.hub,&services.directory,selection)
}

fn read_paired(hub: &Hub, directory: &std::path::Path, selection: &Selection) -> Result<Option<PairedSelection>,String> {
    let Some(id) = &selection.companion_id else { return Ok(None); };
    let status = hub.command(&json!({"command":"companion_status"}))?;
    let client = status["clients"].as_array().and_then(|clients|clients.iter()
        .find(|client|client["companionId"]==*id && client["kind"]=="esp32"))
        .ok_or("Choose a paired ESP32 companion.")?;
    let firmware = retained_firmware(directory)?[id].clone();
    if firmware["profile"].as_str().is_some_and(|profile|profile!=selection.profile) {
        return Err("The firmware profile does not match this companion.".into());
    }
    Ok(Some(PairedSelection {
        host_token:status["snapshotToken"].as_str().ok_or("Companion host identity is unavailable.")?.into(),
        name:client["name"].as_str().unwrap_or(id).into(), firmware,
    }))
}

fn validate_paired(hub: &Hub, directory: &std::path::Path, plan: &FlashApproval) -> Result<(),String> {
    validate_paired_observation(&plan.paired,read_paired(hub,directory,&plan.selection)?)
}

fn validate_paired_observation(previous: &Option<PairedSelection>, current: Option<PairedSelection>) -> Result<(),String> {
    match (previous,current) {
        (None,None) => Ok(()),
        (Some(previous),Some(current)) if previous.host_token==current.host_token && previous.firmware==current.firmware => Ok(()),
        _ => Err("Paired companion changed after preview. Request approval again.".into()),
    }
}

impl FlashApproval {
    pub(crate) fn requester(&self) -> &str { &self.requester }
    pub(crate) fn preview(&self) -> Value {
        json!({"port":self.selection.port,"profile":self.selection.profile,
            "companionId":self.selection.companion_id,"companionName":self.paired.as_ref().map(|paired|&paired.name),
            "usb":self.candidate.summary(),"firmware":self.firmware.preview(),
            "preservePairing":self.selection.companion_id.is_some()})
    }
    pub(crate) fn summary(&self) -> String {
        let action = if self.selection.companion_id.is_some() { "Update" } else { "Install (erases device configuration)" };
        let paired = self.paired.as_ref().map(|paired|format!("\nPaired companion {} ({})",
            paired.name.escape_debug(),self.selection.companion_id.as_deref().unwrap_or_default())).unwrap_or_default();
        let usb=self.candidate.summary();
        let serial=usb["serial"].as_str().unwrap_or_default();
        let summary=format!("{action} on USB {}{paired}\nUSB VID {}, PID {}, serial {}\n{}",
            self.selection.port.escape_debug(),usb["vid"],usb["pid"],serial.escape_debug(),self.firmware.summary());
        summary.lines().flat_map(|line| {
            line.chars().collect::<Vec<_>>().chunks(450)
                .map(|chunk|chunk.iter().collect::<String>()).collect::<Vec<_>>()
        }).collect::<Vec<_>>().join("\n")
    }
}

impl Runtime {
    pub(super) fn usb_approval_services(&self) -> Result<&Services,String> {
        if self.stopped.load(Ordering::SeqCst) { return Err("Companion service is stopped.".into()); }
        self.services.get().ok_or("Wait for USB detection before requesting a companion operation.")?
            .as_ref().map_err(Clone::clone)
    }

    fn installed_firmware(&self, services: &Services, selection: &Selection) -> Result<Vec<String>,String> {
        let mut installed=Vec::new();
        if let Some(version)=self.firmware_releases.observed_version(&selection.port,&selection.profile) { installed.push(version); }
        for status in services.usb.statuses() {
            if status["connected"]==true && status["port"]==selection.port && status["device"]["boardProfile"]==selection.profile {
                if let Some(version)=status["device"]["firmwareVersion"].as_str() { installed.push(version.into()); }
            }
        }
        if let Some(id)=&selection.companion_id {
            if let Some(version)=retained_firmware(&services.directory)?[id]["version"].as_str() { installed.push(version.into()); }
        }
        Ok(installed)
    }

    pub(crate) fn firmware_approval_preview(&self, request: &Value) -> Result<FlashApproval,String> {
        let requester=request["clientId"].as_str().filter(|id|!id.is_empty())
            .ok_or("Missing local operator identity.")?.to_owned();
        let selection=Selection::parse(request)?;
        let services=self.usb_approval_services()?;
        let paired=paired_selection(services,&selection)?;
        let candidate=services.usb.prepare_flash_approval(&selection.port,selection.companion_id.as_deref())?;
        let installed=self.installed_firmware(services,&selection)?;
        let firmware=self.firmware_releases.approval_preview(&selection.profile,&installed)?;
        Ok(FlashApproval{owner:self.listener_owner.clone(),requester,selection,candidate,firmware,paired})
    }

    pub(crate) fn firmware_flash_admitted(
        &self, plan: &FlashApproval, admit: impl FnOnce()->Result<(),String>,
        authorize: FlashAuthorization,
    ) -> Result<Value,String> {
        let services=self.usb_approval_services()?;
        if plan.owner!=self.listener_owner { return Err("Firmware approval belongs to another runtime.".into()); }
        validate_paired(&services.hub,&services.directory,plan)?;
        let installed=self.installed_firmware(services,&plan.selection)?;
        // No serial/setup or storage gate is held during bounded acquisition.
        let firmware=self.firmware_releases.load_approved(&plan.firmware,&installed)?;
        let _setup=services.usb_setup.lock().unwrap_or_else(|p|p.into_inner());
        validate_paired(&services.hub,&services.directory,plan)?;
        let guard_plan=plan.clone();let hub=services.hub.clone();let directory=services.directory.clone();
        let guard: FlashAuthorization = Arc::new(move |effect| {
            validate_paired(&hub,&directory,&guard_plan)?;
            authorize(effect)
        });
        let usb=services.usb.flash_approved_options_preserving(&plan.candidate,firmware,plan.selection.target()?,true,
            plan.selection.companion_id.is_some(),|| {
                if self.stopped.load(Ordering::SeqCst) { return Err("Companion service is stopped.".into()); }
                validate_paired(&services.hub,&services.directory,plan)?;
                plan.firmware.validate_installed(&self.installed_firmware(services,&plan.selection)?)?;
                admit()
            },guard)?;
        // This acknowledges the asynchronous native worker, never installation.
        Ok(json!({"started":true,"port":plan.selection.port,"companionId":plan.selection.companion_id,
            "firmware":plan.firmware.preview(),"flashId":usb["flashId"],"usb":usb}))
    }
}

#[cfg(test)]
#[path="tests/firmware_approval.rs"]
mod tests;
