//! Automatic paragraph spacing (Word's HTML-style space before and after, as its Normal (Web)
//! style has): ODF only has lengths, so a document is saved with the lengths it amounts to.

use std::borrow::Cow;
use std::rc::Rc;
use std::sync::Arc;

use craft_wordmodel::props::ParaProps;
use craft_wordmodel::resolve::ResolvedPara;
use craft_wordmodel::styles::{StyleKind, StyleSheet};
use craft_wordmodel::table::Table;
use craft_wordmodel::walk::each_para;
use craft_wordmodel::{Block, Blocks, Document};

/// `doc` with the space its automatic spacing amounts to stated in points, in its styles and in
/// its paragraphs: none at the top of the document, a header, a note or a text box, at either end
/// of a table cell and between the items of a list.
pub(super) fn stated(doc: &Document) -> Cow<'_, Document> {
    let styled = has_auto(&doc.styles.default_para) || doc.styles.styles.iter().any(|s| has_auto(&s.para));
    let mut found = styled;
    let stories = || std::iter::once(&doc.body).chain(doc.parts.values().map(|p| &p.blocks));
    if !found {
        stories().flatten().for_each(|b| each_para(b, 0, &mut |p| found |= has_auto(&p.props)));
    }
    if !found {
        return Cow::Borrowed(doc);
    }
    let sheet = &doc.styles;
    let mut out = doc.clone();
    for blocks in std::iter::once(&mut out.body).chain(out.parts.values_mut().map(|p| &mut p.blocks)) {
        state_in(blocks, doc, Place { top: true, bottom: false });
    }
    if styled {
        let styles = Arc::make_mut(&mut out.styles);
        let props = sheet.resolve_para(&ParaProps { style: None, ..sheet.default_para.clone() });
        state(&mut styles.default_para, &props, Place { top: false, bottom: false }, false);
        for s in &mut styles.styles {
            let props = sheet.resolve_para(&match s.kind {
                StyleKind::Paragraph => ParaProps { style: Some(s.id.clone()), ..Default::default() },
                // A table style's formatting is not in a paragraph style's chain, only in its own.
                StyleKind::Table => sheet.table_style(&s.id).unwrap_or_default().para,
                _ => ParaProps { style: None, ..s.para.clone() },
            });
            state(&mut s.para, &props, Place { top: false, bottom: false }, false);
        }
    }
    Cow::Owned(out)
}

/// The sides on which a paragraph has no automatic space, because of what is there.
#[derive(Clone, Copy)]
struct Place {
    top: bool,
    bottom: bool,
}

/// States the spacing that `own`, resolved as `all`, sets itself or has none of at `place`; with
/// `whole`, also what it doesn't set.
fn state(own: &mut ParaProps, all: &ResolvedPara, place: Place, whole: bool) {
    if all.before_auto && place.top {
        own.space_before = Some(0.0);
    } else if whole || own.space_before.is_some() || own.space_before_auto.is_some() {
        own.space_before = Some(all.space_before);
    }
    if all.after_auto && place.bottom {
        own.space_after = Some(0.0);
    } else if whole || own.space_after.is_some() || own.space_after_auto.is_some() {
        own.space_after = Some(all.space_after);
    }
    (own.space_before_auto, own.space_after_auto) = (None, None);
}

fn has_auto(p: &ParaProps) -> bool {
    p.space_before_auto.is_some() || p.space_after_auto.is_some()
}

/// The paragraph formatting of `t`'s style, which its cells' paragraphs have under their own.
fn table_para(t: &Table, sheet: &StyleSheet) -> Rc<ParaProps> {
    Rc::new(t.props.style.as_deref().and_then(|s| sheet.table_style(s)).unwrap_or_default().para)
}

/// Whether `b`, in a table whose style gives `table`, has a paragraph that automatic spacing is
/// set for, in its tables too.
fn concerned(b: &Block, sheet: &StyleSheet, table: &Rc<ParaProps>) -> bool {
    let mut todo = vec![(b, Rc::clone(table))];
    while let Some((b, table)) = todo.pop() {
        match b {
            Block::Para(p) => {
                let all = sheet.resolve_para_in(&p.props, Some(&table));
                if all.before_auto || all.after_auto || has_auto(&p.props) || has_auto(&table) {
                    return true;
                }
            }
            Block::Table(t) => {
                let table = table_para(t, sheet);
                todo.extend(t.rows.iter().flat_map(|r| &r.cells).flat_map(|c| &c.blocks).map(|b| (&**b, Rc::clone(&table))));
            }
        }
    }
    false
}

/// The list each of `blocks` is in, as it is written: a paragraph kept in the item above it
/// (`list_item`) is in that one's.
fn lists(blocks: &Blocks, doc: &Document) -> Vec<Option<u32>> {
    let mut last = None;
    let list = |b: &Arc<Block>| {
        last = b.as_para().and_then(|p| match doc.styles.resolve_para(&p.props).numbering.filter(|n| n.num != 0) {
            Some(n) => Some(craft_flow::list_identity(doc, n.num)),
            None => last.filter(|_| p.props.list_item.is_some()),
        });
        last
    };
    blocks.iter().map(list).collect()
}

/// [`state`] for the paragraphs in `blocks`, whose first and last ones are at `ends`, however
/// deep its tables nest. Blocks without automatic spacing stay shared with the document.
fn state_in(blocks: &mut Blocks, doc: &Document, ends: Place) {
    let sheet = &doc.styles;
    let mut todo = vec![(blocks, ends, Rc::new(ParaProps::default()))];
    while let Some((blocks, ends, table)) = todo.pop() {
        let lists = lists(blocks, doc);
        let last = lists.len().saturating_sub(1);
        // Whether the blocks `i` and `j` are items of one list.
        let one_list = |i: usize, j: Option<usize>| lists[i].is_some() && j.and_then(|j| *lists.get(j)?) == lists[i];
        for (i, b) in blocks.iter_mut().enumerate() {
            let place =
                Place { top: (ends.top && i == 0) || one_list(i, i.checked_sub(1)), bottom: (ends.bottom && i == last) || one_list(i, Some(i + 1)) };
            if !concerned(b, sheet, &table) {
                continue;
            }
            match Arc::make_mut(b) {
                Block::Para(p) => {
                    let all = sheet.resolve_para_in(&p.props, Some(&table));
                    // The table style's spacing gives way to the paragraph style's once it is a length.
                    state(&mut p.props, &all, place, has_auto(&table));
                }
                Block::Table(t) => {
                    let table = table_para(t, sheet);
                    todo.extend(cells(t).map(|c| (c, Place { top: true, bottom: true }, Rc::clone(&table))));
                }
            }
        }
    }
}

fn cells(t: &mut Table) -> impl Iterator<Item = &mut Blocks> {
    t.rows.iter_mut().flat_map(|r| r.cells.iter_mut()).map(|c| &mut c.blocks)
}
