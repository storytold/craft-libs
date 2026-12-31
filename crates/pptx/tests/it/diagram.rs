//! SmartArt from a file that has no drawing of it, as PowerPoint 2007 saves it.

use super::common;

use common::{deck, export, import, rewrite};
use craft_pptx::{Plain, ShapeKind, Xfrm};

const DGM: &str = "http://schemas.openxmlformats.org/drawingml/2006/diagram";
const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const OFF: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

fn parts() -> [(&'static str, String); 4] {
    let ns = format!(r#"xmlns:dgm="{DGM}" xmlns:a="{A}""#);
    let pt = |id: &str, kind: &str, inner: &str| format!(r#"<dgm:pt modelId="{id}" type="{kind}">{inner}</dgm:pt>"#);
    let pres = |id: &str, name: &str, of: &str, more: &str| pt(id, "pres", &format!(r#"<dgm:prSet presAssocID="{of}" presName="{name}" {more}/>"#));
    let text = |t: &str| format!(r#"<dgm:t><a:bodyPr/><a:p><a:r><a:rPr lang="en"/><a:t>{t}</a:t></a:r></a:p></dgm:t>"#);
    let cxn = |id: &str, kind: &str, from: &str, to: &str, ord: u32| {
        format!(r#"<dgm:cxn modelId="{id}" type="{kind}" srcId="{from}" destId="{to}" srcOrd="{ord}"/>"#)
    };
    let data = format!(
        "<dgm:dataModel {ns}><dgm:ptLst>{}</dgm:ptLst><dgm:cxnLst>{}</dgm:cxnLst></dgm:dataModel>",
        [
            pt("1", "doc", ""),
            pt("2", "node", &text("Plan")),
            pt("3", "node", &text("Build")),
            pres("4", "row", "1", ""),
            pres("5", "step", "2", r#"presStyleLbl="node1" presStyleIdx="0" presStyleCnt="2""#),
            pres("6", "step", "3", r#"presStyleLbl="node1" presStyleIdx="1" presStyleCnt="2""#),
        ]
        .concat(),
        [
            cxn("a", "parOf", "1", "2", 0),
            cxn("b", "parOf", "1", "3", 1),
            cxn("c", "presParOf", "4", "5", 0),
            cxn("d", "presParOf", "4", "6", 1),
            cxn("e", "presOf", "2", "5", 0),
            cxn("f", "presOf", "3", "6", 0),
        ]
        .concat()
    );
    let layout = format!(
        r#"<dgm:layoutDef {ns}><dgm:layoutNode name="row"><dgm:alg type="lin"/><dgm:shape/><dgm:presOf/><dgm:constrLst><dgm:constr type="w" for="ch" forName="step" refType="w" fact="0.5"/></dgm:constrLst><dgm:forEach axis="ch" ptType="node"><dgm:layoutNode name="step"><dgm:alg type="tx"/><dgm:shape type="roundRect"/><dgm:presOf axis="self"/><dgm:constrLst><dgm:constr type="h" refType="w"/><dgm:constr type="primFontSz" val="20"/></dgm:constrLst></dgm:layoutNode></dgm:forEach></dgm:layoutNode></dgm:layoutDef>"#
    );
    let colours = format!(
        r#"<dgm:colorsDef {ns}><dgm:styleLbl name="node1"><dgm:fillClrLst meth="repeat"><a:srgbClr val="FF0000"/><a:srgbClr val="00FF00"/></dgm:fillClrLst></dgm:styleLbl></dgm:colorsDef>"#
    );
    let style = format!(r#"<dgm:styleDef {ns}/>"#);
    [
        ("ppt/diagrams/quickStyle1.xml", style),
        ("ppt/diagrams/data1.xml", data),
        ("ppt/diagrams/layout1.xml", layout),
        ("ppt/diagrams/colors1.xml", colours),
    ]
}

fn pptx() -> Vec<u8> {
    let frame = format!(
        r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="9" name="Steps"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x="1270000" y="0"/><a:ext cx="2540000" cy="1270000"/></p:xfrm><a:graphic><a:graphicData uri="{DGM}"><dgm:relIds xmlns:dgm="{DGM}" r:dm="rId90" r:lo="rId91" r:qs="rId92" r:cs="rId93"/></a:graphicData></a:graphic></p:graphicFrame>"#
    );
    let rels = [
        ("rId90", "diagramData", "data1"),
        ("rId91", "diagramLayout", "layout1"),
        ("rId92", "diagramQuickStyle", "quickStyle1"),
        ("rId93", "diagramColors", "colors1"),
    ]
    .map(|(id, kind, name)| format!(r#"<Relationship Id="{id}" Type="{OFF}/{kind}" Target="../diagrams/{name}.xml"/>"#))
    .concat();
    let parts = parts();
    let extra: Vec<(&str, &str)> = parts.iter().map(|(n, x)| (*n, x.as_str())).collect();
    rewrite(
        &export(&deck()),
        |name, data| {
            let s = String::from_utf8_lossy(data);
            Some(match name {
                "ppt/slides/slide1.xml" => s.replace("</p:spTree>", &format!("{frame}</p:spTree>")).into_bytes(),
                "ppt/slides/_rels/slide1.xml.rels" => s.replace("</Relationships>", &format!("{rels}</Relationships>")).into_bytes(),
                _ => data.to_vec(),
            })
        },
        &extra,
    )
}

#[test]
fn a_diagram_without_a_drawing_is_drawn_from_its_layout() {
    let p = import(&pptx());
    let s = p.slides[0].shapes.iter().find(|s| s.name == "Steps").unwrap();
    assert!(matches!(s.kind, ShapeKind::Opaque { .. }), "kept as it came");
    let drawing = s.drawing.as_ref().expect("a drawing");
    let ShapeKind::Group { children, child } = &drawing.kind else { panic!("a group") };
    assert_eq!((drawing.xfrm, *child), (s.xfrm, Xfrm::new(0.0, 0.0, 200.0, 100.0)));
    let boxes: Vec<_> = children.iter().map(|c| c.xfrm.unwrap()).collect();
    assert_eq!(boxes, [Xfrm::new(0.0, 0.0, 100.0, 100.0), Xfrm::new(100.0, 0.0, 100.0, 100.0)]);
    let words: Vec<_> = children.iter().map(|c| c.text.as_ref().unwrap().paragraphs[0].text()).collect();
    assert_eq!(words, ["Plan", "Build"]);
    let fills: Vec<_> = children.iter().map(|c| c.style.as_ref().unwrap().fill_ref.clone()).collect();
    assert_ne!(fills[0], fills[1], "each in its colour");
}

/// The drawing is only for showing the graphic: a save writes the parts it had, and no others.
#[test]
fn a_save_does_not_write_the_drawing() {
    let first = import(&pptx());
    let saved = export(&first);
    let kept = std::cell::Cell::new(0);
    // The same content, however the declaration and the empty elements are written.
    let was: Vec<_> = parts().iter().map(|(_, x)| craft_xml::parse(x.as_bytes()).unwrap()).collect();
    rewrite(
        &saved,
        |name, data| {
            let known = name.ends_with(".xml") && craft_xml::parse(data).is_ok_and(|x| was.contains(&x));
            kept.set(kept.get() + usize::from(known));
            assert!(known || !String::from_utf8_lossy(data).contains("dsp:"), "{name}");
            Some(data.to_vec())
        },
        &[],
    );
    assert_eq!(kept.get(), 4, "each part once");
    let again = import(&saved);
    let find = |p: &craft_pptx::Presentation| p.slides[0].shapes.iter().find(|s| s.name == "Steps").unwrap().drawing.clone();
    assert!(find(&first).is_some());
    assert_eq!(find(&first), find(&again));
}

/// Many frames can show one diagram: the text of their drawings has one limit, whatever each frame
/// repeats, and every frame stays.
#[test]
fn frames_that_repeat_a_large_diagram_have_one_limit() {
    let long = "lorem ipsum ".repeat(60_000);
    let bytes = rewrite(
        &pptx(),
        |name, data| {
            let s = String::from_utf8_lossy(data);
            Some(match name {
                "ppt/diagrams/data1.xml" => s.replace("Plan", &long).into_bytes(),
                "ppt/slides/slide1.xml" => {
                    let (from, to) = (s.find("<p:graphicFrame>").unwrap(), s.find("</p:graphicFrame>").unwrap() + "</p:graphicFrame>".len());
                    [&s[..to], &s[from..to].repeat(9), &s[to..]].concat().into_bytes()
                }
                _ => data.to_vec(),
            })
        },
        &[],
    );
    let warnings = |bytes: &[u8]| craft_pptx::import_report(bytes, &Plain).unwrap().2;
    assert_eq!(warnings(&pptx()), [""; 0]);
    let told = warnings(&bytes);
    assert!(told.len() == 1 && told[0].contains("SmartArt"), "{told:?}");
    let p = import(&bytes);
    let frames: Vec<_> = p.slides[0].shapes.iter().filter(|s| s.name == "Steps").collect();
    assert_eq!(frames.len(), 10);
    let texts = frames.iter().filter_map(|f| f.drawing.as_ref()).flat_map(|d| d.children()).filter_map(|c| c.text.as_ref());
    let shown: usize = texts.flat_map(|t| &t.paragraphs).map(|p| p.text().len()).sum();
    assert!((long.len()..=2 << 20).contains(&shown), "{shown}");
}

/// Each piece of a run has its language, so an absurdly long one is cut.
#[test]
fn a_run_keeps_no_more_than_a_language_tag() {
    let bytes = rewrite(
        &pptx(),
        |name, data| {
            let s = String::from_utf8_lossy(data);
            Some(if name == "ppt/diagrams/data1.xml" {
                s.replace(r#"lang="en""#, &format!(r#"lang="{}""#, "e".repeat(2_000))).into_bytes()
            } else {
                data.to_vec()
            })
        },
        &[],
    );
    let p = import(&bytes);
    let drawing = p.slides[0].shapes.iter().find(|s| s.name == "Steps").unwrap().drawing.clone().unwrap();
    let runs = drawing.children().iter().filter_map(|c| c.text.as_ref()).flat_map(|t| &t.paragraphs).flat_map(|p| &p.runs);
    let langs: Vec<_> = runs.filter_map(|r| r.props.lang.as_ref()).map(|l| l.len()).collect();
    assert_eq!(langs, [256, 256]);
}
