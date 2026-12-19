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
        let mut reads = Vec::new();
        let result = read_package(
            |name, _| {
                reads.push(name.to_owned());
                Ok(files.get(name).cloned())
            },
            Limits::default(),
        );
        assert!(result.is_err());
        assert!(!reads.iter().any(|name| name.contains("..")));
    }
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
fn accepts_cyclic_quadratic_contours_and_curve_control_variations() -> Result<(), Error> {
    let mut files = fixture();
    files.insert("glyphs/A_.glif".into(), b"<glyph format='2'><outline><contour><point x='1' y='2'/><point x='4' y='2'/><point x='3' y='0'/></contour><contour><point x='0' y='0' type='move'/><point x='1' y='1' type='curve'/><point x='2' y='3'/><point x='4' y='1' type='curve'/></contour></outline></glyph>".to_vec());
    let source = package(&files, Limits::default())?;
    assert_eq!(source.glyphs["A"].outline.len(), 2);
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
