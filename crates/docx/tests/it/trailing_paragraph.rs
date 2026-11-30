//! A story that ends with a table needs a closing paragraph in OOXML. It isn't in the document,
//! so it is written with a hidden mark and takes no room; a story with no blocks keeps a plain
//! empty paragraph. Saved again, the hidden paragraph stays as it was. Synthetic documents.

use craft_wordmodel::{Block, Document, Paragraph, PartKind, Table};
use std::io::Read;
use std::sync::Arc;

fn part(bytes: &[u8], name: &str) -> String {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut s = String::new();
    z.by_name(name).unwrap().read_to_string(&mut s).unwrap();
    s
}

/// A document whose header is `header` and whose body is one line of text.
fn with_header(header: Vec<Arc<Block>>) -> Document {
    let mut d = Document::new();
    d.body = vec![craft_wordmodel::para_block(Paragraph::with_text("Body text", Default::default()))];
    let id = d.add_part(PartKind::Header, header);
    d.last_section.headers.default = Some(id);
    d
}

#[test]
fn a_header_ending_with_a_table_gets_a_hidden_closing_paragraph() {
    let d = with_header(vec![Arc::new(Block::Table(Table::new(1, 2, 300.0)))]);
    let bytes = craft_docx::write(&d).unwrap();
    let hdr = part(&bytes, "word/header1.xml");
    assert!(hdr.ends_with("</w:tbl><w:p><w:pPr><w:rPr><w:vanish/></w:rPr></w:pPr></w:p></w:hdr>"), "{hdr}");
    // Read back it is a paragraph with a hidden mark, and a second save writes it the same.
    let back = craft_docx::read(&bytes).unwrap();
    let blocks = &back.parts.values().next().unwrap().blocks;
    let Some(Block::Para(p)) = blocks.last().map(|b| &**b) else { panic!("{blocks:?}") };
    assert!(p.text.is_empty() && p.mark.hidden == Some(true), "{p:?}");
    assert_eq!(part(&craft_docx::write(&back).unwrap(), "word/header1.xml"), hdr);
}

#[test]
fn an_empty_story_keeps_a_plain_closing_paragraph() {
    let hdr = part(&craft_docx::write(&with_header(Vec::new())).unwrap(), "word/header1.xml");
    assert!(hdr.ends_with("</w:p></w:hdr>") && !hdr.contains("w:vanish"), "{hdr}");
    // A cell with no blocks at all, in a header that ends with its table: the cell's own paragraph
    // is its content and stays visible, while the closing paragraph after the table is hidden.
    let mut t = Table::new(1, 1, 300.0);
    t.rows[0].cells[0].blocks.clear();
    let hdr = part(&craft_docx::write(&with_header(vec![Arc::new(Block::Table(t))])).unwrap(), "word/header1.xml");
    let cell = hdr.split("<w:tc>").nth(1).and_then(|c| c.split("</w:tc>").next()).unwrap_or_else(|| panic!("{hdr}"));
    assert!(cell.contains("<w:p/>") && !cell.contains("w:vanish"), "the cell: {cell}");
    assert!(hdr.ends_with("</w:tbl><w:p><w:pPr><w:rPr><w:vanish/></w:rPr></w:pPr></w:p></w:hdr>"), "{hdr}");
}

/// A header as SAS writes for its tables (lines of text, then a table and nothing after it), saved
/// and read back: the same visible blocks, then only the hidden closing paragraph.
#[test]
fn a_header_ending_with_a_table_keeps_its_visible_blocks_through_a_save() {
    let line = |t: &str| craft_wordmodel::para_block(Paragraph::with_text(t, Default::default()));
    let d = with_header(vec![line("Page 1 of 1"), line("Table 9.1 Invented values"), Arc::new(Block::Table(Table::new(2, 3, 600.0)))]);
    let back = craft_docx::read(&craft_docx::write(&d).unwrap()).unwrap();
    let blocks = &back.parts.values().next().unwrap().blocks;
    assert_eq!(blocks.len(), 4, "{blocks:?}");
    assert!(matches!(&*blocks[2], Block::Table(_)));
    let Block::Para(p) = &*blocks[3] else { panic!("{:?}", blocks[3]) };
    assert!(p.text.is_empty() && p.mark.hidden == Some(true), "{p:?}");
}
