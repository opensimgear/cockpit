use super::{InstallOutcome, InstallPhase};
use std::path::Path;

const VERIFY_SIGNATURE_SCRIPT: &str = r#"$ErrorActionPreference = 'Stop'
try {
    $signature = Get-AuthenticodeSignature -LiteralPath $env:OSG_DEPENDENCY_INSTALLER
    if ($signature.Status -ne 'Valid') { throw 'Installer publisher signature could not be verified.' }
} catch {
    [Console]::Error.WriteLine($_.Exception.Message)
    exit 1
}"#;

#[cfg(windows)]
pub(crate) fn verify_authenticode(path: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let system =
        std::env::var_os("SystemRoot").ok_or("Windows system directory is unavailable.")?;
    let result = std::process::Command::new(
        Path::new(&system).join("System32/WindowsPowerShell/v1.0/powershell.exe"),
    )
    .args([
        "-NoLogo",
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        VERIFY_SIGNATURE_SCRIPT,
    ])
    .env("OSG_DEPENDENCY_INSTALLER", path)
    .creation_flags(0x08000000)
    .output()
    .map_err(|error| format!("Could not verify installer publisher signature: {error}"))?;
    if result.status.success() {
        Ok(())
    } else {
        let detail = String::from_utf8_lossy(&result.stderr).trim().to_owned();
        Err(if detail.is_empty() {
            "Installer publisher signature could not be verified.".into()
        } else {
            format!("Installer publisher signature could not be verified: {detail}")
        })
    }
}

#[cfg(not(windows))]
pub(crate) fn verify_authenticode(_path: &Path) -> Result<(), String> {
    Err("Authenticode verification is available only on Windows.".into())
}

#[cfg(windows)]
struct ComApartment;

#[cfg(windows)]
impl ComApartment {
    fn initialize() -> Result<Self, String> {
        use windows::Win32::System::Com::{
            CoInitializeEx, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
        };
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).ok() }
            .map_err(|error| format!("Could not initialize Windows installer launch: {error}"))?;
        Ok(Self)
    }
}

#[cfg(windows)]
impl Drop for ComApartment {
    fn drop(&mut self) {
        unsafe { windows::Win32::System::Com::CoUninitialize() }
    }
}

#[cfg(windows)]
pub(crate) struct Prepared {
    _apartment: ComApartment,
    verb: Vec<u16>,
    file: Vec<u16>,
}

#[cfg(windows)]
pub(crate) fn prepare(path: &Path) -> Result<Prepared, String> {
    let path = path
        .to_str()
        .ok_or("Installer path is not valid Windows text.")?;
    let apartment = ComApartment::initialize()?;
    Ok(Prepared {
        _apartment: apartment,
        verb: "runas".encode_utf16().chain(Some(0)).collect(),
        file: path.encode_utf16().chain(Some(0)).collect(),
    })
}

#[cfg(not(windows))]
pub(crate) struct Prepared;

#[cfg(not(windows))]
pub(crate) fn prepare(_path: &Path) -> Result<Prepared, String> {
    Err("Windows installer launch is available only on Windows.".into())
}

#[cfg(windows)]
struct ChildHandle(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Drop for ChildHandle {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

#[cfg(windows)]
pub(crate) fn launch_and_wait(
    prepared: Prepared,
    before_consent: impl FnOnce() -> Result<(), String>,
    installing: impl FnOnce(),
) -> InstallOutcome {
    use windows::Win32::UI::{
        Shell::{
            ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS,
            SHELLEXECUTEINFOW,
        },
        WindowsAndMessaging::SW_SHOWNORMAL,
    };
    use windows_sys::Win32::{
        Foundation::HANDLE,
        System::Threading::{GetExitCodeProcess, WaitForSingleObject},
    };

    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: windows::core::PCWSTR(prepared.verb.as_ptr()),
        lpFile: windows::core::PCWSTR(prepared.file.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..unsafe { std::mem::zeroed() }
    };

    if let Err(message) = before_consent() {
        return InstallOutcome::failed(message);
    }
    let result = unsafe { ShellExecuteExW(&mut info) };
    let process = info.hProcess.0 as HANDLE;
    let child = if process.is_null() {
        None
    } else {
        Some(ChildHandle(process))
    };
    if let Err(error) = result {
        let system_error = std::io::Error::last_os_error();
        let cancelled =
            (error.code().0 as u32 & 0xFFFF) == 1223 || system_error.raw_os_error() == Some(1223);
        return if cancelled {
            InstallOutcome::from_exit_code(Some(1223))
        } else {
            InstallOutcome::failed(format!("Could not start dependency setup: {system_error}"))
        };
    }
    let Some(_child) = child else {
        return InstallOutcome {
            phase: InstallPhase::Uncertain,
            exit_code: None,
            message: "Windows started setup without returning its process handle; completion is uncertain.".into(),
        };
    };
    // The callback means the elevated child is now owned and observable, not
    // merely that a consent prompt or shell handoff has begun.
    installing();
    if unsafe { WaitForSingleObject(process, u32::MAX) } != 0 {
        return InstallOutcome {
            phase: InstallPhase::Uncertain,
            exit_code: None,
            message: format!(
                "Could not confirm dependency setup completion: {}",
                std::io::Error::last_os_error()
            ),
        };
    }
    let mut code = 0u32;
    if unsafe { GetExitCodeProcess(process, &mut code) } == 0 {
        return InstallOutcome {
            phase: InstallPhase::Uncertain,
            exit_code: None,
            message: format!(
                "Could not read the dependency setup result: {}",
                std::io::Error::last_os_error()
            ),
        };
    }
    InstallOutcome::from_exit_code(Some(code as i32))
}

#[cfg(not(windows))]
pub(crate) fn launch_and_wait(
    _prepared: Prepared,
    _before_consent: impl FnOnce() -> Result<(), String>,
    _installing: impl FnOnce(),
) -> InstallOutcome {
    InstallOutcome::failed("These installers require Windows.")
}
