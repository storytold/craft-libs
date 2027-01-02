//! The data model of a diagram through a save.

use super::common;

use common::{deck, export, import, part, rewrite};

const DGM: &str = "http://schemas.openxmlformats.org/drawingml/2006/diagram";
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

/// A diagram is shown by its drawing, but an app lays it out again from its data when it is edited.
#[test]
fn a_diagram_with_a_drawing_keeps_its_data() {
    const DSP: &str = "http://schemas.microsoft.com/office/drawing/2008/diagram";
    let ids = frame(DGM, &format!(r#"<dgm:relIds xmlns:dgm="{DGM}" r:dm="rId90" r:lo="rId91" r:qs="rId92" r:cs="rId93"/>"#));
    let rels = [
        ("rId90", "diagramData", "data1"),
        ("rId91", "diagramLayout", "layout1"),
        ("rId92", "diagramQuickStyle", "quickStyle1"),
        ("rId93", "diagramColors", "colors1"),
        ("rId94", "diagramDrawing", "drawing1"),
    ]
    .map(|(id, k, t)| rel(id, k, &format!("../diagrams/{t}.xml"), false))
    .concat();
    let points = r#"<dgm:ptLst><dgm:pt modelId="1" type="doc"/><dgm:pt modelId="2"><dgm:prSet custScaleX="150"/><dgm:t><a:bodyPr/><a:p><a:r><a:rPr lang="en" b="1" sz="900"><a:hlinkClick r:id="rId1"/></a:rPr><a:t>Plan</a:t></a:r></a:p></dgm:t></dgm:pt></dgm:ptLst><dgm:cxnLst><dgm:cxn modelId="3" srcId="1" destId="2" srcOrd="0"/></dgm:cxnLst>"#;
    let ns = format!(r#"xmlns:dgm="{DGM}" xmlns:dsp="{DSP}" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="{OFF}""#);
    let data = format!(
        r#"<dgm:dataModel {ns}>{points}<dgm:extLst><a:ext uri="{DSP}"><dsp:dataModelExt relId="rId94"/></a:ext></dgm:extLst></dgm:dataModel>"#
    );
    let drawing = format!(
        r#"<dsp:drawing {ns}><dsp:spTree><dsp:nvGrpSpPr><dsp:cNvPr id="0" name=""/><dsp:cNvGrpSpPr/></dsp:nvGrpSpPr><dsp:grpSpPr/><dsp:sp modelId="4"><dsp:nvSpPr><dsp:cNvPr id="0" name=""/><dsp:cNvSpPr/></dsp:nvSpPr><dsp:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="1270000" cy="1270000"/></a:xfrm><a:prstGeom prst="rect"/></dsp:spPr></dsp:sp></dsp:spTree></dsp:drawing>"#
    );
    let data_rels = format!(r#"<Relationships xmlns="{PKG}">{}</Relationships>"#, rel("rId1", "hyperlink", "https://example.org/", true));
    let pptx = with_frame(
        &ids,
        &rels,
        &[
            ("ppt/diagrams/data1.xml", &data),
            ("ppt/diagrams/_rels/data1.xml.rels", &data_rels),
            ("ppt/diagrams/layout1.xml", "<layout/>"),
            ("ppt/diagrams/quickStyle1.xml", "<style/>"),
            ("ppt/diagrams/colors1.xml", "<colors/>"),
            ("ppt/diagrams/drawing1.xml", &drawing),
        ],
    );
    // A copy of the slide has the same data and a drawing of its own.
    let mut p = import(&pptx);
    let mut copy = (*p.slides[0]).clone();
    copy.id = craft_pptx::SlideId(p.alloc_id().unwrap());
    p.slides.push(std::sync::Arc::new(copy));
    for p in [&p, &import(&export(&p))] {
        let out = export(p);
        let mut drawings = vec![];
        for slide in ["ppt/slides/slide1.xml", "ppt/slides/slide2.xml"] {
            let slide = rels_of(&out, slide);
            let data = slide.list.iter().find(|r| r.kind() == "diagramData").expect("the diagram's data").target.clone();
            let xml = part(&out, &data);
            assert!(xml.contains(points), "{xml}");
            assert_eq!(rels_of(&out, &data).by_id("rId1").expect("the link").target_raw, "https://example.org/");
            let of = xml.split("relId=\"").nth(1).and_then(|x| x.split('"').next()).expect("the link to the drawing");
            drawings.push(slide.by_id(of).filter(|r| r.kind() == "diagramDrawing").expect("its drawing").target.clone());
        }
        assert_ne!(drawings[0], drawings[1]);
    }
    // Another outline needs other data.
    let slide = std::sync::Arc::make_mut(&mut p.slides[0]);
    let d = slide.shapes.iter_mut().find_map(|s| s.diagram.as_mut()).expect("the diagram");
    d.data.clear();
    d.nodes[0].text = "Build".into();
    let back = import(&export(&p));
    let d = back.slides[0].shapes.iter().find_map(|s| s.diagram.as_ref()).expect("the diagram");
    assert_eq!(d.nodes[0].text, "Build");
}
