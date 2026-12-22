//! A picture saved as a vector beside a raster fallback (`asvg:svgBlip` in the blip's extension
//! list) keeps its vector through a save; only the fallback was read, so the vector was lost.

use std::collections::BTreeMap;
use std::io::{Read, Write};

use craft_wordmodel::InlineObject;

const NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture" xmlns:asvg="http://schemas.microsoft.com/office/drawing/2016/SVG/main""#;
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

fn png() -> Vec<u8> {
    let mut out = Vec::new();
    image::RgbaImage::from_pixel(2, 2, image::Rgba([20, 90, 200, 255]))
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

fn svg(fill: &str) -> Vec<u8> {
    format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="2" height="2"><rect width="2" height="2" fill="{fill}"/></svg>"#).into_bytes()
}

/// A paragraph holding a picture: raster `rId1`, and the vector relationship `vector` when given.
fn picture(id: u32, vector: Option<&str>) -> String {
    let ext = vector.map_or_else(String::new, |v| {
        format!(r#"<a:extLst><a:ext uri="{{96DAC541-7B7A-43D3-8B79-37D633B846F1}}"><asvg:svgBlip r:embed="{v}"/></a:ext></a:extLst>"#)
    });
    format!(
        r#"<w:p><w:r><w:drawing><wp:inline><wp:extent cx="254000" cy="254000"/><wp:docPr id="{id}" name="Picture {id}"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:blipFill><a:blip r:embed="rId1">{ext}</a:blip></pic:blipFill><pic:spPr/></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#
    )
}

/// A package whose document relates `rId1` to a PNG and each of `vectors` (id, target, external).
fn package(body: &str, vectors: &[(&str, &str, bool)], parts: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let root = format!(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{REL}/officeDocument" Target="word/document.xml"/></Relationships>"#
    );
    let mut rels = format!(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{REL}/image" Target="media/image1.png"/>"#
    );
    for (id, target, external) in vectors {
        let mode = if *external { r#" TargetMode="External""# } else { "" };
        rels.push_str(&format!(r#"<Relationship Id="{id}" Type="{REL}/image" Target="{target}"{mode}/>"#));
    }
    rels.push_str("</Relationships>");
    let document = format!(r#"<w:document {NS}><w:body>{body}<w:sectPr/></w:body></w:document>"#);
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let mut entries = vec![
        ("_rels/.rels", root.into_bytes()),
        ("word/document.xml", document.into_bytes()),
        ("word/_rels/document.xml.rels", rels.into_bytes()),
        ("word/media/image1.png", png()),
    ];
    entries.extend(parts.iter().map(|(name, bytes)| (*name, bytes.clone())));
    for (name, bytes) in entries {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(&bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn unzip(bytes: &[u8]) -> BTreeMap<String, Vec<u8>> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    (0..zip.len())
        .map(|i| {
            let mut file = zip.by_index(i).unwrap();
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes).unwrap();
            (file.name().unwrap().to_string(), bytes)
        })
        .collect()
}

/// For each picture of a saved package, in order: the bytes its `asvg:svgBlip` relates to.
fn saved_vectors(bytes: &[u8]) -> Vec<Option<Vec<u8>>> {
    let parts = unzip(bytes);
    saved_vector_parts(bytes).into_iter().map(|name| Some(parts[&name?].clone())).collect()
}

/// For each picture of a saved package, in order: the part its `asvg:svgBlip` relates to.
fn saved_vector_parts(bytes: &[u8]) -> Vec<Option<String>> {
    let parts = unzip(bytes);
    let text = |name: &str| String::from_utf8(parts[name].clone()).unwrap();
    let rels = text("word/_rels/document.xml.rels");
    let target = |id: &str| {
        let rel = rels.split("<Relationship ").find(|r| r.contains(&format!(r#"Id="{id}""#))).expect("the relationship");
        rel.split(r#"Target=""#).nth(1).and_then(|t| t.split('"').next()).expect("its target").to_string()
    };
    text("word/document.xml")
        .split("<pic:pic>")
        .skip(1)
        .map(|pic| {
            let id = pic.split("<asvg:svgBlip r:embed=\"").nth(1)?.split('"').next()?;
            Some(format!("word/{}", target(id)))
        })
        .collect()
}

fn pictures(d: &craft_wordmodel::Document) -> usize {
    d.body.iter().filter_map(|b| b.as_para()).flat_map(|p| &p.objects).filter(|o| matches!(o, InlineObject::Image { .. })).count()
}

#[test]
fn a_pictures_vector_survives_two_saves_beside_its_raster_fallback() {
    let file = package(&picture(1, Some("rId2")), &[("rId2", "media/image2.svg", false)], &[("word/media/image2.svg", svg("red"))]);
    let once = craft_docx::write(&craft_docx::read(&file).unwrap()).unwrap();
    assert_eq!(saved_vectors(&once), [Some(svg("red"))]);
    assert!(unzip(&once).values().any(|bytes| *bytes == png()), "the raster fallback is still in the package");
    let twice = craft_docx::write(&craft_docx::read(&once).unwrap()).unwrap();
    assert_eq!(saved_vectors(&twice), [Some(svg("red"))]);
}

/// Pictures that share one fallback's pixels are told apart by their vectors, and one with no
/// vector does not take a neighbour's.
#[test]
fn pictures_sharing_a_fallback_keep_their_own_vector_or_none() {
    let body = [picture(1, Some("rId2")), picture(2, Some("rId3")), picture(3, None)].concat();
    let file = package(
        &body,
        &[("rId2", "media/image2.svg", false), ("rId3", "media/image3.svg", false)],
        &[("word/media/image2.svg", svg("red")), ("word/media/image3.svg", svg("blue"))],
    );
    let saved = craft_docx::write(&craft_docx::read(&file).unwrap()).unwrap();
    assert_eq!(saved_vectors(&saved), [Some(svg("red")), Some(svg("blue")), None]);
    // The fallback they share is still one part, however often the file is saved.
    let rasters = |file: &[u8]| unzip(file).values().filter(|bytes| **bytes == png()).count();
    assert_eq!(rasters(&saved), 1);
    let twice = craft_docx::write(&craft_docx::read(&saved).unwrap()).unwrap();
    assert_eq!(saved_vectors(&twice), [Some(svg("red")), Some(svg("blue")), None]);
    assert_eq!(rasters(&twice), 1);
}

/// A vector is saved as an SVG part whatever its part was called: one with no extension, or
/// another format's, that starts with a byte-order mark, a comment or a document type.
#[test]
fn a_vector_under_another_name_is_saved_as_an_svg_part() {
    let late = |before: &str| [before.as_bytes(), &svg("red")].concat();
    let body = [picture(1, Some("rId2")), picture(2, Some("rId3")), picture(3, Some("rId4"))].concat();
    let vectors = [
        ("word/media/vector", late("\u{feff}<!-- a > drawing -->\n")),
        ("word/media/drawing.png", late("<?xml version=\"1.0\"?><!DOCTYPE svg [<!ENTITY e \"<x>\">]>")),
        ("word/media/plain.svg", svg("blue")),
    ];
    let file = package(&body, &[("rId2", "media/vector", false), ("rId3", "media/drawing.png", false), ("rId4", "media/plain.svg", false)], &vectors);
    let saved = craft_docx::write(&craft_docx::read(&file).unwrap()).unwrap();
    assert_eq!(saved_vectors(&saved), vectors.clone().map(|(_, bytes)| Some(bytes)));
    for part in saved_vector_parts(&saved) {
        let part = part.expect("a vector");
        assert!(part.ends_with(".svg"), "{part}");
    }
    let types = String::from_utf8(unzip(&saved)["[Content_Types].xml"].clone()).unwrap();
    assert!(types.contains("image/svg+xml"), "{types}");
}

/// A document type's internal subset may quote its own delimiters: the vector after it is still
/// the picture's.
#[test]
fn a_vector_after_a_document_type_with_quoted_delimiters_is_kept() {
    let vector = [b"<!DOCTYPE svg [<!ENTITY e \"]>\"><!ENTITY f '[>'>]>\n".as_slice(), &svg("red")].concat();
    let file = package(&picture(1, Some("rId2")), &[("rId2", "media/image2.svg", false)], &[("word/media/image2.svg", vector.clone())]);
    let saved = craft_docx::write(&craft_docx::read(&file).unwrap()).unwrap();
    assert_eq!(saved_vectors(&saved), [Some(vector)]);
}

/// Fallbacks with the same pixels in parts of different types each keep a part of their own type.
#[test]
fn fallbacks_of_different_types_do_not_share_a_part() {
    let second = picture(2, Some("rId3")).replace(r#"<a:blip r:embed="rId1">"#, r#"<a:blip r:embed="rId4">"#);
    let file = package(
        &[picture(1, Some("rId2")), second].concat(),
        &[("rId2", "media/image2.svg", false), ("rId3", "media/image3.svg", false), ("rId4", "media/copy.jpg", false)],
        &[("word/media/image2.svg", svg("red")), ("word/media/image3.svg", svg("blue")), ("word/media/copy.jpg", png())],
    );
    let saved = craft_docx::write(&craft_docx::read(&file).unwrap()).unwrap();
    let parts = unzip(&saved);
    let rels = String::from_utf8(parts["word/_rels/document.xml.rels"].clone()).unwrap();
    let document = String::from_utf8(parts["word/document.xml"].clone()).unwrap();
    let rasters: Vec<&str> = document
        .split("<a:blip r:embed=\"")
        .skip(1)
        .map(|blip| {
            let id = blip.split('"').next().expect("the relationship id");
            let rel = rels.split("<Relationship ").find(|r| r.contains(&format!(r#"Id="{id}""#))).expect("the relationship");
            rel.split(r#"Target=""#).nth(1).and_then(|t| t.split('"').next()).expect("its target")
        })
        .collect();
    assert!(matches!(rasters[..], [a, b] if a.ends_with(".png") && b.ends_with(".jpg")), "{rasters:?}");
}

/// A part that is not an SVG is not taken for a picture's vector: the raster picture stays.
#[test]
fn a_part_that_is_not_an_svg_is_not_a_pictures_vector() {
    let body = [picture(1, Some("rId2")), picture(2, Some("rId3"))].concat();
    let file = package(
        &body,
        &[("rId2", "media/notes.svg", false), ("rId3", "document.xml", false)],
        &[("word/media/notes.svg", b"<!-- svg --><notes><svg/></notes>".to_vec())],
    );
    let d = craft_docx::read(&file).unwrap();
    assert_eq!(pictures(&d), 2);
    assert!(d.svg_pictures.is_empty(), "{:?}", d.svg_pictures);
    assert_eq!(saved_vectors(&craft_docx::write(&d).unwrap()), [None, None]);
}

/// The vector is optional: one outside the file (never fetched) or absent from the package leaves
/// the picture with its raster, and is not reported as a missing picture.
#[test]
fn a_vector_outside_the_file_or_absent_leaves_the_raster_picture() {
    let body = [picture(1, Some("rId2")), picture(2, Some("rId3")), picture(3, Some("rId9"))].concat();
    let file = package(&body, &[("rId2", "https://example.invalid/a.svg", true), ("rId3", "media/absent.svg", false)], &[]);
    let d = craft_docx::read(&file).unwrap();
    assert_eq!(pictures(&d), 3);
    assert!(d.missing_pictures.list.is_empty(), "{:?}", d.missing_pictures.list);
    assert_eq!(saved_vectors(&craft_docx::write(&d).unwrap()), [None, None, None]);
}

/// Fallbacks share their raster's part whether their bytes are one allocation (as read) or equal
/// copies (as recovered from native JSON).
#[test]
fn fallbacks_recovered_as_copies_still_share_one_raster_part() {
    let body = [picture(1, Some("rId2")), picture(2, Some("rId3")), picture(3, None)].concat();
    let file = package(
        &body,
        &[("rId2", "media/image2.svg", false), ("rId3", "media/image3.svg", false)],
        &[("word/media/image2.svg", svg("red")), ("word/media/image3.svg", svg("blue"))],
    );
    let read = craft_docx::read(&file).unwrap();
    let copies: craft_wordmodel::Document = serde_json::from_str(&serde_json::to_string(&read).unwrap()).unwrap();
    for d in [&read, &copies] {
        let saved = craft_docx::write(d).unwrap();
        assert_eq!(saved_vectors(&saved), [Some(svg("red")), Some(svg("blue")), None]);
        assert_eq!(unzip(&saved).values().filter(|bytes| **bytes == png()).count(), 1);
    }
}
