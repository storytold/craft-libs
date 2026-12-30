//! Names built from a short list of parts, each a token or typed text, with one serial counter
//! across a list of files: the document name (as is, lower or upper case), a 1- to 6-digit serial
//! number, a serial letter, a date in one of seven digit orders, or text. A save dialog shows the
//! counter's start (the begin number, padded to the serial's width) and an example of the first
//! file's name, and moves the start on after a save.
//!
//! The serial letter counts the files from `a` whatever the begin number (`a`, `b` … `z`, `aa`);
//! the begin number moves only the serial numbers.

use serde::{Deserialize, Serialize};

use crate::limit::NameLimit;
use crate::{NameInput, file_stem, format_date, push_capped, replace_reserved, split_ext};

/// Most digits a serial number part pads to.
pub const MAX_SERIAL_DIGITS: u8 = 6;

/// How a [`NamePart::Name`] writes the document name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum NameCase {
    /// As it is.
    AsIs,
    Lower,
    Upper,
}

/// The digit order of a [`NamePart::Date`]: `m` month, `d` day, `yy` / `yyyy` the year in 2 / 4
/// digits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DateOrder {
    Mmddyy,
    Mmdd,
    Yyyymmdd,
    Yymmdd,
    Yyddmm,
    Ddmmyy,
    Ddmm,
}

impl DateOrder {
    /// Every order, in the order a picker lists them.
    pub const ALL: [DateOrder; 7] =
        [DateOrder::Mmddyy, DateOrder::Mmdd, DateOrder::Yyyymmdd, DateOrder::Yymmdd, DateOrder::Yyddmm, DateOrder::Ddmmyy, DateOrder::Ddmm];

    /// The [`format_date`] format of this order.
    fn format(self) -> &'static str {
        match self {
            DateOrder::Mmddyy => "%m%d%y",
            DateOrder::Mmdd => "%m%d",
            DateOrder::Yyyymmdd => "%Y%m%d",
            DateOrder::Yymmdd => "%y%m%d",
            DateOrder::Yyddmm => "%y%d%m",
            DateOrder::Ddmmyy => "%d%m%y",
            DateOrder::Ddmm => "%d%m",
        }
    }
}

/// One part of a name.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum NamePart {
    /// Typed text, as it is.
    Text(String),
    /// The original name without its extension.
    Name(NameCase),
    /// The serial number, zero-padded to `digits` (1 to [`MAX_SERIAL_DIGITS`]; other values are
    /// taken as the nearest of those).
    Serial { digits: u8 },
    /// The file's place in the list as a letter: `a` … `z`, `aa` … (upper case if `upper`).
    SerialLetter { upper: bool },
    /// The input's date in this digit order.
    Date(DateOrder),
}

impl NamePart {
    /// Every token part (everything but text), in the order a picker lists them.
    pub fn tokens() -> Vec<NamePart> {
        let mut out = vec![NamePart::Name(NameCase::AsIs), NamePart::Name(NameCase::Lower), NamePart::Name(NameCase::Upper)];
        out.extend((1..=MAX_SERIAL_DIGITS).map(|digits| NamePart::Serial { digits }));
        out.push(NamePart::SerialLetter { upper: false });
        out.push(NamePart::SerialLetter { upper: true });
        out.extend(DateOrder::ALL.map(NamePart::Date));
        out
    }
}

fn serial_digits(digits: u8) -> usize {
    usize::from(digits.clamp(1, MAX_SERIAL_DIGITS))
}

/// The width the begin number is shown at: the widest serial number part's, `None` when the parts
/// have no serial number (the begin number then has no effect and its field is off).
pub fn serial_width(parts: &[NamePart]) -> Option<usize> {
    parts
        .iter()
        .filter_map(|p| match p {
            NamePart::Serial { digits } => Some(serial_digits(*digits)),
            _ => None,
        })
        .max()
}

/// The begin number as its field shows it, padded to [`serial_width`] (`7` → `007`); `None` when the
/// parts have no serial number.
pub fn begin_number_text(parts: &[NamePart], begin: u32) -> Option<String> {
    serial_width(parts).map(|w| format!("{begin:0w$}"))
}

/// The begin number after `saved` files were saved from `begin`: the first number not used yet.
pub fn next_begin_number(begin: u32, saved: usize) -> u32 {
    begin.saturating_add(u32::try_from(saved).unwrap_or(u32::MAX))
}

/// `n` (counting from 1) as serial letters: `a` … `z`, `aa`, `ab` … Nothing for 0.
fn letters(mut n: u64, upper: bool) -> String {
    let mut bytes = Vec::new();
    while n > 0 {
        n -= 1;
        let b = b'a' + (n % 26) as u8;
        bytes.push(if upper { b.to_ascii_uppercase() } else { b });
        n /= 26;
    }
    bytes.reverse();
    String::from_utf8(bytes).unwrap_or_default()
}

/// `ext` as a file extension: without its leading dot, reserved characters replaced, dots and
/// whitespace trimmed; empty for none. Not checked for device names: those only matter before the
/// first dot (`photo.aux` is an ordinary file).
fn clean_ext(ext: &str) -> String {
    replace_reserved(ext).trim_matches(|c: char| c == '.' || c.is_whitespace()).to_string()
}

/// The name of the file at `index` (from 0) in a list saved with `parts`, the serial number
/// `serial` and the extension `ext` (with or without its dot; empty for none). Characters a file
/// name can't hold become `-`; parts that come out empty (no parts, or only an empty date) keep the
/// original name. A name too long for a file system has the document name cut to fit;
/// typed text too long alone is cut with all that follows it, the serial number too. `ext` is never
/// cut, so one that leaves no room for a name (250 bytes or more) can give a longer name.
pub fn name_from_parts(parts: &[NamePart], input: &NameInput, serial: u32, index: usize, ext: &str) -> String {
    let (stem, _) = split_ext(&input.file_name);
    let limit = NameLimit::beside(&input.file_name);
    let ext = clean_ext(ext);
    let name = file_stem(stem, limit, &ext, |max| join_parts(parts, input, serial, index, limit, max));
    if ext.is_empty() { name } else { format!("{name}.{ext}") }
}

/// The parts one after the other, the document name cut to `max`.
fn join_parts(parts: &[NamePart], input: &NameInput, serial: u32, index: usize, limit: NameLimit, max: usize) -> String {
    let (stem, _) = split_ext(&input.file_name);
    let mut out = String::new();
    for part in parts {
        let v = match part {
            NamePart::Text(t) => t.clone(),
            NamePart::Name(NameCase::AsIs) => limit.cut(stem, max).to_string(),
            NamePart::Name(NameCase::Lower) => limit.cut(&stem.to_lowercase(), max).to_string(),
            NamePart::Name(NameCase::Upper) => limit.cut(&stem.to_uppercase(), max).to_string(),
            NamePart::Serial { digits } => {
                let w = serial_digits(*digits);
                format!("{serial:0w$}")
            }
            NamePart::SerialLetter { upper } => letters(u64::try_from(index).unwrap_or(u64::MAX).saturating_add(1), *upper),
            NamePart::Date(_) if input.date.is_empty() => String::new(),
            NamePart::Date(order) => format_date(&input.date, order.format()),
        };
        if !push_capped(&mut out, &v) {
            break;
        }
    }
    out
}

/// The names of `inputs` saved in their order with `parts`, one serial counter running from
/// `begin` across the list.
pub fn names_from_parts(parts: &[NamePart], inputs: &[NameInput], begin: u32, ext: &str) -> Vec<String> {
    inputs
        .iter()
        .enumerate()
        .map(|(i, input)| {
            let serial = begin.saturating_add(u32::try_from(i).unwrap_or(u32::MAX));
            name_from_parts(parts, input, serial, i, ext)
        })
        .collect()
}

/// The example line of a save dialog: the name the first file gets.
pub fn example_name(parts: &[NamePart], first: &NameInput, begin: u32, ext: &str) -> String {
    name_from_parts(parts, first, begin, 0, ext)
}
