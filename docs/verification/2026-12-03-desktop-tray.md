# Clean-guest native tray Stop — 3 December 2026

**Still unverified.** No native tray Stop click was completed in this run. The
October development-rig observation remains separate evidence.

The same rebuilt embedded portable used by the [integrity comparison](2026-12-03-desktop-integrity.md)
reached the manual tray checkpoint in an AMD64 Windows Sandbox without vJoy or
HidHide. Authored input, marked receiver delivery, focus-loss cleanup and fresh
neutral rearm passed before that checkpoint. The applied profile was active.

The guest's default elevated Explorer initially restarted after being stopped,
so its notification area was unsuitable for the standard-user acceptance.
A subsequent disposable guest disabled automatic shell restart before replacing
Explorer with the standard account's shell. Its actual `Shell_TrayWnd` owner
was verified at integrity RID 8192, `elevated=false`. A further run waited for
`TrayNotifyWnd` and a settling interval before starting Cockpit.

Cockpit's icon could not be located in the visible main notification area or its
overflow. The overflow inspected in the earlier guest contained only the
display-controller eject item. A read-only native probe found Cockpit's hidden
`tray_icon_app` window but `Shell_NotifyIconGetRect` returned `E_FAIL`
(`-2147467259`) with a zero rectangle for its first icon ID. That ID follows the
installed tray-icon 0.25.1 per-process counter; Cockpit creates one icon without
a GUID. The guest virtual desktop measured 2033 by 1112 pixels. UI Automation
found no matching tray button for the exact `OpenSimGear Cockpit` tooltip.
Win+B produced no verified guest notification-area focus and was not counted.

The initial native/UIA probes ran under the guest launcher account; the
same-account follow-up below removes that query ambiguity. The unusual shell
replacement remains a limitation: these observations do not establish a
normal-user installed-release tray defect. Inspection of tray-icon
0.25.1 shows that its constructor keeps the hidden icon window and returns
success if initial `Shell_NotifyIcon(NIM_ADD)` registration fails, waiting for a
later `TaskbarCreated` notification. Consequently Cockpit reporting tray
availability alone does not prove a registered, visible icon. The registration
failure's cause here was not established, and no tray implementation was changed.

## Same-account follow-up

A startup-only follow-up removed the probe-account ambiguity. Cockpit, Explorer
and the native inspector had the exact same standard-account SID, integrity RID
8192, session ID 1, and `Default` desktop in `WinSta0`. Their process tokens were
unelevated. The `Shell_TrayWnd`, app window and `tray_icon_app` threads all
reported the `Default` desktop. The probe waited for `desktop_preferences` IPC
to return `trayAvailable=true` and `trayError=null`, then settled before querying.

From that exact account, `Shell_NotifyIconGetRect` still returned `E_FAIL` and a
zero rectangle for the app's existing tray window and icon ID 1. UI Automation
found only WebView Pane/Document matches for the exact tooltip name, with no
tray Button. This rules out the previous probe-user/session/desktop mismatch;
it does not recover the original `NIM_ADD` return or conclusively distinguish
registration failure from the replacement shell's icon visibility. No native
input or profile was requested. Normal app closure left zero app processes and
zero native workers, and the disposable guest was destroyed afterward.

WTS identified the signed-in session user as `WDAGUtilityAccount`, even though
the replacement shell and app belonged to the new standard account. This was
therefore still not a genuine standard-user sign-in. The installed Sandbox CLI
offers `ExistingLogin` or `System`, and its startup options expose no alternate
account sign-in. Microsoft's [configuration documentation](https://learn.microsoft.com/en-us/windows/security/application-security/application-isolation/windows-sandbox/windows-sandbox-configure-using-wsb-file)
identifies the default account; its [CLI documentation](https://learn.microsoft.com/en-us/windows/security/application-security/application-isolation/windows-sandbox/windows-sandbox-cli)
requires an existing active user session for `ExistingLogin`. No supported
genuine standard-user sign-in path was established in this Sandbox setup.

Follow-up artifacts are under `.tmp/j0/guest-same-account-ready/results/`:
`app-ready.json`, `same-account-native.json`, `same-account-uia.json`,
`probe-account.json`, `probe-cleanup.json` and `guest-destroyed.json`.

The fixture was explicitly aborted without counting a backend Stop as a tray
click. Its wrapper closed Cockpit before an additional gateway cleanup could
connect. The exact disposable guest was then destroyed through the Windows
Sandbox CLI, and listing running environments returned an empty list. Its app,
worker, SQLite store and temporary profile therefore have no surviving guest.
No host shell or registry settings were changed.

Raw local evidence is under `.tmp/j0/guest-tray-ready/results/`, including
`tray-ready.json`, `tray-owner-token.json`, `explorer-owners.json`,
`icon-probe.json`, `tray-uia.json` and the transcripts. No `tray-pass.json` from
this run should be treated as acceptance. A full Windows guest VM or normal
Windows desktop genuinely signed in as a standard user, with that user's
unchanged Explorer shell and a visible Cockpit notification icon, still needs the actual
tray Stop click, ten seconds stopped, refusal of a fresh input edge, and verified
native worker cleanup.
