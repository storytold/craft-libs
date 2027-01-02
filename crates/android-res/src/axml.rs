//! Android binary XML (AXML): the compiled form of `AndroidManifest.xml` and `res/*.xml`.
//! Chunks, the string pool (UTF-8 and UTF-16), the resource-id map, namespaces, elements and
//! typed attribute values. Also the string pool and typed-value formatting that resource tables
//! share. Manifest inventory and policy are left to callers.

use crate::Error;
use crate::bytes::Reader;
use crate::visits::Counted;
use craft_xml::{XML_NS, is_name, is_xml_char, push_esc, push_esc_attr};
use serde::Serialize;
use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, HashSet};

pub const RES_STRING_POOL: u16 = 0x0001;
pub const RES_XML: u16 = 0x0003;
const XML_START_NS: u16 = 0x0100;
const XML_END_NS: u16 = 0x0101;
const XML_START_ELEMENT: u16 = 0x0102;
const XML_END_ELEMENT: u16 = 0x0103;
const XML_CDATA: u16 = 0x0104;
const XML_RESOURCE_MAP: u16 = 0x0180;

/// Most strings decoded from one pool.
const MAX_STRINGS: usize = 1_000_000;
/// Longest string kept (characters).
const MAX_STRING: usize = 64 * 1024;
/// Default budget for copied resource and XML values, and the base string-pool byte cap.
pub(crate) const MAX_RETAINED_VALUE_BYTES: usize = 64 << 20;
/// Budget for copied XML names: namespace prefixes and URIs, element names and attribute names.
/// It is apart from the value budget, so long values never cost a later element its name.
const MAX_RETAINED_NAME_BYTES: usize = 64 << 20;
/// Longest part of an element or type name quoted in a warning (characters).
const MAX_WARNING_NAME: usize = 64;
/// Most warnings kept, apart from the one that each spent budget or full list of configurations
/// adds and the one that says why decoding stopped. One damaged record can stand in many places, each of which reports it.
pub(crate) const MAX_WARNINGS: usize = 1000;
pub(crate) const WARNINGS_OMITTED: &str = "too many warnings; the rest were omitted";
/// Base budget for the string bytes decoded from one pool, and from all pools of a file. A larger
/// pool allows at most three times its size, and a larger file three times its own.
const BASE_POOL_BYTES: usize = MAX_RETAINED_VALUE_BYTES;
/// Most extra UTF-8 length candidates examined across the string pools of a file.
const MAX_RECOVERY_PROBES: usize = 65_536;
/// Most XML nodes decoded.
const MAX_NODES: usize = 200_000;
/// Deepest element nesting tracked.
const MAX_DEPTH: usize = 512;

pub const ANDROID_NS: &str = "http://schemas.android.com/apk/res/android";

/// A chunk header: type, header size, total size, at `off`.
pub(crate) fn chunk(r: &Reader<'_>, off: usize) -> Option<(u16, usize, usize)> {
    let t = r.u16_le(off)?;
    let h = usize::from(r.u16_le(off.checked_add(2)?)?);
    let s = r.u32_le(off.checked_add(4)?)? as usize;
    if h < 8 || s < h || off.checked_add(s)? > r.len() {
        return None;
    }
    Some((t, h, s))
}

/// Reads the bounded Android chunk header at the given byte offset.
pub fn chunk_header(data: &[u8], off: usize) -> Option<(u16, usize, usize)> {
    chunk(&Reader::new(data), off)
}

/// What the string pools of one file may still decode. A file can hold any number of pools, so
/// they share it, the pools that a later one replaces included.
pub(crate) struct PoolBudget {
    /// String bytes left to decode.
    bytes_left: usize,
    /// UTF-8 recovery probes left.
    recovery_left: usize,
}

impl PoolBudget {
    /// The budget of a file of `file_size` bytes. It is set before the first pool is decoded, so
    /// the order of the pools does not change what fits.
    pub(crate) fn new(file_size: usize) -> Self {
        PoolBudget { bytes_left: BASE_POOL_BYTES.max(file_size.saturating_mul(3)), recovery_left: MAX_RECOVERY_PROBES }
    }

    /// Charge the bytes of one decoded string, or `None` with nothing charged when they do not fit.
    fn take(&mut self, bytes: usize) -> Option<()> {
        self.bytes_left = self.bytes_left.checked_sub(bytes)?;
        Some(())
    }
}

/// A decoded string pool.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StringPool {
    pub strings: Vec<String>,
    pub utf8: bool,
    /// Strings the pool declared (may exceed `strings.len()` when capped).
    pub declared: usize,
    /// Entries left empty because the UTF-8 recovery probe budget ran out.
    pub recovery_omitted: usize,
}

impl StringPool {
    pub fn get(&self, i: u32) -> Option<&str> {
        if i == u32::MAX {
            return None;
        }
        self.strings.get(i as usize).map(String::as_str)
    }

    /// Parse the pool whose chunk starts at `off`, retaining a prefix within the string and byte budgets.
    pub fn parse(data: &[u8], off: usize) -> Result<StringPool, Error> {
        Self::parse_with_budget(data, off, &mut PoolBudget::new(data.len()))
    }

    /// [`StringPool::parse`] with the budget that the pools of one file share.
    pub(crate) fn parse_with_budget(data: &[u8], off: usize, budget: &mut PoolBudget) -> Result<StringPool, Error> {
        let r = Reader::new(data);
        let (t, hdr, size) = chunk(&r, off).ok_or_else(|| Error::Truncated("string pool header".into()))?;
        if t != RES_STRING_POOL {
            return Err(Error::Malformed(format!("expected a string pool, found chunk type {t:#x}")));
        }
        if hdr < 28 {
            return Err(Error::Malformed("string pool header is smaller than 28 bytes".into()));
        }
        let r = Reader::new(r.slice(off, size).ok_or_else(|| Error::Truncated("string pool".into()))?);
        let count = r.u32_le(8).ok_or_else(|| Error::Truncated("string pool".into()))? as usize;
        let styles = r.u32_le(12).ok_or_else(|| Error::Truncated("string pool".into()))? as usize;
        let flags = r.u32_le(16).ok_or_else(|| Error::Truncated("string pool".into()))?;
        let strings_start = r.u32_le(20).ok_or_else(|| Error::Truncated("string pool".into()))? as usize;
        let styles_start = r.u32_le(24).ok_or_else(|| Error::Truncated("string pool".into()))? as usize;
        let utf8 = flags & (1 << 8) != 0;
        let offsets_end = count
            .checked_add(styles)
            .and_then(|n| n.checked_mul(4))
            .and_then(|n| hdr.checked_add(n))
            .ok_or_else(|| Error::Malformed("string pool offset tables are too large".into()))?;
        if offsets_end > size || strings_start > size || (count != 0 && strings_start < offsets_end) {
            return Err(Error::Malformed("string pool offset tables or string data lie outside their area".into()));
        }
        if (styles != 0 && styles_start == 0)
            || (styles_start != 0 && (styles_start < offsets_end || styles_start < strings_start || styles_start > size))
        {
            return Err(Error::Malformed("string pool style data lie outside their area".into()));
        }
        let end = if styles_start == 0 { size } else { styles_start };
        let string_bytes = r.slice(strings_start, end - strings_start).ok_or_else(|| Error::Truncated("string data".into()))?;
        let strings_reader = Reader::new(string_bytes);
        let mut strings = Vec::with_capacity(count.min(MAX_STRINGS).min(65_536));
        // Each pool is also held to its own size, whatever the rest of the file allows.
        let mut bytes_left = BASE_POOL_BYTES.max(size.saturating_mul(3));
        let mut recovery_omitted = 0;
        for i in 0..count.min(MAX_STRINGS) {
            let at = r.u32_le(hdr + i * 4).ok_or_else(|| Error::Truncated("string offsets".into()))? as usize;
            let s = if at >= string_bytes.len() {
                None
            } else if utf8 {
                utf8_string(&strings_reader, at, string_bytes.len(), &mut budget.recovery_left, &mut recovery_omitted)
            } else {
                utf16_string(&strings_reader, at, string_bytes.len())
            };
            let s = s.unwrap_or_default();
            if s.len() > bytes_left || budget.take(s.len()).is_none() {
                break;
            }
            bytes_left -= s.len();
            strings.push(s);
        }
        Ok(StringPool { strings, utf8, declared: count, recovery_omitted })
    }
}

fn utf8_len(r: &Reader<'_>, at: usize) -> Option<(usize, usize)> {
    let b0 = usize::from(r.u8(at)?);
    if b0 & 0x80 != 0 {
        let b1 = usize::from(r.u8(at + 1)?);
        Some((((b0 & 0x7f) << 8) | b1, 2))
    } else {
        Some((b0, 1))
    }
}

fn utf8_string(r: &Reader<'_>, at: usize, end: usize, recovery_left: &mut usize, recovery_omitted: &mut usize) -> Option<String> {
    let (_chars, n1) = utf8_len(r, at)?;
    let (mut bytes, n2) = utf8_len(r, at.checked_add(n1)?)?;
    let start = at.checked_add(n1 + n2)?;
    // Older AAPT keeps only the low 15 length bits; probe matching lengths inside this pool.
    loop {
        let terminator = start.checked_add(bytes)?;
        if terminator >= end {
            return None;
        }
        // The declared candidate costs one read per entry, already bounded by MAX_STRINGS.
        if bytes >= 0x8000 {
            if *recovery_left == 0 {
                *recovery_omitted += 1;
                return None;
            }
            *recovery_left -= 1;
        }
        if r.u8(terminator)? == 0 {
            break;
        }
        bytes = bytes.checked_add(0x8000)?;
    }
    let b = r.slice(start, bytes.min(MAX_STRING * 4))?;
    Some(cesu8_to_string(b))
}

fn cesu8_to_string(bytes: &[u8]) -> String {
    // AOSP decodes the UTF-8 string pool as CESU-8: astral characters are
    // serialised as two 3-byte surrogate encodings, and every reader joins
    // the pair into one character. Decode leniently, combining surrogate
    // halves, while replacing any other invalid byte sequence like
    // `String::from_utf8_lossy` would.
    fn is_cont(b: u8) -> bool {
        b & 0xc0 == 0x80
    }
    let mut out = String::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let b0 = bytes[i];
        if b0 < 0x80 {
            out.push(b0 as char);
            i += 1;
            continue;
        }
        // 2-byte sequence.
        if (0xc2..=0xdf).contains(&b0) && i + 1 < bytes.len() && is_cont(bytes[i + 1]) {
            let cp = ((b0 & 0x1f) as u32) << 6 | (bytes[i + 1] & 0x3f) as u32;
            if let Some(c) = char::from_u32(cp) {
                out.push(c);
                i += 2;
                continue;
            }
        }
        // 3-byte sequence (possibly one CESU-8 surrogate half).
        if (0xe0..=0xef).contains(&b0) && i + 2 < bytes.len() && is_cont(bytes[i + 1]) && is_cont(bytes[i + 2]) {
            let cp = ((b0 & 0x0f) as u32) << 12 | ((bytes[i + 1] & 0x3f) as u32) << 6 | (bytes[i + 2] & 0x3f) as u32;
            if (0xd800..=0xdbff).contains(&cp) && i + 6 <= bytes.len() {
                let b3 = bytes[i + 3];
                if (0xe0..=0xef).contains(&b3) && is_cont(bytes[i + 4]) && is_cont(bytes[i + 5]) {
                    let cp2 = ((b3 & 0x0f) as u32) << 12 | ((bytes[i + 4] & 0x3f) as u32) << 6 | (bytes[i + 5] & 0x3f) as u32;
                    if (0xdc00..=0xdfff).contains(&cp2) {
                        let scalar = 0x10000 + ((cp - 0xd800) << 10) + (cp2 - 0xdc00);
                        if let Some(c) = char::from_u32(scalar) {
                            out.push(c);
                            i += 6;
                            continue;
                        }
                    }
                }
            }
            // Below U+0800 the 3-byte form is overlong, and a lone surrogate half has no
            // scalar value; leave both to the replacement path.
            if cp >= 0x800
                && let Some(c) = char::from_u32(cp)
            {
                out.push(c);
                i += 3;
                continue;
            }
        }
        // 4-byte sequence.
        if (0xf0..=0xf4).contains(&b0) && i + 3 < bytes.len() && is_cont(bytes[i + 1]) && is_cont(bytes[i + 2]) && is_cont(bytes[i + 3]) {
            let cp = ((b0 & 0x07) as u32) << 18
                | ((bytes[i + 1] & 0x3f) as u32) << 12
                | ((bytes[i + 2] & 0x3f) as u32) << 6
                | (bytes[i + 3] & 0x3f) as u32;
            // Below U+10000 the 4-byte form is overlong; leave it to the replacement path.
            if cp >= 0x10000
                && let Some(c) = char::from_u32(cp)
            {
                out.push(c);
                i += 4;
                continue;
            }
        }
        // Invalid sequence: replace its maximal valid prefix with one U+FFFD, the way
        // `String::from_utf8_lossy` does.
        let second_ok = |range: std::ops::RangeInclusive<u8>| bytes.get(i + 1).is_some_and(|b| range.contains(b));
        let third_ok = bytes.get(i + 2).is_some_and(|&b| is_cont(b));
        let prefix = match b0 {
            0xe0..=0xef => {
                let range = match b0 {
                    0xe0 => 0xa0..=0xbf,
                    0xed => 0x80..=0x9f,
                    _ => 0x80..=0xbf,
                };
                1 + usize::from(second_ok(range))
            }
            0xf0..=0xf4 => {
                let range = match b0 {
                    0xf0 => 0x90..=0xbf,
                    0xf4 => 0x80..=0x8f,
                    _ => 0x80..=0xbf,
                };
                if !second_ok(range) {
                    1
                } else if third_ok {
                    3
                } else {
                    2
                }
            }
            _ => 1,
        };
        out.push('\u{fffd}');
        i += prefix;
    }
    out
}

fn utf16_string(r: &Reader<'_>, at: usize, end: usize) -> Option<String> {
    let u0 = usize::from(r.u16_le(at)?);
    let (len, hdr) = if u0 & 0x8000 != 0 { (((u0 & 0x7fff) << 16) | usize::from(r.u16_le(at + 2)?), 4) } else { (u0, 2) };
    let start = at.checked_add(hdr)?;
    let terminator = start.checked_add(len.checked_mul(2)?)?;
    if terminator.checked_add(2)? > end || r.u16_le(terminator)? != 0 {
        return None;
    }
    let n = len.min(MAX_STRING);
    let mut units = Vec::with_capacity(n);
    for i in 0..n {
        units.push(r.u16_le(start + i * 2)?);
    }
    Some(String::from_utf16_lossy(&units))
}

/// Pass `warn` a warning when a string pool was capped, and one when it omitted recovery entries.
/// Each means that the result is truncated.
pub(crate) fn report_partial_string_pool(pool: &StringPool, prefix: &str, mut warn: impl FnMut(String)) {
    if pool.strings.len() < pool.declared {
        warn(format!("{prefix} was capped at {} of {} strings", pool.strings.len(), pool.declared));
    }
    if pool.recovery_omitted > 0 {
        warn(format!("{prefix} omitted {} strings after the UTF-8 recovery budget was exhausted", pool.recovery_omitted));
    }
}

/// Charge `value` against a retained-byte budget. When it does not fit, report truncation once
/// and return `None`, so a later shorter value can still be kept. A borrowed value is copied only
/// when it fits.
pub(crate) fn retain_value<S: AsRef<str> + Into<String>>(
    left: &mut usize,
    value: S,
    truncated: &mut bool,
    warned: &mut bool,
    warnings: &mut Vec<String>,
    warning: &str,
) -> Option<String> {
    let len = value.as_ref().len();
    if len > *left {
        if !*warned {
            warnings.push(warning.to_string());
            *warned = true;
        }
        *truncated = true;
        None
    } else {
        *left -= len;
        Some(value.into())
    }
}

pub(crate) struct ValueBudget {
    left: usize,
    warned: bool,
}

impl ValueBudget {
    pub(crate) fn new(max_bytes: usize) -> Self {
        Self { left: max_bytes, warned: false }
    }

    pub(crate) fn take<S: AsRef<str> + Into<String>>(
        &mut self,
        value: S,
        truncated: &mut bool,
        warnings: &mut Vec<String>,
        warning: &str,
    ) -> Option<String> {
        retain_value(&mut self.left, value, truncated, &mut self.warned, warnings, warning)
    }
}

/// What is left of the budget for copied names. One pool entry can name every element and
/// attribute of a file, so the copies can take far more memory than the file does.
pub(crate) struct NameBudget {
    left: usize,
}

impl NameBudget {
    pub(crate) fn new(max_bytes: usize) -> Self {
        Self { left: max_bytes }
    }

    /// Charge `bytes`, or `None` with nothing charged when they do not fit in what is left.
    pub(crate) fn take(&mut self, bytes: usize) -> Option<()> {
        self.left = self.left.checked_sub(bytes)?;
        Some(())
    }

    /// A copy of `name`, or `None` when it does not fit in what is left.
    pub(crate) fn copy(&mut self, name: &str) -> Option<String> {
        self.take(name.len())?;
        Some(name.to_string())
    }

    /// A copy of `name`, which may be absent, or `None` when it does not fit in what is left.
    fn copy_optional(&mut self, name: Option<&str>) -> Option<Option<String>> {
        match name {
            Some(name) => self.copy(name).map(Some),
            None => Some(None),
        }
    }

    /// A copy of a prefix and a URI, or `None` when they do not both fit.
    fn copy_pair(&mut self, prefix: &str, uri: &str) -> Option<(String, String)> {
        Some((self.copy(prefix)?, self.copy(uri)?))
    }
}

/// `name` as quoted in a warning: a long one is cut, since each element or type can add a warning.
pub(crate) fn warning_name(name: &str) -> String {
    match name.char_indices().nth(MAX_WARNING_NAME) {
        Some((end, _)) => format!("{}…", &name[..end]),
        None => name.to_string(),
    }
}

/// Add `warning`, or a single notice that the rest were omitted when the list holds [`MAX_WARNINGS`].
pub(crate) fn push_warning(warnings: &mut Vec<String>, warning: String) {
    if warnings.len() < MAX_WARNINGS {
        warnings.push(warning);
    } else if warnings.get(MAX_WARNINGS..).is_some_and(|past| !past.iter().any(|w| w == WARNINGS_OMITTED)) {
        // Past the cap there is only this notice and the warnings that are always kept, in any order.
        warnings.push(WARNINGS_OMITTED.into());
    }
}

impl Document {
    /// Mark the document partial and say why, unless it holds [`MAX_WARNINGS`] already.
    fn warn(&mut self, warning: String) {
        self.truncated = true;
        push_warning(&mut self.warnings, warning);
    }

    /// Mark the document partial and say why decoding ends here, also when the list is full.
    fn warn_stopped(&mut self, warning: String) {
        self.truncated = true;
        self.warnings.push(warning);
    }
}

/// Report that decoding stopped because the names no longer fit.
fn report_name_budget(doc: &mut Document) {
    doc.warn_stopped("XML name budget reached; the remaining events were skipped".into());
}

/// A typed value (`Res_value`): data type and 32-bit data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ResValue {
    pub data_type: u8,
    pub data: u32,
}

impl ResValue {
    pub fn type_name(&self) -> &'static str {
        match self.data_type {
            0x00 => "null",
            0x01 => "reference",
            0x02 => "attribute",
            0x03 => "string",
            0x04 => "float",
            0x05 => "dimension",
            0x06 => "fraction",
            0x07 => "dynamic-reference",
            0x08 => "dynamic-attribute",
            0x10 => "int-dec",
            0x11 => "int-hex",
            0x12 => "boolean",
            0x1c => "color-argb8",
            0x1d => "color-rgb8",
            0x1e => "color-argb4",
            0x1f => "color-rgb4",
            _ => "unknown",
        }
    }

    /// The human form, with a string borrowed from `pool`, so a budget can be checked before it is
    /// copied.
    pub(crate) fn text<'a>(&self, pool: &'a StringPool) -> Cow<'a, str> {
        match self.data_type {
            0x03 => Cow::Borrowed(pool.get(self.data).unwrap_or("")),
            _ => Cow::Owned(self.format(pool)),
        }
    }

    /// Human form; strings come from `pool`.
    pub fn format(&self, pool: &StringPool) -> String {
        let d = self.data;
        match self.data_type {
            0x00 => {
                if d == 1 {
                    "@empty".into()
                } else {
                    "@null".into()
                }
            }
            0x01 | 0x07 => {
                if d == 0 {
                    "@null".into()
                } else {
                    format!("@{d:#010x}")
                }
            }
            0x02 | 0x08 => format!("?{d:#010x}"),
            0x03 => pool.get(d).unwrap_or("").to_string(),
            0x04 => format!("{}", f32::from_bits(d)),
            0x05 => complex(d, &["px", "dp", "sp", "pt", "in", "mm"]),
            0x06 => complex(d, &["%", "%p"]),
            0x10 => (d as i32).to_string(),
            0x11 => format!("{d:#x}"),
            0x12 => (if d != 0 { "true" } else { "false" }).into(),
            0x1c..=0x1f => format!("#{d:08x}"),
            _ => format!("{d:#x} (type {:#x})", self.data_type),
        }
    }
}

fn complex(d: u32, units: &[&str]) -> String {
    const RADIX: [f64; 4] = [1.0, 1.0 / 128.0, 1.0 / 32768.0, 1.0 / 8_388_608.0];
    let mantissa = f64::from((d & 0xffff_ff00) as i32 >> 8);
    let radix = RADIX.get(((d >> 4) & 3) as usize).copied().unwrap_or(1.0);
    let mut v = mantissa * radix;
    let unit = units.get((d & 0xf) as usize).copied().unwrap_or("?");
    if units.len() == 2 {
        v *= 100.0;
    }
    let v = (v * 10_000.0).round() / 10_000.0;
    format!("{v}{unit}")
}

/// One attribute of an element.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Attribute {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    pub name: String,
    /// The framework/app resource id of the attribute name, when the resource map gives one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource_id: Option<String>,
    /// Formatted value.
    pub value: String,
    pub value_type: &'static str,
    #[serde(skip)]
    pub raw: ResValue,
}

/// One XML node event.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Node {
    Start { depth: usize, name: String, namespace: Option<String>, line: u32, attributes: Vec<Attribute> },
    End { depth: usize, name: String },
    Text { depth: usize, text: String },
    Namespace { prefix: String, uri: String },
}

/// A decoded binary XML document.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Document {
    pub nodes: Vec<Node>,
    #[serde(skip)]
    pub pool: StringPool,
    pub resource_ids: usize,
    pub namespaces: Vec<(String, String)>,
    pub truncated: bool,
    pub warnings: Vec<String>,
}

/// Names of common framework attributes by resource id, used when a name string was stripped.
pub fn framework_attr(id: u32) -> Option<&'static str> {
    Some(match id {
        0x0101_0000 => "theme",
        0x0101_0001 => "label",
        0x0101_0002 => "icon",
        0x0101_0003 => "name",
        0x0101_0006 => "permission",
        0x0101_0007 => "readPermission",
        0x0101_0008 => "writePermission",
        0x0101_0009 => "protectionLevel",
        0x0101_000e => "enabled",
        0x0101_000f => "debuggable",
        0x0101_0010 => "exported",
        0x0101_0018 => "authorities",
        0x0101_020c => "minSdkVersion",
        0x0101_021b => "versionCode",
        0x0101_021c => "versionName",
        0x0101_0270 => "targetSdkVersion",
        0x0101_0271 => "maxSdkVersion",
        0x0101_0280 => "allowBackup",
        _ => return None,
    })
}

/// Decode a binary XML file.
///
/// At most 64 MiB of names and 64 MiB of values are copied. A value that does not fit is left
/// empty; a name that does not fit ends the document before its event. Both set
/// [`Document::truncated`] and add a warning. All string pools of a file share one budget, and the
/// last one names the events after it. A long list of warnings ends with a notice that the rest
/// were omitted.
pub fn parse(data: &[u8]) -> Result<Document, Error> {
    parse_with_limits(data, MAX_NODES, MAX_DEPTH, MAX_RETAINED_VALUE_BYTES, MAX_RETAINED_NAME_BYTES)
}

fn parse_with_limits(data: &[u8], max_nodes: usize, max_depth: usize, max_value_bytes: usize, max_name_bytes: usize) -> Result<Document, Error> {
    let r = Reader::new(data);
    let (t, h, size) = chunk(&r, 0).ok_or_else(|| Error::Truncated("binary XML header".into()))?;
    if t != RES_XML {
        return Err(Error::Malformed(format!("not binary XML (chunk type {t:#x})")));
    }
    let data = r.slice(0, size).ok_or_else(|| Error::Truncated("binary XML document".into()))?;
    let r = Reader::new(data);
    let mut doc = Document::default();
    let mut res_map: Vec<u32> = Vec::new();
    let mut pos = h;
    let mut depth = 0usize;
    let mut value_budget = ValueBudget::new(max_value_bytes);
    let mut names = NameBudget::new(max_name_bytes);
    let mut pools = PoolBudget::new(size);
    'events: while pos < size {
        let Some((ct, ch, cs)) = chunk(&r, pos) else {
            doc.warn_stopped(format!("unreadable chunk at offset {pos}"));
            break;
        };
        let extension = match ct {
            XML_START_NS | XML_END_NS | XML_END_ELEMENT => 8,
            XML_START_ELEMENT => 20,
            XML_CDATA => 12,
            _ => 0,
        };
        if extension != 0 && (ch < 16 || cs - ch < extension) {
            doc.warn_stopped(format!("incomplete XML node at offset {pos}"));
            break;
        }
        if matches!(ct, XML_START_NS | XML_START_ELEMENT | XML_END_ELEMENT | XML_CDATA) && doc.nodes.len() >= max_nodes {
            doc.warn_stopped("XML node limit reached; the remaining events were skipped".into());
            break;
        }
        match ct {
            RES_STRING_POOL => match StringPool::parse_with_budget(data, pos, &mut pools) {
                Ok(p) => {
                    report_partial_string_pool(&p, "string pool", |warning| doc.warn(warning));
                    doc.pool = p;
                }
                Err(e) => doc.warn(format!("string pool: {e}")),
            },
            XML_RESOURCE_MAP => {
                let n = (cs - ch) / 4;
                res_map = (0..n.min(MAX_STRINGS)).filter_map(|i| r.u32_le(pos + ch + i * 4)).collect();
                doc.resource_ids = res_map.len();
            }
            XML_START_NS => {
                let prefix = r.u32_le(pos + ch).and_then(|i| doc.pool.get(i)).unwrap_or("");
                let uri = r.u32_le(pos + ch + 4).and_then(|i| doc.pool.get(i)).unwrap_or("");
                let node = names.copy_pair(prefix, uri);
                let entry = if doc.namespaces.len() < 256 { names.copy_pair(prefix, uri).map(Some) } else { Some(None) };
                let (Some((prefix, uri)), Some(entry)) = (node, entry) else {
                    report_name_budget(&mut doc);
                    break;
                };
                doc.namespaces.extend(entry);
                doc.nodes.push(Node::Namespace { prefix, uri });
            }
            XML_START_ELEMENT => {
                if depth >= max_depth {
                    doc.warn_stopped("XML nesting limit reached; the remaining events were skipped".into());
                    break;
                }
                let line = r.u32_le(pos + 8).unwrap_or(0);
                let ext = pos + ch;
                let ns = names.copy_optional(r.u32_le(ext).and_then(|i| doc.pool.get(i)));
                let name = names.copy(r.u32_le(ext + 4).and_then(|i| doc.pool.get(i)).unwrap_or("?"));
                let (Some(ns), Some(name)) = (ns, name) else {
                    report_name_budget(&mut doc);
                    break;
                };
                let a_start = usize::from(r.u16_le(ext + 8).unwrap_or(20));
                let a_size = usize::from(r.u16_le(ext + 10).unwrap_or(20));
                let a_count = usize::from(r.u16_le(ext + 12).unwrap_or(0));
                if a_count != 0 && (a_start < 20 || a_size < 20) {
                    doc.warn_stopped(format!("element {}: invalid attribute table layout", warning_name(&name)));
                    break;
                }
                let mut attributes = Vec::new();
                for i in 0..a_count {
                    let relative = a_start + i * a_size;
                    if relative.checked_add(a_size).is_none_or(|end| end > cs - ch) {
                        doc.warn(format!("element {}: attribute {i} runs past its chunk", warning_name(&name)));
                        break;
                    }
                    let a = ext + relative;
                    let value_size = usize::from(r.u16_le(a + 12).unwrap_or(0));
                    if value_size < 8 || value_size > a_size - 12 {
                        doc.warn(format!("element {}: invalid typed value size in attribute {i}", warning_name(&name)));
                        break;
                    }
                    let ans = names.copy_optional(r.u32_le(a).and_then(|i| doc.pool.get(i)));
                    let name_idx = r.u32_le(a + 4).unwrap_or(u32::MAX);
                    let raw_str = r.u32_le(a + 8).unwrap_or(u32::MAX);
                    let vt = r.u8(a + 15).unwrap_or(0);
                    let vd = r.u32_le(a + 16).unwrap_or(0);
                    let rid = res_map.get(name_idx as usize).copied();
                    let aname = match doc.pool.get(name_idx).filter(|s| !s.is_empty()).or_else(|| rid.and_then(framework_attr)) {
                        Some(s) => names.copy(s),
                        None => names.copy(&format!("attr_{name_idx}")),
                    };
                    let (Some(ans), Some(aname)) = (ans, aname) else {
                        // Without all its attributes the element would read as a different one.
                        report_name_budget(&mut doc);
                        break 'events;
                    };
                    let raw = ResValue { data_type: vt, data: vd };
                    let value = if vt == 0x03 || (raw_str != u32::MAX && vt == 0) {
                        Cow::Borrowed(doc.pool.get(if vt == 0x03 { vd } else { raw_str }).unwrap_or(""))
                    } else {
                        Cow::Owned(raw.format(&doc.pool))
                    };
                    let value = value_budget
                        .take(value, &mut doc.truncated, &mut doc.warnings, "XML value budget reached; remaining values were omitted")
                        .unwrap_or_default();
                    attributes.push(Attribute {
                        namespace: ans,
                        name: aname,
                        resource_id: rid.map(|x| format!("{x:#010x}")),
                        value,
                        value_type: raw.type_name(),
                        raw,
                    });
                }
                doc.nodes.push(Node::Start { depth, name, namespace: ns, line, attributes });
                depth += 1;
            }
            XML_END_ELEMENT => {
                depth = depth.saturating_sub(1);
                let Some(name) = names.copy(r.u32_le(pos + ch + 4).and_then(|i| doc.pool.get(i)).unwrap_or("?")) else {
                    report_name_budget(&mut doc);
                    break;
                };
                doc.nodes.push(Node::End { depth, name });
            }
            XML_CDATA => {
                let text = r.u32_le(pos + ch).and_then(|i| doc.pool.get(i)).unwrap_or("");
                let text = value_budget
                    .take(text, &mut doc.truncated, &mut doc.warnings, "XML value budget reached; remaining values were omitted")
                    .unwrap_or_default();
                doc.nodes.push(Node::Text { depth, text });
            }
            _ => {}
        }
        pos = match pos.checked_add(cs) {
            Some(p) => p,
            None => break,
        };
    }
    Ok(doc)
}

/// `="value"`, escaped.
fn push_value(out: &mut String, value: &str) {
    out.push_str("=\"");
    push_esc_attr(out, value);
    out.push('"');
}

/// May `c` stand in an XML name without a prefix, at its start when `first` is set?
fn is_name_char(c: char, first: bool) -> bool {
    let mut buf = [b'_'; 5];
    let end = 1 + c.encode_utf8(&mut buf[1..]).len();
    c != ':' && std::str::from_utf8(&buf[usize::from(first)..end]).is_ok_and(is_name)
}

/// Does `rest`, which follows an underscore, make it read as the start of an escape?
fn looks_escaped(rest: &str) -> bool {
    rest.strip_prefix('x').and_then(|r| r.as_bytes().get(..4)).is_some_and(|hex| hex.iter().all(u8::is_ascii_hexdigit))
}

/// `name` as an XML name without a colon. Every other character becomes `_xHHHH_`, and so does an
/// underscore that would read as the start of one, so two names that are not empty never become the
/// same. `xmlns` is escaped too: as an attribute it would declare a namespace. An empty name is
/// written `_`.
fn xml_name(name: &str) -> Cow<'_, str> {
    if name.is_empty() {
        return Cow::Borrowed("_");
    }
    let reserved = name == "xmlns";
    if !reserved && is_name(name) && !name.contains(':') && !name.contains("_x") {
        return Cow::Borrowed(name);
    }
    let mut out = String::with_capacity(name.len());
    for (i, c) in name.char_indices() {
        let first = i == 0;
        let literal = c == '_' && looks_escaped(&name[i + 1..]);
        if literal || (first && reserved) || !is_name_char(c, first) {
            out.push_str(&format!("_x{:04X}_", u32::from(c)));
        } else {
            out.push(c);
        }
    }
    Cow::Owned(out)
}

/// The namespace of `xmlns` itself, which XML lets no document declare.
const XMLNS_NS: &str = "http://www.w3.org/2000/xmlns/";

/// `uri` as a namespace that can be declared. What XML cannot carry is escaped as in [`xml_name`],
/// since leaving it out could make the URI empty or two URIs the same, and so is the start of
/// [`XMLNS_NS`].
fn xml_uri(uri: &str) -> Cow<'_, str> {
    let reserved = uri == XMLNS_NS;
    let escaped = |i: usize, c: char| (i == 0 && reserved) || !is_xml_char(c) || (c == '_' && looks_escaped(&uri[i + 1..]));
    if !uri.char_indices().any(|(i, c)| escaped(i, c)) {
        return Cow::Borrowed(uri);
    }
    let mut out = String::with_capacity(uri.len());
    for (i, c) in uri.char_indices() {
        if escaped(i, c) {
            out.push_str(&format!("_x{:04X}_", u32::from(c)));
        } else {
            out.push(c);
        }
    }
    Cow::Owned(out)
}

/// The prefixes an element binds, each with the URI it was bound to before.
type Rebound<'a> = Vec<(&'a str, Option<&'a str>)>;

/// The prefix bindings in scope while rendering, indexed both by prefix and by
/// URI so an attribute's prefix is found without scanning every binding.
#[derive(Default)]
struct Scope<'a> {
    by_prefix: Counted<HashMap<&'a str, &'a str>>,
    by_uri: Counted<HashMap<&'a str, BTreeSet<&'a str>>>,
}

impl<'a> Scope<'a> {
    fn get(&self, prefix: &str) -> Option<&'a str> {
        self.by_prefix.get(prefix).copied()
    }

    /// Binds `prefix` to `uri` and returns the URI it was bound to before.
    fn bind(&mut self, prefix: &'a str, uri: &'a str) -> Option<&'a str> {
        let old = self.by_prefix.insert(prefix, uri);
        if let Some(o) = old {
            self.forget(o, prefix);
        }
        self.by_uri.or_default(uri).insert(prefix);
        old
    }

    fn unbind(&mut self, prefix: &str) {
        if let Some(o) = self.by_prefix.remove(prefix) {
            self.forget(o, prefix);
        }
    }

    fn forget(&mut self, uri: &str, prefix: &str) {
        if let Some(set) = self.by_uri.get_mut(uri) {
            set.remove(prefix);
            if set.is_empty() {
                self.by_uri.remove(uri);
            }
        }
    }

    /// The smallest prefix bound to `uri`, which keeps the output deterministic. The empty prefix
    /// is left out: a default namespace does not apply to attributes.
    fn prefix_for(&self, uri: &str) -> Option<&'a str> {
        self.by_uri.get(uri)?.iter().find(|p| !p.is_empty()).copied()
    }
}

/// Prefixes for the namespaces that a name is in while no prefix is bound to them: `ns0`, `ns1`
/// and so on, leaving out those the document binds itself.
struct MadePrefixes<'a> {
    taken: Counted<HashSet<&'a str>>,
    /// The prefix of each URI and the element that last declared it.
    by_uri: Counted<HashMap<&'a str, (String, Option<usize>)>>,
    next: usize,
}

impl<'a> MadePrefixes<'a> {
    fn new(nodes: &'a [Node]) -> Self {
        let mut taken: Counted<HashSet<&str>> = Counted::default();
        for n in nodes {
            if let Node::Namespace { prefix, .. } = n {
                taken.insert(prefix);
            }
        }
        MadePrefixes { taken, by_uri: Counted::default(), next: 0 }
    }

    /// The prefix for `uri`, and whether `element` has still to declare it.
    fn get(&mut self, uri: &'a str, element: usize) -> (String, bool) {
        let (prefix, declared) = self.by_uri.or_default(uri);
        while prefix.is_empty() || self.taken.contains(prefix) {
            *prefix = format!("ns{}", self.next);
            self.next += 1;
        }
        (prefix.clone(), declared.replace(element) != Some(element))
    }
}

/// The prefix, as written, that puts a name of `element` in the namespace `uri`, and whether
/// `element` has still to declare it.
fn name_prefix<'a>(uri: &'a str, in_scope: &Scope<'a>, made: &mut MadePrefixes<'a>, element: usize) -> (Cow<'a, str>, bool) {
    if uri == XML_NS {
        return (Cow::Borrowed("xml"), false);
    }
    match in_scope.prefix_for(uri) {
        Some(p) => (xml_name(p), false),
        None => {
            let (p, declare) = made.get(uri, element);
            (Cow::Owned(p), declare)
        }
    }
}

/// Can a file's binding of `prefix` to `uri` be declared? XML keeps the prefix `xml` and its
/// namespace for each other, and has no declaration that unbinds a named prefix.
fn can_declare(prefix: &str, uri: &str) -> bool {
    prefix != "xml" && uri != XML_NS && (prefix.is_empty() || !uri.is_empty())
}

/// ` xmlns:prefix="uri"`, or ` xmlns="uri"` for the empty prefix.
fn push_declaration(out: &mut String, prefix: &str, uri: &str) {
    out.push_str(" xmlns");
    if !prefix.is_empty() {
        out.push(':');
        out.push_str(&xml_name(prefix));
    }
    push_value(out, &xml_uri(uri));
}

/// Written after the last event `to_xml` had room for.
const XML_TRUNCATED: &str = "<!-- truncated -->\n";

impl Document {
    /// An XML text rendition (for reading, not byte-exact source).
    ///
    /// A prefix, element name or attribute name that XML does not allow is written with each such
    /// character as `_xHHHH_`, its code point in hexadecimal, so a name never adds markup. A
    /// colon is written that way too, because the prefix is separate, and so are the `x` of
    /// `xmlns` and an underscore that would read as the start of such an escape. An empty name is
    /// written `_`.
    ///
    /// Each element and attribute is written in the namespace the file records for it. Where no
    /// prefix is bound to that namespace, the element declares one named `ns0`, `ns1` and so on.
    /// An element in no namespace declares `xmlns=""` where a default namespace is in scope. A
    /// character of a URI that XML cannot carry is written as `_xHHHH_` too.
    ///
    /// The output ends with a comment once it is longer than `max_bytes`; it can pass that length
    /// by the last name, value or text written and the declaration of that name's namespace.
    pub fn to_xml(&self, max_bytes: usize) -> String {
        let mut out = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n");
        // `in_scope` maps each prefix to the URI declared for it on the
        // current element or an ancestor. `pending` holds the bindings opened
        // since the last start element, and `undo` records, per open element,
        // what to restore when it closes and the prefix its name was written
        // with. Each element therefore costs only the namespace events that
        // belong to it.
        let mut in_scope = Scope::default();
        let mut made = MadePrefixes::new(&self.nodes);
        let mut pending: Counted<Vec<(&str, &str)>> = Counted::default();
        let mut undo: Counted<Vec<(Rebound<'_>, Option<Cow<'_, str>>)>> = Counted::default();
        for (element, n) in self.nodes.iter().enumerate() {
            if out.len() > max_bytes {
                out.push_str(XML_TRUNCATED);
                break;
            }
            match n {
                Node::Namespace { prefix, uri } => {
                    pending.push((prefix, uri));
                }
                Node::Start { depth, name, namespace, attributes, .. } => {
                    // Keep the last binding for each prefix opened here, so a
                    // re-bound prefix resolves to its innermost URI.
                    let mut index: Counted<HashMap<&str, usize>> = Counted::default();
                    let mut opened: Counted<Vec<(&str, &str)>> = Counted::default();
                    for (p, u) in pending.drain() {
                        match index.get(p).and_then(|&i| opened.at_mut(i)) {
                            Some(binding) => binding.1 = u,
                            None => {
                                index.insert(p, opened.len());
                                opened.push((p, u));
                            }
                        }
                    }
                    // Declare only bindings that differ from what is in scope.
                    let mut to_declare: Vec<(&str, &str)> = Vec::new();
                    let mut restore = Rebound::new();
                    for (p, u) in opened.drain() {
                        if can_declare(p, u) && in_scope.get(p) != Some(u) {
                            restore.push((p, in_scope.bind(p, u)));
                            to_declare.push((p, u));
                        }
                    }
                    let namespace = namespace.as_deref().unwrap_or("");
                    let default = in_scope.get("").unwrap_or("");
                    if namespace.is_empty() && !default.is_empty() {
                        // The name has no namespace, so the default one ends here.
                        restore.push(("", in_scope.bind("", "")));
                        to_declare.retain(|(p, _)| !p.is_empty());
                        to_declare.push(("", ""));
                    }
                    let prefix = (!namespace.is_empty() && namespace != default).then(|| name_prefix(namespace, &in_scope, &mut made, element));
                    out.push_str(&"  ".repeat((*depth).min(64)));
                    out.push('<');
                    if let Some((p, _)) = &prefix {
                        out.push_str(p);
                        out.push(':');
                    }
                    out.push_str(&xml_name(name));
                    if let Some((p, true)) = &prefix {
                        push_declaration(&mut out, p, namespace);
                    }
                    // One element can hold a file's worth of attributes, each with the same long
                    // prefix, so the length is checked for each of them.
                    let mut cut = false;
                    for (p, u) in &to_declare {
                        cut = out.len() > max_bytes;
                        if cut {
                            break;
                        }
                        push_declaration(&mut out, p, u);
                    }
                    for a in attributes {
                        cut = cut || out.len() > max_bytes;
                        if cut {
                            break;
                        }
                        let uri = a.namespace.as_deref().unwrap_or("");
                        let prefix = (!uri.is_empty()).then(|| name_prefix(uri, &in_scope, &mut made, element));
                        if let Some((p, true)) = &prefix {
                            push_declaration(&mut out, p, uri);
                        }
                        out.push(' ');
                        if let Some((p, _)) = &prefix {
                            out.push_str(p);
                            out.push(':');
                        }
                        out.push_str(&xml_name(&a.name));
                        push_value(&mut out, &a.value);
                    }
                    out.push_str(">\n");
                    if cut {
                        out.push_str(XML_TRUNCATED);
                        break;
                    }
                    undo.push((restore, prefix.map(|(p, _)| p)));
                }
                Node::End { depth, name } => {
                    // Namespace events left over inside this element bind nothing.
                    pending.clear();
                    let (restore, prefix) = undo.pop().unwrap_or_default();
                    for (p, old) in restore.into_iter().rev() {
                        match old {
                            Some(u) => {
                                in_scope.bind(p, u);
                            }
                            None => in_scope.unbind(p),
                        }
                    }
                    out.push_str(&"  ".repeat((*depth).min(64)));
                    out.push_str("</");
                    if let Some(p) = prefix {
                        out.push_str(&p);
                        out.push(':');
                    }
                    out.push_str(&xml_name(name));
                    out.push_str(">\n");
                }
                Node::Text { depth, text } => {
                    out.push_str(&"  ".repeat((*depth).min(64)));
                    push_esc(&mut out, text);
                    out.push('\n');
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures as fx;

    fn pool_with_offsets(offsets: &[u32], string_data: &[u8]) -> Vec<u8> {
        let start = 28 + offsets.len() * 4;
        let mut data = vec![0; start];
        data[..2].copy_from_slice(&RES_STRING_POOL.to_le_bytes());
        data[2..4].copy_from_slice(&28u16.to_le_bytes());
        data[8..12].copy_from_slice(&(offsets.len() as u32).to_le_bytes());
        data[16..20].copy_from_slice(&0x100u32.to_le_bytes());
        data[20..24].copy_from_slice(&(start as u32).to_le_bytes());
        for (i, offset) in offsets.iter().enumerate() {
            let at = 28 + i * 4;
            data[at..at + 4].copy_from_slice(&offset.to_le_bytes());
        }
        data.extend_from_slice(string_data);
        data.resize(data.len().next_multiple_of(4), b'x');
        let size = data.len() as u32;
        data[4..8].copy_from_slice(&size.to_le_bytes());
        data
    }

    fn append_legacy_ascii(data: &mut Vec<u8>, len: usize) -> u32 {
        let offset = data.len() as u32;
        let encoded = [0x80 | ((len >> 8) & 0x7f) as u8, (len & 0xff) as u8];
        data.extend_from_slice(&encoded);
        data.extend_from_slice(&encoded);
        data.resize(data.len() + len, b'x');
        data.push(0);
        offset
    }

    fn shared_ascii_pool(utf8: bool, count: usize) -> Vec<u8> {
        let len = 16_384usize;
        let mut strings = Vec::new();
        if utf8 {
            append_legacy_ascii(&mut strings, len);
        } else {
            strings.extend_from_slice(&(len as u16).to_le_bytes());
            for _ in 0..len {
                strings.extend_from_slice(b"x\0");
            }
            strings.extend_from_slice(&[0, 0]);
        }
        let mut data = pool_with_offsets(&vec![0; count], &strings);
        if !utf8 {
            data[16..20].fill(0);
        }
        data
    }

    #[test]
    fn shared_offsets_spend_a_pool_byte_budget() {
        // Each parse keeps 64 MiB of strings: the gate runs the UTF-8 pool with the appended bytes
        // (the budget and the appended bytes together), nightly all four.
        let full = craft_testkit::hostile::divisor() == 1;
        let (encodings, appends): (&[bool], &[bool]) = if full { (&[true, false], &[false, true]) } else { (&[true], &[true]) };
        for &utf8 in encodings {
            let mut data = shared_ascii_pool(utf8, 8192);
            for &appended in appends {
                if appended {
                    // Unrelated bytes after the chunk cannot buy more retained copies.
                    data.resize(24 << 20, 0);
                }
                let pool = StringPool::parse(&data, 0).unwrap();
                assert_eq!(pool.declared, 8192);
                assert_eq!(pool.strings.len(), 4096);
                assert_eq!(pool.strings.iter().map(String::len).sum::<usize>(), 64 << 20);
                assert_eq!(pool.get(4095).map(str::len), Some(16_384));
                assert_eq!(pool.get(4096), None);
            }
            let data = shared_ascii_pool(utf8, 2);
            let pool = StringPool::parse(&data, 0).unwrap();
            assert_eq!(pool.strings.len(), 2);
            assert_eq!(pool.get(0), pool.get(1));
        }
    }

    fn pool_container(kind: u16, header: usize, children: &[u8]) -> Vec<u8> {
        let mut data = vec![0; header];
        data[0..2].copy_from_slice(&kind.to_le_bytes());
        data[2..4].copy_from_slice(&(header as u16).to_le_bytes());
        data.extend_from_slice(children);
        let len = data.len() as u32;
        data[4..8].copy_from_slice(&len.to_le_bytes());
        data
    }

    #[test]
    fn xml_and_resource_tables_disclose_partial_string_pools() {
        let pool = shared_ascii_pool(true, 8192);
        {
            let doc = parse(&pool_container(RES_XML, 8, &pool)).unwrap();
            assert!(doc.truncated);
            assert!(doc.warnings.iter().any(|w| w.contains("string pool") && w.contains("4096 of 8192")));
            assert_eq!(doc.pool.strings.len(), 4096);
        }
        let table = crate::arsc::parse(&pool_container(2, 12, &pool), crate::arsc::Limits::default()).unwrap();
        assert!(table.truncated);
        assert_eq!(table.global_strings, 8192);
        assert!(table.warnings.iter().any(|w| w.contains("global string pool") && w.contains("4096 of 8192")));
        for (field, label) in [(268, "type"), (276, "key")] {
            let mut package = pool_container(0x0200, 288, &pool);
            package[8..12].copy_from_slice(&0x7fu32.to_le_bytes());
            package[field..field + 4].copy_from_slice(&288u32.to_le_bytes());
            let table = crate::arsc::parse(&pool_container(2, 12, &package), crate::arsc::Limits::default()).unwrap();
            assert!(table.truncated, "{label}");
            assert!(table.warnings.iter().any(|w| w.contains(&format!("{label} string pool")) && w.contains("4096 of 8192")));
            assert_eq!(table.packages.len(), 1);
        }
    }

    #[test]
    fn repeated_offsets_share_the_utf8_recovery_budget() {
        let mut strings = Vec::new();
        let long = append_legacy_ascii(&mut strings, 0x8000);
        let short = strings.len() as u32;
        strings.extend_from_slice(b"\x02\x02ok\0");
        let data = pool_with_offsets(&[long, long, long, short], &strings);
        let mut budget = PoolBudget { recovery_left: 2, ..PoolBudget::new(data.len()) };
        let parsed = StringPool::parse_with_budget(&data, 0, &mut budget).unwrap();
        assert_eq!(budget.recovery_left, 0);
        assert_eq!(parsed.declared, 4);
        assert_eq!(parsed.strings.len(), 4);
        assert_eq!(parsed.get(0).map(str::len), Some(0x8000));
        assert_eq!(parsed.get(1), parsed.get(0));
        assert_eq!(parsed.get(2), Some(""));
        assert_eq!(parsed.get(3), Some("ok"));
        assert_eq!(parsed.recovery_omitted, 1);
    }

    #[test]
    fn distinct_offsets_share_the_utf8_recovery_budget() {
        let mut strings = Vec::new();
        let mut offsets: Vec<u32> = (0..3).map(|_| append_legacy_ascii(&mut strings, 0x8000)).collect();
        offsets.push(strings.len() as u32);
        strings.extend_from_slice(b"\x02\x02ok\0");
        let data = pool_with_offsets(&offsets, &strings);
        let mut budget = PoolBudget { recovery_left: 2, ..PoolBudget::new(data.len()) };
        let parsed = StringPool::parse_with_budget(&data, 0, &mut budget).unwrap();
        assert_eq!(budget.recovery_left, 0);
        assert_eq!(parsed.get(0).map(str::len), Some(0x8000));
        assert_eq!(parsed.get(1).map(str::len), Some(0x8000));
        assert_eq!(parsed.get(2), Some(""));
        assert_eq!(parsed.get(3), Some("ok"));
        assert_eq!(parsed.recovery_omitted, 1);
    }

    #[test]
    fn utf8_recovery_stops_before_a_probe_without_credit() {
        let mut strings = Vec::new();
        let long = append_legacy_ascii(&mut strings, 0x10000);
        let short = strings.len() as u32;
        strings.extend_from_slice(b"\x02\x02ok\0");
        let data = pool_with_offsets(&[long, short], &strings);
        for (allowance, length, remaining) in [(0, 0, 0), (1, 0, 0), (2, 0x10000, 0), (3, 0x10000, 1)] {
            let mut budget = PoolBudget { recovery_left: allowance, ..PoolBudget::new(data.len()) };
            let parsed = StringPool::parse_with_budget(&data, 0, &mut budget).unwrap();
            assert_eq!(budget.recovery_left, remaining);
            assert_eq!(parsed.get(0).map(str::len), Some(length));
            assert_eq!(parsed.get(1), Some("ok"));
            assert_eq!(parsed.recovery_omitted, usize::from(length == 0));
        }
    }

    #[test]
    fn cesu8_surrogate_pairs_decode_to_astral_characters() {
        let data = pool_with_offsets(&[0], b"\x04\x08a\xed\xa0\xbd\xed\xb8\x80b\x00");
        let pool = StringPool::parse(&data, 0).unwrap();
        assert_eq!(pool.get(0), Some("a😀b"));
        assert_eq!(pool.get(0).map(str::chars).map(Iterator::count), Some(3));
    }

    #[test]
    fn overlong_utf8_pool_sequences_decode_to_replacement_characters() {
        // Overlong 3-byte (E0 80 80) and 4-byte (F0 80 80 80) forms of U+0000 are invalid UTF-8;
        // each byte becomes U+FFFD, as `String::from_utf8_lossy` does, instead of a NUL.
        let r = '\u{fffd}';
        for overlong in [&b"\xe0\x80\x80"[..], b"\xe0\x9f\xbf", b"\xf0\x80\x80\x80", b"\xf0\x8f\xbf\xbf"] {
            let bytes = [b"a", overlong, b"b"].concat();
            let want: String = std::iter::once('a').chain(std::iter::repeat_n(r, overlong.len())).chain(std::iter::once('b')).collect();
            assert_eq!(cesu8_to_string(&bytes), want, "{overlong:02x?}");
            assert_eq!(cesu8_to_string(&bytes), String::from_utf8_lossy(&bytes), "{overlong:02x?}");
        }
        // Through the pool: the overlong form never yields a NUL.
        let data = pool_with_offsets(&[0], b"\x05\x05a\xe0\x80\x80b\x00");
        let pool = StringPool::parse(&data, 0).unwrap();
        assert_eq!(pool.get(0), Some("a\u{fffd}\u{fffd}\u{fffd}b"));
        // The shortest 3-byte and 4-byte forms and CESU-8 surrogate pairs still decode.
        assert_eq!(cesu8_to_string(b"\xe0\xa0\x80\xf0\x90\x80\x80\xed\xa0\xbd\xed\xb8\x80"), "\u{800}\u{10000}\u{1f600}");
    }

    #[test]
    fn malformed_pool_sequences_get_the_same_replacements_as_from_utf8_lossy() {
        for bad in [
            &b"\xed\xa0\x80"[..],
            b"\xed\xb8\x80",
            b"\xed\xa0\xbd\x41",
            b"\xe2\x82A",
            b"\xe2\x82",
            b"\xe2",
            b"\xf0\x9f\x98A",
            b"\xf0\x9f\x98",
            b"\xf0\x9f",
            b"\xf4\x90\x80\x80",
            b"\xc3A",
            b"\xc0\x80",
            b"\xff\xfe",
        ] {
            let bytes = [b"a", bad, b"b"].concat();
            assert_eq!(cesu8_to_string(&bytes), String::from_utf8_lossy(&bytes), "{bad:02x?}");
        }
    }

    #[test]
    fn short_strings_and_out_of_bounds_candidates_spend_no_recovery_probes() {
        let data = pool_with_offsets(&[0, 5], b"\x80\0\x80\0x\x02\x02ok\0");
        let mut budget = PoolBudget { recovery_left: 7, ..PoolBudget::new(data.len()) };
        let parsed = StringPool::parse_with_budget(&data, 0, &mut budget).unwrap();
        assert_eq!(budget.recovery_left, 7);
        assert_eq!(parsed.get(0), Some(""));
        assert_eq!(parsed.get(1), Some("ok"));
        assert_eq!(parsed.recovery_omitted, 0);
    }

    /// A pool whose first `repeated` strings spend three recovery probes each, then a string that
    /// needs one, then "ok".
    fn utf8_recovery_pool(repeated: usize) -> Vec<u8> {
        let mut strings = vec![b'x'; 2 * 0x8000 + 16];
        strings[..4].copy_from_slice(&[0x80, 0, 0x80, 0]);
        let long = append_legacy_ascii(&mut strings, 0x8000);
        let short = strings.len() as u32;
        strings.extend_from_slice(b"\x02\x02ok\0");
        // Offset zero has three in-bounds extra candidates, all nonzero.
        let mut offsets = vec![0; repeated];
        offsets.extend([long, short]);
        pool_with_offsets(&offsets, &strings)
    }

    fn utf8_recovery_exhausted_pool() -> (Vec<u8>, usize) {
        let repeated = MAX_RECOVERY_PROBES / 3 + 1;
        (utf8_recovery_pool(repeated), repeated)
    }

    #[test]
    fn default_pool_budget_stops_repeated_recovery_before_later_long_strings() {
        let (data, repeated) = utf8_recovery_exhausted_pool();
        let parsed = StringPool::parse(&data, 0).unwrap();
        assert_eq!(parsed.declared, repeated + 2);
        assert_eq!(parsed.strings.len(), repeated + 2);
        assert!(parsed.strings[..repeated].iter().all(String::is_empty));
        assert_eq!(parsed.get(repeated as u32), Some(""));
        assert_eq!(parsed.get((repeated + 1) as u32), Some("ok"));
        assert!(parsed.recovery_omitted > 0);
    }

    #[test]
    fn xml_and_resource_tables_disclose_recovery_omissions() {
        let (pool, repeated) = utf8_recovery_exhausted_pool();
        let short_index = (repeated + 1) as u32;
        {
            let doc = parse(&pool_container(RES_XML, 8, &pool)).unwrap();
            assert!(doc.truncated);
            assert!(doc.warnings.iter().any(|w| w.contains("string pool") && w.contains("UTF-8 recovery budget")));
            assert_eq!(doc.pool.get(short_index), Some("ok"));
            assert!(doc.pool.recovery_omitted > 0);
        }
        let table = crate::arsc::parse(&pool_container(2, 12, &pool), crate::arsc::Limits::default()).unwrap();
        assert!(table.truncated);
        assert!(table.warnings.iter().any(|w| w.contains("global string pool") && w.contains("UTF-8 recovery budget")));
        for (field, label) in [(268, "type"), (276, "key")] {
            let mut package = pool_container(0x0200, 288, &pool);
            package[8..12].copy_from_slice(&0x7fu32.to_le_bytes());
            package[field..field + 4].copy_from_slice(&288u32.to_le_bytes());
            let table = crate::arsc::parse(&pool_container(2, 12, &package), crate::arsc::Limits::default()).unwrap();
            assert!(table.truncated, "{label}");
            assert!(
                table.warnings.iter().any(|w| w.contains(&format!("{label} string pool")) && w.contains("UTF-8 recovery budget")),
                "{label}: {:?}",
                table.warnings
            );
        }
    }

    /// A resource table whose global pool is `global` and whose package has a type and a key pool.
    fn table_of_pools(global: &[u8], types: &[u8], keys: &[u8]) -> crate::arsc::Table {
        let mut package = pool_container(0x0200, 288, &[types, keys].concat());
        package[268..272].copy_from_slice(&288u32.to_le_bytes());
        package[276..280].copy_from_slice(&(288 + types.len() as u32).to_le_bytes());
        crate::arsc::parse(&pool_container(2, 12, &[global, &package].concat()), crate::arsc::Limits::default()).unwrap()
    }

    #[test]
    fn the_pools_of_a_file_share_the_byte_budget() {
        // The first pool decodes the whole 64 MiB, so the string of a later one does not fit.
        let (spent, small) = (shared_ascii_pool(true, 4096), shared_ascii_pool(true, 1));
        let capped = "string pool was capped at 0 of 1 strings";

        let doc = parse(&pool_container(RES_XML, 8, &small)).unwrap();
        assert!(!doc.truncated, "{:?}", doc.warnings);
        assert_eq!(doc.pool.get(0).map(str::len), Some(16_384));
        let doc = parse(&pool_container(RES_XML, 8, &[&spent[..], &small].concat())).unwrap();
        assert!(doc.truncated);
        assert_eq!(doc.warnings, [capped]);
        assert_eq!(doc.pool.get(0), None);

        let table = table_of_pools(&small, &small, &small);
        assert!(!table.truncated, "{:?}", table.warnings);
        let table = table_of_pools(&spent, &small, &small);
        assert!(table.truncated);
        assert_eq!(table.warnings, [format!("package : type {capped}"), format!("package : key {capped}")]);
    }

    #[test]
    fn a_file_may_decode_three_times_its_size() {
        for (file_size, bytes) in [(8, BASE_POOL_BYTES), (BASE_POOL_BYTES, 3 * BASE_POOL_BYTES)] {
            let mut budget = PoolBudget::new(file_size);
            assert_eq!(budget.take(bytes + 1), None, "a string that does not fit is not charged");
            assert_eq!(budget.take(bytes), Some(()));
            assert_eq!(budget.take(1), None);
        }
    }

    #[test]
    fn a_large_pool_makes_room_for_the_pools_before_it() {
        // The first pool decodes 64 MiB. The file is large enough for the string of the second
        // one, because of a third that comes after both.
        let (spent, small) = (shared_ascii_pool(true, 4096), shared_ascii_pool(true, 1));
        let mut strings = b"\x02\x02ok\0".to_vec();
        strings.resize(BASE_POOL_BYTES / 3 + 16_384, 0);
        let large = pool_with_offsets(&[0], &strings);

        let doc = parse(&pool_container(RES_XML, 8, &[&spent[..], &small, &large].concat())).unwrap();
        assert!(!doc.truncated, "{:?}", doc.warnings);
        assert_eq!(doc.pool.get(0), Some("ok"));

        let table = table_of_pools(&spent, &small, &large);
        assert!(!table.truncated, "{:?}", table.warnings);
    }

    #[test]
    fn a_pool_does_not_use_what_the_rest_of_the_file_allows() {
        let mut budget = PoolBudget::new(BASE_POOL_BYTES);
        let pool = StringPool::parse_with_budget(&shared_ascii_pool(true, 4097), 0, &mut budget).unwrap();
        assert_eq!(pool.strings.len(), 4096);
    }

    #[test]
    fn the_pools_of_a_file_share_the_utf8_recovery_budget() {
        let (spent, _) = utf8_recovery_exhausted_pool();
        let mut strings = Vec::new();
        let long = append_legacy_ascii(&mut strings, 0x8000);
        let small = pool_with_offsets(&[long], &strings);
        let omitted = "string pool omitted 1 strings after the UTF-8 recovery budget was exhausted";

        let doc = parse(&pool_container(RES_XML, 8, &small)).unwrap();
        assert_eq!(doc.pool.get(0).map(str::len), Some(0x8000));
        let doc = parse(&pool_container(RES_XML, 8, &[&spent[..], &small].concat())).unwrap();
        assert_eq!(doc.pool.get(0), Some(""));
        assert_eq!(doc.warnings.last().map(String::as_str), Some(omitted));

        assert!(!table_of_pools(&small, &small, &small).truncated);
        let warnings = table_of_pools(&spent, &small, &small).warnings;
        assert_eq!(warnings[1..], [format!("package : type {omitted}"), format!("package : key {omitted}")]);
        let warnings = table_of_pools(&small, &spent, &small).warnings;
        assert_eq!(warnings[1..], [format!("package : key {omitted}")]);
    }

    #[test]
    fn a_pool_that_holds_both_the_types_and_the_keys_is_decoded_once() {
        let table = |pool: &[u8]| {
            let mut package = pool_container(0x0200, 288, pool);
            for field in [268, 276] {
                package[field..field + 4].copy_from_slice(&288u32.to_le_bytes());
            }
            crate::arsc::parse(&pool_container(2, 12, &package), crate::arsc::Limits::default()).unwrap()
        };
        // Just over half of the recovery budget, so a second decode would leave a string out.
        let repeated = MAX_RECOVERY_PROBES / 6 + 1;
        let whole = table(&utf8_recovery_pool(repeated));
        assert!(!whole.truncated, "{:?}", whole.warnings);
        assert_eq!(whole.packages[0].keys, repeated + 2);

        let partial = table(&utf8_recovery_exhausted_pool().0);
        assert_eq!(partial.warnings.len(), 1, "{:?}", partial.warnings);
        assert!(partial.warnings[0].starts_with("package : type and key string pool omitted"), "{:?}", partial.warnings);
    }

    #[test]
    fn a_document_keeps_a_bounded_number_of_warnings() {
        // An element that declares one attribute and stores none, and a string pool with a short header.
        let mut start = start_event(u32::MAX, u32::MAX, &[]);
        start[28..30].copy_from_slice(&1u16.to_le_bytes());
        let element = [start, event(XML_END_ELEMENT, &[u32::MAX, u32::MAX])].concat();
        let pool = vec![1u8, 0, 8, 0, 8, 0, 0, 0];
        for (what, damaged) in [("attributes", element), ("string pools", pool)] {
            let one = parse(&pool_container(RES_XML, 8, &damaged)).unwrap();
            assert!(one.truncated, "{what}");
            assert_eq!(one.warnings.len(), 1, "{what}: {:?}", one.warnings);

            let chunks = damaged.repeat(2 * MAX_WARNINGS);
            let doc = parse(&pool_container(RES_XML, 8, &chunks)).unwrap();
            assert_eq!(doc.warnings.len(), MAX_WARNINGS + 1, "{what}");
            assert_eq!(doc.warnings.last().map(String::as_str), Some(WARNINGS_OMITTED), "{what}");

            // The reason that decoding stopped is kept after a full list.
            let doc = parse(&pool_container(RES_XML, 8, &[chunks, vec![0; 8]].concat())).unwrap();
            assert_eq!(doc.warnings.len(), MAX_WARNINGS + 2, "{what}");
            assert!(doc.warnings.last().is_some_and(|w| w.starts_with("unreadable chunk")), "{what}");
        }
    }

    #[test]
    fn a_partial_string_pool_adds_no_warning_to_a_full_list() {
        let parse_table = |chunks: &[u8]| crate::arsc::parse(&pool_container(2, 12, chunks), crate::arsc::Limits::default()).unwrap();
        // String pools whose header is too short, each of which adds a warning until the list is full.
        let damaged = [1u8, 0, 8, 0, 8, 0, 0, 0].repeat(2000);
        let full = parse_table(&damaged);
        assert!(full.warnings.len() < 2000, "{} warnings", full.warnings.len());

        let (pool, _) = utf8_recovery_exhausted_pool();
        let package = |field: usize| {
            let mut package = pool_container(0x0200, 288, &pool);
            package[field..field + 4].copy_from_slice(&288u32.to_le_bytes());
            package
        };
        for (what, partial) in [("global", pool.clone()), ("type", package(268)), ("key", package(276))] {
            assert!(!parse_table(&partial).warnings.is_empty(), "{what}: the pool alone is reported");
            assert_eq!(parse_table(&[damaged.clone(), partial].concat()).warnings, full.warnings, "{what}");
        }
    }

    #[test]
    fn xml_value_budget_omits_long_copies_and_keeps_a_later_short_value() {
        let long = "x".repeat(16);
        let attrs = vec![
            fx::AxAttr { name: "a", res_id: None, val: fx::AxVal::Str(&long) },
            fx::AxAttr { name: "b", res_id: None, val: fx::AxVal::Str(&long) },
            fx::AxAttr { name: "c", res_id: None, val: fx::AxVal::Str("ok") },
        ];
        let bytes = fx::axml(&[fx::AxNode::Start("root", attrs), fx::AxNode::End("root")]);
        let complete = parse(&bytes).unwrap();
        assert!(!complete.truncated);
        let Node::Start { attributes, .. } = complete.nodes.iter().find(|n| matches!(n, Node::Start { name, .. } if name == "root")).unwrap() else {
            panic!("expected the root start");
        };
        assert_eq!(
            attributes.iter().map(|a| (a.name.as_str(), a.value.as_str())).collect::<Vec<_>>(),
            [("a", long.as_str()), ("b", long.as_str()), ("c", "ok")]
        );

        let partial = parse_with_limits(&bytes, MAX_NODES, MAX_DEPTH, 20, MAX_RETAINED_NAME_BYTES).unwrap();
        assert!(partial.truncated);
        assert!(partial.warnings.iter().any(|w| w.contains("value budget")));
        let Node::Start { attributes, .. } = partial.nodes.iter().find(|n| matches!(n, Node::Start { name, .. } if name == "root")).unwrap() else {
            panic!("expected the root start");
        };
        assert_eq!(
            attributes.iter().map(|a| (a.name.as_str(), a.value.as_str())).collect::<Vec<_>>(),
            [("a", long.as_str()), ("b", ""), ("c", "ok")]
        );
    }

    /// One XML event chunk: the 16-byte node header, then `fields`.
    fn event(kind: u16, fields: &[u32]) -> Vec<u8> {
        let mut data = vec![0; 16];
        data[..2].copy_from_slice(&kind.to_le_bytes());
        data[2..4].copy_from_slice(&16u16.to_le_bytes());
        data[4..8].copy_from_slice(&(16 + 4 * fields.len() as u32).to_le_bytes());
        data.extend(fields.iter().flat_map(|f| f.to_le_bytes()));
        data
    }

    /// A start element. Each attribute is a namespace, a name and a string value, as pool indices.
    fn start_event(ns: u32, name: u32, attributes: &[[u32; 3]]) -> Vec<u8> {
        let mut fields = vec![ns, name, 20 | (20 << 16), attributes.len() as u32, 0];
        for &[ns, name, value] in attributes {
            fields.extend([ns, name, value, 8 | (0x03 << 24), value]);
        }
        event(XML_START_ELEMENT, &fields)
    }

    fn xml_document(pool: Vec<u8>, events: &[Vec<u8>]) -> Vec<u8> {
        pool_container(RES_XML, 8, &[pool, events.concat()].concat())
    }

    /// The bytes of every namespace, element and attribute name a document holds.
    fn name_bytes(doc: &Document) -> usize {
        let of_nodes = doc.nodes.iter().map(|n| match n {
            Node::Namespace { prefix, uri } => prefix.len() + uri.len(),
            Node::Start { name, namespace, attributes, .. } => {
                let of_attributes = attributes.iter().map(|a| a.name.len() + a.namespace.as_ref().map_or(0, String::len));
                name.len() + namespace.as_ref().map_or(0, String::len) + of_attributes.sum::<usize>()
            }
            Node::End { name, .. } => name.len(),
            Node::Text { .. } => 0,
        });
        of_nodes.sum::<usize>() + doc.namespaces.iter().map(|(p, u)| p.len() + u.len()).sum::<usize>()
    }

    #[test]
    fn a_name_budget_keeps_the_events_before_the_name_that_does_not_fit() {
        let pool = fx::string_pool(&["p", "urn:long", "element", "attribute", "a value", ""], false);
        let bytes = xml_document(
            pool,
            &[
                event(XML_START_NS, &[0, 1]),
                start_event(1, 2, &[[1, 3, 4], [u32::MAX, 3, 4], [1, 5, 4]]),
                event(XML_CDATA, &[4, 0, 0]),
                event(XML_END_ELEMENT, &[1, 2]),
                event(XML_END_NS, &[0, 1]),
            ],
        );
        let with = |names| parse_with_limits(&bytes, MAX_NODES, MAX_DEPTH, MAX_RETAINED_VALUE_BYTES, names).unwrap();
        let complete = with(usize::MAX);
        assert!(!complete.truncated, "{:?}", complete.warnings);
        assert_eq!(complete.nodes.len(), 4);
        let needed = name_bytes(&complete);
        assert_eq!(with(needed), complete);
        for budget in 0..needed {
            let partial = with(budget);
            assert!(partial.truncated, "budget {budget}");
            assert!(partial.warnings.iter().any(|w| w.contains("name budget")), "budget {budget}: {:?}", partial.warnings);
            assert!(name_bytes(&partial) <= budget, "budget {budget}: kept {}", name_bytes(&partial));
            assert!(partial.nodes.len() < complete.nodes.len(), "budget {budget}");
            assert_eq!(partial.nodes, complete.nodes[..partial.nodes.len()], "budget {budget}");
        }
    }

    #[test]
    fn a_pool_entry_named_by_every_event_spends_the_default_name_budget() {
        let mut strings = Vec::new();
        let long = append_legacy_ascii(&mut strings, 0x7fff);
        // Each event is 24 bytes of the file and would keep 32 KiB.
        let events = vec![event(XML_START_NS, &[u32::MAX, 0]); 2 * MAX_RETAINED_NAME_BYTES / 0x7fff];
        let doc = parse(&xml_document(pool_with_offsets(&[long], &strings), &events)).unwrap();
        assert!(doc.truncated);
        assert!(doc.warnings.iter().any(|w| w.contains("name budget")), "{:?}", doc.warnings);
        assert!(!doc.nodes.is_empty());
        assert!(name_bytes(&doc) <= MAX_RETAINED_NAME_BYTES);
    }

    #[test]
    fn a_warning_quotes_only_the_start_of_a_long_element_name() {
        let name = "é".repeat(5_000);
        let mut start = start_event(u32::MAX, 0, &[]);
        // One attribute declared, none stored.
        start[28..30].copy_from_slice(&1u16.to_le_bytes());
        let doc = parse(&xml_document(fx::string_pool(&[&name], false), &[start])).unwrap();
        let warning = doc.warnings.iter().find(|w| w.contains("runs past its chunk")).unwrap();
        assert!(warning.starts_with("element éé"), "{warning}");
        assert!(warning.len() < name.len() / 10, "{} bytes", warning.len());
    }

    #[test]
    fn damaged_documents_parse_and_render_within_their_budgets() {
        craft_testkit::hostile::hammer(&craft_testkit::hostile::HammerConfig::new("android binary XML", 2_000), &fx::manifest_axml(), |data| {
            if let Ok(doc) = parse_with_limits(data, MAX_NODES, MAX_DEPTH, 256, 1_024) {
                assert!(name_bytes(&doc) <= 1_024);
                doc.to_xml(4_096);
            }
        });
    }

    fn chunk_at(data: &[u8], kind: u16) -> usize {
        let r = Reader::new(data);
        let mut pos = 8;
        loop {
            let (t, _, n) = chunk(&r, pos).unwrap();
            if t == kind {
                return pos;
            }
            pos += n;
        }
    }

    #[test]
    fn namespace_extensions_follow_the_declared_header() {
        let mut data = fx::manifest_axml();
        let pos = chunk_at(&data, XML_START_NS);
        data.splice(pos + 16..pos + 16, [0xff; 4]);
        data[pos + 2..pos + 4].copy_from_slice(&20u16.to_le_bytes());
        data[pos + 4..pos + 8].copy_from_slice(&28u32.to_le_bytes());
        let len = data.len() as u32;
        data[4..8].copy_from_slice(&len.to_le_bytes());
        let doc = parse(&data).unwrap();
        assert!(doc.warnings.is_empty());
        assert_eq!(doc.namespaces[0], ("android".into(), ANDROID_NS.into()));
    }

    #[test]
    fn extended_attribute_strides_keep_each_manifest_value() {
        let mut data = fx::manifest_axml();
        let pos = chunk_at(&data, XML_START_ELEMENT);
        let ext = pos + 16;
        // The fixture writes three 20-byte attributes with 8-byte typed values.
        for index in (1..=3).rev() {
            let end = ext + 20 + index * 20;
            data.splice(end..end, [0xff; 4]);
        }
        data[ext + 10..ext + 12].copy_from_slice(&24u16.to_le_bytes());
        data[pos + 4..pos + 8].copy_from_slice(&(36 + 3 * 24u32).to_le_bytes());
        let len = data.len() as u32;
        data[4..8].copy_from_slice(&len.to_le_bytes());

        let doc = parse(&data).unwrap();
        assert!(!doc.truncated);
        assert!(doc.warnings.is_empty(), "{:?}", doc.warnings);
        let Node::Start { attributes, .. } = &doc.nodes[1] else {
            panic!("expected the manifest start after the namespace");
        };
        let pairs: Vec<_> = attributes.iter().map(|a| (a.name.as_str(), a.value.as_str())).collect();
        assert_eq!(pairs, [("package", fx::PACKAGE), ("versionCode", "42"), ("versionName", "1.2.3")]);
    }

    #[test]
    fn dropping_a_close_event_marks_the_document_partial() {
        let bytes = fx::axml(&[fx::AxNode::Start("root", vec![]), fx::AxNode::End("root")]);
        let complete = parse_with_limits(&bytes, 3, 1, MAX_RETAINED_VALUE_BYTES, MAX_RETAINED_NAME_BYTES).unwrap();
        assert!(!complete.truncated);
        assert!(matches!(complete.nodes.last(), Some(Node::End { depth: 0, .. })));

        let partial = parse_with_limits(&bytes, 2, 1, MAX_RETAINED_VALUE_BYTES, MAX_RETAINED_NAME_BYTES).unwrap();
        assert!(partial.truncated);
        assert_eq!(partial.nodes, complete.nodes[..2]);
    }

    #[test]
    fn nesting_limit_keeps_an_exact_prefix_instead_of_saturating_depth() {
        let bytes =
            fx::axml(&[fx::AxNode::Start("root", vec![]), fx::AxNode::Start("child", vec![]), fx::AxNode::End("child"), fx::AxNode::End("root")]);
        let complete = parse_with_limits(&bytes, 5, 2, MAX_RETAINED_VALUE_BYTES, MAX_RETAINED_NAME_BYTES).unwrap();
        assert!(!complete.truncated);
        assert!(matches!(complete.nodes[3], Node::End { depth: 1, .. }));
        assert!(matches!(complete.nodes[4], Node::End { depth: 0, .. }));

        let partial = parse_with_limits(&bytes, 5, 1, MAX_RETAINED_VALUE_BYTES, MAX_RETAINED_NAME_BYTES).unwrap();
        assert!(partial.truncated);
        assert_eq!(partial.nodes, complete.nodes[..2]);
    }

    #[test]
    fn to_xml_emits_duplicate_namespace_declarations_once() {
        let doc = Document {
            nodes: vec![
                Node::Namespace { prefix: "android".into(), uri: ANDROID_NS.into() },
                Node::Namespace { prefix: "android".into(), uri: ANDROID_NS.into() },
                Node::Start { depth: 0, name: "root".into(), namespace: None, line: 0, attributes: vec![] },
                Node::End { depth: 0, name: "root".into() },
            ],
            namespaces: vec![("android".into(), ANDROID_NS.into())],
            ..Default::default()
        };
        let xml = doc.to_xml(1_000_000);
        assert_eq!(xml.matches("xmlns:android=").count(), 1);
    }

    #[test]
    fn to_xml_declares_rebound_prefixes_on_their_own_scope() {
        let u1 = "http://example.com/one";
        let u2 = "http://example.com/two";
        let doc = Document {
            nodes: vec![
                Node::Namespace { prefix: "foo".into(), uri: u1.into() },
                Node::Start { depth: 0, name: "root".into(), namespace: None, line: 0, attributes: vec![] },
                Node::Namespace { prefix: "foo".into(), uri: u2.into() },
                Node::Start { depth: 1, name: "child".into(), namespace: None, line: 0, attributes: vec![] },
                Node::End { depth: 1, name: "child".into() },
                Node::End { depth: 0, name: "root".into() },
            ],
            namespaces: vec![("foo".into(), u1.into()), ("foo".into(), u2.into())],
            ..Default::default()
        };
        let xml = doc.to_xml(1_000_000);
        // The outer declaration carries the first URI, the inner one carries the
        // second, so attributes resolve to the right namespace in each scope.
        assert!(xml.contains("<root xmlns:foo=\"http://example.com/one\">"));
        assert!(xml.contains("<child xmlns:foo=\"http://example.com/two\">"));
        assert_eq!(xml.matches("xmlns:foo=").count(), 2);
    }

    fn ns_attr(uri: &str) -> Attribute {
        Attribute {
            namespace: Some(uri.into()),
            name: "k".into(),
            resource_id: None,
            value: "v".into(),
            value_type: "string",
            raw: ResValue { data_type: 0, data: 0 },
        }
    }

    #[test]
    fn to_xml_attribute_prefixes_come_from_the_scope_of_the_element() {
        let u1 = "urn:1";
        let u2 = "urn:2";
        let start = |depth, name: &str, attributes| Node::Start { depth, name: name.into(), namespace: None, line: 0, attributes };
        // Siblings bind different prefixes to the same URI.
        let doc = Document {
            nodes: vec![
                start(0, "root", vec![]),
                Node::Namespace { prefix: "x".into(), uri: u1.into() },
                start(1, "a", vec![ns_attr(u1)]),
                Node::End { depth: 1, name: "a".into() },
                Node::Namespace { prefix: "y".into(), uri: u1.into() },
                start(1, "b", vec![ns_attr(u1)]),
                Node::End { depth: 1, name: "b".into() },
                Node::End { depth: 0, name: "root".into() },
            ],
            namespaces: vec![("x".into(), u1.into()), ("y".into(), u1.into())],
            ..Default::default()
        };
        let xml = doc.to_xml(1_000_000);
        assert!(xml.contains("<a xmlns:x=\"urn:1\" x:k=\"v\">"), "{xml}");
        assert!(xml.contains("<b xmlns:y=\"urn:1\" y:k=\"v\">"), "{xml}");

        // A descendant swaps two prefixes.
        let doc = Document {
            nodes: vec![
                Node::Namespace { prefix: "foo".into(), uri: u1.into() },
                Node::Namespace { prefix: "bar".into(), uri: u2.into() },
                start(0, "root", vec![ns_attr(u1), ns_attr(u2)]),
                Node::Namespace { prefix: "foo".into(), uri: u2.into() },
                Node::Namespace { prefix: "bar".into(), uri: u1.into() },
                start(1, "child", vec![ns_attr(u1), ns_attr(u2)]),
                Node::End { depth: 1, name: "child".into() },
                Node::End { depth: 0, name: "root".into() },
            ],
            namespaces: vec![("foo".into(), u1.into()), ("bar".into(), u2.into())],
            ..Default::default()
        };
        let xml = doc.to_xml(1_000_000);
        assert!(xml.contains(" foo:k=\"v\" bar:k=\"v\">\n  <child"), "{xml}");
        assert!(xml.contains("<child xmlns:foo=\"urn:2\" xmlns:bar=\"urn:1\" bar:k=\"v\" foo:k=\"v\">"), "{xml}");
    }

    #[test]
    fn to_xml_writes_names_that_are_not_xml_names_without_adding_markup() {
        let forged = "a><uses-permission android:name=\"x\"/><b";
        let mut attribute = ns_attr("urn:1");
        attribute.name = "k=\"\" other".into();
        attribute.value = "tab\t<&>\"\u{1}".into();
        let doc = Document {
            nodes: vec![
                Node::Namespace { prefix: "p q".into(), uri: "urn:1".into() },
                Node::Start { depth: 0, name: forged.into(), namespace: None, line: 0, attributes: vec![attribute] },
                Node::Text { depth: 1, text: "</b>\u{1}".into() },
                Node::End { depth: 0, name: forged.into() },
            ],
            ..Default::default()
        };
        let xml = doc.to_xml(usize::MAX);
        let root = craft_xml::parse(xml.as_bytes()).unwrap();
        assert!(root.name.starts_with("a_x003E__x003C_uses-permission_x0020_android_x003A_name"), "{xml}");
        assert_eq!(root.elements().count(), 0, "{xml}");
        assert_eq!(root.text().trim(), "</b>");
        let attrs: Vec<_> = root.attrs.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        assert_eq!(attrs, [("xmlns:p_x0020_q", "urn:1"), ("p_x0020_q:k_x003D__x0022__x0022__x0020_other", "tab\t<&>\"")]);
    }

    #[test]
    fn xml_names_keep_valid_names_and_never_merge_two() {
        for name in ["uses-permission", "com.example.View", "_x", "_xyz", "größe", "\u{fffd}"] {
            assert_eq!(xml_name(name), name);
        }
        // Each is a different name, though dropping or replacing characters would make some equal.
        let names = ["a", "a ", "a<", "a_x003C_", "a_x005F_x003C_", "a:b", "ab", "1a", "a\u{1f600}<", "-", "_", "xmlns", "_x0078_mlns", "\u{0}"];
        let written: BTreeSet<String> = names.iter().map(|n| xml_name(n).into_owned()).collect();
        assert_eq!(written.len(), names.len(), "{written:?}");
        for name in &written {
            assert!(is_name(name) && !name.contains(':') && name != "xmlns", "{name}");
        }
        assert_eq!(xml_name(""), "_");
    }

    #[test]
    fn to_xml_declares_an_empty_prefix_as_the_default_namespace() {
        let start = |depth, name: &str| Node::Start {
            depth,
            name: name.into(),
            namespace: Some("urn:1".into()),
            line: 0,
            attributes: vec![ns_attr("urn:1")],
        };
        let doc = Document {
            nodes: vec![
                Node::Namespace { prefix: String::new(), uri: "urn:1".into() },
                start(0, "root"),
                Node::Namespace { prefix: "p".into(), uri: "urn:1".into() },
                start(1, "child"),
                Node::End { depth: 1, name: "child".into() },
                Node::End { depth: 0, name: "root".into() },
            ],
            ..Default::default()
        };
        let xml = doc.to_xml(usize::MAX);
        // A default namespace does not apply to an attribute, so it gets a prefix of its own.
        assert!(xml.contains("<root xmlns=\"urn:1\" xmlns:ns0=\"urn:1\" ns0:k=\"v\">"), "{xml}");
        assert!(xml.contains("<child xmlns:p=\"urn:1\" p:k=\"v\">"), "{xml}");
    }

    /// `xml` read by a strict parser, each name with the prefix `namespaces` has for its URI.
    fn read_strict(xml: &str, namespaces: &[(&str, &str)]) -> craft_xml::El {
        craft_xml::Options::canonical(&craft_xml::Canonical::new(namespaces)).strict().parse(xml.as_bytes()).unwrap()
    }

    fn attr_names(el: &craft_xml::El) -> Vec<&str> {
        el.attrs.iter().map(|(k, _)| k.as_str()).collect()
    }

    #[test]
    fn to_xml_keeps_the_namespace_of_attributes_no_prefix_is_bound_to() {
        let start = |depth, name: &str, attributes| Node::Start { depth, name: name.into(), namespace: Some("urn:1".into()), line: 0, attributes };
        let doc = Document {
            nodes: vec![
                Node::Namespace { prefix: String::new(), uri: "urn:1".into() },
                // The document's own `ns0` must keep its meaning, here and in the child.
                Node::Namespace { prefix: "ns0".into(), uri: "urn:2".into() },
                // `urn:1` has only the default binding and `urn:3` has none. An empty URI is no namespace.
                start(0, "root", vec![ns_attr(""), ns_attr("urn:1"), ns_attr("urn:2"), ns_attr("urn:3")]),
                start(1, "child", vec![ns_attr("urn:3"), ns_attr("urn:2"), ns_attr(XML_NS)]),
                Node::End { depth: 1, name: "child".into() },
                Node::End { depth: 0, name: "root".into() },
            ],
            ..Default::default()
        };
        let xml = doc.to_xml(usize::MAX);
        let root = read_strict(&xml, &[("one", "urn:1"), ("two", "urn:2"), ("three", "urn:3")]);
        assert_eq!(attr_names(&root), ["k", "one:k", "two:k", "three:k"], "{xml}");
        let child = root.child("one:child").unwrap();
        assert_eq!(attr_names(child), ["three:k", "two:k", "xml:k"], "{xml}");
    }

    #[test]
    fn to_xml_keeps_namespaces_that_xml_cannot_declare_apart() {
        // Each is a different URI, though dropping what XML cannot carry would make some equal.
        let uris = ["\u{1}", "urn:1", "urn:1\u{1}", "urn:1_x0001_", "http://www.w3.org/XML/1998/namespace\u{1}", XMLNS_NS];
        let doc = Document {
            nodes: vec![
                Node::Start { depth: 0, name: "root".into(), namespace: None, line: 0, attributes: uris.map(ns_attr).to_vec() },
                Node::End { depth: 0, name: "root".into() },
            ],
            ..Default::default()
        };
        let xml = doc.to_xml(usize::MAX);
        let root = craft_xml::Options::default().strict().parse(xml.as_bytes()).unwrap();
        let declared: BTreeSet<&str> = root.ns_decls().map(|(_, uri)| uri).collect();
        assert_eq!(declared.len(), uris.len(), "{xml}");
        assert!(["", XML_NS, XMLNS_NS].iter().all(|uri| !declared.contains(uri)), "{xml}");
        assert!(declared.contains("urn:1"), "{xml}");
    }

    #[test]
    fn to_xml_keeps_the_namespace_of_elements() {
        let start = |depth, name: &str, uri: Option<&str>, attributes| Node::Start {
            depth,
            name: name.into(),
            namespace: uri.map(str::to_string),
            line: 0,
            attributes,
        };
        let bind = |prefix: &str, uri: &str| Node::Namespace { prefix: prefix.into(), uri: uri.into() };
        let end = |depth, name: &str| Node::End { depth, name: name.into() };
        let doc = Document {
            nodes: vec![
                bind("", "urn:1"),
                bind("p", "urn:2"),
                start(0, "root", Some("urn:1"), vec![]),
                start(1, "named", Some("urn:2"), vec![]),
                end(1, "named"),
                start(1, "none", None, vec![]),
                // The parent ended the default namespace, so this name needs a prefix.
                start(2, "inner", Some("urn:1"), vec![ns_attr("urn:1")]),
                end(2, "inner"),
                end(1, "none"),
                // XML cannot unbind `p` or bind `xml` to another URI.
                bind("p", ""),
                bind("xml", "urn:3"),
                start(1, "last", Some("urn:3"), vec![]),
                end(1, "last"),
                // The default namespace is back after `none`.
                start(1, "after", Some("urn:1"), vec![]),
                end(1, "after"),
                end(0, "root"),
            ],
            ..Default::default()
        };
        let xml = doc.to_xml(usize::MAX);
        let root = read_strict(&xml, &[("one", "urn:1"), ("two", "urn:2"), ("three", "urn:3")]);
        let names: Vec<_> = root.elements().map(|e| e.name.as_str()).collect();
        assert_eq!((root.name.as_str(), names.as_slice()), ("one:root", ["two:named", "none", "three:last", "one:after"].as_slice()), "{xml}");
        let inner = root.child("none").and_then(|e| e.child("one:inner")).unwrap();
        assert_eq!(attr_names(inner), ["one:k"], "{xml}");
        assert_eq!(xml.matches("urn:1").count(), 2, "one declaration for the root and one for `inner`: {xml}");
        assert!(xml.contains("\n  <after>\n") && !xml.contains("xmlns:p=\"\"") && !xml.contains("xmlns:xml="), "{xml}");
    }

    #[test]
    fn to_xml_cost_of_made_prefixes_does_not_grow_with_earlier_elements() {
        let visits = |n: usize| {
            // Every prefix the document binds is one that would be made next.
            let mut nodes: Vec<Node> = (0..n).map(|i| Node::Namespace { prefix: format!("ns{i}"), uri: "urn:own".into() }).collect();
            nodes.push(Node::Start { depth: 0, name: "root".into(), namespace: None, line: 0, attributes: vec![] });
            for i in 0..n {
                let uri = format!("urn:{i}");
                nodes.push(Node::Start { depth: 1, name: "child".into(), namespace: None, line: 0, attributes: vec![ns_attr(&uri)] });
                nodes.push(Node::End { depth: 1, name: "child".into() });
            }
            nodes.push(Node::End { depth: 0, name: "root".into() });
            let doc = Document { nodes, ..Default::default() };
            let (xml, visits) = crate::visits::count(|| doc.to_xml(usize::MAX));
            assert!(xml.contains(&format!("<child xmlns:ns{n}=\"urn:0\" ns{n}:k=\"v\">")));
            visits
        };
        assert_linear_visits(visits(250), visits(2_000));
    }

    #[test]
    fn to_xml_stops_inside_an_element_that_passes_the_byte_limit() {
        let prefix = "p".repeat(1_000);
        let limit = 5_000;
        let start = |attributes| Node::Start { depth: 0, name: "root".into(), namespace: None, line: 0, attributes };
        // Many attributes with a long prefix, then many long declarations.
        let attributes = Document {
            nodes: vec![Node::Namespace { prefix: prefix.clone(), uri: "urn:1".into() }, start(vec![ns_attr("urn:1"); 500])],
            ..Default::default()
        };
        let mut nodes: Vec<Node> = (0..500).map(|i| Node::Namespace { prefix: format!("{prefix}{i}"), uri: "urn:1".into() }).collect();
        nodes.push(start(vec![ns_attr("urn:1")]));
        let declarations = Document { nodes, ..Default::default() };
        for doc in [attributes, declarations] {
            let xml = doc.to_xml(limit);
            assert!(xml.len() > limit && xml.len() < limit + 2 * prefix.len(), "{} bytes", xml.len());
            assert!(xml.ends_with(&format!(">\n{XML_TRUNCATED}")));
            assert_eq!(xml.matches(XML_TRUNCATED).count(), 1);
        }
    }

    /// `big` is the visits for 8x the input of `small`'s: about 8x when each element and attribute
    /// looks only at its own bindings, about 64x when it scans all the others.
    fn assert_linear_visits(small: usize, big: usize) {
        assert!(small > 0, "no binding visits counted");
        assert!(big <= small * 12, "8x the input: {small} -> {big} binding visits");
    }

    #[test]
    fn to_xml_attribute_lookup_does_not_scan_every_binding() {
        let visits = |n: usize| {
            let mut nodes: Vec<Node> = (0..n).map(|i| Node::Namespace { prefix: format!("p{i}"), uri: format!("urn:{i}") }).collect();
            let attributes = (0..n)
                .map(|i| {
                    let mut a = ns_attr(&format!("urn:{}", n - 1 - i));
                    a.name = format!("k{i}");
                    a
                })
                .collect();
            nodes.push(Node::Start { depth: 0, name: "root".into(), namespace: None, line: 0, attributes });
            nodes.push(Node::End { depth: 0, name: "root".into() });
            let doc = Document { nodes, ..Default::default() };
            let (xml, visits) = crate::visits::count(|| doc.to_xml(usize::MAX));
            assert!(xml.contains(&format!(" p{}:k0=\"v\" p{}:k1=\"v\"", n - 1, n - 2)));
            visits
        };
        assert_linear_visits(visits(250), visits(2_000));
    }

    #[test]
    fn to_xml_cost_per_element_does_not_grow_with_earlier_namespace_events() {
        let visits = |n: usize| {
            let mut nodes: Vec<Node> = (0..n).map(|_| Node::Namespace { prefix: "android".into(), uri: ANDROID_NS.into() }).collect();
            nodes.push(Node::Start { depth: 0, name: "root".into(), namespace: None, line: 0, attributes: vec![] });
            for _ in 0..n {
                nodes.push(Node::Start { depth: 1, name: "child".into(), namespace: None, line: 0, attributes: vec![ns_attr(ANDROID_NS)] });
                nodes.push(Node::End { depth: 1, name: "child".into() });
            }
            nodes.push(Node::End { depth: 0, name: "root".into() });
            let doc = Document { nodes, namespaces: vec![("android".into(), ANDROID_NS.into())], ..Default::default() };
            let (xml, visits) = crate::visits::count(|| doc.to_xml(usize::MAX));
            assert_eq!(xml.matches("xmlns:android=").count(), 1);
            assert_eq!(xml.matches("<child android:k=\"v\">").count(), n);
            visits
        };
        assert_linear_visits(visits(250), visits(2_000));
    }

    #[test]
    fn values_format() {
        let p = StringPool { strings: vec!["x".into()], utf8: false, declared: 1, recovery_omitted: 0 };
        assert_eq!(ResValue { data_type: 0x05, data: (16 << 8) | 1 }.format(&p), "16dp");
        assert_eq!(ResValue { data_type: 0x12, data: 0xffff_ffff }.format(&p), "true");
        assert_eq!(ResValue { data_type: 0x1c, data: 0xff00_ff00 }.format(&p), "#ff00ff00");
        assert_eq!(ResValue { data_type: 0x10, data: (-5i32) as u32 }.format(&p), "-5");
        assert_eq!(ResValue { data_type: 0x03, data: 0 }.format(&p), "x");
        assert_eq!(ResValue { data_type: 0x04, data: 1.5f32.to_bits() }.format(&p), "1.5");
    }
}
