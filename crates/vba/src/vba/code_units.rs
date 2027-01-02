//! Bounded UTF-16 character operations and raw BSTR-byte operations.
//! Internal byte images preserve lone surrogates and odd byte strings across checkpoints.
use super::{
    text::Text,
    value::{R, Value, VbaError},
};
const MAX: usize = 8 << 20;
fn required(args: &[Value], i: usize) -> R<&Value> {
    args.get(i).filter(|v| !matches!(v, Value::Missing)).ok_or(VbaError::new(449))
}
fn text(v: &Value) -> R<Text> {
    let t = match v {
        Value::Str(s) => s.clone(),
        _ => Text::unicode(v.to_str()?),
    };
    if t.byte_len() > MAX {
        return Err(VbaError::new(7));
    }
    Ok(t)
}
fn length(v: &Value) -> R<usize> {
    usize::try_from(v.to_i32()?).map_err(|_| VbaError::new(5))
}
fn output(bytes: Vec<u8>) -> Value {
    Value::Str(Text::from_bytes(bytes))
}
fn charge(work: &mut usize, n: usize) -> R<()> {
    *work = work.checked_sub(n).ok_or(VbaError::new(7))?;
    Ok(())
}
pub(super) fn concat(a: &Value, b: &Value) -> R<Value> {
    let string = |v: &Value| if matches!(v, Value::Null) { Ok(Text::unicode("")) } else { text(v) };
    let (a, b) = (string(a)?, string(b)?);
    if a.byte_len().saturating_add(b.byte_len()) > MAX {
        return Err(VbaError::new(7));
    }
    let mut bytes = a.bytes();
    bytes.extend(b.bytes());
    Ok(output(bytes))
}
pub(super) fn call(name: &str, args: &[Value], option_text: bool) -> Option<R<Value>> {
    let n = name.to_ascii_lowercase();
    let stem = n.strip_suffix('$').unwrap_or(&n);
    let (min, max) = match stem {
        "left" | "right" | "leftb" | "rightb" => (2, 2),
        "mid" | "midb" => (2, 3),
        "ascw" | "chrw" | "ascb" | "chrb" => (1, 1),
        "instr" | "instrb" => (2, 4),
        "strcomp" => (2, 3),
        _ => return None,
    };
    Some((|| {
        if args.len() > max {
            return Err(VbaError::new(450));
        }
        if args.len() < min {
            return Err(VbaError::new(449));
        }
        if matches!(stem, "chrw" | "chrb") {
            let code = required(args, 0)?.to_i32()?;
            return if stem == "chrb" {
                let b = u8::try_from(code).map_err(|_| VbaError::new(5))?;
                Ok(output(vec![b]))
            } else {
                if !(-32768..=65535).contains(&code) {
                    return Err(VbaError::new(5));
                }
                Ok(output((code as u16).to_le_bytes().to_vec()))
            };
        }
        if matches!(stem, "ascw" | "ascb") {
            let t = text(required(args, 0)?)?;
            let bytes = t.bytes();
            let first = *bytes.first().ok_or(VbaError::new(5))?;
            return Ok(if stem == "ascb" { Value::Int(i16::from(first)) } else { Value::Int(i16::from_le_bytes([first, bytes.get(1).copied().unwrap_or(0)])) });
        }
        if matches!(stem, "instr" | "instrb") {
            return search(args, option_text, stem == "instrb");
        }
        if stem == "strcomp" {
            let (a, b) = (required(args, 0)?, required(args, 1)?);
            if matches!(a, Value::Null) || matches!(b, Value::Null) {
                return Ok(Value::Null);
            }
            let compare = compare(args.get(2), option_text)?;
            let (a, b) = (Value::Str(text(a)?), Value::Str(text(b)?));
            return Ok(Value::Int(match super::ops::compare(&a, &b, compare)? {
                std::cmp::Ordering::Less => -1,
                std::cmp::Ordering::Equal => 0,
                std::cmp::Ordering::Greater => 1,
            }));
        }
        let value = required(args, 0)?;
        if matches!(value, Value::Null) {
            return if n.ends_with('$') { Err(VbaError::new(94)) } else { Ok(Value::Null) };
        }
        let t = text(value)?;
        let bytes = t.bytes();
        let step = if stem.ends_with('b') { 1 } else { 2 };
        let total = bytes.len() / step;
        let (start, take) = match stem {
            "left" | "leftb" => {
                let count = length(required(args, 1)?)?;
                if count == 0 {
                    return Ok(output(Vec::new()));
                }
                if count >= total {
                    return Ok(Value::Str(t));
                }
                (0, count)
            }
            "right" | "rightb" => {
                let count = length(required(args, 1)?)?;
                if count == 0 {
                    return Ok(output(Vec::new()));
                }
                if count >= total {
                    return Ok(Value::Str(t));
                }
                (total - count, count)
            }
            _ => {
                let start = required(args, 1)?.to_i32()?;
                if start < 1 {
                    return Err(VbaError::new(5));
                }
                let start = usize::try_from(start - 1).map_err(|_| VbaError::new(5))?;
                let count = args.get(2).filter(|v| !matches!(v, Value::Missing)).map(length).transpose()?.unwrap_or(usize::MAX);
                if start >= total || count == 0 {
                    return Ok(output(Vec::new()));
                }
                (start, count.min(total - start))
            }
        };
        let begin = start.checked_mul(step).ok_or(VbaError::new(7))?;
        let end = if start + take == total { bytes.len() } else { (start + take) * step };
        Ok(output(bytes.get(begin..end).ok_or(VbaError::new(5))?.to_vec()))
    })())
}
fn compare(value: Option<&Value>, option_text: bool) -> R<bool> {
    match value.filter(|v| !matches!(v, Value::Missing)).map(Value::to_i32).transpose()?.unwrap_or(-1) {
        -1 => Ok(option_text),
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(VbaError::new(5)),
    }
}
fn folded(value: Result<char, std::char::DecodeUtf16Error>) -> Vec<u16> {
    match value {
        Ok(c) => c
            .to_lowercase()
            .flat_map(|c| {
                let mut b = [0; 2];
                c.encode_utf16(&mut b).to_vec()
            })
            .collect(),
        Err(e) => vec![e.unpaired_surrogate()],
    }
}
fn find(hay: &[u16], needle: &[u16], start: usize, text: bool, work: &mut usize) -> R<Option<usize>> {
    // Whole-string casing preserves context such as Greek final sigma. Keep a
    // map to original UTF-16 positions when lowercase expands a scalar.
    if text && let (Ok(h), Ok(n)) = (String::from_utf16(hay), String::from_utf16(needle)) {
        let lower = h.to_lowercase().encode_utf16().collect::<Vec<_>>();
        let expected = n.to_lowercase().encode_utf16().collect::<Vec<_>>();
        let (mut origin, mut offset) = (0usize, 0usize);
        for c in h.chars() {
            charge(work, 1)?;
            if origin >= start {
                let Some(window) = lower.get(offset..offset.saturating_add(expected.len())) else { return Ok(None) };
                let mut same = true;
                for (a, b) in window.iter().zip(&expected) {
                    charge(work, 1)?;
                    if a != b {
                        same = false;
                        break;
                    }
                }
                if same {
                    return Ok(Some(origin));
                }
            }
            origin += c.len_utf16();
            offset += c.to_lowercase().map(char::len_utf16).sum::<usize>();
        }
        return Ok(None);
    }
    let expected = if text { char::decode_utf16(needle.iter().copied()).flat_map(folded).collect::<Vec<_>>() } else { needle.to_vec() };
    for i in start..hay.len() {
        charge(work, 1)?;
        if !text {
            let Some(window) = hay.get(i..i.saturating_add(expected.len())) else { break };
            let mut same = true;
            for (a, b) in window.iter().zip(&expected) {
                charge(work, 1)?;
                if a != b {
                    same = false;
                    break;
                }
            }
            if same {
                return Ok(Some(i));
            }
        } else {
            let mut n = 0usize;
            let mut matched = false;
            for c in char::decode_utf16(hay.get(i..).unwrap_or_default().iter().copied()) {
                let lower = folded(c);
                charge(work, lower.len())?;
                if expected.get(n..n.saturating_add(lower.len())) != Some(lower.as_slice()) {
                    break;
                }
                n += lower.len();
                if n == expected.len() {
                    matched = true;
                    break;
                }
            }
            if matched {
                return Ok(Some(i));
            }
        }
    }
    Ok(None)
}
fn search(args: &[Value], option_text: bool, bytes: bool) -> R<Value> {
    let (start, a, b, mode) = if args.len() >= 3 {
        (required(args, 0)?.to_i32()?, required(args, 1)?, required(args, 2)?, args.get(3))
    } else {
        (1, required(args, 0)?, required(args, 1)?, None)
    };
    if start < 1 {
        return Err(VbaError::new(5));
    }
    if matches!(a, Value::Null) || matches!(b, Value::Null) {
        return Ok(Value::Null);
    }
    let mode = compare(mode, option_text)?;
    if bytes && mode {
        return Err(VbaError::with(5, "Text comparison on byte strings is not supported; specify vbBinaryCompare"));
    }
    let (a, b) = (text(a)?, text(b)?);
    let (a, b) = if bytes {
        (a.bytes().into_iter().map(u16::from).collect::<Vec<_>>(), b.bytes().into_iter().map(u16::from).collect::<Vec<_>>())
    } else {
        (a.units(), b.units())
    };
    let start = usize::try_from(start - 1).map_err(|_| VbaError::new(5))?;
    if a.is_empty() || start >= a.len() {
        return Ok(Value::Long(0));
    }
    if b.is_empty() {
        return Ok(Value::Long((start + 1) as i32));
    }
    let mut work = MAX;
    let found = find(&a, &b, start, mode, &mut work)?;
    Ok(Value::Long(found.map_or(0, |i| (i + 1) as i32)))
}

pub(super) fn fold_cmp(a: &Text, b: &Text) -> std::cmp::Ordering {
    let (a, b) = (a.units(), b.units());
    match (String::from_utf16(&a), String::from_utf16(&b)) {
        (Ok(a), Ok(b)) => a.to_lowercase().encode_utf16().cmp(b.to_lowercase().encode_utf16()),
        _ => char::decode_utf16(a).flat_map(folded).cmp(char::decode_utf16(b).flat_map(folded)),
    }
}
