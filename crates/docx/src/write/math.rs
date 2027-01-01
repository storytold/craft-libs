//! Office Math (OMML) written with `craft_math::omml`.

use craft_wordmodel::math::{Math, MathProps};
use craft_wordmodel::props::Rgb;

use crate::xml::W;

/// Write an equation, keeping its source when possible and applying the run colour
/// through `craft_math`. `m:oMath` is a sibling of `w:r`, not its child: put `w:vanish`
/// on the runs and operator formatting inside it (ECMA-376 Part 1 §§17.3.2, 22.1).
pub fn write_equation(w: &mut W, linear: &str, display: bool, math: &Math, color: Option<Rgb>, hidden: bool) {
    let xml = craft_math::omml::write_str(linear, display, math, color);
    if hidden && let Ok(mut equation) = crate::xml::parse_as_written_strict(xml.as_bytes()) {
        hide_runs(&mut equation);
        w.raw(&equation.to_xml());
    } else {
        w.raw(&xml);
    }
}

fn hide_runs(e: &mut craft_xml::El) {
    use craft_xml::{El, Node};
    if !matches!(e.name.as_str(), "m:r" | "w:r" | "m:ctrlPr") {
        e.elements_mut().for_each(hide_runs);
    } else if let Some(p) = e.child_mut("w:rPr") {
        if let Some(v) = p.child_mut("w:vanish") {
            v.set_attr("w:val", "1");
        } else {
            // As in rpr: after the font and text effects, before colour, size and changes.
            let before = [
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
            ];
            let at = p.children.iter().position(|n| matches!(n, Node::El(k) if !before.contains(&k.name.as_str()))).unwrap_or(p.children.len());
            p.children.insert(at, El::new("w:vanish").into());
        }
    } else if e.child("a:rPr").is_none() {
        // A math run's optional m:rPr precedes the WordprocessingML properties.
        let at = e.children.iter().position(|n| matches!(n, Node::El(k) if k.name != "m:rPr")).unwrap_or(e.children.len());
        e.children.insert(at, El::new("w:rPr").with_child(El::new("w:vanish")).into());
    }
}

/// `math` with its `#(n)` equation numbers resolved from `counter`, when it has any.
pub fn resolve_numbers(math: &Math, display: bool, counter: &mut u32) -> Option<Math> {
    craft_math::omml::resolve_numbers(math, display, counter)
}

/// `m:mathPr`.
pub fn math_pr(w: &mut W, m: &MathProps) {
    let mut o = craft_math::omml::W::default();
    craft_math::omml::math_pr(&mut o, m);
    w.raw(&o.s);
}
