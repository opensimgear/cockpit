use crate::boot_wait::{begin_writing, begin_writing_with_outcome, wait_for_boot};
use espflash::{
    connection::{Connection, ResetAfterOperation, ResetBeforeOperation},
    flasher::Flasher,
    image_format::Segment,
    target::{Chip, ProgressCallbacks},
};
use serde_json::{json, Value};
use std::{
    borrow::Cow,
    sync::{Arc, Mutex},
    time::Duration,
};
#[derive(Clone, Copy)]
pub enum FirmwareTarget {
    Esp32,
    Esp32s3,
}
impl FirmwareTarget {
    fn boot_offset(self) -> u32 {
        match self {
            Self::Esp32 => 0x1000,
            Self::Esp32s3 => 0,
        }
    }
    fn flash_end(self) -> u32 {
        match self {
            Self::Esp32 => 0x400000,
            Self::Esp32s3 => 0x800000,
        }
    }
    fn chip(self) -> Chip {
        match self {
            Self::Esp32 => Chip::Esp32,
            Self::Esp32s3 => Chip::Esp32s3,
        }
    }
}
pub struct FirmwareSegment<'a> {
    pub offset: u32,
    pub bytes: &'a [u8],
}
/// The flashing worker owns downloaded firmware until serial verification ends.
#[derive(Debug)]
pub struct OwnedFirmwareSegment {
    pub offset: u32,
    pub bytes: Vec<u8>,
}
struct Progress<'a> {
    observer: Option<&'a crate::FlashObserver>,
    state: Arc<Mutex<Value>>,
    total: usize,
}
impl ProgressCallbacks for Progress<'_> {
    fn init(&mut self, _: u32, total: usize) {
        self.total = total;
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        state["stage"] = json!("Uploading firmware");
        state["progress"] = json!(0);
        if let Some(observe) = self.observer {
            observe(&state);
        }
    }
    fn update(&mut self, current: usize) {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let progress = json!((current * 100 / self.total.max(1)).min(100));
        if state["progress"] != progress {
            state["progress"] = progress;
            if let Some(observe) = self.observer {
                observe(&state);
            }
        }
    }
    fn verifying(&mut self) {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        state["stage"] = json!("Verifying firmware");
        if let Some(observe) = self.observer {
            observe(&state);
        }
    }
    fn finish(&mut self, _: bool) {}
}
pub fn validate_firmware(firmware: &[FirmwareSegment]) -> Result<(), String> {
    validate_firmware_for(FirmwareTarget::Esp32s3, firmware)
}
pub fn validate_firmware_for(
    target: FirmwareTarget,
    firmware: &[FirmwareSegment],
) -> Result<(), String> {
    if firmware.len() != 3
        || firmware
            .iter()
            .zip([target.boot_offset(), 0x8000, 0x10000])
            .any(|(s, offset)| s.offset != offset || s.bytes.is_empty())
    {
        return Err("Invalid board firmware layout.".into());
    }
    for (index, segment) in firmware.iter().enumerate() {
        let limit = if index + 1 < firmware.len() {
            firmware[index + 1].offset
        } else {
            target.flash_end()
        };
        if segment.bytes.len() > (limit - segment.offset) as usize {
            return Err("Board firmware exceeds its partition.".into());
        }
    }
    if firmware[0].bytes[0] != 0xe9 || firmware[2].bytes[0] != 0xe9 {
        return Err("Invalid ESP32 firmware image.".into());
    }
    Ok(())
}
fn flash_error(error: impl std::error::Error) -> String {
    let mut message = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        message.push_str(": ");
        message.push_str(&cause.to_string());
        source = cause.source();
    }
    message
}
fn esp32_security_configured(crypt: u32, boot: u32) -> bool {
    crypt & (0x7f << 20) != 0 || boot & (3 << 4) != 0
}
#[cfg(test)]
mod security_tests {
    use super::*;
    #[test]
    fn original_esp32_security_efuses_fail_closed() {
        assert!(!esp32_security_configured(0, 0));
        for bit in 20..27 {
            assert!(esp32_security_configured(1 << bit, 0));
        }
        for bit in 4..6 {
            assert!(esp32_security_configured(0, 1 << bit));
        }
        assert!(!esp32_security_configured(1, 1));
    }
}
fn writes_segment(preserve: bool, offset: u32) -> bool {
    !preserve || matches!(offset, 0x8000 | 0x10000)
}
pub fn flash_firmware(
    port: &str,
    firmware: &[FirmwareSegment],
    target: FirmwareTarget,
    manual_boot: bool,
    state: &Arc<Mutex<Value>>,
) -> Result<(), String> {
    flash_observed(port, firmware, target, manual_boot, state, None)
}

pub(super) fn flash_observed(
    port: &str,
    firmware: &[FirmwareSegment],
    target: FirmwareTarget,
    manual_boot: bool,
    state: &Arc<Mutex<Value>>,
    observer: Option<&crate::FlashObserver>,
) -> Result<(), String> {
    flash_observed_approved(port, firmware, target, manual_boot, state, observer, None)
}

pub(super) fn flash_observed_approved(
    port: &str,
    firmware: &[FirmwareSegment],
    target: FirmwareTarget,
    manual_boot: bool,
    state: &Arc<Mutex<Value>>,
    observer: Option<&crate::FlashObserver>,
    boundary: Option<&crate::flash_approval::FlashBoundary>,
) -> Result<(), String> {
    validate_firmware_for(target, firmware)?;
    let mut expected_usb = boundary.map(|boundary| boundary.usb_identity());
    let connect = || {
        let info = serialport::available_ports()
            .map_err(flash_error)?
            .into_iter()
            .find(|p| p.port_name == port)
            .ok_or("Choose a connected USB device.")?;
        let serialport::SerialPortType::UsbPort(info) = info.port_type else {
            return Err("Choose a USB device.".into());
        };
        let identity = (info.vid, info.pid, info.serial_number.clone());
        if expected_usb
            .as_ref()
            .is_some_and(|expected| expected != &identity)
        {
            return Err("The selected USB device changed. Select the companion again.".into());
        }
        expected_usb = Some(identity);
        run_boundary(boundary, || {
            let serial = serialport::new(port, 115200)
                .timeout(Duration::from_secs(3))
                .open_native()
                .map_err(flash_error)?;
            let connection = Connection::new(
                serial,
                info,
                ResetAfterOperation::HardReset,
                if manual_boot {
                    ResetBeforeOperation::NoReset
                } else {
                    ResetBeforeOperation::DefaultReset
                },
                115200,
            );
            Flasher::connect(
                connection,
                true,
                true,
                false,
                Some(target.chip()),
                Some(460800),
            )
            .map_err(|error| format!("bootloader-required:{}", flash_error(error)))
        })
    };
    let waiting = state.lock().unwrap_or_else(|p| p.into_inner())["waitingForBoot"] == true;
    let mut flasher = wait_for_boot(state, waiting, connect)?;
    // The original ESP32 ROM/stub has no GET_SECURITY_INFO command.
    // Read its security eFuses instead (same register layout as esptool).
    let secured = match target {
        FirmwareTarget::Esp32 => {
            let crypt = flasher
                .connection()
                .read_reg(0x3ff5a000)
                .map_err(flash_error)?;
            let boot = flasher
                .connection()
                .read_reg(0x3ff5a018)
                .map_err(flash_error)?;
            esp32_security_configured(crypt, boot)
        }
        FirmwareTarget::Esp32s3 => {
            let security = flasher.security_info().map_err(flash_error)?;
            security.flags & 5 != 0 || security.flash_crypt_cnt != 0
        }
    };
    if secured {
        return Err(
            "Automatic installation is unavailable on a secured or flash-encrypted board.".into(),
        );
    }
    if boundary.is_none() {
        begin_writing(state)?;
        if let Some(observe) = observer {
            observe(&state.lock().unwrap_or_else(|p| p.into_inner()));
        }
    }
    let segments: Vec<_> = firmware
        .iter()
        .filter(|s| {
            writes_segment(
                state.lock().unwrap_or_else(|p| p.into_inner())["preserveSetup"] == true,
                s.offset,
            )
        })
        .map(|s| Segment {
            addr: s.offset,
            data: Cow::Borrowed(s.bytes),
        })
        .collect();
    run_boundary(boundary, || {
        if boundary.is_some() {
            begin_writing_with_outcome(state, true)?;
        }
        flasher
            .write_bins_to_flash(
                &segments,
                &mut Progress {
                    observer,
                    state: state.clone(),
                    total: 1,
                },
            )
            .map_err(|e| e.to_string())
    })
}
fn run_boundary<T>(
    boundary: Option<&crate::flash_approval::FlashBoundary>,
    effect: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    match boundary {
        Some(boundary) => boundary.run(effect),
        None => effect(),
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn observer_receives_changed_progress_and_stage() {
        let updates = Arc::new(Mutex::new(Vec::new()));
        let captured = updates.clone();
        let observer: crate::FlashObserver =
            Arc::new(move |state| captured.lock().unwrap().push(state.clone()));
        let mut progress = Progress {
            observer: Some(&observer),
            state: Arc::new(Mutex::new(json!({}))),
            total: 1,
        };
        progress.init(0, 1000);
        progress.update(2);
        progress.update(100);
        progress.update(101);
        progress.verifying();
        let updates = updates.lock().unwrap();
        assert_eq!(updates.len(), 3);
        assert_eq!(updates[0]["progress"], 0);
        assert_eq!(updates[1]["progress"], 10);
        assert_eq!(updates[2]["stage"], "Verifying firmware");
    }

    #[test]
    fn each_segment_returns_from_verification_to_upload_progress() {
        use super::*;
        let state = Arc::new(Mutex::new(json!({"stage":"Waiting for boot mode"})));
        let mut progress = Progress {
            observer: None,
            state: state.clone(),
            total: 1,
        };
        for address in [0x1000, 0x8000, 0x10000] {
            progress.init(address, 400);
            assert_eq!(state.lock().unwrap()["stage"], "Uploading firmware");
            assert_eq!(state.lock().unwrap()["progress"], 0);
            progress.update(100);
            assert_eq!(state.lock().unwrap()["progress"], 25);
            progress.update(400);
            progress.verifying();
            assert_eq!(state.lock().unwrap()["stage"], "Verifying firmware");
            assert_eq!(state.lock().unwrap()["progress"], 100);
            progress.finish(false);
        }
    }
    use super::*;
    #[test]
    fn updates_write_partition_table_and_application_but_preserve_pairing_storage() {
        for offset in [0, 0x1000, 0x8000, 0x9000, 0xe000, 0x10000] {
            assert_eq!(
                writes_segment(true, offset),
                matches!(offset, 0x8000 | 0x10000)
            );
            assert!(writes_segment(false, offset));
        }
    }
    #[test]
    fn rejects_invalid_or_overlapping_images_before_opening_a_port() {
        assert!(validate_firmware(&[]).is_err());
        let invalid = [
            FirmwareSegment {
                offset: 0,
                bytes: &[0xe9],
            },
            FirmwareSegment {
                offset: 0x8000,
                bytes: &[0],
            },
            FirmwareSegment {
                offset: 0x10000,
                bytes: &[0xe9],
            },
        ];
        assert!(validate_firmware(&invalid).is_ok());
        assert!(validate_firmware_for(FirmwareTarget::Esp32, &invalid).is_err());
        let esp32 = [
            FirmwareSegment {
                offset: 0x1000,
                bytes: &[0xe9],
            },
            FirmwareSegment {
                offset: 0x8000,
                bytes: &[0],
            },
            FirmwareSegment {
                offset: 0x10000,
                bytes: &[0xe9],
            },
        ];
        assert!(validate_firmware_for(FirmwareTarget::Esp32, &esp32).is_ok());
        assert!(validate_firmware_for(FirmwareTarget::Esp32s3, &esp32).is_err());
        let bad = [
            FirmwareSegment {
                offset: 0,
                bytes: &[0],
            },
            FirmwareSegment {
                offset: 0x8000,
                bytes: &[0],
            },
            FirmwareSegment {
                offset: 0x10000,
                bytes: &[0xe9],
            },
        ];
        assert!(validate_firmware(&bad).is_err());
    }
}
