use super::*;

const D: &str =
    r#"xmlns:dgm="http://schemas.openxmlformats.org/drawingml/2006/diagram" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main""#;

fn parse(xml: &str) -> El {
    crate::package::parse(xml.as_bytes()).unwrap().root
}

/// A data model: `texts` under the document, and the presentation points `pres` as
/// (id, name, the point it is for, its parent, further attributes).
fn data(texts: &[&str], pres: &[(&str, &str, &str, &str, &str)]) -> El {
    let mut pts = r#"<dgm:pt modelId="doc" type="doc"/>"#.to_string();
    let mut links = String::new();
    for (k, t) in texts.iter().enumerate() {
        pts += &format!(
            r#"<dgm:pt modelId="n{k}"><dgm:t><a:p><a:r><a:t>{t}</a:t></a:r></a:p></dgm:t></dgm:pt><dgm:pt modelId="p{k}" type="parTrans"/><dgm:pt modelId="s{k}" type="sibTrans"/>"#
        );
        links += &format!(r#"<dgm:cxn modelId="c{k}" srcId="doc" destId="n{k}" srcOrd="{k}" parTransId="p{k}" sibTransId="s{k}"/>"#);
    }
    for (k, (id, name, of, parent, more)) in pres.iter().enumerate() {
        pts += &format!(r#"<dgm:pt modelId="{id}" type="pres"><dgm:prSet presAssocID="{of}" presName="{name}" {more}/></dgm:pt>"#);
        if !parent.is_empty() {
            links += &format!(r#"<dgm:cxn modelId="q{k}" type="presParOf" srcId="{parent}" destId="{id}" srcOrd="{k}"/>"#);
        }
        if of.starts_with('n') {
            links += &format!(r#"<dgm:cxn modelId="o{k}" type="presOf" srcId="{of}" destId="{id}" srcOrd="0"/>"#);
        }
    }
    parse(&format!("<dgm:dataModel {D}><dgm:ptLst>{pts}</dgm:ptLst><dgm:cxnLst>{links}</dgm:cxnLst></dgm:dataModel>"))
}

fn layout(inner: &str) -> El {
    parse(&format!(r#"<dgm:layoutDef {D}><dgm:layoutNode name="top">{inner}</dgm:layoutNode></dgm:layoutDef>"#))
}

const BOX: &str = r#"<dgm:forEach axis="ch" ptType="node"><dgm:layoutNode name="box"><dgm:alg type="tx"/><dgm:shape type="rect"/><dgm:presOf axis="self"/><dgm:constrLst><dgm:constr type="h" refType="w" fact="0.5"/></dgm:constrLst><dgm:ruleLst><dgm:rule type="primFontSz" val="5"/></dgm:ruleLst></dgm:layoutNode><dgm:forEach axis="followSib" ptType="sibTrans" cnt="1"><dgm:layoutNode name="gap"><dgm:alg type="sp"/><dgm:shape/></dgm:layoutNode></dgm:forEach></dgm:forEach>"#;

fn boxes(d: &[Drawn]) -> Vec<[i64; 4]> {
    d.iter().map(|d| [d.x, d.y, d.w, d.h].map(|v| v.round() as i64)).collect()
}

const ROW: [(&str, &str, &str, &str, &str); 4] =
    [("t", "top", "doc", "", ""), ("a", "box", "n0", "t", ""), ("g", "gap", "s0", "t", ""), ("b", "box", "n1", "t", "")];

#[test]
fn a_row_shares_its_width_and_shrinks_its_text_together() {
    let lo = layout(&format!(
        r#"<dgm:alg type="lin"/><dgm:shape/><dgm:constrLst><dgm:constr type="w" for="ch" forName="box" refType="w"/><dgm:constr type="w" for="ch" forName="gap" refType="w" refFor="ch" refForName="box" fact="0.5"/><dgm:constr type="primFontSz" for="ch" forName="box" op="equ" val="65"/></dgm:constrLst>{BOX}"#
    ));
    let d = data(&["One", "Something longer"], &ROW);
    let got = draw(&d, &lo, 250.0, 200.0);
    // Two boxes and half of one between them, in the middle of the frame.
    assert_eq!(boxes(&got), [[0, 75, 100, 50], [150, 75, 100, 50]]);
    assert_eq!(got[0].look.size, got[1].look.size);
    assert!((5.0..30.0).contains(&got[0].look.size), "{}", got[0].look.size);
}

#[test]
fn boxes_around_a_circle_leave_the_gap_the_layout_asks_for() {
    let lo = layout(&format!(
        r#"<dgm:alg type="cycle"><dgm:param type="stAng" val="0"/><dgm:param type="spanAng" val="360"/></dgm:alg><dgm:shape/><dgm:constrLst><dgm:constr type="w" for="ch" forName="box" refType="w"/></dgm:constrLst>{BOX}"#
    ));
    let d = data(&["A", "B"], &[ROW[0], ROW[1], ROW[3]]);
    let got = draw(&d, &lo, 300.0, 100.0);
    // One above the other, as large as the height allows.
    assert_eq!(boxes(&got), [[100, 0, 100, 50], [100, 50, 100, 50]]);
}

#[test]
fn a_shape_scaled_and_moved_by_hand_is_where_its_author_left_it() {
    let lo = layout(&format!(
        r#"<dgm:alg type="composite"/><dgm:shape/><dgm:constrLst><dgm:constr type="w" for="ch" forName="box" refType="w" fact="0.4"/><dgm:constr type="l" for="ch" forName="box"/><dgm:constr type="t" for="ch" forName="box"/></dgm:constrLst>{BOX}"#
    ));
    let one = |more| data(&["A"], &[ROW[0], ("a", "box", "n0", "t", more)]);
    assert_eq!(boxes(&draw(&one(""), &lo, 100.0, 100.0)), [[30, 40, 40, 20]]);
    assert_eq!(boxes(&draw(&one(r#"custScaleX="50000" custLinFactNeighborY="100000""#), &lo, 100.0, 100.0)), [[40, 60, 20, 20]]);
}

#[test]
fn colours_run_along_a_diagram_as_its_colour_part_says() {
    let part = |meth: &str| {
        parse(&format!(
            r#"<dgm:colorsDef {D}><dgm:styleLbl name="node1"><dgm:fillClrLst meth="{meth}"><a:schemeClr val="accent1"><a:tint val="0"/></a:schemeClr><a:schemeClr val="accent1"><a:tint val="60000"/></a:schemeClr></dgm:fillClrLst></dgm:styleLbl></dgm:colorsDef>"#
        ))
    };
    let tints = |meth: &str| {
        let p = part(meth);
        (0..4)
            .map(|k| number(shape::colour(Some(&p), "node1", "fillClrLst", k, 4).unwrap().child(Local("tint")).unwrap(), "val").unwrap() as i64)
            .collect::<Vec<_>>()
    };
    assert_eq!(tints("span"), [0, 20_000, 40_000, 60_000]);
    assert_eq!(tints("repeat"), [0, 60_000, 0, 60_000]);
}

#[test]
fn odd_layouts_end() {
    // A node that is its own loop, sizes without end and a frame of nothing.
    let lo = layout(
        r#"<dgm:alg type="lin"/><dgm:shape/><dgm:constrLst><dgm:constr type="w" for="ch" forName="box" refType="w" refFor="ch" refForName="box" fact="1e300"/><dgm:constr type="h" for="ch" val="INF"/></dgm:constrLst><dgm:forEach name="x" axis="ch"><dgm:forEach ref="x"/></dgm:forEach>"#,
    );
    let d = data(&["A", "B"], &ROW);
    for (w, h) in [(100.0, 100.0), (0.0, 10.0), (f64::NAN, 1.0), (1e300, 1e-300)] {
        draw(&d, &lo, w, h);
    }
}
