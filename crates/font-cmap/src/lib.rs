#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

//! The character mappings of OpenType fonts.
//!
//! [`CharacterMap`] reads a font's nominal mapping, including a font that has only a Mac Roman table.
//!
//! [`compile`] turns resolved Unicode variation sequence mappings into the sorted records needed by
//! [OpenType cmap format 14](https://learn.microsoft.com/en-us/typography/opentype/spec/cmap#format-14-unicode-variation-sequences).
//! Glyph outlines and identities belong to the authoring application. It operates after
//! glyph IDs are assigned, independently of the outline format or the caller's font writer.

use std::collections::BTreeMap;

mod character_map;
#[cfg(test)]
mod tests;

pub use character_map::{CharacterMap, CharacterMappings};

/// Unicode's `Variation_Selector` property, including Mongolian free variation selector four.
/// See the [Unicode Character Database](https://www.unicode.org/Public/17.0.0/ucd/PropList.txt).
pub const fn is_variation_selector(ch: char) -> bool {
    matches!(ch, '\u{180B}'..='\u{180D}' | '\u{180F}' | '\u{FE00}'..='\u{FE0F}' | '\u{E0100}'..='\u{E01EF}')
}

/// A resolved authored sequence. `None` selects the base character's nominal cmap glyph.
/// The application validates the sequence against its intended Unicode registry, when applicable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mapping {
    pub base: char,
    pub selector: char,
    pub glyph: Option<u16>,
}

/// A run of at most 256 contiguous default base characters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DefaultRange {
    pub start: char,
    pub additional_count: u8,
}

/// A base character whose variation uses a particular glyph ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NonDefaultMapping {
    pub base: char,
    pub glyph: u16,
}

/// A selector and its sorted default ranges and explicit alternative glyph mappings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectorRecord {
    pub selector: char,
    pub defaults: Vec<DefaultRange>,
    pub non_defaults: Vec<NonDefaultMapping>,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("{0:?} is not a Unicode variation selector.")]
    InvalidSelector(char),
    #[error("A variation selector cannot be a base character: {0:?}.")]
    InvalidBase(char),
    #[error("Duplicate variation sequence {0:?} {1:?}.")]
    Duplicate(char, char),
    #[error("Default variation sequence {0:?} {1:?} needs a nominal glyph.")]
    MissingDefault(char, char),
    #[error("Variation sequence {0:?} {1:?} has invalid glyph ID {2}.")]
    InvalidGlyph(char, char, u16),
}

/// Compile sorted format-14 records after the font's glyphs have been numbered. A requested
/// alternative that resolves to the nominal glyph is encoded as a default sequence. The caller
/// supplies the actual glyph count, including `.notdef`, and its nominal cmap lookup. Explicit
/// alternatives may reference characters without nominal mappings, as format 14 permits.
/// Duplicate sequences, missing defaults and invalid glyph IDs are rejected atomically.
pub fn compile(
    mappings: impl IntoIterator<Item = Mapping>,
    glyph_count: u16,
    nominal: impl Fn(char) -> Option<u16>,
) -> Result<Vec<SelectorRecord>, Error> {
    let mut sequences = BTreeMap::new();
    for mapping in mappings {
        let Mapping { base, selector, glyph } = mapping;
        if !is_variation_selector(selector) {
            return Err(Error::InvalidSelector(selector));
        }
        if is_variation_selector(base) {
            return Err(Error::InvalidBase(base));
        }
        let nominal = nominal(base);
        let resolved = glyph.or(nominal).ok_or(Error::MissingDefault(base, selector))?;
        if resolved == 0 || resolved >= glyph_count {
            return Err(Error::InvalidGlyph(base, selector, resolved));
        }
        let alternative = (Some(resolved) != nominal).then_some(resolved);
        if sequences.insert((selector, base), alternative).is_some() {
            return Err(Error::Duplicate(base, selector));
        }
    }
    let mut records: BTreeMap<char, SelectorRecord> = BTreeMap::new();
    for ((selector, base), alternative) in sequences {
        let record = records.entry(selector).or_insert_with(|| SelectorRecord { selector, defaults: Vec::new(), non_defaults: Vec::new() });
        if let Some(glyph) = alternative {
            record.non_defaults.push(NonDefaultMapping { base, glyph });
        } else if let Some(range) = record.defaults.last_mut()
            && range.additional_count < u8::MAX
            && base as u32 == range.start as u32 + u32::from(range.additional_count) + 1
        {
            range.additional_count += 1;
        } else {
            record.defaults.push(DefaultRange { start: base, additional_count: 0 });
        }
    }
    Ok(records.into_values().collect())
}
