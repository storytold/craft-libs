//! The writer, read back with the reader.

use super::common;

use std::sync::Arc;

use craft_pptx::table::{Cell, Table};
use craft_pptx::text::LevelStyle;
use craft_pptx::{
    ColorRef, Defaults, Geom, MediaId, Paragraph, Plain, Presentation, Rgba, Run, RunProps, SchemeSlot, Shape, ShapeId, ShapeKind, Size, Slide,
    SlideId, TextBody, Xfrm,
};

/// A deck with the plain master and one slide on its layout.
fn deck() -> Presentation {
    let mut p = Presentation::default();
    let (m, last) = Plain.master(p.slide_size, 0);
    let layout = m.layouts[0].id;
    p.masters.push(Arc::new(m));
    p.next_id = last;
    let id = SlideId(p.alloc_id().unwrap());
    p.slides.push(Arc::new(Slide { id, layout, ..Default::default() }));
    p
}

fn add(p: &mut Presentation, mut s: Shape) -> ShapeId {
    s.id = ShapeId(p.alloc_id().unwrap());
    let id = s.id;
    Arc::make_mut(&mut p.slides[0]).shapes.push(s);
    id
}

fn bytes_of(pptx: &[u8], name: &str) -> Vec<u8> {
    craft_opc::Package::open(pptx, &craft_pptx::LIMITS).unwrap().get(name).unwrap().to_vec()
}

fn part(pptx: &[u8], name: &str) -> String {
    String::from_utf8(bytes_of(pptx, name)).unwrap()
}

fn round_trip(p: &Presentation) -> Presentation {
    let bytes = craft_pptx::export(p, &Plain).unwrap();
    craft_pptx::import(&bytes, &Plain).unwrap()
}

#[test]
fn shapes_survive_writing_and_reading() {
    let mut p = deck();
    let png = p.add_media("dot.png", "image/png", b"\x89PNG not really".to_vec()).unwrap();
    let mut text = TextBody::from_text("Hello\nWorld");
    text.body.anchor = Some(craft_pptx::text::Anchor::Bottom);
    let a = add(
        &mut p,
        Shape {
            name: "Box".into(),
            xfrm: Some(Xfrm::new(10.0, 20.0, 200.0, 100.0)),
            geom: Geom::Preset { name: "roundRect".into(), adj: vec![25000.0] },
            fill: Some(craft_pptx::Fill::solid(ColorRef::rgb(Rgba::rgb(0x12, 0x34, 0x56)))),
            text: Some(text),
            descr: "alt".into(),
            ..Default::default()
        },
    );
    let b = add(
        &mut p,
        Shape {
            name: "Picture".into(),
            xfrm: Some(Xfrm::new(300.0, 20.0, 50.0, 50.0)),
            kind: ShapeKind::Picture { fill: craft_pptx::style::PictureFill { media: png, ..Default::default() } },
            ..Default::default()
        },
    );
    add(&mut p, Shape { name: "Line".into(), kind: ShapeKind::Connector { start: Some((a, 1)), end: Some((b, 3)) }, ..Default::default() });
    let mut t = Table::new(2, 2, 200.0, 30.0);
    t.rows[1].cells[1] = Cell::new("B2");
    add(&mut p, Shape { name: "Table".into(), xfrm: Some(Xfrm::new(0.0, 200.0, 200.0, 60.0)), kind: ShapeKind::Table(t), ..Default::default() });

    let q = round_trip(&p);
    assert!(q.validate().is_empty(), "{:?}", q.validate());
    let s = &q.slides[0].shapes;
    assert_eq!(s.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Box", "Picture", "Line", "Table"]);
    assert_eq!(s[0].xfrm, p.slides[0].shapes[0].xfrm);
    assert_eq!(s[0].geom, p.slides[0].shapes[0].geom);
    assert_eq!(s[0].fill, p.slides[0].shapes[0].fill);
    assert_eq!(s[0].descr, "alt");
    assert_eq!(s[0].text.as_ref().map(|t| (t.text(), t.body.anchor)), Some(("Hello\nWorld".into(), Some(craft_pptx::text::Anchor::Bottom))));
    let ShapeKind::Picture { fill } = &s[1].kind else { panic!("not a picture") };
    assert_eq!(q.media(fill.media).map(|m| m.data.as_slice()), Some(&b"\x89PNG not really"[..]));
    assert_eq!(s[2].kind, ShapeKind::Connector { start: Some((s[0].id, 1)), end: Some((s[1].id, 3)) });
    let ShapeKind::Table(t) = &s[3].kind else { panic!("not a table") };
    assert_eq!(t.rows[1].cells[1].text.text(), "B2");
}

/// The size set for every node of a SmartArt graphic comes back from the file; a graphic with none
/// set stays automatic.
#[test]
fn a_smartart_font_size_survives_writing_and_reading() {
    let graphic = |p: &mut Presentation, font_size: Option<f64>| {
        let frame = Xfrm::new(10.0, 20.0, 300.0, 100.0);
        let mut node = Shape { name: "Node".into(), xfrm: Some(Xfrm::new(0.0, 0.0, 100.0, 100.0)), ..Default::default() };
        node.id = ShapeId(p.alloc_id().unwrap());
        add(
            p,
            Shape {
                xfrm: Some(frame),
                kind: ShapeKind::Group { children: vec![node], child: Xfrm::new(0.0, 0.0, 300.0, 100.0) },
                diagram: Some(craft_pptx::Diagram {
                    kind: "process".into(),
                    nodes: vec![
                        craft_pptx::DiagramNode { text: "A".into(), ..Default::default() },
                        craft_pptx::DiagramNode { text: "B".into(), ..Default::default() },
                    ],
                    font_size,
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
    };
    let mut p = deck();
    graphic(&mut p, Some(18.5));
    graphic(&mut p, None);
    let q = round_trip(&p);
    let sizes: Vec<Option<f64>> = q.slides[0].shapes.iter().map(|s| s.diagram.as_ref().expect("a SmartArt graphic").font_size).collect();
    assert_eq!(sizes, [Some(18.5), None]);
}

#[test]
fn a_smartart_font_colour_survives_writing_and_reading() {
    let colour = craft_pptx::ColorRef::scheme(craft_pptx::SchemeSlot::Accent2);
    let mut p = deck();
    let mut node = Shape { name: "Node".into(), xfrm: Some(Xfrm::new(0.0, 0.0, 100.0, 100.0)), ..Default::default() };
    node.id = ShapeId(p.alloc_id().unwrap());
    add(
        &mut p,
        Shape {
            xfrm: Some(Xfrm::new(10.0, 20.0, 300.0, 100.0)),
            kind: ShapeKind::Group { children: vec![node], child: Xfrm::new(0.0, 0.0, 300.0, 100.0) },
            diagram: Some(craft_pptx::Diagram {
                kind: "process".into(),
                nodes: vec![craft_pptx::DiagramNode { text: "A".into(), ..Default::default() }],
                text_color: Some(colour.clone()),
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    let q = round_trip(&p);
    assert_eq!(q.slides[0].shapes[0].diagram.as_ref().expect("a SmartArt graphic").text_color, Some(colour));
}

#[test]
fn a_deck_without_masters_gets_the_callers() {
    let mut p = Presentation::default();
    p.slides.push(Arc::new(Slide { id: SlideId(1), ..Default::default() }));
    let bytes = craft_pptx::export(&p, &Plain).unwrap();
    let q = craft_pptx::import(&bytes, &Plain).unwrap();
    assert_eq!(q.masters.len(), 1);
    assert_eq!(q.slides.len(), 1);
    assert_eq!(q.slides[0].layout, q.masters[0].layouts[0].id);
}

#[test]
fn subset_font_setting_is_not_invented_and_survives_when_present() {
    let bytes = craft_pptx::export(&deck(), &Plain).unwrap();
    assert!(!part(&bytes, "ppt/presentation.xml").contains("saveSubsetFonts"), "a new deck must not opt into font subsetting");
    let with_subset = common::rewrite(
        &bytes,
        |name, data| {
            if name != "ppt/presentation.xml" {
                return Some(data.to_vec());
            }
            let xml = String::from_utf8(data.to_vec()).unwrap();
            Some(xml.replace("<p:presentation ", "<p:presentation saveSubsetFonts=\"1\" ").into_bytes())
        },
        &[],
    );
    let round_trip = craft_pptx::export(&craft_pptx::import(&with_subset, &Plain).unwrap(), &Plain).unwrap();
    assert!(part(&round_trip, "ppt/presentation.xml").contains("saveSubsetFonts=\"1\""), "an explicit subset-font setting must survive");
}

#[test]
fn a_missing_picture_is_written_as_a_transparent_stand_in() {
    let mut p = deck();
    add(
        &mut p,
        Shape {
            kind: ShapeKind::Picture { fill: craft_pptx::style::PictureFill { media: MediaId(999), ..Default::default() } },
            ..Default::default()
        },
    );
    let bytes = craft_pptx::export(&p, &Plain).unwrap();
    let png = bytes_of(&bytes, "ppt/media/image1.png");
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n") && png.ends_with(b"IEND\xAE\x42\x60\x82"), "{png:?}");
}

/// The caller's name and text styles go into the file.
#[test]
fn the_callers_defaults_are_written() {
    struct Acme;
    impl Defaults for Acme {
        fn master(&self, size: Size, after: u32) -> (craft_pptx::Master, u32) {
            Plain.master(size, after)
        }
        fn default_text_style(&self) -> craft_pptx::text::ListStyle {
            let mut ls = craft_pptx::text::ListStyle::default();
            ls.set(
                0,
                craft_pptx::text::LevelStyle { run: craft_pptx::text::RunProps { size: Some(26.0), ..Default::default() }, ..Default::default() },
            );
            ls
        }
        fn application(&self) -> &str {
            "Acme"
        }
    }
    let mut p = deck();
    let t = Table { style: "light1-accent2".into(), ..Table::new(1, 1, 100.0, 20.0) };
    add(&mut p, Shape { kind: ShapeKind::Table(t), ..Default::default() });
    let bytes = craft_pptx::export(&p, &Acme).unwrap();
    assert!(part(&bytes, "docProps/app.xml").contains("<Application>Acme</Application>"));
    assert!(part(&bytes, "ppt/tableStyles.xml").contains("styleName=\"Acme "), "{}", part(&bytes, "ppt/tableStyles.xml"));
    let q = craft_pptx::import(&bytes, &Plain).unwrap();
    assert_eq!(q.default_text_style.level(0).and_then(|l| l.run.size), Some(26.0));
    assert!(part(&craft_pptx::export(&p, &Plain).unwrap(), "docProps/app.xml").contains("<Application>craft-pptx</Application>"));
}

/// From DeckCraft's `crates/pptx/src/lib.rs`.
#[test]
fn table_direction_and_column_order_survive_two_saves() {
    for rtl in [Some(true), Some(false), None] {
        let mut p = deck();
        let mut t = Table::new(1, 2, 200.0, 30.0);
        t.rtl = rtl;
        t.rows[0].cells[0] = Cell::new("First column");
        t.rows[0].cells[1] = Cell::new("Second column");
        add(&mut p, Shape { kind: ShapeKind::Table(t), ..Default::default() });
        let mut q = round_trip(&p);
        for _ in 0..2 {
            let Some(ShapeKind::Table(t)) = q.slides[0].shapes.first().map(|s| &s.kind) else { panic!("no table") };
            assert_eq!(t.rtl, rtl);
            assert_eq!(t.rows[0].cells[0].text.paragraphs[0].runs[0].text, "First column");
            assert_eq!(t.rows[0].cells[1].text.paragraphs[0].runs[0].text, "Second column");
            q = round_trip(&q);
        }
    }
}

/// From DeckCraft's `crates/pptx/src/lib.rs`: the theme of a written deck, and of a `.thmx`
/// holding that theme part.
#[test]
fn reads_the_theme_of_a_pptx_and_of_a_thmx() {
    let mut p = deck();
    let m = Arc::make_mut(&mut p.masters[0]);
    m.theme.name = "Harbour".into();
    m.theme.fonts.major.latin = "Lato".into();
    m.theme.colors.set(SchemeSlot::Accent1, Rgba::rgb(0x12, 0x34, 0x56));
    let pptx = craft_pptx::export(&p, &Plain).unwrap();
    let mut out = craft_opc::PackageOut::default();
    out.xml_part(
        "theme/theme/theme1.xml",
        "application/vnd.openxmlformats-officedocument.theme+xml",
        part(&pptx, "ppt/theme/theme1.xml").into_bytes(),
    );
    let mut rels = craft_opc::RelsOut::default();
    rels.add("officeDocument", "theme/theme/theme1.xml", false);
    out.rels("", &rels);
    let thmx = out.finish().unwrap();
    for bytes in [pptx, thmx] {
        let (t, _) = craft_pptx::import_theme(&bytes).unwrap();
        assert_eq!(t.name, "Harbour");
        assert_eq!(t.fonts.major.latin, "Lato");
        assert_eq!(t.colors.get(SchemeSlot::Accent1), Rgba::rgb(0x12, 0x34, 0x56));
    }
}

const NS_A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const NS_P: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const NS_THM15: &str = "http://schemas.microsoft.com/office/thememl/2012/main";

/// The namespace of every element named `local` in `xml`, resolved through the declarations in
/// scope (`""` for none).
fn namespaces_of(xml: &str, local: &str) -> Vec<String> {
    fn rec(e: &craft_xml::El, scope: &mut Vec<(String, String)>, local: &str, out: &mut Vec<String>) {
        let n = scope.len();
        scope.extend(e.ns_decls().map(|(p, u)| (p.to_string(), u.to_string())));
        if e.local() == local {
            out.push(scope.iter().rev().find(|(p, _)| p == e.prefix()).map(|(_, u)| u.clone()).unwrap_or_default());
        }
        for c in e.elements() {
            rec(c, scope, local, out);
        }
        scope.truncate(n);
    }
    let root = craft_xml::Options::default().strict().parse(xml.as_bytes()).unwrap_or_else(|e| panic!("not well-formed: {e}\n{xml}"));
    let mut out = vec![];
    rec(&root, &mut vec![], local, &mut out);
    out
}

/// A theme with a custom colour list and a theme family id, with the `a:` prefix.
const PREFIXED_THEME: &str = r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" name="Harbour"><a:themeElements><a:clrScheme name="Harbour"><a:dk1><a:srgbClr val="000000"/></a:dk1><a:lt1><a:srgbClr val="FFFFFF"/></a:lt1><a:dk2><a:srgbClr val="1F1F1F"/></a:dk2><a:lt2><a:srgbClr val="EEEEEE"/></a:lt2><a:accent1><a:srgbClr val="123456"/></a:accent1><a:accent2><a:srgbClr val="222222"/></a:accent2><a:accent3><a:srgbClr val="333333"/></a:accent3><a:accent4><a:srgbClr val="444444"/></a:accent4><a:accent5><a:srgbClr val="555555"/></a:accent5><a:accent6><a:srgbClr val="666666"/></a:accent6><a:hlink><a:srgbClr val="0000FF"/></a:hlink><a:folHlink><a:srgbClr val="800080"/></a:folHlink></a:clrScheme><a:fontScheme name="Harbour"><a:majorFont><a:latin typeface="Lato"/><a:ea typeface=""/><a:cs typeface=""/></a:majorFont><a:minorFont><a:latin typeface="Calibri"/><a:ea typeface=""/><a:cs typeface=""/></a:minorFont></a:fontScheme><a:fmtScheme name="Harbour"><a:fillStyleLst/><a:lnStyleLst/><a:effectStyleLst><a:effectStyle><a:effectLst/><a:scene3d><a:camera prst="orthographicFront"/><a:lightRig rig="threePt" dir="t"/></a:scene3d><a:sp3d><a:bevelT w="63500" h="25400"/></a:sp3d></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle></a:effectStyleLst><a:bgFillStyleLst/></a:fmtScheme></a:themeElements><a:objectDefaults/><a:extraClrSchemeLst/><a:custClrLst><a:custClr name="Brand"><a:srgbClr val="C00000"/></a:custClr></a:custClrLst><a:extLst><a:ext uri="{05A4C25C-085E-4340-85A3-A5531E510DB2}"><thm15:themeFamily xmlns:thm15="http://schemas.microsoft.com/office/thememl/2012/main" name="Harbour" id="{62F939B6-93AF-4DB8-9C6B-D6C7DFDC589F}" vid="{4A3C46E8-61CC-4603-A589-7422A47A8E4A}"/></a:ext></a:extLst></a:theme>"#;

/// The deck with its theme part replaced by `theme`.
fn with_theme(theme: &str) -> Vec<u8> {
    let pptx = craft_pptx::export(&deck(), &Plain).unwrap();
    common::rewrite(&pptx, |name, data| Some(if name == "ppt/theme/theme1.xml" { theme.as_bytes().to_vec() } else { data.to_vec() }), &[])
}

/// A theme written with a default namespace instead of the `a:` prefix: the parts kept as
/// written (custom colours, theme family id) stay in the DrawingML namespace on save.
#[test]
fn a_default_namespace_theme_keeps_its_kept_parts_in_the_drawingml_namespace() {
    let theme = PREFIXED_THEME.replace("<a:", "<").replace("</a:", "</").replace("xmlns:a=", "xmlns=");
    assert!(!theme.contains("a:"), "{theme}");
    let p = craft_pptx::import(&with_theme(&theme), &Plain).unwrap();
    assert_eq!(p.masters[0].theme.colors.get(SchemeSlot::Accent1), Rgba::rgb(0x12, 0x34, 0x56));
    let once = craft_pptx::export(&p, &Plain).unwrap();
    let xml = part(&once, "ppt/theme/theme1.xml");
    // The writer may add an `a:extLst` of its own to the colour scheme, so every one is checked.
    for local in ["objectDefaults", "custClrLst", "custClr", "extLst", "ext", "srgbClr"] {
        let ns = namespaces_of(&xml, local);
        assert!(!ns.is_empty() && ns.iter().all(|n| n == NS_A), "{local}: {ns:?}\n{xml}");
    }
    assert_eq!(namespaces_of(&xml, "themeFamily"), [NS_THM15], "{xml}");
    // The effect style's 3-D is kept as written too.
    assert_eq!(namespaces_of(&xml, "scene3d"), [NS_A], "{xml}");
    assert_eq!(namespaces_of(&xml, "sp3d"), [NS_A], "{xml}");
    // The second save writes the same kept parts.
    let kept = |x: &str| x[x.find("</a:themeElements>").expect("themeElements")..].to_string();
    let twice = craft_pptx::export(&craft_pptx::import(&once, &Plain).unwrap(), &Plain).unwrap();
    assert_eq!(kept(&part(&twice, "ppt/theme/theme1.xml")), kept(&xml));
}

/// The same theme with the `a:` prefix: the kept parts are written as before (each declaring
/// the `a:` it uses), with no default namespace added.
#[test]
fn a_prefixed_theme_keeps_its_kept_parts_unchanged() {
    let p = craft_pptx::import(&with_theme(PREFIXED_THEME), &Plain).unwrap();
    let xml = part(&craft_pptx::export(&p, &Plain).unwrap(), "ppt/theme/theme1.xml");
    assert!(!xml.contains(r#" xmlns=""#), "{xml}");
    let a = format!(r#"xmlns:a="{NS_A}""#);
    let kept = format!(
        r#"<a:objectDefaults {a}/><a:extraClrSchemeLst {a}/><a:custClrLst {a}><a:custClr name="Brand"><a:srgbClr val="C00000"/></a:custClr></a:custClrLst><a:extLst {a}><a:ext uri="{{05A4C25C-085E-4340-85A3-A5531E510DB2}}"><thm15:themeFamily xmlns:thm15="{NS_THM15}" name="Harbour" id="{{62F939B6-93AF-4DB8-9C6B-D6C7DFDC589F}}" vid="{{4A3C46E8-61CC-4603-A589-7422A47A8E4A}}"/></a:ext></a:extLst></a:theme>"#
    );
    assert!(xml.contains(&kept), "{xml}");
}

/// The deck with part `name` (root `root`) given a default PresentationML namespace and an
/// unprefixed extension list, saved again: the part as written.
fn default_namespace_extensions(name: &str, root: &str) -> String {
    let pptx = craft_pptx::export(&deck(), &Plain).unwrap();
    let ext = r#"<extLst><ext uri="{11111111-2222-3333-4444-555555555555}"><t:data xmlns:t="urn:test" v="1"/></ext></extLst>"#;
    let (open, close) = (format!("<{root} "), format!("</{root}>"));
    let doc = common::rewrite(
        &pptx,
        |n, data| {
            if n != name {
                return Some(data.to_vec());
            }
            let xml = String::from_utf8(data.to_vec()).unwrap();
            assert!(xml.contains(&open) && xml.contains(&close) && !xml.contains("extLst"), "{xml}");
            Some(xml.replacen(&open, &format!(r#"<{root} xmlns="{NS_P}" "#), 1).replace(&close, &format!("{ext}{close}")).into_bytes())
        },
        &[],
    );
    let p = craft_pptx::import(&doc, &Plain).unwrap();
    part(&craft_pptx::export(&p, &Plain).unwrap(), name)
}

/// The namespaces of the `ext` elements in `xml` other than DrawingML's `a:ext` (an extent).
fn extension_namespaces(xml: &str) -> Vec<String> {
    namespaces_of(xml, "ext").into_iter().filter(|n| n != NS_A).collect()
}

/// A slide written with a default PresentationML namespace: its kept extension list stays in
/// that namespace under the writer's `p:extLst`.
#[test]
fn a_default_namespace_slide_keeps_its_extensions_in_the_presentationml_namespace() {
    let xml = default_namespace_extensions("ppt/slides/slide1.xml", "p:sld");
    assert!(xml.contains("{11111111-2222-3333-4444-555555555555}"), "{xml}");
    assert_eq!(extension_namespaces(&xml), [NS_P], "{xml}");
    assert_eq!(namespaces_of(&xml, "data"), ["urn:test"], "{xml}");
}

/// The same for a layout and a master, whose kept extension list is written back through
/// `ext_children`.
#[test]
fn a_default_namespace_layout_and_master_keep_their_extensions_in_the_presentationml_namespace() {
    for (name, root) in [("ppt/slideLayouts/slideLayout1.xml", "p:sldLayout"), ("ppt/slideMasters/slideMaster1.xml", "p:sldMaster")] {
        let xml = default_namespace_extensions(name, root);
        assert!(xml.contains("{11111111-2222-3333-4444-555555555555}"), "{name}: {xml}");
        assert_eq!(extension_namespaces(&xml), [NS_P], "{name}: {xml}");
        assert_eq!(namespaces_of(&xml, "data"), ["urn:test"], "{name}: {xml}");
    }
}

/// A layout's and a master's transition and header and footer settings, which the model doesn't have, are written back
/// where the schema wants them, with the extensions after them, and a second save changes nothing.
#[test]
fn a_layout_and_a_master_keep_their_transition_and_header_footer_settings() {
    let p14 = "http://schemas.microsoft.com/office/powerpoint/2010/main";
    let mc = "http://schemas.openxmlformats.org/markup-compatibility/2006";
    let plain = r#"<p:transition spd="slow" advClick="0"><p:push dir="u"/></p:transition>"#.to_owned();
    let newer = format!(
        r#"<mc:AlternateContent xmlns:mc="{mc}"><mc:Choice xmlns:p14="{p14}" Requires="p14"><p:transition p14:dur="1200"><p14:ripple/></p:transition></mc:Choice><mc:Fallback><p:transition><p:fade/></p:transition></mc:Fallback></mc:AlternateContent>"#
    );
    let settings = r#"<p:hf hdr="0" dt="0""#;
    let exts = r#"<p:extLst><p:ext uri="{11111111-2222-3333-4444-555555555555}"/><p:ext uri="{66666666-2222-3333-4444-555555555555}"/></p:extLst>"#;
    let pptx = craft_pptx::export(&deck(), &Plain).unwrap();
    for (name, before, root) in [
        ("ppt/slideLayouts/slideLayout1.xml", "</p:clrMapOvr>", "</p:sldLayout>"),
        ("ppt/slideMasters/slideMaster1.xml", "</p:sldLayoutIdLst>", "</p:sldMaster>"),
    ] {
        for transition in [&plain, &newer] {
            let doc = common::rewrite(
                &pptx,
                |n, data| {
                    if n != name {
                        return Some(data.to_vec());
                    }
                    let xml = String::from_utf8(data.to_vec()).unwrap();
                    assert!(xml.contains(before) && !xml.contains("extLst"), "{xml}");
                    Some(xml.replace(before, &format!("{before}{transition}{settings}/>")).replace(root, &format!("{exts}{root}")).into_bytes())
                },
                &[],
            );
            let save = |bytes: &[u8]| craft_pptx::export(&craft_pptx::import(bytes, &Plain).unwrap(), &Plain).unwrap();
            let saved = save(&doc);
            let xml = part(&saved, name);
            let children: Vec<String> = craft_xml::Options::default()
                .strict()
                .parse(xml.as_bytes())
                .unwrap()
                .elements()
                .map(|e| e.local().to_owned())
                .filter(|n| !matches!(n.as_str(), "cSld" | "clrMap" | "clrMapOvr" | "sldLayoutIdLst" | "txStyles"))
                .collect();
            let wrapped = if transition == &plain { "transition" } else { "AlternateContent" };
            assert_eq!(children, [wrapped, "hf", "extLst"], "{name}: {xml}");
            assert!(xml.contains(settings) && xml.matches("<p:ext ").count() == 2, "{name}: {xml}");
            assert!(xml.find("<p:txStyles").is_none_or(|styles| xml.find("<p:hf").is_some_and(|hf| hf < styles)), "{name}: {xml}");
            if transition == &plain {
                assert!(xml.contains(r#"<p:transition spd="slow" advClick="0""#) && xml.contains(r#"<p:push dir="u"/>"#), "{name}: {xml}");
            } else {
                assert_eq!(namespaces_of(&xml, "ripple"), [p14], "{name}: {xml}");
                assert_eq!(namespaces_of(&xml, "fade"), [NS_P], "older readers get a plain transition: {name}: {xml}");
            }
            assert_eq!(part(&save(&saved), name), xml, "a second save changes nothing");
        }
    }
}

/// Kept layout transitions handle default namespaces, local `mc:Ignorable`, aliased prefixes, stop-sound actions in
/// the fallback, and transitions too deep to wrap without poisoning their owning layout.
#[test]
fn kept_layout_transitions_preserve_compatibility_and_survive_reopen() {
    let p14 = "http://schemas.microsoft.com/office/powerpoint/2010/main";
    let mc = "http://schemas.openxmlformats.org/markup-compatibility/2006";
    let layout = "ppt/slideLayouts/slideLayout1.xml";
    let pptx = craft_pptx::export(&deck(), &Plain).unwrap();
    let inject = |snippet: &str| {
        common::rewrite(
            &pptx,
            |n, data| {
                if n != layout {
                    return Some(data.to_vec());
                }
                let xml = String::from_utf8(data.to_vec()).unwrap();
                Some(xml.replace("</p:clrMapOvr>", &format!("</p:clrMapOvr>{snippet}")).into_bytes())
            },
            &[],
        )
    };
    let save = |bytes: &[u8]| craft_pptx::export(&craft_pptx::import(bytes, &Plain).unwrap(), &Plain).unwrap();

    // 1. Default-namespace effect, both with and without p14:dur, is wrapped and falls back to p:fade.
    for snippet in [
        format!(r#"<p:transition><ripple xmlns="{p14}"/></p:transition>"#),
        format!(r#"<p:transition xmlns:p14="{p14}" p14:dur="1200"><ripple xmlns="{p14}"/></p:transition>"#),
    ] {
        let saved = save(&inject(&snippet));
        let xml = part(&saved, layout);
        let root = craft_xml::Options::default().strict().parse(xml.as_bytes()).unwrap();
        let ac = root.child(craft_xml::Local("AlternateContent")).expect("default-ns effect must be wrapped");
        let choice = ac.child(craft_xml::Local("Choice")).unwrap();
        let fallback = ac.child(craft_xml::Local("Fallback")).unwrap();
        assert_eq!(choice.attr("Requires"), Some("p14"), "{xml}");
        assert_eq!(namespaces_of(&xml, "ripple"), [p14], "{xml}");
        assert!(fallback.find(craft_xml::Local("ripple")).is_none(), "fallback must not copy newer default-ns effect: {xml}");
        assert!(fallback.find(craft_xml::Local("fade")).is_some(), "fallback uses p:fade: {xml}");
        assert_eq!(part(&save(&saved), layout), xml, "reopen and second save keep default-ns effect");
    }

    // 2. Local mc:Ignorable="p14" does not put `mc` in Requires; reopen keeps the modern choice.
    let ignorable = format!(r#"<p:transition xmlns:mc="{mc}" mc:Ignorable="p14" xmlns:p14="{p14}" p14:dur="1200"><p14:ripple/></p:transition>"#);
    let saved = save(&inject(&ignorable));
    let xml = part(&saved, layout);
    let root = craft_xml::Options::default().strict().parse(xml.as_bytes()).unwrap();
    let choice = root.find(craft_xml::Local("Choice")).unwrap();
    assert_eq!(choice.attr("Requires"), Some("p14"), "mc must not be listed in Requires: {xml}");
    assert_eq!(part(&save(&saved), layout), xml, "reopen preserves choice when mc:Ignorable is present");

    // 3. Aliased p14 prefix gets canonical Requires="p14" so reopen keeps the modern transition instead of falling back.
    let aliased = format!(r#"<p:transition xmlns:ppt10="{p14}" ppt10:dur="1200"><ppt10:ripple/></p:transition>"#);
    let saved = save(&inject(&aliased));
    let xml = part(&saved, layout);
    let root = craft_xml::Options::default().strict().parse(xml.as_bytes()).unwrap();
    assert_eq!(root.find(craft_xml::Local("Choice")).and_then(|c| c.attr("Requires")), Some("p14"), "{xml}");
    assert_eq!(namespaces_of(&xml, "ripple"), [p14], "{xml}");
    assert_eq!(part(&save(&saved), layout), xml, "aliased p14 survives reopen without collapsing to fallback");

    // 4. Relationship-free stop-sound action (`p:sndAc/p:endSnd`) is kept in both Choice and Fallback.
    let stop_snd = format!(r#"<p:transition xmlns:p14="{p14}" p14:dur="1200"><p14:ripple/><p:sndAc><p:endSnd/></p:sndAc></p:transition>"#);
    let saved = save(&inject(&stop_snd));
    let xml = part(&saved, layout);
    let root = craft_xml::Options::default().strict().parse(xml.as_bytes()).unwrap();
    let choice = root.find(craft_xml::Local("Choice")).unwrap();
    let fallback = root.find(craft_xml::Local("Fallback")).unwrap();
    assert!(choice.find(craft_xml::Local("endSnd")).is_some(), "{xml}");
    assert!(fallback.find(craft_xml::Local("endSnd")).is_some(), "fallback must preserve endSnd: {xml}");
    assert_eq!(part(&save(&saved), layout), xml);

    // 5. An unknown default-namespace effect gets a synthesized prefix declared on Choice and falls back to p:fade.
    let unknown_default = r#"<p:transition><custom xmlns="urn:example:future"/></p:transition>"#;
    let saved = save(&inject(unknown_default));
    let xml = part(&saved, layout);
    let root = craft_xml::Options::default().strict().parse(xml.as_bytes()).unwrap();
    let choice = root.find(craft_xml::Local("Choice")).expect("unknown default-ns effect must be wrapped");
    let req = choice.attr("Requires").expect("Choice must declare Requires");
    assert_eq!(choice.attr(&format!("xmlns:{req}")), Some("urn:example:future"), "{xml}");
    let fallback = root.find(craft_xml::Local("Fallback")).unwrap();
    assert!(fallback.find(craft_xml::Local("custom")).is_none() && fallback.find(craft_xml::Local("fade")).is_some(), "{xml}");

    // 6. A modern transition nested right up to the parser depth limit (254 inside p:transition = 255 in layout) would
    // exceed MAX_DEPTH (256) if wrapped in AlternateContent/Choice (+2); export omits it so reopen keeps the layout.
    let open = "<p:extLst>".repeat(253);
    let close = "</p:extLst>".repeat(253);
    let deep = format!(r#"<p:transition xmlns:p14="{p14}" p14:dur="1200">{open}{close}</p:transition><p:hf hdr="0"/>"#);
    let saved = save(&inject(&deep));
    let xml = part(&saved, layout);
    let reopened = craft_pptx::import(&saved, &Plain).unwrap();
    assert!(
        reopened.masters[0].layouts[0].raw_ext.as_deref().is_some_and(|r| r.contains("hf")),
        "layout must be reopened with its sibling hf setting instead of discarded: {xml}"
    );
    assert!(!xml.contains("AlternateContent"), "too-deep transition is omitted rather than exceeding MAX_DEPTH: {xml}");

    // 7. An hf element whose namespace prefix is unbound is omitted rather than emitted as invalid XML.
    let mut bad = deck();
    Arc::make_mut(&mut bad.masters[0]).layouts[0].raw_ext = Some(r#"<x:hf hdr="0"/>"#.into());
    let exported = craft_pptx::export(&bad, &Plain).unwrap();
    let xml = part(&exported, layout);
    craft_xml::Options::default().strict().parse(xml.as_bytes()).unwrap();
    assert!(!xml.contains("x:hf"), "unbound hf must be omitted: {xml}");
}

/// The deck with `snippet` where its first layout's transition goes and `exts` as that layout's extension list.
fn with_layout_settings(snippet: &str, exts: &str) -> Vec<u8> {
    common::rewrite(
        &craft_pptx::export(&deck(), &Plain).unwrap(),
        |n, data| {
            if n != LAYOUT1 {
                return Some(data.to_vec());
            }
            let xml = String::from_utf8(data.to_vec()).unwrap();
            let xml = xml.replace("</p:clrMapOvr>", &format!("</p:clrMapOvr>{snippet}"));
            Some(xml.replace("</p:sldLayout>", &format!("{exts}</p:sldLayout>")).into_bytes())
        },
        &[],
    )
}

const LAYOUT1: &str = "ppt/slideLayouts/slideLayout1.xml";

/// Unknown names that a reader may skip, in an extension or listed in `mc:Ignorable`, don't cost a kept transition its
/// supported effect and duration on the second save.
#[test]
fn optional_unknown_content_does_not_cost_a_kept_transition_its_effect() {
    let p14 = "http://schemas.microsoft.com/office/powerpoint/2010/main";
    let mc = "http://schemas.openxmlformats.org/markup-compatibility/2006";
    let ext = r#"<p:extLst><p:ext uri="{1}"><f:opaque xmlns:f="urn:example:future" f:v="1"/></p:ext></p:extLst>"#;
    let save = |bytes: &[u8]| craft_pptx::export(&craft_pptx::import(bytes, &Plain).unwrap(), &Plain).unwrap();
    for (snippet, optional) in [
        (format!(r#"<p:transition xmlns:p14="{p14}" p14:dur="1200"><p14:ripple/>{ext}</p:transition>"#), "opaque"),
        (
            format!(
                r#"<p:transition xmlns:p14="{p14}" xmlns:mc="{mc}" xmlns:f="urn:example:future" mc:Ignorable="f" p14:dur="1200" f:note="1"><p14:ripple/></p:transition>"#
            ),
            "f:note",
        ),
    ] {
        let once = save(&with_layout_settings(&snippet, ""));
        let xml = part(&once, LAYOUT1);
        let root = craft_xml::Options::default().strict().parse(xml.as_bytes()).unwrap();
        assert_eq!(root.find(craft_xml::Local("Choice")).and_then(|c| c.attr("Requires")), Some("p14"), "{xml}");
        let twice = part(&save(&once), LAYOUT1);
        assert!(twice.contains(r#"p14:dur="1200""#) && twice.contains(optional), "{twice}");
        assert_eq!(namespaces_of(&twice, "ripple"), [p14], "{twice}");
        assert_eq!(twice, xml, "a second save changes nothing");
    }

    // What the plain transition of the fallback copies must not rely on the `mc:Ignorable` that stays in the choice.
    let ignored_in_effect = format!(
        r#"<p:transition xmlns:p14="{p14}" xmlns:mc="{mc}" xmlns:f="urn:example:future" mc:Ignorable="f" p14:dur="1200"><p:push f:note="1"/></p:transition>"#
    );
    let xml = part(&save(&with_layout_settings(&ignored_in_effect, "")), LAYOUT1);
    let root = craft_xml::Options::default().strict().parse(xml.as_bytes()).unwrap();
    let fallback = root.find(craft_xml::Local("Fallback")).unwrap();
    assert!(fallback.find(craft_xml::Local("push")).is_none() && fallback.find(craft_xml::Local("fade")).is_some(), "{xml}");

    // An extension alone needs no choice: any reader takes the plain transition.
    let xml = part(&save(&with_layout_settings(&format!("<p:transition><p:push/>{ext}</p:transition>"), "")), LAYOUT1);
    assert!(!xml.contains("AlternateContent") && xml.contains("opaque"), "{xml}");
}

/// A setting that can't be written back is left out alone: its relationship would name nothing in the new part, an
/// `mc:Ignorable` prefix would be undeclared, or it is past the parser's attribute limit. Its siblings are kept.
#[test]
fn a_setting_that_cannot_be_kept_does_not_cost_its_siblings() {
    let p14 = "http://schemas.microsoft.com/office/powerpoint/2010/main";
    let mc = "http://schemas.openxmlformats.org/markup-compatibility/2006";
    let ext = r#"<p:ext uri="{11111111-2222-3333-4444-555555555555}"/>"#;
    let (hf, push) = (r#"<p:hf hdr="0"/>"#, "<p:transition><p:push/></p:transition>");
    let sound = r#"<p:sndAc><p:stSnd><p:snd r:embed="rId77" name="a.wav"/></p:stSnd></p:sndAc>"#;
    for (raw, kept, dropped) in [
        (format!("<p:transition><p:push/>{sound}</p:transition>{hf}{ext}"), "<p:hf", "p:transition"),
        (format!(r#"<p:transition xmlns:p14="{p14}" p14:dur="1200"><p14:ripple/>{sound}</p:transition>{hf}{ext}"#), "<p:hf", "p:transition"),
        (format!(r#"{push}<p:hf hdr="0"><p:extLst><p:ext uri="{{2}}" r:id="rId77"/></p:extLst></p:hf>{ext}"#), "<p:push", "<p:hf"),
        (format!(r#"<p:transition xmlns:mc="{mc}" mc:Ignorable="p159"><p:push/></p:transition>{hf}{ext}"#), "<p:hf", "p:transition"),
    ] {
        let mut p = deck();
        let master = Arc::make_mut(&mut p.masters[0]);
        master.raw_ext = Some(raw.clone());
        master.layouts[0].raw_ext = Some(raw);
        let saved = craft_pptx::export(&p, &Plain).unwrap();
        for name in [LAYOUT1, "ppt/slideMasters/slideMaster1.xml"] {
            let xml = part(&saved, name);
            craft_xml::Options::default().strict().parse(xml.as_bytes()).unwrap();
            assert!(!xml.contains(dropped) && !xml.contains("rId77"), "{name}: {xml}");
            assert!(xml.contains(kept) && xml.contains("{11111111-"), "{name}: {xml}");
        }
    }

    // As many attributes as the parser takes, so the declaration of `p:` that keeping it adds is one too many.
    let attrs: String = (0..craft_xml::Limits::DEFAULT.max_attrs).map(|i| format!(r#" a{i}="""#)).collect();
    let full = with_layout_settings(&format!("<p:transition{attrs}/>{hf}"), &format!("<p:extLst>{ext}</p:extLst>"));
    let xml = part(&craft_pptx::export(&craft_pptx::import(&full, &Plain).unwrap(), &Plain).unwrap(), LAYOUT1);
    assert!(!xml.contains("p:transition") && xml.contains("<p:hf") && xml.contains("{11111111-"), "{xml}");
}

#[test]
fn templates_and_shows_differ_in_the_main_content_type() {
    let p = deck();
    for (ext, ct) in [("potx", "template.main+xml"), ("ppsx", "slideshow.main+xml"), ("pptx", "presentation.main+xml")] {
        let bytes = craft_pptx::export_as(&p, &Plain, ext).unwrap();
        assert!(part(&bytes, "[Content_Types].xml").contains(ct), "{ext}");
        assert_eq!(craft_pptx::import(&bytes, &Plain).unwrap().slides.len(), 1);
    }
}

/// A shadow with every field set, for effect lists.
fn shadow() -> craft_pptx::style::Shadow {
    craft_pptx::style::Shadow {
        color: ColorRef::rgb(Rgba::rgb(0, 0, 0)),
        blur: 3.0,
        dist: 2.0,
        dir: 45.0,
        inner: false,
        sx: 1.0,
        sy: 1.0,
        kx: 0.0,
        ky: 0.0,
        align: "b".into(),
        rotate_with_shape: false,
    }
}

/// Text whose list style gives it a shadow and a glow, in runs `(text, props)`, saved and
/// reopened. Returns each reopened run's props as the text resolves them (inherited from the list
/// style), with the slide XML.
fn styled_runs_round_trip(runs: &[(&str, RunProps)]) -> (Vec<RunProps>, String) {
    let mut p = deck();
    let glow = craft_pptx::style::Glow { color: ColorRef::rgb(Rgba::rgb(255, 0, 0)), radius: 5.0 };
    let mut text = TextBody::default();
    text.list_style.set(0, LevelStyle { run: RunProps { shadow: Some(shadow()), glow: Some(glow), ..Default::default() }, ..Default::default() });
    text.paragraphs.push(Paragraph { runs: runs.iter().map(|(t, props)| Run::with(*t, props.clone())).collect(), ..Default::default() });
    add(&mut p, Shape { name: "Styled".into(), xfrm: Some(Xfrm::new(10.0, 10.0, 200.0, 50.0)), text: Some(text), ..Default::default() });
    let bytes = craft_pptx::export(&p, &Plain).unwrap();
    let xml = part(&bytes, "ppt/slides/slide1.xml");
    let q = craft_pptx::import(&bytes, &Plain).unwrap();
    let text = q.slides[0].shapes.iter().find(|s| s.name == "Styled").and_then(|s| s.text.as_ref()).expect("text");
    let level = &text.list_style.level(0).expect("list style level 1").run;
    assert!(level.shadow.is_some() && level.glow.is_some(), "the list style keeps its effects");
    let resolved = text.paragraphs[0]
        .runs
        .iter()
        .map(|r| {
            let mut props = r.props.clone();
            props.inherit(level);
            props
        })
        .collect();
    (resolved, xml)
}

/// A shadow turned off on text that inherits one is saved as the run's empty `a:effectLst` and
/// stays off when the file is reopened; a run next to it still inherits the shadow.
#[test]
fn a_turned_off_inherited_shadow_stays_off_after_saving_and_reopening() {
    let off = RunProps { own_effects: Some(true), ..Default::default() };
    let (runs, xml) = styled_runs_round_trip(&[("No shadow", off), ("Inherited", RunProps::default())]);
    assert!(xml.contains("<a:effectLst/>") || xml.contains("<a:effectLst></a:effectLst>"), "{xml}");
    assert_eq!(runs[0].own_effects, Some(true));
    assert!(runs[0].shadow.is_none() && runs[0].glow.is_none(), "{:?}", runs[0]);
    assert!(runs[1].shadow.is_some() && runs[1].glow.is_some(), "{:?}", runs[1]);
}

/// A run's effect list with effects in it replaces the inherited list too: a run that kept its
/// glow but turned the shadow off does not get the shadow back, and one that set its own shadow
/// does not get the list style's glow.
#[test]
fn a_run_effect_list_with_effects_still_replaces_the_inherited_one() {
    let glow = craft_pptx::style::Glow { color: ColorRef::rgb(Rgba::rgb(0, 0, 255)), radius: 7.0 };
    let glowing = RunProps { glow: Some(glow.clone()), own_effects: Some(true), ..Default::default() };
    let shadowed = RunProps { shadow: Some(shadow()), own_effects: Some(true), ..Default::default() };
    let (runs, _) = styled_runs_round_trip(&[("Glow only", glowing), ("Shadow only", shadowed)]);
    assert_eq!(runs[0].glow, Some(glow), "{:?}", runs[0]);
    assert!(runs[0].shadow.is_none(), "{:?}", runs[0]);
    assert!(runs[1].shadow.is_some() && runs[1].glow.is_none(), "{:?}", runs[1]);
}

/// A link to a place given only as a fragment (`Target="#_ftn1"`, internal) is saved as that
/// fragment, still internal, not as an external link to the slide's folder; a web link stays
/// external (storytold/deckcraft#2362).
#[test]
fn a_link_to_a_bare_fragment_stays_an_internal_fragment_and_a_web_link_stays_external() {
    use craft_pptx::text::{Action, Hyperlink};
    let link = |url: &str| Hyperlink {
        action: Action::Url { url: url.into() },
        tooltip: String::new(),
        highlight_click: false,
        sound: None,
        stop_sound: false,
        zoom_return: None,
    };
    let mut text = TextBody::from_text("Note");
    text.paragraphs[0].runs[0].props.link = Some(link("https://example.org/stand-in"));
    let mut web = craft_pptx::Run::new(" web");
    web.props.link = Some(link("https://example.com/"));
    text.paragraphs[0].runs.push(web);
    let mut p = deck();
    add(&mut p, Shape { name: "Box".into(), xfrm: Some(Xfrm::new(0.0, 0.0, 200.0, 50.0)), text: Some(text), ..Default::default() });
    let rels_name = "ppt/slides/_rels/slide1.xml.rels";
    let stand_in = r#"Target="https://example.org/stand-in" TargetMode="External""#;
    let written = craft_pptx::export(&p, &Plain).unwrap();
    assert!(part(&written, rels_name).contains(stand_in));
    let fragment = common::rewrite(
        &written,
        |name, data| {
            Some(if name == rels_name { part(&written, name).replace(stand_in, r##"Target="#_ftn1""##).into_bytes() } else { data.to_vec() })
        },
        &[],
    );

    let saved = craft_pptx::export(&craft_pptx::import(&fragment, &Plain).unwrap(), &Plain).unwrap();
    let rels = craft_opc::Rels::parse(&bytes_of(&saved, rels_name), "ppt/slides/slide1.xml");
    let links: Vec<_> = rels.all("hyperlink").map(|r| (r.target_raw.as_str(), r.external)).collect();
    assert!(links.contains(&("#_ftn1", false)), "{links:?}");
    assert!(links.contains(&("https://example.com/", true)), "{links:?}");
}
