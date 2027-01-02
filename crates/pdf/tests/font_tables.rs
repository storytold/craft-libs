//! The font programs the writer embeds keep the source font's `OS/2` table (#1781 in DesignCraft):
//! its `fsType` is where the font states its embedding rights, and the subsetter writes none.
//! The PDF names a variable font and describes it as the instance that the text uses.
#![cfg(feature = "write")]
#![allow(clippy::unwrap_used, clippy::panic)]

use std::collections::BTreeMap;

use backend::geom::Point;
use backend::page::PageSettings;
use backend::text::{GlyphId, KrillaGlyph};
use craft_pdf::write::{self, Metadata, Writer, backend};
use hayro_syntax::object::{Dict, Name, Object, Stream};

/// A two-glyph TrueType font with an `OS/2` table whose `fsType` is 4 (Preview & Print).
const TINY_GLYF: &[u8] = include_bytes!("../../fonts-build/tests/fixture/subset/Tiny-glyf.ttf");

/// Axis values of a variable font, each with the tag of its axis.
type Coords<'a> = &'a [([u8; 4], f32)];

/// `text` set in `font_bytes` at the axis values `variations`, one glyph per character, as a one-page PDF.
fn document(font_bytes: &[u8], variations: Option<Coords<'_>>, text: &str) -> Vec<u8> {
    let face = ttf_parser::Face::parse(font_bytes, 0).unwrap();
    let glyphs: Vec<_> = text
        .char_indices()
        .map(|(start, c)| {
            let id = face.glyph_index(c).unwrap_or_else(|| panic!("the fixture covers {c:?}"));
            let advance = f32::from(face.glyph_hor_advance(id).unwrap()) / f32::from(face.units_per_em());
            KrillaGlyph::new(GlyphId::new(u32::from(id.0)), advance, 0.0, 0.0, 0.0, start..start + c.len_utf8(), None)
        })
        .collect();
    let font = write::font(font_bytes, 0, variations).unwrap();
    let mut writer = Writer::new(backend::SerializeSettings::default(), Metadata::default());
    let mut page = writer.document_mut().start_page_with(PageSettings::from_wh(200.0, 100.0).unwrap());
    let mut surface = page.surface();
    surface.draw_glyphs(Point::from_xy(20.0, 50.0), &glyphs, font, text, 18.0, false);
    surface.finish();
    page.finish();
    writer.finish().unwrap()
}

/// The decoded `FontFile2` programs of `pdf`, through the font descriptors that name them.
fn font_files(pdf: &[u8]) -> Vec<Vec<u8>> {
    let pdf = hayro_syntax::Pdf::new(std::sync::Arc::new(pdf.to_vec())).unwrap();
    pdf.objects()
        .into_iter()
        .filter_map(|o| match o {
            Object::Dict(d) => d.get::<Stream<'_>>(b"FontFile2"),
            _ => None,
        })
        .map(|s| s.decoded().unwrap().to_vec())
        .collect()
}

/// `(tag, offset, length, checksum)` of each table in the sfnt `font`.
fn tables(font: &[u8]) -> Vec<([u8; 4], usize, usize, u32)> {
    let be32 = |at: usize| u32::from_be_bytes(font[at..at + 4].try_into().unwrap());
    let n = usize::from(u16::from_be_bytes(font[4..6].try_into().unwrap()));
    (0..n)
        .map(|k| (font[12 + 16 * k..16 + 16 * k].try_into().unwrap(), be32(20 + 16 * k) as usize, be32(24 + 16 * k) as usize, be32(16 + 16 * k)))
        .collect()
}

fn checksum(data: &[u8]) -> u32 {
    data.chunks(4).fold(0u32, |sum, c| {
        let mut word = [0u8; 4];
        word[..c.len()].copy_from_slice(c);
        sum.wrapping_add(u32::from_be_bytes(word))
    })
}

fn table<'a>(font: &'a [u8], tag: &[u8; 4]) -> Option<&'a [u8]> {
    tables(font).into_iter().find(|t| &t.0 == tag).map(|(_, off, len, _)| &font[off..off + len])
}

#[test]
fn an_embedded_truetype_subset_keeps_the_os2_table_and_its_fstype() {
    let face = ttf_parser::Face::parse(TINY_GLYF, 0).unwrap();
    let text: String = ('!'..='~').filter(|c| face.glyph_index(*c).is_some()).collect();
    assert!(!text.is_empty(), "the fixture maps some ASCII");
    let files = font_files(&document(TINY_GLYF, None, &text));
    assert_eq!(files.len(), 1, "one embedded TrueType program");
    let sub = &files[0];
    let os2 = table(sub, b"OS/2").expect("the subset carries an OS/2 table");
    assert_eq!(os2, table(TINY_GLYF, b"OS/2").unwrap(), "the source's OS/2, unchanged");
    assert_eq!(u16::from_be_bytes(os2[8..10].try_into().unwrap()), 4, "fsType: Preview & Print");
    // A valid sfnt: tags in order, each table's checksum right, the whole font summing to the
    // magic number through head.checkSumAdjustment.
    let t = tables(sub);
    assert!(
        t.windows(2).all(|w| w[0].0 < w[1].0),
        "tables in tag order: {:?}",
        t.iter().map(|t| String::from_utf8_lossy(&t.0).to_string()).collect::<Vec<_>>()
    );
    for (tag, off, len, sum) in &t {
        let mut data = sub[*off..off + len].to_vec();
        if tag == b"head" {
            data[8..12].fill(0);
        }
        assert_eq!(checksum(&data), *sum, "{} checksum", String::from_utf8_lossy(tag));
        assert_eq!(off % 4, 0, "{} is 4-byte aligned", String::from_utf8_lossy(tag));
    }
    assert_eq!(checksum(sub), 0xB1B0_AFBA, "whole-font checksum");
    // And it still reads as a font with the glyphs it was given.
    let reread = ttf_parser::Face::parse(sub, 0).unwrap();
    // A subset, not the source font embedded whole: of the fixture's 11 glyphs, .notdef and the
    // ones the text uses, and only their outlines.
    assert!(
        2 <= reread.number_of_glyphs() && reread.number_of_glyphs() < face.number_of_glyphs(),
        "{} of {} glyphs",
        reread.number_of_glyphs(),
        face.number_of_glyphs()
    );
    assert!(table(sub, b"glyf").unwrap().len() < table(TINY_GLYF, b"glyf").unwrap().len(), "only the used glyphs' outlines");
    assert_eq!(reread.permissions(), face.permissions());
}

/// The fixture with the tables `new` in place of its own or beside them.
fn with_tables(new: Vec<(&[u8; 4], Vec<u8>)>) -> Vec<u8> {
    let mut all: BTreeMap<[u8; 4], Vec<u8>> =
        tables(TINY_GLYF).into_iter().map(|(tag, off, len, _)| (tag, TINY_GLYF[off..off + len].to_vec())).collect();
    all.extend(new.into_iter().map(|(tag, data)| (*tag, data)));
    let mut font = vec![0, 1, 0, 0];
    font.extend([all.len() as u16, 0, 0, 0].map(u16::to_be_bytes).concat());
    let mut offset = 12 + 16 * all.len();
    for (tag, data) in &all {
        font.extend(tag);
        font.extend([checksum(data), offset as u32, data.len() as u32].map(u32::to_be_bytes).concat());
        offset += data.len().next_multiple_of(4);
    }
    for data in all.values() {
        font.extend(data);
        font.resize(font.len().next_multiple_of(4), 0);
    }
    font
}

/// A `name` table with these strings, each with its name ID, in American English.
fn name_table(names: &[(u16, &str)]) -> Vec<u8> {
    let mut table = [0, names.len() as u16, 6 + 12 * names.len() as u16].map(u16::to_be_bytes).concat();
    let mut strings = Vec::new();
    for (id, text) in names {
        let text: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
        table.extend([3, 1, 0x409, *id, text.len() as u16, strings.len() as u16].map(u16::to_be_bytes).concat());
        strings.extend(text);
    }
    table.extend(strings);
    table
}

/// A named instance: the name ID of its style, its value on each axis, and the ID of its PostScript name.
type Instance<'a> = (u16, &'a [f32], Option<u16>);

/// An `fvar` table with `axes`, each with its least, default and greatest value.
fn fvar_table(axes: &[(&[u8; 4], [f32; 3])], instances: &[Instance<'_>]) -> Vec<u8> {
    let fixed = |value: f32| ((value * 65536.0) as i32).to_be_bytes();
    let (axis_count, instance_count) = (axes.len() as u16, instances.len() as u16);
    let mut table = [1, 0, 16, 2, axis_count, 20, instance_count, 4 * axis_count + 6].map(u16::to_be_bytes).concat();
    for (tag, range) in axes {
        table.extend(*tag);
        table.extend(range.map(fixed).concat());
        table.extend([0, 0, 1, 0]);
    }
    for (style, values, postscript) in instances {
        table.extend([*style, 0].map(u16::to_be_bytes).concat());
        table.extend(values.iter().flat_map(|value| fixed(*value)));
        table.extend(postscript.unwrap_or(0xFFFF).to_be_bytes());
    }
    table
}

const WEIGHT_AND_SLANT: [(&[u8; 4], [f32; 3]); 2] = [(b"wght", [100.0, 400.0, 900.0]), (b"slnt", [-12.0, 0.0, 0.0])];

/// A variable font with the axes weight and slant, four named instances and the names `names`.
fn variable_font(names: &[(u16, &str)]) -> Vec<u8> {
    let styles = [(300, "Regular"), (301, "Extra Bold"), (302, "Black"), (303, "TinySans-Ultra"), (304, "細")];
    let names: Vec<_> = names.iter().copied().chain(styles).collect();
    let instances: [Instance<'_>; 4] =
        [(300, &[400.0, 0.0], None), (301, &[700.0, 0.0], None), (302, &[900.0, 0.0], Some(303)), (304, &[300.0, 0.0], None)];
    with_tables(vec![(b"fvar", fvar_table(&WEIGHT_AND_SLANT, &instances)), (b"name", name_table(&names))])
}

/// What `read` finds in the dictionaries of `pdf`.
fn in_dictionaries<T>(pdf: &[u8], read: impl Fn(&Dict<'_>) -> Option<T>) -> Vec<T> {
    let pdf = hayro_syntax::Pdf::new(std::sync::Arc::new(pdf.to_vec())).unwrap();
    pdf.objects()
        .into_iter()
        .filter_map(|o| match o {
            Object::Dict(d) => read(&d),
            _ => None,
        })
        .collect()
}

/// The name that `pdf` gives its only font. The Type 0 font, the CID font and the descriptor have the same one.
fn font_name(pdf: &[u8]) -> String {
    let text = |name: Name<'_>| String::from_utf8(name.as_ref().to_vec()).unwrap();
    let mut names = in_dictionaries(pdf, |d| d.get::<Name<'_>>(b"BaseFont").map(text));
    names.extend(in_dictionaries(pdf, |d| d.get::<Name<'_>>(b"FontName").map(text)));
    assert_eq!(names.len(), 3, "{names:?}");
    assert!(names.iter().all(|name| *name == names[0]), "{names:?}");
    let (tag, name) = names[0].split_once('+').expect("the tag of a subset");
    assert!(tag.len() == 6 && tag.bytes().all(|b| b.is_ascii_uppercase()), "{tag}");
    name.to_owned()
}

/// The `/Flags` of the only font descriptor of `pdf`.
fn font_flags(pdf: &[u8]) -> i32 {
    let flags = in_dictionaries(pdf, |d| d.get::<Name<'_>>(b"FontName").and_then(|_| d.get::<i32>(b"Flags")));
    assert_eq!(flags.len(), 1, "one font descriptor");
    flags[0]
}

/// The PostScript names in the only embedded font program of `pdf`.
fn embedded_names(pdf: &[u8]) -> Vec<String> {
    let files = font_files(pdf);
    assert_eq!(files.len(), 1, "one embedded TrueType program");
    assert_eq!(checksum(&files[0]), 0xB1B0_AFBA, "whole-font checksum");
    let face = ttf_parser::Face::parse(&files[0], 0).unwrap();
    face.names().into_iter().filter(|name| name.name_id == 6).map(|name| name.to_string().unwrap()).collect()
}

#[test]
fn a_variable_font_is_named_and_described_as_its_instance() {
    let font = variable_font(&[(1, "Tiny Sans"), (6, "TinySans-Regular")]);
    let wght = |value| (*b"wght", value);
    // The coordinates, the name, the weight and the slant.
    let cases: [(Coords<'_>, &str, f32, f32); 13] = [
        (&[], "TinySans-Regular", 400.0, 0.0),
        (&[wght(400.0), (*b"slnt", 0.0)], "TinySans-Regular", 400.0, 0.0),
        (&[(*b"opsz", 12.0)], "TinySans-Regular", 400.0, 0.0),
        (&[wght(700.0)], "TinySans-ExtraBold", 700.0, 0.0),
        // The font has a PostScript name for this instance.
        (&[wght(900.0)], "TinySans-Ultra", 900.0, 0.0),
        // A value outside the axis is its greatest one, and the last value of an axis counts.
        (&[wght(5000.0)], "TinySans-Ultra", 900.0, 0.0),
        (&[wght(300.0), wght(700.0)], "TinySans-ExtraBold", 700.0, 0.0),
        // No named instance is there.
        (&[wght(652.5)], "TinySans_652.5wght", 652.5, 0.0),
        (&[wght(400.1)], "TinySans_400.1wght", 400.1, 0.0),
        // The value of an instance with a rounding error, and a value beside the instance.
        (&[wght(700.0005)], "TinySans-ExtraBold", 700.0, 0.0),
        (&[wght(700.01)], "TinySans_700.01wght", 700.01, 0.0),
        (&[(*b"slnt", -12.0), wght(700.0)], "TinySans_700wght_-12slnt", 700.0, -12.0),
        // The name of this style has no ASCII letter.
        (&[wght(300.0)], "TinySans_300wght", 300.0, 0.0),
    ];
    let mut stems = BTreeMap::new();
    for (coords, name, weight, slant) in cases {
        let pdf = document(&font, Some(coords), "A");
        assert_eq!(font_name(&pdf), name, "{coords:?}");
        assert_eq!(embedded_names(&pdf), [name], "{coords:?}: the name in the font program");
        let described = in_dictionaries(&pdf, |d| Some((d.get::<f32>(b"StemV")?, d.get::<f32>(b"ItalicAngle")?, d.get::<i32>(b"Flags")?)));
        let [(stem, angle, flags)] = described[..] else { panic!("one font descriptor: {described:?}") };
        stems.insert(weight as i32, stem);
        assert_eq!(angle, slant, "{coords:?}");
        assert_eq!(flags & 64 != 0, slant != 0.0, "{coords:?}: the italic flag");
    }
    // A heavier instance has a wider stem. The key is the weight without its fraction.
    assert!(stems.len() == 5 && stems.values().is_sorted_by(|lighter, heavier| lighter < heavier), "{stems:?}");
    assert_eq!(font_name(&document(&font, None, "A")), "TinySans-Regular");
}

#[test]
fn the_name_of_an_instance_starts_with_the_prefix_of_the_font() {
    let bold: Coords<'_> = &[(*b"wght", 700.0)];
    let named = |names: &[(u16, &str)], coords| font_name(&document(&variable_font(names), Some(coords), "A"));
    let (family, postscript) = ((1, "Tiny Sans"), (6, "TinySans-Regular"));
    assert_eq!(named(&[family, postscript, (16, "Tiny"), (25, "TinyVar")], bold), "TinyVar-ExtraBold");
    assert_eq!(named(&[family, postscript, (16, "Tiny")], bold), "Tiny-ExtraBold");
    // Without a usable family name the font keeps its own PostScript name.
    assert_eq!(named(&[(1, "細"), postscript], bold), "TinySans-Regular");
    let long = "F".repeat(80);
    assert_eq!(named(&[(1, &long)], bold), format!("{long}-ExtraBold"));
    // A name with more than 109 letters is a cut prefix and a hash, which covers the letters that were cut.
    let [one, other] = ["A", "B"].map(|end| named(&[(1, &("F".repeat(100) + end))], bold));
    for name in [&one, &other] {
        assert!(name.len() == 109 && name.starts_with(&format!("{}-", "F".repeat(73))) && name.ends_with("..."), "{name}");
    }
    assert_ne!(one, other);
    // A cut name ends between two characters.
    assert_eq!(named(&[family, (6, &"é".repeat(80))], &[]), "é".repeat(54));
    // The embedded font gets a PostScript name also when it had none.
    assert_eq!(embedded_names(&document(&variable_font(&[family]), Some(bold), "A")), ["TinySans-ExtraBold"]);
    // A PostScript name with a null character or a space, or one that is too long, is not used for an instance.
    let ultra: Coords<'_> = &[(*b"wght", 900.0)];
    for broken in ["Tiny\0Ultra", "Tiny Ultra", &"T".repeat(110)] {
        assert_eq!(named(&[family, postscript, (303, broken)], ultra), "TinySans-Black", "{broken:?}");
    }
    assert_eq!(named(&[family, (6, "Tiny\0Sans")], &[]), "TinySans");
}

#[test]
fn an_instance_of_a_serif_font_keeps_the_serif_flag() {
    let bold: Coords<'_> = &[(*b"wght", 700.0)];
    for (postscript, serif) in [("TinySerif-Regular", true), ("Tiny-Regular", false)] {
        let pdf = document(&variable_font(&[(1, "Tiny"), (6, postscript)]), Some(bold), "A");
        assert_eq!(font_name(&pdf), "Tiny-ExtraBold");
        assert_eq!(font_flags(&pdf) & 2 != 0, serif, "{postscript}");
    }
}

/// A font with `axes`, each with its least, default and greatest value, whose default instance has the slant `angle`.
fn font_with_axes(axes: &[(&[u8; 4], [f32; 3])], angle: f32) -> Vec<u8> {
    let mut post = table(TINY_GLYF, b"post").unwrap().to_vec();
    post[4..8].copy_from_slice(&((angle * 65536.0) as i32).to_be_bytes());
    let names = name_table(&[(1, "Tiny Sans"), (6, "TinySans-Regular")]);
    with_tables(vec![(b"fvar", fvar_table(axes, &[])), (b"name", names), (b"post", post)])
}

#[test]
fn the_italic_axis_sets_the_italic_flag() {
    let upright = font_with_axes(&[(b"ital", [0.0, 0.0, 1.0])], 0.0);
    let italic = font_with_axes(&[(b"ital", [0.0, 1.0, 1.0])], -10.0);
    let italic_without_angle = font_with_axes(&[(b"ital", [0.0, 1.0, 1.0])], 0.0);
    let slanted = font_with_axes(&[(b"ital", [0.0, 1.0, 1.0]), (b"slnt", [-10.0, -10.0, 0.0])], -10.0);
    for (font, value, flag, slant) in [
        (&upright, 0.0, false, 0.0),
        (&upright, 1.0, true, 0.0),
        (&italic, 1.0, true, -10.0),
        (&italic, 0.0, false, 0.0),
        (&italic_without_angle, 1.0, true, 0.0),
        // The slant has its own axis and stays.
        (&slanted, 0.0, true, -10.0),
    ] {
        let pdf = document(font, Some(&[(*b"ital", value)]), "A");
        assert_eq!(font_flags(&pdf) & 64 != 0, flag, "{value}");
        assert_eq!(in_dictionaries(&pdf, |d| d.get::<f32>(b"ItalicAngle")), [slant], "{value}");
    }
}

#[test]
fn a_small_step_on_a_short_axis_is_another_instance() {
    // The last step is the smallest that the font can store.
    for (greatest, value, name) in [(0.01, 0.0, "TinySans-Regular"), (0.01, 0.0005, "TinySans_.0005FINE"), (0.001, 0.00001, "TinySans_.00002FINE")] {
        let font = font_with_axes(&[(b"FINE", [0.0, 0.0, greatest])], 0.0);
        assert_eq!(font_name(&document(&font, Some(&[(*b"FINE", value)]), "A")), name);
    }
}

/// Technical Note #5902 leaves out the zeros at the start and at the end of a value. Only the value zero is `0`.
#[test]
fn the_value_in_a_name_has_no_zero_before_its_point() {
    let font = font_with_axes(&[(b"FINE", [-20.0, 1.0, 20.0])], 0.0);
    for (value, name) in [
        (0.0, "TinySans_0FINE"),
        (0.5, "TinySans_.5FINE"),
        (-0.5, "TinySans_-.5FINE"),
        (10.5, "TinySans_10.5FINE"),
        (-10.25, "TinySans_-10.25FINE"),
        (10.0, "TinySans_10FINE"),
    ] {
        assert_eq!(font_name(&document(&font, Some(&[(*b"FINE", value)]), "A")), name);
    }
}

#[test]
fn a_coordinate_that_is_not_finite_makes_no_font() {
    let font = variable_font(&[(1, "Tiny Sans")]);
    let made = |value| backend::text::Font::new_variable(font.clone().into(), 0, &[(backend::text::Tag::new(b"slnt"), value)]).is_some();
    assert!(made(-12.0));
    assert!(![f32::NAN, f32::INFINITY, f32::NEG_INFINITY].into_iter().any(made));
}

#[test]
fn a_name_with_too_many_axis_values_ends_with_their_hash() {
    let tags: Vec<[u8; 4]> = (b'A'..=b'P').map(|c| [c; 4]).collect();
    let axes: Vec<_> = tags.iter().map(|tag| (tag, [0.0, 0.0, 1000.0])).collect();
    let names = name_table(&[(1, "Tiny Sans"), (6, "TinySans-Regular")]);
    let font = with_tables(vec![(b"fvar", fvar_table(&axes, &[])), (b"name", names)]);
    let named = |last: f32| {
        let coords: Vec<_> = tags.iter().map(|tag| (*tag, if tag[0] == b'P' { last } else { 500.0 })).collect();
        font_name(&document(&font, Some(&coords), "A"))
    };
    let (one, other) = (named(1.0), named(2.0));
    for name in [&one, &other] {
        let hash = name.strip_prefix("TinySans-").and_then(|rest| rest.strip_suffix("...")).unwrap_or_else(|| panic!("{name}"));
        assert!(hash.len() == 32 && hash.bytes().all(|b| b.is_ascii_hexdigit()), "{name}");
    }
    assert_ne!(one, other, "the last axis is part of the hash");
}

/// A glyph with color layers is written as a Type 3 font, which has the name without the tag of a subset.
#[test]
fn a_type_3_font_is_named_and_described_as_its_instance() {
    let glyph = ttf_parser::Face::parse(TINY_GLYF, 0).unwrap().glyph_index('A').unwrap().0;
    // `COLR` version 0: one base glyph with one layer, the glyph itself in the color of the text.
    let mut colr = [0u16, 1, 0, 14, 0, 20, 1].map(u16::to_be_bytes).concat();
    colr.extend([glyph, 0, 1, glyph, 0xFFFF].map(u16::to_be_bytes).concat());
    let axes: [(&[u8; 4], [f32; 3]); 2] = [(b"wght", [100.0, 400.0, 900.0]), (b"wdth", [75.0, 100.0, 125.0])];
    let names = name_table(&[(1, "Tiny Sans"), (6, "TinySans-Regular"), (300, "Bold Condensed")]);
    let fvar = fvar_table(&axes, &[(300, &[700.0, 75.0], None)]);
    let font = with_tables(vec![(b"COLR", colr), (b"fvar", fvar), (b"name", names)]);
    let cases: [(Coords<'_>, &str, i32, &str); 4] = [
        (&[], "TinySans-Regular", 400, "Normal"),
        (&[(*b"wght", 700.0), (*b"wdth", 75.0)], "TinySans-BoldCondensed", 700, "Condensed"),
        // A width between two classes has the nearest one.
        (&[(*b"wdth", 80.0)], "TinySans_80wdth", 400, "Condensed"),
        (&[(*b"wdth", 110.0)], "TinySans_110wdth", 400, "SemiExpanded"),
    ];
    for (coords, name, weight, stretch) in cases {
        let pdf = document(&font, Some(coords), "A");
        let text = |d: &Dict<'_>, key: &[u8]| d.get::<Name<'_>>(key).map(|name| name.as_str().to_owned());
        let fonts = in_dictionaries(&pdf, |d| text(d, b"Subtype").filter(|kind| kind == "Type3").and_then(|_| text(d, b"Name")));
        assert_eq!(fonts, [name]);
        let described = in_dictionaries(&pdf, |d| Some((text(d, b"FontName")?, d.get::<i32>(b"FontWeight")?, text(d, b"FontStretch")?)));
        assert_eq!(described, [(name.to_owned(), weight, stretch.to_owned())]);
    }
}

/// A font whose glyphs 1, 2 and so on are `characters`, in the order of their codes. Glyph `n` is `100 * n` units wide.
#[cfg(feature = "write-simple-text")]
fn font_by_width(characters: &[char]) -> Vec<u8> {
    assert!(characters.is_sorted() && characters.len() <= 10, "the fixture has 11 glyphs");
    let count = characters.len() as u32;
    let mut cmap = [0u16, 1, 3, 10, 0, 12, 12, 0].map(u16::to_be_bytes).concat();
    cmap.extend([16 + 12 * count, 0, count].map(u32::to_be_bytes).concat());
    for (c, glyph) in characters.iter().zip(1u32..) {
        cmap.extend([u32::from(*c), u32::from(*c), glyph].map(u32::to_be_bytes).concat());
    }
    let mut hhea = table(TINY_GLYF, b"hhea").unwrap().to_vec();
    hhea[34..36].copy_from_slice(&11u16.to_be_bytes());
    let hmtx = (0..11u16).flat_map(|glyph| [100 * glyph, 0]).flat_map(u16::to_be_bytes).collect();
    with_tables(vec![(b"cmap", cmap), (b"hhea", hhea), (b"hmtx", hmtx)])
}

/// The width of the glyph that `draw_text` draws `c` with in `font`.
#[cfg(feature = "write-simple-text")]
fn drawn_width(font: &[u8], c: char, direction: backend::text::TextDirection) -> f32 {
    use hayro_syntax::object::Array;

    let font = write::font(font, 0, None).unwrap();
    let mut writer = Writer::new(backend::SerializeSettings::default(), Metadata::default());
    let mut page = writer.document_mut().start_page_with(PageSettings::from_wh(200.0, 100.0).unwrap());
    let mut surface = page.surface();
    surface.draw_text(Point::from_xy(20.0, 50.0), font, 18.0, &c.to_string(), false, direction);
    surface.finish();
    page.finish();
    let pdf = writer.finish().unwrap();
    let widths = in_dictionaries(&pdf, |d| d.get::<Array<'_>>(b"W").and_then(|w| w.iter::<f32>().last()));
    assert_eq!(widths.len(), 1, "one CID font with widths");
    widths[0]
}

/// The pairs are from Unicode's `BidiMirroring.txt`.
#[cfg(feature = "write-simple-text")]
#[test]
fn right_to_left_text_shows_both_signs_of_a_pair_mirrored() {
    use backend::text::TextDirection::{Auto, LeftToRight, RightToLeft};

    let pairs = [('(', ')'), ('\u{2254}', '\u{2255}'), ('≤', '≥'), ('⊢', '⊣'), ('⟕', '⟖')];
    let characters: Vec<char> = pairs.iter().flat_map(|(a, b)| [*a, *b]).collect();
    let font = font_by_width(&characters);
    let width = |c: char| 100.0 * (characters.iter().position(|x| *x == c).unwrap() + 1) as f32;
    for (a, b) in pairs {
        for (sign, mirrored) in [(a, b), (b, a)] {
            assert_eq!(drawn_width(&font, sign, RightToLeft), width(mirrored), "{sign} from right to left");
            assert_eq!(drawn_width(&font, sign, LeftToRight), width(sign), "{sign} from left to right");
            assert_eq!(drawn_width(&font, sign, Auto), width(sign), "{sign} alone has no direction of its own");
        }
    }
    // A font without the other sign shows the one it has.
    assert_eq!(drawn_width(&font_by_width(&['≥']), '≥', RightToLeft), 100.0);
}
