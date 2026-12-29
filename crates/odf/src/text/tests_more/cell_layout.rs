//! Objects placed from the page in a table cell: laid out in the cell, or on the page (ODF 1.3
//! §20.267 `style:flow-with-text`, Word's "Layout in table cell").

use crate::text::import;
use crate::text::tests::{NS_T, content_of, export_model, package};
use craft_wordmodel::Document;

/// Whether each floating object, by its width in points, is laid out outside of its cell.
fn outside(d: &Document) -> Vec<(i32, bool)> {
    let mut out = Vec::new();
    let mut note = |p: &craft_wordmodel::Paragraph| {
        out.extend(p.objects.iter().filter_map(|o| o.frame()).map(|(w, _, f)| (w.round() as i32, f.outside_cell)));
    };
    for b in d.body.iter().chain(d.parts.values().flat_map(|p| &p.blocks)) {
        craft_wordmodel::walk::each_para(b, 0, &mut note);
    }
    out.sort_unstable();
    out
}

/// A paragraph with a rectangle `w` points wide, `anchor`ed so, in graphic style `style`: `held` in
/// its text's area or `free` of it.
fn anchored(style: &str, w: u32, anchor: &str) -> String {
    format!(
        r#"<text:p><draw:rect text:anchor-type="{anchor}" draw:style-name="{style}" svg:x="10pt" svg:y="10pt" svg:width="{w}pt" svg:height="20pt"/>text</text:p>"#
    )
}

fn shape(style: &str, w: u32) -> String {
    anchored(style, w, "paragraph")
}

/// A document of `before` and a table of `cells`.
fn in_cells(before: &str, cells: &[String]) -> Document {
    let style = |name: &str, flow: &str| {
        format!(
            r#"<style:style style:name="{name}" style:family="graphic"><style:graphic-properties style:wrap="run-through" style:horizontal-pos="from-left" style:horizontal-rel="page" style:vertical-pos="from-top" style:vertical-rel="page" style:flow-with-text="{flow}"/></style:style>"#
        )
    };
    let columns = "<table:table-column/>".repeat(cells.len());
    let cells: String = cells.iter().map(|c| format!("<table:table-cell>{c}</table:table-cell>")).collect();
    let content = format!(
        r#"<office:document-content {NS_T} xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0"><office:automatic-styles>{}{}</office:automatic-styles><office:body><office:text>{before}<table:table>{columns}<table:table-row>{cells}</table:table-row></table:table><text:p/></office:text></office:body></office:document-content>"#,
        style("held", "true"),
        style("free", "false"),
    );
    import(&package(&content, None)).unwrap()
}

#[test]
fn an_object_placed_from_the_page_stays_in_its_table_cell() {
    let d = in_cells(&shape("free", 30), &[shape("held", 40), shape("free", 50)]);
    // The one in no cell isn't outside of one.
    let read = [(30, false), (40, false), (50, true)];
    assert_eq!(outside(&d), read);

    let saved = export_model(&d).unwrap();
    assert_eq!(outside(&import(&saved).unwrap()), read);
    // Anchored to the page, it would be placed from it whatever its style says.
    let content = content_of(&saved);
    let held = content.split("<draw:rect").find(|s| s.contains(r#"svg:width="40pt""#)).unwrap();
    assert!(held.contains(r#"text:anchor-type="paragraph""#), "{held}");
}

/// The paragraphs and tables of `d`'s first table cell.
fn first_cell(d: &mut Document) -> &mut craft_wordmodel::Blocks {
    let table = d.body.iter_mut().map(std::sync::Arc::make_mut).find_map(|b| match b {
        craft_wordmodel::Block::Table(t) => Some(t),
        _ => None,
    });
    &mut table.unwrap().rows[0].cells[0].blocks
}

#[test]
fn the_text_of_a_box_in_a_cell_is_in_no_cell() {
    let boxed = format!(
        r#"<text:p><draw:frame text:anchor-type="paragraph" svg:width="90pt" svg:height="90pt"><draw:text-box>{}</draw:text-box></draw:frame></text:p>"#,
        shape("free", 40)
    );
    assert_eq!(outside(&in_cells("", &[boxed])), [(40, false), (90, false)]);
}

#[test]
fn the_text_of_a_note_in_a_cell_is_in_no_cell() {
    let note = r#"<text:p><text:note text:note-class="footnote"><text:note-citation>1</text:note-citation><text:note-body><text:p>note</text:p></text:note-body></text:note></text:p>"#;
    let mut d = in_cells("", &[shape("held", 40) + note]);
    // A shape in the note's own text, as Word files have.
    let shape = first_cell(&mut d).remove(0);
    d.parts.values_mut().next().unwrap().blocks.push(shape);
    let content = content_of(&export_model(&d).unwrap());
    assert!(content.contains("<draw:rect") && !content.contains(r#"style:flow-with-text="true""#), "{content}");
}

#[test]
fn an_object_on_a_numbered_page_stays_on_it() {
    let page = r#"page" text:anchor-page-number="3"#;
    let d = in_cells("", &[anchored("free", 40, page), anchored("held", 50, page)]);
    let saved = export_model(&d).unwrap();
    assert_eq!(content_of(&saved).matches(&format!(r#"text:anchor-type="{page}""#)).count(), 2);
    assert_eq!(outside(&d), [(40, true), (50, false)]);
}

/// Word's inside and outside margins are written as the page's text area, as its margins are.
#[test]
fn an_object_placed_from_the_inside_margin_stays_in_its_cell() {
    use craft_wordmodel::para::{Anchor, InlineObject};
    let mut d = in_cells("", &[shape("held", 40)]);
    let craft_wordmodel::Block::Para(p) = std::sync::Arc::make_mut(&mut first_cell(&mut d)[0]) else { panic!("a paragraph") };
    let Some(InlineObject::Shape { float, .. }) = p.objects.first_mut() else { panic!("a shape") };
    float.h_rel = Anchor::InsideMargin;
    assert_eq!(outside(&import(&export_model(&d).unwrap()).unwrap()), [(40, false)]);
}
