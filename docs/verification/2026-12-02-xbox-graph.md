# Xbox profile graph verification

The running Windows dev Cockpit applied revision 1 of **Xbox graph verification**
to a Bluetooth Xbox gamepad and vJoy slot 2. Xbox A drove button 1 directly.
A second route sent A through a 250 ms pulse to button 2.

After reopening the saved graph, the pulse inspector showed 250000 µs.
With an unsaved 1000000 µs edit visible, the operator held and released A twice.
A separate Windows Raw Input receiver recorded both direct holds and measured
button 2 pulses of 250.095 ms and 250.611 ms. Both holds produced the same
button-mask sequence, 0 → 3 → 1 → 0. Native inspection agreed with the receiver.

Discarding the edit preserved the saved document, applied snapshot and run
owner. In Debug → Profile inspection, selecting the pulse output connection
showed both exact wires, their released values and the applied 250 ms setting.

The operator then powered off the controller. Windows continued to enumerate
the Xbox HID interface, and Cockpit still reported generation 1 online with a
baseline. Debug continued to show the released values. Explicitly stopping the
profile cleared its owner and the Debug path samples. Both native inspection
commands rejected the expired owner. The vJoy inventory showed slot 2 free.

Cockpit subsequently reported the Xbox offline at sequence 67, generation 1,
with no input baseline. The editor disabled input learning. Because source
loss arrived after explicit deactivation, this sequence does not establish
how an active graph displays the loss or releases its output.

On reconnect the same Xbox source returned online at generation 2 with a
fresh baseline. The profile remained stopped and vJoy slot 2 remained free.
The first B capture expired without a candidate. In a fresh capture the
operator pressed B once, and the editor offered one exact HID port,
`hid:0009:0002:0:0:6`. Choosing it edited the existing Xbox block in the
draft. Undo and Redo traversed the learned-port edit, and Discard preserved
the saved revision and A-only assignment. The runtime still had no owner.

After explicitly activating revision 1 again, the operator powered off the
controller a second time with Debug open on the pulse route. Cockpit observed
generation 2 offline with its baseline cleared. The active run faulted with
“Selected controller needs a complete current baseline.” Its owner and applied
snapshot cleared, vJoy slot 2 became free, and Debug withdrew the path samples.
The controller was released before power-off, so this check establishes loss
handling from neutral. The complete simulator and multi-device routing scenarios
in issue #87 remain outside this Xbox run.
