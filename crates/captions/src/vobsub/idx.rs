//! The `.idx` half of a VobSub pair: a text index of the `.sub` file.
//!
//! Lines are `key: value`; `#` starts a comment. `size` is the frame the pictures are placed on,
//! `palette` the sixteen colours the units' colour entries name (as `rrggbb` hex), `id` opens a
//! language stream (`id: en, index: 0`) and each `timestamp` line (`HH:MM:SS:mmm, filepos:` and
//! a hex byte offset) gives the time of one unit of that stream and the position of its pack in
//! the `.sub` file.

use super::{Error, Result};
use crate::bitmap::warn;
use crate::time::{TICKS_PER_SECOND, Tick};

/// The first line of a `.idx` file, which readers check.
pub(crate) const SIGNATURE: &str = "# VobSub index file, v7 (do not modify this line!)";

/// The most entries read from one `.idx` file; the reader stops there with a warning.
const MAX_ENTRIES: usize = crate::MAX_CUES;

/// A parsed `.idx` file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Idx {
    /// The frame the pictures are placed on (`size`).
    pub width: u16,
    pub height: u16,
    /// The sixteen colours (`palette`), as red, green, blue.
    pub palette: [[u8; 3]; 16],
    /// The language streams, one per stream number, in the order of their first `id` lines.
    pub streams: Vec<IdxStream>,
    /// Lines that were skipped or settings that were not applied.
    pub warnings: Vec<String>,
}

/// One language stream of a `.idx` file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IdxStream {
    /// The language code of the `id` line (`en`), or empty (written as `--`).
    pub language: String,
    /// The subpicture stream number in the `.sub` file (`index`), 0 to 31.
    pub index: u8,
    pub entries: Vec<IdxEntry>,
}

/// One unit of a stream: its time and the position of its pack in the `.sub` file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IdxEntry {
    pub time: Tick,
    pub filepos: u64,
}

/// Parses a `.idx` file. Unknown settings (scaling, alignment, fading and the like, which are a
/// player's display preferences) are ignored; a `time offset` or `delay` that is not zero is not
/// applied, nor is an `org` (picture origin) other than `0, 0`; each is noted in
/// [`Idx::warnings`]. There is one stream per stream number: an `id` line for a number that
/// already has one continues that stream (its language stays the first line's), with a warning.
pub fn parse_idx(bytes: &[u8]) -> Result<Idx> {
    if bytes.len() > crate::MAX_INPUT {
        return Err(Error::TooLarge("index file"));
    }
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim_start_matches('\u{feff}');
    if !text.trim_start().starts_with("# VobSub index file") {
        return Err(Error::Invalid("index file signature"));
    }
    let mut idx = Idx::default();
    let mut has_size = false;
    let mut entries = 0usize;
    // The stream the `timestamp` lines belong to: the one the last `id` line named.
    let mut current: Option<usize> = None;
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            warn(&mut idx.warnings, || format!("line {}: skipped", n + 1));
            continue;
        };
        let value = value.trim();
        match key.trim().to_ascii_lowercase().as_str() {
            "size" => {
                let size = value.split_once('x').and_then(|(w, h)| Some((w.trim().parse().ok()?, h.trim().parse().ok()?)));
                let Some((w, h)) = size else { return Err(syntax(n, "size is not WIDTHxHEIGHT")) };
                (idx.width, idx.height, has_size) = (w, h, true);
            }
            "palette" => {
                let mut colors = value.split(',').map(str::trim);
                let mut count = 0;
                for (slot, color) in idx.palette.iter_mut().zip(colors.by_ref()) {
                    let Some(rgb) = parse_color(color) else { return Err(syntax(n, "palette colour is not rrggbb hex")) };
                    *slot = rgb;
                    count += 1;
                }
                if count < 16 || colors.next().is_some() {
                    warn(&mut idx.warnings, || format!("line {}: the palette does not have 16 colours", n + 1));
                }
            }
            "id" => {
                let language = value.split(',').next().unwrap_or("").trim();
                let language = if language == "--" { String::new() } else { language.to_owned() };
                let index = value
                    .split(',')
                    .filter_map(|part| part.trim().strip_prefix("index:"))
                    .find_map(|v| v.trim().parse::<u8>().ok())
                    .filter(|&i| i < 32);
                let Some(index) = index else { return Err(syntax(n, "id without an index from 0 to 31")) };
                if let Some(i) = idx.streams.iter().position(|s| s.index == index) {
                    warn(&mut idx.warnings, || format!("line {}: stream {index} was declared before; its timestamps continue it", n + 1));
                    current = Some(i);
                } else {
                    current = Some(idx.streams.len());
                    idx.streams.push(IdxStream { language, index, entries: Vec::new() });
                }
            }
            "timestamp" => {
                let Some(stream) = current.and_then(|i| idx.streams.get_mut(i)) else {
                    warn(&mut idx.warnings, || format!("line {}: a timestamp before any id line was skipped", n + 1));
                    continue;
                };
                if entries == MAX_ENTRIES {
                    warn(&mut idx.warnings, || format!("more than {MAX_ENTRIES} entries: the rest were skipped"));
                    break;
                }
                let Some(entry) = parse_entry(value) else { return Err(syntax(n, "timestamp is not HH:MM:SS:mmm, filepos: hex")) };
                entries += 1;
                stream.entries.push(entry);
            }
            "time offset" | "delay" | "org" => {
                let zero = value.chars().all(|c| matches!(c, '0' | ':' | ',' | ' ' | '-' | '+'));
                if !zero {
                    warn(&mut idx.warnings, || format!("line {}: {} {value} is not applied", n + 1, key.trim()));
                }
            }
            _ => {}
        }
    }
    if !has_size {
        return Err(Error::Invalid("index file without a size line"));
    }
    Ok(idx)
}

fn syntax(line: usize, msg: &str) -> Error {
    Error::Syntax { line: line + 1, msg: msg.to_owned() }
}

fn parse_color(s: &str) -> Option<[u8; 3]> {
    if s.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(s, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

/// `HH:MM:SS:mmm, filepos: 000000000`.
fn parse_entry(value: &str) -> Option<IdxEntry> {
    let (time, pos) = value.split_once(',')?;
    let filepos = u64::from_str_radix(pos.trim().strip_prefix("filepos:")?.trim(), 16).ok()?;
    let mut fields = time.trim().split(':');
    let mut next = || -> Option<i64> {
        let f = fields.next()?;
        if f.is_empty() || f.len() > 9 || !f.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        f.parse().ok()
    };
    let (h, m, s, ms) = (next()?, next()?, next()?, next()?);
    if m > 59 || s > 59 || ms > 999 || fields.next().is_some() {
        return None;
    }
    let millis = ((h * 60 + m) * 60 + s) * 1000 + ms;
    // Only times a tick count holds; later ones would all read as the same time.
    millis.checked_mul(TICKS_PER_SECOND / 1000)?;
    Some(IdxEntry { time: Tick::from_units(millis, 1000), filepos })
}

impl Idx {
    /// The `.idx` text: the signature line, `size`, `palette`, then each stream's `id` line and
    /// its `timestamp` lines (times to the nearest millisecond).
    pub fn to_text(&self) -> String {
        let mut out = format!("{SIGNATURE}\nsize: {}x{}\n", self.width, self.height);
        let colors: Vec<String> = self.palette.iter().map(|[r, g, b]| format!("{r:02x}{g:02x}{b:02x}")).collect();
        out += &format!("palette: {}\n", colors.join(", "));
        for stream in &self.streams {
            let language = if stream.language.is_empty() { "--" } else { &stream.language };
            out += &format!("\nid: {language}, index: {}\n", stream.index);
            for entry in &stream.entries {
                let ms = entry.time.max(Tick::ZERO).to_rational_round(1, 1000);
                let (h, m, s, ms) = (ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000);
                out += &format!("timestamp: {h:02}:{m:02}:{s:02}:{ms:03}, filepos: {:09x}\n", entry.filepos);
            }
        }
        out
    }
}
