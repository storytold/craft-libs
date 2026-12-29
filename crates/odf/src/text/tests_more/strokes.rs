//! A shape's line and fill beyond plain colour: arrowheads (ODF 1.3 §16.39 `draw:marker`,
//! `draw:marker-start`/`-end`), dashes (§16.41 `draw:stroke-dash`) and gradients (§16.40
//! `draw:gradient`), defined by name in the styles and used by graphic styles; read into
//! WordCraft's arrowheads, dash patterns and gradient fills, and written back.

use crate::text::tests::{NS_T, package, styles_of};
use crate::text::{export, import};
use craft_wordmodel::Document;
use craft_wordmodel::fill::{Fill, GradientKind, PathShape};
use craft_wordmodel::line_dash::LineDash;
use craft_wordmodel::para::InlineObject;
use craft_wordmodel::props::Rgb;

const NS_D: &str =
    r#"xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0""#;

/// Each shape: (arrowheads at start and end, dash, fill).
fn looks(d: &Document) -> Vec<((bool, bool), LineDash, Option<Fill>)> {
    d.body
        .iter()
        .filter_map(|b| b.as_para())
        .flat_map(|p| p.objects.iter())
        .filter_map(|o| match o {
            InlineObject::Shape { fill, extra, .. } => Some(((extra.arrow_start, extra.arrow_end), extra.dash.clone(), fill.clone())),
            _ => None,
        })
        .collect()
}

/// The direction a line is drawn in: (from its right end, from its bottom end).
fn line_flips(d: &Document) -> Vec<(bool, bool)> {
    d.body
        .iter()
        .filter_map(|b| b.as_para())
        .flat_map(|p| p.objects.iter())
        .filter_map(|o| match o {
            InlineObject::Shape { kind: craft_wordmodel::para::ShapeKind::Line, float, .. } => Some((float.flip_h, float.flip_v)),
            _ => None,
        })
        .collect()
}

/// LibreOffice's own definitions and uses (from a document it saved).
fn open() -> Document {
    let styles = format!(
        r##"<office:document-styles {NS_T} {NS_D}><office:styles>
<draw:gradient draw:name="Gradient_20_1" draw:style="linear" draw:start-color="#ff0000" draw:end-color="#ffff00" draw:start-intensity="100%" draw:end-intensity="100%" draw:angle="0deg" draw:border="0%"/>
<draw:gradient draw:name="Gradient_20_2" draw:style="radial" draw:cx="50%" draw:cy="50%" draw:start-color="#0000ff" draw:end-color="#ffffff" draw:start-intensity="100%" draw:end-intensity="100%" draw:border="0%"/>
<draw:gradient draw:name="Old" draw:style="axial" draw:start-color="#000000" draw:end-color="#ffffff" draw:angle="900"/>
<draw:marker draw:name="Arrow" svg:viewBox="0 0 20 20" svg:d="M0 20l10-20 10 20z"/>
<draw:stroke-dash draw:name="Dash_20_Dot_20_4" draw:style="rect" draw:dots1="1" draw:dots1-length="400%" draw:dots2="1" draw:dots2-length="100%" draw:distance="300%"/>
<draw:stroke-dash draw:name="Dot" draw:style="rect" draw:dots1="1" draw:dots1-length="100%" draw:distance="100%"/>
<draw:stroke-dash draw:name="Abs" draw:style="rect" draw:dots1="2" draw:dots1-length="0.1in" draw:distance="0.05in"/>
</office:styles></office:document-styles>"##
    );
    let content = format!(
        r##"<office:document-content {NS_T} {NS_D}><office:automatic-styles>
<style:style style:name="gr1" style:family="graphic"><style:graphic-properties svg:stroke-width="1pt" draw:marker-end="Arrow"/></style:style>
<style:style style:name="gr2" style:family="graphic"><style:graphic-properties draw:stroke="dash" draw:stroke-dash="Dash_20_Dot_20_4" svg:stroke-width="1pt" draw:marker-start="Arrow" draw:marker-end="Arrow"/></style:style>
<style:style style:name="gr3" style:family="graphic"><style:graphic-properties draw:stroke="dash" draw:stroke-dash="Dot" svg:stroke-width="1pt" draw:fill="gradient" draw:fill-gradient-name="Gradient_20_1"/></style:style>
<style:style style:name="gr4" style:family="graphic"><style:graphic-properties draw:fill="gradient" draw:fill-gradient-name="Gradient_20_2" draw:stroke="dash" draw:stroke-dash="Abs" svg:stroke-width="3.6pt"/></style:style>
<style:style style:name="gr5" style:family="graphic"><style:graphic-properties draw:fill="gradient" draw:fill-gradient-name="Old"/></style:style>
</office:automatic-styles><office:body><office:text><text:p>
<draw:line text:anchor-type="paragraph" draw:style-name="gr1" svg:x1="0in" svg:y1="0in" svg:x2="2in" svg:y2="0.5in"/>
<draw:line text:anchor-type="paragraph" draw:style-name="gr2" svg:x1="2in" svg:y1="1in" svg:x2="0in" svg:y2="1in"/>
<draw:rect text:anchor-type="paragraph" draw:style-name="gr3" svg:width="1in" svg:height="1in"/>
<draw:ellipse text:anchor-type="paragraph" draw:style-name="gr4" svg:width="1in" svg:height="1in"/>
<draw:rect text:anchor-type="paragraph" draw:style-name="gr5" svg:width="1in" svg:height="1in"/>
</text:p></office:text></office:body></office:document-content>"##
    );
    import(&package(&content, Some(&styles))).unwrap()
}

fn gradient(kind: GradientKind, stops: &[(f32, Rgb)]) -> Option<Fill> {
    Some(Fill::Gradient(std::sync::Arc::new(craft_wordmodel::fill::Gradient {
        stops: stops.iter().map(|&(pos, color)| craft_wordmodel::wordart::GradStop { pos, color, transparency: 0.0 }).collect(),
        kind,
        tile: None,
        rot_with_shape: true,
        flip: Default::default(),
    })))
}

#[test]
fn arrowheads_dashes_and_gradients_open() {
    let d = open();
    let (red, yellow, blue, white, black) = (Rgb(255, 0, 0), Rgb(255, 255, 0), Rgb(0, 0, 255), Rgb::WHITE, Rgb::BLACK);
    let l = looks(&d);
    assert_eq!(l[0].0, (false, true));
    assert_eq!(l[0].1, LineDash::Solid);
    // Drawn from right to left: its start, with an arrowhead too, is on the right.
    assert_eq!(l[1].0, (true, true));
    assert_eq!(l[1].1, LineDash::DashDot);
    assert_eq!(line_flips(&d), [(false, false), (true, false)]);
    // ODF's 0° runs top to bottom.
    assert_eq!(
        (l[2].1.clone(), l[2].2.clone()),
        (LineDash::SystemDot, gradient(GradientKind::Linear { angle: 90.0, scaled: false }, &[(0.0, red), (100.0, yellow)]))
    );
    // Radial: the end colour in the middle, the start colour at the edge.
    assert_eq!(l[3].2, gradient(GradientKind::Path { shape: PathShape::Circle, focus: [50.0, 50.0, 50.0, 50.0] }, &[(0.0, white), (100.0, blue)]));
    // Lengths in inches, for a 3.6pt line: 2 dashes of 7.2pt (2 widths), 3.6pt (1 width) apart.
    assert_eq!(l[3].1, LineDash::Custom(vec![(200_000, 100_000), (200_000, 100_000)]));
    // An angle without a unit is in tenths of a degree (ODF 1.2); axial runs out from the middle.
    assert_eq!(l[4].2, gradient(GradientKind::Linear { angle: 0.0, scaled: false }, &[(0.0, black), (50.0, white), (100.0, black)]));
}

#[test]
fn arrowheads_dashes_and_gradients_round_trip() {
    let d = open();
    let bytes = export(&d).unwrap();
    let s = styles_of(&bytes);
    assert!(s.contains("<draw:marker ") && s.contains("<draw:stroke-dash ") && s.contains("<draw:gradient "), "{s}");
    let back = import(&bytes).unwrap();
    assert_eq!(looks(&back), looks(&d));
    assert_eq!(line_flips(&back), line_flips(&d));
}

#[test]
fn every_dash_round_trips() {
    use LineDash::*;
    let dashes = [
        Dot,
        Dash,
        LongDash,
        DashDot,
        LongDashDot,
        LongDashDotDot,
        SystemDash,
        SystemDot,
        SystemDashDot,
        SystemDashDotDot,
        Custom(vec![(250_000, 150_000)]),
    ];
    let mut p = craft_wordmodel::Paragraph::new();
    for dash in &dashes {
        p.text.push(craft_wordmodel::para::OBJ);
        let extra = craft_wordmodel::connector::ShapeExtra { dash: dash.clone(), ..Default::default() };
        p.objects.push(InlineObject::Shape {
            kind: craft_wordmodel::para::ShapeKind::Rectangle,
            w: 50.0,
            h: 40.0,
            fill: None,
            stroke: Some(Rgb::BLACK),
            stroke_width: 2.0,
            float: Default::default(),
            story: None,
            freeform: None,
            effects: Default::default(),
            extra,
        });
    }
    p.runs = vec![craft_wordmodel::para::Run { len: p.text.len(), props: Default::default() }];
    let mut d = Document::new();
    d.body = vec![craft_wordmodel::para_block(p)];
    let back = import(&export(&d).unwrap()).unwrap();
    assert_eq!(looks(&back).into_iter().map(|l| l.1).collect::<Vec<_>>(), dashes);
}

/// The gradient fills of three shapes, filled with `definitions` named A, B and C.
fn filled(definitions: &str) -> Document {
    let shapes: String = ["A", "B", "C"]
        .map(|n| format!(r#"<draw:rect text:anchor-type="as-char" draw:style-name="{n}" svg:width="1in" svg:height="1in"/>"#))
        .concat();
    let styles: String = ["A", "B", "C"]
        .map(|n| format!(r#"<style:style style:name="{n}" style:family="graphic"><style:graphic-properties draw:fill="gradient" draw:fill-gradient-name="{n}"/></style:style>"#))
        .concat();
    let ns = format!(r#"{NS_T} {NS_D} xmlns:loext="urn:org:documentfoundation:names:experimental:office:xmlns:loext:1.0""#);
    let content = format!(
        r#"<office:document-content {ns}><office:automatic-styles>{styles}</office:automatic-styles><office:body><office:text><text:p>{shapes}</text:p></office:text></office:body></office:document-content>"#
    );
    let defs = format!(r#"<office:document-styles {ns}><office:styles>{definitions}</office:styles></office:document-styles>"#);
    import(&package(&content, Some(&defs))).unwrap()
}

#[test]
fn gradients_of_many_colours_keep_them() {
    let (red, yellow, blue) = (Rgb(255, 0, 0), Rgb(255, 255, 0), Rgb(0, 0, 255));
    // As LibreOffice writes them: offsets from the start colour's side, in the part the border
    // leaves. Places compared with its drawing: a linear one starts on its first side, an axial
    // one in the middle, a radial one at the edge.
    let definition = |name: &str, look: &str| {
        let stops: String = [("0", "#ff0000"), ("0.3", "#ffff00"), ("1", "#0000ff")]
            .map(|(o, c)| format!(r#"<loext:gradient-stop svg:offset="{o}" loext:color-type="rgb" loext:color-value="{c}"/>"#))
            .concat();
        format!(r##"<draw:gradient draw:name="{name}" {look} draw:start-color="#ff0000" draw:end-color="#0000ff">{stops}</draw:gradient>"##)
    };
    let d = filled(
        &[
            definition("A", r#"draw:style="linear" draw:border="50%""#),
            definition("B", r#"draw:style="axial""#),
            definition("C", r#"draw:style="radial" draw:border="0%""#),
        ]
        .concat(),
    );
    let linear = GradientKind::Linear { angle: 90.0, scaled: false };
    let round = GradientKind::Path { shape: PathShape::Circle, focus: [50.0; 4] };
    let want = [
        gradient(linear, &[(50.0, red), (65.0, yellow), (100.0, blue)]),
        gradient(linear, &[(0.0, blue), (35.0, yellow), (50.0, red), (65.0, yellow), (100.0, blue)]),
        gradient(round, &[(0.0, blue), (70.0, yellow), (100.0, red)]),
    ];
    let fills = |d: &Document| looks(d).into_iter().map(|l| l.2).collect::<Vec<_>>();
    assert_eq!(fills(&d), want);
    let bytes = crate::text::tests::export_model(&d).unwrap();
    assert_eq!(fills(&import(&bytes).unwrap()), want);
    // Programs that know two colours get the outer ones.
    let s = styles_of(&bytes);
    assert!(s.contains(r##"draw:start-color="#ff0000" draw:end-color="#0000ff""##), "{s}");
}

#[test]
fn a_colour_that_stays_plain_does_so_when_written() {
    let definition = |name: &str, look: &str, stops: &[(&str, &str)]| {
        let stops: String = stops.iter().map(|(o, c)| format!(r#"<loext:gradient-stop svg:offset="{o}" loext:color-value="{c}"/>"#)).collect();
        format!(r##"<draw:gradient draw:name="{name}" {look} draw:start-color="#ff0000" draw:end-color="#0000ff">{stops}</draw:gradient>"##)
    };
    let start = [("0", "#ff0000"), ("0.5", "#ff0000"), ("1", "#0000ff")];
    let end = [("0", "#ff0000"), ("0.5", "#0000ff"), ("1", "#0000ff")];
    for stops in [start, end] {
        let d = filled(
            &[
                definition("A", r#"draw:style="linear" draw:border="50%""#, &stops),
                definition("B", r#"draw:style="axial""#, &stops),
                definition("C", r#"draw:style="radial""#, &stops),
            ]
            .concat(),
        );
        let fills = |d: &Document| looks(d).into_iter().map(|l| l.2).collect::<Vec<_>>();
        let back = import(&crate::text::tests::export_model(&d).unwrap()).unwrap();
        assert_eq!(fills(&back), fills(&d));
    }
}

#[test]
fn stops_count_for_the_gradient_they_are_in() {
    let six: String = ["#000001", "#000002", "#000003", "#000004", "#000005", "#000006"]
        .iter()
        .enumerate()
        .map(|(i, c)| format!(r#"<loext:gradient-stop svg:offset="{}" loext:color-value="{c}"/>"#, i as f32 / 5.0))
        .collect();
    let d = filled(&format!(
        r##"<draw:gradient draw:name="A" draw:style="linear" draw:start-color="#ff0000" draw:end-color="#0000ff"/>{six}
<draw:gradient draw:name="B" draw:style="axial" draw:start-color="#000001" draw:end-color="#000006">{six}</draw:gradient>"##
    ));
    let stops = |f: &Option<Fill>| if let Some(Fill::Gradient(g)) = f { g.stops.clone() } else { panic!("{f:?}") };
    let l = looks(&d);
    // Those after a gradient's end are none of its.
    assert_eq!(stops(&l[0].2).len(), 2);
    // An axial one with more than there is room for still ends in its last colour, on both sides.
    let axial = stops(&l[1].2);
    assert_eq!([axial.first(), axial.last()].map(|s| s.unwrap().color), [Rgb(0, 0, 6); 2]);
}

#[test]
fn two_colours_are_written_without_stops_and_odd_stops_are_bounded() {
    let many: String =
        (0..50).map(|i| format!(r##"<loext:gradient-stop svg:offset="{}" loext:color-value="#0000{:02x}"/>"##, i as f32 / 49.0, i + 1)).collect();
    let d = filled(&format!(
        r##"<draw:gradient draw:name="A" draw:style="linear" draw:start-color="#ff0000" draw:end-color="#0000ff"><loext:gradient-stop svg:offset="0" loext:color-value="#ff0000"/><loext:gradient-stop svg:offset="1" loext:color-value="#0000ff"/></draw:gradient>
<draw:gradient draw:name="B" draw:style="linear" draw:border="NaN%">{many}</draw:gradient>
<draw:gradient draw:name="C" draw:style="axial"><loext:gradient-stop svg:offset="1e40" loext:color-value="#ff0000"/><loext:gradient-stop svg:offset="NaN" loext:color-value="#ff0000"/><loext:gradient-stop/><loext:gradient-stop svg:offset="-3" loext:color-value="#00ff00"/></draw:gradient>"##
    ));
    let stops = |f: &Option<Fill>| if let Some(Fill::Gradient(g)) = f { g.stops.clone() } else { panic!("{f:?}") };
    let l = looks(&d);
    assert_eq!(stops(&l[0].2).len(), 2);
    // Fifty are more than WordCraft keeps, but the last colour is still the last.
    assert_eq!(stops(&l[1].2).last().unwrap().color, Rgb(0, 0, 50));
    let s = styles_of(&crate::text::tests::export_model(&d).unwrap());
    let first = s.split("<draw:gradient ").find(|g| g.contains("#ff0000") && g.contains("#0000ff")).unwrap();
    assert!(!first.contains("gradient-stop"), "{first}");
    assert!(import(&crate::text::tests::export_model(&d).unwrap()).is_ok());
}

#[test]
fn hostile_definitions_do_not_panic() {
    for def in [
        r#"<draw:stroke-dash draw:name="D" draw:dots1="4000000000" draw:dots1-length="1e30%" draw:dots2="-1" draw:distance="NaN%"/>"#,
        r#"<draw:stroke-dash draw:name="D" draw:dots1-length="1in"/>"#,
        r#"<draw:gradient draw:name="G" draw:style="radial" draw:cx="1e30%" draw:cy="-5%" draw:border="900%" draw:angle="1e40deg" draw:start-intensity="-50%"/>"#,
        r#"<draw:gradient draw:name="G" draw:style="nonsense" draw:start-color="red"/>"#,
    ] {
        let styles = format!(r#"<office:document-styles {NS_T} {NS_D}><office:styles>{def}</office:styles></office:document-styles>"#);
        let content = format!(
            r#"<office:document-content {NS_T} {NS_D}><office:automatic-styles><style:style style:name="g" style:family="graphic"><style:graphic-properties draw:stroke="dash" draw:stroke-dash="D" svg:stroke-width="0pt" draw:fill="gradient" draw:fill-gradient-name="G"/></style:style></office:automatic-styles><office:body><office:text><text:p><draw:rect draw:style-name="g" svg:width="1in" svg:height="1in"/></text:p></office:text></office:body></office:document-content>"#
        );
        let d = import(&package(&content, Some(&styles))).unwrap();
        let _ = export(&d).unwrap();
    }
}

#[test]
fn unitless_gradient_angles_follow_the_files_version() {
    // §18.3.1: an angle without a unit is in degrees. LibreOffice and OpenOffice wrote gradient
    // angles in tenths of a degree in files before ODF 1.3 and read them so: a deviation from
    // the standard, out of necessity (`strokes::legacy_angles`). From 1.3 on, the standard.
    let fill = |version: &str, angle: &str| {
        let styles = format!(
            r##"<office:document-styles {NS_T} {NS_D} office:version="{version}"><office:styles><draw:gradient draw:name="G" draw:style="linear" draw:start-color="#000000" draw:end-color="#ffffff" draw:angle="{angle}"/></office:styles></office:document-styles>"##
        );
        let content = format!(
            r##"<office:document-content {NS_T} {NS_D} office:version="{version}"><office:automatic-styles><style:style style:name="gr" style:family="graphic"><style:graphic-properties draw:fill="gradient" draw:fill-gradient-name="G"/></style:style></office:automatic-styles><office:body><office:text><text:p><draw:rect text:anchor-type="paragraph" draw:style-name="gr" svg:width="1in" svg:height="1in"/></text:p></office:text></office:body></office:document-content>"##
        );
        let d = import(&package(&content, Some(&styles))).unwrap();
        looks(&d).into_iter().next().and_then(|(_, _, f)| f)
    };
    // 30° as written before 1.3 (tenths), as 1.3 writes it (with a unit), and as 1.3 reads a
    // bare number (degrees) are the same gradient.
    assert_eq!(fill("1.2", "300"), fill("1.3", "30deg"));
    assert_eq!(fill("1.3", "30"), fill("1.3", "30deg"));
    assert_ne!(fill("1.3", "300"), fill("1.3", "30deg"));
    assert!(fill("1.2", "300").is_some());
}
