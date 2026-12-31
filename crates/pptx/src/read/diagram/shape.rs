//! The shapes of a laid out diagram as DrawingML, the way PowerPoint saves its drawing.

use craft_xml::{El, Local, value};

use super::{Drawn, Room, draw, number};

const EMU: f64 = 12_700.0;
/// How far text with bullets is moved in for each level, in ems.
const STEP: f64 = 0.75;

fn emu(v: f64) -> i64 {
    (v * EMU).round() as i64
}

fn el(name: &str) -> El {
    El::new(name)
}

/// The colour a style has for the shape `at` of `of`.
pub(super) fn colour(colours: Option<&El>, style: &str, list: &str, at: usize, of: usize) -> Option<El> {
    let label = colours?.children(Local("styleLbl")).find(|l| l.attr_local("name") == Some(style))?;
    let list = label.child(Local(list))?;
    let all: Vec<&El> = list.elements().collect();
    let n = all.len();
    if n < 2 {
        return all.first().map(|c| (*c).clone());
    }
    match list.attr_local("meth").unwrap_or("span") {
        "repeat" => all.get(at % n).map(|c| (*c).clone()),
        "cycle" => {
            // To the last one and back.
            let k = at % (2 * n - 2);
            all.get(if k < n { k } else { 2 * n - 2 - k }).map(|c| (*c).clone())
        }
        _ => {
            let t = if of > 1 { at as f64 / (of - 1) as f64 } else { 0.0 } * (n - 1) as f64;
            let k = (t.floor() as usize).min(n - 2);
            let (a, b, t) = (*all.get(k)?, *all.get(k + 1)?, t - k as f64);
            Some(between(a, b, t).unwrap_or_else(|| if t < 0.5 { a.clone() } else { b.clone() }))
        }
    }
}

/// The colour a part `t` of the way from `a` to `b`, when they are changes of the same one.
fn between(a: &El, b: &El, t: f64) -> Option<El> {
    if a.local() != b.local() || a.attr_local("val") != b.attr_local("val") || a.elements().count() != b.elements().count() {
        return None;
    }
    let mut out = a.clone();
    for (x, y) in out.elements_mut().zip(b.elements()) {
        if x.local() != y.local() {
            return None;
        }
        let v = number(x, "val")?;
        let v = v + (number(y, "val")? - v) * t;
        x.set_attr("val", v.round() as i64);
    }
    Some(out)
}

/// The `spTree` of the drawing, and for each of its shapes whether its text stays level.
pub fn tree(data: &El, layout: &El, colours: Option<&El>, styles: Option<&El>, (w, h): (f64, f64), room: &Room) -> (El, Vec<bool>) {
    let mut out = el("dsp:spTree");
    let mut level = vec![];
    let Some(shapes) = draw(data, layout, w, h, room) else { return (out, level) };
    // What the author put behind the whole.
    if let Some(bg) = data.child(Local("bg")).filter(|b| b.elements().any(|e| e.local().ends_with("Fill") && e.local() != "noFill")) {
        let mut pr = el("dsp:spPr").with_child(xfrm(0.0, 0.0, w, h, 0.0)).with_child(preset("rect", &[]));
        bg.elements().for_each(|e| pr.push(e.clone()));
        if let Some(ln) = data.child(Local("whole")).and_then(|w| w.child(Local("ln"))) {
            pr.push(ln.clone());
        }
        let s = sp().with_child(pr);
        if room.copy(&s) {
            out.push(s);
            level.push(false);
        }
    }
    for d in shapes {
        let s = shape(&d, colours, styles);
        if !room.copy(&s) {
            break;
        }
        out.push(s);
        level.push(d.look.level && d.rot != 0.0);
    }
    (out, level)
}

fn sp() -> El {
    el("dsp:sp").with_child(el("dsp:nvSpPr").with_child(el("dsp:cNvPr").with_attr("id", 0).with_attr("name", "")).with_child(el("dsp:cNvSpPr")))
}

fn xfrm(x: f64, y: f64, w: f64, h: f64, rot: f64) -> El {
    let mut out = el("a:xfrm");
    if rot != 0.0 {
        out.set_attr("rot", (rot.rem_euclid(360.0) * 60_000.0).round() as i64);
    }
    out.with_child(el("a:off").with_attr("x", emu(x)).with_attr("y", emu(y))).with_child(el("a:ext").with_attr("cx", emu(w)).with_attr("cy", emu(h)))
}

fn preset(name: &str, adj: &[(u32, f64)]) -> El {
    // The presets whose one adjustment has no number.
    let plain = [
        "roundRect",
        "round1Rect",
        "snip1Rect",
        "triangle",
        "parallelogram",
        "trapezoid",
        "hexagon",
        "octagon",
        "plus",
        "chevron",
        "homePlate",
        "can",
        "cube",
        "bevel",
        "donut",
        "noSmoking",
        "plaque",
        "foldedCorner",
        "sun",
        "moon",
        "bracePair",
        "bracketPair",
        "leftBracket",
        "rightBracket",
        "smileyFace",
        "star4",
        "star5",
        "star6",
        "star7",
        "star8",
    ];
    let mut list = el("a:avLst");
    for (k, v) in adj {
        // Angles are in 60,000ths of a degree; everything else in 100,000ths.
        let unit = if v.abs() > 10.0 { 60_000.0 } else { 100_000.0 };
        list.push(
            el("a:gd")
                .with_attr("name", if *k == 1 && plain.contains(&name) { "adj".to_string() } else { format!("adj{k}") })
                .with_attr("fmla", format!("val {}", (v * unit).round() as i64)),
        );
    }
    el("a:prstGeom").with_attr("prst", name).with_child(list)
}

fn drawn_path(d: &Drawn) -> El {
    let mut path = el("a:path");
    if !d.closed {
        path.set_attr("fill", "none");
    }
    for (k, (x, y)) in d.path.iter().enumerate() {
        path.push(el(if k == 0 { "a:moveTo" } else { "a:lnTo" }).with_child(el("a:pt").with_attr("x", emu(*x)).with_attr("y", emu(*y))));
    }
    if d.closed {
        path.push(el("a:close"));
    }
    el("a:custGeom")
        .with_child(el("a:avLst"))
        .with_child(el("a:gdLst"))
        .with_child(el("a:rect").with_attr("l", "0").with_attr("t", "0").with_attr("r", "r").with_attr("b", "b"))
        .with_child(el("a:pathLst").with_child(path))
}

fn shape(d: &Drawn, colours: Option<&El>, styles: Option<&El>) -> El {
    let set = d.point.child(Local("prSet"));
    let int = |a: &str| set.and_then(|s| s.attr_local(a)).and_then(value::to_u32_lossy).unwrap_or(0) as usize;
    let (at, of) = (int("presStyleIdx"), int("presStyleCnt"));
    let of_list = |l: &str| colour(colours, &d.style, l, at, of);
    let own = d.point.child(Local("spPr"));
    let has = |n: &str| own.and_then(|o| o.child(Local(n)));

    let mut pr = el("dsp:spPr").with_child(xfrm(d.x, d.y, d.w, d.h, d.rot));
    if !d.path.is_empty() {
        pr.push(drawn_path(d));
    } else if d.geom.is_empty() {
        pr.push(preset("rect", &[]));
    } else if let Some(g) = has("prstGeom").or_else(|| has("custGeom")) {
        pr.push(g.clone());
    } else {
        pr.push(preset(&d.geom, &d.adj));
    }
    let bare = d.geom.is_empty() && d.path.is_empty();
    if bare {
        pr.push(el("a:noFill"));
        pr.push(el("a:ln").with_child(el("a:noFill")));
    } else {
        // What the author gave this shape, over the style.
        for e in own.into_iter().flat_map(|o| o.elements()).filter(|e| !matches!(e.local(), "xfrm" | "prstGeom" | "custGeom" | "ln")) {
            pr.push(e.clone());
        }
        let mut ln = has("ln").cloned();
        if !d.path.is_empty() && !d.closed && (d.heads.0 || d.heads.1) {
            let ln = ln.get_or_insert_with(|| el("a:ln"));
            for (on, name) in [(d.heads.0, "a:headEnd"), (d.heads.1, "a:tailEnd")] {
                if on && ln.child(name).is_none() {
                    ln.push(el(name).with_attr("type", "arrow"));
                }
            }
        }
        if let Some(ln) = ln {
            pr.push(ln);
        }
    }
    let label = styles.and_then(|s| s.children(Local("styleLbl")).find(|l| l.attr_local("name") == Some(d.style.as_str())));
    if !bare && let Some(l) = label {
        for part in ["scene3d", "sp3d"] {
            if has(part).is_none()
                && let Some(e) = l.child(Local(part)).filter(|e| !e.children.is_empty() || !e.attrs.is_empty())
            {
                let mut e = e.clone();
                e.name = format!("a:{part}");
                pr.push(e);
            }
        }
    }
    let mut out = sp().with_child(pr);

    // The style, in the colours of the diagram.
    let own_style = d.point.child(Local("style"));
    let of_style =
        |n: &str| own_style.and_then(|s| s.child(Local(n))).or_else(|| label.and_then(|l| l.child(Local("style"))).and_then(|s| s.child(Local(n))));
    let mut style = el("dsp:style");
    for (name, list, idx) in
        [("lnRef", "linClrLst", "2"), ("fillRef", "fillClrLst", "1"), ("effectRef", "effectClrLst", "0"), ("fontRef", "txFillClrLst", "minor")]
    {
        let kept = of_style(name);
        let own = own_style.is_some_and(|s| s.child(Local(name)).is_some());
        let idx = kept.and_then(|k| k.attr_local("idx")).unwrap_or(idx);
        let mut r = el(&format!("a:{name}")).with_attr("idx", idx);
        let was = kept.and_then(|k| k.elements().next()).cloned();
        let c = if own { was } else { of_list(list).or(was) };
        r.children.extend(c.map(Into::into));
        style.push(r);
    }
    out.push(style);
    if !d.text.is_empty() {
        out.push(words(d));
    }
    out
}

/// The text of a shape: the paragraphs of the points it shows.
fn words(d: &Drawn) -> El {
    let look = &d.look;
    let [l, t, r, b] = look.margins.map(emu);
    let mut body = el("dsp:txBody").with_child(
        el("a:bodyPr")
            .with_attr("vert", "horz")
            .with_attr("wrap", "square")
            .with_attr("lIns", l)
            .with_attr("tIns", t)
            .with_attr("rIns", r)
            .with_attr("bIns", b)
            .with_attr("anchor", look.anchor)
            .with_attr("anchorCtr", "0")
            .with_child(el("a:noAutofit")),
    );
    body.push(el("a:lstStyle"));
    for (point, level) in &d.text {
        let size = if *level > 0 { look.second } else { look.size };
        let listed = *level >= look.bullets;
        for p in point.child(Local("t")).into_iter().flat_map(|t| t.children(Local("p"))) {
            let mut p = p.clone();
            for r in p.elements_mut() {
                let whole = r.local() == "endParaRPr";
                if !whole && r.child(Local("rPr")).is_none() && matches!(r.local(), "r" | "br" | "fld") {
                    r.children.insert(0, el("a:rPr").into());
                }
                let set = |e: &mut El| {
                    if e.attr("sz").is_none() {
                        e.set_attr("sz", (size * 100.0).round() as i64);
                    }
                };
                if whole {
                    set(r);
                } else if let Some(e) = r.child_mut(Local("rPr")) {
                    set(e);
                }
            }
            let mut pr = p.child(Local("pPr")).cloned().unwrap_or_else(|| el("a:pPr"));
            p.children.retain(|c| !matches!(c, craft_xml::Node::El(e) if e.local() == "pPr"));
            if pr.attr("algn").is_none() {
                pr.set_attr("algn", if listed { "l" } else { look.align });
            }
            pr.remove_attr("lvl");
            let percent = |name: &str, v: u32| el(name).with_child(el("a:spcPct").with_attr("val", v));
            let mut first = vec![];
            for (name, v) in [("lnSpc", 90_000), ("spcBef", 0), ("spcAft", if listed { 15_000 } else { 35_000 })] {
                if pr.child(Local(name)).is_none() {
                    first.push(percent(&format!("a:{name}"), v).into());
                }
            }
            pr.children.splice(0..0, first);
            let marked = pr.elements().any(|e| matches!(e.local(), "buNone" | "buChar" | "buAutoNum" | "buBlip"));
            if listed {
                let deep = f64::from(*level - look.bullets + 1);
                pr.set_attr("marL", emu(size * STEP * deep));
                pr.set_attr("indent", emu(-size * STEP));
                if !marked {
                    pr.push(el("a:buChar").with_attr("char", "•"));
                }
            } else if !marked {
                pr.push(el("a:buNone"));
            }
            p.children.insert(0, pr.into());
            body.push(p);
        }
    }
    body
}
