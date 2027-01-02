//! Office Math (OMML, ECMA-376 Part 1 §22.1) read with `craft_math::omml`.

use craft_wordmodel::math::{Math, MathJc, MathProps};
use craft_wordmodel::props::Rgb;

use crate::xml::{El, Node};

/// This reader's tree as `craft-xml`'s, which `craft_math::omml` reads. Both use the canonical
/// prefixes (`m:`, `w:`, `mc:`).
// shortcut: copies the equation's subtree; goes when the reader reads craft_xml::El directly.
fn to_craft(e: &El) -> craft_xml::El {
    let mut out = craft_xml::El { name: e.name.clone(), attrs: e.attrs.clone(), children: Vec::with_capacity(e.kids.len()) };
    for k in &e.kids {
        out.children.push(match k {
            Node::El(c) => craft_xml::Node::El(to_craft(c)),
            Node::Text(t) => craft_xml::Node::Text(t.clone()),
        });
    }
    out
}

/// An `m:oMath` element as an equation and the visibility of its placeholder run.
/// Only lift hiding shared by all runs: a hidden paragraph mark alone says nothing
/// about the equation (e.g. after joining a draft to a visible paragraph).
pub fn read_omath(e: &El, jc: MathJc) -> (Math, bool) {
    let mut source = to_craft(e);
    let hidden = {
        let mut runs = source.descendants().filter(|e| matches!(e.name.as_str(), "m:r" | "w:r" | "m:ctrlPr")).peekable();
        runs.peek().is_some()
            && runs.all(|r| {
                let Some(v) = r.path(&["w:rPr", "w:vanish"]) else { return false };
                !v.attr_or_plain("w:val").is_some_and(crate::units::is_off_val)
            })
    };
    if hidden {
        // Clearing Hidden on the equation must also work when the writer reuses its source.
        remove_hiding(&mut source);
    }
    (craft_math::omml::read_omath(&source, jc), hidden)
}

fn remove_hiding(e: &mut craft_xml::El) {
    if matches!(e.name.as_str(), "m:r" | "w:r" | "m:ctrlPr") {
        if let Some(p) = e.child_mut("w:rPr") {
            p.children.retain(|n| !matches!(n, craft_xml::Node::El(v) if v.name == "w:vanish"));
        }
    } else {
        e.elements_mut().for_each(remove_hiding);
    }
}

/// The colour every run of `math` shares, taken off the runs (the run around the equation
/// carries it).
pub fn lift_color(math: &mut Math) -> Option<Rgb> {
    craft_math::omml::lift_color(math)
}

/// The justification an `m:oMathPara` gives its equations.
pub fn para_jc(para: &El) -> MathJc {
    craft_math::omml::para_jc(&to_craft(para))
}

/// `m:mathPr` in the settings part.
pub fn read_math_pr(e: &El) -> MathProps {
    craft_math::omml::read_math_pr(&to_craft(e))
}
