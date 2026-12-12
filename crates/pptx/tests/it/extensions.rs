//! Extensions an app keeps on paragraphs, runs, tables and shapes (`a:extLst` children the
//! model doesn't read) survive writing and reading.

use super::common;

use std::sync::Arc;

use craft_pptx::table::{Cell, Table};
use craft_pptx::text::{Paragraph, Run, RunProps, TextBody};
use craft_pptx::{Presentation, Shape, ShapeId, ShapeKind, Xfrm};

const SLIDE: &str = "ppt/slides/slide1.xml";

/// One kept extension whose payload is `<t:data v="{tag}"/>`.
fn ext(tag: &str) -> String {
    format!(
        r#"<a:ext xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" uri="{{11111111-2222-3333-4444-555555555555}}"><t:data xmlns:t="urn:test" v="{tag}"/></a:ext>"#
    )
}

fn add(p: &mut Presentation, mut s: Shape) {
    s.id = ShapeId(p.alloc_id().unwrap());
    Arc::make_mut(&mut p.slides[0]).shapes.push(s);
}

/// A deck whose paragraph, run, end-of-paragraph run, table, shape and group all carry one
/// extension, each tagged with where it belongs.
fn deck_with_extensions() -> Presentation {
    let mut p = common::deck();
    let mut para = Paragraph::default();
    para.props.raw_ext = Some(ext("para"));
    para.end_props.raw_ext = Some(ext("end").into());
    para.runs.push(Run::with("Hi", RunProps { raw_ext: Some(ext("run").into()), ..Default::default() }));
    let mut text = TextBody::from_text("");
    text.paragraphs = vec![para];
    add(&mut p, Shape { xfrm: Some(Xfrm::new(0.0, 0.0, 100.0, 50.0)), text: Some(text), raw_ext: Some(ext("shape")), ..Default::default() });
    let table = Table {
        cols: vec![72.0],
        rows: vec![craft_pptx::table::Row { height: 20.0, cells: vec![Cell::new("x")] }],
        raw_ext: Some(ext("table")),
        ..Default::default()
    };
    add(&mut p, Shape { xfrm: Some(Xfrm::new(0.0, 60.0, 72.0, 20.0)), kind: ShapeKind::Table(table), ..Default::default() });
    let child = Shape { id: ShapeId(p.alloc_id().unwrap()), xfrm: Some(Xfrm::new(0.0, 100.0, 10.0, 10.0)), ..Default::default() };
    let group = ShapeKind::Group { children: vec![child], child: Xfrm::new(0.0, 100.0, 10.0, 10.0) };
    add(&mut p, Shape { xfrm: Some(Xfrm::new(0.0, 100.0, 10.0, 10.0)), kind: group, raw_ext: Some(ext("group")), ..Default::default() });
    p
}

/// The text of the element `tag` (first occurrence after `after`) in `xml`.
fn element<'a>(xml: &'a str, after: &str, tag: &str) -> &'a str {
    let from = xml.find(after).unwrap_or_else(|| panic!("{after} in {xml}"));
    let start = from + xml[from..].find(&format!("<{tag}")).unwrap_or_else(|| panic!("{tag} in {xml}"));
    let end = start + xml[start..].find(&format!("</{tag}>")).unwrap_or_else(|| panic!("</{tag}> in {xml}"));
    &xml[start..end]
}

#[test]
fn each_element_writes_its_kept_extension_inside_itself_as_its_last_child() {
    let xml = common::part(&common::export(&deck_with_extensions()), SLIDE);
    common::assert_prefixes_bound(SLIDE, xml.as_bytes());
    for (tag, v) in [("a:pPr", "para"), ("a:rPr", "run"), ("a:endParaRPr", "end"), ("a:tblPr", "table")] {
        let el = element(&xml, "<p:sld", tag);
        assert!(el.contains(&format!(r#"v="{v}""#)) && el.trim_end().ends_with("</a:extLst>"), "{tag}: {el}");
    }
    assert!(element(&xml, "<p:sp>", "p:cNvPr").contains(r#"v="shape""#), "{xml}");
    assert!(element(&xml, "<p:grpSp>", "p:cNvPr").contains(r#"v="group""#), "{xml}");
}

#[test]
fn kept_extensions_survive_two_saves() {
    let once = common::export(&deck_with_extensions());
    let twice = common::export(&common::import(&once));
    assert_eq!(common::part(&once, SLIDE), common::part(&twice, SLIDE));
    let p = common::import(&twice);
    let shapes = &p.slides[0].shapes;
    let text = shapes.iter().find_map(|s| s.text.as_ref()).unwrap();
    let para = &text.paragraphs[0];
    let has = |r: Option<&str>, v: &str| r.is_some_and(|r| r.contains(&format!(r#"v="{v}""#)));
    assert!(
        has(para.props.raw_ext.as_deref(), "para")
            && has(para.runs[0].props.raw_ext.as_deref(), "run")
            && has(para.end_props.raw_ext.as_deref(), "end"),
        "{para:?}"
    );
    assert!(shapes.iter().any(|s| has(s.raw_ext.as_deref(), "shape")));
    assert!(shapes.iter().any(|s| s.is_group() && has(s.raw_ext.as_deref(), "group")));
    assert!(shapes.iter().any(|s| matches!(&s.kind, ShapeKind::Table(t) if has(t.raw_ext.as_deref(), "table"))));
}

#[test]
fn a_decorative_shape_keeps_its_other_extensions_beside_the_flag() {
    let mut p = common::deck();
    add(&mut p, Shape { xfrm: Some(Xfrm::new(0.0, 0.0, 10.0, 10.0)), decorative: true, raw_ext: Some(ext("shape")), ..Default::default() });
    let back = common::import(&common::export(&p));
    let s = back.slides[0].shapes.last().unwrap();
    assert!(s.decorative);
    let raw = s.raw_ext.as_deref().unwrap_or_default();
    assert!(raw.contains(r#"v="shape""#) && !raw.contains("decorative"), "{raw}");
}

#[test]
fn a_shapes_extension_holding_a_relationship_id_is_dropped_on_read() {
    let mut p = common::deck();
    add(&mut p, Shape { xfrm: Some(Xfrm::new(0.0, 0.0, 10.0, 10.0)), raw_ext: Some(ext("shape")), ..Default::default() });
    let pptx = common::export(&p);
    let doc = common::rewrite(
        &pptx,
        |n, data| {
            if n != SLIDE {
                return Some(data.to_vec());
            }
            Some(String::from_utf8(data.to_vec()).unwrap().replace(r#"v="shape""#, r#"r:embed="rId1""#).into_bytes())
        },
        &[],
    );
    assert_eq!(common::import(&doc).slides[0].shapes.last().unwrap().raw_ext, None);
}

#[test]
fn a_prefix_declared_on_the_extension_list_stays_declared_on_the_kept_extension() {
    let pptx = common::export(&deck_with_extensions());
    let doc = common::rewrite(
        &pptx,
        |n, data| {
            if n != SLIDE {
                return Some(data.to_vec());
            }
            let xml = String::from_utf8(data.to_vec()).unwrap();
            Some(xml.replace(r#" xmlns:t="urn:test""#, "").replace("<a:extLst>", r#"<a:extLst xmlns:t="urn:test">"#).into_bytes())
        },
        &[],
    );
    let xml = common::part(&common::export(&common::import(&doc)), SLIDE);
    common::assert_prefixes_bound(SLIDE, xml.as_bytes());
    for v in ["para", "run", "end", "table", "shape", "group"] {
        assert!(xml.contains(&format!(r#"v="{v}""#)), "{v}: {xml}");
    }
}

#[test]
fn a_default_namespace_declared_on_the_extension_list_stays_declared_on_the_kept_extension() {
    let pptx = common::export(&deck_with_extensions());
    let doc = common::rewrite(
        &pptx,
        |n, data| {
            if n != SLIDE {
                return Some(data.to_vec());
            }
            let xml = String::from_utf8(data.to_vec()).unwrap();
            Some(xml.replace(r#"<t:data xmlns:t="urn:test" "#, "<data ").replace("<a:extLst>", r#"<a:extLst xmlns="urn:test">"#).into_bytes())
        },
        &[],
    );
    let xml = common::part(&common::export(&common::import(&doc)), SLIDE);
    for v in ["para", "run", "end", "table", "shape", "group"] {
        let at = xml.find(&format!(r#"v="{v}""#)).unwrap_or_else(|| panic!("{v}: {xml}"));
        let ext = &xml[xml[..at].rfind("<a:ext ").unwrap()..at];
        assert!(ext.contains(r#"xmlns="urn:test""#), "{v}: {ext}");
    }
}

#[test]
fn a_deck_without_kept_extensions_writes_no_extension_list_in_its_text_or_tables() {
    let mut p = deck_with_extensions();
    let slide = Arc::make_mut(&mut p.slides[0]);
    for s in &mut slide.shapes {
        s.raw_ext = None;
        if let ShapeKind::Table(t) = &mut s.kind {
            t.raw_ext = None;
        }
        for para in s.text.iter_mut().flat_map(|t| t.paragraphs.iter_mut()) {
            para.props.raw_ext = None;
            para.end_props.raw_ext = None;
            para.runs.iter_mut().for_each(|r| r.props.raw_ext = None);
        }
    }
    let xml = common::part(&common::export(&p), SLIDE);
    assert!(!xml.contains("a:extLst"), "{xml}");
}

#[test]
fn a_prefix_declared_only_on_the_slide_root_stays_declared_on_the_kept_extension() {
    let pptx = common::export(&deck_with_extensions());
    let doc = common::rewrite(
        &pptx,
        |n, data| {
            if n != SLIDE {
                return Some(data.to_vec());
            }
            let xml = String::from_utf8(data.to_vec()).unwrap();
            Some(xml.replace(r#" xmlns:t="urn:test""#, "").replacen("<p:sld ", r#"<p:sld xmlns:t="urn:test" "#, 1).into_bytes())
        },
        &[],
    );
    let back = common::import(&doc);
    let para = &back.slides[0].shapes.iter().find_map(|s| s.text.as_ref()).unwrap().paragraphs[0];
    let raw = para.runs[0].props.raw_ext.as_deref().unwrap_or_default();
    assert!(raw.contains(r#"xmlns:t="urn:test""#) && raw.contains(r#"v="run""#), "{raw}");
    let xml = common::part(&common::export(&back), SLIDE);
    common::assert_prefixes_bound(SLIDE, xml.as_bytes());
    for v in ["para", "run", "end", "table", "shape", "group"] {
        assert!(xml.contains(&format!(r#"v="{v}""#)), "{v}: {xml}");
    }
}

#[test]
fn declarations_copied_from_extension_lists_stay_within_the_parts_namespace_budget() {
    // Each run's list declares many long namespaces once, and every extension in it uses all of
    // them, so copying them onto each kept extension multiplies the list's size.
    const PREFIXES: usize = 48;
    const EXTS: usize = 16;
    const RUNS: usize = 24;
    let long = format!("urn:{}", "n".repeat(2000));
    let mut p = common::deck();
    let mut para = Paragraph::default();
    for _ in 0..RUNS {
        para.runs.push(Run::with("x", RunProps { raw_ext: Some(ext("run").into()), ..Default::default() }));
    }
    let mut text = TextBody::from_text("");
    text.paragraphs = vec![para];
    add(&mut p, Shape { xfrm: Some(Xfrm::new(0.0, 0.0, 100.0, 50.0)), text: Some(text), ..Default::default() });
    let decls: String = (0..PREFIXES).map(|i| format!(r#" xmlns:u{i}="{long}{i}""#)).collect();
    let uses: String = (0..PREFIXES).map(|i| format!("<u{i}:x/>")).collect();
    let more = format!(r#"<a:ext uri="{{11111111-2222-3333-4444-555555555555}}">{uses}</a:ext>"#).repeat(EXTS);
    let doc = common::rewrite(
        &common::export(&p),
        |n, data| {
            if n != SLIDE {
                return Some(data.to_vec());
            }
            let xml = String::from_utf8(data.to_vec()).unwrap();
            Some(xml.replace("<a:extLst>", &format!("<a:extLst{decls}>")).replace("</a:extLst>", &format!("{more}</a:extLst>")).into_bytes())
        },
        &[],
    );
    let back = common::import(&doc);
    let para = &back.slides[0].shapes.iter().find_map(|s| s.text.as_ref()).unwrap().paragraphs[0];
    let copied: usize = para.runs.iter().filter_map(|r| r.props.raw_ext.as_deref()).map(|r| r.matches(long.as_str()).count() * long.len()).sum();
    assert!(copied > 0, "some declarations are copied");
    assert!(copied <= craft_drawingml::xmlx::MAX_COPIED_NS_BYTES, "{copied} bytes of declarations copied");
}
