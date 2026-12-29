//! Text boxes and arrows drawn over a chart, in a part of their own (`c:userShapes`).

use super::common;

use std::sync::Arc;

use common::{deck, export, import, rewrite};
use craft_pptx::chart::Chart;
use craft_pptx::{Shape, ShapeId, ShapeKind, Xfrm};

const OVER: &str = r#"<c:userShapes xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:cdr="http://schemas.openxmlformats.org/drawingml/2006/chartDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><cdr:relSizeAnchor><cdr:from><cdr:x>0.5</cdr:x><cdr:y>0.25</cdr:y></cdr:from><cdr:to><cdr:x>0.75</cdr:x><cdr:y>0.5</cdr:y></cdr:to><cdr:sp><cdr:nvSpPr><cdr:cNvPr id="2" name="Note"/><cdr:cNvSpPr txBox="1"/></cdr:nvSpPr><cdr:spPr><a:xfrm><a:off x="1" y="2"/><a:ext cx="3" cy="4"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></cdr:spPr><cdr:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang="en"/><a:t>Best year</a:t></a:r></a:p></cdr:txBody></cdr:sp></cdr:relSizeAnchor><cdr:absSizeAnchor><cdr:from><cdr:x>0</cdr:x><cdr:y>0</cdr:y></cdr:from><cdr:ext cx="127000" cy="254000"/><cdr:cxnSp><cdr:nvCxnSpPr><cdr:cNvPr id="3" name="Arrow"/><cdr:cNvCxnSpPr/></cdr:nvCxnSpPr><cdr:spPr><a:xfrm flipV="1"><a:off x="0" y="0"/><a:ext cx="127000" cy="254000"/></a:xfrm><a:prstGeom prst="line"><a:avLst/></a:prstGeom></cdr:spPr></cdr:cxnSp></cdr:absSizeAnchor></c:userShapes>"#;

fn pptx() -> Vec<u8> {
    let mut p = deck();
    let kind = ShapeKind::Chart(Box::new(Chart::sample(Default::default())));
    let chart = Shape { id: ShapeId(9), name: "Sales".into(), xfrm: Some(Xfrm::new(10.0, 20.0, 400.0, 200.0)), kind, ..Default::default() };
    Arc::make_mut(&mut p.slides[0]).shapes.push(chart);
    let rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId77" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/chartUserShapes" Target="../drawings/drawing1.xml"/></Relationships>"#;
    rewrite(
        &export(&p),
        |name, data| {
            let s = String::from_utf8_lossy(data);
            Some(match name {
                "ppt/charts/chart1.xml" => s.replace("</c:chartSpace>", r#"<c:userShapes r:id="rId77"/></c:chartSpace>"#).into_bytes(),
                "ppt/charts/_rels/chart1.xml.rels" => return None,
                "[Content_Types].xml" => s
                    .replace(
                        "</Types>",
                        r#"<Override PartName="/ppt/drawings/drawing1.xml" ContentType="application/vnd.openxmlformats-officedocument.drawingml.chartshapes+xml"/></Types>"#,
                    )
                    .into_bytes(),
                _ => data.to_vec(),
            })
        },
        &[("ppt/drawings/drawing1.xml", OVER), ("ppt/charts/_rels/chart1.xml.rels", rels)],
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
