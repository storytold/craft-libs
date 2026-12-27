//! The settings of a blend, and the link table that names its two objects and its path (R113).

use std::collections::HashMap;

use crate::Error;
use crate::bytes::{Rd, u32_at};
use crate::limits::Budget;
use crate::model::{BlendColors, BlendSteps};

/// The first version whose blends are read.
pub(crate) const FIRST: u16 = 900;
/// The object type of a blend's linked group (R95).
pub(crate) const KIND: u32 = 7;
/// The first version whose record holds the rotation, accelerations and color direction.
const SETTINGS_FROM: u16 = 2300;
/// The most steps the program saves.
const MAX_STEPS: u16 = 999;
/// Where the settings lie in the record: the flags, the rotation, a zero, the color and the object
/// acceleration factors.
const SETTINGS_AT: usize = 44;
const SETTINGS_LEN: usize = 28;

/// The bits of the settings' flags.
const AROUND_THE_HUES: u32 = 0x02;
const HUES_FALL: u32 = 0x10;
const TURN_IN_PLACE: u32 = 0x80;
const SIZES_FOLLOW: u32 = 0x800;
/// Bits that repeat another field or change nothing: an even color and an even object
/// acceleration, and one set in the default record.
const PASSED_OVER: u32 = 0x100 | 0x200 | 0x400;
/// The flags of a blend whose settings are the program's defaults.
const DEFAULT_FLAGS: u32 = TURN_IN_PLACE | PASSED_OVER;

/// The settings that argument 3000 of a blend's `loda` holds, and whether all of them were read.
/// `None` when the step count is missing or is one the program does not save.
pub(crate) fn settings(b: &[u8], version: u16) -> Option<(BlendSteps, bool)> {
    let count = Rd::new(b).u16().filter(|n| (1..=MAX_STEPS).contains(n))?;
    let mut steps = BlendSteps::new(count);
    let record = b.get(SETTINGS_AT..).unwrap_or_default();
    if version < SETTINGS_FROM {
        // No source gives the fields of these versions: anything but the default flags and zeros
        // may be a setting.
        let mut r = Rd::new(record);
        let known = r.u32().map_or_else(|| record.iter().all(|b| *b == 0), |flags| flags == 0 || flags == DEFAULT_FLAGS);
        let rest = record.get(4..).unwrap_or_default();
        return Some((steps, known && rest.iter().take(SETTINGS_LEN - 4).all(|b| *b == 0)));
    }
    let read = read_settings(record, &mut steps);
    Some((steps, read.unwrap_or(false)))
}

/// Reads the settings of version 23 on into `steps`; whether each is one the reader knows, or
/// `None`, with `steps` as it was, when the record ends before them.
fn read_settings(record: &[u8], steps: &mut BlendSteps) -> Option<bool> {
    let mut r = Rd::new(record.get(..SETTINGS_LEN)?);
    let (flags, rotation) = (r.u32()?, r.i32()?);
    r.skip(4)?;
    let (colors, objects) = (r.f64().and_then(acceleration), r.f64().and_then(acceleration));
    steps.rotation = f64::from(rotation) / 1_000_000.0;
    steps.turn_in_place = flags & TURN_IN_PLACE != 0;
    steps.sizes_follow = flags & SIZES_FOLLOW != 0;
    steps.colors = match (flags & AROUND_THE_HUES != 0, flags & HUES_FALL != 0) {
        (false, _) => BlendColors::Direct,
        (true, false) => BlendColors::HuesRising,
        (true, true) => BlendColors::HuesFalling,
    };
    steps.color_acceleration = colors.unwrap_or(0.0);
    steps.object_acceleration = objects.unwrap_or(0.0);
    let known = AROUND_THE_HUES | HUES_FALL | TURN_IN_PLACE | SIZES_FOLLOW | PASSED_OVER;
    Some(flags & !known == 0 && colors.is_some() && objects.is_some())
}

/// The acceleration, from -1 to 1, whose factor is `1.3 ^ (25 a)`; a factor of 0 is one not set.
/// `None` for a factor below 0.
fn acceleration(factor: f64) -> Option<f64> {
    if factor == 0.0 {
        return Some(0.0);
    }
    (factor > 0.0).then(|| (factor.ln() / (25.0 * 1.3_f64.ln())).clamp(-1.0, 1.0))
}

/// Whether the style string of argument 201 sets nothing: `{}`, or sections that are all empty,
/// such as `{"halo":{}}`. It is a u32, the length in characters, then 8-bit or UTF-16 characters.
pub(crate) fn style_is_empty(b: &[u8]) -> bool {
    let Some(text) = b.get(8..) else { return false };
    // A character that is no brace, name or colon is passed over; a value follows its colon.
    let mut after_colon = false;
    let mut opened = false;
    for c in text.iter().filter(|c| **c != 0 && !c.is_ascii_whitespace()) {
        if after_colon && *c != b'{' {
            return false;
        }
        opened |= *c == b'{';
        after_colon = *c == b':';
    }
    opened && !after_colon
}

/// What the link table says of one blend.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Link {
    /// The numbers of the two objects it runs between.
    pub(crate) ends: [u32; 2],
    /// The number of the object whose path its steps follow; 0 when the entry ends before it.
    pub(crate) path: Option<u32>,
}

/// The blends that a link table names.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Links {
    /// By the number of the linked group, the first entry of each.
    pub(crate) by_group: HashMap<u32, Link>,
    /// Whether the header, the offsets and the objects of every entry were read.
    pub(crate) whole: bool,
}

/// The blends of a `lnkt` chunk: a length, the entry count, where the table of entry offsets
/// starts, then the entries. Entries of other links are passed over. Each entry counts toward the
/// chunk limit.
pub(crate) fn links(b: &[u8], budget: &mut Budget) -> Result<Links, Error> {
    let mut out = Links { by_group: HashMap::new(), whole: false };
    let mut head = Rd::at(b, 4);
    let (Some(count), Some(table)) = (head.u32(), head.u32()) else { return Ok(out) };
    let Some(offsets) = b.get(table as usize..) else { return Ok(out) };
    let count = count as usize;
    if count > offsets.len() / 4 || (count != 0 && table < 12) {
        return Ok(out);
    }
    out.whole = true;
    budget.take_chunks(count)?;
    // An entry ends where the next one starts, and the last at the offset after it.
    let mut starts = offsets.chunks_exact(4).filter_map(|c| u32_at(c, 0)).map(|at| at as usize).peekable();
    for _ in 0..count {
        let Some(at) = starts.next() else { break };
        let end = starts.peek().copied().filter(|end| *end > at).unwrap_or(b.len()).min(b.len());
        let entry = b.get(at..end).unwrap_or_default();
        let word = |i: usize| u32_at(entry, 4 * i);
        let along = match word(0) {
            Some(0x10) => false,
            Some(0x20) => true,
            kind => {
                out.whole &= kind.is_some();
                continue;
            }
        };
        let (Some(group), Some(upper), Some(lower)) = (word(1), word(2), word(3)) else {
            out.whole = false;
            continue;
        };
        let path = along.then(|| word(4).unwrap_or(0));
        out.by_group.entry(group).or_insert(Link { ends: [upper, lower], path });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A style string is a u32, its length and its characters, 8-bit or UTF-16.
    #[test]
    fn a_style_string_is_empty_without_a_value() {
        let bytes = |text: &str| [[1u32.to_le_bytes(), (text.len() as u32).to_le_bytes()].concat(), text.bytes().collect()].concat();
        let wide = |text: &str| [vec![1, 0, 0, 0, 3, 0, 0, 0], text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()].concat();
        for text in ["{}", r#"{"halo":{}}"#, r#"{ "halo" : { }, "fill" : {} }"#] {
            assert!(style_is_empty(&bytes(text)) && style_is_empty(&wide(text)), "{text}");
        }
        for text in ["", r#"{"fill":{"type":"1"}}"#, r#"{"fill":1}"#, r#"{"fill":"#] {
            assert!(!style_is_empty(&bytes(text)) && !style_is_empty(&wide(text)), "{text}");
        }
        assert!(!style_is_empty(&[1, 0, 0]));
    }

    /// A group listed twice keeps its first entry. An entry past the chunk, one that ends before
    /// its objects and a table without its header or offsets leave the table read in part.
    #[test]
    fn links_stop_within_their_bytes() {
        let links = |b: &[u8]| {
            let links = super::links(b, &mut Budget::new(crate::Limits::default())).unwrap();
            (links.by_group, links.whole)
        };
        let words = |w: &[u32]| w.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
        let first = Link { ends: [2, 3], path: None };
        let twice = words(&[60, 3, 12, 24, 40, u32::MAX, 0x10, 1, 2, 3, 0x20, 1, 5, 6, 7]);
        assert_eq!(links(&twice), (HashMap::from([(1, first)]), false));
        // The second entry of another group, whole, without its path and without its last end.
        let two = words(&[60, 2, 12, 24, 40, 60, 0x10, 1, 2, 3, 0x20, 4, 5, 6, 7]);
        let along = |path| (4, Link { ends: [5, 6], path: Some(path) });
        assert_eq!(links(&two), (HashMap::from([(1, first), along(7)]), true));
        assert_eq!(links(&two[..56]), (HashMap::from([(1, first), along(0)]), true));
        assert_eq!(links(&two[..52]), (HashMap::from([(1, first)]), false));
        // An entry without its path takes none from the entry after it.
        let short = words(&[56, 2, 12, 24, 40, 56, 0x20, 4, 5, 6, 0x10, 1, 2, 3]);
        assert_eq!(links(&short), (HashMap::from([(1, first), along(0)]), true));
        assert_eq!(links(&words(&[12, 0, 12])), (HashMap::new(), true));
        for short in [words(&[]), words(&[12, 1]), words(&[12, 1, 400]), words(&[12, u32::MAX, u32::MAX])] {
            assert_eq!(links(&short), (HashMap::new(), false), "{short:?}");
        }
    }
}
