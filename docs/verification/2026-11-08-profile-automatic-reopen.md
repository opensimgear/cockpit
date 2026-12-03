# Automatic profile selection while Profiles is closed

## Current Windows development behavior, 3 December 2026

At `1fbc93c3`, the native fixture selected Default before either test game
started. With Profiles closed, each of two authored processes selected its
matching saved profile within 1.86–1.93 seconds. Each process exit cleared
the detected game and installed a new Default owner with no game context.
Reopening Profiles showed Default active, and a separate gateway client
stopped the run by exact request ID. The fixture observed zero legacy profile
status reads after its positive control and reported no cleanup errors.

The two frontend coverage gates passed with 100% line and function coverage.
Branch coverage was 97.73% for the selector and 87.88% for its controller.
The fixture uses authored processes. The physical Xbox and real Rally run is
recorded in [Xbox profile selection with Assetto Corsa Rally](2026-12-02-xbox-rally-automatic.md).

## Default and duplicate isolation, 3 December 2026

In a disposable Windows dev database, the native test removed the three
seeded development examples and activated Default as the only saved profile,
with no game context, virtual outputs or visibility rules. The test duplicated
Default and saved a constant node in the copy. The save left the original
document, runtime owner and applied snapshot unchanged. Explicitly activating
the copy applied its new revision and graph hash. Returning to Default restored
the original snapshot. Stop cleared ownership, and deleting the copy returned
the library to Default alone.

The same fixture also attempted to apply a saved copy with a required keyboard
route while local desktop output was disabled. The compiled report identified
`desktopBackendNotReady`, and activation refused the replacement with the
required keyboard named in its error. Default remained running with the same
owner and applied snapshot, and the desktop backend reported no runs. The
fixture then removed the keyboard route and continued the successful copy
activation described above.

Run `node --test tests/ui/profile-default-isolation-native.mjs` with
`OSG_PROFILE_DEFAULT_ISOLATION_NATIVE=1`, `OSG_NATIVE_CDP_URL` and
`OSG_SQLITE_DATABASE` set for the isolated development instance. The native
fixture and the frontend `profiles:coverage` gate passed.

## Original November fixture

The fixture runs native Cockpit and browser-dev with separate private
databases and the approved one-second game discovery fallback. It registers
two private Windows executables and saves one eligible profile for each game.
The profiles have no resources or outputs. Each process starts independently
of Cockpit while Overview is open.

For each game, the runtime and activation streams identify the matching
profile and its successful automatic activation. Overview shows the applied
profile and detected game. Profiles reopens on the active owner. When the
process exits, Overview withdraws the detected game and Automatic reports
that it is waiting for a match. The applied owner stays active on reopen.
Starting the second process switches to the second saved profile.

A separate gateway client then submits Stop while Profiles is closed. The
activation stream reports success for that exact request ID. Overview shows
no active profile and Profiles reopens with both rows available to activate.
A CDP positive control verifies that the trace detects legacy status reads.
The subsequent automatic selections, process exits, reopens and external
Stop require zero profile library, automatic or activation status requests
from the view.

Both running fixtures passed with no cleanup errors. The observed selection
times were 1.97–2.03 seconds from process launch to the current runtime
observation. These times include process discovery and profile activation.
All 1,714 portal tests passed, including the automatic selection coverage gates.

Run `node --test tests/ui/profile-automatic-reopen.mjs` against a private dev
Cockpit. Set `OSG_PROFILE_AUTOMATIC_REOPEN_NATIVE=1` with `OSG_NATIVE_CDP_URL`
for the desktop WebView, or `OSG_PROFILE_AUTOMATIC_REOPEN_BROWSER_URL` for
browser-dev. The fixture restores selection mode and removes its profiles and
games. It reports software selection behavior for authored processes.
