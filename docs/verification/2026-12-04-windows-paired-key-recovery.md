# Windows paired-key recovery, 4 December 2026

The scoped Windows whole-app interruption fixture passed **1/1 tests, no
skips**, in 7.077 seconds (9.633 seconds including the runner). This accepts
the tested paired-key crash/recovery boundary for
[#89](https://github.com/opensimgear/cockpit/issues/89) and
[#84](https://github.com/opensimgear/cockpit/issues/84). Broader recovery phases
and physical/game qualification remain open.

## Private run and observed recovery

All run artifacts are under
`.research/profile-held-crash-c5e5394f-20261204/`. The copied application is
`app/osg-cockpit.exe`, the private database is `state/cockpit.sqlite3`, and the
private WebView used CDP port 9337. The executable's SHA-256 starts `f8b837ac`
and identifies the confirmed production build equivalent to
`c7cf73b1efec8897d3567f0ed8c0c03b416e3cf6`; source checkpoint
`c5e5394fd7577a1c7363b31116c70f573c83d60e` adds test/documentation changes.
The exact paths and receiver identity are retained in `run-manifest.json`.

One authenticated WSS button held A and B in the dedicated native receiver.
Both native acknowledgements shared request sequence 6. Each attempted and
confirmed one press without uncertainty. The receiver observed scan codes
30 and 48. The durable desktop journal recorded both controls, their two
action owners, the generation-2 run, and the receiver's exact executable,
PID and creation time as its application scope.

The fixture opened exact identity handles and terminated the private output
worker 39036, application 18228, and their snapshotted descendants, for ten
identities in total. The receiver survived. The same journal payload and
revision **9** remained readable directly
from SQLite while the app was dead and after ordinary restart.

Restarted app 42048 reported `recovery-needed`, with no owner, applied
snapshot or input worker. Receiver history still contained only the original
two presses. Explicit Recover
then produced exactly one B release and one A release, leaving exactly four
injected key edges overall. The session became stopped. Journal revision
advanced to **15**, preserving its recorded owner and application scope while
clearing held/possible-held controls, action owners, runs and in-flight work.
Cleanup was complete and uncertainty was false. Other activation and
restoration interruption points remain open.

## Retry and independent cleanup

The first attempt failed at the read-only journal bridge before interruption
because the separate SQLite reader needed `OSG_TEST_PYTHON`. Both
`OSG_PYTHON` and `OSG_TEST_PYTHON` were then set
to the explicit Python 3.12.9 executable recorded in `environment.ps1`.
Before retry, the existing app stopped the profile and released the exact
keys. The journal was clean and receiver 34424 exited. The first attempt's
evidence is retained in `pre-crash-abort-01/`.

`independent-verification.json` confirms
the clean generation-2 journal and exactly one press/release per key. The
read-only verifier also checked that profile recovery manifests had no active
or pending run. Final status showed a stopped, ownerless session, desktop
output disabled and the companion listener disabled with no connections.
`process-cleanup.json` records receiver 6056 exiting with code 0 and no retained
receiver. Finally, `shutdown.json` records normal close of the restarted app,
exit code 0, zero owned app workers and retired private CDP. Cleanup was proven
with no cleanup errors.

## Artifact identity and limits

The following hashes were read directly from the accepted artifacts. The
UTF-16LE test log includes PowerShell wrapper output and the passing Node test
summary.

| Artifact, relative to the run directory | SHA-256 |
| --- | --- |
| `app/osg-cockpit.exe` | `f8b837acd7f5a50db19e8d8bdc8bcd53eb9250c1aa60bdf403d2eb733b0a3936` |
| `evidence.json` | `16ff1e9a559b69230ee058abab321627bd307faf479afbbf842e667f60d5a384` |
| `run-manifest.json` | `264d8c1e52be1110c4ca591f073da580e5ca14b496ffe13e117df011d37d9d91` |
| `process-cleanup.json` | `e386a3182cd9d666be7a7e85477ed29e775d6e083bfca67d7d04b67aaed648e7` |
| `fixture-test.log` | `4b4ec58c1f99820d5aec52de5f4c6ff0e17286bba5eef04f6c063f58e726146a` |

This is actual native injection and explicit recovery against a receive-only
fixture application, with zero virtual controllers. It does not qualify
physical input hardware, actual game consumption, mouse/pointer recovery,
HidHide, other native platforms, or every interruption phase. The evidence
explicitly records `productionQualified`, `hardwareTested` and `gameTested`
as false.
