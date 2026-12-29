//! Cross-check the VICAR2 header embedded in some PDS camera products.
//! Read system items separately from property groups. In particular BINTFMT
//! describes binary labels, while INTFMT describes the image samples.

use crate::CodecError;
use std::collections::BTreeMap;

fn invalid() -> CodecError {
    CodecError::InvalidImage("PDS: invalid or contradictory VICAR camera header".into())
}

// One VICAR item. Quoted strings (including doubled quotes) and parenthesized
// lists can contain whitespace and text that looks like another assignment.
fn item(input: &str) -> Result<(&str, &str, &str), CodecError> {
    let (name, tail) = input.split_once('=').ok_or_else(invalid)?;
    let name = name.trim_end();
    if name.is_empty() || name.len() > 64 || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return Err(invalid());
    }
    let tail = tail.trim_start();
    let mut quoted = false;
    let mut depth = 0;
    let mut end = tail.len();
    for (i, b) in tail.bytes().enumerate() {
        match b {
            b'\'' => quoted = !quoted,
            _ if quoted => (),
            b'(' => depth += 1,
            b')' if depth > 0 => depth -= 1,
            b')' | b'=' => return Err(invalid()),
            _ if depth == 0 && b.is_ascii_whitespace() => {
                end = i;
                break;
            }
            _ => (),
        }
    }
    if quoted || depth != 0 || end == 0 {
        return Err(invalid());
    }
    let value = &tail[..end];
    let value = value.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')).unwrap_or(value);
    Ok((name, value, tail[end..].trim_start()))
}

pub(crate) struct CameraHeader<'a> {
    pub(crate) eol: Option<u64>,
    history: &'a str,
}

impl<'a> CameraHeader<'a> {
    /// Find an exact, unambiguous field in the task history only.
    pub(crate) fn history_item(&self, key: &str) -> Result<Option<&'a str>, CodecError> {
        let mut rest = self.history;
        let mut found = None;
        while !rest.is_empty() {
            let (name, value, tail) = item(rest)?;
            if name == "PROPERTY" || (name == key && found.replace(value).is_some()) {
                return Err(invalid());
            }
            rest = tail;
        }
        Ok(found)
    }
}

/// Check band-sequential camera data, including any line prefix and binary header records.
/// The expected order is
/// absent for unsigned bytes, which do not depend on integer byte order.
pub(crate) fn check<'a>(
    header: &'a [u8],
    width: u32,
    height: u32,
    bands: u32,
    order: Option<&str>,
    product: Option<&str>,
    binary: (u32, u32),
) -> Result<CameraHeader<'a>, CodecError> {
    if header.len() > 1 << 20 || !header.starts_with(b"LBLSIZE") {
        return Err(invalid());
    }
    let end = header.iter().position(|b| *b == 0).unwrap_or(header.len());
    if !header[end..].iter().all(|b| *b == 0 || b.is_ascii_whitespace()) {
        return Err(invalid());
    }
    let mut text = std::str::from_utf8(&header[..end]).map_err(|_| invalid())?;
    let mut system = BTreeMap::new();
    let mut history = "";
    let mut group = None;
    let mut id = None;
    while !text.is_empty() {
        let (name, value, rest) = item(text)?;
        text = rest;
        match name {
            "TASK" => {
                history = rest;
                break;
            }
            "PROPERTY" => group = Some(value),
            "PRODUCT_ID" if group == Some("IDENTIFICATION") => {
                if id.replace(value).is_some() {
                    return Err(invalid());
                }
            }
            _ if group.is_none() && (system.len() >= 128 || system.insert(name, value).is_some()) => return Err(invalid()),
            _ => (),
        }
    }
    let get = |key: &str| system.get(key).copied();
    let number = |key: &str| get(key).and_then(|s| s.parse::<u64>().ok());
    if number("LBLSIZE") != Some(header.len() as u64)
        || get("TYPE") != Some("IMAGE")
        || get("ORG") != Some("BSQ")
        || !matches!(get("COMPRESS"), None | Some("NONE"))
        || number("RECSIZE") != Some(u64::from(binary.0) + u64::from(width) * if order.is_some() { 2 } else { 1 })
        || get("FORMAT") != Some(if order.is_some() { "HALF" } else { "BYTE" })
        || order.is_some_and(|s| get("INTFMT").unwrap_or("LOW") != s)
        || product.is_some_and(|expected| id != Some(expected))
    {
        return Err(invalid());
    }
    for (key, length) in [("NS", width), ("NL", height), ("NB", bands)] {
        if number(key) != Some(u64::from(length)) {
            return Err(invalid());
        }
    }
    for (key, length) in [("N1", width), ("N2", height), ("N3", bands)] {
        if get(key).is_some() && number(key) != Some(u64::from(length)) {
            return Err(invalid());
        }
    }
    for (key, expected) in [("NBB", binary.0), ("NLB", binary.1)] {
        if (expected != 0 || get(key).is_some()) && number(key) != Some(u64::from(expected)) {
            return Err(invalid());
        }
    }
    Ok(CameraHeader { eol: number("EOL"), history })
}
