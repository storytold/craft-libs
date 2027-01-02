//! The tree as OMML.

use craft_xml::{El, Node, Options};

use super::read::{MAX_LEVELS, is_auto_color, is_run, lift_color, read_omath};
use super::{Runs, W, hundredths, is_well_formed, parse_kept, twips};
use crate::math::{
    Arg, BrkBin, BrkBinSub, ColJc, FracKind, LimLoc, MAX_DEPTH, MAX_MATRIX_COLS, MAX_MATRIX_ROWS, MNode, MRun, MScr, MSty, Math, MathJc, MathProps,
    ScriptKind, parse_linear,
};
use crate::rgb::Rgb;

/// Write an equation: `m:oMath`, inside `m:oMathPara` for a display equation. The source OMML
/// is written back unchanged when the equation came from a file. `color` (the equation's run
/// colour) goes on every math run without its own: OMML has no equation-level colour (#1467).
pub fn write_equation(w: &mut W, linear: &str, display: bool, math: &Math, color: Option<Rgb>) {
    let tinted;
    let math = if color == omml_color(&math.omml) {
        math
    } else {
        // The kept source XML has the old colour baked in: write from the nodes instead.
        let mut m = math.clone();
        if m.nodes.is_empty() {
            m.nodes = parse_linear(linear);
        }
        if let Some(c) = color {
            crate::math_tree::each_run_mut(&mut m.nodes, &mut |r| {
                r.color.get_or_insert(c);
            });
        }
        m.omml.clear();
        tinted = m;
        &tinted
    };
    if display {
        w.open("m:oMathPara", &[]);
        let jc = match math.jc {
            MathJc::CenterGroup => None,
            MathJc::Center => Some("center"),
            MathJc::Left => Some("left"),
            MathJc::Right => Some("right"),
        };
        if let Some(jc) = jc {
            w.open("m:oMathParaPr", &[]);
            w.empty("m:jc", &[("m:val", jc)]);
            w.close("m:oMathParaPr");
        }
    }
    if is_well_formed(&math.omml) {
        w.raw(&math.omml);
    } else {
        let parsed;
        let nodes: &Arg = if math.nodes.is_empty() {
            parsed = parse_linear(linear);
            &parsed
        } else {
            &math.nodes
        };
        write_omath(w, nodes);
    }
    if display {
        w.close("m:oMathPara");
    }
}

/// `nodes` as an `m:oMath` element.
pub(super) fn write_omath(w: &mut W, nodes: &[MNode]) {
    w.open("m:oMath", &[]);
    arg_inner(w, nodes, 0);
    w.close("m:oMath");
}

/// Count the equation's numbered rows; when some use an automatic number (`#` alone), a copy
/// with the numbers written out as `(n)`.
pub fn resolve_numbers(math: &Math, display: bool, counter: &mut u32) -> Option<Math> {
    if !display {
        return None;
    }
    let [MNode::EqArr { rows }] = math.nodes.as_slice() else { return None };
    let mut out = rows.clone();
    let mut changed = false;
    for row in out.iter_mut() {
        if !crate::math::has_number_mark(row) {
            continue;
        }
        *counter = counter.saturating_add(1);
        // Nothing after the `#`: an automatic number.
        let mut after = false;
        let mut empty = true;
        for n in row.iter() {
            match n {
                MNode::Run(r) if !after => {
                    if let Some(k) = r.text.find('#') {
                        after = true;
                        if !r.text.get(k + 1..).unwrap_or("").is_empty() {
                            empty = false;
                        }
                    }
                }
                _ if after => empty = false,
                _ => {}
            }
        }
        if empty {
            let n = vec![MNode::Run(MRun::new(counter.to_string()))];
            row.push(MNode::Delim { beg: Some('('), end: Some(')'), sep: None, grow: true, shp_match: false, elems: vec![n] });
            changed = true;
        }
    }
    changed.then(|| Math { nodes: vec![MNode::EqArr { rows: out }], omml: String::new(), ..math.clone() })
}

/// The equation colour the kept source OMML carries, as the reader lifts it.
fn omml_color(omml: &str) -> Option<Rgb> {
    kept_omath(omml, |e| lift_color(&mut read_omath(e, MathJc::default())))
}

/// `f` of the `m:oMath` element in kept source OMML.
fn kept_omath<T>(omml: &str, f: impl FnOnce(&El) -> Option<T>) -> Option<T> {
    if omml.is_empty() {
        return None;
    }
    let root = parse_kept(omml)?;
    f(if root.name == "m:oMath" { &root } else { root.find("m:oMath")? })
}

/// [`write_equation`] for an equation whose colour is automatic: its runs without a colour of their
/// own say so (`w:color w:val="auto"`), or Word would give them the colour of the paragraph's
/// style. In source OMML only the colours change, and nothing where it already says it
/// ([`is_auto_color`]).
pub fn write_equation_auto(w: &mut W, linear: &str, display: bool, math: &Math) {
    let changed;
    let math = if math.omml.is_empty() {
        math
    } else if is_well_formed(&math.omml) {
        changed = auto_source(&math.omml).map(|omml| Math { omml, ..math.clone() });
        changed.as_ref().unwrap_or(math)
    } else {
        // Broken source isn't written back: the nodes are, in no colour but their own.
        changed = Some(Math { omml: String::new(), ..math.clone() });
        changed.as_ref().unwrap_or(math)
    };
    let runs = std::mem::replace(&mut w.runs, Runs::WordAuto);
    write_equation(w, linear, display, math, omml_color(&math.omml));
    w.runs = runs;
}

/// Well-formed source OMML with automatic colours. `None` where it has them, or where they don't
/// fit in what the writer takes ([`is_well_formed`]): then it stays as it is.
fn auto_source(omml: &str) -> Option<String> {
    let limits = craft_xml::Limits { max_nodes: super::MAX_ELEMENTS.saturating_mul(2), ..craft_xml::Limits::DEFAULT };
    // With its namespace declarations, which the source may need to be written back.
    let mut e = Options::default().with_limits(limits).parse(omml.as_bytes()).ok()?;
    if is_auto_color(&e) {
        return None;
    }
    set_auto_color(&mut e, omml_color(omml), 0);
    Some(e.to_xml()).filter(|x| is_well_formed(x))
}

/// Give the runs in `e` an automatic colour, and the lines and brackets around them (`m:ctrlPr`), but
/// not one with a colour of its own (other than `shared`, the whole equation's). Tracked deletions stay as they are.
fn set_auto_color(e: &mut El, shared: Option<Rgb>, level: usize) {
    if level > MAX_LEVELS || matches!(e.name.as_str(), "w:del" | "w:moveFrom") {
        return;
    }
    if !is_run(e) && e.name != "m:ctrlPr" {
        for c in e.elements_mut() {
            set_auto_color(c, shared, level + 1);
        }
        return;
    }
    // Tracked `m:ctrlPr` has a `w:ins` or `w:del` in place of its `w:rPr` (EG_RPrMath), and the
    // properties in there. Deleted ones stay as they are.
    if e.name == "m:ctrlPr" && (e.child("w:ins").is_some() || e.child("w:del").is_some()) {
        if let Some(ins) = e.child_mut("w:ins").filter(|i| i.child("w:del").is_none()) {
            auto_color_props(ins, shared);
        }
        return;
    }
    auto_color_props(e, shared);
}

/// [`set_auto_color`] in the `w:rPr` of `e`, which gets one without it.
fn auto_color_props(e: &mut El, shared: Option<Rgb>) {
    let own = e.child("w:rPr").and_then(|p| p.child("w:color")).and_then(|c| c.attr_or_plain("w:val")).and_then(Rgb::parse);
    if own.is_some() && own != shared {
        return;
    }
    if e.child("w:rPr").is_none()
        && let Some(pr) = e.child_mut("a:rPr")
    {
        // DrawingML has no automatic colour: without a fill, the run has none.
        if shared.is_some() {
            pr.children.retain(|n| !matches!(n, Node::El(c) if c.name == "a:solidFill"));
        }
        return;
    }
    if e.child("w:rPr").is_none() {
        // After the math properties.
        let at = e.children.iter().position(|n| matches!(n, Node::El(c) if c.name == "m:rPr")).map_or(0, |i| i + 1);
        e.children.insert(at, Node::El(El::new("w:rPr")));
    }
    let Some(pr) = e.child_mut("w:rPr") else { return };
    pr.children.retain(|n| !matches!(n, Node::El(c) if c.name == "w:color"));
    // `w:color` follows these in `w:rPr` (CT_RPr, ECMA-376 Part 1 §17.3.2.28).
    const BEFORE: &[&str] = &[
        "w:rStyle",
        "w:rFonts",
        "w:b",
        "w:bCs",
        "w:i",
        "w:iCs",
        "w:caps",
        "w:smallCaps",
        "w:strike",
        "w:dstrike",
        "w:outline",
        "w:shadow",
        "w:emboss",
        "w:imprint",
        "w:noProof",
        "w:snapToGrid",
        "w:vanish",
        "w:webHidden",
        "w:ins",
        "w:del",
        "w:moveFrom",
        "w:moveTo",
    ];
    let at = pr.children.iter().rposition(|n| matches!(n, Node::El(c) if BEFORE.contains(&c.name.as_str()))).map_or(0, |i| i + 1);
    pr.children.insert(at, Node::El(El::new("w:color").with_attr("w:val", "auto")));
}

/// The settings part's `m:mathPr` (CT_MathPr order; `m:wrapIndent` and `m:wrapRight` are a choice).
pub fn math_pr(w: &mut W, m: &MathProps) {
    w.open("m:mathPr", &[]);
    let bin = match m.brk_bin {
        BrkBin::Before => "before",
        BrkBin::After => "after",
        BrkBin::Repeat => "repeat",
    };
    val(w, "m:brkBin", bin);
    let sub = match m.brk_bin_sub {
        BrkBinSub::MinusMinus => "--",
        BrkBinSub::MinusPlus => "-+",
        BrkBinSub::PlusMinus => "+-",
    };
    val(w, "m:brkBinSub", sub);
    if m.wrap_right {
        w.empty("m:wrapRight", &[]);
    } else {
        let indent = if m.wrap_indent.is_finite() { m.wrap_indent.clamp(0.0, 1584.0) } else { crate::math::DEFAULT_WRAP_INDENT };
        val(w, "m:wrapIndent", &twips(indent));
    }
    w.close("m:mathPr");
}

fn val(w: &mut W, name: &str, v: &str) {
    w.empty(name, &[("m:val", v)]);
}

fn arg(w: &mut W, name: &str, a: &[MNode], depth: usize) {
    if a.is_empty() {
        w.empty(name, &[]);
        return;
    }
    w.open(name, &[]);
    arg_inner(w, a, depth + 1);
    w.close(name);
}

fn arg_inner(w: &mut W, a: &[MNode], depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    for n in a {
        node(w, n, depth);
    }
}

fn ctrl(w: &mut W) {
    w.open("m:ctrlPr", &[]);
    match w.runs {
        Runs::Word | Runs::WordAuto => {
            w.open("w:rPr", &[]);
            w.empty("w:rFonts", &[("w:ascii", "Cambria Math"), ("w:hAnsi", "Cambria Math")]);
            w.empty("w:i", &[]);
            w.close("w:rPr");
        }
        Runs::DrawingMl { size } => drawingml_rpr(w, size, false, true, None, "Cambria Math"),
    }
    w.close("m:ctrlPr");
}

/// A DrawingML `a:rPr`: `size` in hundredths of a point, `color` as a solid fill.
fn drawingml_rpr(w: &mut W, size: Option<u32>, bold: bool, italic: bool, color: Option<Rgb>, font: &str) {
    let size = size.map(|s| s.to_string());
    let mut attrs = vec![("lang", "en-US")];
    if let Some(s) = &size {
        attrs.push(("sz", s));
    }
    if bold {
        attrs.push(("b", "1"));
    }
    if italic {
        attrs.push(("i", "1"));
    }
    w.open("a:rPr", &attrs);
    if let Some(c) = color {
        w.open("a:solidFill", &[]);
        w.empty("a:srgbClr", &[("val", &c.hex())]);
        w.close("a:solidFill");
    }
    w.empty("a:latin", &[("typeface", font)]);
    w.close("a:rPr");
}

fn char_prop(w: &mut W, name: &str, c: Option<char>) {
    let s = c.map(|c| c.to_string()).unwrap_or_default();
    val(w, name, &s);
}

fn write_matrix(w: &mut W, n: &MNode, depth: usize) {
    let MNode::Matrix { rows, col_jc } = n else { return };
    // Every row is padded to the widest one, so a ragged matrix is clamped to the reader's
    // caps rather than written as rows × widest cells (#3643).
    let rows = rows.get(..rows.len().min(MAX_MATRIX_ROWS)).unwrap_or_default();
    let cols = rows.iter().map(|r| r.len()).max().unwrap_or(0).clamp(1, MAX_MATRIX_COLS);
    w.open("m:m", &[]);
    w.open("m:mPr", &[]);
    w.open("m:mcs", &[]);
    for c in 0..cols {
        let jc = match col_jc.get(c).copied().unwrap_or_default() {
            ColJc::Center => "center",
            ColJc::Left => "left",
            ColJc::Right => "right",
        };
        w.open("m:mc", &[]);
        w.open("m:mcPr", &[]);
        val(w, "m:count", "1");
        val(w, "m:mcJc", jc);
        w.close("m:mcPr");
        w.close("m:mc");
    }
    w.close("m:mcs");
    ctrl(w);
    w.close("m:mPr");
    for row in rows {
        w.open("m:mr", &[]);
        for c in 0..cols {
            arg(w, "m:e", row.get(c).map(|v| v.as_slice()).unwrap_or(&[]), depth);
        }
        w.close("m:mr");
    }
    w.close("m:m");
}

fn write_nary(w: &mut W, n: &MNode, depth: usize) {
    let MNode::Nary { chr, lim_loc, grow, sub_hide, sup_hide, sub, sup, e } = n else { return };
    w.open("m:nary", &[]);
    w.open("m:naryPr", &[]);
    if *chr != '∫' {
        char_prop(w, "m:chr", Some(*chr));
    }
    match lim_loc {
        Some(LimLoc::UndOvr) => val(w, "m:limLoc", "undOvr"),
        Some(LimLoc::SubSup) => val(w, "m:limLoc", "subSup"),
        None => {}
    }
    if *grow {
        val(w, "m:grow", "1");
    }
    if *sub_hide {
        val(w, "m:subHide", "1");
    }
    if *sup_hide {
        val(w, "m:supHide", "1");
    }
    ctrl(w);
    w.close("m:naryPr");
    arg(w, "m:sub", sub, depth);
    arg(w, "m:sup", sup, depth);
    arg(w, "m:e", e, depth);
    w.close("m:nary");
}

fn node(w: &mut W, n: &MNode, depth: usize) {
    match n {
        MNode::Run(r) => run(w, r),
        MNode::Frac { kind, num, den } => {
            w.open("m:f", &[]);
            w.open("m:fPr", &[]);
            match kind {
                FracKind::Bar => {}
                FracKind::Skewed => val(w, "m:type", "skw"),
                FracKind::Linear => val(w, "m:type", "lin"),
                FracKind::NoBar => val(w, "m:type", "noBar"),
            }
            ctrl(w);
            w.close("m:fPr");
            arg(w, "m:num", num, depth);
            arg(w, "m:den", den, depth);
            w.close("m:f");
        }
        MNode::Script { kind, base, sub, sup } => {
            let (el, pr) = match kind {
                ScriptKind::Sup => ("m:sSup", "m:sSupPr"),
                ScriptKind::Sub => ("m:sSub", "m:sSubPr"),
                ScriptKind::SubSup => ("m:sSubSup", "m:sSubSupPr"),
                ScriptKind::Pre => ("m:sPre", "m:sPrePr"),
            };
            w.open(el, &[]);
            w.open(pr, &[]);
            ctrl(w);
            w.close(pr);
            if *kind == ScriptKind::Pre {
                arg(w, "m:sub", sub, depth);
                arg(w, "m:sup", sup, depth);
                arg(w, "m:e", base, depth);
            } else {
                arg(w, "m:e", base, depth);
                if matches!(kind, ScriptKind::Sub | ScriptKind::SubSup) {
                    arg(w, "m:sub", sub, depth);
                }
                if matches!(kind, ScriptKind::Sup | ScriptKind::SubSup) {
                    arg(w, "m:sup", sup, depth);
                }
            }
            w.close(el);
        }
        MNode::Rad { deg, deg_hide, e } => {
            w.open("m:rad", &[]);
            w.open("m:radPr", &[]);
            if *deg_hide {
                val(w, "m:degHide", "1");
            }
            ctrl(w);
            w.close("m:radPr");
            arg(w, "m:deg", deg, depth);
            arg(w, "m:e", e, depth);
            w.close("m:rad");
        }
        MNode::Nary { .. } => write_nary(w, n, depth),
        MNode::Delim { beg, end, sep, grow, shp_match, elems } => {
            w.open("m:d", &[]);
            w.open("m:dPr", &[]);
            if *beg != Some('(') {
                char_prop(w, "m:begChr", *beg);
            }
            if *sep != Some('|') {
                char_prop(w, "m:sepChr", *sep);
            }
            if *end != Some(')') {
                char_prop(w, "m:endChr", *end);
            }
            if !grow {
                val(w, "m:grow", "0");
            }
            if *shp_match {
                val(w, "m:shp", "match");
            }
            ctrl(w);
            w.close("m:dPr");
            for e in elems {
                arg(w, "m:e", e, depth);
            }
            w.close("m:d");
        }
        MNode::Func { name, e } => {
            w.open("m:func", &[]);
            w.open("m:funcPr", &[]);
            ctrl(w);
            w.close("m:funcPr");
            arg(w, "m:fName", name, depth);
            arg(w, "m:e", e, depth);
            w.close("m:func");
        }
        MNode::Lim { upper, e, lim } => {
            let (el, pr) = if *upper { ("m:limUpp", "m:limUppPr") } else { ("m:limLow", "m:limLowPr") };
            w.open(el, &[]);
            w.open(pr, &[]);
            ctrl(w);
            w.close(pr);
            arg(w, "m:e", e, depth);
            arg(w, "m:lim", lim, depth);
            w.close(el);
        }
        MNode::Acc { chr, e } => {
            w.open("m:acc", &[]);
            w.open("m:accPr", &[]);
            char_prop(w, "m:chr", Some(*chr));
            ctrl(w);
            w.close("m:accPr");
            arg(w, "m:e", e, depth);
            w.close("m:acc");
        }
        MNode::Bar { top, e } => {
            w.open("m:bar", &[]);
            w.open("m:barPr", &[]);
            val(w, "m:pos", if *top { "top" } else { "bot" });
            ctrl(w);
            w.close("m:barPr");
            arg(w, "m:e", e, depth);
            w.close("m:bar");
        }
        MNode::BorderBox { hide, strike, e } => {
            w.open("m:borderBox", &[]);
            w.open("m:borderBoxPr", &[]);
            for (on, name) in hide.iter().zip(["m:hideTop", "m:hideBot", "m:hideLeft", "m:hideRight"]) {
                if *on {
                    val(w, name, "1");
                }
            }
            for (on, name) in strike.iter().zip(["m:strikeH", "m:strikeV", "m:strikeBLTR", "m:strikeTLBR"]) {
                if *on {
                    val(w, name, "1");
                }
            }
            ctrl(w);
            w.close("m:borderBoxPr");
            arg(w, "m:e", e, depth);
            w.close("m:borderBox");
        }
        MNode::Boxed { e } => {
            w.open("m:box", &[]);
            w.open("m:boxPr", &[]);
            ctrl(w);
            w.close("m:boxPr");
            arg(w, "m:e", e, depth);
            w.close("m:box");
        }
        MNode::GroupChr { chr, top, e } => {
            w.open("m:groupChr", &[]);
            w.open("m:groupChrPr", &[]);
            char_prop(w, "m:chr", Some(*chr));
            val(w, "m:pos", if *top { "top" } else { "bot" });
            val(w, "m:vertJc", if *top { "bot" } else { "top" });
            ctrl(w);
            w.close("m:groupChrPr");
            arg(w, "m:e", e, depth);
            w.close("m:groupChr");
        }
        MNode::EqArr { rows } => {
            w.open("m:eqArr", &[]);
            w.open("m:eqArrPr", &[]);
            // Numbered rows (`#`) stretch across the line so the number reaches the margin.
            if rows.iter().any(|r| crate::math::has_number_mark(r)) {
                val(w, "m:maxDist", "1");
            }
            ctrl(w);
            w.close("m:eqArrPr");
            for r in rows {
                arg(w, "m:e", r, depth);
            }
            w.close("m:eqArr");
        }
        MNode::Matrix { .. } => write_matrix(w, n, depth),
        MNode::Phant { show, zero_wid, zero_asc, zero_desc, e } => {
            w.open("m:phant", &[]);
            w.open("m:phantPr", &[]);
            val(w, "m:show", if *show { "1" } else { "0" });
            for (on, name) in [(*zero_wid, "m:zeroWid"), (*zero_asc, "m:zeroAsc"), (*zero_desc, "m:zeroDesc")] {
                if on {
                    val(w, name, "1");
                }
            }
            ctrl(w);
            w.close("m:phantPr");
            arg(w, "m:e", e, depth);
            w.close("m:phant");
        }
    }
}

fn run(w: &mut W, r: &MRun) {
    w.open("m:r", &[]);
    let sty = r.sty.map(|s| match s {
        MSty::Plain => "p",
        MSty::Bold => "b",
        MSty::Italic => "i",
        MSty::BoldItalic => "bi",
    });
    // `CT_RPR` holds `m:nor` or `m:scr`/`m:sty`, not both, and Word drops the `m:sty` of a normal-text
    // run: its bold and italic go in the host's run properties, where the reader takes them back (#6073).
    let sty = sty.filter(|_| !r.nor);
    let scr = match r.scr {
        _ if r.nor => None,
        MScr::Roman => None,
        MScr::Script => Some("script"),
        MScr::Fraktur => Some("fraktur"),
        MScr::DoubleStruck => Some("double-struck"),
        MScr::SansSerif => Some("sans-serif"),
        MScr::Monospace => Some("monospace"),
    };
    if sty.is_some() || scr.is_some() || r.nor || r.lit || r.brk.is_some() {
        w.open("m:rPr", &[]);
        if r.lit {
            w.empty("m:lit", &[]);
        }
        if r.nor {
            w.empty("m:nor", &[]);
        }
        if let Some(s) = scr {
            val(w, "m:scr", s);
        }
        if let Some(s) = sty {
            val(w, "m:sty", s);
        }
        match r.brk {
            Some(0) => w.empty("m:brk", &[]),
            Some(n) => w.empty("m:brk", &[("m:alnAt", &n.to_string())]),
            None => {}
        }
        w.close("m:rPr");
    }
    let font = r.font.as_deref().filter(|_| r.nor).unwrap_or("Cambria Math");
    // Normal text's bold and italic (see `sty` above).
    let bold = r.nor && matches!(r.sty, Some(MSty::Bold | MSty::BoldItalic));
    let italic = r.nor && matches!(r.sty, Some(MSty::Italic | MSty::BoldItalic));
    if let Runs::DrawingMl { size } = w.runs {
        let size = r.size.and_then(hundredths).or(size);
        drawingml_rpr(w, size, bold, italic, r.color, font);
        w.leaf("m:t", &[("xml:space", "preserve")], &r.text);
        w.close("m:r");
        return;
    }

    w.open("w:rPr", &[]);
    w.empty("w:rFonts", &[("w:ascii", font), ("w:hAnsi", font)]);
    if bold {
        w.empty("w:b", &[]);
    }
    if italic {
        w.empty("w:i", &[]);
    }
    if let Some(c) = r.color {
        w.val("w:color", &c.hex());
    } else if matches!(w.runs, Runs::WordAuto) {
        w.val("w:color", "auto");
    }
    if let Some(sz) = r.size {
        let hp = (sz * 2.0).round().clamp(2.0, 3276.0) as i64;
        w.val("w:sz", &hp.to_string());
        w.val("w:szCs", &hp.to_string());
    }
    w.close("w:rPr");
    w.leaf("m:t", &[("xml:space", "preserve")], &r.text);
    w.close("m:r");
}

#[cfg(test)]
mod tests;
