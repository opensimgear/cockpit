# Xbox A to AH-6J panel brightness

The running Windows dev Cockpit detected the AH-6J in DCS and a Bluetooth Xbox
gamepad with a current input baseline. Before activation, DCS-BIOS reported
panel brightness at 0. An aircraft-scoped profile mapped Xbox A through a
two-value selector and a setter to `command:MPS_PANELSDIM:set_state`.
The held value was 65535 and the release value was the original 0.

The capture sampled Xbox A, the selector output, and the separate DCS-BIOS
telemetry channel `MPS_PANELSDIM:0`. These UTC times are polling observations.

| Time | Xbox A | Requested brightness | DCS readback |
| --- | --- | ---: | ---: |
| 15:10:06.691 | Released | 0 | 0 |
| 15:15:28.557 | Held | 65535 | 0 |
| 15:15:28.667 | Held | 65535 | 65535 |
| 15:15:29.217 | Released | 0 | 65535 |
| 15:15:29.324 | Released | 0 | 0 |

The operator saw the panel brightness change. After the readback returned to
0, Cockpit stopped the test profile and removed its temporary revision.
