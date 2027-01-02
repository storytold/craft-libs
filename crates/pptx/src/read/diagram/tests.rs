use super::*;

const D: &str =
    r#"xmlns:dgm="http://schemas.openxmlformats.org/drawingml/2006/diagram" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main""#;

fn draw<'a>(data: &'a El, layout: &'a El, w: f64, h: f64) -> Vec<Drawn<'a>> {
    super::draw(data, layout, w, h, Box::leak(Box::default())).unwrap_or_default()
}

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

/// The text height and widest word of the first box of `d`, at 10 points in lines 100 long.
fn needs(paragraph: &str) -> (f64, f64) {
    let lo = layout(&format!(r#"<dgm:alg type="lin"/><dgm:shape/>{BOX}"#));
    let mut d = data(&["x"], &ROW[..2]);
    let t =
        d.child_mut(Local("ptLst")).unwrap().elements_mut().find(|p| p.attr_local("modelId") == Some("n0")).unwrap().child_mut(Local("t")).unwrap();
    *t = parse(&format!("<dgm:t {D}><a:p>{paragraph}</a:p></dgm:t>"));
    Layout::open(&d, &lo, &Room::default()).unwrap().needs(1, 10.0, 100.0)
}

#[test]
fn text_is_measured_with_its_line_breaks_and_its_own_sizes() {
    let run = |t: &str| format!("<a:r><a:t>{t}</a:t></a:r>");
    let big = |t: &str| format!(r#"<a:r><a:rPr sz="4000"/><a:t>{t}</a:t></a:r>"#);
    let one = needs(&run("ab"));
    let close = |a: f64, b: f64| assert!((a - b).abs() < 1e-9, "{a} {b}");
    close(needs(&format!("{}<a:br/>{}", run("ab"), run("ab"))).0, one.0 * 2.0);
    // The run with a size of its own is as large as that, and the other follows the layout.
    let two = needs(&format!("{}{}", run("ab "), big("cd")));
    close(two.0, one.0 * 4.0);
    close(two.1, one.1 * 4.0);
    // A word in two runs is one word.
    close(needs(&format!("{}{}", run("ab"), run("ab"))).1, one.1 * 2.0);
}

#[test]
fn two_limits_that_agree_hold_a_size_that_is_not_so_yet() {
    let limits = |more: &str| {
        let c = |op: &str| format!(r#"<dgm:constr type="w" for="ch" forName="box" refType="w" fact="0.4" op="{op}"/>"#);
        let lo = layout(&format!(
            r#"<dgm:alg type="composite"/><dgm:shape/><dgm:constrLst>{more}{}{}<dgm:constr type="l" for="ch" forName="box"/><dgm:constr type="t" for="ch" forName="box"/></dgm:constrLst>{BOX}"#,
            c("lte"),
            c("gte")
        ));
        boxes(&draw(&data(&["A"], &ROW[..2]), &lo, 100.0, 100.0))[0][2]
    };
    assert_eq!(limits(r#"<dgm:constr type="w" for="ch" forName="box" refType="w" fact="0.9"/>"#), 40);
    assert_eq!(limits(r#"<dgm:constr type="w" for="ch" forName="box" refType="w" fact="0.1"/>"#), 40);
}

#[test]
fn points_under_themselves_or_twice_make_a_tree() {
    let mut parent = vec![Some(1), Some(2), Some(0), Some(0), None, Some(4), Some(6)];
    let order = top_down(&mut parent);
    let at = |p: usize| order.iter().position(|o| *o == p).unwrap();
    assert_eq!(order.len(), parent.len());
    assert!(parent.iter().enumerate().all(|(c, p)| p.is_none_or(|p| at(p) < at(c))), "{parent:?} {order:?}");
    assert_eq!(parent.iter().filter(|p| p.is_none()).count(), 3);

    let lo = layout(&format!(r#"<dgm:alg type="lin"/><dgm:shape/>{BOX}"#));
    let mut d = data(&["A", "B"], &ROW);
    let links = d.child_mut(Local("cxnLst")).unwrap();
    for (kind, from, to) in [("parOf", "n0", "n0"), ("parOf", "n1", "n0"), ("parOf", "n0", "doc"), ("presParOf", "a", "a"), ("presParOf", "b", "a")] {
        links.push(parse(&format!(r#"<dgm:cxn {D} modelId="z" type="{kind}" srcId="{from}" destId="{to}" srcOrd="0"/>"#)));
    }
    let room = Room::default();
    let l = Layout::open(&d, &lo, &room).unwrap();
    assert_eq!(l.nodes.len(), 4);
    assert!(l.points.iter().all(|p| p.children.len() < 7));
}

#[test]
fn hostile_layouts_end_soon() {
    // Loops that refer to each other many times over, and a name that is in none.
    let refs = r#"<dgm:forEach ref="x"/><dgm:forEach ref="y"/><dgm:forEach ref="z"/>"#.repeat(8);
    let loops: String = ["x", "y", "z"].map(|n| format!(r#"<dgm:forEach name="{n}" axis="ch">{refs}</dgm:forEach>"#)).concat();
    let far = r#"<dgm:choose name="c"><dgm:if name="i" axis="des des des" st="-9223372036854775808" func="cnt" op="gte" val="0"/></dgm:choose>"#;
    let font = r#"<dgm:constr type="primFontSz" for="ch" val="1e300"/>"#;
    let lo = layout(&format!(r#"<dgm:alg type="lin"/><dgm:shape/><dgm:constrLst>{font}</dgm:constrLst>{far}{loops}{BOX}"#));
    let got = data(&["A", "B"], &ROW);
    let got = draw(&got, &lo, 100.0, 100.0);
    assert_eq!(got.len(), 2);
    assert!(got.iter().all(|d| d.look.size <= 4000.0));
}

#[test]
fn a_shape_far_behind_the_rest_is_first() {
    let lo = |off: &str| layout(&format!(r#"<dgm:alg type="composite"/><dgm:shape type="rect" zOrderOff="{off}"/>{BOX}"#));
    let d = data(&["A"], &ROW[..2]);
    let first = |off: &str| draw(&d, &lo(off), 100.0, 100.0)[0].text.len();
    assert_eq!((first("-1e20"), first("1e20")), (0, 1));
}

#[test]
fn a_connector_bends_through_both_of_its_padded_ends() {
    let lo = layout(&format!(
        r#"<dgm:alg type="lin"/><dgm:shape/><dgm:constrLst><dgm:constr type="w" for="ch" forName="box" refType="w"/><dgm:constr type="w" for="ch" forName="gap" refType="w"/><dgm:constr type="h" for="ch" forName="gap" val="2"/><dgm:constr type="diam" for="ch" forName="gap" val="20"/></dgm:constrLst>{}"#,
        BOX.replace(r#"<dgm:alg type="sp"/><dgm:shape/>"#, r#"<dgm:alg type="conn"/><dgm:shape type="conn"/>"#)
    ));
    let d = data(&["A", "B"], &ROW);
    let got = draw(&d, &lo, 300.0, 100.0);
    let (a, c, b) = (&got[0], &got[1], &got[2]);
    // The tip of the arrow is on the line between the boxes, before the second.
    let dist = b.x - (a.x + a.w);
    let tip = c.path[26];
    assert!((c.y + tip.1 - 50.0).abs() < 0.01, "{}", c.y + tip.1);
    assert!((c.x + tip.0 - (b.x - dist * 0.25)).abs() < 0.01, "{} {}", c.x + tip.0, b.x);
}

#[test]
fn a_background_needs_points_to_be_behind() {
    let lo = layout(&format!(r#"<dgm:alg type="lin"/><dgm:shape/>{BOX}"#));
    let shapes = |pres: &[(&str, &str, &str, &str, &str)]| {
        let mut d = data(&["A"], pres);
        d.push(parse(&format!("<dgm:bg {D}><a:solidFill/></dgm:bg>")));
        tree(&d, &lo, None, None, (100.0, 100.0), &Room::default()).1.len()
    };
    assert_eq!((shapes(&ROW[..2]), shapes(&[])), (2, 0));
}

#[test]
fn copies_of_one_text_are_limited() {
    let long = "x".repeat(1 << 20);
    let ids: Vec<String> = (0..100).map(|k| format!("b{k}")).collect();
    let mut pres = vec![ROW[0]];
    pres.extend(ids.iter().map(|id| (id.as_str(), "box", "n0", "t", "")));
    let lo = layout(&format!(r#"<dgm:alg type="lin"/><dgm:shape/>{BOX}"#));
    let d = data(&[&long], &pres);
    let room = Room::default();
    let shown = || Layout::open(&d, &lo, &room).unwrap().nodes.iter().filter(|n| !n.text.is_empty()).count();
    assert_eq!(shown(), 1, "2 MB in all, a little of it for the elements");
    assert_eq!(shown(), 0, "for all the diagrams together");
}

#[test]
fn copies_of_one_background_are_limited() {
    let lo = layout(&format!(r#"<dgm:alg type="lin"/><dgm:shape/>{BOX}"#));
    let mut d = data(&["A"], &ROW[..2]);
    d.push(parse(&format!(r#"<dgm:bg {D}><a:pattFill prst="{}"/></dgm:bg>"#, "x".repeat(10 << 20))));
    let room = Room::default();
    let shapes = || {
        let (out, level) = tree(&d, &lo, None, None, (100.0, 100.0), &room);
        assert_eq!(out.elements().count(), level.len());
        level.len()
    };
    assert_eq!((0..3).map(|_| shapes()).collect::<Vec<_>>(), [2, 2, 2]);
    assert!(!room.cut());
    assert_eq!((shapes(), room.cut()), (0, true));
}

#[test]
fn a_diagram_with_too_many_points_is_known_to_be_cut() {
    let ids: Vec<String> = (0..MAX_NODES).map(|k| format!("b{k}")).collect();
    let mut pres = vec![ROW[0]];
    pres.extend(ids.iter().map(|id| (id.as_str(), "box", "n0", "t", "")));
    let lo = layout(&format!(r#"<dgm:alg type="lin"/><dgm:shape/>{BOX}"#));
    let cut = |pres: &[_]| {
        let (d, room) = (data(&["A"], pres), Room::default());
        let shown = Layout::open(&d, &lo, &room).unwrap().nodes.len();
        (shown, room.cut())
    };
    assert_eq!(cut(&pres[..MAX_NODES]), (MAX_NODES, false));
    assert_eq!(cut(&pres), (MAX_NODES, true));
}
