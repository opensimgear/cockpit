# M4: mapping editor and deterministic built-ins

Issue #30 adds editable drafts, logical target layouts, input learning, one-to-one presets, rule chains, modifier/layer gates and a paged raw/transformed/output inspector. Native output and visibility stay independently disabled by their qualification gates.

## Semantics

Draft saves use the existing bounded, validated profile store and never replace a running engine. Explicit preview start validates the candidate and assignments before releasing the previous run and establishing fresh baselines. Real live replacement still requires Stop and a new qualified output session. Advanced JSON is validated by the native compiler before becoming an editable draft.

Built-ins use integer arithmetic and explicit runtime time. Axis transforms apply dead zone, inversion, scale (1000 = unity), clamp and optional piecewise interpolation in that order. Merge subtracts the first unipolar axis from the second; split selects one bipolar half into a unipolar axis. Button-to-axis uses declared pressed/released values. Thresholds use separate press and release limits. Chords require all inputs. Gates provide modifiers/layers; disabling a gate removes its contribution and downstream timing, and a held momentary button must release before it can re-arm after a layer change. Toggles react to rising edges.

Single taps defer until the double-tap window expires; a second short tap cancels the single tap and produces a double tap. Hold starts at its threshold and ends on release. A pulse runs its full duration after release; repeat stops on release. A new macro press replaces that node's ordered sequence. Macros contain at most 16 steps, start at zero, end released, and last at most 60 seconds. Temporal nodes reserve from the shared 256-timer budget. Catch-up work is bounded even when a hidden intermediate rule would produce no output reports.

Buttons combine producer contributions with OR, so releasing one owner cannot release another hold. Multiple axis/hat producers require a complete priority list. The inspector shows each node, normalized inputs, native raw samples when available, transformed value, output, contribution, writer order and next deadline. Native raw snapshots are display observations and may be newer than the engine sample; they never feed mappings. Display polling is throttled to four updates per second and 32 nodes per page.

Learning starts only after mapping Stop. It observes the native report journal on the worker thread for up to 30 seconds, pins the source generation, ignores axis changes below 2048 normalized units, and presents simultaneous candidates explicitly. A learned control changes only the local draft assignment; Save remains explicit. Gaps, reconnects and timeout stop learning without output.

## Validation

Portable traces cover curve endpoints, threshold noise, chords, toggles, deferred tap/double-tap/hold, overlapping pulses, layer changes during held buttons, Stop during a macro, cancellation before advancing after source loss, and bounded repeat catch-up. Existing transport tests pass (148 tests). Frontend helper coverage is 100%; changed native modules exceed 70% coverage.

The running Windows Tauri WebView was exercised through its UI: a synthetic recording profile was created, a pulse was edited and saved with a 5000 microsecond duration, preview started, and the UI thread was deliberately busy for 150 milliseconds. The native worker still recorded the timed release. No JavaScript exceptions occurred and live-output controls remained disabled. Evidence is under `.research/controller-mapping-m0/inspect-editor-ui.mjs` and `cockpit-m4-editor.png`.

## Implementation acceptance — 16 October 2026

The editor implementation has three original criteria verified. At the user's
request, the remaining “Native output continues while the UI is busy” criterion
is transferred, unchecked, to [#51](https://github.com/opensimgear/cockpit/issues/51).
The recording proof does not qualify real virtual-driver delivery. This permits
implementation closure of #30 without enabling live output or claiming the
transferred check passed. Linux/macOS remain deferred separately.

Local CI against a clean committed source export passes the frontend type/Svelte
check (zero errors/warnings), transport tests, all frontend coverage commands
and UI production build. Portable mapping coverage passes all nine modules
(minimum 92.72%); the rules module has 97.87%. Windows mapping-host coverage also
passes all six modules (minimum 72.99%). These automated checks cover the delivered
editor, transformations, inspector, recording path and ownership boundaries.

## Windows vJoy follow-up, 2 December 2026

The operator held and released A three times on the Xbox Bluetooth Gamepad.
The running dev Cockpit used a private database. The profile routed the same
physical button (`hid:0009:0001:0:0:5`) directly to vJoy button 1 and through
a 250 ms pulse to button 2. Slot 2 had eight buttons, two axes (0–32767)
and one continuous hat. A synchronous loop occupied the main WebView thread
for 45,000 ms, measured with `performance.now()`.

A separate Windows process running the repository's `RawInputProbe.cs`
captured slot 2 with `--vjoy-trace`. Times below are milliseconds from the
receiver's capture start on its 10 MHz clock. Each press set both buttons,
the pulse deadline released button 2, and the physical release cleared button 1.

| A hold | Both pressed | Pulse released | Direct released | Pulse width |
| --- | ---: | ---: | ---: | ---: |
| 1 | 16825.053 | 17075.151 | 19266.095 | 250.098 |
| 2 | 20717.664 | 20967.930 | 23744.994 | 250.267 |
| 3 | 24791.364 | 25041.974 | 27051.377 | 250.611 |

The receiver decoded a neutral baseline and all nine expected state changes
without overflow, missing transitions or extra transitions. Bracketing probe
startup and the WebView call placed all nine changes inside the occupied
interval. The same profile owner survived the load. Stop cleared the owner,
slot 2 returned to free, and the temporary profile was deleted. An earlier
restart with the Xbox baseline pending correctly refused activation. A fresh
stick report and explicit recovery preceded the measured run.

Local checks passed for all 222 portable mapping tests, all 186 Windows
mapping-host tests and the ten controller timing and axis-range diagnostics.
Both mapping coverage scripts passed their per-module production-line gates.

This closes the busy-UI acceptance in [#51](https://github.com/opensimgear/cockpit/issues/51).
Broader Windows mapping qualification continues in [#54](https://github.com/opensimgear/cockpit/issues/54).

| Artifact | SHA-256 |
| --- | --- |
| Dev Cockpit executable | `139a754e6f69b8258efe2f619518363031750f9dd60cf29b17c322abfac9615f` |
| Independent receiver executable | `92a121608d515cc6a22eda214aac1365ceec54e91cea44f8c15e72510cbf07b2` |
| Slot 2 binary receipt trace | `4be03ef866f6ae9985e06514883ae07fc86e0d814ba7ecc4788e1146c7f795dc` |
