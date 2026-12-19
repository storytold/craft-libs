//! DNS wire records used for local service browsing (RFC 1035 and RFC 6763).

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

pub(super) const A: u16 = 1;
pub(super) const PTR: u16 = 12;
pub(super) const TXT: u16 = 16;
pub(super) const AAAA: u16 = 28;
pub(super) const SRV: u16 = 33;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Data {
    Pointer(String),
    Service { host: String, port: u16 },
    Text(BTreeMap<String, String>),
    Address(IpAddr),
}

pub(super) struct Record {
    pub name: String,
    pub data: Data,
    pub ttl: u32,
    pub cache_flush: bool,
}

pub(super) fn question(name: &str, kind: u16) -> Option<Vec<u8>> {
    let mut wire = vec![0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    let mut label = Vec::new();
    let mut escaped = false;
    for byte in name.bytes().chain(std::iter::once(b'.')) {
        if !escaped && byte == b'\\' {
            escaped = true;
            continue;
        }
        if !escaped && byte == b'.' {
            if label.is_empty() || label.len() > 63 {
                return None;
            }
            wire.push(label.len() as u8);
            wire.append(&mut label);
        } else {
            label.push(byte);
        }
        escaped = false;
    }
    // Up to 255 bytes of labels and their lengths, not counting the terminating zero (RFC 6762 Appendix C).
    if !label.is_empty() || wire.len() - 12 > 255 {
        return None;
    }
    wire.push(0);
    wire.extend_from_slice(&kind.to_be_bytes());
    wire.extend_from_slice(&1u16.to_be_bytes());
    Some(wire)
}

fn word(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

/// The most compression pointers one name follows: as many as it can have labels, each pointing back to the next.
const MOST_POINTERS: usize = 128;

/// Compression pointers refer to earlier labels. Preserve embedded dots in DNS-SD instance labels.
fn name(bytes: &[u8], start: usize) -> Option<(String, usize)> {
    let mut at = start;
    let mut end = None;
    let mut text = String::new();
    // Labels and their length bytes only: the terminating zero is not counted (RFC 6762 Appendix C). That bounds the
    // labels read (each takes two bytes at least); the pointers followed have a bound of their own, so a name that
    // fits expanded is read whatever compresses it.
    let mut length = 0;
    let mut pointers = 0;
    loop {
        let n = *bytes.get(at)?;
        if n == 0 {
            return Some((text, end.unwrap_or(at + 1)));
        }
        if n & 0xc0 == 0xc0 {
            let target = usize::from(word(bytes, at)? & 0x3fff);
            pointers += 1;
            if target >= at || pointers > MOST_POINTERS {
                return None;
            }
            end.get_or_insert(at + 2);
            at = target;
        } else {
            if n > 63 {
                return None;
            }
            let next = at + 1 + usize::from(n);
            let label = std::str::from_utf8(bytes.get(at + 1..next)?).ok()?;
            length += 1 + label.len();
            if length > 255 {
                return None;
            }
            if !text.is_empty() {
                text.push('.');
            }
            for c in label.chars() {
                if c.is_control() {
                    return None;
                }
                if matches!(c, '.' | '\\') {
                    text.push('\\');
                }
                text.push(c);
            }
            at = next;
        }
    }
}

/// DNS-SD TXT data as keys and values. Empty data reads as one empty string, so as no keys (RFC 6763 §6.1); a field
/// whose declared length runs past the record makes it `None`. A key without `=` is present with no value, and only
/// a key's first occurrence counts, in any letter case; a field with no key is ignored (RFC 6763 §6.4).
fn properties(mut data: &[u8]) -> Option<BTreeMap<String, String>> {
    let mut result = BTreeMap::new();
    // Keys seen so far, whatever their value: a key's first occurrence counts even when its value is not text.
    let mut seen = std::collections::BTreeSet::new();
    while let Some((&len, rest)) = data.split_first() {
        let (field, left) = rest.split_at_checked(usize::from(len))?;
        let (key, value) = match field.iter().position(|&b| b == b'=') {
            Some(at) => (&field[..at], &field[at + 1..]),
            None => (field, &[][..]),
        };
        if let Ok(key) = std::str::from_utf8(key)
            && !key.is_empty()
            && seen.insert(key.to_ascii_lowercase())
            && let Ok(value) = std::str::from_utf8(value)
        {
            result.insert(key.to_ascii_lowercase(), value.to_owned());
        }
        data = left;
    }
    Some(result)
}

pub(super) fn records(bytes: &[u8]) -> Option<Vec<Record>> {
    if bytes.len() < 12 || word(bytes, 2)? & 0xf80f != 0x8000 {
        return None;
    }
    let questions = usize::from(word(bytes, 4)?);
    let count = usize::from(word(bytes, 6)?) + usize::from(word(bytes, 8)?) + usize::from(word(bytes, 10)?);
    if questions + count > 512 {
        return None;
    }
    let mut at = 12;
    for _ in 0..questions {
        at = name(bytes, at)?.1 + 4;
        bytes.get(..at)?;
    }
    let mut out = Vec::new();
    for _ in 0..count {
        let (owner, fields) = name(bytes, at)?;
        let kind = word(bytes, fields)?;
        let class = word(bytes, fields + 2)?;
        let ttl = u32::from_be_bytes(bytes.get(fields + 4..fields + 8)?.try_into().ok()?);
        let start = fields + 10;
        at = start + usize::from(word(bytes, fields + 8)?);
        let raw = bytes.get(start..at)?;
        if class & 0x7fff != 1 {
            continue;
        }
        let data = match kind {
            // A target that cannot be read is skipped like any other unusable record: its end is already known, so
            // the reply's other records still count.
            PTR => {
                let Some((n, end)) = name(bytes, start) else { continue };
                if end != at {
                    continue;
                }
                Data::Pointer(n)
            }
            SRV if raw.len() >= 7 => {
                let Some((host, end)) = name(bytes, start + 6) else { continue };
                if end != at {
                    continue;
                }
                Data::Service { host, port: word(bytes, start + 4)? }
            }
            TXT => match properties(raw) {
                Some(txt) => Data::Text(txt),
                None => continue,
            },
            A if raw.len() == 4 => Data::Address(Ipv4Addr::from(<[u8; 4]>::try_from(raw).ok()?).into()),
            AAAA if raw.len() == 16 => Data::Address(Ipv6Addr::from(<[u8; 16]>::try_from(raw).ok()?).into()),
            _ => continue,
        };
        out.push(Record { name: owner, data, ttl, cache_flush: class & 0x8000 != 0 });
    }
    Some(out)
}
