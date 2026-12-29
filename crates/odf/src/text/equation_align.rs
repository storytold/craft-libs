//! Where a display equation sits on its line. OpenDocument has no justification on the formula
//! itself: a formula object is a frame in line with the text (ODF 1.3 §10.4.3), placed by its
//! paragraph's `fo:text-align` (§20.223). The document model keeps it on the equation
//! (`m:oMathParaPr/m:jc`, ECMA-376 Part 1 §22.1.2.25), which there overrides the paragraph's
//! alignment. So a paragraph that holds only display equations is written aligned as they are
//! justified, and read back the other way.

use super::Document;
use craft_wordmodel::math::MathJc;
use craft_wordmodel::para::{InlineObject, OBJ};
use craft_wordmodel::walk::{each_para, each_para_mut};
use craft_wordmodel::{Align, Block, Blocks, Paragraph};
use std::sync::Arc;

/// The justification of the display equations that are all `p` shows (its first one's), when
/// it holds nothing else but white space.
fn display_jc(p: &Paragraph) -> Option<MathJc> {
    let mut jc = None;
    for o in &p.objects {
        match o {
            InlineObject::Equation { display: true, math, .. } => jc = jc.or(Some(math.jc)),
            _ => return None,
        }
    }
    p.text.chars().all(|c| c == OBJ || c.is_whitespace()).then_some(jc).flatten()
}

/// The side a paragraph aligned `a` puts a lone formula on: a justified line that is the
/// paragraph's last starts at the start edge.
fn side(a: Align) -> Align {
    match a {
        Align::Center | Align::Right => a,
        Align::Left | Align::Justify | Align::Distribute => Align::Left,
    }
}

/// The alignment that shows `p`'s display equations where they are justified, when its own
/// doesn't.
fn wanted(doc: &Document, p: &Paragraph) -> Option<Align> {
    let want = match display_jc(p)? {
        MathJc::Left => Align::Left,
        MathJc::Right => Align::Right,
        MathJc::Center | MathJc::CenterGroup => Align::Center,
    };
    // What the file will say of the paragraph. Normal's own alignment is not written (the default
    // paragraph style states none), so an alignment that is only Normal's reads back as the start
    // edge.
    let normal = side(doc.styles.resolve_para(&Default::default()).align);
    let resolved = side(doc.styles.resolve_para(&p.props).align);
    let written = if p.props.align.is_none() && resolved == normal { Align::Left } else { resolved };
    (written != want).then_some(want)
}

/// `doc` with every paragraph of display equations aligned as they are justified, for the
/// writer; `None` when they all are already (so paragraphs kept as read stay as read).
pub(super) fn aligned(doc: &Document) -> Option<Document> {
    let mut found = false;
    for b in stories(doc) {
        each_para(b, 0, &mut |p| found |= wanted(doc, p).is_some());
    }
    if !found {
        return None;
    }
    let mut out = doc.clone();
    let fix = |bl: &mut Blocks| {
        for b in bl {
            let mut hit = false;
            each_para(b, 0, &mut |p| hit |= wanted(doc, p).is_some());
            if hit {
                each_para_mut(Arc::make_mut(b), 0, &mut |p| {
                    if let Some(a) = wanted(doc, p) {
                        p.props.align = Some(a);
                    }
                });
            }
        }
    };
    fix(&mut out.body);
    out.parts.values_mut().for_each(|part| fix(&mut part.blocks));
    Some(out)
}

/// After reading: every display equation alone in its paragraph justified as that paragraph
/// is aligned, styles included.
pub(super) fn read(doc: &mut Document) {
    let styles = doc.styles.clone();
    let jc_of = |p: &Paragraph| {
        display_jc(p)?;
        Some(match side(styles.resolve_para(&p.props).align) {
            Align::Center => MathJc::Center,
            Align::Right => MathJc::Right,
            _ => MathJc::Left,
        })
    };
    let fix = |bl: &mut Blocks| {
        for b in bl {
            let mut hit = false;
            each_para(b, 0, &mut |p| hit |= jc_of(p).is_some());
            if hit {
                each_para_mut(Arc::make_mut(b), 0, &mut |p| {
                    let Some(jc) = jc_of(p) else { return };
                    for o in &mut p.objects {
                        if let InlineObject::Equation { math, .. } = o {
                            math.jc = jc;
                        }
                    }
                });
            }
        }
    };
    fix(&mut doc.body);
    doc.parts.values_mut().for_each(|part| fix(&mut part.blocks));
}

/// Every top-level block of `doc`: its body's and each part's (headers, notes, text boxes).
fn stories(doc: &Document) -> impl Iterator<Item = &Block> {
    doc.body.iter().chain(doc.parts.values().flat_map(|p| p.blocks.iter())).map(|b| &**b)
}
