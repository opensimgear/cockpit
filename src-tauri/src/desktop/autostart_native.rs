use super::{
    autostart_registration::{self, ChangeError, Snapshot, WriteError},
    autostart_registration_name, autostart_source,
};
use serde_json::{json, Value};
use std::{path::PathBuf, sync::Mutex};
use tauri::{AppHandle, Manager};

pub(super) struct Registration {
    name: String,
    executable: PathBuf,
    manager: auto_launch::AutoLaunch,
    writes: Mutex<()>,
}

impl Registration {
    pub(super) fn new(app: &AppHandle) -> auto_launch::Result<Self> {
        let name = autostart_registration_name(app);
        let executable = std::env::current_exe()?;
        #[cfg(target_os = "linux")]
        let executable = app.env().appimage.filter(|path| path.to_str().is_some()).map(PathBuf::from).unwrap_or(executable);
        #[cfg(target_os = "macos")]
        let executable = executable.canonicalize()?;

        let launch_path = executable.to_string_lossy();
        #[cfg(windows)]
        let launch_path = format!("\"{launch_path}\"");
        let mut builder = auto_launch::AutoLaunchBuilder::new();
        builder.set_app_name(&name).set_app_path(&launch_path);
        #[cfg(target_os = "macos")]
        builder.set_macos_launch_mode(auto_launch::MacOSLaunchMode::LaunchAgent);

        Ok(Self { name, executable, manager: builder.build()?, writes: Mutex::new(()) })
    }

    fn snapshot(&self) -> Result<Snapshot, String> {
        #[cfg(windows)]
        let records = || autostart_source::registration_values(&self.name).map_err(|error| error.to_string());
        #[cfg(windows)]
        let installed = |values: &[Option<_>; 4]| values[0].is_some() || values[1].is_some();
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let source = autostart_source::Source::registration(&self.name)?;
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let records = || source.registration_bytes().map_err(|error| error.to_string());
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let installed = Option::is_some;

        autostart_registration::stable_registration(
            &self.name,
            self.executable.as_os_str().as_encoded_bytes(),
            records,
            || self.manager.is_enabled().map_err(|error| error.to_string()),
            installed,
        )
    }

    fn write(&self, enabled: bool) -> Result<(), WriteError> {
        let result = if enabled { self.manager.enable() } else { self.manager.disable() };
        result.map_err(|error| match error {
            auto_launch::Error::Io(error) if permission_denied(&error) => WriteError::Denied,
            _ => WriteError::Other,
        })
    }
}

fn permission_denied(error: &std::io::Error) -> bool {
    if error.kind() == std::io::ErrorKind::PermissionDenied {
        return true;
    }
    // The Windows registry adapter passes the HRESULT through as the raw I/O error.
    #[cfg(windows)]
    if error.raw_os_error() == Some(windows::Win32::Foundation::E_ACCESSDENIED.0) {
        return true;
    }
    false
}

pub(super) fn read(app: &AppHandle) -> Result<(bool, String), String> {
    let registration = app.try_state::<Registration>().ok_or(ChangeError::Unavailable.message())?;
    let _write = registration.writes.lock().unwrap_or_else(|error| error.into_inner());
    registration.snapshot().map(|snapshot| (snapshot.enabled, snapshot.hash))
        .map_err(|_| ChangeError::Unavailable.message().into())
}

pub(super) fn change<Guard>(
    app: &AppHandle,
    enabled: bool,
    expected: &str,
    source: &str,
    authorize: impl FnOnce() -> Result<Guard, String>,
) -> Result<Value, ChangeError> {
    let registration = app.try_state::<Registration>().ok_or(ChangeError::Unavailable)?;
    let gateway = app.try_state::<crate::NativeGateway>();
    let _activity = gateway.as_ref().map(|gateway| gateway.0.activity_mutation());
    let _write = registration.writes.lock().unwrap_or_else(|error| error.into_inner());
    let authority = authorize().map_err(|_| ChangeError::Unauthorized)?;
    let before = registration.snapshot().map_err(|_| ChangeError::Unavailable)?;
    let result = autostart_registration::commit(&before, expected, enabled,
        || registration.write(enabled), || registration.snapshot());
    drop(authority);

    if let Some(gateway) = gateway.as_ref() {
        let old = json!({"enabled":before.enabled});
        let new = result.as_ref().map_or_else(|_| old.clone(), |after| json!({"enabled":after.enabled}));
        gateway.0.record_external_change("set_autostart", None, None, &old, &new,
            result.as_ref().err().map(ChangeError::message), source);
    }
    result.map(|after| json!({"supported":true,"enabled":after.enabled,"registrationHash":after.hash}))
}
