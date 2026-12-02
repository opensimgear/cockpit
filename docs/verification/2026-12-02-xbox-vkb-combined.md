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
