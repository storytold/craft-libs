//! File-name templates: a template of `{…}` tokens and typed text, expanded for one file into a
//! name that every file system can hold. From LightCraft (batch rename, import and export naming).
//!
//! Tokens: `{name}` (the original name without its extension), `{num}` (the number at the end of
//! the name: `IMG_0042` → `0042`), `{seq}` / `{seq:3}` (sequence number, zero-padded to 3 digits),
//! `{date}` / `{date:%Y%m%d}` (the date; `%Y %y %m %B %b %d %H %M %S`), `{folder}` (the original's
//! folder name), `{camera}`, `{lens}`, `{iso}`, `{rating}`, `{title}`, `{creator}`, `{ext}`
//! (extension, without the dot). Unknown tokens stay as typed. Characters that aren't allowed in
//! file names become `-`. The original extension is always kept. A name too long for a file system
//! gets shorter values from the file; typed text and numbers stay.
//!
//! The values come from a [`NameInput`]; which date, folder or metadata an app fills in is the
//! app's choice.

use limit::NameLimit;
use serde::Serialize;

mod limit;
mod parts;
pub use parts::{
    DateOrder, MAX_SERIAL_DIGITS, NameCase, NamePart, begin_number_text, example_name, name_from_parts, names_from_parts, next_begin_number,
    serial_width,
};

/// The English month names `%B` / `%b` give, the same in every interface language so folder names
/// stay put.
const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

/// What a template is expanded from: one file's name and metadata. Empty strings (and `None`) are
/// missing values; their tokens expand to nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct NameInput {
    /// The original file name with its extension (`IMG_0042.CR3`).
    pub file_name: String,
    /// The name of the folder the original is in (`{folder}`).
    pub folder: String,
    /// The local date and time as ISO 8601 (`2026-01-14T05:58:48`), for `{date}`.
    pub date: String,
    pub camera: String,
    pub lens: String,
    pub iso: Option<u32>,
    /// Star rating, 0–5.
    pub rating: u8,
    pub title: String,
    pub creator: String,
}

impl NameInput {
    /// An input with only the file name set.
    pub fn new(file_name: impl Into<String>) -> Self {
        Self { file_name: file_name.into(), ..Self::default() }
    }

    /// A fixed input the help's examples are computed from (`IMG_0042.CR3`, 14 Jan 2026 05:58:48).
    pub fn sample() -> Self {
        Self {
            file_name: "IMG_0042.CR3".into(),
            folder: "DCIM".into(),
            date: "2026-01-14T05:58:48".into(),
            camera: "Canon EOS R5".into(),
            lens: "RF24-70mm F2.8".into(),
            iso: Some(400),
            rating: 4,
            title: "Harbour".into(),
            creator: "Ann Lee".into(),
        }
    }
}

/// `name` split at its last dot into stem and extension; a name with no dot, or only a leading
/// one (`.profile`), has no extension.
pub fn split_ext(name: &str) -> (&str, &str) {
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem, ext),
        _ => (name, ""),
    }
}

/// `s` with the characters a file name can't hold (Windows-reserved and control characters)
/// replaced by `-`; nothing is trimmed, so dots and spaces stay.
pub fn replace_reserved(s: &str) -> String {
    s.chars().map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() { '-' } else { c }).collect()
}

/// Whether Windows takes `base` (a name up to its first dot) for a device: `CON`, `PRN`, `AUX`,
/// `NUL`, `COM0`–`COM9`, `LPT0`–`LPT9` (also with a superscript 1, 2 or 3), in any case and with
/// trailing spaces.
fn is_device_name(base: &str) -> bool {
    let b = base.trim_end().to_ascii_uppercase();
    if matches!(b.as_str(), "CON" | "PRN" | "AUX" | "NUL") {
        return true;
    }
    match b.strip_prefix("COM").or_else(|| b.strip_prefix("LPT")) {
        Some(n) => matches!(n, "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "\u{b9}" | "\u{b2}" | "\u{b3}"),
        None => false,
    }
}

/// `s` made a safe name: reserved characters replaced, dots and whitespace trimmed at both ends,
/// and a Windows device name (`CON`, `con.backup`, `LPT1`) given a `-` after its device part so it
/// stays an ordinary file.
fn sanitize(s: &str) -> String {
    let mut out = replace_reserved(s).trim_matches(|c: char| c == '.' || c.is_whitespace()).to_string();
    let base_len = out.find('.').unwrap_or(out.len());
    if is_device_name(&out[..base_len]) {
        out.insert(out[..base_len].trim_end().len(), '-');
    }
    out
}

/// `%Y%m%d`-style formatting of an ISO local time. `%B` / `%b` are the English month name
/// (`January` / `Jan`), the same in every interface language so folder names stay put; a month
/// that doesn't parse gives nothing.
pub fn format_date(iso: &str, fmt: &str) -> String {
    let part = |a: usize, b: usize| iso.get(a..b).unwrap_or("00").to_string();
    let month = iso.get(5..7).and_then(|m| m.parse::<usize>().ok()).and_then(|m| m.checked_sub(1)).and_then(|i| MONTHS.get(i)).copied().unwrap_or("");
    let mut out = String::new();
    let mut it = fmt.chars();
    while let Some(c) = it.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('Y') => out.push_str(&part(0, 4)),
            Some('y') => out.push_str(&part(2, 4)),
            Some('m') => out.push_str(&part(5, 7)),
            Some('B') => out.push_str(month),
            Some('b') => out.push_str(month.get(..3).unwrap_or(month)),
            Some('d') => out.push_str(&part(8, 10)),
            Some('H') => out.push_str(&part(11, 13)),
            Some('M') => out.push_str(&part(14, 16)),
            Some('S') => out.push_str(&part(17, 19)),
            Some('%') => out.push('%'),
            Some(o) => {
                out.push('%');
                out.push(o);
            }
            None => out.push('%'),
        }
    }
    out
}

/// One template token, for help texts and tag pickers. [`TOKENS`] is the single list every UI and
/// command description shows; a test checks that [`expand_tokens`] knows each of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct TokenHelp {
    /// The token as typed, e.g. `{seq:3}`.
    pub tag: &'static str,
    /// Other spellings with the same meaning.
    pub aliases: &'static [&'static str],
    pub meaning: &'static str,
}

/// Every template token, in the order the help shows them.
pub const TOKENS: &[TokenHelp] = &[
    TokenHelp { tag: "{name}", aliases: &["{filename}"], meaning: "Original file name without its extension" },
    TokenHelp { tag: "{num}", aliases: &[], meaning: "The number at the end of the original name (IMG_0042 → 0042)" },
    TokenHelp { tag: "{seq}", aliases: &["{n}"], meaning: "Sequence number, counting from the start number" },
    TokenHelp { tag: "{seq:3}", aliases: &["{n:3}"], meaning: "Sequence number zero-padded to N digits (1–9)" },
    TokenHelp { tag: "{date}", aliases: &[], meaning: "Capture date as YYYYMMDD" },
    TokenHelp { tag: "{date:%Y%m%d_%H%M%S}", aliases: &[], meaning: "Capture date and time in your own format (directives below)" },
    TokenHelp { tag: "{folder}", aliases: &[], meaning: "Name of the folder the original is in" },
    TokenHelp { tag: "{camera}", aliases: &[], meaning: "Camera make and model" },
    TokenHelp { tag: "{lens}", aliases: &[], meaning: "Lens" },
    TokenHelp { tag: "{iso}", aliases: &[], meaning: "ISO speed" },
    TokenHelp { tag: "{rating}", aliases: &[], meaning: "Star rating (0–5)" },
    TokenHelp { tag: "{title}", aliases: &[], meaning: "Title metadata" },
    TokenHelp { tag: "{creator}", aliases: &[], meaning: "Creator metadata" },
    TokenHelp { tag: "{ext}", aliases: &[], meaning: "Original extension without the dot" },
];

/// The `%` directives of `{date:…}`.
pub const DATE_DIRECTIVES: &[(&str, &str)] = &[
    ("%Y", "year, 4 digits"),
    ("%y", "year, 2 digits"),
    ("%m", "month 01–12"),
    ("%B", "month name (January)"),
    ("%b", "short month name (Jan)"),
    ("%d", "day 01–31"),
    ("%H", "hour 00–23"),
    ("%M", "minute"),
    ("%S", "second"),
    ("%%", "a literal %"),
];

/// The tokens as one line (`{name} {num} {seq} …`), for compact hints.
pub fn token_summary() -> String {
    TOKENS.iter().map(|t| t.tag).collect::<Vec<_>>().join(" ")
}

/// The token as expanded for [`NameInput::sample`] (sequence number 1), for the help's example column.
pub fn token_example(tag: &str) -> String {
    expand_tokens(tag, &NameInput::sample(), 1, 1)
}

/// Why a folder template (`{date:%Y}/{date:%Y%m%d}`) can't be used, if it can't: it must be
/// relative (no leading `/` or `\`, drive letter or `~`) and have no `.` / `..` levels.
pub fn folder_template_error(template: &str) -> Option<String> {
    let t = template.trim();
    if t.is_empty() {
        return Some("the folder template is empty".into());
    }
    let b = t.as_bytes();
    if t.starts_with(['/', '\\', '~']) || (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':') {
        return Some("the folder template must be relative to the destination (no leading /, \\, ~ or drive)".into());
    }
    if t.split(['/', '\\']).any(|s| matches!(s.trim(), "." | "..")) {
        return Some("the folder template may not contain . or .. folders".into());
    }
    None
}

/// The folders (relative to the destination) a folder template gives `input`: the template's own
/// `/` (or `\`) separate levels; each level's tokens are expanded and the result made a safe folder
/// name — a value can never add a level or climb out (`/`, `\`, `:`… become `-`, leading and
/// trailing dots are dropped). A level that comes out empty (missing metadata) is `unknown`; empty
/// levels in the template (`a//b`) are skipped. Check [`folder_template_error`] first; levels it
/// rejects are skipped. A level too long for a file system is cut as [`expand`] cuts names.
pub fn expand_folder(template: &str, input: &NameInput, seq: usize) -> Vec<String> {
    template
        .split(['/', '\\'])
        .map(str::trim)
        .filter(|s| !s.is_empty() && !matches!(*s, "." | ".."))
        .map(|s| {
            let limit = NameLimit::beside(&input.folder);
            let v = limit.fit("", |max| expand_within(s, input, seq, limit, max));
            if v.is_empty() { "unknown".to_string() } else { v }
        })
        .collect()
}

/// The `{…}` tags in `template` that aren't tokens (they stay as typed), for a warning.
pub fn unknown_tokens(template: &str) -> Vec<String> {
    let input = NameInput::sample();
    let mut out = Vec::new();
    let mut rest = template;
    while let Some(i) = rest.find('{') {
        let Some(j) = rest[i..].find('}') else { break };
        let tag = &rest[i..i + j + 1];
        if expand_tokens(tag, &input, 1, 1) == tag && !out.iter().any(|t| t == tag) {
            out.push(tag.to_string());
        }
        rest = &rest[i + j + 1..];
    }
    out
}

/// Expand `template` for `input` (sequence number `seq`) into a file name with `input`'s
/// extension. A template that comes out empty keeps the original name (`photo` if that is empty
/// too). In a name too long for a file system, the longest values taken from the file are cut to
/// fit; typed text, numbers and dates stay. Typed text too long alone is cut with all that follows
/// it, so files that differ only in a number there get the same name.
pub fn expand(template: &str, input: &NameInput, seq: usize) -> String {
    let (stem, ext) = split_ext(&input.file_name);
    let limit = NameLimit::beside(&input.file_name);
    let stem_out = file_stem(stem, limit, ext, |max| expand_within(template, input, seq, limit, max));
    if ext.is_empty() { stem_out } else { format!("{stem_out}.{ext}") }
}

/// The name `build` makes (see [`NameLimit::fit`]), `stem` if that is empty and `photo` if
/// both are.
fn file_stem(stem: &str, limit: NameLimit, ext: &str, build: impl Fn(usize) -> String) -> String {
    let mut out = limit.fit(ext, build);
    if out.is_empty() {
        out = limit.fit(ext, |max| limit.cut(stem, max).to_string());
    }
    if out.is_empty() { "photo".into() } else { out }
}

/// [`expand_tokens`] with the texts taken from the file cut to `max`.
fn expand_within(template: &str, input: &NameInput, seq: usize, limit: NameLimit, max: usize) -> String {
    expand_tokens_with(template, input, seq, 1, &|name, _, _| {
        let value = match name {
            "name" | "filename" => split_ext(&input.file_name).0,
            "folder" => &input.folder,
            "camera" => &input.camera,
            "lens" => &input.lens,
            "title" => &input.title,
            "creator" => &input.creator,
            _ => return None,
        };
        Some(limit.cut(value, max).to_string())
    })
}

/// Most bytes one expansion yields (far above any file name or overlay line). A token repeated many times
/// with a long metadata value would otherwise multiply into gigabytes; the result is cut at this size.
pub const MAX_EXPANDED_BYTES: usize = 1 << 20;

/// `s` appended to `out`, cut at a character boundary where `out` would pass [`MAX_EXPANDED_BYTES`].
/// `false` when it was cut: the expansion is full and stops.
fn push_capped(out: &mut String, s: &str) -> bool {
    let room = MAX_EXPANDED_BYTES.saturating_sub(out.len());
    let mut n = s.len().min(room);
    while !s.is_char_boundary(n) {
        n -= 1;
    }
    out.push_str(&s[..n]);
    n == s.len()
}

/// The template's tokens replaced for `input` (no extension added, nothing sanitized). A bare
/// `{seq}` is zero-padded to `seq_width` digits.
pub fn expand_tokens(template: &str, input: &NameInput, seq: usize, seq_width: usize) -> String {
    expand_tokens_with(template, input, seq, seq_width, &|_, _, _| None)
}

/// More tokens for [`expand_tokens_with`]: `(name, arg, tag)` → the value, `None` for a token it
/// doesn't know.
pub type ExtraTokens<'a> = dyn Fn(&str, Option<&str>, &str) -> Option<String> + 'a;

/// [`expand_tokens`] with more tokens: `extra(name, arg, tag)` (the name lower-cased, the text
/// after `:`, the whole tag without braces) answers a token first; `None` leaves it to the file-name
/// tokens (and an unknown one stays as typed). LightCraft's slideshow text overlays add their tokens
/// this way.
pub fn expand_tokens_with(template: &str, input: &NameInput, seq: usize, seq_width: usize, extra: &ExtraTokens<'_>) -> String {
    let (stem, ext) = split_ext(&input.file_name);
    let mut out = String::new();
    let mut rest = template;
    while let Some(i) = rest.find('{') {
        if out.len() >= MAX_EXPANDED_BYTES || !push_capped(&mut out, &rest[..i]) {
            return out;
        }
        let Some(j) = rest[i..].find('}') else {
            push_capped(&mut out, &rest[i..]);
            return out;
        };
        let tok = &rest[i + 1..i + j];
        let (name, arg) = tok.split_once(':').map(|(a, b)| (a, Some(b))).unwrap_or((tok, None));
        let lower = name.trim().to_ascii_lowercase();
        let v = match extra(&lower, arg, tok) {
            Some(v) => v,
            None => match lower.as_str() {
                "name" | "filename" => stem.to_string(),
                "num" => {
                    let digits = stem.chars().rev().take_while(char::is_ascii_digit).count();
                    stem[stem.len() - digits..].to_string()
                }
                "seq" | "n" => {
                    let w: usize = arg.and_then(|a| a.parse().ok()).unwrap_or(seq_width).min(9);
                    format!("{seq:0w$}")
                }
                "date" if input.date.is_empty() => String::new(),
                "date" => format_date(&input.date, arg.unwrap_or("%Y%m%d")),
                "folder" => input.folder.clone(),
                "camera" => input.camera.clone(),
                "lens" => input.lens.clone(),
                "iso" => input.iso.map(|v| v.to_string()).unwrap_or_default(),
                "rating" => input.rating.to_string(),
                "title" => input.title.clone(),
                "creator" => input.creator.clone(),
                "ext" => ext.to_string(),
                _ => format!("{{{tok}}}"),
            },
        };
        if !push_capped(&mut out, &v) {
            return out;
        }
        rest = &rest[i + j + 1..];
    }
    push_capped(&mut out, rest);
    out
}
