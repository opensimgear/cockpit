# Assetto Corsa Rally desktop output on Windows, 3 December 2026

The running dev Cockpit launched the installed Steam game with an explicitly
selected desktop-only profile. An authenticated companion button controlled
Right Arrow. The profile used zero virtual controllers.

Two defects prevented this run. Launch compared an acquired companion route
with a preparation that intentionally clears its writable and baseline-ready
flags. It now compares the acquired token with the original captured route.
Separately, a Windows foreground notification left Cockpit reporting an
ineligible target while two independent processes observed the verified Rally
window in the foreground. The observer now processes every queued loss before
rechecking the current foreground window at the end of the event batch.

A subsequent Windows trace showed that even this immediate query could be
early. After a foreground event for Rally, the query still returned the
previous browser window 25 ms later. By the 100 ms sample it returned Rally,
without an intervening foreground event. Both processes were running at
medium integrity on the interactive desktop. Cockpit now schedules bounded
follow-up queries only when the event and the immediate observation differ.
It stops on convergence or after five seconds. A new foreground, desktop or
session event cancels the previous check.

## Live results

- The launch receipt selected the requested profile. The desktop journal
  identified the game by its executable, PID and creation time.
- A fresh neutral sample followed by a press produced one acknowledged Right
  Arrow down. Windows reported the key down with Rally in front.
- Moving focus to the receive-only window paused output, emptied the held
  ledger and returned the Windows key state to up. The receiver did not
  observe a marked key-up in this run.
- Returning to Rally with the button still held produced no additional press.
  A fresh neutral sample followed by another press produced one new hold.
- Compiling an unsaved edit mapped to Left Arrow preserved the applied owner
  and snapshot. The running profile still submitted Right Arrow.
- Stop cleared the session, held controls and worker. The fixture removed its
  profile, restored the previous manual selection and desktop preferences, and
  closed the exact game process it had launched. Both cleanup checks passed.

The opt-in test is `tests/ui/desktop-game-native.mjs`, run on Windows with
`OSG_DESKTOP_GAME_NATIVE=1` and `OSG_DESKTOP_NATIVE_INJECT=1`. Its local
evidence and wrapper cleanup records are in `.research/desktop-game-native/`.
This run observed game foreground identity, native submissions and Windows key
state. On-screen game response, failed launch and Cockpit restart recovery
were outside the initial focus run. Separate native launch and recovery tests
passed, including failed preparation, PID reuse and suppression of replay.

## External process replacement

The replacement variant adds `OSG_DESKTOP_GAME_REPLACEMENT=1`. With Right
Arrow held, it closes the exact game Cockpit launched and reopens Rally from
Steam without requesting a new Cockpit session. Before the fix, the same
session and generation bound the new PID and creation time, then submitted
Right Arrow after a fresh neutral-to-pressed input.

On the rebuilt dev Cockpit, the original process (PID 16732) exited and Steam
started PID 14580 with a different creation time. With the replacement window
in the foreground, the same input sequence left the scope empty and Right
Arrow up. The backend reported no held or possibly held controls, no runs,
and completed cleanup before and after the press. Both fixture cleanup
checks passed, with no remaining game process or input worker. Evidence is
in `.research/desktop-game-replacement/`.

## Cockpit crash while Rally holds Right Arrow

The dev build at `741f7f91` ran with a private copy of the development
database. With Rally in the foreground and one acknowledged Right Arrow
hold, the test interrupted the exact Cockpit application and worker process
tree. Rally (PID 27232) survived with the same executable and creation time.

Cockpit restarted on the same database. It reported recovery needed with
no owner, applied snapshot or input worker. Windows still reported the
original Right Arrow hold. The exact desktop journal remained at revision
15 with the same contents as before the interruption. Explicit recovery
released Right Arrow, advanced the journal to revision 21, cleared the held
and possibly held controls and returned the session to Stopped. No worker
or new hold appeared. Rally remained alive until the fixture closed it.
Both cleanup checks passed. Local evidence is in
`.tmp/rally-recovery/evidence.json` and `wrapper-cleanup.json`.

## Steam startup timeout

A later real launch requested the installed Rally game with a compiled,
selected-game keyboard mapping and an authenticated companion source. Steam
did not produce the matching process before Cockpit's startup deadline.
The launch returned an error. Before the fixture issued Stop, the profile
session was already stopped with no owner. The desktop runtime had no scope,
held controls or delivery outcomes. Cleanup found neither a game process
nor a native input worker. Steam's process log still listed the preceding
game's crash reporter under Rally's app ID. The reporter was subsequently
closed without submitting a crash report.
The local command log, failure evidence and wrapper cleanup are preserved
in `.tmp/rally-startup-timeout/`.

## Visible game menu after focus loss

On the rebuilt dev Cockpit, the game-window check waited through the startup
screens and recorded HOME selected. The authenticated button mapped to E
advanced Rally to RACING. Focus then moved to the receiver and returned to
the same Rally window with the button still held. The game still showed
RACING, and a repeated held sample produced no new native press. A fresh
neutral sample followed by a press advanced the visible menu to MULTIPLAYER.
Stop cleared the worker, the fixture closed its game and both cleanup checks
passed. The four menu captures are stored under `.tmp/rally-menu-check/`
as `visible-before-first.png`, `visible-after-first.png`,
`visible-held-return.png` and `visible-after-fresh-press.png`.

One earlier startup attempt reported an expired helper registration and
stopped delivery with no held keys or attempted input. Its evidence lacks
the per-renewal timestamps needed to establish why the lease expired.

## Local desktop-output verification

On main at `d41fc5d7`, the Windows sandbox ran 217 desktop-output
library tests. Ubuntu WSL ran 160 from a copy on its Linux filesystem so
the SQLite permission tests could enforce Unix file modes. The command on
both platforms was:

```text
cargo test --locked --manifest-path crates/desktop-output/Cargo.toml --lib
```

The Windows run set `OSG_TEST_PYTHON` to an installed Python executable.
The Windows production-line coverage gate passed with
`python scripts/desktop-output-coverage.py --output-dir .tmp/foreground-completion-coverage`.
The native foreground observer reached 83.59%, reconciliation 100%, delayed
completion 100%, and event draining 98.57%. These tests supplement the
interactive Windows evidence above. WSL covers portable behavior.
