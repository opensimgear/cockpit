# Native session load

Run the optimized test explicitly from the repository root. It takes slightly
over two minutes and requires no hardware.

```sh
cargo test --release --locked --manifest-path crates/controller-input/Cargo.toml --lib sustained_native_receive_qualification -- --ignored --nocapture
```

Each of four independent producers schedules one 64-byte input every millisecond
for 60 seconds. A bounded 1,024-packet test channel connects each producer to its
own native session worker. The packet carries a source identifier and sequence.
The fast reader checks every byte and sequence returned through the session's
real history paging path. Its latency clock starts at native receipt, before
projection, and stops when the page returns. Jitter is the absolute difference
between consecutive native receipt intervals and the nominal 1,000 µs interval.
The synthetic reader supplies an empty sample object, so this measures framing
and retention without the cost of parsing a particular physical device.

The second run leaves all four readers stalled and attaches a 128-record,
65,536-byte recorder to each. Each recorder must seal with a capacity reason,
while the session continues receiving. Each reader then checks the reported gap
and every byte in the newest 4,096 reports. Stop includes retiring the session
and joining its receiver while its source handle is still open. The recording
store and live history reside in memory. Retained serialized bytes measure
history payload; process RSS also includes indexes, queues and allocator overhead.

## Windows x64 results

The workload used optimized Windows binaries built against committed `acd82162`
with the qualification test added. Each row is one interface. Times are nearest-rank
p99 per interface, in microseconds. The physical inspector interaction results are
[measured separately](windows-performance.md); there is no in-process UI latency
sample for these four synthetic interfaces.

| Mode | Interface | Reports read | Latency p99 (µs) | Arrival jitter p99 (µs) | History bytes | Stop (µs) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Fast | 0 | 60000 | 1561 | 507 | 892928 | 21055 |
| Fast | 1 | 60000 | 1562 | 507 | 892928 | 20979 |
| Fast | 2 | 60000 | 1561 | 508 | 892928 | 20676 |
| Fast | 3 | 60000 | 1560 | 508 | 892928 | 20732 |
| Stalled | 0 | 4096 | 4057619 | 540 | 892928 | 2303 |
| Stalled | 1 | 4096 | 4057980 | 539 | 892928 | 2262 |
| Stalled | 2 | 4096 | 4057630 | 536 | 892928 | 1881 |
| Stalled | 3 | 4096 | 4057440 | 539 | 892928 | 5415 |

## Ubuntu WSL results

| Mode | Interface | Reports read | Latency p99 (µs) | Arrival jitter p99 (µs) | History bytes | Stop (µs) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Fast | 0 | 60000 | 1083 | 38 | 876544 | 8536 |
| Fast | 1 | 60000 | 1081 | 34 | 876544 | 8977 |
| Fast | 2 | 60000 | 1080 | 38 | 876544 | 8873 |
| Fast | 3 | 60000 | 1081 | 43 | 876544 | 9438 |
| Stalled | 0 | 4096 | 4057521 | 35 | 876544 | 8705 |
| Stalled | 1 | 4096 | 4055330 | 25 | 876544 | 345 |
| Stalled | 2 | 4096 | 4057408 | 28 | 876544 | 8758 |
| Stalled | 3 | 4096 | 4057342 | 53 | 876544 | 8938 |

Both platforms accounted for all 240,000 fast-pass deliveries. After the readers
stalled, each session still received 60,000 reports, reported a missing prefix
of 55,904, and returned the last 4,096 in order. The four-second latency in that
pass includes time deliberately spent waiting before reading. Every Stop was
under one second.

An earlier Windows attempt during concurrent builds overflowed each synthetic
producer's 1,024-packet channel before all inputs reached the native readers.
The harness fails on that condition. The measurements above come from completed
runs and do not establish lossless delivery under arbitrary host contention.

The macOS HID workflow runs the same explicit workload on its hosted runner;
its output lines begin with `H9_MEASUREMENT`. That environment can measure the
native session implementation independently of physical IOHID acceptance.
