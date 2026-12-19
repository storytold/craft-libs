//! A bookmark keeps its name as written (ECMA-376 Part 1 §17.13.6.2 `bookmarkStart`): a `REF` or
//! `PAGEREF` field finds a bookmark by comparing names, so a name read with its surrounding spaces
//! removed no longer matches the field that names it. The package is built in code.

use std::io::{Read, Write};

const WML: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// `<tag attrs>inner</tag>`, or `<tag attrs/>` when `inner` is empty.
fn el(tag: &str, attrs: &[(&str, &str)], inner: &str) -> String {
    let attrs: String = attrs.iter().map(|(k, v)| format!(" {k}=\"{v}\"")).collect();
    if inner.is_empty() { format!("<{tag}{attrs}/>") } else { format!("<{tag}{attrs}>{inner}</{tag}>") }
}

fn run(text: &str) -> String {
    el("w:r", &[], &el("w:t", &[], text))
}

fn package(body: &str) -> Vec<u8> {
    let main = el("Relationship", &[("Id", "rId1"), ("Type", &format!("{REL}/officeDocument")), ("Target", "word/document.xml")], "");
    let root = el("Relationships", &[("xmlns", "http://schemas.openxmlformats.org/package/2006/relationships")], &main);
    let doc = el("w:document", &[("xmlns:w", WML)], &el("w:body", &[], body));
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, xml) in [("_rels/.rels", root), ("word/document.xml", doc)] {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(xml.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn document_xml(bytes: &[u8]) -> String {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut s = String::new();
    z.by_name("word/document.xml").unwrap().read_to_string(&mut s).unwrap();
    s
}

/// A paragraph holding `text` between a bookmark's start and end.
fn bookmarked(id: &str, name: &str, text: &str) -> String {
    let start = el("w:bookmarkStart", &[("w:id", id), ("w:name", name)], "");
    let end = el("w:bookmarkEnd", &[("w:id", id)], "");
    el("w:p", &[], &(start + &run(text) + &end))
}

/// A paragraph with a `REF` field that names `name` in quotes.
fn reference_to(name: &str) -> String {
    let mark = |kind: &str| el("w:r", &[], &el("w:fldChar", &[("w:fldCharType", kind)], ""));
    let code = el("w:r", &[], &el("w:instrText", &[("xml:space", "preserve")], &format!(" REF \"{name}\" \\h ")));
    el("w:p", &[], &[mark("begin"), code, mark("separate"), run("shown"), mark("end")].concat())
}

/// The `w:name` of every bookmark start in `xml`.
fn bookmark_names(xml: &str) -> Vec<String> {
    xml.split("<w:bookmarkStart ")
        .skip(1)
        .filter_map(|tag| tag.split_once("w:name=\"").and_then(|(_, rest)| rest.split_once('"')).map(|(name, _)| name.to_string()))
        .collect()
}

#[test]
fn a_bookmark_name_keeps_its_surrounding_spaces() {
    for name in ["Chapter two ", " lead", "Plain"] {
        let doc = craft_docx::read(&package(&bookmarked("3", name, "target"))).unwrap();
        let saved = document_xml(&craft_docx::write(&doc).unwrap());
        assert_eq!(bookmark_names(&saved), [name], "{saved}");
    }
}

#[test]
fn a_reference_still_names_the_bookmark_it_pointed_at() {
    let name = "Section 4.2 ";
    let body = bookmarked("1", name, "target") + &reference_to(name);
    let once = craft_docx::write(&craft_docx::read(&package(&body)).unwrap()).unwrap();
    let saved = document_xml(&once);
    // The name inside the field is, after the save, the name of a bookmark.
    assert!(saved.contains(&format!("REF &quot;{name}&quot;")), "{saved}");
    assert!(bookmark_names(&saved).iter().any(|n| n == name), "{saved}");
    // A second save writes the same names.
    let again = document_xml(&craft_docx::write(&craft_docx::read(&once).unwrap()).unwrap());
    assert_eq!(bookmark_names(&again), bookmark_names(&saved));
}

#[test]
fn a_name_of_only_spaces_is_still_no_bookmark() {
    let saved = document_xml(&craft_docx::write(&craft_docx::read(&package(&bookmarked("1", "   ", "x"))).unwrap()).unwrap());
    assert!(bookmark_names(&saved).is_empty(), "{saved}");
}

#[test]
fn the_length_limit_counts_the_name_without_its_edge_spaces() {
    let name = format!("{}{}", "n".repeat(250), " ".repeat(10));
    let saved = document_xml(&craft_docx::write(&craft_docx::read(&package(&bookmarked("1", &name, "x"))).unwrap()).unwrap());
    assert_eq!(bookmark_names(&saved), [name], "{saved}");
}

#[test]
fn a_name_padded_without_end_keeps_its_bookmark_in_bounded_size() {
    let name = format!("{}x{}", " ".repeat(1 << 20), " ".repeat(1 << 20));
    let saved = document_xml(&craft_docx::write(&craft_docx::read(&package(&bookmarked("1", &name, "x"))).unwrap()).unwrap());
    let names = bookmark_names(&saved);
    assert_eq!(names.len(), 1, "the bookmark is kept");
    assert!(names[0].trim() == "x" && names[0].len() <= 512, "kept {} bytes", names[0].len());
}
