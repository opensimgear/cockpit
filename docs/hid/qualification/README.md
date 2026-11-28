# HID reception and debugging qualification

Results apply to the named input, backend and build. The [original capability matrix](../coverage.md)
defines the constructs and budgets. The [authored corpus results](corpus.md) map each construct
to its executable evidence. The [platform and lifecycle matrix](platforms.md) records native,
package and hardware results separately.

| Question | Evidence and limit |
| --- | --- |
| Can the portable interpreter recover exact fields? | The [corpus](corpus.md) exercises 10 descriptors, 14 layouts and 24 golden reports. Mutations check bounded behavior. Unknown usages and reserved fields retain numeric or opaque evidence. These tests do not establish hardware availability. |
| Does the fast reader receive every generated report? | The [native workload](native-load.md) checks interface identity, payload and contiguous sequence for each of four independently paced sources. |
| What happens when a reader stalls? | The same workload deliberately exceeds history and recording capacity. The reader must identify its missing prefix and recover the exact retained tail. |
| Does the inspector remain responsive on real hardware? | The [Windows cockpit run](windows-performance.md) measures actual inspector interactions and authenticated MCP reads while the T-Rudder is reporting. Native-reader and UI latencies use different clocks and endpoints. |
| Can capture or replay operate mapped outputs? | The capture worker updates generation-local history, current inspection values and a bounded recorder. Imported records are consumed by the debugger. The H9 traffic generator exists only in the Rust test binary. See the [H6 debugger](https://github.com/opensimgear/cockpit/issues/184) and [H8 vJoy debugger](https://github.com/opensimgear/cockpit/issues/186) for their separate boundaries. |
| Does live capture persist every sample? | A read-only observer saw 151 physical reports with no SQLite commit in the dev app. A second 151-report interval in the portable app changed activity and index tables. See the [SQLite measurements](windows-performance.md). |
| What happened to incoming force feedback? | Eighteen archived packet vectors passed the pinned vJoy decoder. The installed slot lacked force-feedback capability; real callback capture remains unqualified under [H8](https://github.com/opensimgear/cockpit/issues/186). |
| Which platform and lifecycle outcomes remain open? | See the [platform matrix](platforms.md) for package provenance, permission, replacement, sleep/resume, device-family and physical-host gaps. Track outstanding integrated qualification under [H9](https://github.com/opensimgear/cockpit/issues/187) and [the HID parent](https://github.com/opensimgear/cockpit/issues/177). |

A physical device may drop a report upstream of the native callback. Unless the device
provides a usable counter, host sequences cannot measure that loss. Synthetic sources
carry an independent counter in their payload so this comparison is possible.
