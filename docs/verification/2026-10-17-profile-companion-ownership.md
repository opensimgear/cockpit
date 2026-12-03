# Companion assignment and feedback ownership

## Two browser companions in one Windows dev profile, 3 December 2026

Two distinct paired Edge contexts each used an instance of the same compiled
panel publication. One applied profile routed each panel button back to its
own indicator. Both browsers received fresh true feedback after their own
presses. Navigating the first peer away disconnected and disarmed its instance.
The second peer stayed armed with the same session and held input, and received
a new fresh true feedback frame while the first was away.

The first peer returned with a new session and a neutral baseline. A fresh
press reached its indicator, and the second browser received another fresh
true frame on its original session. The applied profile owner stayed the same.
Cleanup stopped the profile, removed both assignments and pairings, and
disabled the loopback listener. This checks browser navigation and reconnect
using real HTTPS/WSS in the development app.

The fixture passed with `OSG_COMPANION_PEER_ISOLATION_NATIVE=1`,
`OSG_SQLITE_DATABASE` and `OSG_NATIVE_CDP_URL` set for a disposable dev
Cockpit, using `node --test tests/ui/profile-companion-peer-isolation-native.mjs`.
The profile companion authoring and browser feedback coverage gates passed.

### Active profile publication change

With both panel instances armed, a direct companion assignment to
replace the first publication returned the active-owner refusal. Both panel
assignments and the exact profile owner remained in place, and the second
peer still held its input on its original session.

Saving the replacement through the active profile returned `applied` with a
new owner revision. The first browser loaded the replacement hash, armed from
neutral, and received fresh feedback from its replacement session after a new
press. The second panel retained its original publication. Stop restored the
first panel's prior publication and a neutral baseline without profile
ownership. The same Windows fixture and both coverage gates passed.

## Original native ownership verification

Profile assignments now carry a protected native run UUID, monotonically increasing takeover revision, and original-baseline digest/publication pin. A strict compact journal receipt captures immutable assignment references and inherits the original baseline only from the exact outgoing owner. Full source definitions are reconstructed and verified from retained publications under the Hub lock. Acquisition disarms the selected instance even when the panel hash is unchanged. Restoring a stale receipt preserves a newer owner; restart recovery can restore the exact owned baseline but cannot acquire or replay a profile panel.

Legacy assignment compare-and-swap and every legacy feedback configure/token/publish/clear path reject profile-owned instances. The profile feedback API checks the owned receipt plus actual source session, generation and feedback generation under the same Hub lock. Feedback delivery requires a real fresh companion baseline. Explicit operator reassignment revokes the profile stamp and cannot be undone by its stale receipt. Other companion instances retain their input authority.

Verification:

- Nine focused profile tests pass, including same-panel takeover, inherited baseline, peer isolation, old cleanup, missing fresh baseline, durable restart, failed storage replacement, operator revocation and tampered recovery. The maximum 128-control publication uses compact receipts below the journal's 8KiB limit and retains its original baseline through pruning and restart.
- All 82 companion service tests and nine native companion-host tests pass.
- `scripts/companion-coverage.py --output-dir .research/profile-companion-ownership-coverage` passes all 14 modules at the unchanged 71% minimum: owned receipts 309/316 (97.78%), feedback boundary 170/172 (98.84%), native metadata 356/477 (74.63%). The counter parser includes LLVM's abbreviated hot counts, preserving the full production-line denominator.

Live profile Host subscription and feedback adaptation remain a subsequent unit. These tests do not qualify physical transport, renderer behavior, or a game integration.

Recovery follow-up: protected owner matching is separate from retained publication validation. A missing panel cache leaves the exact owned recovery intent intact and returns an error; it is not reported as lost ownership. Neutralization may clear only the still-owned feedback book without a panel cache, while configuration/publication still require complete verified metadata and an actual source baseline. The restart regression covers missing both panels, restoring only the baseline, and successful restoration only after both immutable descriptors are available. All 83 portable service tests pass; `.research/profile-companion-recovery-coverage` passes all 13 service modules (owned recovery 328/336, 97.62%).
