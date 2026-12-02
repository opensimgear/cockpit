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
