# Ordinary and higher-integrity receivers — 3 December 2026

The rebuilt embedded development portable passed this bounded J0 comparison in
an isolated AMD64 Windows Sandbox without vJoy or HidHide. Networking and
clipboard redirection were disabled. Cockpit ran under a standard guest account;
the elevated account ran only a receive-only window and a foreground relay.
No host receiver or host input injector was used.

The executable SHA-256 is
`b0474309a31964d734720218ca13d42f57b134a9346acaaa12392d3445aef37a`.
The staged portable ZIP SHA-256 is
`5dc0cc9a21e640e632555b4eeb136c0e20cc80ae38537c8e0aca4548a2f052a8`.
This is an unsigned development acceptance artifact, with qualification metadata
kept false. It is not an installed-release acceptance result.

## Native submission and receiver observations

Both phases explicitly used **desktop-wide** scope. The native process tokens
reported integrity RID 8192 and `elevated=false` for Cockpit and the ordinary
receiver; the higher-integrity receiver reported RID 12288 and `elevated=true`.
The guest reported Windows 10.0.26100 and WebView2 158.0.4370.45.

After a fresh neutral baseline, authored debug-controller input produced one
marked A key-down and key-up in the ordinary receiver. Native acknowledgements
reported two attempted and two confirmed records; the receiver separately
recorded two marked keyboard messages. Output was Active, and its native worker
reported eligible. The key was released before moving to the elevated receiver.

With the elevated receiver confirmed foreground, Stop retired the old session
and a fresh Apply obtained a new native worker. A fresh false/true input pair
using the new owner was attempted. The worker reported a live, **ineligible**
scope: eligibility was refused before any native submission. The new session
had zero delivery outcomes and the elevated receiver had zero marked input
messages. This is native admission refusal, not an inference from a short
`SendInput` count. Desktop-wide scope rules out an application-scope mismatch;
the worker's explicit eligibility receipt distinguishes denial from merely
waiting for an input baseline.

The parent notification cache could still report eligible across the guest's
account boundary. The inspector now gives the native worker's ineligible receipt
precedence for readiness, reports **Paused**, and exposes
“Foreground scope is not eligible for keyboard and mouse output.” Cached false
eligibility does not prevent a fresh neutral Arm from checking the actual
foreground again. Regression tests cover repeated denial polls, neutral rearm,
and the missing-receipt fault/replacement path.

Final Stop left no held or possible-held controls, completed cleanup, and
reported no uncertainty. The profile was deleted and desktop settings restored
by the fixture cleanup; the disposable guest was then retired.

## Validation and limits

The receiver comparison passed one native test. The complete mapping-host suite
passed 188 tests; desktop-output passed 206. All mapping-host production-line
coverage gates passed, including desktop 74.56% and helper-scope 100%.

Raw local evidence is under `.tmp/j0/guest-current/results/`: `integrity.tap`,
`focus-evidence.json`, `medium-integrity-tokens.json`,
`high-integrity-tokens.json` and the guest transcripts. Artifact digests are also
recorded in `.tmp/j0/current-app/current-app.json`.

The high receiver used a different guest account. Same-account UAC elevation,
lock/sleep/session transitions, installed releases, physical-controller latency
and game consumption remain separate checks. This run does not exercise a raw
UIPI-blocked `SendInput` call because Cockpit refuses acquisition beforehand.
Native tray Stop acceptance is recorded separately.

## Staged worker startup

The same executable digest passed three sequential private worker launches
after staging with `scripts/desktop-package-worker.ps1`. Each launch emitted
one 51-byte protocol hello, produced empty stderr, and exited with code 0
on empty stdin. Startup through exit took 388, 14 and 13 ms. All three runs
acquired the session lock and sent zero protocol commands.

The guest receiver run independently recorded zero vJoy or HidHide system
drivers in its transcript. Together, the two runs cover development
staging and native receiver delivery from the same build. Signed installer
and upgrade qualification remain open.
