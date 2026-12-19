use super::{Error, FontSource, Limits, OutlineElement, PointKind, read_package, read_ufoz};
use std::collections::BTreeMap;

fn plist(body: &str) -> Vec<u8> {
    format!("<?xml version='1.0'?><plist version='1.0'>{body}</plist>").into_bytes()
}

fn fixture() -> BTreeMap<String, Vec<u8>> {
    BTreeMap::from([
        ("metainfo.plist".into(), plist("<dict><key>formatVersion</key><integer>3</integer></dict>")),
        ("layercontents.plist".into(), plist("<array><array><string>public.default</string><string>glyphs</string></array><array><string>Sketch</string><string>glyphs.sketch</string></array></array>")),
        ("fontinfo.plist".into(), plist("<dict><key>familyName</key><string>Fixture Font</string><key>unitsPerEm</key><integer>1000</integer><key>ascender</key><integer>780</integer><key>descender</key><real>-220.5</real></dict>")),
        ("glyphs/contents.plist".into(), plist("<dict><key>A</key><string>A_.glif</string><key>composite</key><string>comp.glif</string></dict>")),
        ("glyphs/A_.glif".into(), b"<glyph name='stale-name' format='2'><advance width='620.5'/><unicode hex='0041'/><unicode hex='1D400'/><anchor x='300' y='700' name='top'/><outline><contour identifier='outline'><point x='100' y='0' type='line'/><point x='200' y='500'/><point x='400' y='500'/><point x='500' y='0' type='curve' smooth='yes'/></contour></outline></glyph>".to_vec()),
        ("glyphs/comp.glif".into(), b"<glyph name='composite' format='2'><advance width='640'/><unicode hex='0042'/><outline><component base='A' xyScale='0.25' xOffset='40'/></outline></glyph>".to_vec()),
        ("groups.plist".into(), plist("<dict><key>public.kern1.A</key><array><string>A</string><string>composite</string></array></dict>")),
        ("kerning.plist".into(), plist("<dict><key>public.kern1.A</key><dict><key>A</key><real>-20.5</real></dict><key>A</key><dict><key>composite</key><integer>0</integer></dict></dict>")),
        ("features.fea".into(), b"feature liga { sub A A by composite; } liga;".to_vec()),
    ])
}

fn package(files: &BTreeMap<String, Vec<u8>>, limits: Limits) -> Result<FontSource, Error> {
    read_package(|name, _max| Ok(files.get(name).cloned()), limits)
}

fn zip(files: &BTreeMap<String, Vec<u8>>, root: &str) -> Result<Vec<u8>, Error> {
    let mut writer = craft_zip::Writer::new();
    for (name, bytes) in files {
        writer.add(&format!("{root}/{name}"), bytes, craft_zip::Compression::Deflated)?;
    }
    Ok(writer.finish()?)
}

#[test]
fn package_and_zip_read_the_same_editable_font_source() -> Result<(), Error> {
    let files = fixture();
    let source = package(&files, Limits::default())?;
    let archived = read_ufoz(&zip(&files, "Any root name")?, Limits::default())?;
    assert_eq!(source, archived);
    assert_eq!(source.font_info["familyName"].as_str(), Some("Fixture Font"));
    assert_eq!(source.font_info["unitsPerEm"].as_int(), Some(1000));
    assert_eq!(source.default_layer, "public.default");
    assert_eq!(source.other_layers, ["Sketch"]);
    let a = &source.glyphs["A"];
    assert_eq!(a.unicodes, ['A', '\u{1d400}']);
    assert_eq!(a.width, 620.5);
    assert_eq!(a.anchors[0].name.as_deref(), Some("top"));
    let OutlineElement::Contour(contour) = &a.outline[0] else { return Err(Error::Malformed("expected contour".into())) };
    assert_eq!(contour.identifier.as_deref(), Some("outline"));
    assert_eq!(contour.points[1].kind, PointKind::OffCurve);
    assert!(contour.points[3].smooth);
    let OutlineElement::Component(component) = &source.glyphs["composite"].outline[0] else {
        return Err(Error::Malformed("expected component".into()));
    };
    assert_eq!(component.base, "A");
    assert_eq!(component.transform, [1.0, 0.25, 0.0, 1.0, 40.0, 0.0]);
    assert_eq!(source.groups["public.kern1.A"], ["A", "composite"]);
    assert_eq!(source.kerning["public.kern1.A"]["A"], -20.5);
    assert_eq!(source.kerning["A"]["composite"], 0.0);
    assert!(source.features.as_deref().is_some_and(|text| text.contains("sub A A")));
    Ok(())
}

#[test]
fn default_layer_directory_can_have_a_custom_layer_name() -> Result<(), Error> {
    let mut files = fixture();
    files.insert("layercontents.plist".into(), plist("<array><array><string>Sketch</string><string>glyphs.sketch</string></array><array><string>Drawing</string><string>glyphs</string></array></array>"));
    let source = package(&files, Limits::default())?;
    assert_eq!(source.default_layer, "Drawing");
    assert!(source.glyphs.contains_key("A"));
    assert_eq!(source.other_layers, ["Sketch"]);
    files.insert("layercontents.plist".into(), plist("<array><array><string>public.default</string><string>glyphs.sketch</string></array><array><string>Drawing</string><string>glyphs</string></array></array>"));
    assert!(package(&files, Limits::default()).is_err());
    Ok(())
}

#[test]
fn rejects_escaped_contents_paths_and_duplicate_casefolded_file_names() {
    for contents in [
        "<dict><key>A</key><string>../outside.glif</string></dict>",
        "<dict><key>A</key><string>A_.glif</string><key>B</key><string>a_.GLIF</string></dict>",
        "<dict><key>A</key><string>A_.glif</string><key>A</key><string>comp.glif</string></dict>",
    ] {
        let mut files = fixture();
        files.insert("glyphs/contents.plist".into(), plist(contents));
        files.insert("glyphs/a_.GLIF".into(), b"<glyph format='2'/>".to_vec());
        let mut reads = Vec::new();
        let result = read_package(
            |name, _| {
                reads.push(name.to_owned());
                Ok(files.get(name).cloned())
            },
            Limits::default(),
        );
        assert!(matches!(result, Err(Error::Malformed(_))));
        assert!(!reads.iter().any(|name| name.contains("..")));
        assert!(!reads.iter().any(|name| name.to_ascii_lowercase().ends_with(".glif")));
    }
}

#[test]
fn rejects_unicode_case_fold_collisions_in_each_name_scope() -> Result<(), Error> {
    let mut files = fixture();
    files.insert("glyphs/contents.plist".into(), plist("<dict><key>A</key><string>σ.glif</string><key>B</key><string>ς.glif</string></dict>"));
    for name in ["glyphs/σ.glif", "glyphs/ς.glif"] {
        files.insert(name.into(), b"<glyph format='2'/>".to_vec());
    }
    let mut reads = Vec::new();
    let result = read_package(
        |name, _| {
            reads.push(name.to_owned());
            Ok(files.get(name).cloned())
        },
        Limits::default(),
    );
    assert!(matches!(result, Err(Error::Malformed(_))));
    assert!(!reads.iter().any(|name| name.ends_with(".glif")));

    let mut files = fixture();
    files.insert("layercontents.plist".into(), plist("<array><array><string>public.default</string><string>glyphs</string></array><array><string>One</string><string>glyphs.σ</string></array><array><string>Two</string><string>glyphs.ς</string></array></array>"));
    assert!(matches!(package(&files, Limits::default()), Err(Error::Malformed(_))));

    let mut files = fixture();
    files.insert("data/σ".into(), b"one".to_vec());
    files.insert("data/ς".into(), b"two".to_vec());
    assert!(matches!(read_ufoz(&zip(&files, "Font")?, Limits::default()), Err(Error::Malformed(_))));
    Ok(())
}

#[test]
fn archived_directory_slash_counts_toward_the_path_budget() -> Result<(), Error> {
    let files = fixture();
    let cap = files.keys().map(|name| "Font/".len() + name.len()).max().ok_or_else(|| Error::Malformed("empty fixture".into()))?;
    let limits = Limits { max_path_bytes: cap, ..Limits::default() };
    for extra in [0, 1] {
        let mut writer = craft_zip::Writer::new();
        for (name, bytes) in &files {
            writer.add(&format!("Font/{name}"), bytes, craft_zip::Compression::Stored)?;
        }
        let directory = format!("Font/{}/", "x".repeat(cap - "Font//".len() + extra));
        assert_eq!(directory.len(), cap + extra);
        writer.add_directory(&directory)?;
        let result = read_ufoz(&writer.finish()?, limits);
        if extra == 0 {
            assert!(result.is_ok());
        } else {
            assert!(matches!(result, Err(Error::Limit("archive path bytes"))));
        }
    }
    Ok(())
}

#[test]
fn reads_an_archive_glyph_with_a_legacy_decoded_filename() -> Result<(), Error> {
    let mut files = fixture();
    files.insert("glyphs/contents.plist".into(), plist("<dict><key>A</key><string>café.glif</string></dict>"));
    files.insert("glyphs/cafX.glif".into(), b"<glyph format='2'><advance width='500'/></glyph>".to_vec());
    let mut bytes = zip(&files, "Font")?;
    let mut at = 0;
    let mut replacements = 0;
    let spelling = b"Font/glyphs/cafX.glif";
    while let Some(found) = bytes[at..].windows(spelling.len()).position(|word| word == spelling) {
        bytes[at + found + "Font/glyphs/caf".len()] = 0x82; // CP437 é, with the writer's ASCII name flag.
        at += found + spelling.len();
        replacements += 1;
    }
    assert_eq!(replacements, 2, "local and central entry names");
    let source = read_ufoz(&bytes, Limits::default())?;
    assert_eq!(source.glyphs["A"].width, 500.0);
    Ok(())
}

#[test]
fn archive_lookup_keeps_the_contents_filename_spelling() -> Result<(), Error> {
    let mut files = fixture();
    files.insert("glyphs/contents.plist".into(), plist("<dict><key>A</key><string>a_.GLIF</string></dict>"));
    let bytes = zip(&files, "Font")?;
    assert!(matches!(read_ufoz(&bytes, Limits::default()), Err(Error::Missing(name)) if name == "glyphs/a_.GLIF"));
    Ok(())
}

#[test]
fn rejects_ambiguous_archive_and_unsafe_component_graphs() -> Result<(), Error> {
    let mut writer = craft_zip::Writer::new();
    for (name, bytes) in fixture() {
        writer.add(&format!("Font/{name}"), &bytes, craft_zip::Compression::Stored)?;
    }
    writer.add("Another/file", b"x", craft_zip::Compression::Stored)?;
    assert!(read_ufoz(&writer.finish()?, Limits::default()).is_err());
    let mut writer = craft_zip::Writer::new();
    for (name, bytes) in fixture() {
        writer.add(&format!("Font/{name}"), &bytes, craft_zip::Compression::Stored)?;
    }
    writer.add("Font/glyphs", b"not a directory", craft_zip::Compression::Stored)?;
    assert!(read_ufoz(&writer.finish()?, Limits::default()).is_err());
    for base in ["missing", "composite"] {
        let mut files = fixture();
        files.insert("glyphs/comp.glif".into(), format!("<glyph format='2'><outline><component base='{base}'/></outline></glyph>").into_bytes());
        assert!(package(&files, Limits::default()).is_err());
    }
    let mut files = fixture();
    files.insert("glyphs/A_.glif".into(), b"<glyph format='2'><outline><component base='composite'/></outline></glyph>".to_vec());
    assert!(package(&files, Limits::default()).is_err());
    Ok(())
}

#[test]
fn malformed_glyph_coordinates_and_segments_are_refused() {
    let invalid = [
        "<outline><contour><point x='NaN' y='0' type='move'/></contour></outline>",
        "<outline><contour><point x='1' y='0' type='line'/><point x='2' y='0' type='move'/></contour></outline>",
        "<outline><contour><point x='1' y='0' type='move'/><point x='2' y='0'/></contour></outline>",
        "<outline><contour><point x='1' y='0'/><point x='2' y='0' type='line'/></contour></outline>",
        "<outline><component base='A' xScale='inf'/></outline>",
        "<unicode hex='D800'/>",
        "<unicode hex='+41'/>",
        "<advance width='3'/><advance width='4'/>",
        "<outline><contour><point x='1' y='2' type='move'/></wrong></outline>",
        "<note>&unresolved;</note>",
        "<outline>unexpected text</outline>",
    ];
    for body in invalid {
        let mut files = fixture();
        files.insert("glyphs/comp.glif".into(), format!("<glyph format='2'>{body}</glyph>").into_bytes());
        assert!(package(&files, Limits::default()).is_err(), "{body}");
    }
}

#[test]
fn retains_custom_metadata_and_reports_unrepresented_glyph_aids() -> Result<(), Error> {
    let mut files = fixture();
    files.insert("lib.plist".into(), plist("<dict><key>org.fixture.name</key><string>Project</string></dict>"));
    files.insert("glyphs/A_.glif".into(), b"<glyph format='2'><note>Draft A</note><image fileName='sketch.png'/><guideline y='20'/><lib><dict><key>org.fixture.note</key><string>Keep</string></dict></lib></glyph>".to_vec());
    let source = package(&files, Limits::default())?;
    assert_eq!(source.lib["org.fixture.name"].as_str(), Some("Project"));
    let glyph = &source.glyphs["A"];
    assert_eq!(glyph.note.as_deref(), Some("Draft A"));
    assert_eq!(glyph.lib["org.fixture.note"].as_str(), Some("Keep"));
    assert_eq!(glyph.omitted, ["guideline", "image"]);
    Ok(())
}

#[test]
fn glyph_metadata_uses_original_file_bytes() -> Result<(), Error> {
    let mut files = fixture();
    let limits = Limits { max_file_bytes: 512, ..Limits::default() };
    for value in ["a".repeat(240), ">".repeat(240)] {
        files.insert(
            "glyphs/A_.glif".into(),
            format!("<glyph format='2'><lib><dict><key>text</key><string>{value}</string></dict></lib></glyph>").into_bytes(),
        );
        assert!(files.values().all(|file| file.len() <= limits.max_file_bytes));
        let source = package(&files, limits)?;
        assert_eq!(source.glyphs["A"].lib["text"].as_str(), Some(value.as_str()));
        assert_eq!(read_ufoz(&zip(&files, "Font")?, limits)?, source);
    }
    files.insert(
        "glyphs/A_.glif".into(),
        b"<glyph format='2'><lib><dict><key>text</key><string><![CDATA[a>&b]]>&lt;</string><key>empty</key><dict/></dict></lib></glyph>".to_vec(),
    );
    let source = package(&files, limits)?;
    assert_eq!(source.glyphs["A"].lib["text"].as_str(), Some("a>&b<"));
    assert_eq!(read_ufoz(&zip(&files, "Font")?, limits)?, source);
    Ok(())
}

#[test]
fn glyph_identifiers_follow_the_ufo_ascii_and_length_rules() -> Result<(), Error> {
    let mut files = fixture();
    for identifier in ["é".to_owned(), "x".repeat(101)] {
        files.insert(
            "glyphs/A_.glif".into(),
            format!("<glyph format='2'><outline><contour><point x='0' y='0' type='move' identifier='{identifier}'/></contour></outline></glyph>")
                .into_bytes(),
        );
        assert!(matches!(package(&files, Limits::default()), Err(Error::Malformed(_))));
    }
    let identifier = "x".repeat(100);
    files.insert(
        "glyphs/A_.glif".into(),
        format!("<glyph format='2'><outline><contour><point x='0' y='0' type='move' identifier='{identifier}'/></contour></outline></glyph>")
            .into_bytes(),
    );
    let source = package(&files, Limits::default())?;
    let OutlineElement::Contour(contour) = &source.glyphs["A"].outline[0] else { return Err(Error::Malformed("expected contour".into())) };
    assert_eq!(contour.points[0].identifier.as_deref(), Some(identifier.as_str()));
    assert!(matches!(package(&files, Limits { max_name_bytes: 99, ..Limits::default() }), Err(Error::Limit("name bytes"))));
    Ok(())
}

#[test]
fn accepts_cyclic_quadratic_contours_and_curve_control_variations() -> Result<(), Error> {
    let mut files = fixture();
    files.insert("glyphs/A_.glif".into(), b"<glyph format='2'><outline><contour><point x='1' y='2'/><point x='4' y='2'/><point x='3' y='0'/></contour><contour><point x='0' y='0' type='move'/><point x='1' y='1' type='curve'/><point x='2' y='3'/><point x='4' y='1' type='curve'/></contour></outline></glyph>".to_vec());
    let source = package(&files, Limits::default())?;
    assert_eq!(source.glyphs["A"].outline.len(), 2);
    Ok(())
}

fn utf16(text: &str, big_endian: bool, mark: bool) -> Vec<u8> {
    mark.then_some('\u{feff}')
        .into_iter()
        .chain(text.chars())
        .collect::<String>()
        .encode_utf16()
        .flat_map(|unit| if big_endian { unit.to_be_bytes() } else { unit.to_le_bytes() })
        .collect()
}

#[test]
fn utf16_glyphs_are_decoded_strictly() -> Result<(), Error> {
    let mut files = fixture();
    for (big_endian, mark) in [(false, true), (true, true), (false, false), (true, false)] {
        let valid = utf16("<glyph format='2'><note>x\u{1d400}\u{fffd}</note></glyph>", big_endian, mark);
        files.insert("glyphs/A_.glif".into(), valid.clone());
        assert_eq!(package(&files, Limits::default())?.glyphs["A"].note.as_deref(), Some("x\u{1d400}\u{fffd}"));

        // Replace the first half of the surrogate pair, then the second, with the letter beside it.
        let letter = if big_endian { [0, b'x'] } else { [b'x', 0] };
        let pair = valid.as_chunks::<2>().0.iter().position(|unit| *unit == letter).map(|unit| unit * 2 + 2);
        let pair = pair.ok_or_else(|| Error::Malformed("no note in the fixture".into()))?;
        let mut invalid = Vec::new();
        for half in [pair, pair + 2] {
            let mut bytes = valid.clone();
            bytes[half..half + 2].copy_from_slice(&letter);
            invalid.push(bytes);
        }
        let mut odd = valid;
        odd.push(0);
        invalid.push(odd);
        for bytes in invalid {
            files.insert("glyphs/A_.glif".into(), bytes);
            assert!(matches!(package(&files, Limits::default()), Err(Error::Malformed(_))), "big endian {big_endian}, mark {mark}");
            assert!(matches!(read_ufoz(&zip(&files, "Font")?, Limits::default()), Err(Error::Malformed(_))));
        }
    }
    Ok(())
}

#[test]
fn file_limit_counts_stored_bytes_of_utf16_property_lists() -> Result<(), Error> {
    let limits = Limits { max_file_bytes: 600, ..Limits::default() };
    let value = "漢".repeat(200);
    let dict = format!("<dict><key>text</key><string>{value}</string></dict>");
    let mut files = fixture();
    files.insert("glyphs/A_.glif".into(), utf16(&format!("<glyph format='2'><lib>{dict}</lib></glyph>"), false, true));
    files.insert("lib.plist".into(), utf16(&dict, true, true));
    assert!(files.values().all(|file| file.len() <= limits.max_file_bytes));
    assert!(dict.len() > limits.max_file_bytes);
    let source = package(&files, limits)?;
    assert_eq!(source.glyphs["A"].lib["text"].as_str(), Some(value.as_str()));
    assert_eq!(source.lib["text"].as_str(), Some(value.as_str()));
    assert_eq!(read_ufoz(&zip(&files, "Font")?, limits)?, source);

    let long = format!("<dict><key>text</key><string>{}</string></dict>", "漢".repeat(300));
    files.insert("lib.plist".into(), utf16(&long, true, true));
    assert!(matches!(package(&files, limits), Err(Error::Limit("file or total bytes"))));
    Ok(())
}

#[test]
fn rejects_archive_directories_that_differ_only_in_case() -> Result<(), Error> {
    for (entries, directories) in [
        (&["Font/data/a", "Font/DATA/b"][..], &[][..]),
        (&["Font/data/a", "Font/data-x", "Font/data.x/a", "Font/Data/b"], &[]),
        (&["Font/data/x/a", "Font/data/X/b"], &[]),
        (&["Font/data/σ/a", "Font/data/ς/b"], &[]),
        (&["Font/DATA/b"], &["Font/data/"]),
        (&["Font/DATA/x/b"], &["Font/data/"]),
        (&["Font/data/x/b"], &["Font/data/", "Font/DATA/y/"]),
        (&[], &["Font/data/", "Font/DATA/"]),
    ] {
        let mut writer = craft_zip::Writer::new();
        for (name, bytes) in fixture() {
            writer.add(&format!("Font/{name}"), &bytes, craft_zip::Compression::Stored)?;
        }
        for name in entries {
            writer.add(name, b"x", craft_zip::Compression::Stored)?;
        }
        for name in directories {
            writer.add_directory(name)?;
        }
        let result = read_ufoz(&writer.finish()?, Limits::default());
        assert!(matches!(result, Err(Error::Malformed(_))), "{entries:?} {directories:?}: {result:?}");
    }
    // One spelling for each directory is accepted, with or without its own entry.
    let mut writer = craft_zip::Writer::new();
    for (name, bytes) in fixture() {
        writer.add(&format!("Font/{name}"), &bytes, craft_zip::Compression::Stored)?;
    }
    for name in ["Font/Data/a/one", "Font/Data/B/two", "Font/Data-a/Three", "Font/data.a/three"] {
        writer.add(name, b"x", craft_zip::Compression::Stored)?;
    }
    writer.add_directory("Font/")?;
    writer.add_directory("Font/Data/")?;
    assert_eq!(read_ufoz(&writer.finish()?, Limits::default())?, package(&fixture(), Limits::default())?);
    Ok(())
}

#[test]
fn a_minor_format_version_must_be_a_non_negative_integer() {
    for (minor, valid) in [
        ("", true),
        ("<key>formatVersionMinor</key><integer>0</integer>", true),
        ("<key>formatVersionMinor</key><integer>-1</integer>", false),
        ("<key>formatVersionMinor</key><real>0.5</real>", false),
        ("<key>formatVersionMinor</key><string>0</string>", false),
    ] {
        let mut files = fixture();
        files.insert("metainfo.plist".into(), plist(&format!("<dict><key>formatVersion</key><integer>3</integer>{minor}</dict>")));
        let result = package(&files, Limits::default());
        assert!(if valid { result.is_ok() } else { matches!(result, Err(Error::Malformed(_))) }, "{minor}");
    }
}

#[test]
fn reads_a_glyph_file_whose_name_windows_reserves() -> Result<(), Error> {
    let mut files = fixture();
    files.insert("glyphs/contents.plist".into(), plist("<dict><key>A</key><string>CON.glif</string></dict>"));
    files.insert("glyphs/CON.glif".into(), b"<glyph format='2'><advance width='500'/></glyph>".to_vec());
    let source = package(&files, Limits::default())?;
    assert_eq!(source.glyphs["A"].width, 500.0);
    assert_eq!(read_ufoz(&zip(&files, "Font")?, Limits::default())?, source);
    Ok(())
}

#[test]
fn enforces_read_and_expansion_budgets() -> Result<(), Error> {
    let files = fixture();
    for limits in [
        Limits { max_glyphs: 1, ..Limits::default() },
        Limits { max_points: 3, ..Limits::default() },
        Limits { max_components: 0, ..Limits::default() },
        Limits { max_expanded_points: 5, ..Limits::default() },
        Limits { max_expanded_components: 0, ..Limits::default() },
        Limits { max_kerning_pairs: 1, ..Limits::default() },
        Limits { max_file_bytes: 32, ..Limits::default() },
        Limits { max_total_bytes: 64, ..Limits::default() },
    ] {
        assert!(package(&files, limits).is_err());
    }
    let bytes = zip(&files, "Font")?;
    assert!(read_ufoz(&bytes, Limits { max_archive_entries: 2, ..Limits::default() }).is_err());
    assert!(read_ufoz(&bytes, Limits { max_archive_bytes: 10, ..Limits::default() }).is_err());
    assert!(read_ufoz(&bytes, Limits { max_path_bytes: 10, ..Limits::default() }).is_err());
    Ok(())
}
