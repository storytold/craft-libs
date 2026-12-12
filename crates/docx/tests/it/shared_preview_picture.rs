//! Objects that share a preview picture (ECMA-376 Part 1 §17.3.3.19 `object`: each has a
//! `v:imagedata` relationship to the same image part) write it once: a save related every object to
//! a copy of its own. Each object keeps its own embedded data. Packages are built in code.

use std::io::{Read, Write};

const WML: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// `<tag attrs>inner</tag>`, or `<tag attrs/>` when `inner` is empty.
fn el(tag: &str, attrs: &[(&str, &str)], inner: &str) -> String {
    let attrs: String = attrs.iter().map(|(k, v)| format!(" {k}=\"{v}\"")).collect();
    if inner.is_empty() { format!("<{tag}{attrs}/>") } else { format!("<{tag}{attrs}>{inner}</{tag}>") }
}

fn relationship(id: &str, kind: &str, target: &str) -> String {
    el("Relationship", &[("Id", id), ("Type", &format!("{REL}/{kind}")), ("Target", target)], "")
}

fn relationships(inner: &str) -> String {
    el("Relationships", &[("xmlns", "http://schemas.openxmlformats.org/package/2006/relationships")], inner)
}

/// A run holding object `n`: a preview shape that uses the shared picture, and the object's own data.
fn object(n: u32) -> String {
    let shape_id = format!("obj{n}");
    let preview = el("v:imagedata", &[("r:id", "rIdPic"), ("o:title", "")], "");
    let shape = el("v:shape", &[("id", &shape_id), ("type", "#_x0000_t75"), ("style", "width:15pt;height:14pt"), ("o:ole", "")], &preview);
    let object_id = format!("_{n}");
    let data_id = format!("rIdData{n}");
    let data = el(
        "o:OLEObject",
        &[
            ("Type", "Embed"),
            ("ProgID", "Sample.Object"),
            ("ShapeID", &shape_id),
            ("DrawAspect", "Content"),
            ("ObjectID", &object_id),
            ("r:id", &data_id),
        ],
        "",
    );
    el("w:r", &[], &el("w:object", &[("w:dxaOrig", "300"), ("w:dyaOrig", "280")], &(shape + &data)))
}

fn package(objects: u32) -> Vec<u8> {
    let root = relationships(&relationship("rId1", "officeDocument", "word/document.xml"));
    let mut rels = relationship("rIdPic", "image", "media/preview.png");
    for n in 1..=objects {
        rels += &relationship(&format!("rIdData{n}"), "oleObject", &format!("embeddings/data{n}.bin"));
    }
    let runs: String = (1..=objects).map(object).collect();
    let namespaces =
        [("xmlns:w", WML), ("xmlns:r", REL), ("xmlns:v", "urn:schemas-microsoft-com:vml"), ("xmlns:o", "urn:schemas-microsoft-com:office:office")];
    let doc = el("w:document", &namespaces, &el("w:body", &[], &el("w:p", &[], &runs)));
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(2, 2, image::Rgba([90, 40, 160, 255]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    let default = |extension: &str, content_type: &str| el("Default", &[("Extension", extension), ("ContentType", content_type)], "");
    let types = el(
        "Types",
        &[("xmlns", "http://schemas.openxmlformats.org/package/2006/content-types")],
        &[
            default("rels", "application/vnd.openxmlformats-package.relationships+xml"),
            default("xml", "application/xml"),
            default("png", "image/png"),
            default("bin", "application/vnd.openxmlformats-officedocument.oleObject"),
        ]
        .concat(),
    );
    let mut parts = vec![
        ("[Content_Types].xml".to_string(), types.into_bytes()),
        ("_rels/.rels".to_string(), root.into_bytes()),
        ("word/document.xml".to_string(), doc.into_bytes()),
        ("word/_rels/document.xml.rels".to_string(), relationships(&rels).into_bytes()),
        ("word/media/preview.png".to_string(), png),
    ];
    parts.extend((1..=objects).map(|n| (format!("word/embeddings/data{n}.bin"), format!("data of object {n}").into_bytes())));
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in parts {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(&bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn names(bytes: &[u8]) -> Vec<String> {
    let z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    z.file_names().filter_map(|n| n.ok()).map(|n| n.to_string()).collect()
}

fn part(bytes: &[u8], name: &str) -> String {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut s = String::new();
    z.by_name(name).unwrap().read_to_string(&mut s).unwrap();
    s
}

fn count(names: &[String], prefix: &str) -> usize {
    names.iter().filter(|n| n.starts_with(prefix)).count()
}

#[test]
fn copies_of_an_object_share_its_picture_and_keep_their_own_data() {
    let saved = craft_docx::write(&craft_docx::read(&package(4)).unwrap()).unwrap();
    let names = names(&saved);
    assert_eq!(count(&names, "word/media/"), 1, "one picture for every object: {names:?}");
    assert_eq!(count(&names, "word/embeddings/"), 4, "each object keeps its own data: {names:?}");
    // Every object still shows the picture: its relationship resolves to the one image.
    let xml = part(&saved, "word/document.xml");
    assert_eq!(xml.matches("<v:imagedata").count(), 4, "{xml}");
    let rels = part(&saved, "word/_rels/document.xml.rels");
    let targets: std::collections::BTreeSet<&str> = rels
        .split("<Relationship ")
        .filter(|r| r.contains("/image\""))
        .filter_map(|r| r.split_once("Target=\"").map(|(_, t)| t.split('"').next().unwrap_or("")))
        .collect();
    assert_eq!(targets.len(), 1, "{rels}");
}

#[test]
fn the_shared_picture_survives_another_round_trip() {
    let once = craft_docx::write(&craft_docx::read(&package(3)).unwrap()).unwrap();
    let twice = craft_docx::write(&craft_docx::read(&once).unwrap()).unwrap();
    assert_eq!(count(&names(&twice), "word/media/"), count(&names(&once), "word/media/"));
    assert_eq!(count(&names(&twice), "word/embeddings/"), 3);
}
