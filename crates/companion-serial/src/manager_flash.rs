use super::*;

impl Manager {
    pub fn flash(&self, port: &str, firmware: &'static [FirmwareSegment]) -> Result<(), String> {
        self.flash_profile(port, firmware, FirmwareTarget::Esp32s3)
    }
    pub fn flash_profile(
        &self,
        port: &str,
        firmware: &'static [FirmwareSegment],
        target: FirmwareTarget,
    ) -> Result<(), String> {
        self.flash_options(port, firmware, target, false)
    }
    pub fn flash_options(
        &self,
        port: &str,
        firmware: &'static [FirmwareSegment],
        target: FirmwareTarget,
        manual_boot: bool,
    ) -> Result<(), String> {
        self.flash_options_preserving(port, firmware, target, manual_boot, false)
    }
    pub fn flash_options_preserving(
        &self,
        port: &str,
        firmware: &'static [FirmwareSegment],
        target: FirmwareTarget,
        manual_boot: bool,
        preserve: bool,
    ) -> Result<(), String> {
        self.flash_owned_options_preserving(
            port,
            firmware
                .iter()
                .map(|segment| OwnedFirmwareSegment {
                    offset: segment.offset,
                    bytes: segment.bytes.to_vec(),
                })
                .collect(),
            target,
            manual_boot,
            preserve,
        )
    }
    pub fn flash_owned_options_preserving(
        &self,
        port: &str,
        firmware: Vec<OwnedFirmwareSegment>,
        target: FirmwareTarget,
        manual_boot: bool,
        preserve: bool,
    ) -> Result<(), String> {
        let borrowed: Vec<_> = firmware
            .iter()
            .map(|segment| FirmwareSegment {
                offset: segment.offset,
                bytes: segment.bytes.as_slice(),
            })
            .collect();
        validate_firmware_for(target, &borrowed)?;
        let _operation = self.operation.lock().unwrap_or_else(|p| p.into_inner());
        let mut state = self.flash_state.lock().unwrap_or_else(|p| p.into_inner());
        if state["flashing"] == true {
            return Err("Firmware installation is already running.".into());
        }
        if firmware.is_empty() {
            return Err("This Cockpit build does not include the selected board firmware.".into());
        }
        self.start_flash_locked(
            port,
            firmware,
            target,
            manual_boot,
            preserve,
            &mut state,
            None,
        );
        Ok(())
    }
    /// Admit the exact prepared selection before detaching or creating flash state.
    pub fn flash_approved_options_preserving(
        &self,
        evidence: &FlashApprovalEvidence,
        firmware: Vec<OwnedFirmwareSegment>,
        target: FirmwareTarget,
        manual_boot: bool,
        preserve: bool,
        admit: impl FnOnce() -> Result<(), String>,
        authorize: FlashAuthorization,
    ) -> Result<Value, String> {
        let borrowed: Vec<_> = firmware
            .iter()
            .map(|s| FirmwareSegment {
                offset: s.offset,
                bytes: &s.bytes,
            })
            .collect();
        validate_firmware_for(target, &borrowed)?;
        let _operation = self.operation.lock().unwrap_or_else(|p| p.into_inner());
        self.start_flash_approved_with_rows(
            evidence,
            firmware,
            target,
            manual_boot,
            preserve,
            admit,
            authorize,
            &ports()?,
        )
    }
    pub(super) fn start_flash_approved_with_rows(
        &self,
        evidence: &FlashApprovalEvidence,
        firmware: Vec<OwnedFirmwareSegment>,
        target: FirmwareTarget,
        manual_boot: bool,
        preserve: bool,
        admit: impl FnOnce() -> Result<(), String>,
        authorize: FlashAuthorization,
        rows: &Value,
    ) -> Result<Value, String> {
        self.validate_flash_approval_with_rows(evidence, rows)?;
        let mut state = self.flash_state.lock().unwrap_or_else(|p| p.into_inner());
        if state["flashing"] == true {
            return Err("Firmware installation is already running.".into());
        }
        let boundary = self.flash_boundary(evidence, authorize);
        // Admission consumes caller-owned one-shot consent. No effects precede it.
        admit()?;
        boundary.authorized(|| {
            self.start_flash_locked(
                evidence.port(),
                firmware,
                target,
                manual_boot,
                preserve,
                &mut state,
                Some(boundary.clone()),
            );
            Ok(state.clone())
        })
    }
    fn start_flash_locked(
        &self,
        port: &str,
        firmware: Vec<OwnedFirmwareSegment>,
        target: FirmwareTarget,
        manual_boot: bool,
        preserve: bool,
        state: &mut Value,
        boundary: Option<flash_approval::FlashBoundary>,
    ) {
        self.shutdown_port(port);
        *state = json!({"flashId":uuid::Uuid::new_v4().to_string(),"connected":false,"flashing":true,"stage":if preserve {"Waiting for boot mode"} else {"Installing firmware"},"waitingForBoot":preserve,"progress":0,"preserveSetup":preserve});
        let observer = self.flash_observer.clone();
        if let Some(observe) = &observer {
            observe(&state);
        }
        let progress = self.flash_state.clone();
        let port = port.to_owned();
        thread::spawn(move || {
            let borrowed: Vec<_> = firmware
                .iter()
                .map(|segment| FirmwareSegment {
                    offset: segment.offset,
                    bytes: segment.bytes.as_slice(),
                })
                .collect();
            let result = flash::flash_observed_approved(
                &port,
                &borrowed,
                target,
                manual_boot,
                &progress,
                observer.as_ref(),
                boundary.as_ref(),
            );
            let mut state = progress.lock().unwrap_or_else(|p| p.into_inner());
            state["flashing"] = json!(false);
            match result {
                Ok(()) => {
                    state["flashFinished"] = json!(true);
                    state["stage"] = json!("Firmware installed");
                }
                Err(error) => {
                    if boundary.is_some() && state["flashWriteStarted"] == true {
                        state["flashOutcomeUncertain"] = json!(true);
                    }
                    if error == "cancelled" {
                        state["flashCancelled"] = json!(true);
                        state["waitingForBoot"] = json!(false);
                        state["stage"] = json!("Firmware update cancelled");
                        if let Some(observe) = &observer {
                            observe(&state);
                        }
                        return;
                    }
                    if error.starts_with("bootloader-required:") {
                        state["flashWarning"] = json!(if preserve {
                            "Boot mode was not detected. Cancel this update, then choose Update firmware to try again."
                        } else {
                            "Could not connect to the bootloader. Hold BOOT, tap RESET while holding BOOT, release BOOT, then retry Install update. Keep the USB cable connected."
                        });
                    }
                    state["flashError"] = json!(error.trim_start_matches("bootloader-required:"));
                    state["stage"] = json!("Firmware installation failed");
                }
            }
            if let Some(observe) = &observer {
                observe(&state);
            }
        });
    }
    pub fn cancel_firmware_wait(&self) -> Result<(), String> {
        let mut state = self.flash_state.lock().unwrap_or_else(|p| p.into_inner());
        if state["flashing"] != true || state["waitingForBoot"] != true {
            return Err("Firmware is already being written or no update is waiting.".into());
        }
        state["cancelRequested"] = json!(true);
        state["stage"] = json!("Cancelling firmware update");
        if let Some(observe) = &self.flash_observer {
            observe(&state);
        }
        Ok(())
    }
}
