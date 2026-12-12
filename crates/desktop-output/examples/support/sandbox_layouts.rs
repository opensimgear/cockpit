//! Exercise the private worker in each actual Windows package. Only the
//! disconnected guest prepared by windows-preview-sandbox.ps1 may run this.
use super::{intent, key, run_token, token, wait, Coordinator, Intent, Scope, OBSERVATIONS};
use osg_desktop_output::{
    transport::ProcessChannel,
    windows::{eligible_scope, now_us, process_identity},
};
use serde_json::{json, Value};
use std::{
    env, fs,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::HWND,
    System::Threading::CREATE_NO_WINDOW,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

const INPUTS: &str = r"C:\CockpitPreview";

pub(crate) fn verify_guest() -> Result<(), String> {
    if env::var("USERNAME").as_deref() != Ok("WDAGUtilityAccount")
        || env::current_exe().ok().as_deref()
            != Some(Path::new(INPUTS).join("receiver.exe").as_path())
        || !Path::new(INPUTS).join("run.txt").is_file()
        || !Path::new(r"C:\CockpitResult").is_dir()
    {
        return Err("Use the dedicated package Sandbox fixture.".into());
    }
    Ok(())
}

fn packages() -> Result<PathBuf, String> {
    let id = fs::read_to_string(Path::new(INPUTS).join("run.txt")).map_err(|e| e.to_string())?;
    let id = id.trim();
    if id.len() != 36
        || !id.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
    {
        return Err("Invalid Sandbox run ID.".into());
    }
    let root = PathBuf::from(format!(r"C:\Cockpit-{id}"));
    if env::current_dir().map_err(|e| e.to_string())? != root {
        return Err("Package directory does not belong to this guest.".into());
    }
    Ok(root)
}

struct Layout {
    original: HKL,
    loaded: HKL,
}
impl Drop for Layout {
    fn drop(&mut self) {
        unsafe {
            ActivateKeyboardLayout(self.original, 0);
            if self.loaded != self.original {
                UnloadKeyboardLayout(self.loaded);
            }
        }
    }
}

fn select_layout(code: &str) -> Result<Layout, String> {
    let original = unsafe { GetKeyboardLayout(0) };
    let text: Vec<u16> = code.encode_utf16().chain(Some(0)).collect();
    let loaded = unsafe { LoadKeyboardLayoutW(text.as_ptr(), KLF_ACTIVATE) };
    if loaded.is_null() {
        return Err(format!("Layout {code} unavailable in this guest."));
    }
    let layout = Layout { original, loaded };
    wait(Duration::from_millis(300));
    check_layout(code)?;
    Ok(layout)
}

fn check_layout(code: &str) -> Result<(), String> {
    let mut name = [0u16; 9];
    if unsafe { GetKeyboardLayoutNameW(name.as_mut_ptr()) } == 0
        || String::from_utf16_lossy(&name[..8]) != code
    {
        return Err(format!("Receiver is no longer using layout {code}."));
    }
    Ok(())
}

pub(super) fn check_target(window: HWND, scope: &Scope) -> Result<(), String> {
    if unsafe {
        GetForegroundWindow() != window || GetFocus() != window || GetActiveWindow() != window
    } || !eligible_scope(scope)?
    {
        return Err("Package receiver lost the foreground.".into());
    }
    Ok(())
}

fn exercise(
    exe: &Path,
    window: HWND,
    scope: &Scope,
    n: u64,
    layout: &str,
) -> Result<Value, String> {
    check_target(window, scope)?;
    check_layout(layout)?;
    let channel = ProcessChannel::spawn(exe)?;
    match ProcessChannel::spawn(exe) {
        Err(e) if e.contains("Another Cockpit process owns keyboard and mouse output") => (),
        _ => return Err("Second worker did not report the session lock.".into()),
    }
    let mut c = Coordinator::with_channel(Box::new(channel), now_us);
    c.activate(run_token(n), scope.clone())?;
    for owner in ["one", "two"] {
        c.arm(token(n, owner), "action".into())?;
    }
    OBSERVATIONS.lock().unwrap().clear();
    let mut deliveries = Vec::new();
    // Two producers hold the same physical Y position. Only the final
    // release should reach Windows. Right arrow verifies the extended flag.
    let mut send = |owner: &str, op: u64, usages: &[u16], expected: usize| -> Result<(), String> {
        check_target(window, scope)?;
        check_layout(layout)?;
        c.renew(run_token(n))?;
        let controls = usages.iter().copied().map(key).collect();
        let ack = c.submit(intent(n, owner, op, Intent::Held { controls }), now_us())?;
        if !ack.ok
            || ack.skipped
            || ack.uncertain
            || ack.scope_rejected
            || (ack.attempted, ack.confirmed) != (expected, expected)
        {
            return Err(format!(
                "Unexpected submission result for {owner} operation {op}."
            ));
        }
        deliveries.push(ack.confirmed);
        wait(Duration::from_millis(15));
        Ok(())
    };
    send("one", 1, &[0x1c], 1)?;
    send("two", 1, &[0x1c], 0)?;
    send("one", 2, &[], 0)?;
    if super::count(WM_KEYUP, Some(0x15)) != 0 {
        return Err("Shared key released early.".into());
    }
    send("two", 2, &[], 1)?;
    send("one", 3, &[0x4f], 1)?;
    send("one", 4, &[], 1)?;
    if layout == "00000407" {
        send("one", 5, &[0xe6, 0x14], 2)?;
        send("one", 6, &[], 2)?;
    }
    c.stop_all()?;
    c.stop_all()?;
    let snapshot = c.snapshot();
    if snapshot.uncertain
        || !snapshot.cleanup_complete
        || !snapshot.held.is_empty()
        || !snapshot.runs.is_empty()
    {
        return Err("Packaged Stop left ownership or uncertainty.".into());
    }
    drop(c);
    wait(Duration::from_millis(60));
    check_target(window, scope)?;
    check_layout(layout)?;
    let rows = OBSERVATIONS.lock().unwrap();
    let mut edges = Vec::new();
    let mut chars = Vec::new();
    for row in rows.iter() {
        let message = row["message"].as_u64().unwrap_or_default() as u32;
        if message == WM_CHAR {
            chars.push(
                row["wparam"]
                    .as_str()
                    .unwrap_or_default()
                    .parse::<u32>()
                    .map_err(|e| e.to_string())?,
            );
        } else if matches!(message, WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP)
            && row["injectedMarker"] == true
        {
            edges.push((
                row["scanCode"].as_u64().unwrap_or_default(),
                row["extended"] == 1,
                matches!(message, WM_KEYDOWN | WM_SYSKEYDOWN),
            ));
        }
    }
    let mut expected = vec![
        (0x15, false, true),
        (0x15, false, false),
        (0x4d, true, true),
        (0x4d, true, false),
    ];
    let text = if layout == "00000407" {
        expected.extend([
            (0x38, true, true),
            (0x10, false, true),
            (0x10, false, false),
            (0x38, true, false),
        ]);
        vec![122, 64]
    } else {
        vec![121]
    };
    if edges != expected || chars != text {
        return Err(format!(
            "Layout {layout} observed {edges:?} and character codes {chars:?}."
        ));
    }
    Ok(
        json!({"layout":layout,"edges":edges,"characters":chars,"confirmed":deliveries,
        "exclusive":true,"sharedHold":true,"stopped":true}),
    )
}

/// With the receiver still foreground, lose the parent channel or stop
/// renewing the run. Observe the release before any later Stop can help.
fn interrupted_hold(
    exe: &Path,
    window: HWND,
    scope: &Scope,
    n: u64,
    expire: bool,
) -> Result<(), String> {
    let mut c = Coordinator::with_channel(Box::new(ProcessChannel::spawn(exe)?), now_us);
    check_target(window, scope)?;
    c.activate(run_token(n), scope.clone())?;
    c.arm(token(n, "source"), "action".into())?;
    OBSERVATIONS.lock().unwrap().clear();
    check_target(window, scope)?;
    let hold = Intent::Held {
        controls: vec![key(0x04)],
    };
    // Start the bound before renewal so even a blocking channel destructor
    // cannot count a lease timeout as proof of the EOF path.
    let lease = Duration::from_micros(osg_desktop_output::protocol::LEASE_US);
    let started = Instant::now();
    c.renew(run_token(n))?;
    let ack = c.submit(intent(n, "source", 1, hold), now_us())?;
    wait(Duration::from_millis(20));
    if !ack.ok
        || ack.confirmed != 1
        || ack.uncertain
        || ack.skipped
        || ack.scope_rejected
        || super::count(WM_KEYDOWN, Some(0x1e)) != 1
        || super::count(WM_KEYUP, None) != 0
    {
        return Err("Missing exclusive A hold before interruption.".into());
    }
    if expire {
        wait(lease + Duration::from_millis(180));
        if super::count(WM_KEYUP, Some(0x1e)) != 1 || c.renew(run_token(n)).is_ok() {
            return Err("Expired hold was not released or the old run could be renewed.".into());
        }
        c.stop_all()?;
    }
    // On the EOF path no release, pause, or Stop was sent.
    drop(c);
    if !expire {
        while super::count(WM_KEYUP, Some(0x1e)) == 0 && started.elapsed() < lease {
            wait(Duration::from_millis(2));
        }
        if started.elapsed() >= lease {
            return Err("Pipe closure did not release the hold before the lease deadline.".into());
        }
    }
    wait(Duration::from_millis(80));
    check_target(window, scope)?;
    if super::count(WM_KEYDOWN, None) != 1
        || super::count(WM_KEYUP, None) != 1
        || super::count(WM_KEYUP, Some(0x1e)) != 1
    {
        return Err("Missing or repeated release after interruption.".into());
    }
    Ok(())
}

// Keep the first receiver alive and pumping messages while Windows activates a
// second instance. Do not attach the new receiver to another input queue.
fn handoff(window: HWND, scope: &Scope) -> Result<(), String> {
    check_target(window, scope)?;
    let exe = env::current_exe().map_err(|e| e.to_string())?;
    let mut next = Command::new(exe)
        .args(["--accept-sandbox-layouts", "handoff"])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| e.to_string())?;
    let result = (|| {
        let next_scope = Scope::Application {
            identity: process_identity(next.id())?,
        };
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut transferred = false;
        loop {
            wait(Duration::from_millis(10));
            if let Some(status) = next.try_wait().map_err(|e| e.to_string())? {
                if !status.success() || !transferred {
                    return Err(format!(
                        "Second receiver {status}, foreground transferred: {transferred}"
                    ));
                }
                break;
            }
            if Instant::now() >= deadline {
                return Err("Second receiver timed out.".into());
            }
            if !transferred && eligible_scope(&next_scope)? {
                if eligible_scope(scope)? {
                    return Err("The previous receiver retained foreground eligibility.".into());
                }
                transferred = true;
            }
        }
        fs::write(
            r"C:\CockpitResult\handoff.json",
            json!({"from":std::process::id(),"to":next.id(),"previousIneligible":true}).to_string(),
        )
        .map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = next.kill();
        let _ = next.wait();
    }
    result
}

pub(crate) fn run(window: HWND, scope: Scope, mode: &str) -> Result<(), String> {
    let second = match mode {
        "both" => false,
        "handoff" => true,
        _ => return Err("Invalid package receiver phase.".into()),
    };
    let root = packages()?;
    let portable = root.join("OpenSimGear-Cockpit").join("osg-cockpit.exe");
    let installed = root.join("installed").join("osg-cockpit.exe");
    // The installer can briefly own focus before the first run. Never
    // reacquire focus during a run or force it for the second process.
    if !second && unsafe { GetForegroundWindow() != window } {
        unsafe { super::foreground(window) };
    }
    wait(Duration::from_millis(100));
    check_target(window, &scope)?;
    let mut portable_checks = vec![];
    let mut installed_checks = vec![];
    for (i, code) in ["00000409", "00000407"].iter().enumerate() {
        let _layout = select_layout(code)?;
        let n = 2 * i as u64 + 1;
        portable_checks.push(exercise(&portable, window, &scope, n, code)?);
        installed_checks.push(exercise(&installed, window, &scope, n + 1, code)?);
    }
    for (mode, exe, checks) in [
        ("portable", portable, portable_checks),
        ("installed", installed, installed_checks),
    ] {
        interrupted_hold(&exe, window, &scope, 5, false)?;
        interrupted_hold(&exe, window, &scope, 6, true)?;
        let receipt = json!({"mode":mode,"layouts":checks,"gameQualified":false,"receiver":std::process::id(),
            "releaseOnPipeClose":true,"releaseOnLeaseExpiry":true,"expiredRenewalRejected":true});
        let prefix = if second { "second-" } else { "" };
        fs::write(
            format!(r"C:\CockpitResult\{prefix}{mode}-layouts.json"),
            receipt.to_string(),
        )
        .map_err(|e| e.to_string())?;
    }
    if second {
        Ok(())
    } else {
        handoff(window, &scope)
    }
}
