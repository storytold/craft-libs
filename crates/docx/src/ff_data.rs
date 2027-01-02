//! Legacy form field settings between their two spellings: the `w:ffData` element of a `.docx`
//! and the binary FFData record ([MS-DOC] FFData, FFDataBits) that Word 2003 XML keeps, in
//! base64, in the field's `w:fldData`.
//!
//! The record is the plain FFData, without the header a `.doc` puts before it. Bounded: every
//! read is checked against the record, and strings and drop-down entries are held to the lengths
//! [MS-DOC] gives.
//!
//! [MS-DOC]: https://learn.microsoft.com/en-us/openspecs/office_file_formats/ms-doc/

use base64::Engine as _;

use crate::units::is_off_val;
use crate::xml::{El, Node};

/// `FFData.version`.
const VERSION: u32 = u32::MAX;
/// `FFDataBits.iType`.
const TEXT: u16 = 0;
const CHECK_BOX: u16 = 1;
const DROP_DOWN: u16 = 2;
/// `FFDataBits.iRes` when the field still shows its default.
const RES_UNDEFINED: u16 = 25;
/// Most drop-down entries.
const MAX_ENTRIES: usize = 25;
/// Longest strings, in UTF-16 units.
const MAX_NAME: usize = 20;
const MAX_TEXT: usize = 255;
const MAX_FORMAT: usize = 64;
const MAX_STATUS: usize = 138;
const MAX_MACRO: usize = 32;
/// A check box's size in half-points: the limits, and what Word writes for an automatic one.
const SIZES: std::ops::RangeInclusive<u16> = 2..=3168;
const AUTO_SIZE: u16 = 20;

/// Bits of `FFDataBits` after `iType` (2 bits) and `iRes` (5 bits).
const OWN_HELP: u16 = 1 << 7;
const OWN_STATUS: u16 = 1 << 8;
const PROTECTED: u16 = 1 << 9;
/// `iSize`. [MS-DOC] has 1 as the automatic size, but the check boxes Word inserts (automatic
/// size) have 0 here.
const EXACT_SIZE: u16 = 1 << 10;
const RECALC: u16 = 1 << 14;
const HAS_LIST: u16 = 1 << 15;

/// `w:textInput/w:type` by `FFDataBits.iTypeTxt`.
const TEXT_TYPES: [&str; 6] = ["regular", "number", "date", "currentDate", "currentTime", "calculated"];

/// The `w:ffData` a `w:fldData` stands for; `None` when it isn't a form field's.
pub(crate) fn from_fld_data(text: &str) -> Option<El> {
    let b64: String = text.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    let bytes = base64::engine::general_purpose::STANDARD_NO_PAD.decode(b64.trim_end_matches('=')).ok()?;
    let mut r = Reader(&bytes);
    if r.u32()? != VERSION {
        return None;
    }
    let (bits, max_len, size) = (r.u16()?, r.u16()?, r.u16()?);
    let kind = bits & 0b11;
    if kind > DROP_DOWN {
        return None;
    }
    let res = (bits >> 2) & 0x1F;
    let name = r.string()?;
    let text_default = if kind == TEXT { r.string()? } else { String::new() };
    let default = if kind == TEXT { 0 } else { r.u16()? };
    let (format, help, status, entry, exit) = (r.string()?, r.string()?, r.string()?, r.string()?, r.string()?);

    let mut out = vec![val("w:name", &name), on_off("w:enabled", bits & PROTECTED == 0), on_off("w:calcOnExit", bits & RECALC != 0)];
    let mut push = |name: &str, v: &str| {
        if !v.is_empty() {
            out.push(val(name, v));
        }
    };
    push("w:entryMacro", &entry);
    push("w:exitMacro", &exit);
    for (name, text, own) in [("w:helpText", help, OWN_HELP), ("w:statusText", status, OWN_STATUS)] {
        if !text.is_empty() {
            let mut e = val(name, &text);
            e.attrs.insert(0, ("w:type".into(), if bits & own != 0 { "text" } else { "autoText" }.into()));
            out.push(e);
        }
    }
    let mut kids = Vec::new();
    let block = match kind {
        CHECK_BOX => {
            kids.push(if bits & EXACT_SIZE != 0 { val("w:size", &size.to_string()) } else { parent("w:sizeAuto", Vec::new()) });
            kids.push(on_off("w:default", default != 0));
            if res <= 1 {
                kids.push(on_off("w:checked", res == 1));
            }
            "w:checkBox"
        }
        DROP_DOWN => {
            let entries = r.entries()?;
            for (name, i) in [("w:result", (res != RES_UNDEFINED).then_some(res)), ("w:default", (default > 0).then_some(default))] {
                if let Some(i) = i.filter(|i| usize::from(*i) < entries.len()) {
                    kids.push(val(name, &i.to_string()));
                }
            }
            kids.extend(entries.iter().map(|e| val("w:listEntry", e)));
            "w:ddList"
        }
        _ => {
            if let Some(t) = TEXT_TYPES.get(usize::from((bits >> 11) & 0b111)).filter(|t| **t != "regular") {
                kids.push(val("w:type", t));
            }
            if !text_default.is_empty() {
                kids.push(val("w:default", &text_default));
            }
            if max_len > 0 {
                kids.push(val("w:maxLength", &max_len.to_string()));
            }
            if !format.is_empty() {
                kids.push(val("w:format", &format));
            }
            "w:textInput"
        }
    };
    out.push(parent(block, kids));
    Some(parent("w:ffData", out))
}

/// The `w:fldData` text of a `w:ffData`; `None` when it names no kind of form field.
pub(crate) fn to_fld_data(ff: &El) -> Option<String> {
    let (kind, block) =
        [(CHECK_BOX, "w:checkBox"), (DROP_DOWN, "w:ddList"), (TEXT, "w:textInput")].into_iter().find_map(|(k, n)| Some((k, ff.child(n)?)))?;
    let number = |e: &El, name: &str| e.child_val(name).and_then(|v| v.trim().parse::<u16>().ok());
    let text = |e: &El, name: &str| e.child_val(name).unwrap_or_default().to_string();

    let mut bits = kind;
    if state(ff, "w:enabled") == Some(false) {
        bits |= PROTECTED;
    }
    if state(ff, "w:calcOnExit") == Some(true) {
        bits |= RECALC;
    }
    for (name, own) in [("w:helpText", OWN_HELP), ("w:statusText", OWN_STATUS)] {
        if ff.child(name).is_some_and(|e| e.attr("w:type") != Some("autoText")) {
            bits |= own;
        }
    }
    let (mut max_len, mut size, mut default) = (0, 0, 0);
    let entries: Vec<&str> = block.children("w:listEntry").map(|e| e.attr("w:val").unwrap_or_default()).take(MAX_ENTRIES).collect();
    match kind {
        CHECK_BOX => {
            size = AUTO_SIZE;
            if let Some(v) = number(block, "w:size") {
                bits |= EXACT_SIZE;
                size = v.clamp(*SIZES.start(), *SIZES.end());
            }
            let on = state(block, "w:default") == Some(true);
            default = u16::from(on);
            // [MS-DOC] has an undefined check box count as unchecked, so one that is checked by
            // default says so itself.
            bits |= state(block, "w:checked").or(on.then_some(true)).map_or(RES_UNDEFINED, u16::from) << 2;
        }
        DROP_DOWN => {
            let pick = |name: &str| number(block, name).filter(|i| usize::from(*i) < entries.len());
            default = pick("w:default").unwrap_or(0);
            bits |= HAS_LIST | pick("w:result").unwrap_or(RES_UNDEFINED) << 2;
        }
        _ => {
            max_len = number(block, "w:maxLength").unwrap_or(0).min(i16::MAX.unsigned_abs());
            let t = block.child_val("w:type").and_then(|t| TEXT_TYPES.iter().position(|n| *n == t)).unwrap_or(0);
            bits |= u16::try_from(t).unwrap_or(0) << 11;
        }
    }

    let mut out = VERSION.to_le_bytes().to_vec();
    for v in [bits, max_len, size] {
        out.extend(v.to_le_bytes());
    }
    put_string(&mut out, &text(ff, "w:name"), MAX_NAME);
    if kind == TEXT {
        put_string(&mut out, &text(block, "w:default"), MAX_TEXT);
    } else {
        out.extend(default.to_le_bytes());
    }
    put_string(&mut out, &if kind == TEXT { text(block, "w:format") } else { String::new() }, MAX_FORMAT);
    for (name, max) in [("w:helpText", MAX_TEXT), ("w:statusText", MAX_STATUS), ("w:entryMacro", MAX_MACRO), ("w:exitMacro", MAX_MACRO)] {
        put_string(&mut out, &text(ff, name), max);
    }
    if kind == DROP_DOWN {
        // An STTB of UTF-16 strings without extra data.
        for v in [u16::MAX, u16::try_from(entries.len()).unwrap_or(0), 0] {
            out.extend(v.to_le_bytes());
        }
        for e in entries {
            put_chars(&mut out, e, MAX_TEXT);
        }
    }
    Some(base64::engine::general_purpose::STANDARD.encode(out))
}

fn parent(name: &str, kids: Vec<El>) -> El {
    El { name: name.into(), attrs: Vec::new(), kids: kids.into_iter().map(Node::El).collect() }
}

fn val(name: &str, v: &str) -> El {
    El { name: name.into(), attrs: vec![("w:val".into(), v.into())], kids: Vec::new() }
}

fn on_off(name: &str, on: bool) -> El {
    if on { parent(name, Vec::new()) } else { val(name, "0") }
}

/// An on/off child of `e`; `None` when it has none.
fn state(e: &El, name: &str) -> Option<bool> {
    e.child(name).map(|k| !k.attr("w:val").is_some_and(is_off_val))
}

/// A counted UTF-16 string, cut to `max` units (never inside a character).
fn put_chars(out: &mut Vec<u8>, s: &str, max: usize) {
    let mut units: Vec<u16> = Vec::new();
    for c in s.chars() {
        if units.len() + c.len_utf16() > max {
            break;
        }
        units.extend_from_slice(c.encode_utf16(&mut [0; 2]));
    }
    out.extend(u16::try_from(units.len()).unwrap_or(0).to_le_bytes());
    out.extend(units.iter().flat_map(|u| u.to_le_bytes()));
}

/// An Xstz: a counted string and its terminating zero.
fn put_string(out: &mut Vec<u8>, s: &str, max: usize) {
    put_chars(out, s, max);
    out.extend([0, 0]);
}

/// What is left of a record: a read past its end is `None`.
struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let (head, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(head)
    }

    fn u16(&mut self) -> Option<u16> {
        self.take(2)?.try_into().ok().map(u16::from_le_bytes)
    }

    fn u32(&mut self) -> Option<u32> {
        self.take(4)?.try_into().ok().map(u32::from_le_bytes)
    }

    fn chars(&mut self) -> Option<String> {
        let len = usize::from(self.u16()?);
        let units: Vec<u16> = self.take(len * 2)?.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).collect();
        Some(String::from_utf16_lossy(&units))
    }

    /// An Xstz: a counted string and its terminating zero.
    fn string(&mut self) -> Option<String> {
        let s = self.chars()?;
        self.u16()?;
        Some(s)
    }

    /// The drop-down's STTB of UTF-16 strings.
    fn entries(&mut self) -> Option<Vec<String>> {
        if self.u16()? != u16::MAX {
            return None;
        }
        let (count, extra) = (usize::from(self.u16()?), usize::from(self.u16()?));
        let mut out = Vec::new();
        for _ in 0..count.min(MAX_ENTRIES) {
            out.push(self.chars()?);
            self.take(extra)?;
        }
        Some(out)
    }
}
