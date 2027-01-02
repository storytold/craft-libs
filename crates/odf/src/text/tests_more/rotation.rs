//! Rotated and mirrored shapes and pictures (ODF 1.3 §19.228 `draw:transform`, §20.112
//! `draw:mirror-horizontal`/`-vertical` of a custom shape's geometry): a turn in the file
//! (anticlockwise, about the shape's top left corner, then moved) opens as WordCraft's
//! (clockwise about the centre of the unrotated box at its offset), and is written back.

use crate::text::tests::{NS_T, content_of, package, zip_of};
use crate::text::{export, import};
use craft_wordmodel::Document;
use craft_wordmodel::para::{Float, InlineObject, Wrap};

const NS_D: &str = r#"xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" xmlns:xlink="http://www.w3.org/1999/xlink""#;

/// Each object's (offset, rotation, flips, floats), rounded.
fn placed(d: &Document) -> Vec<((f32, f32), f32, (bool, bool), bool)> {
    let r = |v: f32| (v * 10.0).round() / 10.0;
    d.body
        .iter()
        .filter_map(|b| b.as_para())
        .flat_map(|p| p.objects.iter())
        .filter_map(|o| match o {
            InlineObject::Shape { float, .. } | InlineObject::Image { float, .. } => Some(float),
            _ => None,
        })
        .map(|f: &Float| ((r(f.x), r(f.y)), r(f.rot), (f.flip_h, f.flip_v), f.wrap != Wrap::Inline))
        .collect()
}

/// LibreOffice's own: a rectangle turned 30° and an arrow turned 90°, both anticlockwise, whose
/// unrotated boxes sit at (0.3937in, 0.1969in) and (2.756in, 0.1969in); an arrow mirrored.
fn open() -> Document {
    let content = format!(
        r#"<office:document-content {NS_T} {NS_D}><office:body><office:text><text:p>
<draw:custom-shape text:anchor-type="paragraph" svg:width="1.5752in" svg:height="0.5906in" draw:transform="rotate (0.523598775598299) translate (0.351388888888889in 0.629861111111111in)"><draw:enhanced-geometry draw:type="rectangle"/></draw:custom-shape>
<draw:custom-shape text:anchor-type="paragraph" svg:width="1.1815in" svg:height="0.5906in" draw:transform="rotate (1.5707963267949) translate (3.05138888888889in 1.08194444444444in)"><draw:enhanced-geometry draw:type="right-arrow"/></draw:custom-shape>
<draw:custom-shape text:anchor-type="paragraph" svg:width="1in" svg:height="0.5in" svg:x="1in" svg:y="2in"><draw:enhanced-geometry draw:type="right-arrow" draw:mirror-horizontal="true"/></draw:custom-shape>
<draw:custom-shape text:anchor-type="as-char" svg:width="1in" svg:height="0.5in" draw:transform="rotate (-0.785398163397448) translate (0in 0in)"><draw:enhanced-geometry draw:type="diamond" draw:mirror-vertical="true"/></draw:custom-shape>
text</text:p></office:text></office:body></office:document-content>"#
    );
    import(&package(&content, None)).unwrap()
}

#[test]
fn turned_shapes_open_turned_about_their_centre() {
    assert_eq!(
        placed(&open()),
        [
            ((28.3, 14.2), 330.0, (false, false), true),
            ((198.4, 14.1), 270.0, (false, false), true),
            ((72.0, 144.0), 0.0, (true, false), true),
            // In line with the text: turned 45° clockwise, mirrored, still in line.
            ((0.0, 0.0), 45.0, (false, true), false),
        ]
    );
}

#[test]
fn turned_shapes_round_trip() {
    let d = open();
    let bytes = export(&d).unwrap();
    let c = content_of(&bytes);
    assert!(c.contains("draw:transform=\"rotate (") && c.contains("draw:mirror-horizontal=\"true\""), "{c}");
    assert_eq!(placed(&import(&bytes).unwrap()), placed(&d));
}

#[test]
fn a_turned_picture_opens_and_saves_turned() {
    let png = [b"\x89PNG\r\n\x1a\n".as_slice(), &[7u8; 64]].concat();
    let content = format!(
        r#"<office:document-content {NS_T} {NS_D}><office:body><office:text><text:p><draw:frame text:anchor-type="paragraph" svg:width="2in" svg:height="1in" draw:transform="rotate (1.5707963267949) translate (1in 3in)"><draw:image xlink:href="Pictures/a.png"/></draw:frame>Text.</text:p></office:text></office:body></office:document-content>"#
    );
    let d = import(&zip_of(&[("content.xml", content.as_bytes()), ("Pictures/a.png", &png)])).unwrap();
    // Centre: (1in, 3in) + the half size turned a quarter anticlockwise, (0.5in, -1in): the
    // unrotated box's top left is half its size back from (1.5in, 2in).
    assert_eq!(placed(&d), [((36.0, 108.0), 270.0, (false, false), true)]);
    assert_eq!(placed(&import(&export(&d).unwrap()).unwrap()), placed(&d));
}

/// A picture is mirrored by its frame's graphic style (`style:mirror`), in line, floating or
/// turned; a style saying `none` undoes its parent's.
#[test]
fn a_mirrored_picture_opens_and_saves_mirrored() {
    let png = [b"\x89PNG\r\n\x1a\n".as_slice(), &[7u8; 64]].concat();
    let frame = |style: &str, at: &str| {
        format!(
            r#"<draw:frame draw:style-name="{style}" {at} svg:width="2in" svg:height="1in"><draw:image xlink:href="Pictures/a.png"/></draw:frame>"#
        )
    };
    let style = |name: &str, parent: &str, mirror: &str| {
        format!(r#"<style:style style:name="{name}" style:family="graphic"{parent}><style:graphic-properties{mirror}/></style:style>"#)
    };
    let content = format!(
        r#"<office:document-content {NS_T} {NS_D}><office:automatic-styles>{}{}{}{}{}</office:automatic-styles><office:body><office:text><text:p>{}{}{}{}{}{}</text:p></office:text></office:body></office:document-content>"#,
        style("h", "", r#" style:mirror="horizontal""#),
        style("v", "", r#" style:mirror="vertical""#),
        style("both", "", r#" style:mirror="horizontal vertical""#),
        style("undone", r#" style:parent-style-name="h""#, r#" style:mirror="none""#),
        style("odd", "", r#" style:mirror="horizontal-on-odd""#),
        frame("h", r#"text:anchor-type="as-char""#),
        frame("v", r#"text:anchor-type="paragraph" svg:x="1in" svg:y="1in""#),
        frame("both", r#"text:anchor-type="paragraph" draw:transform="rotate (1.5707963267949) translate (1in 3in)""#),
        frame("undone", r#"text:anchor-type="as-char""#),
        frame("odd", r#"text:anchor-type="as-char""#),
        frame("h", r#"text:anchor-type="as-char""#),
    );
    let d = import(&zip_of(&[("content.xml", content.as_bytes()), ("Pictures/a.png", &png)])).unwrap();
    let flips = |d: &Document| placed(d).into_iter().map(|(_, _, flips, _)| flips).collect::<Vec<_>>();
    assert_eq!(flips(&d), [(true, false), (false, true), (true, true), (false, false), (false, false), (true, false)]);
    // Written from the model, not as read.
    let saved = import(&crate::text::tests::export_model(&d).unwrap()).unwrap();
    assert_eq!(placed(&saved), placed(&d));
}

/// A picture that isn't mirrored stays so when its paragraph is edited, though the file's own
/// `Graphics` style, which is kept and its written style derives from, mirrors.
#[test]
fn an_edited_pictures_unmirrored_state_outlives_a_mirroring_graphics_style() {
    let png = [b"\x89PNG\r\n\x1a\n".as_slice(), &[7u8; 64]].concat();
    let frame = |at: &str| {
        format!(
            r#"<draw:frame draw:style-name="undone" {at} svg:width="2in" svg:height="1in"><draw:image xlink:href="Pictures/a.png"/></draw:frame>"#
        )
    };
    let content = format!(
        r#"<office:document-content {NS_T} {NS_D}><office:automatic-styles><style:style style:name="undone" style:family="graphic" style:parent-style-name="Graphics"><style:graphic-properties style:mirror="none"/></style:style></office:automatic-styles><office:body><office:text><text:p>text{}{}</text:p></office:text></office:body></office:document-content>"#,
        frame(r#"text:anchor-type="as-char""#),
        frame(r#"text:anchor-type="paragraph" svg:x="1in" svg:y="1in""#),
    );
    let styles = format!(
        r#"<office:document-styles {NS_T} {NS_D}><office:styles><style:style style:name="Graphics" style:family="graphic"><style:graphic-properties style:mirror="horizontal"/></style:style></office:styles></office:document-styles>"#
    );
    let mut d = import(&zip_of(&[("content.xml", content.as_bytes()), ("styles.xml", styles.as_bytes()), ("Pictures/a.png", &png)])).unwrap();
    let flips = |d: &Document| placed(d).into_iter().map(|(_, _, flips, _)| flips).collect::<Vec<_>>();
    assert_eq!(flips(&d), [(false, false); 2]);
    d.insert_text(&craft_wordmodel::Pos::body(0, 0), "Edited ", &Default::default()).unwrap();
    let saved = export(&d).unwrap();
    assert!(crate::text::tests::styles_of(&saved).contains(r#"style:mirror="horizontal""#), "the file's style is kept");
    assert!(!content_of(&saved).contains(r#"draw:style-name="undone""#), "written from the model");
    assert_eq!(flips(&import(&saved).unwrap()), [(false, false); 2]);
}

/// A picture whose style leaves `style:mirror` unsaid inherits `<style:default-style
/// style:family="graphic">` across forced regeneration, while a sibling with `style:mirror="none"`
/// keeps its unmirrored orientation.
#[test]
fn graphic_default_style_mirror_is_inherited_and_can_be_cancelled_across_regeneration() {
    let png = [b"\x89PNG\r\n\x1a\n".as_slice(), &[7u8; 64]].concat();
    let frame = |style: &str, at: &str| {
        format!(
            r#"<draw:frame draw:style-name="{style}" {at} svg:width="2in" svg:height="1in"><draw:image xlink:href="Pictures/a.png"/></draw:frame>"#
        )
    };
    let content = format!(
        r#"<office:document-content {NS_T} {NS_D}><office:automatic-styles><style:style style:name="plain" style:family="graphic"/><style:style style:name="undone" style:family="graphic"><style:graphic-properties style:mirror="none"/></style:style></office:automatic-styles><office:body><office:text><text:p>text{}{}</text:p></office:text></office:body></office:document-content>"#,
        frame("plain", r#"text:anchor-type="as-char""#),
        frame("undone", r#"text:anchor-type="paragraph" svg:x="1in" svg:y="1in""#),
    );
    let styles = format!(
        r#"<office:document-styles {NS_T} {NS_D}><office:styles><style:default-style style:family="graphic"><style:graphic-properties style:mirror="horizontal"/></style:default-style></office:styles></office:document-styles>"#
    );
    let mut d = import(&zip_of(&[("content.xml", content.as_bytes()), ("styles.xml", styles.as_bytes()), ("Pictures/a.png", &png)])).unwrap();
    let flips = |d: &Document| placed(d).into_iter().map(|(_, _, flips, _)| flips).collect::<Vec<_>>();
    assert_eq!(flips(&d), [(true, false), (false, false)]);

    // Force regeneration of the paragraph and its picture styles.
    d.insert_text(&craft_wordmodel::Pos::body(0, 0), "Edited ", &Default::default()).unwrap();
    let saved = export(&d).unwrap();
    assert!(!content_of(&saved).contains(r#"draw:style-name="plain""#), "written from the model");
    assert!(!content_of(&saved).contains(r#"draw:style-name="undone""#), "written from the model");

    let reopened = import(&saved).unwrap();
    assert_eq!(flips(&reopened), [(true, false), (false, false)]);
    let reexported = export(&reopened).unwrap();
    assert_eq!(flips(&import(&reexported).unwrap()), [(true, false), (false, false)]);
}

/// Unedited paragraphs keep inherited odd/even mirroring (`horizontal-on-odd`, `-on-even`) from
/// `Graphics` or graphic default-style via kept markup; regenerated paragraphs always emit
/// explicit `style:mirror` so explicit `none` cancellation is preserved alongside inherited odd/even
/// and explicit `horizontal` frames.
#[test]
fn page_dependent_mirroring_keeps_unedited_and_explicit_none_wins_on_regeneration() {
    let png = [b"\x89PNG\r\n\x1a\n".as_slice(), &[7u8; 64]].concat();
    let frame = |style: &str| {
        format!(
            r#"<draw:frame draw:style-name="{style}" text:anchor-type="as-char" svg:width="2in" svg:height="1in"><draw:image xlink:href="Pictures/a.png"/></draw:frame>"#
        )
    };
    let frames = format!("{}{}{}", frame("plain"), frame("undone"), frame("flipped"));
    let content = format!(
        r#"<office:document-content {NS_T} {NS_D}><office:automatic-styles><style:style style:name="plain" style:family="graphic" style:parent-style-name="Graphics"/><style:style style:name="undone" style:family="graphic" style:parent-style-name="Graphics"><style:graphic-properties style:mirror="none"/></style:style><style:style style:name="flipped" style:family="graphic" style:parent-style-name="Graphics"><style:graphic-properties style:mirror="horizontal"/></style:style></office:automatic-styles><office:body><office:text><text:p>Kept {frames}</text:p><text:p>Edit {frames}</text:p></office:text></office:body></office:document-content>"#
    );
    let flips = |d: &Document| placed(d).into_iter().map(|(_, _, flips, _)| flips).collect::<Vec<_>>();
    for (common, plain_flip) in [
        (
            r#"<style:style style:name="Graphics" style:family="graphic"><style:graphic-properties style:mirror="horizontal-on-odd"/></style:style>"#,
            (false, false),
        ),
        (
            r#"<style:style style:name="Graphics" style:family="graphic"><style:graphic-properties style:mirror="vertical horizontal-on-even"/></style:style>"#,
            (false, true),
        ),
        (
            r#"<style:default-style style:family="graphic"><style:graphic-properties style:mirror="horizontal-on-odd"/></style:default-style><style:style style:name="Graphics" style:family="graphic"/>"#,
            (false, false),
        ),
    ] {
        let styles = format!(r#"<office:document-styles {NS_T} {NS_D}><office:styles>{common}</office:styles></office:document-styles>"#);
        let mut d = import(&zip_of(&[("content.xml", content.as_bytes()), ("styles.xml", styles.as_bytes()), ("Pictures/a.png", &png)])).unwrap();
        let expected = [plain_flip, (false, false), (true, false), plain_flip, (false, false), (true, false)];
        assert_eq!(flips(&d), expected, "{common}");

        // Edit only the second paragraph so the first stays kept and the second regenerates.
        d.insert_text(&craft_wordmodel::Pos::body(1, 0), "Edited ", &Default::default()).unwrap();
        let saved = export(&d).unwrap();
        let written = content_of(&saved);
        // Unedited first paragraph keeps its original frame style inheriting odd/even mirroring.
        assert!(written.contains(r#"draw:style-name="plain""#), "unedited paragraph stays kept: {common}");
        // Regenerated second paragraph emits explicit `none` for unflipped frames (explicit `none`
        // and unsupported odd/even) and `horizontal` for flipped ones.
        let edited_part = written.split("Edited ").nth(1).unwrap();
        assert!(!edited_part.contains(r#"draw:style-name="plain""#), "written from the model");
        assert!(!edited_part.contains(r#"draw:style-name="undone""#), "written from the model");
        let style_names: Vec<&str> =
            edited_part.match_indices("draw:style-name=\"").map(|(i, _)| edited_part[i + 17..].split('"').next().unwrap()).collect();
        assert_eq!(style_names.len(), 3, "{edited_part}");
        let style_def = |name: &str| {
            let needle = format!(r#"<style:style style:name="{name}""#);
            let start = written.find(&needle).unwrap();
            written[start..].split("</style:style>").next().unwrap()
        };
        let plain_expected = if plain_flip.1 { r#"style:mirror="vertical""# } else { r#"style:mirror="none""# };
        assert!(style_def(style_names[0]).contains(plain_expected), "{common}: {}", style_def(style_names[0]));
        assert!(style_def(style_names[1]).contains(r#"style:mirror="none""#), "explicit none preserved: {common}");
        assert!(style_def(style_names[2]).contains(r#"style:mirror="horizontal""#), "explicit horizontal preserved: {common}");
        assert!(crate::text::tests::styles_of(&saved).contains("-on-"), "the file's style is kept");

        let reopened = import(&saved).unwrap();
        assert_eq!(flips(&reopened), expected, "{common}");
        let reexported = export(&reopened).unwrap();
        assert_eq!(flips(&import(&reexported).unwrap()), expected, "{common}");
    }
}

/// Picture mirroring resolves past the 16-style `Styles::chain` cap, while a nearer `none` wins,
/// and cyclic or overly deep chains past `MAX_MIRROR_CHAIN` stop safely at the default.
#[test]
fn picture_mirror_resolves_past_16_style_ancestors() {
    let png = [b"\x89PNG\r\n\x1a\n".as_slice(), &[7u8; 64]].concat();
    let mut auto =
        String::from(r#"<style:style style:name="s0" style:family="graphic"><style:graphic-properties style:mirror="horizontal"/></style:style>"#);
    for i in 1..=20 {
        auto.push_str(&format!(r#"<style:style style:name="s{i}" style:family="graphic" style:parent-style-name="s{}"/>"#, i - 1));
    }
    auto.push_str(r#"<style:style style:name="cancelled" style:family="graphic" style:parent-style-name="s20"><style:graphic-properties style:mirror="none"/></style:style>"#);
    auto.push_str(r#"<style:style style:name="cycle_a" style:family="graphic" style:parent-style-name="cycle_b"/>"#);
    auto.push_str(r#"<style:style style:name="cycle_b" style:family="graphic" style:parent-style-name="cycle_a"/>"#);
    let mut deep =
        String::from(r#"<style:style style:name="d0" style:family="graphic"><style:graphic-properties style:mirror="horizontal"/></style:style>"#);
    for i in 1..=1030 {
        deep.push_str(&format!(r#"<style:style style:name="d{i}" style:family="graphic" style:parent-style-name="d{}"/>"#, i - 1));
    }
    let content = format!(
        r#"<office:document-content {NS_T} {NS_D}><office:automatic-styles>{auto}{deep}</office:automatic-styles><office:body><office:text><text:p><draw:frame draw:style-name="s20" text:anchor-type="as-char" svg:width="2in" svg:height="1in"><draw:image xlink:href="Pictures/a.png"/></draw:frame><draw:frame draw:style-name="cancelled" text:anchor-type="as-char" svg:width="2in" svg:height="1in"><draw:image xlink:href="Pictures/a.png"/></draw:frame><draw:frame draw:style-name="cycle_a" text:anchor-type="as-char" svg:width="2in" svg:height="1in"><draw:image xlink:href="Pictures/a.png"/></draw:frame><draw:frame draw:style-name="d1030" text:anchor-type="as-char" svg:width="2in" svg:height="1in"><draw:image xlink:href="Pictures/a.png"/></draw:frame></text:p></office:body></office:document-content>"#
    );
    let d = import(&zip_of(&[("content.xml", content.as_bytes()), ("Pictures/a.png", &png)])).unwrap();
    let flips: Vec<_> = placed(&d).into_iter().map(|(_, _, flips, _)| flips).collect();
    assert_eq!(flips, [(true, false), (false, false), (false, false), (false, false)]);
}

#[test]
fn hostile_transforms_do_not_panic() {
    for t in [
        "rotate (NaN) translate (1e40in 2in)",
        "rotate",
        "rotate (1",
        "translate (1in)",
        "scale (2 2) rotate (1e30) skewX (3)",
        "matrix (1 0 0 1 0 0)",
        "rotate ((((",
        "",
    ] {
        let content = format!(
            r#"<office:document-content {NS_T} {NS_D}><office:body><office:text><text:p><draw:custom-shape text:anchor-type="paragraph" svg:width="1in" svg:height="1in" draw:transform="{t}"><draw:enhanced-geometry draw:type="star5"/></draw:custom-shape></text:p></office:text></office:body></office:document-content>"#
        );
        let d = import(&package(&content, None)).unwrap();
        for ((x, y), rot, ..) in placed(&d) {
            assert!(x.is_finite() && y.is_finite() && rot.is_finite() && (0.0..360.0).contains(&rot), "{t}: {x} {y} {rot}");
        }
        let _ = export(&d).unwrap();
    }
}
