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

const NS_A16: &str = "http://schemas.microsoft.com/office/drawing/2014/main";
const NS_P14: &str = "http://schemas.microsoft.com/office/powerpoint/2010/main";
const URI_A16_CREATION_ID: &str = "{FF2B5EF4-FFF2-40B4-BE49-F238E27FC236}";
const URI_P14_CREATION_ID: &str = "{BB962C8B-B14F-4D97-AF65-F5344CB8AC3E}";

fn a16_ext(guid: &str) -> String {
    format!(r#"<a:extLst><a:ext uri="{URI_A16_CREATION_ID}"><a16:creationId xmlns:a16="{NS_A16}" id="{guid}"/></a:ext></a:extLst>"#)
}

fn p14_ext(val: &str) -> String {
    format!(r#"<p:extLst><p:ext uri="{URI_P14_CREATION_ID}"><p14:creationId xmlns:p14="{NS_P14}" val="{val}"/></p:ext></p:extLst>"#)
}

/// Every `creationId` value on `el` or its descendants in `ns`, read through strict XML parsing.
fn creation_ids(xml: &str, ns: &str, attr: &str) -> Vec<String> {
    fn rec(e: &craft_xml::El, scope: &mut Vec<(String, String)>, ns: &str, attr: &str, out: &mut Vec<String>) {
        let n = scope.len();
        for (k, v) in &e.attrs {
            if let Some(p) = k.strip_prefix("xmlns:") {
                scope.push((p.to_string(), v.clone()));
            } else if k == "xmlns" {
                scope.push((String::new(), v.clone()));
            }
        }
        if e.local() == "creationId" {
            let prefix = e.name.split_once(':').map_or("", |(p, _)| p);
            let uri = scope.iter().rev().find(|(p, _)| p == prefix).map(|(_, u)| u.as_str()).unwrap_or("");
            if uri == ns
                && let Some(v) = e.attr_local(attr)
            {
                out.push(v.to_string());
            }
        }
        for c in e.elements() {
            rec(c, scope, ns, attr, out);
        }
        scope.truncate(n);
    }
    let root = craft_xml::Options::default().strict().parse(xml.as_bytes()).unwrap();
    let mut out = vec![];
    rec(&root, &mut vec![], ns, attr, &mut out);
    out
}

/// PowerPoint-authored slide, layout and master creation ids (`p14:creationId` on `p:cSld/p:extLst`
/// and `a16:creationId` on `p:spTree`'s root group and every shape kind's `p:cNvPr/a:extLst`)
/// survive repeated import/export round trips without unbound prefixes or duplication.
#[test]
fn slide_creation_ids_survive_repeated_saves() {
    let mut p = deck();
    let png = p.add_media("dot.png", "image/png", b"\x89PNG not really".to_vec()).unwrap();
    let box_id = add(
        &mut p,
        Shape { name: "Box".into(), xfrm: Some(Xfrm::new(10.0, 20.0, 120.0, 60.0)), text: Some(TextBody::from_text("Hi")), ..Default::default() },
    );
    let pic_id = add(
        &mut p,
        Shape {
            name: "Picture".into(),
            xfrm: Some(Xfrm::new(150.0, 20.0, 50.0, 50.0)),
            kind: ShapeKind::Picture { fill: craft_pptx::style::PictureFill { media: png, ..Default::default() } },
            ..Default::default()
        },
    );
    add(&mut p, Shape { name: "Line".into(), kind: ShapeKind::Connector { start: Some((box_id, 1)), end: Some((pic_id, 3)) }, ..Default::default() });
    let mut tbl = Table::new(1, 2, 160.0, 30.0);
    tbl.rows[0].cells[0] = Cell::new("A1");
    add(&mut p, Shape { name: "Table".into(), xfrm: Some(Xfrm::new(10.0, 100.0, 160.0, 30.0)), kind: ShapeKind::Table(tbl), ..Default::default() });
    let child_id = ShapeId(p.alloc_id().unwrap());
    let child = Shape { id: child_id, name: "Inner".into(), xfrm: Some(Xfrm::new(200.0, 100.0, 40.0, 40.0)), ..Default::default() };
    add(
        &mut p,
        Shape {
            name: "Group".into(),
            xfrm: Some(Xfrm::new(200.0, 100.0, 80.0, 80.0)),
            kind: ShapeKind::Group { children: vec![child], child: Xfrm::new(200.0, 100.0, 80.0, 80.0) },
            ..Default::default()
        },
    );

    let baseline = craft_pptx::export(&p, &Plain).unwrap();
    let baseline_slide = part(&baseline, "ppt/slides/slide1.xml");
    assert!(creation_ids(&baseline_slide, NS_A16, "id").is_empty(), "new deck invents no a16:creationId");
    assert!(creation_ids(&baseline_slide, NS_P14, "val").is_empty(), "new deck invents no p14:creationId");

    let guids = [
        ("name=\"\"", "{00000001-1111-2222-3333-444444444444}"),
        ("name=\"Box\"", "{00000002-1111-2222-3333-444444444444}"),
        ("name=\"Picture\"", "{00000003-1111-2222-3333-444444444444}"),
        ("name=\"Line\"", "{00000004-1111-2222-3333-444444444444}"),
        ("name=\"Table\"", "{00000005-1111-2222-3333-444444444444}"),
        ("name=\"Group\"", "{00000006-1111-2222-3333-444444444444}"),
        ("name=\"Inner\"", "{00000007-1111-2222-3333-444444444444}"),
    ];
    let authored = common::rewrite(
        &baseline,
        |name, data| {
            let mut xml = String::from_utf8(data.to_vec()).unwrap_or_default();
            match name {
                "ppt/slides/slide1.xml" => {
                    for (needle, guid) in guids {
                        let empty = format!("{needle}/>");
                        assert!(xml.contains(&empty), "missing {empty} in {xml}");
                        xml = xml.replacen(&empty, &format!("{needle}>{}</p:cNvPr>", a16_ext(guid)), 1);
                    }
                    xml = xml.replacen("</p:cSld>", &format!("{}</p:cSld>", p14_ext("3918526992")), 1);
                    Some(xml.into_bytes())
                }
                "ppt/slideLayouts/slideLayout1.xml" => {
                    xml = xml.replacen(
                        r#"id="1" name=""/>"#,
                        &format!(r#"id="1" name="">{}</p:cNvPr>"#, a16_ext("{AAAAAAAA-0000-0000-0000-000000000001}")),
                        1,
                    );
                    xml = xml.replacen("</p:cSld>", &format!("{}</p:cSld>", p14_ext("100000001")), 1);
                    Some(xml.into_bytes())
                }
                "ppt/slideMasters/slideMaster1.xml" => {
                    xml = xml.replacen(
                        r#"id="1" name=""/>"#,
                        &format!(r#"id="1" name="">{}</p:cNvPr>"#, a16_ext("{BBBBBBBB-0000-0000-0000-000000000002}")),
                        1,
                    );
                    xml = xml.replacen("</p:cSld>", &format!("{}</p:cSld>", p14_ext("200000002")), 1);
                    Some(xml.into_bytes())
                }
                _ => Some(data.to_vec()),
            }
        },
        &[],
    );

    let first = craft_pptx::export(&craft_pptx::import(&authored, &Plain).unwrap(), &Plain).unwrap();
    let second = craft_pptx::export(&craft_pptx::import(&first, &Plain).unwrap(), &Plain).unwrap();

    for (round, pkg) in [("first", &first), ("second", &second)] {
        for part_name in ["ppt/slides/slide1.xml", "ppt/slideLayouts/slideLayout1.xml", "ppt/slideMasters/slideMaster1.xml"] {
            let xml = part(pkg, part_name);
            common::assert_prefixes_bound(part_name, xml.as_bytes());
        }
        let slide = part(pkg, "ppt/slides/slide1.xml");
        let want_guids: Vec<String> = guids.iter().map(|(_, g)| (*g).to_string()).collect();
        assert_eq!(creation_ids(&slide, NS_A16, "id"), want_guids, "{round} slide a16:creationId: {slide}");
        assert_eq!(creation_ids(&slide, NS_P14, "val"), vec!["3918526992"], "{round} slide p14:creationId: {slide}");
        // Verify p14:creationId stays inside p:cSld (before </p:cSld>), not hoisted out.
        let csld_end = slide.find("</p:cSld>").unwrap();
        let p14_pos = slide.find("3918526992").unwrap();
        assert!(p14_pos < csld_end, "{round} p14:creationId left p:cSld: {slide}");

        let layout = part(pkg, "ppt/slideLayouts/slideLayout1.xml");
        assert_eq!(creation_ids(&layout, NS_A16, "id"), vec!["{AAAAAAAA-0000-0000-0000-000000000001}"], "{round} layout: {layout}");
        assert_eq!(creation_ids(&layout, NS_P14, "val"), vec!["100000001"], "{round} layout: {layout}");

        let master = part(pkg, "ppt/slideMasters/slideMaster1.xml");
        assert_eq!(creation_ids(&master, NS_A16, "id"), vec!["{BBBBBBBB-0000-0000-0000-000000000002}"], "{round} master: {master}");
        assert_eq!(creation_ids(&master, NS_P14, "val"), vec!["200000002"], "{round} master: {master}");
    }
}

/// A decorative shape carrying `a16:creationId` keeps both extensions in one `a:extLst`; turning
/// `decorative` off removes only the decorative flag and leaves `a16:creationId` intact.
#[test]
fn decorative_shape_keeps_creation_id_without_duplicating_ext_list() {
    let mut p = deck();
    add(&mut p, Shape { name: "Deco".into(), xfrm: Some(Xfrm::new(10.0, 10.0, 80.0, 40.0)), decorative: true, ..Default::default() });
    let bytes = craft_pptx::export(&p, &Plain).unwrap();
    let guid = "{DEADBEEF-1234-5678-9ABC-DEF012345678}";
    let with_id = common::rewrite(
        &bytes,
        |name, data| {
            if name != "ppt/slides/slide1.xml" {
                return Some(data.to_vec());
            }
            let xml = String::from_utf8(data.to_vec()).unwrap();
            let inject = format!(r#"<a:extLst><a:ext uri="{URI_A16_CREATION_ID}"><a16:creationId xmlns:a16="{NS_A16}" id="{guid}"/></a:ext>"#);
            assert!(xml.contains("<a:extLst>"), "{xml}");
            Some(xml.replacen("<a:extLst>", &inject, 1).into_bytes())
        },
        &[],
    );

    let mut q = craft_pptx::import(&with_id, &Plain).unwrap();
    let sh = q.slides[0].shapes.iter().find(|s| s.name == "Deco").unwrap();
    assert!(sh.decorative);
    let saved = craft_pptx::export(&q, &Plain).unwrap();
    let xml = part(&saved, "ppt/slides/slide1.xml");
    common::assert_prefixes_bound("slide1.xml", xml.as_bytes());
    assert_eq!(creation_ids(&xml, NS_A16, "id"), vec![guid], "{xml}");
    assert_eq!(xml.matches("<a:extLst>").count(), 1, "one a:extLst on the shape: {xml}");
    assert_eq!(xml.matches("adec:decorative").count(), 1, "one decorative flag: {xml}");

    // Turning decorative off drops adec:decorative while keeping a16:creationId.
    Arc::make_mut(&mut q.slides[0]).shapes.iter_mut().find(|s| s.name == "Deco").unwrap().decorative = false;
    let toggled = craft_pptx::export(&q, &Plain).unwrap();
    let xml_off = part(&toggled, "ppt/slides/slide1.xml");
    common::assert_prefixes_bound("slide1.xml", xml_off.as_bytes());
    assert_eq!(creation_ids(&xml_off, NS_A16, "id"), vec![guid], "{xml_off}");
    assert!(!xml_off.contains("adec:decorative"), "decorative flag removed: {xml_off}");
}

/// A slide with modern comments keeps sibling non-rel extensions in `p:sld/p:extLst` and its
/// `p:cSld` creation id, while still stripping foreign extensions with relationship references.
#[test]
fn slide_with_comments_keeps_sibling_extensions_and_strips_foreign_rel_exts() {
    let mut p = deck();
    Arc::make_mut(&mut p.slides[0]).comments.push(craft_pptx::Comment {
        author: "Alice".into(),
        initials: "A".into(),
        text: "Check".into(),
        date: "2026-01-01T00:00:00Z".into(),
        ..Default::default()
    });
    let bytes = craft_pptx::export(&p, &Plain).unwrap();
    let mutated = common::rewrite(
        &bytes,
        |name, data| {
            if name != "ppt/slides/slide1.xml" {
                return Some(data.to_vec());
            }
            let xml = String::from_utf8(data.to_vec()).unwrap();
            let extra = concat!(
                r#"<p:ext uri="{11111111-1111-1111-1111-111111111111}"><t:keep xmlns:t="urn:keep" ok="1"/></p:ext>"#,
                r#"<p:ext uri="{22222222-2222-2222-2222-222222222222}"><t:drop xmlns:t="urn:drop" r:id="rId99"/></p:ext>"#,
            );
            let xml = xml.replacen("</p:extLst></p:sld>", &format!("{extra}</p:extLst></p:sld>"), 1);
            let xml = xml.replacen("</p:cSld>", &format!("{}</p:cSld>", p14_ext("424242")), 1);
            Some(xml.into_bytes())
        },
        &[],
    );

    let q = craft_pptx::import(&mutated, &Plain).unwrap();
    assert_eq!(q.slides[0].comments.len(), 1);
    let saved = craft_pptx::export(&q, &Plain).unwrap();
    let xml = part(&saved, "ppt/slides/slide1.xml");
    common::assert_prefixes_bound("slide1.xml", xml.as_bytes());
    assert!(xml.contains("p188:commentRel"), "comment anchor kept: {xml}");
    assert!(xml.contains("{11111111-1111-1111-1111-111111111111}"), "sibling non-rel ext kept: {xml}");
    assert!(!xml.contains("{22222222-2222-2222-2222-222222222222}"), "rel-bearing foreign ext stripped: {xml}");
    assert_eq!(creation_ids(&xml, NS_P14, "val"), vec!["424242"], "cSld creationId kept: {xml}");
}

/// Root-declared `xmlns:a16`/`xmlns:p14` and default PresentationML namespaces keep their bindings
/// on round trip, and non-XML `Slide::raw_ext` markers stay harmless.
#[test]
fn root_declared_and_default_namespace_creation_ids_stay_bound() {
    let mut p = deck();
    add(&mut p, Shape { name: "Note".into(), xfrm: Some(Xfrm::new(10.0, 10.0, 80.0, 40.0)), ..Default::default() });
    let bytes = craft_pptx::export(&p, &Plain).unwrap();
    let guid = "{CAFEBABE-0000-1111-2222-333344445555}";
    let doc = common::rewrite(
        &bytes,
        |name, data| {
            if name != "ppt/slides/slide1.xml" {
                return Some(data.to_vec());
            }
            let xml = String::from_utf8(data.to_vec()).unwrap();
            let xml = xml.replacen("<p:sld ", &format!(r#"<p:sld xmlns="{NS_P}" xmlns:a16="{NS_A16}" xmlns:p14="{NS_P14}" "#), 1);
            let xml = xml.replacen(
                r#"name="Note"/>"#,
                &format!(r#"name="Note"><a:extLst><a:ext uri="{URI_A16_CREATION_ID}"><a16:creationId id="{guid}"/></a:ext></a:extLst></p:cNvPr>"#),
                1,
            );
            let xml = xml.replacen(
                "</p:cSld>",
                &format!(r#"<extLst><ext uri="{URI_P14_CREATION_ID}"><p14:creationId val="777888"/></ext></extLst></p:cSld>"#),
                1,
            );
            Some(xml.into_bytes())
        },
        &[],
    );

    let saved = craft_pptx::export(&craft_pptx::import(&doc, &Plain).unwrap(), &Plain).unwrap();
    let xml = part(&saved, "ppt/slides/slide1.xml");
    common::assert_prefixes_bound("slide1.xml", xml.as_bytes());
    assert_eq!(creation_ids(&xml, NS_A16, "id"), vec![guid], "{xml}");
    assert_eq!(creation_ids(&xml, NS_P14, "val"), vec!["777888"], "{xml}");
    assert_eq!(extension_namespaces(&xml), [NS_P], "{xml}");

    // Non-XML markers in Slide::raw_ext remain harmless.
    let mut marker_deck = deck();
    Arc::make_mut(&mut marker_deck.slides[0]).raw_ext = Some("deckcraft-album:gray=1".into());
    let marker_bytes = craft_pptx::export(&marker_deck, &Plain).unwrap();
    let marker_xml = part(&marker_bytes, "ppt/slides/slide1.xml");
    common::assert_prefixes_bound("slide1.xml", marker_xml.as_bytes());
    assert!(!marker_xml.contains("extLst"), "{marker_xml}");
}

/// Inner default namespaces on `p:cSld/p:extLst` and clashing inner prefixes on sibling shape
/// extension lists keep each element's exact effective ancestor namespace binding.
#[test]
fn inner_default_namespace_and_clashing_prefixes_keep_effective_scope() {
    let mut p = deck();
    add(&mut p, Shape { name: "First".into(), xfrm: Some(Xfrm::new(10.0, 10.0, 60.0, 40.0)), ..Default::default() });
    add(&mut p, Shape { name: "Second".into(), xfrm: Some(Xfrm::new(90.0, 10.0, 60.0, 40.0)), ..Default::default() });
    let bytes = craft_pptx::export(&p, &Plain).unwrap();
    let doc = common::rewrite(
        &bytes,
        |name, data| {
            if name != "ppt/slides/slide1.xml" {
                return Some(data.to_vec());
            }
            let xml = String::from_utf8(data.to_vec()).unwrap();
            let xml = xml.replacen(
                r#"name="First"/>"#,
                r#"name="First"><a:extLst xmlns:x="urn:one"><a:ext uri="{11111111-AAAA-BBBB-CCCC-000000000001}"><x:tag v="1"/></a:ext></a:extLst></p:cNvPr>"#,
                1,
            );
            let xml = xml.replacen(
                r#"name="Second"/>"#,
                r#"name="Second"><a:extLst xmlns:x="urn:two"><a:ext uri="{22222222-AAAA-BBBB-CCCC-000000000002}"><x:tag v="2"/></a:ext></a:extLst></p:cNvPr>"#,
                1,
            );
            let xml = xml.replacen(
                "</p:cSld>",
                &format!(r#"<p:extLst xmlns="{NS_P}"><ext uri="{URI_P14_CREATION_ID}"><p14:creationId xmlns:p14="{NS_P14}" val="999111"/></ext></p:extLst></p:cSld>"#),
                1,
            );
            Some(xml.into_bytes())
        },
        &[],
    );

    let saved = craft_pptx::export(&craft_pptx::import(&doc, &Plain).unwrap(), &Plain).unwrap();
    let xml = part(&saved, "ppt/slides/slide1.xml");
    common::assert_prefixes_bound("slide1.xml", xml.as_bytes());
    assert_eq!(creation_ids(&xml, NS_P14, "val"), vec!["999111"], "{xml}");
    assert_eq!(extension_namespaces(&xml), [NS_P], "inner default xmlns on p:extLst stays in NS_P: {xml}");
    assert_eq!(namespaces_of(&xml, "tag"), ["urn:one", "urn:two"], "clashing inner prefixes keep their own scope: {xml}");
}
