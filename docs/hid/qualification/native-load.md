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

## Timed-poll reader on Windows x64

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

## Timed-poll reader on Ubuntu WSL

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

On the [first hosted Mac run](https://github.com/opensimgear/cockpit/actions/runs/46176163193/job/141075238698),
the first reader received 60,000 packets with 10,744 µs p99 latency, 7,493 µs
p99 interval jitter and a 32,867 µs Stop. Its 1 ms polling sleep counted toward
latency. The test exited on that miss before logging the other readers or running
the stalled phase. The tables above use that same timed-poll reader.

## Publication-notified fast reader

The current test wakes the reader when the synthetic backend returns to its next
poll after the real session has published a report. A buffered thread wake and a
10 ms fallback cover an arrival between checking the page and parking. This
measures a ready native consumer independently of timer scheduling. It does
not add a notification API to Cockpit. Both phases now emit per-interface
measurements before evaluating the latency budget. The fixed-rate producers,
payload checks, retention and Stop bounds are the same.

The macOS HID workflow runs the current workload on its hosted runner;
its output lines begin with `H9_MEASUREMENT`. That environment can measure the
native session implementation independently of physical IOHID acceptance.

| Platform | Interface | Fast reports | Fast latency p99 (µs) | Fast jitter p99 (µs) | Stalled tail read | Stalled Stop (µs) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| windows | 0 | 60000 | 38 | 542 | 4096 | 15163 |
| windows | 1 | 60000 | 38 | 541 | 4096 | 15042 |
| windows | 2 | 60000 | 38 | 541 | 4096 | 2852 |
| windows | 3 | 60000 | 37 | 542 | 4096 | 1101 |
| linux | 0 | 60000 | 62 | 57 | 4096 | 8129 |
| linux | 1 | 60000 | 60 | 52 | 4096 | 8980 |
| linux | 2 | 60000 | 60 | 59 | 4096 | 10201 |
| linux | 3 | 60000 | 60 | 61 | 4096 | 649 |
| macOS hosted | 0 | 60000 | 519 | 7388 | 4096 | 79665 |
| macOS hosted | 1 | 60000 | 479 | 7388 | 4096 | 14274 |
| macOS hosted | 2 | 60000 | 521 | 7365 | 4096 | 88132 |
| macOS hosted | 3 | 60000 | 524 | 7379 | 4096 | 68663 |

The [macOS native job](https://github.com/opensimgear/cockpit/actions/runs/46177103185/job/141078176194)
passed on `8aa0734f`. Its fast-reader latency met the 10 ms target. Arrival
jitter reached 7,388 µs p99 on the hosted runner. The software source maintained
its average rate and caught up after late wakes. It did not reproduce a uniformly
spaced hardware interrupt stream.

## Linux arm64 VM after the recording clock change

On 12 December 2026 the optimized command above passed in the Linux arm64
build VM. Each reader verified all 60,000 packets in the fast run. Each
stalled reader received 60,000 packets, observed an explicit gap and verified
the 4,096-packet tail. Each retained history used 876,544 serialized bytes.
All four recording stores reached their expected capacity boundary.

| Interface | Fast latency p99 (µs) | Fast jitter p99 (µs) | Stalled Stop (µs) |
| --- | ---: | ---: | ---: |
| 0 | 2,027 | 2,376 | 19,505 |
| 1 | 2,161 | 2,381 | 946 |
| 2 | 2,312 | 2,494 | 10,605 |
| 3 | 1,911 | 2,459 | 12,607 |

Two additional unoptimized diagnostic runs exceeded the same 10 ms p99
threshold. The slowest reader measured 21.320 ms on the shared build VM
and 10.643 ms in a dedicated guest. Both completed the packet, retention,
gap and shutdown checks. The latency pass applies to the optimized build.

## Windows Sandbox, 12 December 2026

The x64 MSVC release-mode library test ran separately inside a fresh
disconnected Windows 11 guest. The standard controller suite passed
369 tests before the explicit two-minute workload. All four fast readers
received and read 60,000 packets apiece. All four stalled readers received
60,000 and read 4,096 per interface after the bounded gap. Retention was
892,928 bytes per interface in both phases. Elapsed time was 121.06 s.

| Fast reader | p99 latency (µs) | p99 arrival jitter (µs) | Stop (µs) |
| --- | ---: | ---: | ---: |
| 0 | 71 | 431 | 23,883 |
| 1 | 72 | 432 | 23,800 |
| 2 | 72 | 432 | 23,533 |
| 3 | 72 | 432 | 23,431 |

This measurement covers synthetic packets through the native history reader.
It excludes physical USB polling, game input, rendering and desktop output.
