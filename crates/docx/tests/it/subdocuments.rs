//! Master documents: a `w:subDoc` link to a chapter's own file (ECMA-376 Part 1 §17.17.2) is kept,
//! shown and saved. It was dropped on read, so saving a master document cut off its chapters.

use std::io::{Read, Write};

use craft_wordmodel::props::CharProps;
use craft_wordmodel::{Block, Document, InlineObject, Paragraph};

const W_NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#;
const ROOT_RELS: &str = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;

fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in entries {
        z.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(bytes).unwrap();
    }
    z.finish().unwrap().into_inner()
}

/// The text of part `name` of a saved package.
fn part(bytes: &[u8], name: &str) -> String {
    let mut s = String::new();
    zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap().by_name(name).unwrap().read_to_string(&mut s).unwrap();
    s
}

const SUBDOC: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/subDocument";

/// A master document of `body` with these relationships: (id, target, external).
fn master(body: &str, links: &[(&str, &str, bool)]) -> Vec<u8> {
    let doc = format!(r#"<w:document {W_NS}><w:body>{body}</w:body></w:document>"#);
    let list: String = links
        .iter()
        .map(|(id, target, external)| {
            let mode = if *external { r#" TargetMode="External""# } else { "" };
            format!(r#"<Relationship Id="{id}" Type="{SUBDOC}" Target="{target}"{mode}/>"#)
        })
        .collect();
    let rels = format!(r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{list}</Relationships>"#);
    zip(&[("_rels/.rels", ROOT_RELS.as_bytes()), ("word/document.xml", doc.as_bytes()), ("word/_rels/document.xml.rels", rels.as_bytes())])
}

/// The targets of the document's subdocument links, in order.
fn targets(d: &Document) -> Vec<String> {
    let paras = d.body.iter().filter_map(|b| if let Block::Para(p) = &**b { Some(p) } else { None });
    paras.flat_map(|p| &p.objects).filter_map(|o| o.as_subdocument().map(str::to_string)).collect()
}

const BOOK: &str = r#"<w:p><w:r><w:t>My Book</w:t></w:r></w:p><w:p><w:subDoc r:id="rId8"/></w:p><w:p><w:subDoc r:id="rId9"/></w:p>"#;

#[test]
fn a_master_document_keeps_its_subdocuments() {
    let bytes = master(BOOK, &[("rId8", "Chapter%201.docx", true), ("rId9", "file:///C:/Book/Two.docx", true)]);
    let mut d = craft_docx::read(&bytes).unwrap();
    for _ in 0..2 {
        assert_eq!(targets(&d), ["Chapter%201.docx", "file:///C:/Book/Two.docx"]);
        let saved = craft_docx::write(&d).unwrap();
        let (doc, rels) = (part(&saved, "word/document.xml"), part(&saved, "word/_rels/document.xml.rels"));
        assert_eq!(doc.matches("<w:subDoc r:id=").count(), 2, "{doc}");
        // Outside the package, and named as the file named it.
        for target in ["Chapter%201.docx", "file:///C:/Book/Two.docx"] {
            assert!(rels.contains(&format!(r#"Type="{SUBDOC}" Target="{target}" TargetMode="External""#)), "{rels}");
        }
        d = craft_docx::read(&saved).unwrap();
    }
}

/// Only the file's name is shown, in Word 2003 XML too: the folders in its path may be private.
#[test]
fn a_subdocument_shows_the_name_of_its_file() {
    for target in [
        "Chapter%201.docx",
        "Part/Chapter%201.docx",
        "file:///C:/Users/me/Chapter%201.docx",
        r"C:\Users\me\Chapter 1.docx",
        "%5C%5Cserver%5Cme%5CChapter%201.docx",
    ] {
        let d = craft_docx::read(&master(BOOK, &[("rId8", target, true)])).unwrap();
        let Block::Para(p) = &*d.body[1] else { panic!("a paragraph") };
        assert_eq!(p.plain_text(), "Chapter 1.docx", "{target}");
        let xml = String::from_utf8(craft_docx::write_wordml2003(&d).unwrap()).unwrap();
        assert!(xml.contains("Chapter 1.docx") && !xml.contains("me/") && !xml.contains(r"me\"), "{xml}");
    }
}

/// The name is the same text in both formats, and never the server's: a link that names no file
/// shows nothing, and is still kept.
#[test]
fn a_subdocument_shows_no_server_and_no_control_characters() {
    for (target, shown) in [
        ("https://private.example/", ""),
        ("https://private.example", ""),
        (r"\\private.example", ""),
        ("https://private.example/a/One.docx?key=1", "One.docx"),
        (r"file:///\\private.example\me\One.docx", "One.docx"),
        ("file:///tmp/notes%5Cdraft.docx", r"notes\draft.docx"),
        ("dir/a%09b%0Ac.docx", "a b c.docx"),
    ] {
        let d = craft_docx::read(&master(BOOK, &[("rId8", target, true)])).unwrap();
        let Block::Para(p) = &*d.body[1] else { panic!("a paragraph") };
        assert_eq!(p.plain_text(), shown, "{target}");
        let xml = String::from_utf8(craft_docx::write_wordml2003(&d).unwrap()).unwrap();
        assert!(xml.contains(shown) && !xml.contains("private.example"), "{target}: {xml}");
        assert_eq!(targets(&craft_docx::read(&craft_docx::write(&d).unwrap()).unwrap()), [target]);
    }
}

/// A target far longer than any path is not a file, and each link would hold a copy of it.
#[test]
fn a_subdocument_with_an_endless_target_is_left_out() {
    let d = craft_docx::read(&master(BOOK, &[("rId8", &"a".repeat(100_000), true), ("rId9", "b.docx", true)])).unwrap();
    assert_eq!(targets(&d), ["b.docx"]);
}

/// A link that names nothing, no relationship, or a part inside the package is no subdocument.
#[test]
fn a_subdocument_without_a_file_is_left_out() {
    let body = format!(r#"{BOOK}<w:p><w:subDoc/><w:subDoc r:id="rId7"/><w:r><w:t>The end</w:t></w:r></w:p>"#);
    let d = craft_docx::read(&master(&body, &[("rId8", " ", true), ("rId9", "inside.docx", false)])).unwrap();
    assert!(targets(&d).is_empty());
    let Block::Para(last) = &*d.body[3] else { panic!("a paragraph") };
    assert_eq!(last.plain_text(), "The end", "the text around them stays");
}

/// One made in an app, not read from a file, is written the same way.
#[test]
fn a_new_subdocument_is_saved() {
    let mut p = Paragraph::new();
    p.insert_object(0, InlineObject::subdocument("One.docx".into(), "One.docx".into()), &CharProps::default()).unwrap();
    let mut d = Document::new();
    d.body.push(craft_wordmodel::para_block(p));
    assert_eq!(targets(&craft_docx::read(&craft_docx::write(&d).unwrap()).unwrap()), ["One.docx"]);
}

/// Word 2003 XML has no form of the link here: the file's name stays as text.
#[test]
fn word_2003_xml_names_the_subdocument() {
    let d = craft_docx::read(&master(BOOK, &[("rId8", "Chapter%201.docx", true), ("rId9", "b.docx", true)])).unwrap();
    let xml = String::from_utf8(craft_docx::write_wordml2003(&d).unwrap()).unwrap();
    assert!(xml.contains("Chapter 1.docx") && !xml.contains("subDoc"), "{xml}");
}
