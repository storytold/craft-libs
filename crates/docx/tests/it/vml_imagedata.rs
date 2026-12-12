//! A VML shape is a picture when its own `v:imagedata` names an image (ECMA-376 Part 4 §14.1.2.11):
//! a text box or rectangle may carry an empty `v:imagedata` and is no picture, and the
//! `v:imagedata` of a picture inside a text box belongs to that picture, not to the box. Packages
//! are built in code.

use std::io::{Read, Write};

const WML: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const NAMESPACES: [(&str, &str); 4] =
    [("xmlns:w", WML), ("xmlns:r", REL), ("xmlns:v", "urn:schemas-microsoft-com:vml"), ("xmlns:o", "urn:schemas-microsoft-com:office:office")];

/// `<tag attrs>inner</tag>`, or `<tag attrs/>` when `inner` is empty.
fn el(tag: &str, attrs: &[(&str, &str)], inner: &str) -> String {
    let attrs: String = attrs.iter().map(|(k, v)| format!(" {k}=\"{v}\"")).collect();
    if inner.is_empty() { format!("<{tag}{attrs}/>") } else { format!("<{tag}{attrs}>{inner}</{tag}>") }
}

fn paragraph(content: &str) -> String {
    el("w:p", &[], content)
}

fn text_run(text: &str) -> String {
    el("w:r", &[], &el("w:t", &[], text))
}

fn relationship(id: &str, kind: &str, target: &str) -> String {
    el("Relationship", &[("Id", id), ("Type", &format!("{REL}/{kind}")), ("Target", target)], "")
}

fn relationships(inner: &str) -> String {
    el("Relationships", &[("xmlns", "http://schemas.openxmlformats.org/package/2006/relationships")], inner)
}

fn png() -> Vec<u8> {
    let mut out = Vec::new();
    image::RgbaImage::from_pixel(2, 2, image::Rgba([10, 120, 60, 255]))
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

/// A package whose body is `body` and whose default header holds the paragraph content `header`.
fn package(body: &str, header: &str) -> Vec<u8> {
    let root = relationships(&relationship("rId1", "officeDocument", "word/document.xml"));
    let doc_rels = relationships(&(relationship("rIdH", "header", "header1.xml") + &relationship("rIdPic", "image", "media/dot.png")));
    let hdr_rels = relationships(&relationship("rIdPic", "image", "media/dot.png"));
    let section = el("w:sectPr", &[], &el("w:headerReference", &[("w:type", "default"), ("r:id", "rIdH")], ""));
    let doc = el("w:document", &NAMESPACES, &el("w:body", &[], &(body.to_string() + &section)));
    let hdr = el("w:hdr", &NAMESPACES, &paragraph(header));
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let parts = [
        ("_rels/.rels", root.into_bytes()),
        ("word/document.xml", doc.into_bytes()),
        ("word/_rels/document.xml.rels", doc_rels.into_bytes()),
        ("word/header1.xml", hdr.into_bytes()),
        ("word/_rels/header1.xml.rels", hdr_rels.into_bytes()),
        ("word/media/dot.png", png()),
    ];
    for (name, bytes) in parts {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(&bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn part(bytes: &[u8], name: &str) -> String {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut s = String::new();
    z.by_name(name).unwrap().read_to_string(&mut s).unwrap();
    s
}

/// A positioned, unfilled text box holding `text`, with `extra` (an `imagedata`, or nothing) before its text.
fn text_box(extra: &str, text: &str) -> String {
    let style = "position:absolute;margin-left:72pt;margin-top:36pt;width:120pt;height:18pt";
    let attrs = [("id", "box1"), ("type", "#_x0000_t202"), ("style", style), ("filled", "f"), ("stroked", "f")];
    let content = el("v:textbox", &[], &el("w:txbxContent", &[], &paragraph(&text_run(text))));
    el("w:r", &[], &el("w:pict", &[], &el("v:shape", &attrs, &(extra.to_string() + &content))))
}

fn saved_header(src: &[u8]) -> String {
    part(&craft_docx::write(&craft_docx::read(src).unwrap()).unwrap(), "word/header1.xml")
}

#[test]
fn a_text_box_with_an_empty_imagedata_keeps_its_text() {
    let body = paragraph(&text_run("Body"));
    let plain = saved_header(&package(&body, &text_box("", "Beta words")));
    assert!(plain.contains("Beta words"), "without imagedata: {plain}");
    let empty = el("v:imagedata", &[("o:title", "")], "");
    let with_empty = saved_header(&package(&body, &text_box(&empty, "Beta words")));
    assert!(with_empty.contains("Beta words"), "with an empty imagedata: {with_empty}");
}

#[test]
fn a_text_box_holding_a_picture_keeps_its_text() {
    let inner_picture = el(
        "w:r",
        &[],
        &el("w:pict", &[], &el("v:shape", &[("id", "pic1"), ("style", "width:10pt;height:10pt")], &el("v:imagedata", &[("r:id", "rIdPic")], ""))),
    );
    let content = el("w:txbxContent", &[], &paragraph(&(text_run("Gamma words") + &inner_picture)));
    let style = "position:absolute;margin-left:72pt;margin-top:36pt;width:120pt;height:30pt";
    let header = el(
        "w:r",
        &[],
        &el("w:pict", &[], &el("v:shape", &[("id", "box2"), ("style", style), ("filled", "f"), ("stroked", "f")], &el("v:textbox", &[], &content))),
    );
    let out = craft_docx::write(&craft_docx::read(&package(&paragraph(&text_run("Body")), &header)).unwrap()).unwrap();
    let saved = part(&out, "word/header1.xml");
    assert!(saved.contains("Gamma words"), "{saved}");
    assert!(saved.contains("<w:drawing") || saved.contains("<v:imagedata"), "the nested picture is kept: {saved}");
    let zip = zip::ZipArchive::new(std::io::Cursor::new(out.as_slice())).unwrap();
    assert!(zip.file_names().any(|n| n.is_ok_and(|n| n.starts_with("word/media/"))), "its image is kept");
}

#[test]
fn an_imagedata_that_names_an_image_is_still_a_picture() {
    let picture = el("v:imagedata", &[("r:id", "rIdPic"), ("o:title", "")], "");
    let shape = el("v:shape", &[("id", "pic2"), ("style", "width:24pt;height:24pt")], &picture);
    let body = paragraph(&el("w:r", &[], &el("w:pict", &[], &shape)));
    let out = craft_docx::write(&craft_docx::read(&package(&body, "")).unwrap()).unwrap();
    let saved = part(&out, "word/document.xml");
    assert!(saved.contains("<w:drawing") || saved.contains("<v:imagedata"), "the picture is kept: {saved}");
    let zip = zip::ZipArchive::new(std::io::Cursor::new(out.as_slice())).unwrap();
    assert!(zip.file_names().any(|n| n.is_ok_and(|n| n.starts_with("word/media/"))), "its image is kept");
}
