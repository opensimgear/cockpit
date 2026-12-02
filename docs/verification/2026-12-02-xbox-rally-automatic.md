# Xbox profile selection with Assetto Corsa Rally

The Windows dev Cockpit used a private database and the installed Steam game
(app 3917090, build 26756580). The profiled executable was
`acr/Binaries/Win64/acr.exe`. The external launch used Steam directly.
The Xbox Bluetooth Gamepad's A button (`hid:0009:0001:0:0:5`) fed vJoy slot 2
through two routes. Button 1 followed A and button 2 produced a 250 ms pulse.
Slot 2 had eight buttons, two axes and one continuous hat.

## Reproduction

Steam started Rally while Automatic was enabled. Cockpit verified the game's
process session and activated the saved Xbox profile, revision 1. The operator
held and released A twice. The independent Windows Raw Input receiver decoded
six ordered changes on slot 2 with no overflow. In each hold both buttons
pressed together, the pulse ended while A was held, and the direct button
released. The pulse widths were 250.40 and 250.72 ms. The receiver measured
Windows delivery.

On game exit the old build reported no detected game while retaining the
game profile. The corrected selector returns to Default when the last matching
game exits. Explicit rules match the saved game and executable and take
precedence over an implicit association. Game details can save, disable and
remove a rule independently of the remembered launch choice.

## Live checks on the rebuilt Cockpit

- With Rally closed, selecting Automatic activated Default. Slot 2 was free.
- In game details, the saved Xbox profile appeared with priority 12. Saving the
  rule disabled at priority 17 persisted both fields. An external Steam launch
  established a verified Rally process session. The same Default owner remained
  active and slot 2 remained free.
- Deactivate cleared ownership while Rally was still running. In Manual mode,
  activating Default and enabling the Rally rule in game details preserved the
  manual owner.
- After the Xbox supplied a fresh report, explicitly returning to Automatic
  selected the saved Xbox profile, generation 3, and acquired slot 2. Closing
  Rally normally changed the owner to Default, generation 4, with no game
  context. The slot returned to free and the Default owner remained stable.
- Cockpit then launched the same installed game through its discovered Steam
  installation. The launch receipt selected Rally, a new process session was
  verified, and the Xbox profile acquired slot 2. Deactivate stayed stopped
  with Rally running and the rule enabled. Explicit Automatic re-entry selected
  the Xbox profile again. The second exit switched to Default, generation 7,
  and freed the slot.
- Removing the rule in game details cleared its native settings. Cleanup
  deleted the private profile and game entry and confirmed no active owner.

The native WebView reopen regression also followed two fixture game processes
with Profiles closed, observed Default after each exit, and passed its external
Stop and cleanup assertions. The native selector tests cover priority ties,
changed executable identity, recovery and idempotent reconciliation.

With Rally closed, the full Windows native library run passed 2,940 tests
with 19 ignored. During the earlier run with Rally open, one Assetto
shared-memory fixture failed its missing-page assertion. The full portal suite
passed 1,891 tests, Svelte reported zero errors and warnings, and the production
build succeeded. The portable profiles suite passed 157 tests and its coverage
gate. The focused native coverage run measured 97.30% production lines in
game orchestration and 91.85% in its runtime.

| Artifact | SHA-256 |
| --- | --- |
| Slot 2 Raw Input trace from the two operator holds | `863844ccd1a8f91e9c0f6dff9bcf7a3cd9db764427487c05b0eeef66842ee2da` |
| Dev Cockpit used for the corrected launch and exit checks | `cee2540264d98c983f141d75b02ae15da8936eaae2ecb44867344f455d5bac89` |
