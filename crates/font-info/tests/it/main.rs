//! Reads a font built here with `write-fonts` (no font file in the repository): two axes, one
//! hidden, a named instance, a stylistic set and a character variant with their own names, and a
//! positioning feature.

use write_fonts::FontBuilder;
use write_fonts::tables::cmap::Cmap;
use write_fonts::tables::fvar::InstanceRecord;
use write_fonts::tables::fvar::{AxisInstanceArrays, Fvar, VariationAxisRecord};
use write_fonts::tables::gpos::{Gpos, PositionLookupList};
use write_fonts::tables::gsub::{Gsub, SingleSubst, SubstitutionLookupList};
use write_fonts::tables::layout::{
    CharacterVariantParams, CoverageTable, Feature, FeatureList, FeatureParams, FeatureRecord, LangSys, Lookup, LookupFlag, Script, ScriptList,
    ScriptRecord, StylisticSetParams,
};
use write_fonts::tables::name::{Name, NameRecord};
use write_fonts::tables::stat::{AxisRecord, AxisValue, AxisValueTableFlags, Stat};
use write_fonts::types::{Fixed, GlyphId, GlyphId16, NameId, Tag};

fn name(id: u16, s: &str) -> NameRecord {
    NameRecord::new(3, 1, 0x409, NameId::new(id), s.to_string().into())
}

fn single(from: u16, delta: i16) -> SingleSubst {
    SingleSubst::format_1([GlyphId16::new(from)].into_iter().collect::<CoverageTable>(), delta)
}

/// Glyphs: 1 `a`, 2 `b`, 3 `1`, 4 `1.ss01`, 5 `a.cv11`.
fn font() -> Vec<u8> {
    let cmap = Cmap::from_mappings([('a', GlyphId::new(1)), ('b', GlyphId::new(2)), ('1', GlyphId::new(3))]).unwrap();
    let mut names = vec![
        name(256, "Weight"),
        name(257, "Parametric Thick Stroke"),
        name(258, "Heavy"),
        name(259, "Open digits"),
        name(260, "Single-story a"),
        name(261, "   "),
        name(262, "TestVF-Heavy"),
        name(263, "Roman"),
        name(25, "TestVF"),
    ];
    names.sort_by_key(|r| r.name_id);
    let axes = vec![
        VariationAxisRecord::new(Tag::new(b"wght"), Fixed::from_f64(100.0), Fixed::from_f64(400.0), Fixed::from_f64(900.0), 0, NameId::new(256)),
        VariationAxisRecord::new(Tag::new(b"XOPQ"), Fixed::from_f64(27.0), Fixed::from_f64(96.0), Fixed::from_f64(175.0), 1, NameId::new(257)),
    ];
    let instances = vec![
        InstanceRecord {
            subfamily_name_id: NameId::new(258),
            flags: 0,
            coordinates: vec![Fixed::from_f64(800.0), Fixed::from_f64(96.0)],
            post_script_name_id: Some(NameId::new(262)),
        },
        // A blank name does not hide the instance.
        InstanceRecord {
            subfamily_name_id: NameId::new(261),
            flags: 0,
            coordinates: vec![Fixed::from_f64(100.0), Fixed::from_f64(96.0)],
            // 0xFFFF: the instance has no PostScript name.
            post_script_name_id: Some(NameId::new(0xFFFF)),
        },
    ];
    let fvar = Fvar::new(AxisInstanceArrays::new(axes, instances));
    let lookups = SubstitutionLookupList::new(vec![
        Lookup::new(LookupFlag::empty(), vec![single(3, 1)]).into(),
        Lookup::new(LookupFlag::empty(), vec![single(1, 4)]).into(),
    ]);
    let ss01 = FeatureParams::StylisticSet(StylisticSetParams::new(NameId::new(259)));
    let cv11 =
        FeatureParams::CharacterVariant(CharacterVariantParams::new(NameId::new(260), NameId::new(0), NameId::new(0), 0, NameId::new(0), vec![]));
    let features = FeatureList::new(vec![
        FeatureRecord::new(Tag::new(b"ss01"), Feature::new(Some(ss01), vec![0])),
        FeatureRecord::new(Tag::new(b"cv11"), Feature::new(Some(cv11), vec![1])),
        // A second record of a tag (another script) is merged, and its out-of-range lookup skipped.
        FeatureRecord::new(Tag::new(b"ss01"), Feature::new(None, vec![99])),
    ]);
    let scripts = ScriptList::new(vec![ScriptRecord::new(Tag::new(b"DFLT"), Script::new(Some(LangSys::new(vec![0, 1, 2])), vec![]))]);
    let gsub = Gsub::new(scripts.clone(), features, lookups);
    let gpos = Gpos::new(
        scripts,
        FeatureList::new(vec![FeatureRecord::new(Tag::new(b"kern"), Feature::new(None, vec![]))]),
        PositionLookupList::new(vec![]),
    );
    // STAT: wght, and an `ital` fvar lacks with this face's value 0 ("Roman"); a second value record
    // for it doesn't override the first.
    let stat = Stat {
        design_axes: vec![AxisRecord::new(Tag::new(b"wght"), NameId::new(256), 0), AxisRecord::new(Tag::new(b"ital"), NameId::new(263), 1)].into(),
        offset_to_axis_values: Some(vec![
            AxisValue::format_3(1, AxisValueTableFlags::ELIDABLE_AXIS_VALUE_NAME, NameId::new(263), Fixed::from_f64(0.0), Fixed::from_f64(1.0))
                .into(),
            AxisValue::format_1(1, AxisValueTableFlags::empty(), NameId::new(263), Fixed::from_f64(1.0)).into(),
            // The stops of an `fvar` axis aren't this face's value on it.
            AxisValue::format_1(0, AxisValueTableFlags::empty(), NameId::new(258), Fixed::from_f64(100.0)).into(),
            AxisValue::format_1(0, AxisValueTableFlags::empty(), NameId::new(258), Fixed::from_f64(400.0)).into(),
        ])
        .into(),
        elided_fallback_name_id: Some(NameId::new(2)),
    };
    let mut b = FontBuilder::new();
    b.add_table(&cmap).unwrap().add_table(&Name::new(names)).unwrap().add_table(&fvar).unwrap().add_table(&stat).unwrap();
    b.add_table(&gsub).unwrap().add_table(&gpos).unwrap();
    b.build()
}

#[test]
fn reads_axes_instances_and_named_features() {
    let d = craft_font_info::read(&font(), 0).unwrap();
    let wght = d.axis("wght").unwrap();
    assert_eq!((wght.name.as_deref(), wght.min, wght.default, wght.max, wght.hidden), (Some("Weight"), 100.0, 400.0, 900.0, false));
    let xopq = d.axis("XOPQ").unwrap();
    assert_eq!((xopq.name.as_deref(), xopq.hidden), (Some("Parametric Thick Stroke"), true));
    assert_eq!(d.instances.len(), 2, "{:?}", d.instances);
    assert_eq!(d.instances[0].name, "Heavy");
    assert_eq!(d.instances[0].coords, vec![(*b"wght", 800.0), (*b"XOPQ", 96.0)]);
    assert_eq!(d.instances[0].postscript_name.as_deref(), Some("TestVF-Heavy"));
    assert!(d.instances[1].name.is_empty());
    assert_eq!(d.instances[1].coords, vec![(*b"wght", 100.0), (*b"XOPQ", 96.0)]);
    assert!(d.instances[1].postscript_name.is_none());
    assert_eq!(d.variations_prefix.as_deref(), Some("TestVF"));
    let stat: Vec<_> = d.stat_axes.iter().map(|a| (a.tag, a.value)).collect();
    assert_eq!(stat, [(*b"wght", None), (*b"ital", Some(0.0))]);

    let tags: Vec<_> = d.features.iter().map(|f| f.tag).collect();
    assert_eq!(tags, [*b"cv11", *b"kern", *b"ss01"], "sorted, each tag once");
    let ss01 = d.feature("ss01").unwrap();
    assert_eq!((ss01.name.as_deref(), ss01.sample.as_str()), (Some("Open digits"), "1"));
    let cv11 = d.feature("cv11").unwrap();
    assert_eq!((cv11.name.as_deref(), cv11.sample.as_str()), (Some("Single-story a"), "a"));
    assert_eq!((ss01.changed, cv11.changed, d.feature("kern").map(|f| f.changed)), (1, 1, Some(0)));
    // `ss01`'s second record names a lookup the list lacks.
    assert!(d.features.iter().all(|f| f.partial == (f.tag == *b"ss01")), "everything else was read");
    let kern = d.feature(b"kern").unwrap();
    assert!(kern.name.is_none() && kern.sample.is_empty(), "positioning has no sample");
    assert_eq!(craft_font_info::feature_name(kern.tag), Some("Kerning"));
    assert!(d.has_feature("kern") && !d.has_feature("liga") && d.feature("zzzz").is_none());
}

#[test]
fn not_a_font_is_an_error() {
    assert!(craft_font_info::read(b"not a font", 0).is_err());
    assert!(craft_font_info::read(&[], 0).is_err());
    assert!(craft_font_info::read(&font(), 5).is_err(), "no face 5");
    assert!(craft_font_info::read(b"not a font", 0).unwrap_err().to_string().starts_with("not a readable font"));
}

#[test]
fn layout_tag_read_matches_full_inspection_without_requiring_previews() {
    let bytes = font();
    let full = craft_font_info::read(&bytes, 0).unwrap();
    let layout = craft_font_info::read_layout_tags(&bytes, 0).unwrap();
    assert_eq!(layout.tags, full.features.iter().map(|feature| feature.tag).collect::<Vec<_>>());
    assert_eq!(layout.partial, full.features_partial);
    let absent = craft_font_info::read_layout_tags(&one_glyph_font(), 0).unwrap();
    assert!(absent.tags.is_empty() && !absent.partial);
    assert!(craft_font_info::read_layout_tags(b"not a font", 0).is_err());
    assert!(craft_font_info::read_layout_tags(&bytes, 5).is_err());
}

/// Fonts are input: every truncation and a sweep of corrupted bytes reads or fails, never panics.
#[test]
fn damaged_fonts_never_panic() {
    let f = font();
    for n in 0..f.len() {
        let _ = craft_font_info::read(&f[..n], 0);
    }
    for i in 0..f.len() {
        for v in [0x00, 0xFF, 0x7F] {
            let mut g = f.clone();
            g[i] = v;
            let _ = craft_font_info::read(&g, 0);
        }
    }
}

/// A font with three `fvar` axes, the middle one malformed (`min > max`), and one instance.
fn font_with_a_bad_axis() -> Vec<u8> {
    let cmap = Cmap::from_mappings([('a', GlyphId::new(1))]).unwrap();
    let axes = vec![
        VariationAxisRecord::new(Tag::new(b"wght"), Fixed::from_f64(100.0), Fixed::from_f64(400.0), Fixed::from_f64(900.0), 0, NameId::new(256)),
        VariationAxisRecord::new(Tag::new(b"XXXX"), Fixed::from_f64(900.0), Fixed::from_f64(400.0), Fixed::from_f64(100.0), 0, NameId::new(256)),
        VariationAxisRecord::new(Tag::new(b"wdth"), Fixed::from_f64(50.0), Fixed::from_f64(100.0), Fixed::from_f64(200.0), 0, NameId::new(256)),
    ];
    let instances = vec![InstanceRecord {
        subfamily_name_id: NameId::new(258),
        flags: 0,
        coordinates: vec![Fixed::from_f64(800.0), Fixed::from_f64(50.0), Fixed::from_f64(75.0)],
        post_script_name_id: None,
    }];
    let fvar = Fvar::new(AxisInstanceArrays::new(axes, instances));
    let names = Name::new(vec![name(256, "Weight"), name(258, "Heavy")]);
    let mut b = FontBuilder::new();
    b.add_table(&cmap).unwrap().add_table(&names).unwrap().add_table(&fvar).unwrap();
    b.build()
}

/// A malformed axis is left out of `axes`, so its coordinate must be left out of every instance
/// too: `coords` promises one entry per axis, in `axes` order, and a consumer pairs them by index.
#[test]
fn instance_coordinates_pair_with_the_axes_kept() {
    let bytes = font_with_a_bad_axis();
    let d = craft_font_info::read(&bytes, 0).unwrap();
    assert_eq!(craft_font_info::read_axes(&bytes, 0).unwrap(), d.axes);
    assert_eq!(craft_font_info::read_named_instances(&bytes, 0).unwrap(), d.instances);
    let tags: Vec<_> = d.axes.iter().map(|a| a.tag).collect();
    assert_eq!(tags, [*b"wght", *b"wdth"], "the malformed axis is left out");
    let coords = &d.instances[0].coords;
    assert_eq!(coords, &[(*b"wght", 800.0), (*b"wdth", 75.0)]);
    for (axis, (tag, value)) in d.axes.iter().zip(coords) {
        assert_eq!(&axis.tag, tag, "coordinate and axis line up");
        assert!((axis.min..=axis.max).contains(value), "{tag:?} {value} is outside its axis");
    }
}

#[test]
fn registered_feature_names() {
    assert_eq!(craft_font_info::feature_name("tnum"), Some("Tabular Figures"));
    assert_eq!(craft_font_info::feature_name("salt"), Some("Stylistic Alternates"));
    // Numbered sets and variants are named by the font; unknown tags have no name.
    for tag in ["ss01", "cv11", "zzzz", ""] {
        assert_eq!(craft_font_info::feature_name(tag), None, "{tag}");
    }
}

#[test]
fn feature_names_are_one_per_tag() {
    let mut tags: Vec<&str> = craft_font_info::FEATURE_NAMES.iter().map(|(t, _)| *t).collect();
    let n = tags.len();
    tags.sort_unstable();
    tags.dedup();
    assert_eq!(tags.len(), n, "a tag listed twice");
    assert!(tags.iter().all(|t| t.len() == 4 && t.is_ascii()));
}

/// The names are the registry's, so they follow how it capitalises: every word, small ones
/// included, starts with a capital ("Small Capitals From Capitals", "JIS78 Forms"), and none is
/// padding. Whether a name is the *right* word for its tag can't be checked without a second copy
/// of the registry, so that stays a review question; what a test can hold is that no name drifts
/// into house style, repeats another's, or goes missing.
#[test]
fn feature_names_are_capitalised_as_the_registry_writes_them() {
    for (tag, name) in craft_font_info::FEATURE_NAMES {
        assert!(!name.is_empty() && *name == name.trim() && name.is_ascii(), "{tag}: {name:?}");
        for word in name.split(' ') {
            assert!(word.starts_with(|c: char| c.is_ascii_uppercase()), "{tag}: {name:?} has {word:?}");
        }
    }
    // Seven CJK tags once shared one label, so a UI showed seven identical toggles.
    let mut names: Vec<&str> = craft_font_info::FEATURE_NAMES.iter().map(|(_, n)| *n).collect();
    let n = names.len();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), n, "two tags share a label");
}

/// What the hostile `GSUB`'s subtables point at.
#[derive(Clone, Copy)]
enum Coverage {
    /// Past the end of the table.
    Unresolvable,
    /// A format 1 coverage of glyph 3.
    Glyph,
    /// A format 2 coverage of this many ranges, none holding a glyph.
    EmptyRanges(u16),
}

/// A `GSUB` shaped like an attack, which no font tool would build and `write-fonts` refuses to:
/// one lookup holding `subtables` offsets that all point at the same 12-byte substitution, listed
/// `indices` times in the lookup list, and named by `records` feature records with distinct tags.
fn hostile_gsub(subtables: usize, indices: usize, records: usize, coverage: Coverage) -> Vec<u8> {
    let resolvable = !matches!(coverage, Coverage::Unresolvable);
    let mut script = Vec::new();
    script.extend(1u16.to_be_bytes()); // ScriptList: one script,
    script.extend(b"DFLT");
    script.extend(8u16.to_be_bytes()); // after the count and this record
    script.extend(4u16.to_be_bytes()); // Script: a default LangSys, no others
    script.extend(0u16.to_be_bytes());
    script.extend([0u16.to_be_bytes(), u16::MAX.to_be_bytes(), 0u16.to_be_bytes()].concat()); // no features

    let mut features = Vec::new();
    features.extend((records as u16).to_be_bytes());
    let tables = 2 + 6 * records;
    for i in 0..records {
        features.extend(format!("{:04x}", i).as_bytes());
        features.extend(((tables + i * (4 + 2 * indices)) as u16).to_be_bytes());
    }
    for _ in 0..records {
        features.extend(0u16.to_be_bytes()); // no feature params
        features.extend((indices as u16).to_be_bytes());
        for index in 0..indices as u16 {
            features.extend(index.to_be_bytes());
        }
    }

    let mut lookups = Vec::new();
    lookups.extend((indices as u16).to_be_bytes());
    for _ in 0..indices {
        // Every index names the one lookup, which follows the offsets.
        lookups.extend(((2 + 2 * indices) as u16).to_be_bytes());
    }
    lookups.extend([1u16.to_be_bytes(), 0u16.to_be_bytes(), (subtables as u16).to_be_bytes()].concat());
    for _ in 0..subtables {
        // Just past what the table holds, so every one of them fails to resolve.
        let offset = if resolvable { (6 + 2 * subtables) as u16 } else { 0xFFFE };
        lookups.extend(offset.to_be_bytes());
    }
    if resolvable {
        lookups.extend([1u16.to_be_bytes(), 6u16.to_be_bytes(), 1i16.to_be_bytes()].concat()); // single: 3 → 4
        match coverage {
            Coverage::Glyph => lookups.extend([1u16.to_be_bytes(), 1u16.to_be_bytes(), 3u16.to_be_bytes()].concat()), // glyph 3
            Coverage::EmptyRanges(n) => {
                lookups.extend([2u16.to_be_bytes(), n.to_be_bytes()].concat());
                for _ in 0..n {
                    // Start 1, end 0: a range of no glyphs.
                    lookups.extend([1u16.to_be_bytes(), 0u16.to_be_bytes(), 0u16.to_be_bytes()].concat());
                }
            }
            Coverage::Unresolvable => {}
        }
    }

    let mut gsub = vec![0, 1, 0, 0];
    for offset in [10, 10 + script.len(), 10 + script.len() + features.len()] {
        gsub.extend((offset as u16).to_be_bytes());
    }
    gsub.extend(script);
    gsub.extend(features);
    gsub.extend(lookups);
    gsub
}

/// `font` with `tag`'s table replaced (or added), recomputing the table directory.
fn with_table(font: &[u8], tag: &[u8; 4], table: &[u8]) -> Vec<u8> {
    let count = usize::from(u16::from_be_bytes([font[4], font[5]]));
    let mut tables: Vec<([u8; 4], &[u8])> = Vec::new();
    for i in 0..count {
        let record = 12 + i * 16;
        let existing: [u8; 4] = font[record..record + 4].try_into().unwrap();
        let offset = u32::from_be_bytes(font[record + 8..record + 12].try_into().unwrap()) as usize;
        let length = u32::from_be_bytes(font[record + 12..record + 16].try_into().unwrap()) as usize;
        if &existing != tag {
            tables.push((existing, &font[offset..offset + length]));
        }
    }
    tables.push((*tag, table));
    tables.sort_by_key(|(tag, _)| *tag);
    let n = tables.len() as u16;
    let log: u16 = (tables.len() as f32).log2().floor() as u16;
    let range: u16 = 16 << log;
    let mut out = Vec::new();
    out.extend(0x0001_0000u32.to_be_bytes());
    out.extend([n.to_be_bytes(), range.to_be_bytes(), log.to_be_bytes(), (n * 16 - range).to_be_bytes()].concat());
    let mut offset = 12 + 16 * tables.len();
    for (tag, table) in &tables {
        out.extend(*tag);
        out.extend(0u32.to_be_bytes()); // checksum: skrifa doesn't check it
        out.extend((offset as u32).to_be_bytes());
        out.extend((table.len() as u32).to_be_bytes());
        offset += table.len() + (4 - table.len() % 4) % 4;
    }
    for (_, table) in &tables {
        out.extend(*table);
        out.resize(out.len() + (4 - table.len() % 4) % 4, 0);
    }
    out
}

/// A font with one glyph, `1`, for the hostile `GSUB` to substitute.
fn one_glyph_font() -> Vec<u8> {
    let cmap = Cmap::from_mappings([('a', GlyphId::new(1)), ('1', GlyphId::new(3))]).unwrap();
    let mut b = FontBuilder::new();
    b.add_table(&cmap).unwrap();
    b.build()
}

/// The per-list caps multiply: 512 records × 48 lookups each × every subtable of those lookups is
/// 805 million coverage visits, which unbudgeted takes ~37 s optimized and minutes in a test
/// build, from a font of 120 KB. No per-list cap sees that, so the read has a budget.
#[test]
fn repeated_lookup_references_stay_within_budget() {
    let bytes = with_table(&one_glyph_font(), b"GSUB", &hostile_gsub(32_759, 48, 512, Coverage::Glyph));
    let d = craft_font_info::read(&bytes, 0).unwrap();
    // What the budget reads is still the right answer, but the read can't know it saw it all.
    let first = d.feature("0000").unwrap();
    assert_eq!((first.sample.as_str(), first.changed, first.partial), ("1", 1, true));
    assert!(d.features.iter().skip(1).all(|f| f.changed == 0 && f.partial), "the first tag spent the shared budget");
}

/// Skipping a lookup the face has already read is per tag: two tags naming one lookup both see
/// what it changes.
#[test]
fn a_lookup_shared_by_two_tags_still_counts_for_both() {
    let d = craft_font_info::read(&with_table(&one_glyph_font(), b"GSUB", &hostile_gsub(1, 1, 2, Coverage::Glyph)), 0).unwrap();
    let tags: Vec<_> = d.features.iter().map(|f| f.tag).collect();
    assert_eq!(tags, [*b"0000", *b"0001"]);
    for feature in &d.features {
        assert_eq!((feature.sample.as_str(), feature.changed, feature.partial), ("1", 1, false));
    }
}

/// The font's only character table is Mac Roman (format 6, from code 0x31, `1`).
#[test]
fn a_mac_roman_font_has_feature_samples() {
    let cmap = [0u16, 1, 1, 0, 0, 12, 6, 12, 0, 0x31, 1, 3].map(u16::to_be_bytes).concat();
    let font = with_table(&one_glyph_font(), b"cmap", &cmap);
    let d = craft_font_info::read(&with_table(&font, b"GSUB", &hostile_gsub(1, 1, 1, Coverage::Glyph)), 0).unwrap();
    assert_eq!(d.features.iter().map(|f| (f.sample.as_str(), f.changed)).collect::<Vec<_>>(), [("1", 1)]);
}

/// Each layout table has its own record cap. Hitting it exactly is not truncation,
/// and skipping records is distinct from cutting a known feature's coverage short.
#[test]
fn reports_feature_records_skipped_in_either_table() {
    let list = |count| {
        FeatureList::new(
            (0..count)
                .map(|i| {
                    let tag: [u8; 4] = format!("{i:04}").as_bytes().try_into().unwrap();
                    FeatureRecord::new(Tag::new(&tag), Feature::new(None, vec![]))
                })
                .collect(),
        )
    };
    for (sub, pos) in [(512, 512), (513, 512), (512, 513)] {
        let scripts = ScriptList::new(vec![]);
        let mut b = FontBuilder::new();
        b.add_table(&Gsub::new(scripts.clone(), list(sub), SubstitutionLookupList::new(vec![]))).unwrap();
        b.add_table(&Gpos::new(scripts, list(pos), PositionLookupList::new(vec![]))).unwrap();
        let bytes = b.build();
        let d = craft_font_info::read(&bytes, 0).unwrap();
        assert_eq!(d.features_partial, sub > 512 || pos > 512);
        assert!(d.has_feature("0511") && !d.has_feature("0512"));
        assert!(d.features.iter().all(|f| !f.partial));
        let layout = craft_font_info::read_layout_tags(&bytes, 0).unwrap();
        assert_eq!(layout.tags, d.features.iter().map(|feature| feature.tag).collect::<Vec<_>>());
        assert_eq!(layout.partial, d.features_partial);
    }
}

/// A coverage table longer than the read takes from one is cut short, and the count says so
/// rather than passing the glyphs it read off as all the feature changes.
#[test]
fn a_cut_coverage_table_marks_the_count_partial() {
    let glyphs = 5_000u16;
    let cmap = Cmap::from_mappings((1..=glyphs).map(|g| (char::from_u32(0x4E00 + u32::from(g)).unwrap(), GlyphId::new(u32::from(g))))).unwrap();
    let coverage: CoverageTable = (1..=glyphs).map(GlyphId16::new).collect();
    let lookups = SubstitutionLookupList::new(vec![Lookup::new(LookupFlag::empty(), vec![SingleSubst::format_1(coverage, 1)]).into()]);
    let features = FeatureList::new(vec![FeatureRecord::new(Tag::new(b"salt"), Feature::new(None, vec![0]))]);
    let scripts = ScriptList::new(vec![ScriptRecord::new(Tag::new(b"DFLT"), Script::new(Some(LangSys::new(vec![0])), vec![]))]);
    let mut b = FontBuilder::new();
    b.add_table(&cmap).unwrap().add_table(&Gsub::new(scripts, features, lookups)).unwrap();
    let d = craft_font_info::read(&b.build(), 0).unwrap();
    let salt = d.feature("salt").unwrap();
    assert!(salt.partial);
    assert!(salt.changed > 0 && salt.changed < usize::from(glyphs), "{}", salt.changed);
}

/// A malformed table whose subtable offsets all fail to resolve must not walk them for free: the
/// budget pays for each offset it resolves, successful or not.
#[test]
fn unresolvable_subtables_stay_within_budget() {
    let bytes = with_table(&one_glyph_font(), b"GSUB", &hostile_gsub(16_000, 48, 512, Coverage::Unresolvable));
    let d = craft_font_info::read(&bytes, 0).unwrap();
    // Nothing resolved, so nothing changed; the tags are still listed.
    assert_eq!(d.features.len(), 512);
    assert!(d.features.iter().all(|f| f.changed == 0 && f.partial));
}

/// Ranges that hold no glyph yield nothing to count, so the budget charges each record: 8192 subtables
/// sharing a coverage of 65,535 of them would otherwise be 5×10⁸ records walked free.
#[test]
fn empty_coverage_ranges_stay_within_budget() {
    let bytes = with_table(&one_glyph_font(), b"GSUB", &hostile_gsub(8_192, 1, 1, Coverage::EmptyRanges(u16::MAX)));
    let d = craft_font_info::read(&bytes, 0).unwrap();
    let feature = d.feature("0000").unwrap();
    assert_eq!((feature.changed, feature.partial), (0, true));
}

/// A `cvNN` feature without a label has name ID 0, which is the copyright notice, not its name.
#[test]
fn a_character_variant_without_a_label_has_no_name() {
    let cmap = Cmap::from_mappings([('a', GlyphId::new(1))]).unwrap();
    let names = Name::new(vec![name(0, "Copyright 2026"), name(260, "Single-story a")]);
    let unlabelled =
        FeatureParams::CharacterVariant(CharacterVariantParams::new(NameId::new(0), NameId::new(0), NameId::new(0), 0, NameId::new(0), vec![]));
    let labelled =
        FeatureParams::CharacterVariant(CharacterVariantParams::new(NameId::new(260), NameId::new(0), NameId::new(0), 0, NameId::new(0), vec![]));
    let lookups = SubstitutionLookupList::new(vec![Lookup::new(LookupFlag::empty(), vec![single(1, 1)]).into()]);
    let features = FeatureList::new(vec![
        FeatureRecord::new(Tag::new(b"cv01"), Feature::new(Some(unlabelled), vec![0])),
        FeatureRecord::new(Tag::new(b"cv02"), Feature::new(Some(labelled), vec![0])),
    ]);
    let scripts = ScriptList::new(vec![ScriptRecord::new(Tag::new(b"DFLT"), Script::new(Some(LangSys::new(vec![0, 1])), vec![]))]);
    let mut b = FontBuilder::new();
    b.add_table(&cmap).unwrap().add_table(&names).unwrap().add_table(&Gsub::new(scripts, features, lookups)).unwrap();
    let d = craft_font_info::read(&b.build(), 0).unwrap();
    assert_eq!(d.feature("cv01").unwrap().name, None);
    assert_eq!(d.feature("cv02").unwrap().name.as_deref(), Some("Single-story a"));
}

/// `tag`'s table in `font`, as the table directory places it.
fn table<'a>(font: &'a [u8], tag: &[u8; 4]) -> &'a [u8] {
    let count = usize::from(u16::from_be_bytes([font[4], font[5]]));
    (0..count)
        .map(|i| 12 + i * 16)
        .find(|&record| &font[record..record + 4] == tag)
        .map(|record| {
            let offset = u32::from_be_bytes(font[record + 8..record + 12].try_into().unwrap()) as usize;
            let length = u32::from_be_bytes(font[record + 12..record + 16].try_into().unwrap()) as usize;
            &font[offset..offset + length]
        })
        .unwrap()
}

/// A static font has nothing to vary and no features: everything reads empty, nothing fails.
#[test]
fn a_static_font_has_no_axes_instances_or_features() {
    let d = craft_font_info::read(&one_glyph_font(), 0).unwrap();
    assert!(d.axes.is_empty() && d.instances.is_empty() && d.stat_axes.is_empty() && d.features.is_empty(), "{d:?}");
    assert_eq!(d.variations_prefix, None);
    assert!(d.axis("wght").is_none() && !d.has_feature("liga"));
}

/// An `fvar` whose axis and instance counts run past the table's end is left out, and the rest of
/// the face still reads.
#[test]
fn an_fvar_counting_past_its_end_is_left_out() {
    let f = font();
    let mut fvar = table(&f, b"fvar").to_vec();
    fvar[8..10].copy_from_slice(&u16::MAX.to_be_bytes()); // axisCount
    fvar[12..14].copy_from_slice(&u16::MAX.to_be_bytes()); // instanceCount
    let d = craft_font_info::read(&with_table(&f, b"fvar", &fvar), 0).unwrap();
    assert!(d.axes.is_empty() && d.instances.is_empty(), "{:?} {:?}", d.axes, d.instances);
    assert!(d.has_feature("ss01") && d.has_feature("cv11"), "the features still read");
}

/// A `FeatureList` that counts more records than it holds is left out; one whose record points
/// past the table's end keeps its tag but changes nothing.
#[test]
fn a_feature_list_pointing_past_its_end_is_left_out() {
    let f = font();
    let mut gsub = table(&f, b"GSUB").to_vec();
    let features = usize::from(u16::from_be_bytes([gsub[6], gsub[7]]));
    let mut overcounted = gsub.clone();
    overcounted[features..features + 2].copy_from_slice(&u16::MAX.to_be_bytes()); // featureCount
    let bytes = with_table(&f, b"GSUB", &overcounted);
    let d = craft_font_info::read(&bytes, 0).unwrap();
    let tags: Vec<_> = d.features.iter().map(|f| f.tag).collect();
    assert_eq!(tags, [*b"kern"], "only GPOS's feature is left");
    assert!(d.features_partial, "an unlisted feature may still be present");
    assert_eq!(d.axes.len(), 2, "the axes still read");
    let layout = craft_font_info::read_layout_tags(&bytes, 0).unwrap();
    assert_eq!(layout.tags, tags);
    assert!(layout.partial);

    // The first record's offset, after the count and its tag.
    gsub[features + 6..features + 8].copy_from_slice(&u16::MAX.to_be_bytes());
    let bytes = with_table(&f, b"GSUB", &gsub);
    let d = craft_font_info::read(&bytes, 0).unwrap();
    let changed: Vec<_> = d.features.iter().map(|f| (f.tag, f.changed)).collect();
    assert_eq!(changed, [(*b"cv11", 1), (*b"kern", 0), (*b"ss01", 0)], "ss01's first record is skipped, its tag kept");
    assert!(d.feature("ss01").unwrap().partial && !d.feature("cv11").unwrap().partial);
    let layout = craft_font_info::read_layout_tags(&bytes, 0).unwrap();
    assert_eq!(layout.tags, d.features.iter().map(|feature| feature.tag).collect::<Vec<_>>());
    assert!(!layout.partial, "a broken lookup does not omit a feature-list tag");
}

/// A `name` table of Windows English records, each distinct string stored once: records with the
/// same string point at the same bytes, as a hostile font's would.
fn shared_name_table(records: &[(u16, &str)]) -> Vec<u8> {
    let mut storage: Vec<u8> = Vec::new();
    let mut placed: Vec<(&str, u16, u16)> = Vec::new();
    let mut out = Vec::new();
    out.extend(0u16.to_be_bytes());
    out.extend((records.len() as u16).to_be_bytes());
    out.extend(((6 + 12 * records.len()) as u16).to_be_bytes());
    for &(id, s) in records {
        let (offset, length) = match placed.iter().find(|(p, _, _)| *p == s) {
            Some(&(_, offset, length)) => (offset, length),
            None => {
                let offset = storage.len() as u16;
                storage.extend(s.encode_utf16().flat_map(u16::to_be_bytes));
                let length = storage.len() as u16 - offset;
                placed.push((s, offset, length));
                (offset, length)
            }
        };
        out.extend([3u16, 1, 0x409, id, length, offset].iter().flat_map(|v| v.to_be_bytes()));
    }
    out.extend(storage);
    out
}

/// A font with one axis named by ID 256 and an instance for each (name ID, PostScript name ID),
/// with `names` as its `name` table.
fn named_instances_font(instances: &[(u16, Option<u16>)], names: &[u8]) -> Vec<u8> {
    let cmap = Cmap::from_mappings([('a', GlyphId::new(1))]).unwrap();
    let axes = vec![VariationAxisRecord::new(
        Tag::new(b"wght"),
        Fixed::from_f64(100.0),
        Fixed::from_f64(400.0),
        Fixed::from_f64(900.0),
        0,
        NameId::new(256),
    )];
    let inst: Vec<InstanceRecord> = instances
        .iter()
        .map(|&(name, ps)| InstanceRecord {
            subfamily_name_id: NameId::new(name),
            flags: 0,
            coordinates: vec![Fixed::from_f64(400.0)],
            post_script_name_id: ps.map(NameId::new),
        })
        .collect();
    let mut b = FontBuilder::new();
    b.add_table(&cmap).unwrap().add_table(&Fvar::new(AxisInstanceArrays::new(axes, inst))).unwrap();
    with_table(&b.build(), b"name", names)
}

/// Every character handed out as a name.
fn name_chars(d: &craft_font_info::FaceDetails) -> usize {
    let count = |s: &Option<String>| s.as_ref().map_or(0, |s| s.chars().count());
    count(&d.variations_prefix)
        + d.axes.iter().map(|a| count(&a.name)).sum::<usize>()
        + d.features.iter().map(|f| count(&f.name)).sum::<usize>()
        + d.instances.iter().map(|i| i.name.chars().count() + count(&i.postscript_name)).sum::<usize>()
}

/// What one face may hand out as names, all together (`MAX_NAME_BUDGET`).
const NAME_BUDGET: usize = 1 << 18;

/// An overlong name is cut, not dropped: the instance it names is still there.
#[test]
fn an_overlong_name_is_cut_and_its_instance_kept() {
    let long = "x".repeat(20_000);
    let d = craft_font_info::read(&named_instances_font(&[(300, Some(300))], &shared_name_table(&[(256, "Weight"), (300, &long)])), 0).unwrap();
    assert_eq!(d.instances.len(), 1);
    assert_eq!(d.instances[0].name.chars().count(), 256);
    assert_eq!(d.instances[0].postscript_name.as_ref().map(|s| s.chars().count()), Some(256));
    assert!(d.names_partial);
}

/// 2,000 instances sharing one 20,000-character name and PostScript name: a font of about 60 KB
/// that, copying the name into each, returned 80 MB of strings. The names handed out stay within
/// the face's budget, the prefix and axis names come first, and the flag says names were cut.
#[test]
fn a_name_shared_by_thousands_of_instances_stays_within_budget() {
    let long = "x".repeat(20_000);
    let names = shared_name_table(&[(25, "TestVF"), (256, "Weight"), (300, &long)]);
    let bytes = named_instances_font(&vec![(300, Some(300)); 2_000], &names);
    assert!(bytes.len() < 64 * 1024, "{} bytes", bytes.len());
    let d = craft_font_info::read(&bytes, 0).unwrap();
    assert_eq!(d.variations_prefix.as_deref(), Some("TestVF"));
    assert_eq!(d.axes[0].name.as_deref(), Some("Weight"));
    assert!(d.names_partial);
    assert!(name_chars(&d) <= NAME_BUDGET, "{} name characters", name_chars(&d));
    assert_eq!(d.instances.len(), 2_000);
    assert_eq!(d.instances[0].name.chars().count(), 256);
    assert!(d.instances[1_999].name.is_empty());
    assert!(d.instances[1_999].postscript_name.is_none());
    let coords = [(*b"wght", 400.0)];
    assert!(d.instances.iter().all(|i| i.coords == coords));
}

/// 5,460 records (as many as a `name` table's 16-bit storage offset allows), each under its own
/// ID and all pointing at one 32,767-character string, every one of them naming an instance.
/// Decoding every record up front took 179 million characters and as many bytes; only what's
/// handed out is decoded now.
#[test]
fn many_records_sharing_one_long_string_stay_within_budget() {
    let long = "x".repeat(32_767);
    let ids: Vec<u16> = (300..300 + 5_460).collect();
    let records: Vec<(u16, &str)> = ids.iter().map(|&id| (id, long.as_str())).collect();
    let instances: Vec<(u16, Option<u16>)> = ids.iter().map(|&id| (id, Some(id))).collect();
    let bytes = named_instances_font(&instances, &shared_name_table(&records));
    let d = craft_font_info::read(&bytes, 0).unwrap();
    assert!(d.names_partial);
    assert!(name_chars(&d) <= NAME_BUDGET, "{} name characters", name_chars(&d));
    assert_eq!(d.instances.len(), ids.len());
}

#[test]
fn instances_with_missing_or_blank_display_names_are_kept() {
    let names = shared_name_table(&[(256, "Weight"), (301, "Test-Medium"), (302, " "), (303, "Test-Regular")]);
    let bytes = named_instances_font(&[(300, Some(301)), (302, Some(303))], &names);
    let d = craft_font_info::read(&bytes, 0).unwrap();
    assert_eq!(craft_font_info::read_named_instances(&bytes, 0).unwrap(), d.instances);
    assert!(!d.names_partial);
    assert_eq!(d.instances.len(), 2);
    assert_eq!(d.instances[0].postscript_name.as_deref(), Some("Test-Medium"));
    assert_eq!(d.instances[1].postscript_name.as_deref(), Some("Test-Regular"));
    let coords = [(*b"wght", 400.0)];
    assert!(d.instances.iter().all(|i| i.name.is_empty() && i.coords == coords));
}

/// A face whose names fit is not marked: the flag means something was cut.
#[test]
fn names_that_fit_are_not_partial() {
    assert!(!craft_font_info::read(&font(), 0).unwrap().names_partial);
}
