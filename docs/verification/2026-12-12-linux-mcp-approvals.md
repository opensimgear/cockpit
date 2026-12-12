# Native Assistant and MCP approvals on Linux

On 12 December 2026 a Debian arm64 VM ran the development Cockpit with WebKitGTK,
Xvfb, a private D-Bus session and a disposable GNOME keyring. The SDK connected to
the app's loopback MCP listener. A synthetic executable exercised the ACP transport
for Claude, Codex, Gemini, OpenCode and Pi. Each scenario used its own home, SQLite database,
test credentials and Cockpit process. Six approval scenarios ran together.
The five-adapter scenario and two follow-up SDK workflows ran in separate
sessions. All nine passed.

## Reproduce

Use an isolated Linux VM with the repository's Rust and Node toolchains, the
Linux dependencies from [native CI](../../.github/workflows/ci-native.yml),
Python 3, `xvfb` and `xauth`. From the Cockpit checkout, run

```sh
pnpm install --frozen-lockfile
python3 scripts/mcp-parity/linux-approvals.py
```

The runner builds Cockpit and the ACP fixture, starts its own Vite server on
loopback port 1420 and runs the nine tests. It uses a private loopback inspector
port per session. A single scenario can be selected by name, for example
`python3 scripts/mcp-parity/linux-approvals.py urgent-ledger`.

| Scenario | Verified behavior |
| --- | --- |
| `stop-approval` | Native Stop invalidated a pending desktop settings proposal. A later approval produced a stale receipt and left the revision unchanged. |
| `desktop-settings-approval` | Linux rejected enabling Windows-only output. Changes to disabled settings exercised stale revisions, changed arguments, cross-credential isolation, cancellation, approval, readback, audit, listener disablement and revocation. |
| `urgent-ledger` | After 128 ordinary receipts, an upload abort succeeded, a backup cancellation reached native job validation and Stop succeeded. Exact retries returned the same results. |
| `adapter-decisions` | For every controlled adapter, Ask declined a deletion and Auto approved a different one through desktop review. Each outcome matched the saved profile, audit and replay. Changing providers retired another pending proposal. |
| `yolo-external-approval` | A synthetic ACP writer request under Yolo opened a desktop review. Decline and replay left credentials unchanged. External MCP still needed review and could read profiles after the Assistant was disabled. |
| `restore-fence` | A queued restore retired a pending credential request and preserved a rejected receipt. A late response could not approve the new restart proposal. The fixture cancelled the restart. |
| `expiry-approval` | The native two-minute deadline elapsed without clock substitution. The review closed and duplicate submissions and late approval preserved the original settings. |
| `prepared-profile-discard` | The SDK edited a mounted profile, verified output and vehicle routes, and distinguished the saved revision from the applied owner during successful and failed replacements. |
| `controller-reassign` | Native approval removed two offline companions from a loopback host. History cleanup preserved an independent USB route. A separate batch stopped between commits. Completed and cancelled receipts survived a process restart. |

Four controlled adapters switched between chat and validation models. Auto
classification ran without an MCP bridge. Pi advertised models but disallowed
switching. The desktop rejected its model change, preserved the revision and
still asked for approval when no classifier was available.

## Mounted Save and offline inventory follow-up

```sh
python3 scripts/mcp-parity/linux-approvals.py prepared-profile-discard controller-reassign
```

The [mounted Save fixture](../../tests/ui/mcp-mounted-active-save.mjs) applied an
output-free copy of Default, saved a prepared rename and verified the applied
owner stayed unchanged. A mounted edit added a mandatory, unassigned device.
Save committed the document and reported failed application. The editor adopted
the new revision, retry returned the same receipt and the previous owner stayed
active. Removing the missing dependency allowed the next Save to replace the run.
The fixture then stopped that profile.

The [cleanup fixture](../../tests/ui/mcp-controller-reassign-native.mjs) used read
and write credentials. It checked credential-bound previews, rejected a blocked
target, cancelled a pending approval and verified ordered results despite a
reversed selection. Two disposable native clients paired over loopback WSS,
exited and were revoked through one approved batch. A [second batch](../../tests/ui/native/cleanup-cancellation.mjs)
observed committed receipts before requesting cancellation of a 48-row cleanup.
The exact number committed varies with scheduling. Both the receipts and native
inventory agreed on the removed prefix and retained suffix, including after
Cockpit restarted and the SDK retried the same operations.

The 25 native checks selected by `device_cleanup`, `gateway_history`,
`profile_editor_save` and `cleanup_checkpoint` passed. The native gateway
fixture simulated a gateway returning between preview and approval and verified
that the removal was refused. Physical gateway reconnection was outside this VM run.

## Focused regression checks

```sh
dbus-run-session -- bash -ec '
  printf %s ephemeral-ci-keyring | gnome-keyring-daemon --unlock --components=secrets
  cargo test --locked --manifest-path src-tauri/Cargo.toml --lib -- \
    mcp:: mcp_tools:: idle_update_cancellation_never_initializes_companion_services \
    active_backup_cancel_through_tools_fences_commit_and_retains_exact_replays --test-threads=2
'
pnpm mcp:test
node scripts/mcp-parity/check.mjs
node --experimental-test-coverage --test-coverage-include='scripts/mcp-parity/*.mjs' \
  --test-coverage-lines=71 --test-coverage-branches=71 --test-coverage-functions=71 \
  --test scripts/mcp-parity/check.test.mjs
```

The focused native run passed 275 tests. The 38 JavaScript MCP tests and
11 parity checks passed. The parity guard checked 78 workflows, 1,318 action
anchors and 44 behavioral contracts. Its scripts measured 98.91% line,
82.44% branch and 90.48% function coverage. This guard checks registrations
and references. Five inventory rows remain partial.

## Qualification limits

This run covers the Linux development app. It does not establish signed-in
Claude or Codex operation, process isolation for third-party adapters,
packaged startup, Windows output or elevation, or physical USB behavior.
The VM had no udev port notifications. The idle cancellation check did not
flash firmware or open the host's credential store. The restore scenario
stopped at the restart boundary.
