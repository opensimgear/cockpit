# Authenticated encoder burst in the Windows dev Cockpit

The qualification build from `a5542e9e` ran an authenticated loopback WSS
peer offering 24 authored encoder detents. Two native debug sources offered
999.80 Hz and 125.01 Hz. The encoder offered 124.83 detents/s, and the three
offer intervals overlapped for 187.85 ms. Windows Raw Input recorded all 48
encoder transitions and 193 fast debug transitions, then the final debug
release on Stop. The capture reported no overflow. The native pending peak
was three frames.

| Source | Offer to Windows Raw Input p50 | p95 | p99 |
| --- | ---: | ---: | ---: |
| Authored WSS encoder | 1.19 ms | 1.51 ms | 1.81 ms |
| Fast native debug source | 0.70 ms | 1.14 ms | 3.22 ms |

The fixture correlated offers and receipts on the Windows monotonic clock.
Stop released the held debug button in 69.66 ms and freed vJoy slot 1. The
held MCP observation resumed after 1,052 ms unread, received its retirement,
and cleaned up. This qualifies the authored load through the real loopback
transport and vJoy, with separate physical and simulator checks in [#199](https://github.com/opensimgear/cockpit/issues/199).

The dev executable SHA-256 was
`3c7e6ed63ee405a12fd0e076682cffdfddcf1a3a2e9547e7dfffda699c5eae6b`.
Build the `osg-cockpit` binary with `reactive-qualification`. Start a disposable
Windows dev instance with `OSG_REACTIVE_QUALIFICATION=1`, an isolated
`OSG_SQLITE_DATABASE`, and an enabled loopback companion listener. Set
`OSG_ENCODER_VJOY_NATIVE=1`, `OSG_COMPANION_RECOVERY_VJOY_PROBE` to the built
Raw Input probe, and `OSG_ENCODER_VJOY_ARTIFACTS` to a new ignored output
directory. Run `node --test tests/ui/companion-encoder-vjoy-native.mjs`.
The native fixture, frontend stream coverage, 16 Python companion mapping
tests, and 61 Ubuntu WSL portable stream tests passed.

## Browser transport interruption

The same dev executable ran the compiled-browser test with a controlled TLS
tunnel, a held feedback acknowledgment and an independent debug input on
the same vJoy slot. Windows Raw Input recorded the panel button releasing
1.62 ms after the cut while the independent button stayed held. The capture
reported no overflow and preserved the exact five expected paired states.

The browser reconnected on a fresh session with neutral input, retained its
publication and applied owner, and ignored the retired acknowledgment. A new
press delivered fresh feedback. A subsequent one-frame acknowledgment stall
left the new input lease alive while the independent button changed state.
Stop freed the slot in 293 ms. Replacing and restoring the publication each
required its own neutral baseline. The browser feedback and frontend stream
coverage gates passed.

Use the [TLS-cut fixture setup](2026-11-07-dcs-panel-vjoy.md), with
`OSG_SQLITE_DATABASE` set to the disposable Cockpit database. The test waits
for native vJoy inventory to expose a compatible free slot before applying
the profile. These results cover a software transport interruption and
leave physical unplug and simulator effects in the [qualification matrix](https://github.com/opensimgear/cockpit/issues/199).
