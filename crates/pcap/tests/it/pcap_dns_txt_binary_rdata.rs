use super::support::{dns_query, eth, ipv4_pkt, pcap, udp};
use craft_pcap::{decode, summarize};
use std::collections::BTreeSet;

/// A response for the question in `dns_query`, with one TXT answer holding `strings`.
fn frame(strings: &[&[u8]]) -> Vec<u8> {
    let mut rdata = Vec::new();
    for string in strings {
        rdata.push(u8::try_from(string.len()).unwrap());
        rdata.extend(*string);
    }
    let mut message = dns_query();
    message[2..4].copy_from_slice(&0x8180u16.to_be_bytes());
    message[6..8].copy_from_slice(&1u16.to_be_bytes());
    message.extend([0xc0, 12, 0, 16, 0, 1, 0, 0, 0, 60]);
    message.extend(u16::try_from(rdata.len()).unwrap().to_be_bytes());
    message.extend(rdata);
    eth(0x0800, &ipv4_pkt(17, [192, 0, 2, 2], [192, 0, 2, 1], &udp(53, 51000, &message)))
}

fn txt_value(strings: &[&[u8]]) -> String {
    let dns = decode(1, &frame(strings)).dns.unwrap();
    assert!(!dns.incomplete);
    assert_eq!(dns.answers.len(), 1);
    assert_eq!(dns.answers[0].rtype, "TXT");
    dns.answers[0].value.clone()
}

/// Character-strings are opaque bytes: distinct wire bytes must stay distinct values.
#[test]
fn binary_txt_rdata_keeps_distinct_wire_values() {
    let records: [&[&[u8]]; 3] = [&[b"\xffXYZ"], &[b"\xfeXYZ"], &[b"\x80XYZ"]];
    let values: Vec<String> = records.iter().map(|strings| txt_value(strings)).collect();
    for value in &values {
        assert!(value.is_ascii(), "{value:?}");
        assert!(!value.contains('\u{fffd}'), "{value:?}");
        assert!(value.ends_with("XYZ"), "{value:?}");
    }
    assert_eq!(values.iter().collect::<BTreeSet<_>>().len(), values.len(), "{values:?}");
    // Three different records must not merge into one inventory row.
    let capture = pcap(&records.iter().map(|strings| frame(strings)).collect::<Vec<_>>());
    let summary = summarize(&capture, &|| false).unwrap();
    assert_eq!(summary.dns_answers.len(), values.len());
    assert_eq!(summary.dns_answers.iter().map(|entry| entry.count).sum::<u64>(), 3);
}

/// Escaping leaves readable text alone, and a literal backslash never reads as an escape.
#[test]
fn printable_txt_rdata_stays_readable_and_backslashes_stay_literal() {
    assert_eq!(txt_value(&[b"v=spf1 -all"]), "v=spf1 -all");
    assert_eq!(txt_value(&[b"name=Bob's \"Mac\""]), "name=Bob's \"Mac\"");
    let literal = txt_value(&[b"\\255"]);
    let escaped = txt_value(&[&[0xff]]);
    assert_ne!(literal, escaped);
    assert_eq!(literal.matches('\\').count(), 2, "{literal:?}");
    assert_eq!(escaped.matches('\\').count(), 1, "{escaped:?}");
}

/// TXT values may hold UTF-8 (RFC 6763 §6.5): valid UTF-8 text reads as itself, not byte escapes,
/// while control characters are still escaped.
#[test]
fn utf8_txt_rdata_stays_readable_and_controls_stay_escaped() {
    assert_eq!(txt_value(&[b"name=K\xc3\xbcche"]), "name=Küche");
    let controls = txt_value(&[b"a\nb\x00\x1b[0m\x7f\xc2\x85"]);
    assert!(!controls.contains(char::is_control), "{controls:?}");
    assert_eq!(controls, r"a\nb\x00\x1b[0m\x7f\xc2\x85");
}

/// Bidi overrides, zero-width spaces and line separators are escaped; joiners in emoji stay.
#[test]
fn invisible_format_characters_in_txt_rdata_are_escaped() {
    let value = txt_value(&["a\u{202e}b\u{200b}c\u{2028}d\u{2029}e\u{feff}".as_bytes()]);
    assert_eq!(value, r"a\xe2\x80\xaeb\xe2\x80\x8bc\xe2\x80\xa8d\xe2\x80\xa9e\xef\xbb\xbf");
    assert_eq!(txt_value(&["👨\u{200d}👩".as_bytes()]), "👨\u{200d}👩");
}

#[test]
fn a_txt_string_boundary_can_fall_inside_a_utf8_character() {
    let text = "name=Küche ☕";
    for split in 1..text.len() {
        let (left, right) = text.as_bytes().split_at(split);
        assert_eq!(txt_value(&[left, right]), text, "split at byte {split}");
    }
}
