use super::{
    capture, typed_controller_usage, Device, Mac, NativeDevice, NativeHandle, Provider, Wake,
};
use crate::{
    capture::{macos::Topology, Shared},
    visibility::suppression::Control,
};
use iohidmanager::hid::{
    DeviceMatch, HidCollectionType, HidDevice, HidElement, HidElementType, HidManager,
    HidManagerOptions, HidUsage,
};
use std::sync::{atomic::AtomicBool, Arc};

fn manager() -> Result<HidManager, String> {
    let manager = HidManager::with_options(
        HidManagerOptions::DO_NOT_LOAD_PROPERTIES | HidManagerOptions::DO_NOT_SAVE_PROPERTIES,
    )
    .map_err(|error| capture::permission_error("macos", error))?;
    manager
        .set_device_matching_multiple(&[
            DeviceMatch::usage(HidUsage::Joystick),
            DeviceMatch::usage(HidUsage::GamePad),
            DeviceMatch::usage(HidUsage::Custom(1, 8)),
        ])
        .map_err(|error| error.to_string())?;
    Ok(manager)
}

pub(super) struct NativeProvider(pub(super) Arc<Wake>);

fn typed_gamepad_element(element: &HidElement) -> bool {
    if !matches!(
        element.element_kind(),
        HidElementType::InputButton | HidElementType::InputAxis | HidElementType::InputMisc
    ) || !typed_controller_usage(element.usage_page(), element.usage())
        || element.is_relative()
        || element.is_array()
        || element.report_count() != 1
    {
        return false;
    }
    // Only read values within a controller application, never a keyboard,
    // pointer, or system application nested inside the controller.
    let mut parent = element.parent();
    let mut controller = false;
    for _ in 0..32 {
        let Some(collection) = parent else {
            return controller;
        };
        if collection.collection_type() == Some(HidCollectionType::Application) {
            if collection.usage_page() != 1 || !matches!(collection.usage(), 4 | 5 | 8) {
                return false;
            }
            controller = true;
        }
        parent = collection.parent();
    }
    false
}

impl Provider for NativeProvider {
    fn scan(&mut self) -> Result<Vec<(String, Box<dyn Device>)>, String> {
        let manager = manager()?;
        let mut devices: Vec<(String, Box<dyn Device>)> = Vec::new();
        for device in manager.live_devices() {
            if devices.len() >= 1024 {
                return Err("Too many IOHID interfaces.".into());
            }
            let id = device.id().map_err(|error| error.to_string())?;
            // Own a separate handle that survives the enumeration manager.
            let device = HidDevice::from_id(id).map_err(|error| error.to_string())?;
            let native = device
                .elements()
                .into_iter()
                .filter(typed_gamepad_element)
                .collect();
            devices.push((
                id.0.to_string(),
                Box::new(NativeDevice {
                    handle: NativeHandle {
                        device,
                        native,
                        ready: Arc::default(),
                        wake: self.0.clone(),
                    },
                    opened: false,
                }),
            ));
        }
        Ok(devices)
    }
}

pub(crate) fn run(
    shared: Shared,
    stop: Arc<AtomicBool>,
    control: Control,
    wake: Arc<Wake>,
) -> Result<(), String> {
    let topology = Arc::new(Topology::new(wake.clone()));
    let manager = manager()?;
    // Start removal first, then matching, before enumerating any live handles.
    let removal = topology.clone();
    let _removal = manager
        .on_device_removal(move |device| {
            removal.removed(
                device
                    .id()
                    .map(|id| id.0.to_string())
                    .map_err(|error| format!("Cannot identify a removed IOHID device: {error}")),
            );
        })
        .map_err(|error| capture::permission_error("macos", error))?;
    let arrival = topology.clone();
    let _arrival = manager
        .on_device_matching(move |_| arrival.arrived())
        .map_err(|error| capture::permission_error("macos", error))?;
    capture::macos::run(
        Mac::with_wake(wake.clone()),
        shared,
        &stop,
        control,
        &wake,
        &topology,
    )
}
