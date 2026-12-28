//! Page background fills (Design › Page Color › Fill Effects): a solid colour, a gradient, a
//! preset pattern or a picture with transparency, read from and written to `w:background`'s VML
//! fill (ECMA-376 Part 4 §2.2.1, VML §6.1.2.5), plus hostile fills.

use std::collections::BTreeMap;
use std::io::Read;
use std::sync::Arc;

use craft_wordmodel::Document;
use craft_wordmodel::PagePicture;
use craft_wordmodel::fill::{Gradient, GradientFlip, GradientKind, PathShape};
use craft_wordmodel::pattern::PagePattern;
use craft_wordmodel::props::Rgb;
use craft_wordmodel::wordart::GradStop;

const W_NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:v="urn:schemas-microsoft-com:vml" xmlns:o="urn:schemas-microsoft-com:office:office""#;
const ROOT_RELS: &str = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;

fn rels(list: &[(&str, &str, &str)]) -> String {
    let mut s = String::from(r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#);
    for (id, ty, target) in list {
        s.push_str(&format!(
            r#"<Relationship Id="{id}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/{ty}" Target="{target}"/>"#
        ));
    }
    s.push_str("</Relationships>");
    s
}

/// A package whose document holds `before_body` (the `w:background`) before an empty paragraph.
fn package(before_body: &str, doc_rels: &[(&str, &str, &str)], extra: &[(&str, &[u8])]) -> Vec<u8> {
    let document =
        format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document {W_NS}>{before_body}<w:body><w:p/></w:body></w:document>"#);
    let r = rels(doc_rels);
    let mut entries: Vec<(&str, &[u8])> =
        vec![("_rels/.rels", ROOT_RELS.as_bytes()), ("word/document.xml", document.as_bytes()), ("word/_rels/document.xml.rels", r.as_bytes())];
    for (path, bytes) in extra {
        entries.push((path, bytes));
    }
    crate::fixtures::zip(&entries)
}

fn read_markup(before_body: &str) -> Document {
    craft_docx::read(&package(before_body, &[], &[])).expect("read")
}

fn rt(doc: &Document) -> Document {
    let bytes = craft_docx::write(doc).expect("write");
    craft_docx::read(&bytes).expect("read")
}

fn unzip(bytes: &[u8]) -> BTreeMap<String, Vec<u8>> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).expect("zip");
    let mut out = BTreeMap::new();
    for i in 0..z.len() {
        let mut entry = z.by_index(i).expect("entry");
        let mut data = Vec::new();
        entry.read_to_end(&mut data).expect("bytes");
        out.insert(entry.name().expect("part name").to_string(), data);
    }
    out
}

fn document_xml(bytes: &[u8]) -> String {
    String::from_utf8(unzip(bytes)["word/document.xml"].clone()).expect("utf-8")
}

fn gradient(stops: Vec<GradStop>, kind: GradientKind) -> Gradient {
    Gradient { stops, kind, tile: None, rot_with_shape: false, flip: GradientFlip::None }
}

fn stop(pos: f32, color: Rgb, transparency: f32) -> GradStop {
    GradStop { pos, color, transparency }
}

/// A tiny valid PNG.
fn png() -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([200, 150, 100, 255]));
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).expect("png");
    out
}

#[test]
fn solid_page_background_round_trips() {
    let mut d = Document::new();
    d.settings.page_color = Some(Rgb(0x12, 0x34, 0x56));
    let bytes = craft_docx::write(&d).expect("write");
    let xml = document_xml(&bytes);
    assert!(xml.contains(r#"<w:background w:color="123456">"#), "{xml}");
    assert!(!xml.contains("<v:background"), "a solid page has no VML fill: {xml}");
    let r = craft_docx::read(&bytes).expect("read");
    assert_eq!(r.settings.page_color, Some(Rgb(0x12, 0x34, 0x56)));
    assert!(r.settings.page_gradient.is_none() && r.settings.page_pattern.is_none() && r.settings.page_picture.is_none());
}

/// A multi-stop gradient keeps its stops (the ends as `color`/`color2`, the rest in `colors`),
/// its angle and its ends' transparency; the page colour older readers show is written but not
/// read back as an explicit page colour.
#[test]
fn gradient_page_background_round_trips() {
    let mut d = Document::new();
    d.settings.page_gradient = Some(gradient(
        vec![stop(0.0, Rgb(0x10, 0x00, 0x30), 20.0), stop(50.0, Rgb(0x80, 0x20, 0x40), 20.0), stop(100.0, Rgb(0xFA, 0xFB, 0xFC), 40.0)],
        GradientKind::Linear { angle: 135.0, scaled: false },
    ));
    let bytes = craft_docx::write(&d).expect("write");
    let xml = document_xml(&bytes);
    let fill = xml.split("<v:fill ").nth(1).and_then(|f| f.split("/>").next()).unwrap_or_default();
    assert!(fill.contains(r#"type="gradient""#), "{fill}");
    assert!(fill.contains(r##"color="#100030""##) && fill.contains(r##"color2="#FAFBFC""##), "{fill}");
    assert_eq!(fill.matches("f #").count(), 3, "every stop is a `colors` pair: {fill}");
    assert!(fill.contains(r#"angle="135""#), "VML angle 135 is a down-left blend (color at top-right): {fill}");
    assert!(fill.contains(r#"opacity="0.8""#) && fill.contains(r#"o:opacity2="0.6""#), "{fill}");
    // The page colour Word's older readers show is the first stop, not an explicit page colour.
    assert!(xml.contains(r#"w:color="100030""#), "{xml}");

    let r = rt(&d);
    let g = r.settings.page_gradient.as_ref().expect("gradient kept");
    assert_eq!(
        g.stops.iter().map(|s| (s.pos, s.color)).collect::<Vec<_>>(),
        [(0.0, Rgb(0x10, 0x00, 0x30)), (50.0, Rgb(0x80, 0x20, 0x40)), (100.0, Rgb(0xFA, 0xFB, 0xFC))]
    );
    let transparency = |i: usize| g.stops.get(i).map_or(f32::NAN, |s| s.transparency);
    assert!([(0, 20.0), (1, 20.0), (2, 40.0)].iter().all(|&(i, want)| (transparency(i) - want).abs() < 0.01), "{:?}", g.stops);
    assert!(matches!(g.kind, GradientKind::Linear { angle, .. } if (angle - 135.0).abs() < 0.01), "{:?}", g.kind);
    assert_eq!(r.settings.page_color, None, "the fallback colour belongs to the gradient");
    assert!(r.settings.page_pattern.is_none() && r.settings.page_picture.is_none());
    assert!(rt(&r).settings.page_gradient.is_some());
}

/// A radial fill's VML ends run from `color` at the outer edge to `color2` at the centre, while
/// the model's path stops run from its focus out to the edge, each keeping its own opacity.
#[test]
fn radial_gradient_endpoints_map_between_vml_and_the_model() {
    // Import: `color` red is the edge (100%), `color2` blue the centre (0%).
    let markup = r#"<w:background><v:background><v:fill type="gradientRadial" color="FF0000" color2="0000FF" opacity="0.75" o:opacity2="0.5"/></v:background></w:background>"#;
    let g = read_markup(markup).settings.page_gradient.expect("gradient");
    let stops: Vec<(f32, Rgb, f32)> = g.stops.iter().map(|s| (s.pos, s.color, s.transparency)).collect();
    assert_eq!(stops.len(), 2, "{stops:?}");
    assert!(
        (stops[0].0 - 0.0).abs() < 0.01 && stops[0].1 == Rgb(0x00, 0x00, 0xFF) && (stops[0].2 - 50.0).abs() < 0.01,
        "the centre is `color2` with its own opacity: {stops:?}"
    );
    assert!(
        (stops[1].0 - 100.0).abs() < 0.01 && stops[1].1 == Rgb(0xFF, 0x00, 0x00) && (stops[1].2 - 25.0).abs() < 0.01,
        "the edge is `color` with its own opacity: {stops:?}"
    );

    // Export: the centre stop becomes `color2`, the edge `color`, with each end's opacity.
    let mut d = Document::new();
    d.settings.page_gradient = Some(gradient(
        vec![stop(0.0, Rgb(0x00, 0x00, 0xFF), 50.0), stop(100.0, Rgb(0xFF, 0x00, 0x00), 25.0)],
        GradientKind::Path { shape: PathShape::Circle, focus: [50.0, 50.0, 50.0, 50.0] },
    ));
    let xml = document_xml(&craft_docx::write(&d).expect("write"));
    let fill = xml.split("<v:fill ").nth(1).and_then(|f| f.split("/>").next()).unwrap_or_default();
    assert!(fill.contains(r#"type="gradientRadial""#), "{fill}");
    assert!(fill.contains(r##"color="#FF0000""##) && fill.contains(r##"color2="#0000FF""##), "{fill}");
    assert!(fill.contains(r#"opacity="0.75""#) && fill.contains(r#"o:opacity2="0.5""#), "{fill}");
}

/// A radial gradient cannot use VML's `focus` form (linear only), and its `colors` list has no
/// per-stop opacity: a middle stop's own opacity is lost on a save. Lock that limitation down so
/// the round-trip coverage does not imply it is preserved.
#[test]
fn radial_middle_stop_opacity_is_not_preserved() {
    let mut d = Document::new();
    d.settings.page_gradient = Some(gradient(
        vec![stop(0.0, Rgb(0xFF, 0x00, 0x00), 0.0), stop(50.0, Rgb(0x00, 0x00, 0xFF), 75.0), stop(100.0, Rgb(0xFF, 0x00, 0x00), 0.0)],
        GradientKind::Path { shape: PathShape::Circle, focus: [50.0, 50.0, 50.0, 50.0] },
    ));
    let g = rt(&d).settings.page_gradient.expect("gradient kept");
    let transparencies: Vec<f32> = g.stops.iter().map(|s| s.transparency).collect();
    assert_eq!(transparencies, [0.0, 0.0, 0.0], "radial middle-stop opacity is not representable: {:?}", g.stops);
}

/// A radial fill's intermediate stops are listed from `color` (edge) to `color2` (centre), as
/// VML's list always runs from 0% (`color`) to 100% (`color2`), and read back centre first.
#[test]
fn radial_gradient_stop_list_runs_from_edge_to_centre() {
    let mut d = Document::new();
    d.settings.page_gradient = Some(gradient(
        vec![stop(0.0, Rgb(0x00, 0x00, 0xFF), 0.0), stop(50.0, Rgb(0x00, 0xFF, 0x00), 0.0), stop(100.0, Rgb(0xFF, 0x00, 0x00), 0.0)],
        GradientKind::Path { shape: PathShape::Circle, focus: [50.0, 50.0, 50.0, 50.0] },
    ));
    let xml = document_xml(&craft_docx::write(&d).expect("write"));
    let fill = xml.split("<v:fill ").nth(1).and_then(|f| f.split("/>").next()).unwrap_or_default();
    assert!(fill.contains(r#"colors="0f #FF0000;32768f #00FF00;65536f #0000FF""#), "{fill}");
    assert!(fill.contains(r#"wc:stops="all""#), "{fill}");
    let g = rt(&d).settings.page_gradient.expect("gradient kept");
    assert_eq!(
        g.stops.iter().map(|s| (s.pos, s.color)).collect::<Vec<_>>(),
        [(0.0, Rgb(0x00, 0x00, 0xFF)), (50.0, Rgb(0x00, 0xFF, 0x00)), (100.0, Rgb(0xFF, 0x00, 0x00))]
    );
}

/// A radial gradient keeps its whole focus rectangle: `focusposition` is its centre and
/// `focussize` its size, so an asymmetric focus is not rebuilt from the centre alone.
#[test]
fn radial_gradient_page_background_round_trips() {
    let mut d = Document::new();
    d.settings.page_gradient = Some(gradient(
        vec![stop(0.0, Rgb::WHITE, 0.0), stop(100.0, Rgb::BLACK, 0.0)],
        GradientKind::Path { shape: PathShape::Circle, focus: [20.0, 30.0, 40.0, 50.0] },
    ));
    let xml = document_xml(&craft_docx::write(&d).expect("write"));
    assert!(xml.contains(r#"type="gradientRadial""#), "{xml}");
    assert!(xml.contains(r#"focusposition="0.4,0.4""#) && xml.contains(r#"focussize="0.4,0.2""#), "{xml}");
    let r = rt(&d);
    let Some(GradientKind::Path { focus, .. }) = r.settings.page_gradient.as_ref().map(|g| g.kind) else {
        panic!("radial kept: {:?}", r.settings.page_gradient)
    };
    assert!(focus.iter().zip([20.0, 30.0, 40.0, 50.0]).all(|(got, want)| (got - want).abs() < 0.01), "{focus:?}");
}

/// A gradient's `rot_with_shape` is written as VML's `rotate="t"` and read back; the false
/// default is left out.
#[test]
fn gradient_rotation_survives_a_save() {
    let mut d = Document::new();
    let mut g = gradient(
        vec![stop(0.0, Rgb(0x10, 0x20, 0x30), 0.0), stop(100.0, Rgb(0x40, 0x50, 0x60), 0.0)],
        GradientKind::Linear { angle: 90.0, scaled: false },
    );
    g.rot_with_shape = true;
    d.settings.page_gradient = Some(g.clone());
    let xml = document_xml(&craft_docx::write(&d).expect("write"));
    assert!(xml.contains(r#"rotate="t""#), "{xml}");
    assert!(rt(&d).settings.page_gradient.as_ref().is_some_and(|g| g.rot_with_shape));

    g.rot_with_shape = false;
    d.settings.page_gradient = Some(g);
    assert!(!document_xml(&craft_docx::write(&d).expect("write")).contains("rotate="), "the false default is omitted");
}

/// `colors` carries the stop positions, so it is left out only for the two ends at 0% and 100%.
#[test]
fn gradient_stop_positions_are_written() {
    let mut d = Document::new();
    let kind = GradientKind::Linear { angle: 90.0, scaled: false };
    d.settings.page_gradient = Some(gradient(vec![stop(25.0, Rgb(0x10, 0x00, 0x00), 0.0), stop(75.0, Rgb(0x00, 0x00, 0x10), 0.0)], kind));
    let xml = document_xml(&craft_docx::write(&d).expect("write"));
    let fill = xml.split("<v:fill ").nth(1).and_then(|f| f.split("/>").next()).unwrap_or_default();
    assert!(fill.contains("colors=") && fill.contains("16384f") && fill.contains("49152f"), "{fill}");
    let r = rt(&d);
    let g = r.settings.page_gradient.as_ref().expect("gradient kept");
    assert!(g.stops.iter().map(|s| s.pos).eq([25.0, 75.0]), "{:?}", g.stops);

    // The two ends at 0% and 100% need no list: `color`/`color2` already carry them.
    d.settings.page_gradient = Some(gradient(vec![stop(0.0, Rgb(0x10, 0x00, 0x00), 0.0), stop(100.0, Rgb(0x00, 0x00, 0x10), 0.0)], kind));
    let xml = document_xml(&craft_docx::write(&d).expect("write"));
    assert!(!xml.contains("colors="), "{xml}");
}

/// A one-stop gradient is that solid colour, so it writes the page colour even when nothing else
/// gives a page fill; a document with no fill still writes no background.
#[test]
fn single_stop_gradient_writes_a_solid_page_background() {
    let mut d = Document::new();
    d.settings.page_gradient = Some(gradient(vec![stop(0.0, Rgb(0xFF, 0x00, 0x00), 0.0)], GradientKind::Linear { angle: 90.0, scaled: false }));
    let bytes = craft_docx::write(&d).expect("write");
    let xml = document_xml(&bytes);
    assert!(xml.contains(r#"<w:background w:color="FF0000">"#), "{xml}");
    assert!(!xml.contains("<v:background"), "a one-stop gradient is a solid: {xml}");
    assert_eq!(craft_docx::read(&bytes).expect("read").settings.page_color, Some(Rgb(0xFF, 0x00, 0x00)));

    // A one-stop gradient reduced to a solid is the page's fill even over an explicit page colour.
    d.settings.page_color = Some(Rgb(0x00, 0xFF, 0x00));
    let xml = document_xml(&craft_docx::write(&d).expect("write"));
    assert!(xml.contains(r#"<w:background w:color="FF0000">"#), "the reduced solid wins over the page colour: {xml}");

    // A multi-stop gradient keeps the page colour as the older-reader fallback.
    d.settings.page_gradient = Some(gradient(
        vec![stop(0.0, Rgb(0xFF, 0x00, 0x00), 0.0), stop(100.0, Rgb(0x00, 0x00, 0xFF), 0.0)],
        GradientKind::Linear { angle: 90.0, scaled: false },
    ));
    let xml = document_xml(&craft_docx::write(&d).expect("write"));
    assert!(xml.contains(r#"<w:background w:color="00FF00">"#), "a multi-stop gradient keeps the page colour fallback: {xml}");

    assert!(!document_xml(&craft_docx::write(&Document::new()).expect("write")).contains("<w:background"), "no fill, no background");
}

/// A one-stop gradient that is transparent has no solid page colour to stand for it: it is
/// written as two identical stops, whose opacities keep the transparency.
#[test]
fn transparent_single_stop_gradient_keeps_its_opacity() {
    let mut d = Document::new();
    d.settings.page_gradient = Some(gradient(vec![stop(0.0, Rgb(0xFF, 0x00, 0x00), 50.0)], GradientKind::Linear { angle: 90.0, scaled: false }));
    let xml = document_xml(&craft_docx::write(&d).expect("write"));
    let fill = xml.split("<v:fill ").nth(1).and_then(|f| f.split("/>").next()).unwrap_or_default();
    assert!(fill.contains(r##"color="#FF0000""##) && fill.contains(r#"opacity="0.5""#), "{fill}");
    assert!(fill.contains(r#"o:opacity2="0.5""#), "{fill}");
    let g = rt(&d).settings.page_gradient.expect("gradient kept");
    assert_eq!(g.stops.len(), 2, "two identical stops carry the opacity: {:?}", g.stops);
    assert!(g.stops.iter().all(|s| s.color == Rgb(0xFF, 0x00, 0x00) && (s.transparency - 50.0).abs() < 0.01), "{:?}", g.stops);
}

/// A focus the page fractions cannot express (a negative size, a rectangle larger than the page)
/// is clamped, so the saved `focusposition` and `focussize` stay valid fractions.
#[test]
fn out_of_range_focus_is_clamped_to_page_fractions() {
    let mut d = Document::new();
    d.settings.page_gradient = Some(gradient(
        vec![stop(0.0, Rgb::WHITE, 0.0), stop(100.0, Rgb::BLACK, 0.0)],
        GradientKind::Path { shape: PathShape::Circle, focus: [80.0, 30.0, 80.0, 50.0] },
    ));
    let xml = document_xml(&craft_docx::write(&d).expect("write"));
    assert!(xml.contains(r#"focusposition="0.5,0.4""#) && xml.contains(r#"focussize="0,0.2""#), "{xml}");
    assert!(rt(&d).settings.page_gradient.is_some(), "the clamped rectangle still reads");
}

/// A solid fill's retained Office extras are written back on a `v:fill`, beside the page colour.
#[test]
fn solid_fill_extras_survive_a_round_trip() {
    let markup = r##"<w:background w:color="FFFFFF"><v:background fillcolor="#FFFFFF"><v:fill aspect="atmost"><o:fill v:ext="view" type="solid"/></v:fill></v:background></w:background>"##;
    let d = read_markup(markup);
    assert_eq!(d.settings.page_color, Some(Rgb::WHITE));
    let bytes = craft_docx::write(&d).expect("write");
    let xml = document_xml(&bytes);
    assert!(xml.contains(r#"<w:background w:color="FFFFFF">"#), "{xml}");
    assert!(xml.contains(r#"<v:fill aspect="atmost"><o:fill v:ext="view" type="solid"/></v:fill>"#), "{xml}");
    let again = craft_docx::read(&bytes).expect("read");
    assert_eq!(again.settings.page_color, Some(Rgb::WHITE));
    assert!(again.settings.page_fill_extra.attrs.contains(&("aspect".to_string(), "atmost".to_string())), "{:?}", again.settings.page_fill_extra);
}

/// A pattern's `v:fill/@color` overrides the parent `v:background/@fillcolor`, and the foreground
/// it gives survives a save.
#[test]
fn pattern_fill_colour_overrides_the_parent_fillcolor() {
    let markup = r##"<w:background w:color="FF0000"><v:background fillcolor="#FF0000"><v:fill type="pattern" o:title="Dark upward diagonal" color="0000FF" color2="FFFFFF"/></v:background></w:background>"##;
    let d = read_markup(markup);
    let p = d.settings.page_pattern.as_ref().expect("pattern kept");
    assert_eq!(p.fore, Rgb(0x00, 0x00, 0xFF), "the fill's own colour wins: {p:?}");
    let xml = document_xml(&craft_docx::write(&d).expect("write"));
    assert!(xml.contains(r##"fillcolor="#0000FF""##), "{xml}");
    assert_eq!(rt(&d).settings.page_pattern.map(|p| p.fore), Some(Rgb(0x00, 0x00, 0xFF)));
}

/// A `focus` that bends a two-colour gradient pairs each colour with its own opacity; only an
/// explicit `colors` list takes the ends' opacities.
#[test]
fn gradient_focus_keeps_each_colours_opacity() {
    let markup = r#"<w:background><v:background><v:fill type="gradient" color="FF0000" color2="0000FF" opacity="1" o:opacity2="0.25" focus="50%"/></v:background></w:background>"#;
    let g = read_markup(markup).settings.page_gradient.expect("gradient");
    let stops: Vec<(f32, f32)> = g.stops.iter().map(|s| (s.pos, s.transparency)).collect();
    assert_eq!(stops, [(0.0, 0.0), (50.0, 75.0), (100.0, 0.0)], "the final red stop keeps red's opacity");
}

/// A `focus`-bent gradient is written in VML's `focus` form, which keeps the middle stop's own
/// opacity (a `colors` list has no per-stop opacity).
#[test]
fn focus_bent_gradient_keeps_its_middle_opacity() {
    let markup = r#"<w:background><v:background><v:fill type="gradient" color="FF0000" color2="0000FF" opacity="1" o:opacity2="0.25" focus="50%"/></v:background></w:background>"#;
    let d = read_markup(markup);
    let xml = document_xml(&craft_docx::write(&d).expect("write"));
    let fill = xml.split("<v:fill ").nth(1).and_then(|f| f.split("/>").next()).unwrap_or_default();
    assert!(fill.contains(r#"focus="50%""#) && fill.contains(r##"color2="#0000FF""##), "{fill}");
    assert!(!fill.contains("colors="), "the focus form needs no stop list: {fill}");
    assert!(fill.contains(r#"o:opacity2="0.25""#), "{fill}");
    let g = rt(&d).settings.page_gradient.expect("gradient");
    assert_eq!(
        g.stops.iter().map(|s| (s.pos, s.color, s.transparency)).collect::<Vec<_>>(),
        [(0.0, Rgb(0xFF, 0x00, 0x00), 0.0), (50.0, Rgb(0x00, 0x00, 0xFF), 75.0), (100.0, Rgb(0xFF, 0x00, 0x00), 0.0)]
    );
}

/// A three-stop gradient whose ends are the same colour but do not span the gradient (25%, 50%,
/// 75%) keeps its positions in `colors`: the `focus` form would rebuild them at 0% and 100%.
#[test]
fn an_off_span_focus_shaped_gradient_keeps_its_positions() {
    let mut d = Document::new();
    d.settings.page_gradient = Some(gradient(
        vec![stop(25.0, Rgb(0xFF, 0x00, 0x00), 0.0), stop(50.0, Rgb(0x00, 0x00, 0xFF), 0.0), stop(75.0, Rgb(0xFF, 0x00, 0x00), 0.0)],
        GradientKind::Linear { angle: 90.0, scaled: false },
    ));
    let xml = document_xml(&craft_docx::write(&d).expect("write"));
    let fill = xml.split("<v:fill ").nth(1).and_then(|f| f.split("/>").next()).unwrap_or_default();
    assert!(fill.contains("colors=") && !fill.contains("focus="), "the positions need a `colors` list: {fill}");
    let g = rt(&d).settings.page_gradient.expect("gradient");
    assert_eq!(
        g.stops.iter().map(|s| (s.pos, s.color)).collect::<Vec<_>>(),
        [(25.0, Rgb(0xFF, 0x00, 0x00)), (50.0, Rgb(0x00, 0x00, 0xFF)), (75.0, Rgb(0xFF, 0x00, 0x00))]
    );
}

/// `focus="100%"` reverses `Color` and `Color2`, as `-100%` does (VML Focus).
#[test]
fn focus_100_reverses_the_gradient() {
    let markup = r#"<w:background><v:background><v:fill type="gradient" color="FF0000" color2="0000FF" focus="100%"/></v:background></w:background>"#;
    let want = [Rgb(0x00, 0x00, 0xFF), Rgb(0xFF, 0x00, 0x00)];
    let d = read_markup(markup);
    assert_eq!(d.settings.page_gradient.as_ref().expect("gradient").stops.iter().map(|s| s.color).collect::<Vec<_>>(), want);
    assert_eq!(rt(&d).settings.page_gradient.expect("gradient").stops.iter().map(|s| s.color).collect::<Vec<_>>(), want);
}

/// A solid `v:fill`'s `color` overrides the parent `v:background/@fillcolor`, as it does for a
/// pattern.
#[test]
fn solid_fill_color_overrides_the_parent_fillcolor() {
    let d =
        read_markup(r##"<w:background w:color="FF0000"><v:background fillcolor="#FF0000"><v:fill color="#0000FF"/></v:background></w:background>"##);
    assert_eq!(d.settings.page_color, Some(Rgb(0x00, 0x00, 0xFF)));
    assert_eq!(craft_docx::read(&craft_docx::write(&d).expect("write")).expect("read").settings.page_color, Some(Rgb(0x00, 0x00, 0xFF)));
}

/// A disabled fill (`v:fill/@on="f"` or a parent's `filled="f"`) is not an active page fill: it
/// does not set a gradient, pattern or picture nor clear the page colour, and stays disabled
/// through a save. Its children survive, a child's own `on="t"` cannot override the parent, and a
/// replacement active fill does not inherit the old disable flag.
#[test]
fn a_disabled_page_fill_is_not_an_active_fill() {
    for markup in [
        r#"<w:background w:color="FFFFFF"><v:background><v:fill type="gradient" color="FF0000" color2="0000FF" angle="90" on="f"/></v:background></w:background>"#,
        r#"<w:background w:color="FFFFFF"><v:background filled="f"><v:fill type="gradient" color="FF0000" color2="0000FF" angle="90"/></v:background></w:background>"#,
        r##"<w:background w:color="FFFFFF"><v:background><v:fill type="pattern" o:title="Fancy weave" color2="#FFFFFF" on="f"/></v:background></w:background>"##,
    ] {
        let d = read_markup(markup);
        assert!(d.settings.page_gradient.is_none() && d.settings.page_pattern.is_none() && d.settings.page_picture.is_none(), "{markup}");
        assert_eq!(d.settings.page_color, Some(Rgb::WHITE), "the disabled fill does not clear the page colour: {markup}");
        let again = rt(&d);
        assert!(again.settings.page_gradient.is_none() && again.settings.page_pattern.is_none(), "the disabled fill stays disabled: {markup}");
        assert_eq!(again.settings.page_color, Some(Rgb::WHITE), "{markup}");
    }

    let markup = r#"<w:background w:color="FFFFFF"><v:background filled="f"><v:fill type="gradient" color="FF0000" color2="0000FF" on="t"><o:fill v:ext="view"/></v:fill></v:background></w:background>"#;
    let mut d = read_markup(markup);
    assert!(d.settings.page_gradient.is_none());
    assert_eq!(d.settings.page_fill_extra.attrs.iter().find(|(n, _)| n == "on").map(|(_, v)| v.as_str()), Some("f"));
    assert!(d.settings.page_fill_extra.children.iter().any(|c| c.name == "o:fill"), "children of a disabled fill survive");
    let again = rt(&d);
    assert!(again.settings.page_gradient.is_none(), "the disabled fill stays disabled");

    // A disabled parent's fillcolor is not promoted to an active page colour; a separately
    // authored w:color still is.
    let inactive = read_markup(
        r##"<w:background><v:background filled="f" fillcolor="#336699"><v:fill type="gradient" color="FF0000" color2="0000FF"/></v:background></w:background>"##,
    );
    assert!(inactive.settings.page_color.is_none() && inactive.settings.page_gradient.is_none(), "the parent fillcolor stays inactive");
    let colored = read_markup(
        r##"<w:background w:color="FFFFFF"><v:background filled="f" fillcolor="#336699"><v:fill type="gradient" color="FF0000" color2="0000FF"/></v:background></w:background>"##,
    );
    assert_eq!(colored.settings.page_color, Some(Rgb::WHITE), "the separately authored w:color is preserved");
    let no_fill = read_markup(r##"<w:background><v:background filled="f" fillcolor="#336699"/></w:background>"##);
    assert!(no_fill.settings.page_color.is_none(), "a disabled background with no v:fill does not expose fillcolor");
    let no_fill_colored = read_markup(r##"<w:background w:color="FFFFFF"><v:background filled="f" fillcolor="#336699"/></w:background>"##);
    assert_eq!(no_fill_colored.settings.page_color, Some(Rgb::WHITE), "a separately authored w:color still wins");

    d.settings.page_gradient = Some(gradient(
        vec![stop(0.0, Rgb(0xFF, 0x00, 0x00), 0.0), stop(100.0, Rgb(0x00, 0x00, 0xFF), 0.0)],
        GradientKind::Linear { angle: 90.0, scaled: false },
    ));
    let bytes = craft_docx::write(&d).expect("write");
    let xml = document_xml(&bytes);
    let fill = xml.split("<v:fill ").nth(1).and_then(|f| f.split("/>").next()).unwrap_or_default();
    assert!(!fill.contains(r#"on="f""#) && fill.contains(r#"type="gradient""#), "a replacement fill is not disabled: {fill}");
    assert!(craft_docx::read(&bytes).expect("read").settings.page_gradient.is_some());

    // An opaque one-stop gradient reduces to an active solid, not a disabled fill.
    let mut d = read_markup(markup);
    d.settings.page_gradient = Some(gradient(vec![stop(0.0, Rgb(0xFF, 0x00, 0x00), 0.0)], GradientKind::Linear { angle: 90.0, scaled: false }));
    let xml = document_xml(&craft_docx::write(&d).expect("write"));
    assert!(xml.contains(r#"<w:background w:color="FF0000">"#), "{xml}");
    assert!(!xml.contains(r#"on="f""#), "the reduced active solid is not disabled by old metadata: {xml}");
}

/// A transparent solid fill has no page colour able to carry its opacity: it is kept as two equal
/// gradient stops so a save does not make it opaque; an opaque solid still overrides the page colour.
#[test]
fn a_transparent_solid_page_fill_keeps_its_opacity() {
    let markup = r##"<w:background w:color="FFFFFF"><v:background fillcolor="#FFFFFF"><v:fill type="solid" color="#FF0000" opacity="0"/></v:background></w:background>"##;
    let d = read_markup(markup);
    assert_eq!(d.settings.page_color, None, "a transparent solid is not stored as an opaque page colour");
    let g = d.settings.page_gradient.as_ref().expect("the transparent solid is an opacity-capable gradient");
    assert_eq!(
        g.stops.iter().map(|s| (s.pos, s.color, s.transparency)).collect::<Vec<_>>(),
        [(0.0, Rgb(0xFF, 0x00, 0x00), 100.0), (100.0, Rgb(0xFF, 0x00, 0x00), 100.0)]
    );
    let again = rt(&d);
    let g = again.settings.page_gradient.expect("the transparent solid survives a save");
    assert!(g.stops.iter().all(|s| s.color == Rgb(0xFF, 0x00, 0x00) && (s.transparency - 100.0).abs() < 0.01), "{:?}", g.stops);
    let opaque = read_markup(
        r##"<w:background w:color="FFFFFF"><v:background fillcolor="#FFFFFF"><v:fill type="solid" color="#00FF00"/></v:background></w:background>"##,
    );
    assert_eq!(opaque.settings.page_color, Some(Rgb(0x00, 0xFF, 0x00)));
}

/// A bare `stops` marker alias is consumed like the namespaced marker, not retained or doubled.
#[test]
fn a_bare_stop_list_marker_is_consumed() {
    let markup = r#"<w:background><v:background><v:fill type="gradient" color="FF0000" color2="0000FF" colors="25% #FF0000;75% #0000FF" stops="all"/></v:background></w:background>"#;
    let d = read_markup(markup);
    let g = d.settings.page_gradient.expect("gradient");
    assert_eq!(g.stops.iter().map(|s| s.pos).collect::<Vec<_>>(), [25.0, 75.0]);
    assert!(!d.settings.page_fill_extra.attrs.iter().any(|(n, _)| n == "stops" || n == "wc:stops"));
}

/// A VML `colors` list holds intermediate stops between `color` and `color2`; colors matching
/// the ends at 30%/70% are not the gradient's 0%/100% stops, even with a trailing `;`.
#[test]
fn vml_intermediate_stops_keep_endpoint_positions_and_opacity() {
    for colors in ["30% #FF0000;70% #0000FF", "30% #FF0000;70% #0000FF;"] {
        let markup = format!(
            r#"<w:background><v:background><v:fill type="gradient" color="FF0000" color2="0000FF" colors="{colors}" opacity="1" o:opacity2="0.5"/></v:background></w:background>"#
        );
        let g = read_markup(&markup).settings.page_gradient.expect("gradient");
        let stops: Vec<(f32, Rgb, f32)> = g.stops.iter().map(|s| (s.pos, s.color, s.transparency)).collect();
        assert_eq!(stops.len(), 4, "{colors}: {stops:?}");
        assert!((stops[0].0 - 0.0).abs() < 0.01 && stops[0].1 == Rgb(0xFF, 0x00, 0x00) && stops[0].2.abs() < 0.01, "{colors}: {stops:?}");
        assert!((stops[1].0 - 30.0).abs() < 0.01 && stops[1].1 == Rgb(0xFF, 0x00, 0x00), "{colors}: {stops:?}");
        assert!((stops[2].0 - 70.0).abs() < 0.01 && stops[2].1 == Rgb(0x00, 0x00, 0xFF), "{colors}: {stops:?}");
        assert!((stops[3].0 - 100.0).abs() < 0.01 && stops[3].1 == Rgb(0x00, 0x00, 0xFF) && (stops[3].2 - 50.0).abs() < 0.01, "{colors}: {stops:?}");
    }
}

/// VML's own `opacity2` is read as `o:opacity2`, kept out of the extras, and written back in the
/// Office spelling.
#[test]
fn vml_opacity2_is_read_and_normalised() {
    let markup =
        r#"<w:background><v:background><v:fill type="gradient" color="FF0000" color2="0000FF" opacity2="0.5"/></v:background></w:background>"#;
    let d = read_markup(markup);
    let g = d.settings.page_gradient.as_ref().expect("gradient");
    assert!((g.stops.last().map_or(f32::NAN, |s| s.transparency) - 50.0).abs() < 0.01, "{:?}", g.stops);
    assert!(!d.settings.page_fill_extra.attrs.iter().any(|(n, _)| n == "opacity2"), "the alias is modeled, not kept");
    let xml = document_xml(&craft_docx::write(&d).expect("write"));
    assert!(xml.contains(r#"o:opacity2="0.5""#) && !xml.contains(r#" opacity2="#), "{xml}");
}

/// A gradient's VML `method`, which the model does not hold, is kept in the fill's extras and
/// written back instead of the generated default.
#[test]
fn gradient_method_survives_a_save() {
    let markup =
        r#"<w:background><v:background><v:fill type="gradient" color="FF0000" color2="0000FF" method="linear sigma"/></v:background></w:background>"#;
    let d = read_markup(markup);
    assert!(d.settings.page_fill_extra.attrs.contains(&("method".to_string(), "linear sigma".to_string())), "{:?}", d.settings.page_fill_extra);
    let xml = document_xml(&craft_docx::write(&d).expect("write"));
    assert!(xml.contains(r#"method="linear sigma""#), "the file's method wins: {xml}");

    // A stop list this crate writes still states its own method when the file had none.
    let mut d = Document::new();
    d.settings.page_gradient = Some(gradient(
        vec![stop(0.0, Rgb(0x10, 0x00, 0x00), 0.0), stop(50.0, Rgb(0x80, 0x20, 0x40), 0.0), stop(100.0, Rgb(0x00, 0x00, 0x10), 0.0)],
        GradientKind::Linear { angle: 90.0, scaled: false },
    ));
    assert!(document_xml(&craft_docx::write(&d).expect("write")).contains(r#"method="none""#));
}

/// VML's `colors` holds the stops between `Color` (0%) and `Color2` (100%); this crate's writer
/// puts every stop there. Both forms read back with their stops, endpoints included.
#[test]
fn vml_gradient_colors_keep_both_endpoints() {
    let markup = r#"<w:background><v:background><v:fill type="gradient" color="FF0000" color2="0000FF" colors="30% #FFFF00;70% #00FF00"/></v:background></w:background>"#;
    let g = read_markup(markup).settings.page_gradient.expect("gradient");
    let want = [(0.0, Rgb(0xFF, 0x00, 0x00)), (30.0, Rgb(0xFF, 0xFF, 0x00)), (70.0, Rgb(0x00, 0xFF, 0x00)), (100.0, Rgb(0x00, 0x00, 0xFF))];
    assert_eq!(g.stops.len(), want.len(), "{:?}", g.stops);
    assert!(g.stops.iter().zip(want).all(|(s, (pos, color))| (s.pos - pos).abs() < 0.01 && s.color == color), "{:?}", g.stops);

    // A single intermediate entry stays one, between the two ends.
    let markup =
        r#"<w:background><v:background><v:fill type="gradient" color="FF0000" color2="0000FF" colors="50% #FFFF00"/></v:background></w:background>"#;
    let g = read_markup(markup).settings.page_gradient.expect("gradient");
    assert_eq!(
        g.stops.iter().map(|s| (s.pos, s.color)).collect::<Vec<_>>(),
        [(0.0, Rgb(0xFF, 0x00, 0x00)), (50.0, Rgb(0xFF, 0xFF, 0x00)), (100.0, Rgb(0x00, 0x00, 0xFF))]
    );

    // The stop limit keeps room for both ends: nine intermediates lose the last one, not `color2`.
    let colors: Vec<String> = (1..=9).map(|i| format!("{}% #00FF00", i * 10)).collect();
    let markup = format!(
        r#"<w:background><v:background><v:fill type="gradient" color="FF0000" color2="0000FF" colors="{}"/></v:background></w:background>"#,
        colors.join(";")
    );
    let g = read_markup(&markup).settings.page_gradient.expect("gradient");
    assert_eq!(g.stops.len(), craft_wordmodel::wordart::MAX_STOPS, "{:?}", g.stops);
    assert_eq!(g.stops.last().map(|s| (s.pos, s.color)), Some((100.0, Rgb(0x00, 0x00, 0xFF))), "{:?}", g.stops);

    // A list already holding 0% reserves only the 100% end, so its last intermediate survives.
    let mut colors: Vec<String> = vec!["0% #FF0000".to_string()];
    colors.extend((1..=8).map(|i| format!("{}% #00FF00", i * 10)));
    let markup = format!(
        r#"<w:background><v:background><v:fill type="gradient" color="FF0000" color2="0000FF" colors="{}"/></v:background></w:background>"#,
        colors.join(";")
    );
    let g = read_markup(&markup).settings.page_gradient.expect("gradient");
    assert_eq!(g.stops.len(), craft_wordmodel::wordart::MAX_STOPS, "{:?}", g.stops);
    assert!(g.stops.iter().any(|s| (s.pos - 80.0).abs() < 0.01), "the 80% stop is kept: {:?}", g.stops);
    assert_eq!(g.stops.last().map(|s| (s.pos, s.color)), Some((100.0, Rgb(0x00, 0x00, 0xFF))), "{:?}", g.stops);

    // A full list that already ends at 100% keeps its 100% entry: the room for the 0% end comes
    // from an intermediate stop, not from dropping the list's own 100% end.
    let colors: Vec<String> = (1..=10).map(|i| format!("{}% #00FF00", i * 10)).collect();
    for trailing in ["", ";"] {
        let markup = format!(
            r#"<w:background><v:background><v:fill type="gradient" color="FF0000" color2="0000FF" colors="{}{trailing}"/></v:background></w:background>"#,
            colors.join(";")
        );
        let g = read_markup(&markup).settings.page_gradient.expect("gradient");
        assert_eq!(g.stops.len(), craft_wordmodel::wordart::MAX_STOPS, "{trailing:?}: {:?}", g.stops);
        assert_eq!(g.stops.first().map(|s| s.pos), Some(0.0), "the 0% end is added: {trailing:?}: {:?}", g.stops);
        assert_eq!(
            g.stops.last().map(|s| (s.pos, s.color)),
            Some((100.0, Rgb(0x00, 0xFF, 0x00))),
            "the list's 100% end stays: {trailing:?}: {:?}",
            g.stops
        );
    }

    // A list past the cap keeps its own 100% end too: the room for it comes from an interior
    // stop, not from replacing it with `color2`.
    let mut colors: Vec<String> = (1..=10).map(|i| format!("{}% #00FF00", i * 10 - 5)).collect();
    colors.push("100% #FFFF00".to_string());
    for trailing in ["", ";"] {
        let markup = format!(
            r#"<w:background><v:background><v:fill type="gradient" color="FF0000" color2="0000FF" colors="{}{trailing}"/></v:background></w:background>"#,
            colors.join(";")
        );
        let g = read_markup(&markup).settings.page_gradient.expect("gradient");
        assert_eq!(g.stops.len(), craft_wordmodel::wordart::MAX_STOPS, "{trailing:?}: {:?}", g.stops);
        assert_eq!(g.stops.first().map(|s| (s.pos, s.color)), Some((0.0, Rgb(0xFF, 0x00, 0x00))), "{trailing:?}: {:?}", g.stops);
        assert_eq!(
            g.stops.last().map(|s| (s.pos, s.color)),
            Some((100.0, Rgb(0xFF, 0xFF, 0x00))),
            "the listed 100% end is kept: {trailing:?}: {:?}",
            g.stops
        );
    }
}

/// A relationship id a retained extra names belongs to the file's own relationships, which a save
/// renumbers, so the extra's relationship attributes are not kept (on the fill or on its children):
/// a kept id would dangle or name another part.
#[test]
fn a_retained_extra_does_not_keep_a_relationship_id() {
    let markup = r#"<w:background><v:background><v:fill id="rIdImg" type="tile" o:title="Paper"><v:imagedata o:relid="rIdImg" v:ext="view"/></v:fill></v:background></w:background>"#;
    let d = craft_docx::read(&package(markup, &[("rIdImg", "image", "media/paper.png")], &[("word/media/paper.png", &png())])).expect("read");
    // The unqualified `id` is the fill's picture relationship; its children keep their own attrs.
    assert_eq!(d.settings.page_picture.as_ref().map(|p| p.media.as_str()), Some("paper.png"));
    let extra = &d.settings.page_fill_extra;
    assert!(!extra.attrs.iter().any(|(n, _)| n == "id"), "the alias is not kept: {:?}", extra.attrs);
    let child = extra.children.iter().find(|c| c.name == "v:imagedata").expect("the child is kept");
    assert!(child.attrs.iter().any(|(n, _)| n == "v:ext"), "an ordinary child attribute stays: {:?}", child.attrs);
    assert!(!child.attrs.iter().any(|(n, _)| n == "o:relid"), "the child's relationship id is not kept: {:?}", child.attrs);

    let bytes = craft_docx::write(&d).expect("write");
    let xml = document_xml(&bytes);
    assert!(!xml.contains("rIdImg"), "no source relationship id survives a save: {xml}");
    let r = craft_docx::read(&bytes).expect("read");
    assert!(r.settings.page_picture.is_some(), "the picture still resolves through the new relationship");
}

/// A direct resource reference a retained extra names (`src`, `href`, or VML's `o:althref`
/// alternate image reference, on the fill or a child) is not kept nor written: a save never
/// forwards an external image source to the recipient's viewer, while an ordinary child attribute
/// still survives.
#[test]
fn a_retained_extra_does_not_keep_a_resource_reference() {
    let markup = r#"<w:background><v:background><v:fill src="http://example.invalid/bg.png" o:althref="http://example.invalid/alt.png" type="tile" o:title="Paper" o:detectmouseclick="t"><v:imagedata src="file:///etc/passwd" href="http://example.invalid/bg.png" o:althref="http://example.invalid/alt.png" v:ext="view"/></v:fill></v:background></w:background>"#;
    let d = read_markup(markup);
    let extra = &d.settings.page_fill_extra;
    assert!(extra.attrs.iter().any(|(n, _)| n == "o:detectmouseclick"), "an ordinary extra attribute stays: {:?}", extra.attrs);
    assert!(
        !extra.attrs.iter().any(|(n, _)| matches!(n.as_str(), "src" | "o:althref")),
        "the fill's direct references are not kept: {:?}",
        extra.attrs
    );
    let child = extra.children.iter().find(|c| c.name == "v:imagedata").expect("the child is kept");
    assert!(child.attrs.iter().any(|(n, _)| n == "v:ext"), "an ordinary child attribute stays: {:?}", child.attrs);
    assert!(
        !child.attrs.iter().any(|(n, _)| matches!(n.as_str(), "src" | "href" | "o:althref")),
        "the child's direct resource references are not kept: {:?}",
        child.attrs
    );
    let xml = document_xml(&craft_docx::write(&d).expect("write"));
    assert!(!xml.contains("example.invalid") && !xml.contains("/etc/passwd"), "no direct resource reference survives a save: {xml}");
    assert!(xml.contains(r#"o:detectmouseclick="t""#) && xml.contains(r#"v:ext="view""#), "the ordinary extras are written: {xml}");
}

/// A child attribute `push_child` would refuse — an oversized value or a name it cannot write —
/// does not use up the extras' attribute limit: the valid attributes after it are still kept.
#[test]
fn refused_child_attributes_do_not_use_up_the_extras_limit() {
    let big = "x".repeat(craft_wordmodel::MAX_FILL_EXTRA_VALUE + 1);
    let attrs: String = (0..craft_wordmodel::MAX_FILL_EXTRA_ATTRS).map(|i| format!(r#" o:k{i}="{big}""#)).collect();
    let markup = format!(
        r#"<w:background><v:background><v:fill type="solid"><v:extrusion{attrs} v:ext="view" on="f"/></v:fill></v:background></w:background>"#
    );
    let d = read_markup(&markup);
    let child = d.settings.page_fill_extra.children.iter().find(|c| c.name == "v:extrusion").expect("the child is kept");
    assert!(child.attrs.contains(&("v:ext".to_string(), "view".to_string())), "a valid attribute after oversized ones is kept: {:?}", child.attrs);
    assert_eq!(child.attrs.len(), 2, "only the writable, in-limit attributes are kept: {:?}", child.attrs);
}

/// A child element a save cannot write (a `w:` name is not one of the VML/Office names a saved
/// fill carries) does not use up the extras' child limit: a writable child after it is still kept.
#[test]
fn refused_child_elements_do_not_use_up_the_extras_limit() {
    let refused: String = (0..craft_wordmodel::MAX_FILL_EXTRA_CHILDREN).map(|_| "<w:foo/>".to_string()).collect();
    let markup = format!(r#"<w:background><v:background><v:fill type="solid">{refused}<v:shadow on="t"/></v:fill></v:background></w:background>"#);
    let d = read_markup(&markup);
    let names: Vec<&str> = d.settings.page_fill_extra.children.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["v:shadow"], "a writable child after refused ones is kept, and only it");
}

/// A `PageFillExtra` built by hand gets the writer's relationship rule too: a relationship
/// attribute names the package's relationships, which only the writer allocates, so it is not
/// written — while the other attributes and the child are. A namespace declaration on the fill or
/// a retained child is refused as well: extension data does not change the writer's namespaces.
#[test]
fn a_hand_built_extra_writes_no_relationship_attribute() {
    use craft_wordmodel::{PageFillExtra, VmlElement};
    let mut d = Document::new();
    d.settings.page_color = Some(Rgb(0x12, 0x34, 0x56));
    d.settings.page_fill_extra = PageFillExtra {
        attrs: vec![
            ("id".into(), "rId7".into()),
            ("xmlns".into(), "urn:evil".into()),
            ("src".into(), "http://x.invalid/a.png".into()),
            ("o:althref".into(), "http://x.invalid/alt.png".into()),
            ("aspect".into(), "atmost".into()),
        ],
        children: vec![VmlElement {
            name: "v:imagedata".into(),
            attrs: vec![
                ("o:relid".into(), "rId7".into()),
                ("xmlns".into(), "urn:evil".into()),
                ("href".into(), "http://x.invalid/a.png".into()),
                ("o:althref".into(), "http://x.invalid/alt.png".into()),
                ("v:ext".into(), "view".into()),
            ],
        }],
    };
    let xml = document_xml(&craft_docx::write(&d).expect("write"));
    assert!(!xml.contains("rId7"), "no relationship id a hand-built extra names is written: {xml}");
    assert!(!xml.contains("urn:evil"), "no namespace declaration a hand-built extra names is written: {xml}");
    assert!(!xml.contains("x.invalid"), "no direct resource reference a hand-built extra names is written: {xml}");
    assert!(xml.contains(r#"aspect="atmost""#) && xml.contains(r#"v:ext="view""#), "the other extras are written: {xml}");
}

/// Refused extras — relationship attributes, namespace declarations, direct resource references,
/// and refused child names — do not use up the writer's extra limits: the valid entries after
/// them are still written.
#[test]
fn refused_write_extras_do_not_use_up_the_limits() {
    use craft_wordmodel::{PageFillExtra, VmlElement};
    let mut d = Document::new();
    d.settings.page_color = Some(Rgb(0x12, 0x34, 0x56));
    let mut attrs: Vec<(String, String)> = (0..craft_wordmodel::MAX_FILL_EXTRA_ATTRS).map(|_| ("r:id".to_string(), "rId7".to_string())).collect();
    attrs.push(("v:ext".to_string(), "view".to_string()));
    let child_attrs: Vec<(String, String)> = (0..craft_wordmodel::MAX_FILL_EXTRA_ATTRS)
        .map(|_| ("r:id".to_string(), "rId7".to_string()))
        .chain(std::iter::once(("v:ext".to_string(), "view".to_string())))
        .collect();
    let mut children: Vec<VmlElement> =
        (0..craft_wordmodel::MAX_FILL_EXTRA_CHILDREN).map(|_| VmlElement { name: "w:foo".into(), attrs: Vec::new() }).collect();
    children.push(VmlElement { name: "v:imagedata".into(), attrs: child_attrs });
    d.settings.page_fill_extra = PageFillExtra { attrs, children };
    let xml = document_xml(&craft_docx::write(&d).expect("write"));
    assert!(!xml.contains("rId7"), "refused relationship attributes are not written: {xml}");
    assert_eq!(xml.matches(r#"v:ext="view""#).count(), 2, "the valid fill and child attributes after refused ones are written: {xml}");
    assert!(xml.contains(r#"<v:imagedata v:ext="view"/>"#), "the valid child after refused ones is written: {xml}");
    assert!(!xml.contains("<w:foo"), "a refused child is not written: {xml}");
}

/// The writer's own `method="none"` gives way only to a `method` extra `write_fill` really writes:
/// one past the extras' attribute limit or with an oversized value is not written, so the
/// generated default stays instead of the VML default `sigma` applying.
#[test]
fn a_method_extra_the_writer_does_not_write_keeps_the_generated_method() {
    let mut d = Document::new();
    d.settings.page_gradient = Some(gradient(
        vec![stop(0.0, Rgb(0x10, 0x00, 0x00), 0.0), stop(50.0, Rgb(0x80, 0x20, 0x40), 0.0), stop(100.0, Rgb(0x00, 0x00, 0x10), 0.0)],
        GradientKind::Linear { angle: 90.0, scaled: false },
    ));
    let fill = |d: &Document| {
        let xml = document_xml(&craft_docx::write(d).expect("write"));
        xml.split("<v:fill ").nth(1).and_then(|f| f.split("/>").next()).unwrap_or_default().to_string()
    };

    d.settings.page_fill_extra.attrs = (0..craft_wordmodel::MAX_FILL_EXTRA_ATTRS)
        .map(|i| (format!("o:k{i}"), "v".to_string()))
        .chain(std::iter::once(("method".to_string(), "linear sigma".to_string())))
        .collect();
    let f = fill(&d);
    assert!(f.contains(r#"method="none""#), "a `method` past the attribute limit does not suppress the default: {f}");

    d.settings.page_fill_extra.attrs = vec![("method".to_string(), "x".repeat(craft_wordmodel::MAX_FILL_EXTRA_VALUE + 1))];
    let f = fill(&d);
    assert!(f.contains(r#"method="none""#), "an oversized `method` does not suppress the default: {f}");

    // 32 duplicate extras do not use up the attribute limit: the distinct `method` after them is
    // still written, and the writer's own default is not emitted in its place.
    d.settings.page_fill_extra.attrs = (0..craft_wordmodel::MAX_FILL_EXTRA_ATTRS)
        .map(|_| ("o:k".to_string(), "v".to_string()))
        .chain(std::iter::once(("method".to_string(), "linear sigma".to_string())))
        .collect();
    let f = fill(&d);
    assert!(f.contains(r#"method="linear sigma""#) && !f.contains(r#"method="none""#), "duplicate extras do not consume the limit: {f}");

    d.settings.page_fill_extra.attrs = vec![("method".to_string(), "linear sigma".to_string())];
    let f = fill(&d);
    assert!(f.contains(r#"method="linear sigma""#) && !f.contains(r#"method="none""#), "a written `method` still wins: {f}");
}

/// A tiled page background's own `size`, `origin` and `position` — WordCraft #7281 — are beyond
/// what the model holds, so they sit in the fill's extras and a no-edit save writes them back.
#[test]
fn a_tiled_picture_background_keeps_its_size_origin_and_position() {
    let markup = r#"<w:background><v:background><v:fill r:id="rIdImg" type="tile" size="48pt,24pt" origin="0.25,0.25" position="0.1,0.1" o:title="Paper"/></v:background></w:background>"#;
    let d = craft_docx::read(&package(markup, &[("rIdImg", "image", "media/paper.png")], &[("word/media/paper.png", &png())])).expect("read");
    let extra = &d.settings.page_fill_extra;
    for (name, value) in [("size", "48pt,24pt"), ("origin", "0.25,0.25"), ("position", "0.1,0.1")] {
        assert!(extra.attrs.contains(&(name.to_string(), value.to_string())), "{name} kept: {:?}", extra.attrs);
    }
    let xml = document_xml(&craft_docx::write(&d).expect("write"));
    let fill = xml.split("<v:fill ").nth(1).and_then(|f| f.split("/>").next()).unwrap_or_default();
    for attr in [r#"size="48pt,24pt""#, r#"origin="0.25,0.25""#, r#"position="0.1,0.1""#] {
        assert!(fill.contains(attr), "{attr} written back: {fill}");
    }
}

/// A pattern is written as Word writes one: an 8 × 8 one-bit BMP of the preset, its set bits the
/// `fillcolor`, the rest `color2`, the preset named by its `o:title` label.
#[test]
fn pattern_page_background_round_trips() {
    let mut d = Document::new();
    d.settings.page_pattern = Some(PagePattern {
        preset: "dkUpDiag".into(),
        fore: Rgb(0x33, 0x66, 0x99),
        back: Rgb(0xEE, 0xE8, 0xD8),
        transparency: 35.0,
        media: String::new(),
    });
    let bytes = craft_docx::write(&d).expect("write");
    let parts = unzip(&bytes);
    let xml = String::from_utf8(parts["word/document.xml"].clone()).expect("utf-8");
    let fill = xml.split("<v:fill ").nth(1).and_then(|f| f.split("/>").next()).unwrap_or_default();
    assert!(fill.contains(r#"type="pattern""#), "{fill}");
    assert!(fill.contains(r#"o:title="Dark upward diagonal""#), "{fill}");
    assert!(fill.contains(r##"color2="#EEE8D8""##) && fill.contains(r#"opacity="0.65""#), "{fill}");
    assert!(xml.contains(r##"fillcolor="#336699""##), "the foreground inks the tile's set bits: {xml}");
    // The tile picture is a related 8 x 8 one-bit BMP, tiled by Word at the preset's size.
    let tile = parts.get("word/media/page-pattern.bmp").expect("pattern tile part");
    assert_eq!(tile.len(), 94, "8 x 8 one-bit BMP with a two-colour palette");
    assert_eq!(&tile[..2], b"BM");
    assert_eq!(u32::from_le_bytes([tile[18], tile[19], tile[20], tile[21]]), 8);
    assert_eq!(u32::from_le_bytes([tile[22], tile[23], tile[24], tile[25]]), 8);
    assert_eq!(u16::from_le_bytes([tile[28], tile[29]]), 1, "one bit a pixel");
    // The tile's rows bottom-up, each byte with the leftmost pixel in its high bit: `dkUpDiag`'s
    // rows are 0x33, 0x99, 0xcc, 0x66 from the top, so 0x66, 0x33, 0x99, 0xcc from the bottom,
    // bit-reversed into Word's pixel order.
    assert_eq!(PagePattern::bits("dkUpDiag"), Some([0x33, 0x99, 0xcc, 0x66, 0x33, 0x99, 0xcc, 0x66]));
    let rows: Vec<u8> = (0..8).map(|row| tile[62 + row * 4]).collect();
    assert_eq!(rows, [0x66, 0x33, 0x99, 0xcc, 0x66, 0x33, 0x99, 0xcc], "the tile's 8 rows");
    let types = String::from_utf8(parts["[Content_Types].xml"].clone()).expect("utf-8");
    assert!(types.contains(r#"Extension="bmp""#) && types.contains("image/bmp"), "{types}");
    let rid = fill.split(r#"r:id=""#).nth(1).and_then(|r| r.split('"').next()).expect("the fill relates its tile");
    let rels = String::from_utf8(parts["word/_rels/document.xml.rels"].clone()).expect("utf-8");
    assert!(rels.contains(&format!(r#"Id="{rid}""#)) && rels.contains(r#"Target="media/page-pattern.bmp""#), "{rels}");

    let r = rt(&d);
    let p = r.settings.page_pattern.as_ref().expect("pattern kept");
    assert_eq!((p.preset.as_str(), p.fore, p.back), ("dkUpDiag", Rgb(0x33, 0x66, 0x99), Rgb(0xEE, 0xE8, 0xD8)));
    assert!((p.transparency - 35.0).abs() < 0.01, "{p:?}");
    assert_eq!(p.media, "page-pattern.bmp", "the saved tile reads back as the fill's own picture");
    // A save keeps that picture rather than building a second tile.
    let again = unzip(&craft_docx::write(&r).expect("write"));
    assert_eq!(again.get("word/media/page-pattern.bmp"), parts.get("word/media/page-pattern.bmp"), "the same tile");
    assert_eq!(r.settings.page_color, None, "the pattern's back colour is its fallback, not the page's");
}

/// A known `o:title` does not prove the picture is the preset's own: the file's linked tile is
/// kept and written back rather than replaced by a generated preset tile.
#[test]
fn a_known_pattern_title_keeps_the_files_own_tile() {
    let tile: Vec<u8> = {
        let mut b = vec![0u8; 94];
        b[..2].copy_from_slice(b"BM");
        b[18..22].copy_from_slice(&8u32.to_le_bytes());
        b[22..26].copy_from_slice(&8u32.to_le_bytes());
        b[28..30].copy_from_slice(&1u16.to_le_bytes());
        b[62..].copy_from_slice(&[
            0x81, 0, 0, 0, 0x18, 0, 0, 0, 0x81, 0, 0, 0, 0x18, 0, 0, 0, 0x81, 0, 0, 0, 0x18, 0, 0, 0, 0x81, 0, 0, 0, 0x18, 0, 0, 0,
        ]);
        b
    };
    let markup = r##"<w:background><v:background fillcolor="#336699"><v:fill type="pattern" o:title="5%" r:id="rIdBg" color2="#FFFFFF"/></v:background></w:background>"##;
    let d = craft_docx::read(&package(markup, &[("rIdBg", "image", "media/custom.bmp")], &[("word/media/custom.bmp", &tile)])).expect("read");
    let p = d.settings.page_pattern.as_ref().expect("pattern kept");
    assert_eq!(p.preset, "pct5", "the label names the preset");
    assert!(!p.media.is_empty(), "the linked tile is kept");

    let parts = unzip(&craft_docx::write(&d).expect("write"));
    let media: Vec<&String> = parts.keys().filter(|n| n.starts_with("word/media/")).collect();
    assert_eq!(media.len(), 1, "no second tile is made: {media:?}");
    assert_eq!(parts[media[0].as_str()].as_slice(), tile.as_slice(), "the file's own tile is written back");
}

/// A picture page background keeps its transparency (`v:fill/@opacity`, the complement).
#[test]
fn picture_page_background_keeps_transparency() {
    let mut d = Document::new();
    d.settings.page_color = Some(Rgb(0xFF, 0xFF, 0xCC));
    let bytes = png();
    d.media.insert("paper.png".into(), Arc::new(bytes.clone()));
    d.settings.page_picture = Some(PagePicture { media: "paper.png".into(), fill_type: "tile".into(), title: "Paper".into(), transparency: 40.0 });
    let written = craft_docx::write(&d).expect("write");
    let xml = document_xml(&written);
    let fill = xml.split("<v:fill ").nth(1).and_then(|f| f.split("/>").next()).unwrap_or_default();
    assert!(fill.contains(r#"type="tile""#) && fill.contains(r#"opacity="0.6""#), "{fill}");
    let r = craft_docx::read(&written).expect("read");
    let p = r.settings.page_picture.as_ref().expect("picture kept");
    assert!((p.transparency - 40.0).abs() < 0.01, "{p:?}");
    assert_eq!(r.media.get(&p.media).map(|b| b.as_slice()), Some(bytes.as_slice()));
    assert_eq!(r.settings.page_color, Some(Rgb(0xFF, 0xFF, 0xCC)));
}

/// A pattern whose label this build doesn't know keeps the file's own tile picture and label, so a
/// save writes the fill back as it found it, with unknown children of the fill ignored.
#[test]
fn unknown_pattern_tile_survives_a_round_trip() {
    let tile: Vec<u8> = {
        let mut b = vec![0u8; 94];
        b[..2].copy_from_slice(b"BM");
        b[18..22].copy_from_slice(&8u32.to_le_bytes());
        b[22..26].copy_from_slice(&8u32.to_le_bytes());
        b[28..30].copy_from_slice(&1u16.to_le_bytes());
        b[62..].copy_from_slice(&[
            0x5a, 0, 0, 0, 0xa5, 0, 0, 0, 0x5a, 0, 0, 0, 0xa5, 0, 0, 0, 0x5a, 0, 0, 0, 0xa5, 0, 0, 0, 0x5a, 0, 0, 0, 0xa5, 0, 0, 0,
        ]);
        b
    };
    let markup = r##"<w:background w:color="102030"><v:background fillcolor="#102030"><v:fill type="pattern" o:title="Fancy weave" r:id="rIdBg" color2="#FFFFFF" o:detectmouseclick="t"><o:fill v:ext="view" type="gradientCenter"/></v:fill></v:background></w:background>"##;
    let d = craft_docx::read(&package(markup, &[("rIdBg", "image", "media/tile.bmp")], &[("word/media/tile.bmp", &tile)])).expect("read");
    let p = d.settings.page_pattern.as_ref().expect("unknown pattern kept as a pattern");
    assert_eq!((p.preset.as_str(), p.fore, p.back), ("Fancy weave", Rgb(0x10, 0x20, 0x30), Rgb::WHITE));
    assert_eq!(d.media.get(&p.media).map(|b| b.as_slice()), Some(tile.as_slice()));

    let bytes = craft_docx::write(&d).expect("write");
    let parts = unzip(&bytes);
    let xml = String::from_utf8(parts["word/document.xml"].clone()).expect("utf-8");
    let fill = xml.split("<v:fill ").nth(1).and_then(|f| f.split("/>").next()).unwrap_or_default();
    assert!(fill.contains(r#"type="pattern""#) && fill.contains(r#"o:title="Fancy weave""#), "{fill}");
    let kept = parts.iter().find(|(name, b)| name.starts_with("word/media/") && b.as_slice() == tile.as_slice());
    assert!(kept.is_some(), "the file's tile picture is written back: {:?}", parts.keys().collect::<Vec<_>>());
    let again = craft_docx::read(&bytes).expect("read");
    assert_eq!(again.settings.page_pattern.as_ref().map(|p| p.preset.as_str()), Some("Fancy weave"));
}

/// An unknown attribute of `v:fill` (Office's `o:` extension) and an unknown child (`o:fill`) are
/// kept on the document and written back, while an attribute in a namespace a document doesn't
/// declare is dropped.
#[test]
fn unknown_fill_attributes_and_children_survive_a_round_trip() {
    let markup = r##"<w:background w:color="FFFFFF"><v:background fillcolor="#FFFFFF"><v:fill type="gradient" color="#FF0000" color2="#0000FF" angle="0" o:detectmouseclick="t" xmlns:x="urn:x" x:y="1"><o:fill v:ext="view" type="gradientCenter"/><v:extrusion on="f"/></v:fill></v:background></w:background>"##;
    let d = read_markup(markup);
    let g = d.settings.page_gradient.as_ref().expect("gradient read past the unknown children");
    assert_eq!(g.stops.iter().map(|s| s.color).collect::<Vec<_>>(), [Rgb(255, 0, 0), Rgb(0, 0, 255)]);
    assert!(matches!(g.kind, GradientKind::Linear { angle, .. } if (angle - 270.0).abs() < 0.01), "{:?}", g.kind);
    let extra = &d.settings.page_fill_extra;
    assert!(extra.attrs.contains(&("o:detectmouseclick".to_string(), "t".to_string())), "{:?}", extra.attrs);
    assert!(extra.attrs.iter().all(|(name, _)| name != "x:y"), "a namespace the document doesn't declare is not written: {:?}", extra.attrs);
    assert_eq!(extra.children.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["o:fill", "v:extrusion"]);

    // Saved, the gradient is unchanged and the Office extensions are still there.
    let bytes = craft_docx::write(&d).expect("write");
    let xml = document_xml(&bytes);
    assert!(xml.contains(r#"o:detectmouseclick="t""#), "{xml}");
    assert!(xml.contains(r#"<o:fill v:ext="view" type="gradientCenter"/>"#), "{xml}");
    assert!(xml.contains(r#"<v:extrusion on="f"/>"#), "{xml}");
    assert!(!xml.contains("x:y"), "{xml}");
    let r = craft_docx::read(&bytes).expect("read");
    assert_eq!(
        r.settings.page_gradient.as_ref().map(|g| g.stops.iter().map(|s| s.color).collect::<Vec<_>>()),
        Some(vec![Rgb(255, 0, 0), Rgb(0, 0, 255)])
    );
    assert!(r.settings.page_fill_extra.attrs.contains(&("o:detectmouseclick".to_string(), "t".to_string())));
}

/// VML's `angle` 0 runs from `color` at the bottom to `color2` at the top (the model's 270°);
/// positive angles rotate counter-clockwise, so VML 90 is the model's 180°; saving gives VML's
/// angle back.
#[test]
fn vml_gradient_angle_is_read_and_written_back() {
    let base = r#"<w:background><v:background><v:fill type="gradient" color="FF0000" color2="0000FF" angle="ANGLE"/></v:background></w:background>"#;
    let angle = |a: &str| {
        read_markup(&base.replace("ANGLE", a)).settings.page_gradient.as_ref().map(|g| match g.kind {
            GradientKind::Linear { angle, .. } => angle,
            _ => f32::NAN,
        })
    };
    assert_eq!(angle("0"), Some(270.0));
    assert_eq!(angle("90"), Some(180.0));
    assert_eq!(angle("315"), Some(315.0));
    assert_eq!(angle("not a number"), Some(270.0), "an unreadable angle is VML's default");
    let d = read_markup(&base.replace("ANGLE", "0"));
    let xml = document_xml(&craft_docx::write(&d).expect("write"));
    assert!(xml.contains(r#"angle="0""#), "the blend is still bottom to top: {xml}");

    // A model gradient from top to bottom (90°, red at the top) is VML 180°.
    let mut d = Document::new();
    d.settings.page_gradient = Some(gradient(
        vec![stop(0.0, Rgb(0xFF, 0x00, 0x00), 0.0), stop(100.0, Rgb(0x00, 0x00, 0xFF), 0.0)],
        GradientKind::Linear { angle: 90.0, scaled: false },
    ));
    let xml = document_xml(&craft_docx::write(&d).expect("write"));
    assert!(xml.contains(r#"angle="180""#), "top to bottom is VML 180°: {xml}");
}

/// `focus` bends a two-colour gradient: 50 % puts the second colour in the middle and the first
/// at both ends, which the model keeps as three stops and writes back in `colors`.
#[test]
fn vml_gradient_focus_becomes_a_three_stop_gradient() {
    let markup = r#"<w:background><v:background><v:fill type="gradient" color="FF0000" color2="0000FF" focus="50%"/></v:background></w:background>"#;
    let d = read_markup(markup);
    let g = d.settings.page_gradient.as_ref().expect("gradient");
    assert_eq!(
        g.stops.iter().map(|s| (s.pos, s.color)).collect::<Vec<_>>(),
        [(0.0, Rgb(255, 0, 0)), (50.0, Rgb(0, 0, 255)), (100.0, Rgb(255, 0, 0))]
    );
    let r = rt(&d);
    assert_eq!(r.settings.page_gradient.as_ref().map(|g| g.stops.len()), Some(3));
}

/// VML `opacity` in each form Word and other writers give it.
#[test]
fn vml_opacity_forms_are_read() {
    let transparency = |opacity: &str| {
        let markup = format!(
            r##"<w:background><v:background fillcolor="#000000"><v:fill type="pattern" o:title="20%" color2="#FFFFFF" opacity="{opacity}"/></v:background></w:background>"##
        );
        read_markup(&markup).settings.page_pattern.expect("pattern read").transparency
    };
    for form in ["0.75", "75%", "49152f", "75"] {
        assert!((transparency(form) - 25.0).abs() < 0.01, "{form} is three quarters opaque");
    }
    for form in ["150%", "98304f", "150"] {
        assert_eq!(transparency(form), 0.0, "{form} saturates to fully opaque");
    }
    assert_eq!(transparency("0"), 100.0);
    assert_eq!(transparency("1"), 0.0);
    assert_eq!(transparency("not a number"), 0.0);
}

/// Word writes a one-colour gradient's other colour as Office's `fill darken(n)` / `fill
/// lighten(n)` formula against the first; it is read as that shade and saved as a hex colour.
#[test]
fn office_shade_formulas_are_read_as_colours() {
    let base = Rgb(0x9B, 0xBB, 0x59);
    let shade = |formula: &str| {
        let markup = format!(
            r##"<w:background><v:background fillcolor="#9BBB59"><v:fill type="gradient" color2="{formula}" method="linear sigma" focus="100%"/></v:background></w:background>"##
        );
        let d = read_markup(&markup);
        let g = d.settings.page_gradient.expect("gradient");
        // `focus="100%"` reverses `Color` and `Color2`: the formula's colour comes first.
        assert_eq!(g.stops.last().map(|s| s.color), Some(base), "{formula}");
        g.stops.first().map(|s| s.color).expect("first stop")
    };
    let dark = shade("fill darken(118)");
    let light = shade("fill lighten(118)");
    assert!(dark.luma() < base.luma(), "darkened: {dark:?}");
    assert!(light.luma() > base.luma(), "lightened: {light:?}");
    assert_ne!(dark, Rgb::WHITE, "not the missing-colour default");
    // Office scales each encoded channel by the amount/256 (MS-OE376 Part 4 §6.2.3.5 f).
    let gray = read_markup(
        r##"<w:background><v:background><v:fill type="gradient" color="808080" color2="fill darken(128)"/></v:background></w:background>"##,
    );
    assert_eq!(gray.settings.page_gradient.expect("gradient").stops.last().map(|s| s.color), Some(Rgb(0x40, 0x40, 0x40)));
    // Saved, the formula is a concrete colour.
    let d = read_markup(
        r##"<w:background><v:background fillcolor="#9BBB59"><v:fill type="gradient" color2="fill darken(118)"/></v:background></w:background>"##,
    );
    assert!(document_xml(&craft_docx::write(&d).expect("write")).contains(&format!("#{}", dark.hex())));
}

/// A pattern is recognised by its label (`o:title`) as well as by its name, and an unlabelled one
/// with no readable tile falls back to the page colour rather than inventing a pattern.
#[test]
fn patterns_are_named_by_label_or_name() {
    for label in ["Light downward diagonal", "ltDnDiag", "light DOWNWARD diagonal"] {
        let markup =
            format!(r#"<w:background><v:background><v:fill type="pattern" o:title="{label}" color2="FFFFFF"/></v:background></w:background>"#);
        assert_eq!(read_markup(&markup).settings.page_pattern.as_ref().map(|p| p.preset.as_str()), Some("ltDnDiag"), "{label}");
    }
    let bare = read_markup(r#"<w:background w:color="102030"><v:background><v:fill type="pattern" color2="FFFFFF"/></v:background></w:background>"#);
    assert!(bare.settings.page_pattern.is_none());
    assert_eq!(bare.settings.page_color, Some(Rgb(0x10, 0x20, 0x30)));
    // Every preset is named by its own name and label (see the wordmodel unit test).
    assert_eq!(PagePattern::preset_named("pct5"), Some("pct5"));
    assert_eq!(PagePattern::preset_named("5%"), Some("pct5"));
}

/// A solid `v:background/@fillcolor` with no `w:color` is the page colour.
#[test]
fn a_vml_fill_color_stands_in_for_the_page_color() {
    let d = read_markup(r##"<w:background><v:background fillcolor="#336699"/></w:background>"##);
    assert_eq!(d.settings.page_color, Some(Rgb(0x33, 0x66, 0x99)));
}

/// Hostile fills: a huge `colors` list, an oversized label, a non-finite angle and a giant
/// focusposition are bounded, and a truncated package is an error rather than a panic.
#[test]
fn hostile_page_fills_are_bounded() {
    let colors: Vec<String> = (0..5_000).map(|i| format!("{}f #00FF00", i % 101)).collect();
    let markup = format!(
        r#"<w:background><v:background><v:fill type="gradient" color="FF0000" color2="0000FF" angle="not-a-number" colors="{}" focusposition="nan,1e99"/></v:background></w:background>"#,
        colors.join(";")
    );
    let d = read_markup(&markup);
    let g = d.settings.page_gradient.as_ref().expect("gradient");
    assert!(g.stops.len() <= craft_wordmodel::wordart::MAX_STOPS);
    assert!(g.stops.iter().all(|s| (0.0..=100.0).contains(&s.pos)));
    assert!(matches!(g.kind, GradientKind::Linear { angle, .. } if angle.is_finite()), "{:?}", g.kind);

    // Many unknown attributes and children are capped.
    let attrs: String = (0..200).map(|i| format!(r#" o:k{i}="v""#)).collect();
    let kids: String = (0..200).map(|i| format!(r#"<o:x{i}/>"#)).collect();
    let markup = format!(
        r##"<w:background><v:background><v:fill type="gradient" color="FF0000" color2="0000FF"{attrs}>{kids}</v:fill></v:background></w:background>"##
    );
    let d = read_markup(&markup);
    assert!(d.settings.page_fill_extra.attrs.len() <= craft_wordmodel::MAX_FILL_EXTRA_ATTRS);
    assert!(d.settings.page_fill_extra.children.len() <= craft_wordmodel::MAX_FILL_EXTRA_CHILDREN);
    assert!(craft_docx::write(&d).is_ok());

    let label = "x".repeat(10_000);
    let markup = format!(
        r##"<w:background><v:background fillcolor="#000000"><v:fill type="pattern" o:title="{label}" r:id="rIdBg" color2="#FFFFFF" opacity="1e300"/></v:background></w:background>"##
    );
    let tile = vec![0u8; 94];
    let d = craft_docx::read(&package(&markup, &[("rIdBg", "image", "media/t.bmp")], &[("word/media/t.bmp", &tile)])).expect("read");
    let p = d.settings.page_pattern.as_ref().expect("unknown pattern kept");
    assert_eq!(p.preset.chars().count(), 64);
    assert!((0.0..=100.0).contains(&p.transparency));
    assert!(craft_docx::write(&d).is_ok());

    // A truncated package is an error, not a panic.
    let good = craft_docx::write(&d).expect("write");
    for cut in (0..good.len()).step_by(97) {
        assert!(craft_docx::read(&good[..cut]).is_err(), "a package cut at {cut} is an error, not a panic");
    }
}

/// A radial gradient's `focusposition` that is not numbers at all still reads as a gradient.
#[test]
fn unreadable_focusposition_keeps_the_radial_gradient() {
    let markup = r#"<w:background><v:background><v:fill type="gradientRadial" color="FF0000" color2="0000FF" focusposition="x,y"/></v:background></w:background>"#;
    let d = read_markup(markup);
    let Some(g) = d.settings.page_gradient.as_ref() else { panic!("gradient kept") };
    // An unreadable centre is VML's default, `0,0`.
    assert_eq!(g.kind, GradientKind::Path { shape: PathShape::Circle, focus: [0.0, 0.0, 100.0, 100.0] });
}

/// A radial gradient without `focusposition` sits at VML's default `0,0`, not at the page's
/// centre (which a file states as `50%,50%`).
#[test]
fn absent_focusposition_is_vmls_default() {
    let markup = r#"<w:background><v:background><v:fill type="gradientRadial" color="FF0000" color2="0000FF"/></v:background></w:background>"#;
    let g = read_markup(markup).settings.page_gradient.expect("gradient");
    assert_eq!(g.kind, GradientKind::Path { shape: PathShape::Circle, focus: [0.0, 0.0, 100.0, 100.0] });
    let centred = r#"<w:background><v:background><v:fill type="gradientRadial" color="FF0000" color2="0000FF" focusposition="0.5,0.5"/></v:background></w:background>"#;
    let g = read_markup(centred).settings.page_gradient.expect("gradient");
    assert_eq!(g.kind, GradientKind::Path { shape: PathShape::Circle, focus: [50.0, 50.0, 50.0, 50.0] });
}
