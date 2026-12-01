use std::path::Path;

#[cfg(windows)]
pub(super) fn process_identity(pid: u32) -> Option<String> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, FILETIME},
        System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    };
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return None;
    }
    let mut creation = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    let ok = unsafe { GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user) };
    unsafe { CloseHandle(handle) };
    if ok == 0 || exit.dwLowDateTime != 0 || exit.dwHighDateTime != 0 {
        return None;
    }
    Some(
        ((u64::from(creation.dwHighDateTime) << 32) | u64::from(creation.dwLowDateTime))
            .to_string(),
    )
}

#[cfg(not(windows))]
pub(super) fn process_identity(_pid: u32) -> Option<String> {
    None
}

#[cfg(windows)]
pub(super) fn boot_identity() -> String {
    use std::{
        os::windows::io::AsRawHandle,
        os::windows::process::CommandExt,
        process::{Command, Stdio},
    };
    use windows_sys::Win32::System::Threading::WaitForSingleObject;

    // Kernel-General event 12 is written when Windows starts. Unlike a derived
    // wall-clock timestamp, this remains stable across clock adjustments.
    // https://learn.microsoft.com/en-us/troubleshoot/windows-server/performance/troubleshoot-unexpected-reboots-system-event-logs
    const SCRIPT: &str = r#"$ErrorActionPreference = 'Stop'
$event = Get-WinEvent -FilterHashtable @{ LogName = 'System'; ProviderName = 'Microsoft-Windows-Kernel-General'; Id = 12 } -MaxEvents 1
if ($null -eq $event) { exit 2 }
[Console]::Out.WriteLine($event.RecordId.ToString() + '|' + $event.TimeCreated.ToUniversalTime().ToString('o'))"#;
    let Some(system_root) = std::env::var_os("SystemRoot") else {
        return "unknown".into();
    };
    let Ok(mut child) = Command::new(
        Path::new(&system_root).join("System32/WindowsPowerShell/v1.0/powershell.exe"),
    )
    .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", SCRIPT])
    .creation_flags(0x08000000)
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null())
    .spawn()
    else {
        return "unknown".into();
    };
    let wait = unsafe { WaitForSingleObject(child.as_raw_handle(), 3_000) };
    if wait != 0 {
        let _ = child.kill();
        let _ = child.wait();
        return "unknown".into();
    }
    let Ok(output) = child.wait_with_output() else {
        return "unknown".into();
    };
    let marker = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if output.status.success() && !marker.is_empty() && marker.len() <= 128 {
        format!("kernel-general:{marker}")
    } else {
        "unknown".into()
    }
}

#[cfg(not(windows))]
pub(super) fn boot_identity() -> String {
    "unknown".into()
}
