# Complete routing graph in the native editor

The running Windows dev Cockpit imported the portable complete-rig fixture as
a new profile. After Auto-layout, the canvas exposed nine source/destination
pairs. They covered two third-party controllers and a companion feeding one
virtual controller, three OSG sources feeding another, a module command going
to DCS, and separate DCS feedback paths to the companion and a module.

At the fixture’s original spacing the router drew one of the nine pairs.
The canvas now lists the other pairs as accessible buttons. Selecting the
DCS-to-companion button opened the existing signal lane, including the
altitude formatter, without changing the saved layout or making the draft
dirty. Auto-layout then drew all nine pairs.

On the DCS-to-companion route, changing the altitude formatter from one decimal
place to two originally copied three upstream nodes, including the stateful
warning hysteresis. The graph grew from 18 bindings to 21. The formatter itself
was private to the text route.

With the editor fix, native Save and reopen retained all 18 exact binding IDs
and endpoints, seven processing nodes, two virtual outputs, and the saved
layout. The reopened formatter showed two decimals. The test read the saved
document through the native gateway and removed its temporary profile.

Run `node tests/ui/complete-profile-reopen-native.mjs` with
`OSG_NATIVE_CDP_URL` pointing to the running dev Cockpit. This exercises
portable import and editing. Actual simulator delivery and physical CAN/USB
output require separate evidence.

On the rebuilt dev Cockpit, the signal-overview tests edited the exact source
and destination of a mapping, saved it and reopened it. Back with a later
unsaved edit offered Keep editing and Discard. Keep editing retained that edit,
and Discard returned to the library. Reopen recovered the saved endpoints.
The tests also edited a deadzone, moved and copied processing steps, and
exercised Undo and Redo with both arrow styles.

The separate native profile-workflow test saved an active revision from 2
to 3. Its owner generation advanced from 5 to 6. Visiting Debug and the
Profiles library preserved that owner, as did saving a different inactive
profile. Canceling a switch preserved it again. Confirming the switch created
generation 7. Deactivation released the test's desktop output.
