//! A label is an allocation containing ASCII assignments, possibly followed by padding.
//! Keep the original spelling and group order. No decoding or copying of string values.

use super::Error;
use Error::{LimitExceeded, Malformed};

const MAX_LABEL: usize = 16 << 20;
const MAX_FIELDS: usize = 65_536;
const MAX_LIST: usize = 65_536;

/// Only look at the initial assignment. Never search arbitrary file content for LBLSIZE.
pub(super) fn size_prefix(bytes: &[u8]) -> Option<&[u8]> {
    let key = bytes.strip_prefix(b"LBLSIZE")?;
    let equals = key.iter().take(64 - b"LBLSIZE".len()).position(|&b| b != b' ')?;
    key.get(equals..)?.strip_prefix(b"=")
}

pub(super) fn read<'a>(bytes: &'a [u8], fields: &mut Vec<(&'a str, &'a str)>) -> Result<(&'a [u8], &'a [u8]), Error> {
    let size = size_prefix(bytes).ok_or(Malformed("expected LBLSIZE at a label boundary"))?;
    // Only the signature probe stops at byte 64. Never parse a partial length there.
    let (size, _) = size.split_at(size.len().min(MAX_LABEL));
    let start = size.iter().position(|&b| b != b' ').ok_or(Malformed("missing label length"))?;
    let digits = size[start..].split(|&b| b == b' ' || b == 0).next().unwrap_or_default();
    let len = str::from_utf8(digits).ok().and_then(|n| n.parse::<usize>().ok()).ok_or(Malformed("invalid LBLSIZE"))?;
    if len > MAX_LABEL {
        return Err(LimitExceeded("label exceeds 16 MiB"));
    }
    let (raw, rest) = bytes.split_at_checked(len).ok_or(Malformed("truncated label"))?;
    let content = raw.split(|&byte| byte == 0).next().unwrap_or_default();
    if !content.is_ascii() {
        return Err(Malformed("non-ASCII label text"));
    }
    let text = str::from_utf8(content).map_err(|_| Malformed("invalid label text"))?;
    let ((key, value), mut tail) = assignment(text)?;
    if key != "LBLSIZE" || value.parse::<usize>() != Ok(len) {
        return Err(Malformed("invalid label length field"));
    }
    // The continuation's LBLSIZE describes only that allocation and does not start a new group.
    if fields.is_empty() {
        fields.push((key, value));
    }
    while !tail.is_empty() {
        let ((key, value), rest) = assignment(tail)?;
        if key == "LBLSIZE" {
            return Err(Malformed("duplicate LBLSIZE"));
        }
        if fields.len() >= MAX_FIELDS {
            return Err(LimitExceeded("too many label fields"));
        }
        fields.push((key, value));
        tail = rest;
    }
    Ok((raw, rest))
}

fn assignment(text: &str) -> Result<((&str, &str), &str), Error> {
    let (key, rest) = text.split_once('=').ok_or(Malformed("missing '=' in label"))?;
    let key = key.trim_end_matches(' ');
    if key.is_empty() || key.len() > 32 || !key.bytes().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_') {
        return Err(Malformed("invalid keyword"));
    }
    let start = rest.trim_start_matches(' ');
    let group = matches!(key, "TASK" | "PROPERTY");
    let end = if let Some(list) = start.strip_prefix('(').filter(|_| !group) {
        list_end(list)?
    } else {
        let (kind, end) = scalar(start)?;
        if group && kind != Kind::String {
            return Err(Malformed("expected a property or task name"));
        }
        end
    };
    if !end.is_empty() && !end.starts_with(' ') {
        return Err(Malformed("missing space after label value"));
    }
    let value = &start[..start.len() - end.len()];
    Ok(((key, value), end.trim_start_matches(' ')))
}

#[derive(PartialEq, Eq)]
enum Kind {
    String,
    Integer,
    Real,
}

fn list_end(mut rest: &str) -> Result<&str, Error> {
    let mut kind = None;
    for _ in 0..MAX_LIST {
        let (item, after) = scalar(rest.trim_start_matches(' '))?;
        if kind.as_ref().is_some_and(|previous| previous != &item) {
            return Err(Malformed("mixed types in label list"));
        }
        kind = Some(item);
        let after = after.trim_start_matches(' ');
        if let Some(end) = after.strip_prefix(')') {
            return Ok(end);
        }
        rest = after.strip_prefix(',').ok_or(Malformed("invalid list separator"))?;
    }
    Err(LimitExceeded("too many label list items"))
}

fn scalar(start: &str) -> Result<(Kind, &str), Error> {
    if let Some(mut rest) = start.strip_prefix('\'') {
        while let Some((_, tail)) = rest.split_once('\'') {
            // A doubled apostrophe stands for a literal apostrophe inside a string.
            let Some(more) = tail.strip_prefix('\'') else {
                return Ok((Kind::String, tail));
            };
            rest = more;
        }
        return Err(Malformed("unterminated label string"));
    }
    let (token, rest) = start.split_at(start.find([' ', ',', ')']).unwrap_or(start.len()));
    if token.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        && token.bytes().any(|c| c.is_ascii_alphabetic() && !matches!(c, b'E' | b'e' | b'D' | b'd'))
    {
        return Ok((Kind::String, rest));
    }
    let mantissa = token.strip_prefix(['+', '-']).unwrap_or(token);
    let (decimal, exponent) = match mantissa.split_once(['E', 'e', 'D', 'd']) {
        Some((decimal, exp)) => {
            let exp = exp.strip_prefix(['+', '-']).unwrap_or(exp);
            if exp.is_empty() || !exp.bytes().all(|c| c.is_ascii_digit()) {
                return Err(Malformed("invalid exponent"));
            }
            (decimal, true)
        }
        None => (mantissa, false),
    };
    let (left, right) = decimal.split_once('.').unwrap_or((decimal, ""));
    if (left.is_empty() && right.is_empty()) || !left.bytes().chain(right.bytes()).all(|c| c.is_ascii_digit()) {
        return Err(Malformed("invalid label value"));
    }
    let kind = if exponent || decimal.contains('.') { Kind::Real } else { Kind::Integer };
    Ok((kind, rest))
}
