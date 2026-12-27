//! Bounded string operations. Offsets are UTF-16 units, without manufacturing lone surrogates.
use super::value::{Array, R, Value, VbaError};
use std::{cell::RefCell, rc::Rc};

const MAX_BYTES: usize = 8 * 1024 * 1024;
const MAX_PARTS: usize = 100_000;
const MAX_WORK: usize = 8 * 1024 * 1024;

fn check(s: &str) -> R<()> {
    if s.len() > MAX_BYTES { Err(VbaError::new(7)) } else { Ok(()) }
}

pub(super) fn string(value: &Value) -> R<String> {
    if let Value::Str(text) = value {
        check(text)?;
    }
    let text = value.to_str()?;
    check(&text)?;
    Ok(text)
}

/// Resolve a UTF-16 boundary; a position inside a surrogate pair is explicitly unsupported.
fn boundary(s: &str, units: usize) -> R<usize> {
    let mut at = 0usize;
    for (byte, c) in s.char_indices() {
        if at == units {
            return Ok(byte);
        }
        at += c.len_utf16();
        if at > units {
            return Err(VbaError::new(5));
        }
    }
    if at == units { Ok(s.len()) } else { Err(VbaError::new(5)) }
}

fn argument(args: &[Value], at: usize) -> Option<&Value> {
    args.get(at).filter(|v| !matches!(v, Value::Missing))
}
fn required(args: &[Value], at: usize) -> R<&Value> {
    argument(args, at).ok_or_else(|| VbaError::new(449))
}
fn number(args: &[Value], at: usize, default: i32) -> R<i32> {
    argument(args, at).map(Value::to_i32).transpose().map(|n| n.unwrap_or(default))
}
fn compare(args: &[Value], at: usize, option_text: bool, inherit_default: bool) -> R<bool> {
    match number(args, at, if inherit_default { -1 } else { 0 })? {
        -1 => Ok(option_text),
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(VbaError::new(5)), // Database collation requires an Access host.
    }
}

fn parameters(name: &str) -> Option<&'static [&'static str]> {
    match name.to_ascii_lowercase().as_str() {
        "left" | "left$" | "right" | "right$" | "leftb" | "leftb$" | "rightb" | "rightb$" => Some(&["string", "length"]),
        "mid" | "mid$" | "midb" | "midb$" => Some(&["string", "start", "length"]),
        "ascw" | "ascb" => Some(&["string"]),
        "chrw" | "chrw$" | "chrb" | "chrb$" => Some(&["charcode"]),
        "qbcolor" => Some(&["color"]),
        "formatnumber" | "formatcurrency" | "formatpercent" => {
            Some(&["expression", "numdigitsafterdecimal", "includeleadingdigit", "useparensfornegativenumbers", "groupdigits"])
        }
        "format" | "format$" => Some(&["expression", "format", "firstdayofweek", "firstweekofyear"]),
        "formatdatetime" => Some(&["date", "namedformat"]),
        "cdate" => Some(&["expression"]),
        "datevalue" | "timevalue" => Some(&["string"]),
        "strconv" => Some(&["string", "conversion", "lcid"]),
        "dateadd" => Some(&["interval", "number", "date"]),
        "datediff" => Some(&["interval", "date1", "date2", "firstdayofweek", "firstweekofyear"]),
        "datepart" => Some(&["interval", "date", "firstdayofweek", "firstweekofyear"]),
        "weekday" => Some(&["date", "firstdayofweek"]),
        "monthname" => Some(&["month", "abbreviate"]),
        "weekdayname" => Some(&["weekday", "abbreviate", "firstdayofweek"]),
        "filter" => Some(&["sourcearray", "match", "include", "compare"]),
        "partition" => Some(&["number", "start", "stop", "interval"]),
        "sln" => Some(&["cost", "salvage", "life"]),
        "syd" => Some(&["cost", "salvage", "life", "period"]),
        "error" | "error$" => Some(&["errornumber"]),
        "rnd" | "randomize" => Some(&["number"]),
        "cverr" | "iserror" | "isnumeric" => Some(&["expression"]),
        "instrrev" => Some(&["stringcheck", "stringmatch", "start", "compare"]),
        "replace" => Some(&["expression", "find", "replace", "start", "count", "compare"]),
        "split" => Some(&["expression", "delimiter", "limit", "compare"]),
        _ => None,
    }
}

/// Bind these intrinsic signatures before dereferencing values; never discard named arguments.
pub(super) fn bind(name: &str, mut pos: Vec<Value>, named: Vec<(String, Value)>) -> R<Vec<Value>> {
    if matches!(name.to_ascii_lowercase().as_str(), "switch" | "instr" | "instrb") && !named.is_empty() {
        return Err(VbaError::new(448));
    }
    let Some(params) = parameters(name) else { return Ok(pos) };
    if pos.len() > params.len() {
        return Err(VbaError::new(450));
    }
    let positional = pos.len();
    let mut used = Vec::new();
    for (key, value) in named {
        let at = params.iter().position(|p| p.eq_ignore_ascii_case(&key)).ok_or_else(|| VbaError::new(448))?;
        if used.contains(&at) || at < positional && !matches!(pos.get(at), Some(Value::Missing)) {
            return Err(VbaError::new(450));
        }
        used.push(at);
        pos.resize(pos.len().max(at + 1), Value::Missing);
        if let Some(slot) = pos.get_mut(at) {
            *slot = value;
        }
    }
    Ok(pos)
}

/// Match at a known scalar boundary, retaining offsets in the original string.
/// Text mode uses per-scalar Unicode lowercase, not Windows locale collation.
fn match_end(tail: &str, needle: &str, text: bool, work: &mut usize) -> R<Option<usize>> {
    let mut chars = tail.char_indices();
    let mut end = 0;
    for expected in needle.chars() {
        *work = work.checked_sub(1).ok_or_else(|| VbaError::new(7))?;
        let Some((byte, actual)) = chars.next() else { return Ok(None) };
        if if text { !actual.to_lowercase().eq(expected.to_lowercase()) } else { actual != expected } {
            return Ok(None);
        }
        end = byte + actual.len_utf8();
    }
    Ok(Some(end))
}

fn append(out: &mut String, text: &str) -> R<()> {
    if out.len().checked_add(text.len()).is_none_or(|n| n > MAX_BYTES) {
        return Err(VbaError::new(7));
    }
    out.push_str(text);
    Ok(())
}

/// Widths are UTF-16 units. Both statements retain the leftmost units when truncating.
pub(super) fn align(text: &str, length: usize, right: bool) -> R<String> {
    check(text)?;
    if length > MAX_BYTES || length.checked_mul(3).is_none_or(|n| n > MAX_BYTES) {
        return Err(VbaError::new(7));
    }
    let units = text.encode_utf16().count();
    if units >= length {
        return Ok(text.get(..boundary(text, length)?).ok_or_else(|| VbaError::new(5))?.into());
    }
    let mut out = String::new();
    if right {
        out.extend(std::iter::repeat_n(' ', length - units));
    }
    append(&mut out, text)?;
    if !right {
        out.extend(std::iter::repeat_n(' ', length - units));
    }
    Ok(out)
}

/// Replacement never extends the destination's UTF-16 length. Build fully before committing.
pub(super) fn mid_replace(original: &str, start: i32, length: Option<i32>, replacement: &str) -> R<String> {
    check(original)?;
    check(replacement)?;
    let total = original.encode_utf16().count();
    let start = usize::try_from(start).ok().filter(|n| *n > 0 && *n <= total).ok_or_else(|| VbaError::new(5))? - 1;
    let count = length
        .map(|n| usize::try_from(n).map_err(|_| VbaError::new(5)))
        .transpose()?
        .unwrap_or(usize::MAX)
        .min(total - start)
        .min(replacement.encode_utf16().count());
    let from = boundary(original, start)?;
    let to = boundary(original, start + count)?;
    let take = boundary(replacement, count)?;
    let mut out = String::new();
    append(&mut out, original.get(..from).ok_or_else(|| VbaError::new(5))?)?;
    append(&mut out, replacement.get(..take).ok_or_else(|| VbaError::new(5))?)?;
    append(&mut out, original.get(to..).ok_or_else(|| VbaError::new(5))?)?;
    Ok(out)
}

fn instrrev(args: &[Value], option_text: bool) -> R<Value> {
    let a = required(args, 0)?;
    let b = required(args, 1)?;
    let start = number(args, 2, -1)?;
    let text = compare(args, 3, option_text, false)?;
    if start == 0 || start < -1 {
        return Err(VbaError::new(5));
    }
    if matches!(a, Value::Null) || matches!(b, Value::Null) {
        return Ok(Value::Null);
    }
    let a = string(a)?;
    let b = string(b)?;
    check(&a)?;
    check(&b)?;
    let total = a.encode_utf16().count();
    let start = if start == -1 { total } else { usize::try_from(start).map_err(|_| VbaError::new(5))? };
    if a.is_empty() || start > total {
        return Ok(Value::Long(0));
    }
    if b.is_empty() {
        return Ok(Value::Long(i32::try_from(start).map_err(|_| VbaError::new(6))?));
    }
    let mut last = 0usize;
    let mut units = 0usize;
    let mut work = MAX_WORK;
    // Include overlapping occurrences, but require the complete match to end before start.
    for (byte, c) in a.char_indices() {
        if units >= start {
            break;
        }
        let tail = a.get(byte..).ok_or_else(|| VbaError::new(5))?;
        if let Some(end) = match_end(tail, &b, text, &mut work)? {
            let matched = tail.get(..end).ok_or_else(|| VbaError::new(5))?;
            if units + matched.encode_utf16().count() <= start {
                last = units + 1;
            }
        }
        units += c.len_utf16();
    }
    Ok(Value::Long(i32::try_from(last).map_err(|_| VbaError::new(6))?))
}

fn replace(args: &[Value], option_text: bool) -> R<Value> {
    let src = string(required(args, 0)?)?;
    let find = string(required(args, 1)?)?;
    let with = string(required(args, 2)?)?;
    let start = number(args, 3, 1)?;
    let limit = number(args, 4, -1)?;
    let text = compare(args, 5, option_text, true)?;
    if start < 1 || limit < -1 {
        return Err(VbaError::new(5));
    }
    check(&src)?;
    check(&find)?;
    check(&with)?;
    let skip = usize::try_from(start - 1).map_err(|_| VbaError::new(5))?;
    if skip >= src.encode_utf16().count() {
        return Ok(Value::str(""));
    }
    let at = boundary(&src, skip)?;
    let tail = src.get(at..).ok_or_else(|| VbaError::new(5))?;
    if find.is_empty() || limit == 0 {
        return Ok(Value::str(tail));
    }
    let mut out = String::new();
    let mut rest = tail;
    let mut changes = 0i32;
    let mut work = MAX_WORK;
    while let Some(c) = rest.chars().next() {
        if limit >= 0 && changes >= limit {
            append(&mut out, rest)?;
            break;
        }
        if let Some(end) = match_end(rest, &find, text, &mut work)? {
            append(&mut out, &with)?;
            rest = rest.get(end..).ok_or_else(|| VbaError::new(5))?;
            changes = changes.checked_add(1).ok_or_else(|| VbaError::new(7))?;
        } else {
            append(&mut out, rest.get(..c.len_utf8()).ok_or_else(|| VbaError::new(5))?)?;
            rest = rest.get(c.len_utf8()..).ok_or_else(|| VbaError::new(5))?;
        }
    }
    Ok(Value::str(out))
}

fn split(args: &[Value], option_text: bool) -> R<Value> {
    let src = string(required(args, 0)?)?;
    let delimiter = argument(args, 1).map(string).transpose()?.unwrap_or_else(|| " ".into());
    let limit = number(args, 2, -1)?;
    let text = compare(args, 3, option_text, true)?;
    if limit < -1 {
        return Err(VbaError::new(5));
    }
    check(&src)?;
    check(&delimiter)?;
    let mut items = Vec::new();
    if !src.is_empty() && limit != 0 {
        let mut begin = 0usize;
        let mut byte = 0usize;
        let mut work = MAX_WORK;
        if !delimiter.is_empty() {
            while let Some(rest) = src.get(byte..).filter(|s| !s.is_empty()) {
                if limit > 0 && items.len() >= usize::try_from(limit - 1).map_err(|_| VbaError::new(5))? {
                    break;
                }
                if let Some(end) = match_end(rest, &delimiter, text, &mut work)? {
                    // Reserve room for the final remainder before growing the result vector.
                    if items.len() >= MAX_PARTS - 1 {
                        return Err(VbaError::new(7));
                    }
                    items.push(Value::str(src.get(begin..byte).ok_or_else(|| VbaError::new(5))?));
                    byte += end;
                    begin = byte;
                } else {
                    byte += rest.chars().next().map(char::len_utf8).unwrap_or(0);
                }
            }
        }
        items.push(Value::str(src.get(begin..).ok_or_else(|| VbaError::new(5))?));
    }
    Ok(Value::Array(Rc::new(RefCell::new(Array::from_vec(items, 0)))))
}

fn filter(args: &[Value], option_text: bool) -> R<Value> {
    let Value::Array(source) = required(args, 0)? else { return Err(VbaError::new(13)) };
    let source = source.try_borrow().map_err(|_| VbaError::new(7))?;
    if source.bounds.len() != 1 {
        return Err(VbaError::new(13));
    }
    if source.data.len() > MAX_PARTS {
        return Err(VbaError::new(7));
    }
    let needle = string(required(args, 1)?)?;
    let include = argument(args, 2).map(Value::to_bool).transpose()?.unwrap_or(true);
    let text = compare(args, 3, option_text, true)?;
    let mut work = MAX_WORK;
    let mut bytes = 0usize;
    let mut result = Vec::new();
    for value in &source.data {
        work = work.checked_sub(1).ok_or_else(|| VbaError::new(7))?;
        let item = string(value)?;
        let mut found = needle.is_empty();
        for (at, _) in item.char_indices() {
            if found {
                break;
            }
            work = work.checked_sub(1).ok_or_else(|| VbaError::new(7))?;
            let tail = item.get(at..).ok_or_else(|| VbaError::new(5))?;
            found = match_end(tail, &needle, text, &mut work)?.is_some();
        }
        if found == include {
            bytes = bytes.checked_add(item.len()).filter(|n| *n <= MAX_BYTES).ok_or_else(|| VbaError::new(7))?;
            result.push(Value::str(item));
        }
    }
    let mut result = Array::from_vec(result, 0);
    result.element = Some("String".into());
    Ok(Value::Array(Rc::new(RefCell::new(result))))
}

pub(super) fn call(name: &str, args: &[Value], option_text: bool) -> Option<R<Value>> {
    let params = parameters(name)?;
    if args.len() > params.len() {
        return Some(Err(VbaError::new(450)));
    }
    Some(match name.to_ascii_lowercase().as_str() {
        "instrrev" => instrrev(args, option_text),
        "replace" => replace(args, option_text),
        "split" => split(args, option_text),
        "filter" => filter(args, option_text),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn s(s: &str) -> Value {
        Value::str(s)
    }
    fn n(n: i32) -> Value {
        Value::Long(n)
    }
    fn invoke(name: &str, args: &[Value], text: bool) -> R<Value> {
        call(name, args, text).unwrap()
    }
    fn parts(value: Value) -> Vec<Value> {
        let Value::Array(array) = value else { panic!("expected array") };
        assert_eq!(array.borrow().bounds, vec![(0, array.borrow().data.len() as i64 - 1)]);
        array.borrow().data.clone()
    }
    #[test]
    fn mid_assignment_caps_replacement_and_handles_fixed_boundaries() {
        assert_eq!(mid_replace("Produto 000", 9, None, "12345").unwrap(), "Produto 123");
        assert_eq!(mid_replace("abcdef", 2, Some(4), "XY").unwrap(), "aXYdef");
        assert_eq!(mid_replace("abcdef", 2, Some(0), "XY").unwrap(), "abcdef");
        assert_eq!(mid_replace("á😀cd", 4, Some(1), "Z").unwrap(), "á😀Zd");
        assert_eq!(mid_replace("a😀b", 2, Some(2), "🌳").unwrap(), "a🌳b");
        for (src, start, len, rhs) in [
            ("abc", 0, None, "x"),
            ("abc", 4, None, ""),
            ("", 1, None, "x"),
            ("abc", 1, Some(-1), "x"),
            ("a😀b", 3, Some(1), "X"),
            ("a😀b", 2, Some(1), "X"),
            ("abc", 1, Some(1), "😀"),
        ] {
            assert_eq!(mid_replace(src, start, len, rhs).unwrap_err().number, 5);
        }
    }
    #[test]
    fn reverse_search_start_overlaps_null_and_utf16_positions() {
        for (args, expected) in [
            (vec![s("ababa"), s("aba")], n(3)),
            (vec![s("ababa"), s("aba"), n(4)], n(1)),
            (vec![s("a😀BcB"), s("b"), n(-1), n(1)], n(6)),
            (vec![s("a😀BcB"), s("b"), n(4), n(1)], n(4)),
            (vec![s("Ab"), s("a")], n(0)),
            (vec![s("Ab"), s("a"), Value::Missing, n(-1)], n(1)),
            (vec![s("abc"), s(""), n(2)], n(2)),
            (vec![s("abc"), s(""), n(4)], n(0)),
            (vec![s(""), s("")], n(0)),
            (vec![Value::Null, s("x")], Value::Null),
            (vec![s("x"), Value::Null], Value::Null),
        ] {
            assert_eq!(invoke("InStrRev", &args, true).unwrap(), expected, "{args:?}");
        }
    }
    #[test]
    fn replace_counts_compares_and_preserves_original_unicode_offsets() {
        for (args, expected) in [
            (vec![s("AaAa"), s("a"), s("x"), n(1), n(2), n(1)], "xxAa"),
            (vec![s("abAB"), s("ab"), s("X"), n(2), n(-1), n(1)], "bX"),
            (vec![s("İA"), s("a"), s("z"), n(1), n(-1), n(1)], "İz"),
            (vec![s("Árvore áRVORE"), s("árvore"), s("Madeira"), n(1), n(-1), n(1)], "Madeira Madeira"),
            (vec![s("a😀B"), s("B"), s("Z"), n(4)], "Z"),
            (vec![s("abc"), s("a"), s("x"), n(2), n(0)], "bc"),
            (vec![s("abc"), s(""), s("x"), n(2)], "bc"),
            (vec![s("abc"), s("a"), s("x"), n(9)], ""),
            (vec![s("AB"), s("a"), s("x")], "xB"),
            (vec![s("AB"), s("a"), s("x"), n(1), n(-1), n(0)], "AB"),
            (vec![s("AB"), s("a"), s("x"), n(1), n(-1), n(-1)], "xB"),
        ] {
            assert_eq!(invoke("Replace", &args, true).unwrap(), s(expected), "{args:?}");
        }
    }
    #[test]
    fn split_limits_empty_elements_and_text_comparison() {
        for (args, expected) in [
            (vec![s("aXbxc"), s("x"), n(-1), n(1)], vec![s("a"), s("b"), s("c")]),
            (vec![s("aXbxc"), s("x"), n(2), n(1)], vec![s("a"), s("bxc")]),
            (vec![s("aXbxc"), s("x"), n(1)], vec![s("aXbxc")]),
            (vec![s("aXbxc"), s("x"), n(0)], vec![]),
            (vec![s(""), s("x")], vec![]),
            (vec![s("abc"), s("")], vec![s("abc")]),
            (vec![s(",a,,"), s(",")], vec![s(""), s("a"), s(""), s("")]),
            (vec![s("İAİa"), s("a"), n(-1), n(1)], vec![s("İ"), s("İ"), s("")]),
        ] {
            assert_eq!(parts(invoke("Split", &args, false).unwrap()), expected, "{args:?}");
        }
    }
    #[test]
    fn intrinsic_validation_never_ignores_invalid_arguments() {
        for (name, args, error) in [
            ("InStrRev", vec![s("a"), s("a"), n(0)], 5),
            ("InStrRev", vec![s("a"), s("a"), n(-2)], 5),
            ("InStrRev", vec![s("a"), s("a"), Value::Null], 94),
            ("Replace", vec![s("a"), s("a"), s("x"), n(0)], 5),
            ("Replace", vec![s("a"), s("a"), s("x"), n(1), n(-2)], 5),
            ("Replace", vec![Value::Null, s("a"), s("x")], 94),
            ("Replace", vec![s("a😀"), s("a"), s("x"), n(3)], 5),
            ("Split", vec![s("a"), s(","), n(-2)], 5),
            ("Split", vec![Value::Null], 94),
            ("Split", vec![], 449),
            ("Split", vec![s("a"), s(","), n(1), n(2)], 5),
            ("Split", vec![s("a"), s(","), n(1), n(0), n(1)], 450),
        ] {
            assert_eq!(invoke(name, &args, false).unwrap_err().number, error, "{name} {args:?}");
        }
    }
    #[test]
    fn resource_limits_fail_instead_of_expanding_unbounded_results() {
        assert_eq!(invoke("Replace", &[s("aa"), s("a"), s(&"x".repeat(MAX_BYTES))], false).unwrap_err().number, 7);
        assert_eq!(invoke("Split", &[s(&",".repeat(MAX_PARTS)), s(",")], false).unwrap_err().number, 7);
        let mut work = 1;
        assert_eq!(match_end("abc", "abc", true, &mut work).unwrap_err().number, 7);
        assert_eq!(mid_replace(&"x".repeat(MAX_BYTES + 1), 1, None, "a").unwrap_err().number, 7);
    }
    #[test]
    fn named_argument_binding_checks_signature_and_duplicates() {
        assert_eq!(
            bind("Replace", vec![s("a"), s("a")], vec![("REPLACE".into(), s("b")), ("Compare".into(), n(1))]).unwrap(),
            vec![s("a"), s("a"), s("b"), Value::Missing, Value::Missing, n(1)]
        );
        assert_eq!(bind("Split", vec![s("x")], vec![("expression".into(), s("x"))]).unwrap_err().number, 450);
        assert_eq!(bind("Split", vec![], vec![("Limit".into(), n(1)), ("limit".into(), n(2))]).unwrap_err().number, 450);
        assert_eq!(bind("Split", vec![], vec![("unknown".into(), n(1))]).unwrap_err().number, 448);
    }
}
