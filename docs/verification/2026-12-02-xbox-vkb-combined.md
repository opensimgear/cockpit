# Xbox and VKB inputs on one vJoy controller

The running Windows dev Cockpit applied one profile to vJoy slot 2. Xbox A
drove button 1, the VKB T-Rudder X axis drove virtual X, and the VKB Gladiator
Y axis drove virtual Y. Each physical axis had an explicit range conversion.
An independent Windows Raw Input receiver decoded the button mask and both
axes from the same slot-2 HID reports.

| Operator input | Windows vJoy readback |
| --- | --- |
| Hold A and press the rudder pedal | Button mask was 1 as X moved from 16387 to 32079. Y stayed at 26397 throughout the hold. |
| Center pedals and release A | Button mask returned to 0 and X returned to 16387. |
| Move the Gladiator with A released | Y reached 0. X stayed at 16387 and button 1 stayed released. |

This verifies independent routing and simultaneous button/axis delivery.
The Gladiator did not report a return to midpoint. At the final check its
physical Y value was 10 on a 0–4095 range. Cockpit reported −32608 on its
bipolar output and Windows read 79 on its 0–32767 axis. The first Windows Y
sample had been 14811. Centering therefore remains unverified for that stick.

Cockpit stopped the profile, removed the temporary revision and released
vJoy slot 2. This run exercised visible physical controllers.

## Manual neutral on the springless Gladiator

The operator confirmed the Gladiator has no return spring. They moved it
fore and aft and parked it by hand at their usual neutral. All 30 native
samples over five seconds held physical Y at 1941/4095. Cockpit mapped it
to −1705 on its bipolar output. Windows read 15531/32767, the same 47.4%
of travel. Pedal X held at 16387 throughout the 1,302 Windows reports.

## Combined AH-6J, VKB, vJoy and browser indicator

Two real AH-6J runs used just the VKB T-Rudder and Gladiator as physical
inputs. Each profile routed pedal X and stick Y through explicit range
maps to vJoy slot 2, and DCS-BIOS CommonData altitude through feet-to-metres
conversion and hysteresis to a paired compiled indicator. The operator
moved the pedals, centered them, then moved the stick and parked it by hand.

| Pedal policy | Independent Windows vJoy reports | Virtual pedal X range | Virtual stick Y range | DCS/browser observations |
| --- | ---: | ---: | ---: | --- |
| Visible | 1,116 | 15,923–32,087 | 0–24,725 | 234 at 524 ft with fresh indicator feedback |
| Hidden while active | 775 | 559–16,387 | 16,383–32,431 | 833 at 524 ft with fresh indicator feedback |

For the second run, a separate Windows process opened the exact T-Rudder
HID interface for reading before activation. A fresh open from that process
was denied with Win32 error 5 while the profile owned HidHide. During that
interval Cockpit reported pedal X as low as −31648 and Windows observed
vJoy X return to 16387. The runtime retained the same owner generation
throughout each run. After Stop the independent pedal read-open succeeded.
Inventory reported the pedal visible, its hide policy cleared, and slot 2
free. Both temporary profiles and browser pairings were removed.

Before the hidden run the operator authorized a backup of the HidHide
service registry key and removal of four missing development-executable
entries. An offline read verified the backup. Driver readback verified all
130 retained application entries in order, and the original device list,
active flag and inverse flag. The restarted Cockpit then registered and
verified its own executable through normal startup. Backups remain local.
