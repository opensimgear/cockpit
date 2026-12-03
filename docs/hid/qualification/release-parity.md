# First desktop release: Windows, macOS and Linux

The intended release standard is the same user-visible behavior on all three
platforms where it can be delivered safely. Different installers, APIs and
explicit permission flows are compatible with parity. An unimplemented adapter,
an unverified platform or a missing distribution entitlement is not evidence
that a feature is impossible. No platform-specific feature is removed by this
plan; capabilities outside the common core need an explicit release decision.

## Candidate shared release gates

| Capability | Same user-visible pass condition | Current gap / next proof |
| --- | --- | --- |
| Install and launch | A fresh user can install the intended distribution, launch it, restart without losing saved work, and uninstall it without leaving a running helper. | Use actual release artifacts on Windows, macOS and a named native Linux distro/session. Local debug launch smoke and WSL build tests are not substitutes. |
| Physical gamepad input | Discover a named supported wired and Bluetooth device, show buttons/axes in preview, bind and use both in a profile, and reject stale input across unplug, app restart and suspend. No ability to capture system controls or silently seize a controller. | The ordinary mapped-input path currently uses a production backend on Windows; macOS and Linux still have an explicit qualification gate. Qualify the typed macOS IOHID and Linux evdev adapters, then enable production only with lifecycle evidence. |
| Profiles and companions | Create, save, reopen, import and export the same portable profile; pair a supported browser companion; verify live preview, valid/invalid assignment, apply and Stop with independently observed results. | Run the same focused suites locally and repeat native package/runtime checks on all three platforms. ESP32/Pico stay deferred. |
| Raw HID inspection, capture and replay | Match the exact selected interface and metadata; distinguish real original bytes from typed values; fail safely on restricted or ambiguous interfaces; capture/replay with clear provenance and no stale generation. | Keep device-specific limits visible. Do not equate typed gamepad support with raw capture. Qualify the same representative fixtures and devices on each OS. |
| Scoped keyboard/mouse output | Where safely supported, only an explicitly scoped, foreground target receives input; focus loss, Stop, permission revocation and restart retire or recover holds without replay. | The current Cockpit backend is Windows-only. Apple's [Quartz event API](https://developer.apple.com/documentation/coregraphics/cgevent/post%28tap%3A%29) and the Linux [Remote Desktop portal](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.RemoteDesktop.html) are candidates, not proof of equivalent scope or safe cleanup. If a target compositor or session cannot prove the scope, leave that mode unavailable. |
| Virtual controller output | A game can see a bounded virtual controller; lifecycle and cleanup match user expectations. | Windows uses vJoy. Linux [uinput](https://docs.kernel.org/input/uinput.html) is available in principle but the Cockpit adapter is not qualified. The macOS helper requires a separately approved [virtual-HID entitlement](https://developer.apple.com/documentation/bundleresources/system-extensions) and signed distribution. Don't count platform-specific driver names as features; qualify equivalent output behavior. |

Game-specific telemetry/control depends on the simulator and version actually
available on each platform. Driver-specific visibility features such as HidHide
need not be replicated by name. Do not promise equivalent suppression where a
safe mechanism has not been demonstrated, and do not silently substitute
system-wide input for an application-scoped feature.

## Wired Vader 4: keep raw HID and mapped input separate

On the connected Apple Silicon Mac, the independent probe and Cockpit matched the
wired device's exact 212-byte descriptor and 35 elements. The descriptor has an
unnumbered input layout and a vendor output layout with report ID 49. The
[USB HID specification](https://www.usb.org/sites/default/files/documents/hid1_11.pdf)
requires report ID prefixes when a descriptor uses report IDs. Keep this
descriptor diagnostic and the generic raw-capture refusal; do not guess a
prefix or relax system-control protection to make the hardware pass. The
Bluetooth identity exposes a system-control input and remains metadata-only.

Use the typed controller path for the common remapping experience. The macOS
candidate limits enumeration and value callbacks to supported, absolute
buttons/axes/hats in a controller application, rather than interpreting the raw
byte framing. A native, opt-in qualification run reached a baseline for 21
controls on this wired controller. The standalone element probe returned
15 button and six axis values without opening a raw receiver. In a separate
physical check, the routed typed values showed a press/release and two stick
axes moving and returning to center. A real USB disconnect retired the old
binding; reconnect retained the logical source identity but started generation
2 at sequence 1 with all button values neutral. These are development
qualification results for one wired controller, not packaged operation or
general macOS production enablement.
Apple's [Game Controller framework](https://developer.apple.com/documentation/gamecontroller/gccontroller)
is an option for recognized gamepads, but it did not enumerate this wired device
in the local check.

Next, prove stale-event fencing at packaged profile Apply/Stop and check
suspend/resume and access changes. Repeat the common core on physical
Windows, macOS and Linux using the same workflow and
record the actual device, OS/session, artifact and observed result before go-live.
