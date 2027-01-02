//! Text boxes and arrows drawn over a chart, in a part of their own (`c:userShapes`).

use super::common;

use std::sync::Arc;

use common::{deck, export, import, rewrite};
use craft_pptx::chart::Chart;
use craft_pptx::{Shape, ShapeId, ShapeKind, Xfrm};

const OVER: &str = r#"<c:userShapes xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:cdr="http://schemas.openxmlformats.org/drawingml/2006/chartDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><cdr:relSizeAnchor><cdr:from><cdr:x>0.5</cdr:x><cdr:y>0.25</cdr:y></cdr:from><cdr:to><cdr:x>0.75</cdr:x><cdr:y>0.5</cdr:y></cdr:to><cdr:sp><cdr:nvSpPr><cdr:cNvPr id="2" name="Note"/><cdr:cNvSpPr txBox="1"/></cdr:nvSpPr><cdr:spPr><a:xfrm><a:off x="1" y="2"/><a:ext cx="3" cy="4"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></cdr:spPr><cdr:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang="en"/><a:t>Best year</a:t></a:r></a:p></cdr:txBody></cdr:sp></cdr:relSizeAnchor><cdr:absSizeAnchor><cdr:from><cdr:x>0</cdr:x><cdr:y>0</cdr:y></cdr:from><cdr:ext cx="127000" cy="254000"/><cdr:cxnSp><cdr:nvCxnSpPr><cdr:cNvPr id="3" name="Arrow"/><cdr:cNvCxnSpPr/></cdr:nvCxnSpPr><cdr:spPr><a:xfrm flipV="1"><a:off x="0" y="0"/><a:ext cx="127000" cy="254000"/></a:xfrm><a:prstGeom prst="line"><a:avLst/></a:prstGeom></cdr:spPr></cdr:cxnSp></cdr:absSizeAnchor></c:userShapes>"#;

fn pptx() -> Vec<u8> {
    pptx_over(OVER, 1)
}

/// A deck with `charts` charts, all with the part `over` drawn over them.
fn pptx_over(over: &str, charts: usize) -> Vec<u8> {
    let mut p = deck();
    for k in 0..charts as u32 {
        let kind = ShapeKind::Chart(Box::new(Chart::sample(Default::default())));
        let chart = Shape { id: ShapeId(9 + k), name: "Sales".into(), xfrm: Some(Xfrm::new(10.0, 20.0, 400.0, 200.0)), kind, ..Default::default() };
        Arc::make_mut(&mut p.slides[0]).shapes.push(chart);
    }
    let names: Vec<String> = (1..=charts).map(|k| format!("ppt/charts/_rels/chart{k}.xml.rels")).collect();
    let rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId77" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/chartUserShapes" Target="../drawings/drawing1.xml"/></Relationships>"#;
    let mut extra = vec![("ppt/drawings/drawing1.xml", over)];
    extra.extend(names.iter().map(|n| (n.as_str(), rels)));
    rewrite(
        &export(&p),
        |name, data| {
            let s = String::from_utf8_lossy(data);
            Some(match name {
                n if n.starts_with("ppt/charts/chart") => s.replace("</c:chartSpace>", r#"<c:userShapes r:id="rId77"/></c:chartSpace>"#).into_bytes(),
                n if n.starts_with("ppt/charts/_rels/") => return None,
                "[Content_Types].xml" => s
                    .replace(
                        "</Types>",
                        r#"<Override PartName="/ppt/drawings/drawing1.xml" ContentType="application/vnd.openxmlformats-officedocument.drawingml.chartshapes+xml"/></Types>"#,
                    )
                    .into_bytes(),
                _ => data.to_vec(),
            })
        },
        &extra,
    )
}

fn sales(p: &craft_pptx::Presentation) -> &Shape {
    p.slides[0].shapes.iter().find(|s| s.name == "Sales").unwrap()
}

#[test]
fn what_is_drawn_over_a_chart_is_read() {
    let p = import(&pptx());
    let drawing = sales(&p).drawing.as_ref().expect("a drawing");
    let ShapeKind::Group { children, child } = &drawing.kind else { panic!("a group") };
    assert_eq!(*child, Xfrm::new(0.0, 0.0, 400.0, 200.0));
    let boxes: Vec<_> = children.iter().map(|c| c.xfrm.unwrap()).collect();
    assert_eq!(boxes, [Xfrm::new(200.0, 50.0, 100.0, 50.0), Xfrm { flip_v: true, ..Xfrm::new(0.0, 0.0, 10.0, 20.0) }]);
    assert_eq!(children[0].text.as_ref().unwrap().paragraphs[0].text(), "Best year");
}

/// The shapes are only for showing: a save writes the part they came in, once, and none on the slide.
#[test]
fn a_save_keeps_the_part_they_came_in() {
    let first = import(&pptx());
    let saved = export(&first);
    let found = std::cell::Cell::new(0);
    rewrite(
        &saved,
        |name, data| {
            let s = String::from_utf8_lossy(data);
            found.set(found.get() + usize::from(s.contains("Best year")));
            assert!(!s.contains("Best year") || name.starts_with("ppt/drawings/"), "{name}");
            Some(data.to_vec())
        },
        &[],
    );
    assert_eq!(found.get(), 1);
    assert_eq!(sales(&first).drawing, sales(&import(&saved)).drawing);
}

/// `inner` between two points of the chart.
fn anchored(inner: &str) -> String {
    format!(
        "<cdr:relSizeAnchor><cdr:from><cdr:x>0</cdr:x><cdr:y>0</cdr:y></cdr:from><cdr:to><cdr:x>1</cdr:x><cdr:y>1</cdr:y></cdr:to>{inner}</cdr:relSizeAnchor></c:userShapes>"
    )
}

const BOX: &str = r#"<cdr:sp><cdr:nvSpPr><cdr:cNvPr id="7" name="Box"/><cdr:cNvSpPr/></cdr:nvSpPr><cdr:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="127000" cy="127000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></cdr:spPr></cdr:sp>"#;

fn drawn(over: &str) -> Vec<Shape> {
    match &sales(&import(&pptx_over(over, 1))).drawing.as_ref().expect("a drawing").kind {
        ShapeKind::Group { children, .. } => children.clone(),
        _ => panic!("a group"),
    }
}

#[test]
fn a_group_over_a_chart_has_no_pictures_and_no_ids() {
    let pic = r#"<cdr:pic><cdr:nvPicPr><cdr:cNvPr id="8" name="Photo"/><cdr:cNvPicPr/></cdr:nvPicPr><cdr:blipFill/><cdr:spPr/></cdr:pic>"#;
    let head = |id: u32| {
        format!(
            r#"<cdr:nvGrpSpPr><cdr:cNvPr id="{id}" name="G"/><cdr:cNvGrpSpPr/></cdr:nvGrpSpPr><cdr:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="127000" cy="127000"/><a:chOff x="0" y="0"/><a:chExt cx="127000" cy="127000"/></a:xfrm></cdr:grpSpPr>"#
        )
    };
    let group = format!("<cdr:grpSp>{}<cdr:grpSp>{}{BOX}{pic}</cdr:grpSp>{pic}</cdr:grpSp>", head(5), head(6));
    let shapes = drawn(&OVER.replace("</c:userShapes>", &anchored(&group)));
    let outer = shapes.last().unwrap();
    let inner = &outer.children()[0];
    assert_eq!((outer.children().len(), inner.children().len()), (1, 1));
    assert_eq!([outer.id, inner.id, inner.children()[0].id], [ShapeId(0); 3]);
}

#[test]
fn a_shape_in_alternate_content_is_drawn_once() {
    let mc = r#"xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006""#;
    let both = format!(
        r#"<mc:AlternateContent {mc}><mc:Choice Requires="nope">{BOX}{BOX}</mc:Choice><mc:Fallback>{BOX}</mc:Fallback></mc:AlternateContent>"#
    );
    assert_eq!(drawn(&OVER.replace("</c:userShapes>", &anchored(&both))).len(), 3);
}

#[test]
fn a_shape_without_an_end_is_left_out() {
    let far = anchored(BOX).replace("<cdr:x>1</cdr:x>", "<cdr:x>1e308</cdr:x>");
    let long = OVER.replace(r#"cx="127000" cy="254000"/><cdr:cxnSp>"#, r#"cx="NaN" cy="1"/><cdr:cxnSp>"#);
    assert_eq!(drawn(&long.replace("</c:userShapes>", &far)).len(), 1);
}

#[test]
fn what_is_drawn_over_all_the_charts_has_one_limit() {
    let many = OVER.replace("</c:userShapes>", &anchored(&BOX.repeat(9_000)));
    let p = import(&pptx_over(&many, 4));
    let charts: Vec<_> = p.slides[0].shapes.iter().filter(|s| s.name == "Sales").collect();
    assert!(charts.iter().all(|s| matches!(s.kind, ShapeKind::Chart(_))), "every chart is kept");
    let drawn: Vec<usize> = charts.iter().map(|s| s.drawing.as_ref().map_or(0, |d| d.children().len())).collect();
    assert_eq!(drawn.len(), 4);
    assert!((9_000..=20_000).contains(&drawn.iter().sum::<usize>()), "{drawn:?}");
    assert_eq!(drawn[3], 0);
}

#[test]
fn the_text_drawn_over_all_the_charts_has_one_limit() {
    let long = "lorem ipsum ".repeat(60_000);
    let p = import(&pptx_over(&OVER.replace("Best year", &long), 10));
    let charts: Vec<_> = p.slides[0].shapes.iter().filter(|s| s.name == "Sales").collect();
    assert!(charts.len() == 10 && charts.iter().all(|s| matches!(s.kind, ShapeKind::Chart(_))), "every chart is kept");
    let texts = charts.iter().filter_map(|c| c.drawing.as_ref()).flat_map(|d| d.children()).filter_map(|c| c.text.as_ref());
    let shown: usize = texts.flat_map(|t| &t.paragraphs).map(|p| p.text().len()).sum();
    assert!((long.len()..=2 << 20).contains(&shown), "{shown}");
    let last = charts[9].drawing.as_ref().unwrap();
    assert_eq!(last.children().iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Arrow"], "what has no text is still drawn");
}

/// Shapes cut from the last part read are told of as well, and once however many parts are cut.
#[test]
fn shapes_left_out_over_a_chart_are_told_of() {
    let told = |boxes: usize, charts: usize| {
        let many = OVER.replace("</c:userShapes>", &anchored(&BOX.repeat(boxes)));
        let warnings = craft_pptx::import_report(&pptx_over(&many, charts), &craft_pptx::Plain).unwrap().2;
        warnings.iter().filter(|w| w.contains("drawn over the charts")).count()
    };
    assert_eq!([told(10, 1), told(20_001, 1), told(9_000, 4)], [0, 1, 1]);
}
