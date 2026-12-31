//! Character references (`&amp;`, `&#233;`, `&#xE9;`) and escaping.

mod names;

use names::{BARE_NAMES, NAMED};

type EntityChars = (char, Option<char>);

/// What a numeric reference to 0x80–0x9F means (HTML Living Standard §13.2.5.80: the
/// Windows-1252 characters, by long tradition).
const C1: [u32; 32] = [
    0x20AC, 0x81, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039, 0x0152, 0x8D, 0x017D, 0x8F, 0x90, 0x2018, 0x2019,
    0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0x9D, 0x017E, 0x0178,
];

/// Longest entity name looked at.
const MAX_NAME: usize = 32;

// Each byte read while finding and reading character references on this thread.
#[cfg(test)]
std::thread_local! {
    static REFERENCE_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Counts `n` bytes read while finding and reading references (tests check that they stay linear).
fn reference_reads(n: usize) {
    #[cfg(test)]
    REFERENCE_READS.with(|reads| reads.set(reads.get().saturating_add(n)));
    #[cfg(not(test))]
    let _ = n;
}

/// Text as HTML, for content and for attribute values in either kind of quote: `&`, `<`, `>`,
/// `"` and `'` become character references.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len().saturating_add(text.len() / 8));
    push_escaped(&mut out, text, true);
    out
}

/// [`escape`] that leaves `'` as it is: for content and for attribute values in double quotes.
pub fn escape_dq(text: &str) -> String {
    let mut out = String::with_capacity(text.len().saturating_add(text.len() / 8));
    push_escaped(&mut out, text, false);
    out
}

fn push_escaped(out: &mut String, text: &str, apos: bool) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' if apos => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
}

/// The single character an entity body names (what stands between `&` and `;`).
/// Use [`decode_entity_text`] for references that name two characters.
pub fn decode_entity(body: &str) -> Option<char> {
    let (first, second) = entity_body(body)?;
    second.is_none().then_some(first)
}

/// The text an entity body names, including both characters in a two-character reference.
pub fn decode_entity_text(body: &str) -> Option<String> {
    let (first, second) = entity_body(body)?;
    Some(std::iter::once(first).chain(second).collect())
}

fn entity_body(body: &str) -> Option<EntityChars> {
    if body.starts_with('#') { read_reference(body, false).filter(|(_, used)| *used == body.len()).map(|(chars, _)| chars) } else { named(body) }
}

/// HTML character references in text decoded: named, decimal and hex.
/// Anything that is no reference stays as it is. A legacy name decodes without its `;`
/// (`&copy 2024`), as in browsers.
pub fn unescape(text: &str) -> String {
    unescape_in(text, false)
}

/// [`unescape`] for an attribute value: a legacy name without its `;` stays text when a letter,
/// a digit or `=` follows, so `?a=1&copy=2` is a query string and not a copyright sign.
pub fn unescape_attr(text: &str) -> String {
    unescape_in(text, true)
}

fn unescape_in(text: &str, attr: bool) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find('&') {
        reference_reads(i + 1);
        out.push_str(rest.get(..i).unwrap_or(""));
        let after = rest.get(i + 1..).unwrap_or("");
        match read_reference(after, attr) {
            Some(((first, second), used)) => {
                out.push(first);
                out.extend(second);
                rest = after.get(used..).unwrap_or("");
            }
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// The single character a reference names and the bytes it takes, given the text after its `&`
/// (`attr`: inside an attribute value, see [`unescape_attr`]). At most `MAX_NAME` bytes are
/// looked at for a name, so a text of stray `&`s is read in linear time.
pub fn reference(s: &str, attr: bool) -> Option<(char, usize)> {
    let ((first, second), used) = read_reference(s, attr)?;
    second.is_none().then_some((first, used))
}

fn read_reference(s: &str, attr: bool) -> Option<(EntityChars, usize)> {
    if let Some(num) = s.strip_prefix('#') {
        let (digits, radix, skip) = match num.strip_prefix(['x', 'X']) {
            Some(hex) => (hex, 16, 2),
            None => (num, 10, 1),
        };
        reference_reads(skip);
        let len = digits.bytes().inspect(|_| reference_reads(1)).take_while(|b| char::from(*b).is_digit(radix)).count();
        if len == 0 {
            return None;
        }
        // Too many digits is not a character; neither is 0, a surrogate, or anything past U+10FFFF.
        let mut code: u32 = 0;
        for d in digits.bytes().take(len) {
            let d = char::from(d).to_digit(radix).unwrap_or(0);
            code = code.checked_mul(radix).and_then(|c| c.checked_add(d)).unwrap_or(u32::MAX);
        }
        let semicolon = usize::from(digits.as_bytes().get(len) == Some(&b';'));
        return Some(((numeric(code), None), skip + len + semicolon));
    }
    let len = s.bytes().take(MAX_NAME).inspect(|_| reference_reads(1)).take_while(u8::is_ascii_alphanumeric).count();
    if s.as_bytes().get(len) == Some(&b';')
        && let Some(c) = s.get(..len).and_then(named)
    {
        return Some((c, len + 1));
    }
    // Without its `;`: the longest legacy name (2 to 6 letters) the text starts with.
    let len = (2..=len.min(6)).rev().find(|&l| s.get(..l).is_some_and(|p| BARE_NAMES.binary_search(&p).is_ok()))?;
    if attr && s.as_bytes().get(len).is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'=') {
        return None;
    }
    s.get(..len).and_then(named).map(|c| (c, len))
}

fn numeric(code: u32) -> char {
    let code = match code {
        0x80..=0x9F => C1.get((code - 0x80) as usize).copied().unwrap_or(code),
        c => c,
    };
    match char::from_u32(code) {
        Some('\0') | None => char::REPLACEMENT_CHARACTER,
        Some(c) => c,
    }
}

fn named(name: &str) -> Option<EntityChars> {
    // Older documents can contain these spellings from the previous decoder.
    let legacy = match name {
        "APOS" => '\'',
        "CENT" => '\u{a2}',
        "EURO" => '\u{20ac}',
        "NBSP" => '\u{a0}',
        "POUND" => '\u{a3}',
        "YEN" => '\u{a5}',
        _ => {
            let at = NAMED.binary_search_by_key(&name, |&(key, _, _)| key).ok()?;
            let &(_, first, second) = NAMED.get(at)?;
            return Some((first, second));
        }
    };
    Some((legacy, None))
}

#[cfg(test)]
mod tests;
