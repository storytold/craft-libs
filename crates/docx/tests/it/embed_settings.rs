//! The font embedding settings (ECMA-376 Part 1 §17.15.1.40–41 and §17.15.1.74):
//! `w:embedTrueTypeFonts`, `w:embedSystemFonts` and `w:saveSubsetFonts` are read, written
//! and kept on save. Synthetic fixtures written for these tests from the spec.
use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};

const W_NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#;
const RT: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/";

fn zip(entries: &[(&str, String)]) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, text) in entries {
        z.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(text.as_bytes()).unwrap();
    }
    z.finish().unwrap().into_inner()
}

fn unzip(bytes: &[u8]) -> BTreeMap<String, String> {
    let mut z = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut parts = BTreeMap::new();
    for i in 0..z.len() {
        let mut f = z.by_index(i).unwrap();
        let mut s = String::new();
        if f.read_to_string(&mut s).is_ok() {
            parts.insert(f.name().unwrap().to_string(), s);
        }
    }
    parts
}

/// A package whose settings part holds `settings`.
fn fixture(settings: &str) -> Vec<u8> {
    let root_rels = format!(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{RT}officeDocument" Target="word/document.xml"/></Relationships>"#
    );
    let doc_rels = format!(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{RT}settings" Target="settings.xml"/></Relationships>"#
    );
    zip(&[
        ("_rels/.rels", root_rels),
        ("word/document.xml", format!(r#"<w:document {W_NS}><w:body><w:p/></w:body></w:document>"#)),
        ("word/_rels/document.xml.rels", doc_rels),
        ("word/settings.xml", format!(r#"<w:settings {W_NS}>{settings}</w:settings>"#)),
    ])
}

#[test]
fn the_font_settings_are_read_written_and_kept() {
    let doc = craft_docx::read(&fixture("<w:embedTrueTypeFonts/><w:embedSystemFonts/><w:saveSubsetFonts/>")).unwrap();
    assert!(doc.settings.embed_true_type_fonts);
    assert!(doc.settings.embed_system_fonts);
    assert!(doc.settings.save_subset_fonts);

    let parts = unzip(&craft_docx::write(&doc).unwrap());
    let settings = &parts["word/settings.xml"];
    assert!(settings.contains("<w:embedTrueTypeFonts/>"), "{settings}");
    assert!(settings.contains("<w:embedSystemFonts/>"), "{settings}");
    assert!(settings.contains("<w:saveSubsetFonts/>"), "{settings}");
    // CT_Settings' order: the three sit between the background shape and the mirrored margins.
    let embed = settings.find("<w:embedTrueTypeFonts/>").unwrap();
    let subset = settings.find("<w:saveSubsetFonts/>").unwrap();
    assert!(embed < subset, "{settings}");

    let again = craft_docx::read(&craft_docx::write(&doc).unwrap()).unwrap();
    assert!(again.settings.embed_true_type_fonts && again.settings.embed_system_fonts && again.settings.save_subset_fonts);
}

#[test]
fn a_setting_that_is_off_is_not_written() {
    let doc = craft_docx::read(&fixture("<w:embedTrueTypeFonts/>")).unwrap();
    let mut doc = doc;
    doc.settings.embed_true_type_fonts = false;
    let parts = unzip(&craft_docx::write(&doc).unwrap());
    assert!(!parts["word/settings.xml"].contains("w:embedTrueTypeFonts"), "{}", parts["word/settings.xml"]);
}
