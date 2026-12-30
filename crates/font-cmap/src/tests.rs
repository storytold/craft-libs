use skrifa::raw::ReadError;
use skrifa::{FontRef, GlyphId};
use write_fonts::FontBuilder;
use write_fonts::types::Tag;

use super::*;

/// A font whose only table is a `cmap` with one subtable per platform and encoding.
fn cmap_font(subtables: &[([u16; 2], &[u8])]) -> Vec<u8> {
    let mut cmap = [0, subtables.len() as u16].map(u16::to_be_bytes).concat();
    let mut offset = 4 + subtables.len() * 8;
    for ([platform, encoding], subtable) in subtables {
        cmap.extend([*platform, *encoding].map(u16::to_be_bytes).concat());
        cmap.extend((offset as u32).to_be_bytes());
        offset += subtable.len();
    }
    for (_, subtable) in subtables {
        cmap.extend(*subtable);
    }
    let mut builder = FontBuilder::new();
    builder.add_raw(Tag::new(b"cmap"), cmap);
    builder.build()
}

/// A format 0 subtable: one glyph byte per code.
fn format0(codes: &[(u8, u8)]) -> Vec<u8> {
    let mut table = [0u16, 262, 0].map(u16::to_be_bytes).concat();
    let mut glyphs = [0u8; 256];
    for &(code, glyph) in codes {
        glyphs[usize::from(code)] = glyph;
    }
    table.extend(glyphs);
    table
}

/// A format 6 subtable: the glyphs of consecutive codes from `first`.
fn format6(first: u16, glyphs: &[u16]) -> Vec<u8> {
    let count = glyphs.len() as u16;
    [6, 10 + count * 2, 0, first, count].iter().chain(glyphs).flat_map(|value| value.to_be_bytes()).collect()
}

/// A format 4 subtable that maps `character` to `glyph`.
fn format4(character: u16, glyph: u16) -> Vec<u8> {
    let delta = glyph.wrapping_sub(character);
    [4, 32, 0, 4, 4, 1, 0, character, 0xFFFF, 0, character, 0xFFFF, delta, 1, 0, 0].into_iter().flat_map(u16::to_be_bytes).collect()
}

fn listed(map: &CharacterMap<'_>) -> Vec<(char, u32)> {
    map.mappings().filter_map(|(ch, glyph)| Some((char::from_u32(ch)?, glyph.to_u32()))).collect()
}

/// Mac code 0x8E is `é`. Code 0xE7 is `Á`, which comes before `é` in Unicode and in the listing.
#[test]
fn a_mac_roman_table_maps_unicode_characters() -> Result<(), ReadError> {
    let codes = format0(&[(b'H', 1), (b'O', 2), (0x8E, 3), (0xE7, 4)]);
    let bytes = cmap_font(&[([1, 0], &codes)]);
    let map = CharacterMap::new(&FontRef::new(&bytes)?);
    assert!(map.has_map() && !map.is_symbol());
    assert_eq!(map.map('H'), Some(GlyphId::new(1)));
    assert_eq!(map.map('é'), Some(GlyphId::new(3)));
    assert_eq!(map.map('R'), None, "a code mapped to .notdef is not covered");
    assert_eq!(map.map('\u{8E}'), None, "a Mac code is not a character");
    assert_eq!(map.map('\u{100C1}'), None, "only the low half of the code point is that of Á");
    assert_eq!(map.map('日'), None, "a character outside Mac Roman");
    assert_eq!(map.map(u32::MAX), None, "not a character");
    assert_eq!(listed(&map), [('H', 1), ('O', 2), ('Á', 4), ('é', 3)]);
    Ok(())
}

#[test]
fn a_format_6_mac_roman_table_maps_its_run_of_codes() -> Result<(), ReadError> {
    let bytes = cmap_font(&[([1, 0], &format6(0x8D, &[300, 0, 301]))]);
    let map = CharacterMap::new(&FontRef::new(&bytes)?);
    assert_eq!(map.map('ç'), Some(GlyphId::new(300)));
    assert_eq!(map.map('é'), None, "the run holds .notdef for it");
    assert_eq!(map.map('A'), None, "before the run");
    assert_eq!(map.map('ë'), None, "after the run");
    assert_eq!(listed(&map), [('ç', 300), ('è', 301)]);
    Ok(())
}

#[test]
fn a_unicode_or_symbol_table_is_used_before_mac_roman() -> Result<(), ReadError> {
    let mac = format0(&[(b'A', 9), (b'B', 9)]);
    let bytes = cmap_font(&[([1, 0], &mac), ([3, 1], &format4(u16::from(b'A'), 1))]);
    let map = CharacterMap::new(&FontRef::new(&bytes)?);
    assert_eq!(listed(&map), [('A', 1)]);
    assert_eq!((map.map('A'), map.map('B')), (Some(GlyphId::new(1)), None));

    let bytes = cmap_font(&[([1, 0], &mac), ([3, 0], &format4(0xF041, 2))]);
    let map = CharacterMap::new(&FontRef::new(&bytes)?);
    assert!(map.is_symbol());
    assert_eq!(map.map('A'), Some(GlyphId::new(2)));
    Ok(())
}

/// A shaper draws with the format 6 Unicode table here, so answering from the Mac table could name other glyphs.
#[test]
fn mac_roman_is_not_used_beside_an_unread_unicode_table() -> Result<(), ReadError> {
    let bytes = cmap_font(&[([0, 3], &format6(u16::from(b'A'), &[1])), ([1, 0], &format0(&[(b'A', 9)]))]);
    let map = CharacterMap::new(&FontRef::new(&bytes)?);
    assert!(!map.has_map());
    assert_eq!(map.map('A'), None);
    Ok(())
}

/// Shapers skip a format 2 table and draw with the Mac Roman one.
#[test]
fn mac_roman_is_used_beside_a_unicode_table_that_shapers_skip() -> Result<(), ReadError> {
    let mut format2 = [2u16, 526, 0].map(u16::to_be_bytes).concat();
    format2.resize(526, 0);
    let bytes = cmap_font(&[([1, 0], &format0(&[(b'A', 9)])), ([3, 1], &format2)]);
    let map = CharacterMap::new(&FontRef::new(&bytes)?);
    assert_eq!(map.map('A'), Some(GlyphId::new(9)));
    assert_eq!(listed(&map), [('A', 9)]);
    Ok(())
}

#[test]
fn fonts_without_a_readable_table_map_nothing() -> Result<(), ReadError> {
    let codes = format0(&[(b'A', 1)]);
    let japanese = cmap_font(&[([1, 1], &codes)]);
    let truncated = cmap_font(&[([1, 0], &codes[..5])]);
    let no_cmap = {
        let mut builder = FontBuilder::new();
        builder.add_raw(Tag::new(b"test"), vec![0; 4]);
        builder.build()
    };
    for (case, bytes) in [("Mac Japanese only", japanese), ("truncated", truncated), ("no cmap", no_cmap)] {
        let map = CharacterMap::new(&FontRef::new(&bytes)?);
        assert!(!map.has_map(), "{case}");
        assert_eq!(map.map('A'), None, "{case}");
        assert!(listed(&map).is_empty(), "{case}");
    }
    Ok(())
}

#[test]
fn sorted_selectors_partition_default_and_distinct_glyphs() -> Result<(), Error> {
    let nominal = |ch| match ch {
        'A' => Some(1),
        'B' => Some(2),
        'C' => Some(3),
        _ => None,
    };
    let records = compile(
        [
            Mapping { base: '\u{20000}', selector: '\u{E0100}', glyph: Some(6) },
            Mapping { base: 'C', selector: '\u{FE00}', glyph: Some(3) },
            Mapping { base: 'A', selector: '\u{FE01}', glyph: None },
            Mapping { base: 'B', selector: '\u{FE00}', glyph: Some(5) },
            Mapping { base: 'A', selector: '\u{FE00}', glyph: None },
        ],
        7,
        nominal,
    )?;
    assert_eq!(
        records,
        vec![
            SelectorRecord {
                selector: '\u{FE00}',
                defaults: vec![DefaultRange { start: 'A', additional_count: 0 }, DefaultRange { start: 'C', additional_count: 0 }],
                non_defaults: vec![NonDefaultMapping { base: 'B', glyph: 5 }]
            },
            SelectorRecord { selector: '\u{FE01}', defaults: vec![DefaultRange { start: 'A', additional_count: 0 }], non_defaults: vec![] },
            SelectorRecord { selector: '\u{E0100}', defaults: vec![], non_defaults: vec![NonDefaultMapping { base: '\u{20000}', glyph: 6 }] },
        ]
    );
    Ok(())
}

#[test]
fn contiguous_defaults_split_at_the_wire_range_limit() -> Result<(), Error> {
    let mappings = (0x4e00..0x4e00 + 300).filter_map(char::from_u32).map(|base| Mapping { base, selector: '\u{E0100}', glyph: None });
    let records = compile(mappings, 2, |_| Some(1))?;
    assert_eq!(records.len(), 1);
    assert_eq!(
        records[0].defaults,
        vec![DefaultRange { start: '\u{4e00}', additional_count: 255 }, DefaultRange { start: '\u{4f00}', additional_count: 43 }]
    );
    assert!(records[0].non_defaults.is_empty());
    Ok(())
}

#[test]
fn duplicate_missing_and_invalid_mappings_are_rejected() {
    let pair = Mapping { base: 'A', selector: '\u{FE00}', glyph: None };
    assert_eq!(compile([pair, pair], 2, |_| Some(1)), Err(Error::Duplicate('A', '\u{FE00}')));
    assert_eq!(compile([pair], 2, |_| None), Err(Error::MissingDefault('A', '\u{FE00}')));
    assert_eq!(compile([Mapping { selector: '\u{180E}', ..pair }], 2, |_| Some(1)), Err(Error::InvalidSelector('\u{180E}')));
    assert_eq!(compile([Mapping { base: '\u{FE01}', ..pair }], 2, |_| Some(1)), Err(Error::InvalidBase('\u{FE01}')));
    for glyph in [0, 2] {
        assert_eq!(compile([Mapping { glyph: Some(glyph), ..pair }], 2, |_| Some(1)), Err(Error::InvalidGlyph('A', '\u{FE00}', glyph)));
    }
    assert_eq!(compile([pair], 2, |_| Some(0)), Err(Error::InvalidGlyph('A', '\u{FE00}', 0)));
    assert!(is_variation_selector('\u{180F}'));
    assert!(!is_variation_selector('\u{E01F0}'));
}
