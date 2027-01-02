//! The settings of a blend (R113). The link table that names its two objects and its path is in
//! `links.rs`.

use crate::bytes::{Rd, u32_at};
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
/// such as `{"halo":{}}`. It is a u32, the length in characters, then that many 8-bit or UTF-16
/// characters, a NUL at their end among them. One cut short may set something that is lost.
pub(crate) fn style_is_empty(b: &[u8]) -> bool {
    let (Some(count), Some(text)) = (u32_at(b, 4), b.get(8..)) else { return false };
    let width = if text.get(1) == Some(&0) { 2 } else { 1 };
    let Some(text) = (count as usize).checked_mul(width).and_then(|len| text.get(..len)) else { return false };
    // A character that is no brace, name or colon is passed over; a value follows its colon.
    let mut after_colon = false;
    let (mut opened, mut depth) = (false, 0usize);
    for c in text.iter().filter(|c| **c != 0 && !c.is_ascii_whitespace()) {
        if after_colon && *c != b'{' {
            return false;
        }
        match c {
            b'{' => (opened, depth) = (true, depth + 1),
            b'}' if depth == 0 => return false,
            b'}' => depth -= 1,
            _ => {}
        }
        after_colon = *c == b':';
    }
    opened && depth == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A style string is a u32, its length and its characters, 8-bit or UTF-16.
    #[test]
    fn a_style_string_is_empty_without_a_value() {
        let bytes = |text: &str| [[1u32.to_le_bytes(), (text.len() as u32).to_le_bytes()].concat(), text.bytes().collect()].concat();
        let wide = |text: &str| {
            let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
            let head = [1u32.to_le_bytes(), (units.len() as u32).to_le_bytes()].concat();
            [head, units.into_iter().flat_map(u16::to_le_bytes).collect()].concat()
        };
        for text in ["{}", r#"{"halo":{}}"#, r#"{ "halo" : { }, "fill" : {} }"#] {
            assert!(style_is_empty(&bytes(text)) && style_is_empty(&wide(text)), "{text}");
        }
        for text in ["", r#"{"fill":{"type":"1"}}"#, r#"{"fill":1}"#, r#"{"fill":"#, r#"{"fill":{"#, "{}}"] {
            assert!(!style_is_empty(&bytes(text)) && !style_is_empty(&wide(text)), "{text}");
        }
        assert!(!style_is_empty(&[1, 0, 0]));
        // One character more than the string holds, or far more, is a string cut short. What
        // follows the string is not part of it.
        for whole in [bytes("{}"), wide("{}")] {
            for count in [whole[4] + 1, 20] {
                let mut cut = whole.clone();
                cut[4] = count;
                assert!(!style_is_empty(&cut), "{cut:?}");
            }
            assert!(style_is_empty(&[&whole[..], b":1"].concat()));
        }
    }
}
