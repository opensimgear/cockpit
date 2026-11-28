# Authored corpus qualification

This is reproducible, hardware-independent evidence for the portable HID parser
and report interpreter. It follows the [H0 coverage matrix](../coverage.md).
It is not a physical capture, an operating-system receiver qualification, or a
claim that these usages can be mapped in the cockpit.

The corpus contains **10 authored descriptors, 14 report layouts, 24 golden
reports, and one explicitly truncated descriptor**. All declared input, output,
and feature layouts have samples. The test runner never opens a HID device or
requests/sends reports. Output and feature vectors are inert bytes.

## Representative coverage

| H0 construct | Executable evidence |
| --- | --- |
| Keyboard modifiers, array selectors, LED output | `boot-keyboard.json` |
| Signed relative deltas, repeated events, constant padding | `relative-mouse.json` (including identical successive events and nonzero padding) |
| Numbered framing, unaligned signed axes, null hat | `packed-joystick.json` |
| Four-way/continuous hats, unit/exponent, physical bounds, unknown axis neutral | `hat-domains.json` |
| Exact wide integers beyond 32/53 bits, invalid logical range samples | `vendor-wide.json` |
| Same ID with independent input/output/feature extents | `vendor-multikind.json` |
| Push/Pop, delimiters, string/designator indices, collection nesting, opaque items | `metadata-preservation.json` and parser/decoder tests |
| Driving controls and Wrap flag | `wheel-pedals.json`: Simulation-page steering and accelerator/brake; raw 1024 stays invalid against 0..1023 instead of wrapping |
| Consumer usage page | `consumer-controls.json`: two volume bits retain numeric page/usage identity and nonzero padding |
| Sensor usage page | `sensor-scalar.json`: signed 16-bit extrema, numeric usage 0x20:0x0434; no physical unit or application policy inferred |
| Truncated descriptor offset | `malformed/truncated-usage.json` |
| Nonlinear, preferred/null, volatility, buffered bytes and reserved flags | `crates/hid-report/tests/inspection.rs`, `src/decode/tests.rs` and parser tests; these are executable synthetic cases rather than additional JSON captures |

JSON lives under [`tests/hid-contract`](../../../tests/hid-contract/README.md).
The JavaScript checker independently extracts/packs golden bits; it does not parse
HID descriptors. Rust `tests/corpus.rs` parses every descriptor and compares actual
layouts, exact flags where declared, numeric usage identities, exact samples and
metadata against the goldens. Neither check substitutes for the other.

## Deterministic adversarial checks

[`qualification_properties.rs`](../../../crates/hid-report/tests/qualification_properties.rs)
adds these bounded checks:

- **32,640 scalar deliveries:** every 2..9-bit encoding at each 0..7-bit
  alignment, signed/unsigned, with/without Null State. An independent decimal
  oracle checks exact bits; interior values remain integers and the excluded
  endpoints become null or invalid. Unrelated prefix/tail bits stay populated.
- **124 truncated golden deliveries:** every strict byte prefix of all 24
  reports emits diagnostics and zero partial values. A complete decode before
  and after each sequence proves there is no stale-report substitution.
- **4,360 descriptor mutations:** each authored descriptor byte has each bit
  flipped independently. Parsing may return a bounded capacity error. Successful
  parses retain the source, keep every item's extent within it, repeat
  deterministically, and fence report values whenever descriptor diagnostics
  exist. This proves robustness for these mutations, not semantic correctness
  of every resulting descriptor.

Existing `tests/generated.rs` additionally exercises seeded arbitrary item
streams, descriptor prefixes, exact scalar widths through 4,096 bits, signed
extrema, kind/ID/framing separation, delivery padding, and admission budgets.
Unit tests exercise stack, field, usage-work and aggregate report budgets.
These finite deterministic checks are not an unbounded fuzzing campaign.

## Reproduction and recorded result

Run from the cockpit root:

```sh
node tests/hid-contract/conformance.mjs
node --experimental-test-coverage --test-coverage-include=tests/hid-contract/conformance.mjs --test-coverage-lines=90 --test-coverage-branches=80 --test-coverage-functions=90 --test tests/hid-contract/conformance.test.mjs
cargo test --locked --all-targets --manifest-path crates/hid-report/Cargo.toml
python scripts/hid-report-coverage.py
```

Verified on Windows, 2026-11-28:

- Fixture verification: 10 / 14 / 24 / 1 counts above, successful.
- JavaScript: **14 passed**, coverage **100% lines, 97.83% branches,
  100% functions**; configured 90/80/90 gates passed.
- Rust on Windows and Ubuntu WSL: **57 passed** on each platform (40 unit,
  15 integration and 2 offline verifier example tests).
- Instrumented Rust production coverage gate: passed for every module (71%
  minimum). Per-module lines: bits 33/33; physical 27/27; usages 133/135;
  decode 208/210; encoding 13/13; flags 12/12; model 3/3;
  parser locals 166/172; parser 289/292.

The build emitted an incremental-cache hard-link fallback warning during the
ordinary Rust test run; compilation and tests succeeded. No physical macOS run,
physical HID capture, receiver timing claim, live cockpit verification, or
Output/Feature I/O qualification is established by these results.
