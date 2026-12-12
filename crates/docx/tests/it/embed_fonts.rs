//! The fonts a document embeds in the file it is saved as (ECMA-376 Part 1 §17.8): the files
//! become parts of the package, obfuscated with the key the font table gives, and the table
//! lists them.
use std::collections::BTreeMap;
use std::io::Read;
use std::sync::Arc;

use craft_docx::{FontFace, FontToEmbed};
use craft_wordmodel::props::CharProps;
use craft_wordmodel::{Block, Document, Paragraph};

fn unzip(bytes: &[u8]) -> BTreeMap<String, Vec<u8>> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut out = BTreeMap::new();
    for i in 0..z.len() {
        let mut f = z.by_index(i).unwrap();
        let mut s = Vec::new();
        f.read_to_end(&mut s).unwrap();
        out.insert(f.name().unwrap().to_string(), s);
    }
    out
}

fn text(files: &BTreeMap<String, Vec<u8>>, name: &str) -> String {
    String::from_utf8(files.get(name).unwrap_or_else(|| panic!("no {name} in {:?}", files.keys())).clone()).unwrap()
}

/// A document with one paragraph in one font.
fn doc(font: &str) -> Document {
    let mut d = Document::new();
    let p = Paragraph::with_text("hello", CharProps { font: Some(font.into()), ..Default::default() });
    d.body = vec![Arc::new(Block::Para(p))];
    d
}

#[test]
fn an_embedded_font_is_written_obfuscated_and_reads_back() {
    let mut d = doc("Arial");
    let bytes = vec![7u8; 2048];
    let written = craft_docx::embed_fonts(&mut d, &[FontToEmbed { name: "Arial".into(), faces: vec![(FontFace::Regular, bytes.clone())] }]);
    assert_eq!(written, 1);

    let files = unzip(&craft_docx::write(&d).unwrap());
    let table = text(&files, "word/fontTable.xml");
    assert!(table.contains(r#"<w:embedRegular r:id="rId1" w:fontKey="{"#), "{table}");
    let font = files.get("word/fonts/font1.odttf").unwrap_or_else(|| panic!("no font part in {:?}", files.keys()));
    assert_ne!(font, &bytes, "the file is obfuscated");
    assert!(
        text(&files, "word/_rels/fontTable.xml.rels").contains(r#"relationships/font" Target="fonts/font1.odttf""#),
        "{}",
        text(&files, "word/_rels/fontTable.xml.rels")
    );
    assert!(text(&files, "[Content_Types].xml").contains("obfuscatedFont"), "the font part is typed");

    // The reader undoes the obfuscation: the file it hands over is the one embedded.
    let back = craft_docx::read(&craft_docx::write(&d).unwrap()).unwrap();
    let fonts = craft_docx::embedded_fonts(&back);
    assert_eq!(fonts.len(), 1);
    assert_eq!(fonts[0].name, "Arial");
    assert_eq!(fonts[0].data, bytes);
}

#[test]
fn a_kept_font_table_keeps_its_entries_and_gains_the_font() {
    // A file brought a table of its own: its entries and its fonts stay, and the font embedded
    // now is listed in it.
    let mut d = doc("Arial");
    let kept = r#"<w:fonts xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:font w:name="Fancy Face"><w:family w:val="roman"/></w:font></w:fonts>"#;
    d.passthrough.insert("word/fontTable.xml".into(), Arc::new(kept.as_bytes().to_vec()));
    craft_docx::embed_fonts(&mut d, &[FontToEmbed { name: "Arial".into(), faces: vec![(FontFace::Bold, vec![1u8; 64])] }]);
    let files = unzip(&craft_docx::write(&d).unwrap());
    let table = text(&files, "word/fontTable.xml");
    assert!(table.contains(r#"<w:font w:name="Fancy Face">"#), "the file's own entry stays: {table}");
    assert!(table.contains(r#"<w:font w:name="Arial">"#), "the embedded font is named: {table}");
    assert!(table.contains(r#"<w:embedBold r:id="rId1" w:fontKey="{"#), "{table}");
}

#[test]
fn the_faces_a_font_has_are_written_one_each() {
    let mut d = doc("Arial");
    craft_docx::embed_fonts(
        &mut d,
        &[FontToEmbed {
            name: "Arial".into(),
            faces: vec![
                (FontFace::Regular, vec![1u8; 64]),
                (FontFace::Bold, vec![2u8; 64]),
                (FontFace::Italic, vec![3u8; 64]),
                (FontFace::BoldItalic, vec![4u8; 64]),
            ],
        }],
    );
    let files = unzip(&craft_docx::write(&d).unwrap());
    let table = text(&files, "word/fontTable.xml");
    for face in ["w:embedRegular", "w:embedBold", "w:embedItalic", "w:embedBoldItalic"] {
        assert!(table.contains(face), "{face} is in the table: {table}");
    }
    assert_eq!(table.matches("<w:embed").count(), 4, "one element per face: {table}");
    assert_eq!(files.keys().filter(|k| k.starts_with("word/fonts/")).count(), 4, "{:?}", files.keys());
}
