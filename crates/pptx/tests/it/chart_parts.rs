//! The parts behind a chart.

use super::common;

use common::{bytes_of, deck, export, import, part, rewrite};
use craft_pptx::{Presentation, Shape, ShapeId, ShapeKind, Xfrm};

const OFF: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PKG: &str = "http://schemas.openxmlformats.org/package/2006/relationships";

fn rel(id: &str, kind: &str, target: &str, external: bool) -> String {
    let mode = if external { r#" TargetMode="External""# } else { "" };
    format!(r#"<Relationship Id="{id}" Type="{OFF}/{kind}" Target="{target}"{mode}/>"#)
}

/// A one-slide deck with `frame` on the slide, `rels` added to it and the `extra` parts.
fn with_frame(frame: &str, rels: &str, extra: &[(&str, &str)]) -> Vec<u8> {
    let base = export(&deck());
    rewrite(
        &base,
        |name, data| {
            let s = String::from_utf8_lossy(data);
            Some(match name {
                "ppt/slides/slide1.xml" => s.replace("</p:spTree>", &format!("{frame}</p:spTree>")).into_bytes(),
                "ppt/slides/_rels/slide1.xml.rels" => s.replace("</Relationships>", &format!("{rels}</Relationships>")).into_bytes(),
                "[Content_Types].xml" => s
                    .replacen(
                        "<Override",
                        r#"<Default Extension="png" ContentType="image/png"/><Default Extension="xlsx" ContentType="application/x-xlsx"/><Override"#,
                        1,
                    )
                    .into_bytes(),
                _ => data.to_vec(),
            })
        },
        extra,
    )
}

fn frame(uri: &str, inner: &str) -> String {
    format!(
        r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="9" name="Object"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x="0" y="0"/><a:ext cx="1270000" cy="1270000"/></p:xfrm><a:graphic><a:graphicData uri="{uri}">{inner}</a:graphicData></a:graphic></p:graphicFrame>"#
    )
}

fn rels_of(pptx: &[u8], name: &str) -> craft_opc::Rels {
    craft_opc::Package::open(pptx, &craft_pptx::LIMITS).unwrap().rels(name)
}

const CHART: &str = r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><c:clrMapOvr bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/><c:chart><c:plotArea><c:barChart><c:barDir val="col"/><c:ser><c:idx val="0"/><c:tx><c:strRef><c:f>Data!$C$4</c:f><c:strCache><c:ptCount val="1"/><c:pt idx="0"><c:v>Sales</c:v></c:pt></c:strCache></c:strRef></c:tx><c:cat><c:strRef><c:f>Data!$B$5:$B$6</c:f><c:strCache><c:ptCount val="2"/><c:pt idx="0"><c:v>North</c:v></c:pt><c:pt idx="1"><c:v>South</c:v></c:pt></c:strCache></c:strRef></c:cat><c:val><c:numRef><c:f>Data!$C$5:$C$6</c:f><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val="2"/><c:pt idx="0"><c:v>1</c:v></c:pt><c:pt idx="1"><c:v>2</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser><c:axId val="1"/><c:axId val="2"/></c:barChart><c:catAx><c:axId val="1"/><c:crossAx val="2"/></c:catAx><c:valAx><c:axId val="2"/><c:crossAx val="1"/></c:valAx></c:plotArea></c:chart><c:externalData r:id="rId7"><c:autoUpdate val="0"/></c:externalData></c:chartSpace>"#;

fn chart_deck() -> Presentation {
    let f = frame(
        "http://schemas.openxmlformats.org/drawingml/2006/chart",
        r#"<c:chart xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" r:id="rId90"/>"#,
    );
    let rels = format!(
        r#"<Relationships xmlns="{PKG}">{}{}</Relationships>"#,
        rel("rId7", "package", "../embeddings/book.xlsx", false),
        rel("rId8", "themeOverride", "../theme/themeOverride1.xml", false) + &rel("rId9", "hyperlink", "file:///C:/Children's%20data.xlsx", true)
    );
    import(&with_frame(
        &f,
        &rel("rId90", "chart", "../charts/chart1.xml", false),
        &[
            ("ppt/charts/chart1.xml", CHART),
            ("ppt/charts/_rels/chart1.xml.rels", &rels),
            ("ppt/embeddings/book.xlsx", "the workbook"),
            ("ppt/theme/themeOverride1.xml", "<a:themeOverride/>"),
        ],
    ))
}

fn edit(p: &mut Presentation, f: impl FnOnce(&mut craft_pptx::Chart)) {
    let slide = std::sync::Arc::make_mut(&mut p.slides[0]);
    let ShapeKind::Chart(c) = &mut slide.shapes[0].kind else { panic!("no chart") };
    f(c);
}

/// The chart part, and what its relationship of `kind` points at.
fn behind(out: &[u8], kind: &str) -> Vec<u8> {
    let rels = rels_of(out, "ppt/charts/chart1.xml");
    let r = rels.list.iter().find(|r| r.kind() == kind).unwrap_or_else(|| panic!("no {kind}"));
    bytes_of(out, &r.target)
}

#[test]
fn a_new_title_keeps_the_workbook_and_its_ranges() {
    let mut p = chart_deck();
    edit(&mut p, |c| c.title = Some("New".into()));
    let out = export(&p);
    let xml = part(&out, "ppt/charts/chart1.xml");
    assert!(xml.contains("New") && xml.contains("Data!$C$5:$C$6") && xml.contains("Data!$B$5:$B$6"), "{xml}");
    assert_eq!(behind(&out, "package"), b"the workbook");
}

#[test]
fn new_numbers_get_a_workbook_that_holds_them() {
    let mut p = chart_deck();
    edit(&mut p, |c| c.series[0].values[1] = Some(37.5));
    let out = export(&p);
    let xml = part(&out, "ppt/charts/chart1.xml");
    assert!(xml.contains("Sheet1!$B$2:$B$3") && !xml.contains("Data!"), "{xml}");
    let book = behind(&out, "package");
    let sheet = part(&book, "xl/worksheets/sheet1.xml");
    for cell in [r#"r="B1" t="inlineStr"><is><t xml:space="preserve">Sales"#, r#"<c r="B3" s="0"><v>37.5</v>"#, "South"] {
        assert!(sheet.contains(cell), "{cell} not in {sheet}");
    }
    assert_eq!(craft_opc::Package::open(&out, &craft_pptx::LIMITS).unwrap().names().filter(|n| n.contains("embeddings")).count(), 1);
    // The next save finds the chart as it left it.
    let again = export(&import(&out));
    assert_eq!(behind(&again, "package"), book);
}

/// Bubble series have columns of their own for x, y and size, so none overwrites another's.
#[test]
fn a_new_bubble_chart_gets_a_workbook_with_a_column_per_vector() {
    let mut p = deck();
    let mut c = craft_pptx::Chart::sample(craft_pptx::chart::ChartType::Bubble);
    c.series.truncate(1);
    c.series.push(c.series[0].clone());
    let s = Shape {
        id: ShapeId(p.alloc_id().unwrap()),
        xfrm: Some(Xfrm::new(0.0, 0.0, 200.0, 100.0)),
        kind: ShapeKind::Chart(Box::new(c)),
        ..Default::default()
    };
    std::sync::Arc::make_mut(&mut p.slides[0]).shapes.push(s);
    let out = export(&p);
    let xml = part(&out, "ppt/charts/chart1.xml");
    for f in ["$A$2", "$B$2", "$C$2", "$D$2", "$E$2", "$F$2"] {
        assert_eq!(xml.matches(&format!("Sheet1!{f}")).count(), 1, "{f} in {xml}");
    }
    behind(&out, "package");
}
