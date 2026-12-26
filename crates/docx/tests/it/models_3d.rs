//! 3D models (`am3d:model3d`, [MS-ODRAWXML] 2.31): shown as their picture, and kept, with their
//! file, their camera and their turn, when the document is saved. They were flattened to the picture.
//!
//! The markup is written from the published schema; no file made by Office is used.

use std::io::{Read, Write};
use std::sync::Arc;

use craft_wordmodel::graphic::{Embedded, EmbeddedRef};
use craft_wordmodel::{Block, Document, InlineObject, Paragraph};

const NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006""#;
const ROOT_RELS: &str = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
const MODEL_NS: &str = "http://schemas.microsoft.com/office/drawing/2017/model3d";
const MODEL_REL: &str = "http://schemas.microsoft.com/office/2017/06/relationships/model3d";
const GLB: &[u8] = b"glTF the model's own bytes";

fn png() -> Vec<u8> {
    let mut out = Vec::new();
    image::RgbaImage::from_pixel(2, 1, image::Rgba([200, 40, 40, 255]))
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in entries {
        z.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(bytes).unwrap();
    }
    z.finish().unwrap().into_inner()
}

fn parts(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    (0..z.len())
        .map(|i| {
            let mut f = z.by_index(i).unwrap();
            let mut b = Vec::new();
            f.read_to_end(&mut b).unwrap();
            (f.name().unwrap().into_owned(), b)
        })
        .collect()
}

fn part(bytes: &[u8], name: &str) -> String {
    parts(bytes).into_iter().find(|(n, _)| n == name).map(|(_, b)| String::from_utf8(b).unwrap()).unwrap()
}

/// What to leave out of the file.
#[derive(Clone, Copy, PartialEq)]
enum Without {
    Nothing,
    /// The fallback and the model's own picture.
    Pictures,
    /// The model's file.
    Model,
    /// The `mc:AlternateContent` around it, with its fallback.
    Alternate,
}

/// A document with one 3D model, 200 × 100 points, turned 30° about Y.
fn document(without: Without) -> Vec<u8> {
    let frame = r#"<wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="2540000" cy="1270000"/><wp:docPr id="1" name="3D Model 1" descr="A chair"/><wp:cNvGraphicFramePr/>"#;
    let raster = if without == Without::Pictures { "" } else { r#"<am3d:raster rName="R" rVer="1"><am3d:blip r:embed="rIdPic"/></am3d:raster>"# };
    let model = format!(
        r#"<w:drawing>{frame}<a:graphic><a:graphicData uri="{MODEL_NS}"><am3d:model3d xmlns:am3d="{MODEL_NS}" r:embed="rIdModel"><am3d:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="2540000" cy="1270000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></am3d:spPr><am3d:camera><am3d:pos x="0" y="0" z="60000000"/><am3d:up dx="0" dy="36000000" dz="0"/><am3d:lookAt x="0" y="0" z="0"/><am3d:perspective fov="2700000"/></am3d:camera><am3d:trans><am3d:meterPerModelUnit n="1" d="1"/><am3d:rot ay="1800000"/></am3d:trans>{raster}<am3d:objViewport viewportSz="3000000"/></am3d:model3d></a:graphicData></a:graphic></wp:inline></w:drawing>"#
    );
    let picture = format!(
        r#"<w:drawing>{frame}<a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="1" name="3D Model 1"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="rIdPic"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="2540000" cy="1270000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing>"#
    );
    let run = match without {
        Without::Alternate => model,
        Without::Pictures => {
            format!(r#"<mc:AlternateContent><mc:Choice xmlns:am3d="{MODEL_NS}" Requires="am3d">{model}</mc:Choice></mc:AlternateContent>"#)
        }
        _ => format!(
            r#"<mc:AlternateContent><mc:Choice xmlns:am3d="{MODEL_NS}" Requires="am3d">{model}</mc:Choice><mc:Fallback>{picture}</mc:Fallback></mc:AlternateContent>"#
        ),
    };
    let doc = format!(r#"<w:document {NS}><w:body><w:p><w:r><w:t>Look: </w:t></w:r><w:r>{run}</w:r></w:p></w:body></w:document>"#);
    let rels = format!(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdModel" Type="{MODEL_REL}" Target="media/model3d1.glb"/><Relationship Id="rIdPic" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image1.png"/></Relationships>"#
    );
    let types = r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Default Extension="glb" ContentType="model/gltf.binary"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#;
    let png = png();
    let mut entries: Vec<(&str, &[u8])> = vec![
        ("[Content_Types].xml", types.as_bytes()),
        ("_rels/.rels", ROOT_RELS.as_bytes()),
        ("word/document.xml", doc.as_bytes()),
        ("word/_rels/document.xml.rels", rels.as_bytes()),
        ("word/media/image1.png", &png),
    ];
    if without != Without::Model {
        entries.push(("word/media/model3d1.glb", GLB));
    }
    zip(&entries)
}

fn picture(d: &mut Document) -> &mut InlineObject {
    let Block::Para(p) = Arc::make_mut(&mut d.body[0]) else { panic!("a paragraph") };
    p.objects.iter_mut().find(|o| matches!(o, InlineObject::Image { .. })).unwrap()
}

fn model(d: &mut Document) -> Option<Arc<Embedded>> {
    let InlineObject::Image { ole, .. } = picture(d) else { unreachable!() };
    ole.clone().filter(|m| m.is_model_3d())
}

#[test]
fn a_model_keeps_its_file_view_and_picture_through_saves() {
    for without in [Without::Nothing, Without::Alternate] {
        let mut d = craft_docx::read(&document(without)).unwrap();
        for _ in 0..2 {
            assert!(model(&mut d).is_some());
            assert_eq!(picture(&mut d).alt_text(), "A chair");
            let saved = craft_docx::write(&d).unwrap();
            let doc = part(&saved, "word/document.xml");
            assert_eq!(doc.matches("<am3d:model3d").count(), 1, "{doc}");
            for kept in
                [r#"Requires="am3d""#, r#"am3d:rot ay="1800000""#, r#"am3d:pos x="0" y="0" z="60000000""#, r#"viewportSz="3000000""#, "<mc:Fallback>"]
            {
                assert!(doc.contains(kept), "{kept}: {doc}");
            }
            let all = parts(&saved);
            assert_eq!(all.iter().filter(|(_, b)| b == GLB).count(), 1, "one copy of the model");
            assert_eq!(all.iter().filter(|(n, _)| n.ends_with(".png")).count(), 1, "one picture, shared by both branches");
            assert!(part(&saved, "[Content_Types].xml").contains("model/gltf.binary"));
            assert!(part(&saved, "word/_rels/document.xml.rels").contains(MODEL_REL));
            d = craft_docx::read(&saved).unwrap();
        }
    }
}

/// The view is a length on the page: it grows with the frame, so the model fills it as before.
#[test]
fn a_resized_model_is_resized_in_both_branches() {
    let mut d = craft_docx::read(&document(Without::Nothing)).unwrap();
    let InlineObject::Image { w, h, .. } = picture(&mut d) else { unreachable!() };
    (*w, *h) = (400.0, 200.0);
    let doc = part(&craft_docx::write(&d).unwrap(), "word/document.xml");
    assert!(doc.contains(r#"viewportSz="6000000""#), "{doc}");
    assert!(!doc.contains(r#"cx="2540000""#) && doc.matches(r#"cx="5080000" cy="2540000""#).count() >= 4, "{doc}");
}

/// Without any picture the model is still there, for an app to draw, and still saved.
#[test]
fn a_model_without_a_picture_is_kept() {
    let mut d = craft_docx::read(&document(Without::Pictures)).unwrap();
    let InlineObject::Image { media, .. } = picture(&mut d) else { unreachable!() };
    assert!(media.is_empty());
    let saved = craft_docx::write(&d).unwrap();
    let doc = part(&saved, "word/document.xml");
    assert!(doc.contains("<am3d:model3d") && !doc.contains("mc:Fallback"), "{doc}");
    assert!(model(&mut craft_docx::read(&saved).unwrap()).is_some());
}

/// A model whose file is gone is only its picture, and is saved as one.
#[test]
fn a_model_without_its_file_is_its_picture() {
    let mut d = craft_docx::read(&document(Without::Model)).unwrap();
    assert!(model(&mut d).is_none());
    let doc = part(&craft_docx::write(&d).unwrap(), "word/document.xml");
    assert!(doc.contains("<pic:pic>") && !doc.contains("am3d:model3d"), "{doc}");
}

/// One an app made: its file put in the document, its markup without a picture of its own.
#[test]
fn a_new_model_is_saved_and_read_back() {
    let mut d = Document::new();
    let mut add = |bytes: &[u8]| {
        craft_docx::add_embedded_part(&mut d.passthrough, ("word/media/model3d", ".glb"), "model/gltf.binary", bytes.to_vec()).unwrap()
    };
    let (file, other) = (add(GLB), add(b"glTF another"));
    assert_ne!(file, other);
    assert_eq!(add(GLB), file, "the same model is kept once");
    let refs = vec![EmbeddedRef { id: "rId1".into(), kind: MODEL_REL.into(), target: file, external: false }];
    let xml = format!(
        r#"<am3d:model3d xmlns:am3d="{MODEL_NS}" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" r:embed="rId1"><am3d:trans><am3d:rot ax="60000"/></am3d:trans></am3d:model3d>"#
    );
    let media = d.add_media(png(), "png");
    let ole = Some(Arc::new(Embedded { xml, refs }));
    let o =
        InlineObject::Image { media, w: 50.0, h: 50.0, alt: String::new(), float: Default::default(), crop: [0.0; 4], fx: Default::default(), ole };
    let mut p = Paragraph::new();
    p.insert_object(0, o, &Default::default()).unwrap();
    d.body = vec![craft_wordmodel::para_block(p)];
    let saved = craft_docx::write(&d).unwrap();
    assert_eq!(parts(&saved).iter().filter(|(_, b)| b.starts_with(b"glTF")).count(), 1, "only the model used is written");
    let back = model(&mut craft_docx::read(&saved).unwrap()).unwrap();
    assert!(back.xml.contains(r#"ax="60000""#), "{}", back.xml);
}

/// `bytes` with `from` in the part `name` replaced by `to`.
fn with(bytes: &[u8], name: &str, from: &str, to: &str) -> Vec<u8> {
    let mut all = parts(bytes);
    let (_, part) = all.iter_mut().find(|(n, _)| n == name).unwrap();
    let text = String::from_utf8(std::mem::take(part)).unwrap();
    assert!(text.contains(from), "{from}");
    *part = text.replace(from, to).into_bytes();
    zip(&all.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect::<Vec<_>>())
}

/// A model is kept only with a file of its own, for the readers its document offered it to.
#[test]
fn a_model_that_cannot_be_kept_as_it_is_becomes_its_picture() {
    let (doc, rels) = ("word/document.xml", "word/_rels/document.xml.rels");
    let file = r#"Target="media/model3d1.glb""#;
    let whole = document(Without::Nothing);
    for (part_name, from, to) in [
        (rels, file, r#"Target="https://example.com/a.glb" TargetMode="External""#),
        (rels, MODEL_REL, "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image"),
        (doc, r#"Requires="am3d""#, r#"xmlns:zz="urn:zz" Requires="am3d zz""#),
    ] {
        let mut d = craft_docx::read(&with(&whole, part_name, from, to)).unwrap();
        assert!(model(&mut d).is_none(), "{to}");
        let saved = part(&craft_docx::write(&d).unwrap(), doc);
        assert!(saved.contains("<pic:pic>") && !saved.contains("am3d:model3d"), "{to}: {saved}");
    }
}

/// Some producers leave the prefix of a relationship attribute out.
#[test]
fn a_model_that_names_its_file_without_a_prefix_is_kept() {
    let bytes = with(&document(Without::Nothing), "word/document.xml", r#"r:embed="rIdModel""#, r#"embed="rIdModel""#);
    let saved = craft_docx::write(&craft_docx::read(&bytes).unwrap()).unwrap();
    assert!(parts(&saved).iter().any(|(_, b)| b == GLB));
    assert!(model(&mut craft_docx::read(&saved).unwrap()).is_some());
}

/// The part a model names is one of its own document: in another, that name may be another model.
#[test]
fn a_model_adopted_by_another_document_does_not_take_its_model() {
    let mut other = Document::new();
    let file = craft_docx::add_embedded_part(&mut other.passthrough, ("word/media/model3d", ".glb"), "model/gltf.binary", b"glTF another".to_vec());
    assert_eq!(file.as_deref(), Some("word/media/model3d1.glb"), "the name the adopted model has too");
    let d = craft_docx::read(&document(Without::Nothing)).unwrap();
    other.body = other.adopt_blocks(d, true, &mut 0).into_iter().map(Arc::new).collect();
    let doc = part(&craft_docx::write(&other).unwrap(), "word/document.xml");
    assert!(doc.contains("<pic:pic>") && !doc.contains("am3d:model3d"), "{doc}");
}

/// A part is shared only when it is the same in all: numbering with gaps doesn't hide it, and
/// another content type makes it another part.
#[test]
fn an_added_part_is_shared_only_with_the_same_part() {
    let mut d = Document::new();
    let mut add = |stem: &str, ct: &str| craft_docx::add_embedded_part(&mut d.passthrough, (stem, ".glb"), ct, GLB.to_vec()).unwrap();
    let kept = add("word/media/model3d1", "model/gltf.binary");
    assert_eq!(add("word/media/model3d", "model/gltf.binary"), kept, "{kept} is numbered 11");
    assert_ne!(add("word/media/model3d", "application/octet-stream"), kept);
}
