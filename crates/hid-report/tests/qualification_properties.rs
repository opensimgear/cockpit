mod support;
use osg_hid_report::*;
use support::{corpus, decimal, hex, put_bits};

fn descriptor(width: usize, padding: usize, signed: bool, null: bool) -> Descriptor {
    // Bounds deliberately leave both boundary encodings outside the logical range.
    let low = if signed {
        -(1_i32 << (width - 1)) + 1
    } else {
        1
    };
    let high = (1_u32 << (width - usize::from(signed))) - 2;
    let mut bytes = vec![0x06, 0, 0xff, 0x09, 1, 0xa1, 1];
    bytes.push(0x17);
    bytes.extend(low.to_le_bytes());
    bytes.push(0x27);
    bytes.extend(high.to_le_bytes());
    if padding > 0 {
        bytes.extend([0x75, padding as u8, 0x95, 1, 0x81, 1]);
    }
    bytes.extend([
        0x09,
        2,
        0x75,
        width as u8,
        0x95,
        1,
        0x81,
        if null { 0x42 } else { 2 },
        0xc0,
    ]);
    let descriptor = parse_descriptor(&bytes).unwrap();
    assert!(descriptor.diagnostics.is_empty());
    descriptor
}

#[test]
fn exhaustive_small_encodings_classify_null_and_invalid_without_losing_bits() {
    let mut cases = 0;
    for width in 2..=9 {
        for padding in 0..8 {
            for signed in [false, true] {
                for null in [false, true] {
                    let descriptor = descriptor(width, padding, signed, null);
                    let low = if signed {
                        -(1_i32 << (width - 1)) + 1
                    } else {
                        1
                    };
                    let high = (1_i32 << (width - usize::from(signed))) - 2;
                    for raw in 0..1_u16 << width {
                        // Fill unrelated prefix and tail bits, then replace only scalar bits.
                        let mut payload = vec![0xa5; (width + padding).div_ceil(8)];
                        put_bits(&mut payload, padding, width, &raw.to_le_bytes());
                        let report = decode_report(
                            &descriptor,
                            ReportKind::Input,
                            Framing::Unnumbered,
                            &payload,
                        )
                        .unwrap();
                        assert!(report.diagnostics.is_empty());
                        assert_eq!(report.raw, payload);
                        let value = report.values.last().unwrap();
                        let expected = decimal(&payload, padding, width, signed);
                        let number: i32 = expected.parse().unwrap();
                        let sample = if number < low || number > high {
                            if null {
                                Sample::Null(expected)
                            } else {
                                Sample::Invalid(expected)
                            }
                        } else {
                            Sample::Integer(expected)
                        };
                        assert_eq!(value.sample, sample, "width={width}, padding={padding}, signed={signed}, null={null}, raw={raw}");
                        assert_eq!(value.semantics, Semantics::Absolute);
                        assert_eq!(decimal(&value.raw_bits, 0, width, false), raw.to_string());
                        cases += 1;
                    }
                }
            }
        }
    }
    assert_eq!(cases, 32_640);
}

#[test]
fn every_corpus_report_prefix_is_rejected_without_partial_or_stale_values() {
    let mut prefixes = 0;
    for fixture in corpus("authored") {
        let descriptor =
            parse_descriptor(&hex(fixture["descriptorHex"].as_str().unwrap())).unwrap();
        for sample in fixture["samples"].as_array().unwrap() {
            let kind = match sample["kind"].as_str().unwrap() {
                "input" => ReportKind::Input,
                "output" => ReportKind::Output,
                "feature" => ReportKind::Feature,
                _ => unreachable!(),
            };
            let framing = if sample["reportId"].is_null() {
                Framing::Unnumbered
            } else {
                Framing::IdPrefix
            };
            let wire = hex(sample["wireHex"].as_str().unwrap());
            let complete = decode_report(&descriptor, kind, framing, &wire).unwrap();
            assert!(!complete.values.is_empty());
            for end in 0..wire.len() {
                let report = decode_report(&descriptor, kind, framing, &wire[..end]).unwrap();
                assert_eq!(report.raw, wire[..end]);
                assert!(
                    report.values.is_empty(),
                    "{}/{} prefix {end}",
                    fixture["id"],
                    sample["name"]
                );
                assert!(!report.diagnostics.is_empty());
                prefixes += 1;
            }
            assert_eq!(
                complete,
                decode_report(&descriptor, kind, framing, &wire).unwrap()
            );
        }
    }
    assert!(prefixes >= 100, "all golden prefixes must be exercised");
}

#[test]
fn deterministic_single_bit_descriptor_mutations_preserve_source_and_item_bounds() {
    let mut mutations = 0;
    for fixture in corpus("authored") {
        let raw = hex(fixture["descriptorHex"].as_str().unwrap());
        for index in 0..raw.len() {
            for bit in 0..8 {
                let mut mutated = raw.clone();
                mutated[index] ^= 1 << bit;
                if let Ok(descriptor) = parse_descriptor(&mutated) {
                    assert_eq!(descriptor.raw, mutated);
                    for item in &descriptor.items {
                        assert!(item.length > 0 && item.offset + item.length <= mutated.len());
                    }
                    assert_eq!(descriptor, parse_descriptor(&mutated).unwrap());
                    let report = decode_report(
                        &descriptor,
                        ReportKind::Input,
                        Framing::Unnumbered,
                        &[0; 64],
                    );
                    if let Ok(report) = report {
                        assert_eq!(report.raw, [0; 64]);
                        if !descriptor.diagnostics.is_empty() {
                            assert!(report.values.is_empty() && !report.diagnostics.is_empty());
                        }
                    }
                }
                mutations += 1;
            }
        }
    }
    assert!(mutations >= 3_000);
}
