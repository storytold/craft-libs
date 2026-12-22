use super::*;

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
