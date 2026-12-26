//! Office Math (OMML) written with `craft_math::omml`.

use craft_wordmodel::math::{Math, MathProps};
use craft_wordmodel::props::Rgb;

use crate::xml::W;

/// Write an equation: `m:oMath`, inside `m:oMathPara` for a display equation. The source OMML
/// is written back unchanged when the equation came from a file. `color` (the equation's run
/// colour) goes on every math run without its own: OMML has no equation-level colour. Returns
/// whether the note references in the source were written.
pub fn write_equation(w: &mut W, linear: &str, display: bool, math: &Math, color: Option<Rgb>) -> bool {
    let omml = craft_math::omml::write_str(linear, display, math, color);
    w.raw(&omml);
    has_notes(&omml)
}

/// `math` with its `#(n)` equation numbers resolved from `counter`, when it has any.
pub fn resolve_numbers(math: &Math, display: bool, counter: &mut u32) -> Option<Math> {
    craft_math::omml::resolve_numbers(math, display, counter)
}

/// `omml` with the id of each footnote or endnote reference in it replaced by what `id` gives for
/// it (whether it is a footnote, its id now). A reference `id` has no answer for is left out.
///
/// A run of an equation may hold a note reference (ECMA-376 §22.1.2.87: an `m:r` takes the run
/// content of WordprocessingML). The kept source is written back unchanged, but the file's note
/// ids are given anew on every save.
pub(crate) fn map_note_ids(omml: &str, id: &mut dyn FnMut(bool, &str) -> Option<String>) -> String {
    let mut out = String::with_capacity(omml.len());
    let mut rest = omml;
    while let Some((at, foot)) =
        [("<w:footnoteReference ", true), ("<w:endnoteReference ", false)].into_iter().filter_map(|(tag, foot)| Some((rest.find(tag)?, foot))).min()
    {
        let (before, tail) = rest.split_at(at);
        let Some(end) = tail.find('>') else { break };
        let (tag, after) = tail.split_at(end + 1);
        out.push_str(before);
        rest = after;
        if let Some((head, value)) = tag.split_once(" w:id=\"")
            && let Some((old, end_of_tag)) = value.split_once('"')
            && let Some(new) = id(foot, old)
        {
            out.push_str(&format!("{head} w:id=\"{new}\"{end_of_tag}"));
        }
    }
    out.push_str(rest);
    out
}

/// Whether kept source has note references for [`map_note_ids`].
pub(crate) fn has_notes(omml: &str) -> bool {
    omml.contains("noteReference ")
}

/// `m:mathPr`.
pub fn math_pr(w: &mut W, m: &MathProps) {
    let mut o = craft_math::omml::W::default();
    craft_math::omml::math_pr(&mut o, m);
    w.raw(&o.s);
}
