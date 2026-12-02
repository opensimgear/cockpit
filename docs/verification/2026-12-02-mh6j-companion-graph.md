# MH-6J altitude feedback in the running dev Cockpit

The operator entered the MH-6J in DCS World Steam Edition. Cockpit identified
the current aircraft as MH-6J. The profile read the DCS-BIOS CommonData
reported altitude from `channel:common:CommonData:ALT_MSL_FT:0`. Debug
showed 524 on the raw input, 524 ft after quantity declaration, and 159.7152 m
after conversion. Native inspection showed the formatter output `ALT 159.7 m`.
The source reports altitude without a measurement-validity flag.

A separate applied revision drove the indicator in a paired local Edge browser
companion. The route used hysteresis with a 100 m activation threshold and a
90 m release threshold. The production HTTPS/WSS player reported an active
panel and received `flight-channel-0 / flight-output-0` as fresh, true, at a
source age of 73 ms. This was an observation of browser feedback. The earlier
standalone formatter check measured the native graph output.

When the operator returned to the DCS main menu, the same applied owner entered
a degraded state, the native source became stale, and the browser received a
stale indicator sample with the value withdrawn. An earlier capture also saw a
stale indicator with its last value retained while the run still reported
running. These observations establish fresh delivery and withdrawal on mission
exit, but not continuous freshness while the value is steady.

The compiled flight panel's caption accepts only `local` and `blank`. Before
the contract fix, the native catalogue advertised arbitrary UTF-8 text. The
formatter could therefore connect to it, but the browser rejected the fresh
altitude string and released its controls. The indicator run used the panel's
declared boolean input. Displaying arbitrary formatted altitude on a compiled
text widget remains a separate capability.

On the rebuilt dev Cockpit, the same paired publication advertised an enum
with exactly `local` and `blank`. The editor rejected the formatter-to-caption
connection, and native compilation identified the exact destination and edge
with a `bindingContract` error. A separate live compiled-panel check still
delivered the allowed `local` caption and boolean feedback. Cleanup stopped
the test profile, removed it, revoked the test peers, and disabled the
loopback listener. The DCS integration stayed configured.

### Steady altitude and lease expiry

The companion previously measured indicator age from the last change in
altitude. At a constant altitude this could make the indicator stale even
while DCS continued to confirm the value. The companion now measures age
from the latest lease observation for latched DCS values. Sampled inputs
still age from their actual capture, including samples protected by a lease.

A native regression feeds a single altitude measurement through hysteresis
and renews its lease three times over more than two seconds. It checks that
the indicator stays fresh, the original measurement and graph revision stay
intact, and the indicator loses its value once the lease expires. All 224
mapping tests passed. The mapping coverage gate measured 235 of 237 production
lines in the proof module and all 22 in the presentation module.

On the rebuilt dev Cockpit, the compiled browser feedback test passed with
five eligible feedback frames. The altitude regression used controlled native
frames. The full native library suite passed with 2,941 tests passing and
19 ignored. The earlier real mission observations are recorded separately above.

### Formatted altitude in the paired browser

In the parked AH-6J, a compiled panel accepted the formatter's bounded
ASCII text and a separate boolean indicator. Over five seconds the native
test compared 22 fresh observations against both browser canvases. The text
read `ALT 159.7 m`. Each canvas matched the expected RGBA pixels for its
current value. The native graph and the browser agreed at every observation.

The opt-in test is `tests/ui/profile-companion-dcs-text-native.mjs`.
This run used live DCS-BIOS telemetry and a paired Edge browser.

On the final dev build, a second run set the hysteresis threshold to light
the indicator at the parked altitude. The paired browser showed the lit
indicator and `ALT 159.7 m` for 22 fresh observations over five seconds.
The operator then exited to the DCS main menu. The native formatter lost its
value, both browser channels became nonfresh, and both canvas hashes matched
their neutral pixels (blank text and an unlit indicator). The test passed in
38.5 seconds and removed the temporary profile and pairing. A separate
readback confirmed a stopped session, no owner, a disabled listener and free
vJoy slot 2.
