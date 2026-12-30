//! OpenDocument (.odp) import: a hand-built package becomes slides with text, shapes, a
//! picture, rotation and speaker notes.

use std::io::{Cursor, Write};

use craft_pptx::{Fill, ShapeKind};
use zip::write::SimpleFileOptions;

use craft_odp::{Kind, LOW_LIMIT};

use crate::common::{export_odp, export_odp_as, export_odp_report, import, import_all, import_low, import_report, new_deck, new_slide};

const PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01,
    0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0,
    0x1f, 0x00, 0x05, 0x00, 0x01, 0xff, 0x89, 0x99, 0x3d, 0x1d, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

const NS: &str = r##"xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" xmlns:presentation="urn:oasis:names:tc:opendocument:xmlns:presentation:1.0" xmlns:xlink="http://www.w3.org/1999/xlink" xmlns:smil="urn:oasis:names:tc:opendocument:xmlns:smil-compatible:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0""##;

fn odp() -> Vec<u8> {
    let styles = format!(
        r##"<?xml version="1.0"?><office:document-styles {NS}><office:styles><draw:gradient draw:name="G1" draw:style="linear" draw:start-color="#000000" draw:end-color="#ffffff" draw:angle="0" draw:border="0%"/><draw:gradient draw:name="G2" draw:style="radial" draw:cx="50%" draw:cy="50%" draw:start-color="#000000" draw:end-color="#ffffff" draw:border="0%"/><draw:fill-image draw:name="Img1" xlink:href="Pictures/a.png"/></office:styles><office:automatic-styles><style:page-layout style:name="PM1"><style:page-layout-properties fo:page-width="28cm" fo:page-height="15.75cm"/></style:page-layout><style:style style:name="Mdp1" style:family="drawing-page"><style:drawing-page-properties draw:fill="solid" draw:fill-color="#003366"/></style:style><style:style style:name="gr1" style:family="graphic"><style:graphic-properties draw:fill="solid" draw:fill-color="#ffcc00"/></style:style></office:automatic-styles><office:master-styles><style:master-page style:name="Dark" style:display-name="Dark Blue" draw:style-name="Mdp1"><draw:rect draw:style-name="gr1" svg:x="0cm" svg:y="15cm" svg:width="28cm" svg:height="0.75cm"/><draw:frame presentation:class="title" presentation:placeholder="true" svg:x="1cm" svg:y="1cm" svg:width="20cm" svg:height="3cm"/><draw:frame presentation:class="page-number" svg:x="24cm" svg:y="14cm" svg:width="3cm" svg:height="1cm"><draw:text-box><text:p><text:page-number>&lt;number&gt;</text:page-number></text:p></draw:text-box></draw:frame><draw:frame presentation:class="footer" svg:x="10cm" svg:y="14cm" svg:width="8cm" svg:height="1cm"><draw:text-box><text:p><presentation:footer/></text:p></draw:text-box></draw:frame></style:master-page></office:master-styles></office:document-styles>"##
    );
    let content = format!(
        r##"<?xml version="1.0"?><office:document-content {NS}><office:automatic-styles>
<style:style style:name="gr1" style:family="graphic"><style:graphic-properties draw:fill="solid" draw:fill-color="#ff0000" draw:stroke="none"/></style:style>
<style:style style:name="dp2" style:family="drawing-page"><style:drawing-page-properties draw:fill="gradient" draw:fill-gradient-name="G1" presentation:transition-type="automatic" presentation:duration="PT3S" smil:type="pushWipe" smil:subtype="fromRight" presentation:transition-speed="slow"/></style:style>
<style:style style:name="dp3" style:family="drawing-page"><style:drawing-page-properties draw:fill="bitmap" draw:fill-image-name="Img1" style:repeat="stretch" smil:type="fade" smil:subtype="crossfade"/></style:style>
<style:style style:name="gr2" style:family="graphic"><style:graphic-properties draw:fill="gradient" draw:fill-gradient-name="G2"/></style:style>
<style:style style:name="co1" style:family="table-column"><style:table-column-properties style:column-width="4cm"/></style:style>
<style:style style:name="ce1" style:family="table-cell"><style:graphic-properties draw:fill="solid" draw:fill-color="#cccccc"/></style:style>
<style:style style:name="T1" style:family="text"><style:text-properties fo:font-weight="bold"/></style:style>
</office:automatic-styles><office:body><office:presentation>
<presentation:footer-decl presentation:name="ftr1">Plugfest notes</presentation:footer-decl>
<draw:page draw:name="One" draw:master-page-name="Dark" presentation:use-footer-name="ftr1">
<draw:frame svg:x="1cm" svg:y="10cm" svg:width="12cm" svg:height="3cm"><table:table><table:table-column table:style-name="co1" table:number-columns-repeated="3"/><table:table-row><table:table-cell table:style-name="ce1" table:number-columns-spanned="2"><text:p>Wide</text:p></table:table-cell><table:covered-table-cell/><table:table-cell table:number-rows-spanned="2"><text:p>Tall</text:p></table:table-cell></table:table-row><table:table-row><table:table-cell><text:p>a</text:p></table:table-cell><table:table-cell><text:p>b</text:p></table:table-cell><table:covered-table-cell/></table:table-row></table:table></draw:frame>
<draw:frame presentation:class="title" svg:x="1cm" svg:y="1cm" svg:width="20cm" svg:height="3cm"><draw:text-box><text:p>Hello <text:span text:style-name="T1">ODP</text:span></text:p></draw:text-box></draw:frame>
<draw:custom-shape draw:style-name="gr1" svg:width="4cm" svg:height="2cm" draw:transform="rotate (1.5707963267949) translate (5cm 8cm)"><draw:enhanced-geometry draw:type="ellipse"/></draw:custom-shape>
<draw:frame svg:x="10cm" svg:y="5cm" svg:width="2cm" svg:height="2cm"><draw:image xlink:href="Pictures/a.png"/></draw:frame>
<presentation:notes><draw:frame presentation:class="notes" svg:x="1cm" svg:y="1cm" svg:width="10cm" svg:height="5cm"><draw:text-box><text:p>Speak up</text:p></draw:text-box></draw:frame></presentation:notes>
</draw:page>
<draw:page draw:name="Two" draw:style-name="dp2"><draw:rect draw:style-name="gr2" svg:x="1cm" svg:y="1cm" svg:width="4cm" svg:height="4cm"/></draw:page>
<draw:page draw:name="Three" draw:style-name="dp3"/>
</office:presentation></office:body></office:document-content>"##
    );
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, data) in [
        ("mimetype", b"application/vnd.oasis.opendocument.presentation".as_slice()),
        ("styles.xml", styles.as_bytes()),
        ("content.xml", content.as_bytes()),
        ("Pictures/a.png", PNG),
    ] {
        z.start_file(name, stored).expect("start");
        z.write_all(data).expect("write");
    }
    z.finish().expect("finish").into_inner()
}

fn imported() -> craft_pptx::Presentation {
    import(&odp()).expect("import")
}

#[test]
fn imports_odp() {
    let bytes = odp();
    assert!(craft_odp::sniff(&bytes));
    assert!(!craft_odp::sniff(b"PK\x03\x04 not odp"));
    let p = import(&bytes).expect("import");
    assert_eq!(p.slides.len(), 3);
    assert!((p.slide_size.width / p.slide_size.height - 28.0 / 15.75).abs() < 1e-3);
    let s = &p.slides[0];
    let title = s.shapes.iter().find_map(|sh| sh.text.as_ref()).expect("text");
    assert_eq!(title.text(), "Hello ODP");
    let shape = s.shapes.iter().find(|sh| matches!(sh.fill, Some(Fill::Solid { .. }))).expect("filled shape");
    let x = shape.xfrm.expect("xfrm");
    assert!((x.rot - 270.0).abs() < 0.5, "rot {}", x.rot);
    assert!(s.shapes.iter().any(|sh| matches!(sh.kind, ShapeKind::Picture { .. })));
    assert_eq!(s.notes.text(), "Speak up");
}

#[test]
fn imports_tables() {
    let p = imported();
    let s = &p.slides[0];
    // Tables: widths, text, fill and merges.
    let t = s
        .shapes
        .iter()
        .find_map(|sh| match &sh.kind {
            ShapeKind::Table(t) => Some(t),
            _ => None,
        })
        .expect("table");
    assert_eq!(t.cols.len(), 3);
    assert!((t.cols[0] - 4.0 * 72.0 / 2.54).abs() < 0.1);
    assert_eq!(t.rows.len(), 2);
    assert_eq!(t.rows[0].cells[0].text.text(), "Wide");
    assert_eq!(t.rows[0].cells[0].grid_span, 2);
    assert!(matches!(t.rows[0].cells[0].fill, Some(Fill::Solid { .. })));
    assert!(t.rows[0].cells[1].h_merge);
    assert_eq!(t.rows[0].cells[2].row_span, 2);
    assert!(t.rows[1].cells[2].v_merge && !t.rows[1].cells[2].h_merge);
    assert_eq!(t.rows[1].cells[1].text.text(), "b");
}

#[test]
fn imports_masters_and_backgrounds() {
    let p = imported();
    let s = &p.slides[0];
    // The master page becomes a master with its background and decoration, and one layout.
    let (m, lay) = p.layout(s.layout).expect("layout");
    assert_eq!((m.name.as_str(), lay.name.as_str()), ("Dark Blue", "Dark Blue"));
    assert!(m.background.is_some());
    assert_eq!(m.shapes.iter().filter(|s| s.ph.is_none()).count(), 1);
    assert!(s.background.is_none());
    // A page's own background: a top-to-bottom gradient, and a stretched picture.
    use craft_pptx::Background;
    use craft_pptx::style::{GradientShape, PictureMode};
    match &p.slides[1].background {
        Some(Background::Fill { fill: Fill::Gradient(g) }) => {
            assert!(matches!(g.shape, Some(GradientShape::Linear { angle, .. }) if (angle - 90.0).abs() < 1e-6));
            assert_eq!(g.stops.first().map(|s| s.pos), Some(0.0));
        }
        b => panic!("background {b:?}"),
    }
    match &p.slides[2].background {
        Some(Background::Fill { fill: Fill::Picture(pf) }) => assert!(matches!(pf.mode, PictureMode::Stretch { .. })),
        b => panic!("background {b:?}"),
    }
    // A radial gradient shape fill.
    assert!(p.slides[1].shapes.iter().any(|sh| matches!(&sh.fill, Some(Fill::Gradient(g)) if matches!(g.shape, Some(GradientShape::Path { .. })))));
}

#[test]
fn imports_transitions() {
    let p = imported();
    // Transitions: push from the right, slow, advancing after 3 s; a crossfade.
    let t = p.slides[1].transition.as_ref().expect("transition");
    assert_eq!((t.kind.as_str(), t.option.as_str(), t.duration_ms, t.advance_after_ms), ("push", "l", 1000, Some(3000)));
    assert_eq!(p.slides[2].transition.as_ref().map(|t| t.kind.as_str()), Some("fade"));
    assert!(p.slides[0].transition.is_none());
}

#[test]
fn saves_imported_odp_as_pptx() {
    let p = imported();
    // Saving as .pptx keeps the master's layout and the table.
    let back = craft_pptx::import(&craft_pptx::export(&p, &craft_pptx::Plain).expect("export"), &craft_pptx::Plain).expect("reimport");
    let (_, lay) = back.layout(back.slides[0].layout).expect("layout");
    assert_eq!(lay.name, "Dark Blue");
    assert!(lay.shapes.iter().any(|s| s.ph.as_ref().is_some_and(|ph| ph.kind == craft_pptx::PhType::Title)));
    assert!(back.slides[0].shapes.iter().any(|sh| matches!(sh.kind, ShapeKind::Table(_))));
}

#[test]
fn opens_flat_documents_and_templates() {
    let flat = format!(
        r##"<?xml version="1.0"?><office:document {NS} office:mimetype="application/vnd.oasis.opendocument.presentation"><office:body><office:presentation><draw:page draw:name="P"><draw:frame svg:x="1cm" svg:y="1cm" svg:width="8cm" svg:height="2cm"><draw:text-box><text:p>Flat</text:p></draw:text-box></draw:frame></draw:page></office:presentation></office:body></office:document>"##
    );
    assert!(craft_odp::sniff(flat.as_bytes()));
    let p = import(flat.as_bytes()).expect("flat import");
    assert!(p.slides[0].shapes.iter().any(|sh| sh.text.as_ref().is_some_and(|t| t.text() == "Flat")));
    assert!(!craft_odp::sniff(flat.replace("presentation\"", "text\"").as_bytes()));
    assert!(craft_odp::sniff(flat.replacen("<office:document ", "<office:document\n  ", 1).as_bytes()), "line break in the root tag");

    let template = odp_with_mime("application/vnd.oasis.opendocument.presentation-template");
    assert!(craft_odp::sniff(&template));
    assert_eq!(import(&template).expect("template import").slides.len(), 3);
    assert!(!craft_odp::sniff(&odp_with_mime("application/vnd.oasis.opendocument.text")));
    let old = without_mimetype(
        r#"<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0"><manifest:file-entry manifest:media-type="application/vnd.oasis.opendocument.presentation" manifest:full-path="/"/></manifest:manifest>"#,
    );
    assert!(craft_odp::sniff(&old), "no mimetype, the manifest names the type");
    assert_eq!(import(&old).expect("manifest-only import").slides.len(), 3);
}

/// The test package with another `mimetype`.
fn odp_with_mime(mime: &str) -> Vec<u8> {
    let src = odp();
    let mut a = zip::ZipArchive::new(Cursor::new(src)).expect("zip");
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for i in 0..a.len() {
        let mut f = a.by_index(i).expect("entry");
        let name = f.name().expect("name").to_string();
        let mut data = Vec::new();
        std::io::Read::read_to_end(&mut f, &mut data).expect("read");
        z.start_file(name.as_str(), stored).expect("start");
        z.write_all(if name == "mimetype" { mime.as_bytes() } else { &data }).expect("write");
    }
    z.finish().expect("finish").into_inner()
}

/// One page with a placeholder, a bulleted list, a group and a path, in a package of `mime`.
fn rich_odp() -> Vec<u8> {
    let content = format!(
        r##"<?xml version="1.0"?><office:document-content {NS}><office:automatic-styles>
<text:list-style style:name="L1"><text:list-level-style-bullet text:level="1" text:bullet-char="*"><style:list-level-properties text:space-before="0.5cm" text:min-label-width="0.6cm"/></text:list-level-style-bullet><text:list-level-style-number text:level="2" style:num-format="i" style:num-suffix=")"/></text:list-style>
</office:automatic-styles><office:body><office:presentation>
<draw:page draw:name="Rich">
<draw:frame presentation:class="title" svg:x="1cm" svg:y="1cm" svg:width="20cm" svg:height="3cm"><draw:text-box><text:p>Heading</text:p></draw:text-box></draw:frame>
<draw:frame svg:x="1cm" svg:y="5cm" svg:width="20cm" svg:height="8cm"><draw:text-box><text:list text:style-name="L1"><text:list-item><text:p>First</text:p><text:list><text:list-item><text:p>Inner</text:p></text:list-item></text:list></text:list-item></text:list><text:p>Plain<text:line-break/>next</text:p></draw:text-box></draw:frame>
<draw:g><draw:rect svg:x="2cm" svg:y="14cm" svg:width="2cm" svg:height="1cm"/><draw:rect svg:x="5cm" svg:y="14cm" svg:width="2cm" svg:height="1cm"/></draw:g>
<draw:path svg:x="10cm" svg:y="14cm" svg:width="4cm" svg:height="2cm" svg:viewBox="0 0 400 200" svg:d="M0 200 L200 0 L400 200 Z"/>
</draw:page>
</office:presentation></office:body></office:document-content>"##
    );
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, data) in [("mimetype", b"application/vnd.oasis.opendocument.presentation".as_slice()), ("content.xml", content.as_bytes())] {
        z.start_file(name, stored).expect("start");
        z.write_all(data).expect("write");
    }
    z.finish().expect("finish").into_inner()
}

fn check_rich(p: &craft_pptx::Presentation) {
    use craft_pptx::{Geom, PhType, text::Bullet};
    let shapes = &p.slides[0].shapes;
    assert!(shapes.iter().any(|sh| sh.ph.as_ref().is_some_and(|ph| ph.kind == PhType::Title)), "title placeholder");
    let body = shapes.iter().find_map(|sh| sh.text.as_ref().filter(|t| t.text().contains("First"))).expect("list body");
    let first = &body.paragraphs[0];
    let inner = body.paragraphs.iter().find(|pa| pa.runs.iter().any(|r| r.content().contains("Inner"))).expect("inner");
    assert!(inner.level > first.level, "nested item is deeper");
    assert!(matches!(first.props.bullet, Some(Bullet::Char { .. })), "bullet: {:?}", first.props.bullet);
    assert!(matches!(inner.props.bullet, Some(Bullet::AutoNum { .. })), "numbering: {:?}", inner.props.bullet);
    let plain = body.paragraphs.iter().find(|pa| pa.runs.iter().any(|r| r.content().contains("Plain"))).expect("plain");
    assert!(!matches!(plain.props.bullet, Some(Bullet::Char { .. } | Bullet::AutoNum { .. })), "no bullet outside the list");
    assert!(shapes.iter().any(|sh| matches!(&sh.kind, ShapeKind::Group { children, .. } if children.len() == 2)), "group");
    assert!(shapes.iter().any(|sh| matches!(sh.geom, Geom::Custom { .. })), "path");
}

#[test]
fn imports_placeholders_lists_groups_and_paths() {
    check_rich(&import(&rich_odp()).expect("import"));
}

#[test]
fn saves_templates_and_flat_documents() {
    let p = import(&rich_odp()).expect("import");
    for kind in [Kind::Presentation, Kind::Template, Kind::Flat] {
        let bytes = export_odp_as(&p, kind).expect("export");
        assert_eq!(bytes.starts_with(b"PK"), kind != Kind::Flat, "{kind:?} packaging");
        let tail = String::from_utf8_lossy(&bytes[..bytes.len().min(200)]).into_owned();
        assert_eq!(tail.contains("presentation-template"), kind == Kind::Template, "{kind:?} mimetype");
        assert!(craft_odp::sniff(&bytes), "{kind:?} sniffs");
        check_rich(&import(&bytes).expect("reimport"));
    }
}

/// The test package without `mimetype`, with `manifest` as its manifest.
fn without_mimetype(manifest: &str) -> Vec<u8> {
    let mut a = zip::ZipArchive::new(Cursor::new(odp())).expect("zip");
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default();
    z.start_file("META-INF/manifest.xml", opts).expect("start");
    z.write_all(manifest.as_bytes()).expect("write");
    for i in 0..a.len() {
        let mut f = a.by_index(i).expect("entry");
        if f.name().is_ok_and(|n| n == "mimetype") {
            continue;
        }
        let name = f.name().expect("name").to_string();
        let mut data = Vec::new();
        std::io::Read::read_to_end(&mut f, &mut data).expect("read");
        z.start_file(name.as_str(), opts).expect("start");
        z.write_all(&data).expect("write");
    }
    z.finish().expect("finish").into_inner()
}

#[test]
fn effects_and_transitions_survive_a_save() {
    use craft_odp::fx;
    use craft_pptx::anim::{ANIMATIONS, AnimClass, AnimStart, Animation, TRANSITIONS, Transition};
    use std::sync::Arc;
    let mut p = import(&rich_odp()).expect("import");
    let shape = p.slides[0].shapes[0].id;
    let keep: Vec<_> = ANIMATIONS.iter().filter(|a| fx::effect_supported(a.0)).collect();
    assert!(keep.len() > 90, "most effects have an ODF form: {}", keep.len());
    let first = Arc::make_mut(&mut p.slides[0]);
    for (i, a) in keep.iter().enumerate() {
        first.animations.push(Animation {
            shape,
            class: a.2,
            effect: a.0.into(),
            option: a.5.last().map(|o| o.to_string()).unwrap_or_default(),
            start: if i % 3 == 0 { AnimStart::OnClick } else { AnimStart::AfterPrevious },
            duration_ms: 700,
            delay_ms: (i as u32 % 4) * 100,
            path: (a.2 == AnimClass::Path).then(|| "M 0 0 L 0.25 0.1 E".to_string()),
            ..Default::default()
        });
    }
    let kinds: Vec<_> = TRANSITIONS.iter().filter(|t| fx::transition_supported(t.0) && !matches!(t.0, "none" | "cut")).collect();
    for t in &kinds {
        let mut s = (*p.slides[0]).clone();
        s.animations.clear();
        s.transition = Some(Transition {
            kind: t.0.into(),
            option: t.4.first().map(|o| o.to_string()).unwrap_or_default(),
            duration_ms: 1500,
            ..Default::default()
        });
        p.slides.push(Arc::new(s));
    }
    let bytes = export_odp(&p).expect("export");
    let back = import(&bytes).expect("reimport");
    let (want, got) = (&p.slides[0].animations, &back.slides[0].animations);
    assert_eq!(got.len(), want.len());
    for (w, g) in want.iter().zip(got) {
        // Effects that only show, hide or start media have no length to keep.
        let timed = !matches!(w.effect.as_str(), "appear" | "disappear" | "play" | "pause" | "stop");
        assert_eq!((g.class, g.start, g.delay_ms), (w.class, w.start, w.delay_ms), "{}", w.effect);
        assert!(!timed || g.duration_ms == w.duration_ms, "{} lasts {}", w.effect, g.duration_ms);
        // `shape` options come back as the circle, box or diamond effect they draw.
        assert!(g.effect == w.effect || w.effect == "shape", "{} came back as {}", w.effect, g.effect);
    }
    for (i, t) in kinds.iter().enumerate() {
        let got = back.slides[i + 1].transition.as_ref().expect("transition kept");
        assert_eq!(got.kind, t.0);
        assert_eq!(got.duration_ms, 1500);
    }
}

#[test]
fn reads_an_unknown_preset_from_its_nodes() {
    let content = format!(
        r##"<?xml version="1.0"?><office:document-content {NS} xmlns:anim="urn:oasis:names:tc:opendocument:xmlns:animation:1.0"><office:body><office:presentation><draw:page draw:name="A">
<draw:custom-shape draw:id="s1" svg:x="1cm" svg:y="1cm" svg:width="4cm" svg:height="2cm"><draw:enhanced-geometry draw:type="rectangle"/></draw:custom-shape>
<anim:par presentation:node-type="timing-root"><anim:seq presentation:node-type="main-sequence"><anim:par smil:begin="indefinite"><anim:par smil:begin="0s">
<anim:par smil:begin="0.5s" presentation:node-type="on-click" presentation:preset-class="emphasis" presentation:preset-id="Whirl"><anim:animateTransform smil:dur="1.5s" smil:targetElement="s1" smil:by="-180" svg:type="rotate"/></anim:par>
<anim:par smil:begin="0s" presentation:node-type="with-previous" presentation:preset-class="entrance" presentation:preset-id="ooo-entrance-fly-in" presentation:preset-sub-type="from-left"><anim:set smil:dur="0.001s" smil:targetElement="s1" smil:attributeName="visibility" smil:to="visible"/><anim:animate smil:dur="0.75s" smil:targetElement="s1" smil:attributeName="x" smil:values="0-width/2;x"/></anim:par>
</anim:par></anim:par></anim:seq></anim:par></draw:page></office:presentation></office:body></office:document-content>"##
    );
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, data) in [("mimetype", b"application/vnd.oasis.opendocument.presentation".as_slice()), ("content.xml", content.as_bytes())] {
        z.start_file(name, stored).expect("start");
        z.write_all(data).expect("write");
    }
    let p = import(&z.finish().expect("finish").into_inner()).expect("import");
    let a = &p.slides[0].animations;
    assert_eq!(a.len(), 2);
    assert_eq!((a[0].effect.as_str(), a[0].amount, a[0].delay_ms, a[0].duration_ms), ("spin", Some(180.0), 500, 1500));
    assert_eq!(a[0].shape, p.slides[0].shapes[0].id);
    assert_eq!((a[1].effect.as_str(), a[1].option.as_str(), a[1].start), ("fly", "l", craft_pptx::anim::AnimStart::WithPrevious));
}

fn content_of(odp: &[u8]) -> String {
    use std::io::Read;
    let mut z = zip::ZipArchive::new(Cursor::new(odp)).expect("zip");
    let mut s = String::new();
    z.by_name("content.xml").expect("content").read_to_string(&mut s).expect("read");
    s
}

#[test]
fn paragraph_builds_animate_each_paragraph() {
    use craft_pptx::anim::{AnimStart, Animation, TextBuild};
    use std::sync::Arc;
    let mut p = import(&rich_odp()).expect("import");
    let body = p.slides[0].shapes.iter().find(|s| s.text.as_ref().is_some_and(|t| t.text().contains("First"))).expect("body").id;
    let title = p.slides[0].shapes[0].id;
    let fly = Animation {
        shape: body,
        effect: "fly".into(),
        option: "b".into(),
        duration_ms: 500,
        text_build: TextBuild::ByParagraph,
        ..Default::default()
    };
    let one = Animation {
        shape: title,
        effect: "fade".into(),
        duration_ms: 500,
        paragraph: Some(0),
        start: AnimStart::AfterPrevious,
        ..Default::default()
    };
    Arc::make_mut(&mut p.slides[0]).animations = vec![fly.clone(), one.clone()];
    let bytes = export_odp(&p).expect("export");
    let xml = content_of(&bytes);
    // First and Plain are top paragraphs; Inner goes with First.
    for i in 0..3 {
        assert!(xml.contains(&format!("smil:targetElement=\"p{}-{i}\"", body.0)), "paragraph {i} targeted");
    }
    let back = import(&bytes).expect("reimport");
    let a = &back.slides[0].animations;
    assert_eq!(a.len(), 2, "{a:?}");
    assert_eq!((a[0].text_build, a[0].paragraph, a[0].effect.as_str()), (TextBuild::ByParagraph, None, "fly"));
    assert_eq!((a[1].paragraph, a[1].start, a[1].effect.as_str()), (Some(0), AnimStart::AfterPrevious, "fade"));
}

#[test]
fn masters_stay_separate() {
    use craft_pptx::{Background, ColorRef, LayoutId, MasterId};
    use std::sync::Arc;
    let mut p = new_deck();
    let mut second = (*p.masters[0]).clone();
    second.id = MasterId(p.alloc_id().unwrap());
    second.name = "Second".into();
    second.background = Some(Background::Fill { fill: Fill::solid(ColorRef::rgb(craft_pptx::Rgba::from_hex("0A141E").unwrap())) });
    second.layouts.truncate(1);
    second.layouts[0].id = LayoutId(p.alloc_id().unwrap());
    second.layouts[0].name = "Second title".into();
    let lay2 = second.layouts[0].id;
    let other = p.masters[0].layouts[1].id;
    p.masters.push(Arc::new(second));
    for lay in [other, lay2] {
        let s = new_slide(&mut p, lay).unwrap();
        p.slides.push(Arc::new(s));
    }
    let names = |p: &craft_pptx::Presentation| p.slides.iter().map(|s| p.layout(s.layout).unwrap().0.name.clone()).collect::<Vec<_>>();
    let back = import(&export_odp(&p).unwrap()).unwrap();
    assert_eq!(back.masters.len(), 3, "one master page per master and layout used");
    let first = names(&back);
    assert_eq!(first[2], "Second title");
    assert!(matches!(&back.masters[2].background, Some(Background::Fill { fill: Fill::Solid { .. } })));
    assert!(back.slides[0].background.is_none(), "slides show their master's background");
    let again = import(&export_odp(&back).unwrap()).unwrap();
    assert_eq!((again.masters.len(), names(&again)), (3, first));
}

#[test]
fn charts_are_odf_charts() {
    use craft_pptx::chart::{Chart, ChartType};
    use craft_pptx::{Shape, Xfrm};
    use std::sync::Arc;
    let mut p = new_deck();
    let kinds = [
        ChartType::Column,
        ChartType::PercentBar,
        ChartType::StackedLine,
        ChartType::LineMarkers,
        ChartType::StackedArea,
        ChartType::Pie,
        ChartType::Doughnut,
        ChartType::Scatter,
        ChartType::Bubble,
        ChartType::Radar,
        ChartType::FilledRadar,
        ChartType::Stock,
        ChartType::Combo,
    ];
    let charts: Vec<Chart> = kinds.iter().map(|k| Chart::sample(*k)).collect();
    let slide = Arc::make_mut(&mut p.slides[0]);
    for (i, c) in charts.iter().enumerate() {
        let id = craft_pptx::ShapeId(5000 + i as u32);
        let xfrm = Some(Xfrm::new(10.0 + i as f64, 10.0, 300.0, 200.0));
        slide.shapes.push(Shape { id, xfrm, kind: ShapeKind::Chart(Box::new(c.clone())), ..Default::default() });
    }
    let bytes = export_odp(&p).unwrap();
    let back = import(&bytes).unwrap();
    let got: Vec<&Chart> = back.slides[0]
        .shapes
        .iter()
        .filter_map(|s| match &s.kind {
            ShapeKind::Chart(c) => Some(c.as_ref()),
            _ => None,
        })
        .collect();
    assert_eq!(got.len(), charts.len());
    for (w, g) in charts.iter().zip(&got) {
        assert_eq!(g.kind, w.kind);
        assert_eq!(g.series.len(), w.series.len(), "{:?}", w.kind);
        for (ws, gs) in w.series.iter().zip(&g.series) {
            assert_eq!((&gs.name, &gs.values), (&ws.name, &ws.values), "{:?}", w.kind);
            if matches!(w.kind, ChartType::Scatter | ChartType::Bubble) {
                assert_eq!(gs.x_values, ws.x_values, "{:?}", w.kind);
            }
            if w.kind == ChartType::Bubble {
                assert_eq!(gs.sizes, ws.sizes);
            }
        }
        if !matches!(w.kind, ChartType::Scatter | ChartType::Bubble) {
            assert_eq!(g.categories, w.categories, "{:?}", w.kind);
        }
    }
}

#[test]
fn click_actions_triggers_and_sounds_round_trip() {
    use craft_pptx::anim::{Animation, TextBuild, Transition};
    use craft_pptx::text::{Action, Hyperlink};
    use std::sync::Arc;
    let mut p = import(&odp()).expect("import");
    let link = |action| Hyperlink { action, tooltip: String::new(), highlight_click: false, sound: None, stop_sound: false, zoom_return: None };
    let chime = p.add_media("chime.wav", "audio/wav", b"RIFF0000WAVEfmt ".to_vec());
    let third = p.slides[2].id;
    let s = Arc::make_mut(&mut p.slides[0]);
    let (title, pic) = (s.shapes[1].id, s.shapes[3].id);
    s.shapes[1].click = Some(link(Action::Slide { slide: third }));
    s.shapes[2].click = Some(Hyperlink { sound: chime, ..link(Action::NextSlide) });
    s.shapes[2].hover = Some(link(Action::Url { url: "https://example.com/".into() }));
    s.shapes[3].click = Some(link(Action::LastViewed));
    s.animations = vec![Animation {
        shape: title,
        effect: "fade".into(),
        duration_ms: 500,
        text_build: TextBuild::ByWord,
        trigger: Some(pic),
        ..Default::default()
    }];
    s.transition = Some(Transition { kind: "fade".into(), sound: chime, sound_loop: true, ..Default::default() });
    p.custom_shows = vec![craft_pptx::CustomShow { name: "Short".into(), slides: vec![third] }];
    let (bytes, lost) = export_odp_report(&p, Kind::Presentation).expect("export");
    assert!(lost.is_empty(), "{lost:?}");
    let back = import(&bytes).expect("reimport");
    let s = &back.slides[0];
    let action = |i: usize| s.shapes[i].click.as_ref().map(|l| l.action.clone());
    assert_eq!(action(1), Some(Action::Slide { slide: back.slides[2].id }));
    assert_eq!(action(2), Some(Action::NextSlide));
    assert!(s.shapes[2].click.as_ref().is_some_and(|l| l.sound.is_some()), "click sound");
    assert!(s.shapes[2].hover.is_some(), "mouse-over action");
    assert_eq!(action(3), Some(Action::LastViewed));
    let a = &s.animations;
    assert_eq!(a.len(), 1, "{a:?}");
    assert_eq!((a[0].text_build, a[0].trigger), (TextBuild::ByWord, Some(s.shapes[3].id)));
    let t = s.transition.as_ref().expect("transition");
    assert!(t.sound.is_some() && t.sound_loop, "{t:?}");
    assert_eq!(back.custom_shows.first().map(|c| c.slides.clone()), Some(vec![back.slides[2].id]));
}

#[test]
fn slides_show_their_master_page_number_and_footer() {
    use craft_pptx::PhType;
    let p = imported();
    let kinds: Vec<_> = p.slides[0].shapes.iter().filter_map(|s| s.ph.as_ref().map(|ph| ph.kind)).collect();
    assert!(kinds.contains(&PhType::SlideNum), "{kinds:?}");
    let footer = p.slides[0].shapes.iter().find(|s| s.ph.as_ref().is_some_and(|ph| ph.kind == PhType::Footer)).expect("footer");
    assert_eq!(footer.text.as_ref().map(|t| t.text()), Some("Plugfest notes".into()));
    let xml = content_of(&export_odp(&p).expect("export"));
    assert!(xml.contains("<text:page-number>"), "slide number field kept");
}

/// A package of these styles and content.
fn package(styles: &str, content: &str) -> Vec<u8> {
    package_with(styles, content, &[])
}

/// [`package`] with more files in it.
fn package_with(styles: &str, content: &str, more: &[(&str, &str)]) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let own = [("mimetype", "application/vnd.oasis.opendocument.presentation"), ("styles.xml", styles), ("content.xml", content)];
    for (name, data) in own.iter().chain(more) {
        z.start_file(*name, stored).expect("start");
        z.write_all(data.as_bytes()).expect("write");
    }
    z.finish().expect("finish").into_inner()
}

#[test]
fn tables_read_template_styles_and_borders() {
    let styles = format!(
        r##"<?xml version="1.0"?><office:document-styles {NS}><office:styles>
<style:style style:name="head" style:family="table-cell"><style:graphic-properties draw:fill="solid" draw:fill-color="#336699"/></style:style>
<style:style style:name="band" style:family="table-cell"><style:graphic-properties draw:fill="solid" draw:fill-color="#dddddd"/></style:style>
<style:style style:name="plain" style:family="table-cell"><style:graphic-properties draw:fill="none"/></style:style>
<table:table-template table:name="Blue"><table:first-row table:style-name="head"/><table:odd-rows table:style-name="band"/><table:body table:style-name="plain"/></table:table-template>
</office:styles></office:document-styles>"##
    );
    let content = format!(
        r##"<?xml version="1.0"?><office:document-content {NS}><office:automatic-styles>
<style:style style:name="ce1" style:family="table-cell"><style:graphic-properties draw:fill="solid" draw:fill-color="#ff0000"/><style:paragraph-properties fo:border-left="0.05cm solid #00ff00" fo:border-right="none" fo:border-top="0.05cm solid #00ff00" fo:border-bottom="0.05cm solid #00ff00"/></style:style>
<style:style style:name="dp1" style:family="drawing-page"><style:drawing-page-properties smil:type="snakeWipe" smil:subtype="topLeftHorizontal" smil:direction="reverse"/></style:style>
</office:automatic-styles><office:body><office:presentation><draw:page draw:name="T" draw:style-name="dp1">
<draw:frame svg:x="1cm" svg:y="1cm" svg:width="8cm" svg:height="4cm"><table:table table:template-name="Blue" table:use-first-row-styles="true" table:use-banding-rows-styles="true"><table:table-column table:number-columns-repeated="2"/>
<table:table-row><table:table-cell><text:p>h</text:p></table:table-cell><table:table-cell table:style-name="ce1"><text:p>own</text:p></table:table-cell></table:table-row>
<table:table-row><table:table-cell><text:p>1</text:p></table:table-cell><table:table-cell/></table:table-row>
<table:table-row><table:table-cell><text:p>2</text:p></table:table-cell><table:table-cell/></table:table-row>
</table:table></draw:frame></draw:page></office:presentation></office:body></office:document-content>"##
    );
    let p = import(&package(&styles, &content)).expect("import");
    let s = &p.slides[0];
    let t = s
        .shapes
        .iter()
        .find_map(|sh| match &sh.kind {
            ShapeKind::Table(t) => Some(t),
            _ => None,
        })
        .expect("table");
    let solid = |c: &craft_pptx::table::Cell| match &c.fill {
        Some(Fill::Solid { color, .. }) => Some(format!("{color:?}")),
        _ => None,
    };
    let head = solid(&t.rows[0].cells[0]).expect("first-row fill");
    let own = solid(&t.rows[0].cells[1]).expect("own fill");
    assert_ne!(head, own, "the cell's own style wins over the template");
    assert!(solid(&t.rows[1].cells[0]).is_some(), "odd band after the header");
    assert!(solid(&t.rows[2].cells[0]).is_none(), "even band takes the body style");
    let b = &t.rows[0].cells[1].borders;
    assert!(b[0].as_ref().is_some_and(|l| matches!(l.fill, Some(Fill::Solid { .. })) && l.width.is_some()), "{b:?}");
    assert!(b[1].as_ref().is_some_and(|l| matches!(l.fill, Some(Fill::None))), "{b:?}");
    let back = import(&export_odp(&p).expect("export")).expect("reimport");
    let t2 = back.slides[0]
        .shapes
        .iter()
        .find_map(|sh| match &sh.kind {
            ShapeKind::Table(t) => Some(t),
            _ => None,
        })
        .expect("table back");
    assert_eq!(solid(&t2.rows[0].cells[0]), Some(head));
    assert!(t2.rows[0].cells[1].borders[0].is_some(), "border kept");
}

#[test]
fn transforms_apply_in_order_and_move_whole_groups() {
    let content = format!(
        r##"<?xml version="1.0"?><office:document-content {NS}><office:body><office:presentation><draw:page draw:name="P">
<draw:rect draw:name="scaled" svg:width="2cm" svg:height="1cm" draw:transform="scale (2 3) translate (1cm 1cm) translate (1cm 0cm)"/>
<draw:g draw:name="turned" draw:transform="rotate (1.5707963267949) translate (3cm 10cm)"><draw:rect svg:x="0cm" svg:y="0cm" svg:width="4cm" svg:height="1cm"/><draw:rect svg:x="0cm" svg:y="1cm" svg:width="4cm" svg:height="1cm"/></draw:g>
</draw:page></office:presentation></office:body></office:document-content>"##
    );
    let p = import(&package("<x/>", &content)).expect("import");
    let find = |name: &str| p.slides[0].shapes.iter().find(|s| s.name == name).and_then(|s| s.xfrm).expect("shape");
    let cm = 72.0 / 2.54;
    let near = |a: f64, b: f64| (a - b * cm).abs() < 0.01;
    let s = find("scaled");
    assert!(near(s.x, 2.0) && near(s.y, 1.0) && near(s.w, 4.0) && near(s.h, 3.0), "{s:?}");
    // A quarter turn counter-clockwise about the origin stands the 4×2 cm group on its end above it.
    let g = find("turned");
    assert!((g.rot - 270.0).abs() < 0.01 && near(g.w, 4.0) && near(g.h, 2.0), "{g:?}");
    assert!(near(g.x + g.w / 2.0, 4.0) && near(g.y + g.h / 2.0, 8.0), "{g:?}");
}

/// A one-page document holding `body`, its styles in `styles`.
fn page(styles: &str, body: &str) -> String {
    format!(
        r##"<?xml version="1.0"?><office:document-content {NS}><office:automatic-styles>{styles}</office:automatic-styles><office:body><office:presentation><draw:page draw:name="P">{body}</draw:page></office:presentation></office:body></office:document-content>"##
    )
}

fn import_page(styles: &str, body: &str) -> craft_pptx::Presentation {
    import(&package("<x/>", &page(styles, body))).expect("import")
}

fn reopened(p: &craft_pptx::Presentation) -> craft_pptx::Presentation {
    import(&export_odp(p).expect("export")).expect("reimport")
}

fn first_table(p: &craft_pptx::Presentation) -> &craft_pptx::table::Table {
    p.slides[0].shapes.iter().find_map(|s| if let ShapeKind::Table(t) = &s.kind { Some(t) } else { None }).expect("table")
}

const FRAME: &str = r#"svg:x="1cm" svg:y="1cm" svg:width="12cm" svg:height="6cm""#;

#[test]
fn tables_keep_header_rows_groups_and_repeats() {
    let p = import_page(
        r#"<style:style style:name="wide" style:family="table-column"><style:table-column-properties style:column-width="4cm"/></style:style>"#,
        &format!(
            r#"<draw:frame {FRAME}><table:table><table:table-header-columns><table:table-column table:style-name="wide"/></table:table-header-columns><table:table-column table:number-columns-repeated="2"/>
<table:table-header-rows><table:table-row><table:table-cell><text:p>H</text:p></table:table-cell><table:table-cell table:number-columns-spanned="2"><text:p>I</text:p></table:table-cell><table:covered-table-cell/></table:table-row></table:table-header-rows>
<table:table-row-group><table:table-row table:number-rows-repeated="2"><table:table-cell table:number-columns-repeated="2"><text:p>A</text:p></table:table-cell><table:table-cell><text:p>B</text:p></table:table-cell></table:table-row></table:table-row-group></table:table></draw:frame>"#
        ),
    );
    let t = first_table(&p);
    let text: Vec<Vec<String>> = t.rows.iter().map(|r| r.cells.iter().map(|c| c.text.text()).collect()).collect();
    assert_eq!(text, [["H", "I", ""], ["A", "A", "B"], ["A", "A", "B"]]);
    assert!(t.cols[0] > t.cols[1], "the header column's own width: {:?}", t.cols);
}

#[test]
fn smooth_curves_mirror_the_last_control_point() {
    let d = |d: &str| {
        let p = import_page("", &format!(r#"<draw:path {FRAME} svg:viewBox="0 0 40 40" svg:d="{d}"/>"#));
        match &p.slides[0].shapes[0].geom {
            craft_pptx::Geom::Custom { paths } => paths[0].d.clone(),
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(d("M 0 0 C 0 10 10 10 10 0 S 20 -10 20 0"), d("M 0 0 C 0 10 10 10 10 0 C 10 -10 20 -10 20 0"));
    assert_eq!(d("M 0 0 Q 5 10 10 0 T 20 0"), d("M 0 0 Q 5 10 10 0 Q 15 -10 20 0"));
    // Nothing to mirror after a line: the current point is the control point.
    assert_eq!(d("M 0 0 L 10 0 S 20 -10 20 0"), d("M 0 0 L 10 0 C 10 0 20 -10 20 0"));
}

#[test]
fn unstyled_paragraphs_take_the_default_paragraph_style() {
    let p = import_page(
        r##"<style:default-style style:family="paragraph"><style:text-properties fo:font-size="12pt" fo:color="#ff0000"/></style:default-style><style:style style:name="P1" style:family="paragraph"/>"##,
        &format!(
            r#"<draw:frame {FRAME}><draw:text-box><text:p>a <text:span>b</text:span></text:p><text:p text:style-name="P1">a <text:span>b</text:span></text:p></draw:text-box></draw:frame>"#
        ),
    );
    let paras = &p.slides[0].shapes[0].text.as_ref().expect("text").paragraphs;
    assert!(paras[0].runs[0].props.fill.is_some() && paras[0].runs[0].props.size.is_some());
    assert_eq!(paras[0].runs, paras[1].runs);
}

/// Where `(u, v)` (0 to 1 across the box) of a shape lands on the slide.
fn spot(x: &craft_pptx::Xfrm, u: f64, v: f64) -> kurbo::Point {
    x.affine() * kurbo::Point::new(x.w * u, x.h * v)
}

#[test]
fn flips_turned_groups_and_hidden_shapes_survive_a_save() {
    use craft_pptx::Xfrm;
    let mut p = imported();
    let media = p.media.first().expect("media").id;
    let xf = |x: f64, y: f64, rot: f64, flip_h: bool, flip_v: bool| Xfrm { rot, flip_h, flip_v, ..Xfrm::new(x, y, 120.0, 40.0) };
    let line = || ShapeKind::Connector { start: None, end: None };
    let picture = || ShapeKind::Picture { fill: craft_pptx::style::PictureFill { media, ..Default::default() } };
    let mut id = 9000;
    let mut shape = |name: &str, x: Xfrm, kind: ShapeKind| {
        id += 1;
        let geom = craft_pptx::Geom::preset(if matches!(kind, ShapeKind::Connector { .. }) { "line" } else { "rightArrow" });
        craft_pptx::Shape { id: craft_pptx::ShapeId(id), name: name.into(), xfrm: Some(x), geom, kind, ..Default::default() }
    };
    let kids = vec![
        shape("in arrow", xf(0.0, 0.0, 30.0, false, false), ShapeKind::Shape),
        shape("in picture", xf(200.0, 50.0, 0.0, false, true), picture()),
        shape("in line", xf(50.0, 150.0, 0.0, false, true), line()),
    ];
    let child = Xfrm::new(0.0, 0.0, 400.0, 200.0);
    // Twice as wide and no taller: a quarter turn swaps which edge that stretches.
    let quarter = shape("quarter", xf(-10.0, 30.0, 90.0, false, false), ShapeKind::Shape);
    let group = |x: f64, rot: f64, flip_h: bool| Xfrm { rot, flip_h, ..Xfrm::new(x, 200.0, 200.0, 100.0) };
    let mut hidden = shape("hidden", xf(5.0, 5.0, 0.0, false, false), ShapeKind::Shape);
    hidden.hidden = true;
    let shapes = vec![
        shape("arrow", xf(10.0, 20.0, 30.0, true, false), ShapeKind::Shape),
        shape("picture", xf(10.0, 90.0, 0.0, true, true), picture()),
        shape("line", xf(300.0, 20.0, 90.0, true, false), line()),
        shape("group", group(100.0, 40.0, true), ShapeKind::Group { children: kids, child }),
        shape("stretched", group(400.0, 20.0, true), ShapeKind::Group { children: vec![quarter], child: Xfrm::new(0.0, 0.0, 100.0, 100.0) }),
        hidden,
    ];
    // Every shape's place on the slide, by name, through the groups it is in.
    fn places(shapes: &[craft_pptx::Shape], m: kurbo::Affine, out: &mut Vec<(String, [kurbo::Point; 3])>) {
        for s in shapes {
            let x = s.xfrm.expect("xfrm");
            if let ShapeKind::Group { children, child } = &s.kind {
                let ch = craft_pptx::Rect::new(child.x, child.y, child.x + child.w, child.y + child.h);
                places(children, m * craft_drawingml::group_child_affine(&x, ch), out);
            } else {
                out.push((s.name.clone(), [(0.0, 0.0), (1.0, 1.0), (0.0, 1.0)].map(|(u, v)| m * spot(&x, u, v))));
            }
        }
    }
    std::sync::Arc::make_mut(&mut p.slides[0]).shapes = shapes;
    let back = reopened(&p);
    let (mut a, mut b) = (vec![], vec![]);
    places(&p.slides[0].shapes, kurbo::Affine::IDENTITY, &mut a);
    places(&back.slides[0].shapes, kurbo::Affine::IDENTITY, &mut b);
    for (name, want) in &a {
        let got = &b.iter().find(|s| s.0 == *name).unwrap_or_else(|| panic!("{name} is gone")).1;
        // A line has two ends and no other corner.
        let n = if name.ends_with("line") { 2 } else { 3 };
        for (w, g) in want.iter().zip(got).take(n) {
            assert!((*w - *g).hypot() < 0.1, "{name}: {want:?} became {got:?}");
        }
    }
    let hidden: Vec<&str> = back.slides[0].shapes.iter().filter(|s| s.hidden).map(|s| s.name.as_str()).collect();
    assert_eq!(hidden, ["hidden"]);
}

#[test]
fn a_shrink_stays_a_shrink_and_a_reversed_effect_takes_twice_as_long() {
    use craft_pptx::anim::{AnimClass, AnimStart, Animation};
    let mut p = imported();
    let shape = p.slides[0].shapes[1].id;
    let effect = |start: AnimStart, amount: f64, auto_reverse: bool| Animation {
        shape,
        class: AnimClass::Emphasis,
        effect: "growShrink".into(),
        start,
        duration_ms: 1000,
        amount: Some(amount),
        auto_reverse,
        ..Default::default()
    };
    let set = |p: &mut craft_pptx::Presentation, reverse: bool| {
        std::sync::Arc::make_mut(&mut p.slides[0]).animations =
            vec![effect(AnimStart::OnClick, 0.5, reverse), effect(AnimStart::AfterPrevious, 1.5, false)];
    };
    set(&mut p, true);
    let amounts: Vec<f64> = reopened(&p).slides[0].animations.iter().filter_map(|a| a.amount).collect();
    assert!(amounts.len() == 2 && amounts[0] < 1.0 && amounts[1] > 1.0, "{amounts:?}");
    // The second effect waits for the first to run there and back.
    let xml = |p: &craft_pptx::Presentation| content_of(&export_odp(p).expect("export"));
    let there_and_back = xml(&p);
    set(&mut p, false);
    assert!(
        there_and_back.contains(r#"<anim:par smil:begin="2.000s""#) || there_and_back.contains(r#"<anim:par smil:begin="2s""#),
        "{there_and_back}"
    );
    assert!(!xml(&p).contains(r#"<anim:par smil:begin="2"#));
}

#[test]
fn an_export_says_when_shape_effects_are_left_out() {
    let mut p = imported();
    let lost = |p: &craft_pptx::Presentation| export_odp_report(p, Kind::Presentation).expect("export").1;
    let before = lost(&p);
    let shape = &mut std::sync::Arc::make_mut(&mut p.slides[0]).shapes[1];
    shape.effects = Some(craft_pptx::style::Effects { soft_edge: Some(4.0), ..Default::default() });
    assert_eq!(lost(&p).len(), before.len() + 1);
}

/// Flat documents are told by their root's media type, however the tag is spaced, and nothing
/// else is taken for one.
#[test]
fn flat_documents_are_recognised_by_their_media_type() {
    let flat = |attr: &str| {
        let body = page("", "").replace("office:document-content", "office:document");
        body.replacen("<office:document ", &format!("<office:document {attr} "), 1)
    };
    let spaced = flat("office:version='1.3'\n office:mimetype = \"application/vnd.oasis.opendocument.presentation\"");
    assert!(craft_odp::sniff(spaced.as_bytes()));
    assert_eq!(import(spaced.as_bytes()).expect("import").slides.len(), 1);
    assert!(!craft_odp::sniff(flat("office:mimetype=\"application/vnd.oasis.opendocument.text\"").as_bytes()));
    for broken in ["office:mimetype=é", "office:mimetype=", "office:mimetype", "é=\"", "office:mimetype=\"application"] {
        assert!(!craft_odp::sniff(format!("<office:document {broken}").as_bytes()), "{broken}");
    }
}

/// Small files that ask for a great deal: repeats, spans and spaces are held to a budget.
#[test]
fn repeats_cannot_outgrow_their_budget() {
    let long = "x".repeat(5_000);
    let table = format!(
        r#"<draw:frame {FRAME}><table:table><table:table-column table:number-columns-repeated="1000"/><table:table-row table:number-rows-repeated="1000"><table:table-cell table:number-columns-repeated="1000" table:number-rows-spanned="1000"><text:p>{long}</text:p></table:table-cell></table:table-row></table:table></draw:frame>"#
    );
    let low = |body: &str| import_low(&package("<x/>", &page("", body)));
    let (p, _) = low(&table);
    let t = first_table(&p);
    assert!(t.rows.len() * t.cols.len() <= craft_pptx::table::MAX_CELLS);
    assert!(t.rows.iter().enumerate().all(|(i, r)| r.cells.iter().all(|c| i + c.row_span as usize <= t.rows.len())), "merges end with the table");
    let bytes: usize = t.rows.iter().flat_map(|r| &r.cells).map(|c| c.text.text().len()).sum();
    assert!(bytes <= 2 * LOW_LIMIT, "{bytes} bytes of text");

    let spaces = r#"<text:s text:c="1000"/>"#.repeat(5_000);
    let (p, _) = low(&format!(r#"<draw:frame {FRAME}><draw:text-box><text:p>{spaces}</text:p></draw:text-box></draw:frame>"#));
    assert!(p.slides[0].shapes[0].text.as_ref().expect("text").text().len() <= 2 * LOW_LIMIT);

    let effects = r#"<anim:par presentation:preset-class="emphasis" presentation:node-type="on-click"><anim:set smil:targetElement="s"/></anim:par>"#;
    let body = format!(
        r#"<draw:rect xml:id="s" {FRAME}/><anim:par presentation:node-type="timing-root"><anim:seq presentation:node-type="main-sequence">{}</anim:seq></anim:par>"#,
        effects.repeat(3_000)
    );
    let (p, cut) = report(&body);
    let count = p.slides[0].animations.len();
    assert!((1..=2_000).contains(&count), "{count}");
    assert!(!cut.is_empty(), "effects left out are reported");

    // Cells without text still hold runs, and many tables add up.
    let breaks = "<text:line-break/>".repeat(1_000);
    let rows = |cell: &str| {
        format!(
            r#"<draw:frame {FRAME}><table:table><table:table-row table:number-rows-repeated="100"><table:table-cell table:number-columns-repeated="1000">{cell}</table:table-cell></table:table-row></table:table></draw:frame>"#
        )
    };
    let tables = |p: &craft_pptx::Presentation| -> Vec<craft_pptx::table::Table> {
        p.slides[0].shapes.iter().filter_map(|s| if let ShapeKind::Table(t) = &s.kind { Some(t.clone()) } else { None }).collect()
    };
    let (p, cut) = low(&rows(&format!("<text:p>{breaks}</text:p>")));
    let runs: usize = tables(&p)[0].rows.iter().flat_map(|r| &r.cells).flat_map(|c| &c.text.paragraphs).map(|p| p.runs.len()).sum();
    assert!(runs < 100_000 && !cut.is_empty(), "{runs} runs");
    let (p, cut) = low(&rows("").repeat(20));
    let all = tables(&p);
    assert!(!all.is_empty() && all.len() < 20 && !cut.is_empty(), "{} tables", all.len());
}

fn report(body: &str) -> (craft_pptx::Presentation, Vec<String>) {
    import_report(&package("<x/>", &page("", body))).expect("import")
}

/// Every run holds its own font name and link, so long ones repeated are held to a budget.
#[test]
fn long_links_and_fonts_cannot_outgrow_their_budget() {
    let (long, font_name) = ("x".repeat(4_000), "x".repeat(1_000));
    let held = |p: &craft_pptx::Presentation| -> usize {
        let cells = first_table(p).rows.iter().flat_map(|r| &r.cells).flat_map(|c| &c.text.paragraphs);
        let looks = cells.flat_map(|p| p.runs.iter().map(|r| &r.props).chain([&p.end_props]));
        looks.map(|r| r.font.as_ref().map_or(0, String::len) + r.link.as_ref().map_or(0, |l| format!("{:?}", l.action).len())).sum()
    };
    let table = |cell: &str| {
        format!(
            r#"<draw:frame {FRAME}><table:table><table:table-row table:number-rows-repeated="30"><table:table-cell table:number-columns-repeated="30"><text:p text:style-name="F">{cell}</text:p></table:table-cell></table:table-row></table:table></draw:frame>"#
        )
    };
    let font =
        format!(r#"<style:style style:name="F" style:family="paragraph"><style:text-properties style:font-name="{font_name}"/></style:style>"#);
    let import = |styles: &str, cell: &str| import_low(&package("<x/>", &page(styles, &table(cell))));
    for (styles, cell) in [("", format!(r#"<text:a xlink:href="{long}">a</text:a>"#)), (font.as_str(), "a".to_string())] {
        let (p, cut) = import(styles, &cell);
        let bytes = held(&p);
        assert!((1..=2 * LOW_LIMIT).contains(&bytes) && !cut.is_empty(), "{bytes} bytes: {cut:?}");
        let texts = first_table(&p).rows.iter().flat_map(|r| &r.cells).filter(|c| c.text.text() == "a").count();
        assert_eq!(texts, 900, "the text itself stays");
    }
    assert!(import("", r#"<text:a xlink:href="https://example.org">a</text:a>"#).1.is_empty());
}

#[test]
fn spaces_past_the_limit_are_reported() {
    let spaces =
        |n: usize| report(&format!(r#"<draw:frame {FRAME}><draw:text-box><text:p>a<text:s text:c="{n}"/>b</text:p></draw:text-box></draw:frame>"#)).1;
    assert!(spaces(1_000).is_empty());
    assert!(!spaces(1_001).is_empty());
}

/// Groups nested as deep as the reader lets them be come back whole, and deeper ones are reported.
#[test]
fn deeply_nested_groups_survive_a_save() {
    let mut p = imported();
    let xfrm = craft_pptx::Xfrm::new(10.0, 10.0, 100.0, 50.0);
    let named = |id: u32, name: &str| craft_pptx::Shape { id: craft_pptx::ShapeId(id), name: name.into(), xfrm: Some(xfrm), ..Default::default() };
    let mut nested = |depth: u32| {
        let inner = craft_pptx::Shape { geom: craft_pptx::Geom::preset("rect"), ..named(9_000, "inner") };
        let group = |kid, d| craft_pptx::Shape { kind: ShapeKind::Group { children: vec![kid], child: xfrm }, ..named(9_001 + d, "g") };
        std::sync::Arc::make_mut(&mut p.slides[0]).shapes = vec![(0..depth).fold(inner, group)];
        let (odp, lost) = export_odp_report(&p, Kind::Presentation).expect("export");
        let (back, cut) = import_report(&odp).expect("import");
        let mut at = back.slides[0].shapes.first();
        while let Some(craft_pptx::Shape { kind: ShapeKind::Group { children, .. }, .. }) = at {
            at = children.first();
        }
        (at.is_some_and(|s| s.name == "inner"), lost, cut)
    };
    let (_, before, _) = nested(1);
    let (whole, lost, cut) = nested(32);
    assert!(whole && lost == before && cut.is_empty(), "{lost:?} {cut:?}");
    let (whole, lost, _) = nested(100);
    assert!(!whole && lost.len() > before.len(), "{lost:?}");
}

#[test]
fn an_export_says_when_a_stretched_group_slants_a_turned_shape() {
    let mut p = imported();
    let mut lost = |rot: f64, h: f64| {
        let shape = |id: u32, xfrm, kind| craft_pptx::Shape { id: craft_pptx::ShapeId(id), xfrm: Some(xfrm), kind, ..Default::default() };
        let kid = shape(9_000, craft_pptx::Xfrm { rot, ..craft_pptx::Xfrm::new(10.0, 10.0, 50.0, 20.0) }, ShapeKind::Shape);
        let kind = ShapeKind::Group { children: vec![kid], child: craft_pptx::Xfrm::new(0.0, 0.0, 100.0, 100.0) };
        std::sync::Arc::make_mut(&mut p.slides[0]).shapes = vec![shape(9_001, craft_pptx::Xfrm::new(0.0, 0.0, 200.0, h), kind)];
        export_odp_report(&p, Kind::Presentation).expect("export").1.len()
    };
    let plain = lost(0.0, 100.0);
    assert_eq!((lost(90.0, 100.0), lost(30.0, 200.0)), (plain, plain), "a quarter turn and an even stretch keep it square");
    assert_eq!(lost(30.0, 100.0), plain + 1);
}

/// As many shapes as a file may have are all read, and nothing is said to be missing.
#[test]
fn a_file_that_just_fits_loses_nothing() {
    let shapes = |n: usize| format!("<draw:rect {FRAME}/>").repeat(n);
    let (p, cut) = report(&shapes(20_000));
    assert!(cut.is_empty(), "{cut:?}");
    let (q, cut) = report(&shapes(20_001));
    assert!(q.slides[0].shapes.len() == p.slides[0].shapes.len() && !cut.is_empty());
}

#[test]
fn slides_past_the_limit_are_reported() {
    let pages = |n: usize| {
        let content = page("", "").replace(r#"<draw:page draw:name="P"></draw:page>"#, &"<draw:page/>".repeat(n));
        import_report(&package("<x/>", &content)).expect("import")
    };
    assert!(pages(3).1.is_empty());
    let (p, cut) = pages(5_001);
    assert!(p.slides.len() < 5_001 && !cut.is_empty());
    let mut more = (*std::sync::Arc::new(p)).clone();
    more.slides.push(more.slides[0].clone());
    let lost = export_odp_report(&more, Kind::Presentation);
    assert!(!lost.expect("export").1.is_empty(), "an export that can't be opened whole says so");
}

/// ODF readers know no DrawingML preset by name: its outline goes with it, and the shape comes
/// back as the preset it was.
#[test]
fn preset_shapes_carry_their_outline_and_adjustments() {
    let mut p = imported();
    let preset = |name: &str, adj: Vec<f64>| craft_pptx::Geom::Preset { name: name.into(), adj };
    let geoms = [preset("chevron", vec![]), preset("line", vec![]), preset("rightArrow", vec![30_000.0, 70_000.0]), preset("pie", vec![])];
    let shapes = geoms.iter().zip(9_000..).map(|(g, id)| craft_pptx::Shape {
        id: craft_pptx::ShapeId(id),
        xfrm: Some(craft_pptx::Xfrm::new(10.0, 10.0, 120.0, 40.0)),
        geom: g.clone(),
        ..Default::default()
    });
    std::sync::Arc::make_mut(&mut p.slides[0]).shapes = shapes.collect();
    let xml = content_of(&export_odp(&p).expect("export"));
    let outlined = xml.split("<draw:enhanced-geometry ").filter(|g| g.contains("\"ooxml-") && g.contains("draw:enhanced-path=\"M "));
    assert_eq!(outlined.count(), geoms.len(), "{xml}");
    let back: Vec<_> = reopened(&p).slides[0].shapes.iter().map(|s| s.geom.clone()).collect();
    assert_eq!(back, geoms);
}

/// A transition the model has no name for shows as the nearest one, and is written as it was
/// when it is handed back.
#[test]
fn transitions_without_a_name_are_handed_over() {
    let style = r#"<style:style style:name="T" style:family="drawing-page"><style:drawing-page-properties presentation:transition-speed="slow" smil:type="snakeWipe" smil:subtype="topLeftHorizontal" smil:direction="reverse"/></style:style>"#;
    let content = page(style, "").replace(r#"draw:name="P""#, r#"draw:name="P" draw:style-name="T""#);
    let read = import_all(&package("<x/>", &content)).expect("import");
    let slide = &read.presentation.slides[0];
    assert!(slide.transition.is_some());
    let own = read.transitions.get(&slide.id).expect("handed over");
    assert_eq!((own.kind.as_str(), own.subtype.as_str(), own.reverse), ("snakeWipe", "topLeftHorizontal", true));
    let mut options = craft_odp::Options::default();
    assert!(!content_of(&craft_odp::export(&read.presentation, &options).expect("export").bytes).contains("snakeWipe"));
    options.transitions = Some(&read.transitions);
    let back = import_all(&craft_odp::export(&read.presentation, &options).expect("export").bytes).expect("reimport");
    assert_eq!(back.transitions.into_values().collect::<Vec<_>>(), read.transitions.into_values().collect::<Vec<_>>());
}

/// Runs that lost the same link to the budget still join, so a paragraph in many pieces keeps
/// its text.
#[test]
fn runs_join_when_their_links_are_left_out() {
    let link = "x".repeat(LOW_LIMIT + 1);
    let text = "a<text:span>b</text:span>".repeat(3);
    let (p, cut) = import_low(&package(
        "<x/>",
        &page(
            "",
            &format!(
                r#"<draw:frame {FRAME}><draw:text-box><text:p><text:a xlink:href="{link}">{text}</text:a></text:p></draw:text-box></draw:frame>"#
            ),
        ),
    ));
    let runs = &p.slides[0].shapes[0].text.as_ref().expect("text").paragraphs[0].runs;
    assert_eq!(runs.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(), ["ababab"]);
    assert!(!cut.is_empty());
}

/// Each direction as LibreOffice names it when it saves the same transition for PowerPoint.
#[test]
fn slides_move_the_way_libreoffice_moves_them() {
    for (kind, smil, reverse) in [("push", "pushWipe", ""), ("cover", "slideWipe", ""), ("uncover", "slideWipe", r#" smil:direction="reverse""#)] {
        for (from, to) in [("fromLeft", "r"), ("fromRight", "l"), ("fromTop", "d"), ("fromBottom", "u")] {
            let style = format!(
                r#"<style:style style:name="t" style:family="drawing-page"><style:drawing-page-properties smil:type="{smil}" smil:subtype="{from}"{reverse}/></style:style>"#
            );
            let xml = page(&style, "").replacen("<draw:page", r#"<draw:page draw:style-name="t""#, 1);
            let p = import(&package("<x/>", &xml)).expect("import");
            let t = p.slides[0].transition.as_ref().expect("transition");
            assert_eq!((t.kind.as_str(), t.option.as_str()), (kind, to), "{from}");
        }
    }
}

#[test]
fn white_space_collapses_across_elements_and_other_spaces_stay() {
    let text = |xml: &str| {
        let p = import_page("", &format!("<draw:frame {FRAME}><draw:text-box><text:p>{xml}</text:p></draw:text-box></draw:frame>"));
        p.slides[0].shapes[0].text.as_ref().expect("text").text()
    };
    assert_eq!(text("a <text:span> b</text:span>\n <text:a xlink:href=\"x:y\">\tc</text:a>"), "a b c");
    assert_eq!(text("a <text:s/> b"), "a   b", "a written space is one of its own");
    assert_eq!(text("10&#160;km\u{2003}\u{a0} wide"), "10\u{a0}km\u{2003}\u{a0} wide");
}

/// A master's footer is copied onto every slide that shows it.
#[test]
fn footers_cannot_outgrow_their_budget() {
    let deck = |footer: &str, decl: &str, slides: usize| {
        let styles = format!(
            r#"<office:document-styles {NS}><office:master-styles><style:master-page style:name="M"><draw:frame presentation:class="footer" {FRAME}><draw:text-box><text:p>{footer}</text:p></draw:text-box></draw:frame></style:master-page></office:master-styles></office:document-styles>"#
        );
        let slide = r#"<draw:page draw:master-page-name="M" presentation:use-footer-name="f"/>"#.repeat(slides);
        let content = format!(
            r#"<office:document-content {NS}><office:body><office:presentation><presentation:footer-decl presentation:name="f">{decl}</presentation:footer-decl>{slide}</office:presentation></office:body></office:document-content>"#
        );
        let (p, cut) = import_low(&package(&styles, &content));
        assert_eq!(p.slides.len(), slides);
        let texts: Vec<usize> = p.slides.iter().flat_map(|s| &s.shapes).filter_map(|s| s.text.as_ref()).map(|t| t.text().len()).collect();
        (texts.len(), texts.iter().sum::<usize>(), cut)
    };
    let long = "f".repeat(20_000);
    for (footer, decl) in [(long.as_str(), ""), ("short", long.as_str())] {
        let (_, bytes, cut) = deck(footer, decl, 500);
        assert!((1..=LOW_LIMIT).contains(&bytes) && !cut.is_empty(), "{bytes} bytes: {cut:?}");
    }
    let (shown, _, cut) = deck("short", "", 100);
    assert!(shown == 100 && cut.is_empty(), "{shown} footers: {cut:?}");
}

#[test]
fn files_past_the_size_limit_are_reported() {
    let styles = |pad: usize| format!("<office:document-styles {NS}><!--{}--></office:document-styles>", "x".repeat(pad));
    let cut = |pad: usize| import_low(&package(&styles(pad), &page("", ""))).1;
    assert!(cut(10).is_empty());
    assert!(!cut(16 * LOW_LIMIT).is_empty());
}

/// Cell text takes the cell's, row's or template's look, under what its paragraphs and spans say.
#[test]
fn cell_text_takes_the_look_of_its_cell() {
    let style = |name: &str, family: &str, props: &str| {
        format!(r#"<style:style style:name="{name}" style:family="{family}"><style:text-properties {props}/></style:style>"#)
    };
    let styles = [
        r##"<style:default-style style:family="paragraph"><style:text-properties fo:color="#111111" fo:font-size="30pt"/></style:default-style>"##
            .to_string(),
        style("white", "table-cell", r##"fo:color="#ffffff" fo:font-weight="bold" fo:background-color="#00ff00""##),
        style("small", "table-cell", r#"fo:font-size="10pt""#),
        style("P", "paragraph", r##"fo:color="#ff0000" fo:font-size="50%""##),
        style("T", "text", r#"fo:font-weight="normal""#),
    ]
    .concat();
    let cells = r#"<table:table-cell table:style-name="white"><text:p>a</text:p><text:p text:style-name="P">b<text:span text:style-name="T">c</text:span></text:p></table:table-cell><table:table-cell><text:p text:style-name="P">d</text:p></table:table-cell>"#;
    let p = import_page(
        &styles,
        &format!(
            r#"<draw:frame {FRAME}><table:table><table:table-row table:default-cell-style-name="small">{cells}</table:table-row></table:table></draw:frame>"#
        ),
    );
    let t = first_table(&p);
    let props = |cell: usize, para: usize, run: usize| t.rows[0].cells[cell].text.paragraphs[para].runs[run].props.clone();
    let color = |hex: &str| Some(Fill::solid(craft_pptx::ColorRef::rgb(craft_pptx::Rgba::from_hex(hex).expect("colour"))));
    let a = props(0, 0, 0);
    assert_eq!((a.fill, a.bold, a.size, a.highlight), (color("ffffff"), Some(true), Some(30.0), None));
    let (b, c) = (props(0, 1, 0), props(0, 1, 1));
    assert_eq!((b.fill, b.bold, b.size), (color("ff0000"), Some(true), Some(15.0)));
    assert_eq!((c.fill, c.bold), (color("ff0000"), Some(false)));
    assert_eq!(props(1, 0, 0).size, Some(5.0), "half of the row's own size");

    // From the column, and from the table's template.
    let template = r#"<table:table-template table:name="TT"><table:first-row table:style-name="white"/><table:body table:style-name="small"/></table:table-template>"#;
    let row = "<table:table-row><table:table-cell><text:p>a</text:p></table:table-cell><table:table-cell><text:p>b</text:p></table:table-cell></table:table-row>";
    let table = |attrs: &str, columns: &str| {
        let xml = format!("<draw:frame {FRAME}><table:table {attrs}>{columns}{row}{row}</table:table></draw:frame>");
        let t = first_table(&import_page(&format!("{styles}{template}"), &xml)).clone();
        move |r: usize, c: usize| t.rows[r].cells[c].text.paragraphs[0].runs[0].props.clone()
    };
    let by_column = table("", r#"<table:table-column/><table:table-column table:default-cell-style-name="white"/>"#);
    assert_eq!((by_column(0, 0).fill, by_column(0, 1).fill), (color("111111"), color("ffffff")));
    let by_template = table(r#"table:template-name="TT" table:use-first-row-styles="true""#, "");
    assert_eq!((by_template(0, 0).bold, by_template(1, 0).bold), (Some(true), None));
    assert_eq!((by_template(0, 0).size, by_template(1, 0).size), (Some(30.0), Some(10.0)));
}

/// Style values are copied to every cell and paragraph they apply to, so overlong ones are not kept.
#[test]
fn overlong_style_values_are_left_out() {
    let import = |font: &str, name: &str| {
        let style = format!(
            r#"<style:style style:name="{name}" style:family="table-cell"><style:text-properties style:font-name="{font}" fo:font-size="10pt"/></style:style>"#
        );
        let body = format!(
            r#"<draw:frame {FRAME}><table:table><table:table-row table:default-cell-style-name="{name}"><table:table-cell><text:p>a</text:p></table:table-cell></table:table-row></table:table></draw:frame>"#
        );
        let (p, cut) = import_report(&package("<x/>", &page(&style, &body))).expect("import");
        let run = first_table(&p).rows[0].cells[0].text.paragraphs[0].runs[0].clone();
        assert_eq!(run.text, "a");
        (run.props.font, run.props.size, cut.is_empty())
    };
    let long = "x".repeat(100_000);
    assert_eq!(import("Serif", "S"), (Some("Serif".into()), Some(10.0), true));
    assert_eq!(import(&long, "S"), (None, Some(10.0), false), "the style's other values stay");
    assert_eq!(import("Serif", &long), (None, None, false));
}

/// However many cells name a style, none of them copies its overlong value.
#[test]
fn many_cells_copy_no_overlong_style_value() {
    const CELLS: usize = 2_000;
    let fonts = |bytes: usize| {
        let font = "x".repeat(bytes);
        let style = format!(
            r#"<style:style style:name="S" style:family="table-cell"><style:text-properties style:font-name="{font}" fo:font-size="10pt"/></style:style>"#
        );
        let row = r#"<table:table-row><table:table-cell table:style-name="S"><text:p>a</text:p></table:table-cell></table:table-row>"#;
        let tables = format!("<draw:frame {FRAME}><table:table>{}</table:table></draw:frame>", row.repeat(CELLS / 4)).repeat(4);
        let (p, cut) = import_report(&package("<x/>", &page(&style, &tables))).expect("import");
        let tables = p.slides[0].shapes.iter().filter_map(|s| if let ShapeKind::Table(t) = &s.kind { Some(t) } else { None });
        let runs: Vec<_> = tables.flat_map(|t| &t.rows).map(|r| r.cells[0].text.paragraphs[0].runs[0].clone()).collect();
        assert_eq!(runs.len(), CELLS);
        assert!(runs.iter().all(|r| r.text == "a" && r.props.size == Some(10.0)), "every cell keeps the rest of its style");
        (runs.iter().filter_map(|r| r.props.font.as_ref()).map(|f| f.len()).sum::<usize>(), cut.is_empty())
    };
    assert_eq!(fonts(1_024), (CELLS * 1_024, true), "the longest value kept");
    assert_eq!(fonts(1_025), (0, false));
    assert_eq!(fonts(1_000_000), (0, false));
}

/// Text under an overlong link address stays, without the link, and the cut is reported.
#[test]
fn overlong_link_addresses_are_left_out() {
    let import = |bytes: usize| {
        let url = "u".repeat(bytes);
        let link = format!(r#"<text:p>a<text:a xlink:href="{url}">b<text:span>c</text:span></text:a></text:p>"#);
        let cell = format!("<table:table><table:table-row><table:table-cell>{link}</table:table-cell></table:table-row></table:table>");
        let (p, cut) =
            report(&format!("<draw:frame {FRAME}><draw:text-box>{link}</draw:text-box></draw:frame><draw:frame {FRAME}>{cell}</draw:frame>"));
        let linked = |t: &craft_pptx::text::TextBody| {
            assert_eq!(t.text(), "abc");
            t.paragraphs[0].runs.iter().filter(|r| r.props.link.is_some()).map(|r| r.text.as_str()).collect::<String>()
        };
        let text = p.slides[0].shapes.iter().find_map(|s| s.text.as_ref()).expect("text");
        (linked(text), linked(&first_table(&p).rows[0].cells[0].text), cut.is_empty())
    };
    assert_eq!(import(4_096), ("bc".into(), "bc".into(), true));
    assert_eq!(import(4_097), (String::new(), String::new(), false));
}

/// `#name` links in table cells go to the slide of that name, or away when there is none.
#[test]
fn slide_links_in_table_cells_find_their_slide() {
    use craft_pptx::text::Action;
    let cell = |to: &str| format!(r##"<table:table-cell><text:p><text:a xlink:href="{to}">a</text:a></text:p></table:table-cell>"##);
    let cells = ["#P", "#none", "https://example.org"].map(cell).concat();
    let (p, _) = report(&format!("<draw:frame {FRAME}><table:table><table:table-row>{cells}</table:table-row></table:table></draw:frame>"));
    let links: Vec<_> =
        first_table(&p).rows[0].cells.iter().map(|c| c.text.paragraphs[0].runs[0].props.link.as_ref().map(|l| l.action.clone())).collect();
    assert_eq!(links, [Some(Action::Slide { slide: p.slides[0].id }), None, Some(Action::Url { url: "https://example.org".into() })]);
}

/// A group counts towards the shape limit along with its children.
#[test]
fn a_group_takes_its_place_before_its_children() {
    fn count(shapes: &[craft_pptx::Shape]) -> usize {
        shapes.iter().map(|s| 1 + if let ShapeKind::Group { children, .. } = &s.kind { count(children) } else { 0 }).sum()
    }
    let import = |rects: usize| {
        let rect = r#"<draw:rect svg:x="0cm" svg:y="0cm" svg:width="1cm" svg:height="1cm"/>"#;
        let (p, cut) = report(&format!("<draw:g>{}</draw:g>", rect.repeat(rects)));
        (count(&p.slides[0].shapes), cut.is_empty())
    };
    assert_eq!(import(19_999), (20_000, true));
    assert_eq!(import(20_000), (20_000, false));
}

/// A list level takes its first definition, whatever else the style holds.
#[test]
fn list_levels_take_their_first_definition() {
    let level = |n: &str, c: &str| format!(r#"<text:list-level-style-bullet text:level="{n}" text:bullet-char="{c}"/>"#);
    let other = "<text:other/>".repeat(1_000);
    let styles =
        format!(r#"<text:list-style style:name="L">{other}{}</text:list-style>"#, [level("02", "x"), level("2", "b"), level("2", "c")].concat());
    let body = format!(
        r#"<draw:frame {FRAME}><draw:text-box><text:list text:style-name="L"><text:list-item><text:p>one</text:p><text:list><text:list-item><text:p>two</text:p></text:list-item></text:list></text:list-item></text:list></draw:text-box></draw:frame>"#
    );
    let p = import_page(&styles, &body);
    let paras = &p.slides[0].shapes[0].text.as_ref().expect("text").paragraphs;
    let bullets: Vec<_> = paras.iter().map(|q| q.props.bullet.clone()).collect();
    use craft_pptx::text::Bullet;
    assert_eq!(bullets, [Some(Bullet::None), Some(Bullet::Char { char: "b".into() })]);
}

/// A transition sound left out for the length of its path is reported.
#[test]
fn overlong_sound_paths_are_reported() {
    let import = |path_len: usize| {
        let path = format!("{}.wav", "s".repeat(path_len - 4));
        let style = format!(
            r#"<style:style style:name="dp" style:family="drawing-page"><style:drawing-page-properties smil:type="fade"><presentation:sound xlink:href="{path}"/></style:drawing-page-properties></style:style>"#
        );
        let content = page(&style, "").replace("<draw:page ", r#"<draw:page draw:style-name="dp" "#);
        let (p, cut) = import_report(&package_with("<x/>", &content, &[(&path, "RIFF")])).expect("import");
        (p.slides[0].transition.as_ref().expect("transition").sound.is_some(), cut.is_empty())
    };
    assert_eq!(import(1_024), (true, true));
    assert_eq!(import(1_025), (false, false));
}

/// A slide whose own transition sound is left out doesn't play its parent style's.
#[test]
fn overlong_sound_paths_do_not_fall_back_to_the_parent() {
    let import = |path: Option<&str>| {
        let style = |name: &str, parent: &str, sound: &str| {
            format!(
                r#"<style:style style:name="{name}" style:family="drawing-page"{parent}><style:drawing-page-properties smil:type="fade">{sound}</style:drawing-page-properties></style:style>"#
            )
        };
        let sound = |path: &str| format!(r#"<presentation:sound xlink:href="{path}"/>"#);
        let own = path.map(sound).unwrap_or_default();
        let styles = style("base", "", &sound("base.wav")) + &style("dp", r#" style:parent-style-name="base""#, &own);
        let content = page(&styles, "").replace("<draw:page ", r#"<draw:page draw:style-name="dp" "#);
        let (p, cut) = import_report(&package_with("<x/>", &content, &[("base.wav", "RIFF")])).expect("import");
        (p.slides[0].transition.as_ref().expect("transition").sound.is_some(), cut.is_empty())
    };
    assert_eq!(import(None), (true, true), "the parent's sound");
    assert_eq!(import(Some(&"s".repeat(1_025))), (false, false));
}
