//! The shape a picture is cut to (`pic:spPr/a:prstGeom`, ECMA-376 Part 1 §20.1.9.18) and its
//! adjust values survive a save (#5192). Original synthetic packages; the picture is generated
//! in code.
use std::io::{Read, Write};

fn png() -> Vec<u8> {
    let mut out = Vec::new();
    image::RgbaImage::from_pixel(2, 2, image::Rgba([200, 120, 40, 255]))
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

/// An inline picture whose `pic:spPr` holds `geom`.
fn package(geom: &str) -> Vec<u8> {
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><w:body><w:p><w:r><w:drawing><wp:inline><wp:extent cx="508000" cy="381000"/><wp:docPr id="1" name="Picture 1"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="0" name="tile.png"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="rIdPic"/></pic:blipFill><pic:spPr>{geom}</pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p><w:sectPr/></w:body></w:document>"#
    );
    let rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let doc_rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdPic" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/tile.png"/></Relationships>"#;
    let types = r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="png" ContentType="image/png"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#;
    let png = png();
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in [
        ("[Content_Types].xml", types.as_bytes()),
        ("_rels/.rels", rels.as_bytes()),
        ("word/document.xml", xml.as_bytes()),
        ("word/_rels/document.xml.rels", doc_rels.as_bytes()),
        ("word/media/tile.png", png.as_slice()),
    ] {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// The picture's `a:prstGeom` element after a read and a save.
fn saved_geom(geom: &str) -> String {
    let doc = craft_docx::read(&package(geom)).unwrap();
    let bytes = craft_docx::write(&doc).unwrap();
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
    let mut xml = String::new();
    z.by_name("word/document.xml").unwrap().read_to_string(&mut xml).unwrap();
    let sp = &xml[xml.find("<pic:spPr").expect("a picture is saved")..];
    let start = sp.find("<a:prstGeom").expect("the picture has a preset shape");
    let end = sp[start..].find("</a:prstGeom>").map(|e| start + e + "</a:prstGeom>".len()).expect("the shape element is closed");
    sp[start..end].to_string()
}

#[test]
fn a_picture_cut_to_a_preset_shape_keeps_it_and_its_adjust_values() {
    let rounded = r#"<a:prstGeom prst="roundRect"><a:avLst><a:gd name="adj" fmla="val 31000"/></a:avLst></a:prstGeom>"#;
    assert_eq!(saved_geom(rounded), rounded);
    // Without adjust values the preset's defaults apply; none are invented.
    let oval = r#"<a:prstGeom prst="ellipse"><a:avLst/></a:prstGeom>"#;
    assert_eq!(saved_geom(oval), oval);
    let arrow =
        r#"<a:prstGeom prst="rightArrow"><a:avLst><a:gd name="adj1" fmla="val 40000"/><a:gd name="adj2" fmla="val 25000"/></a:avLst></a:prstGeom>"#;
    assert_eq!(saved_geom(arrow), arrow);
}

#[test]
fn a_rectangle_or_an_unknown_preset_is_saved_as_a_rectangle() {
    let rect = r#"<a:prstGeom prst="rect"><a:avLst/></a:prstGeom>"#;
    assert_eq!(saved_geom(rect), rect);
    assert_eq!(saved_geom(r#"<a:prstGeom prst="noSuchShape"><a:avLst/></a:prstGeom>"#), rect);
    // A name the drawing gallery knows but `ST_ShapeType` does not.
    assert_eq!(saved_geom(r#"<a:prstGeom prst="textBox"><a:avLst/></a:prstGeom>"#), rect);
    // A guide that is not a plain value is dropped, the shape kept.
    assert_eq!(
        saved_geom(r#"<a:prstGeom prst="roundRect"><a:avLst><a:gd name="adj" fmla="*/ w 1 2"/></a:avLst></a:prstGeom>"#),
        r#"<a:prstGeom prst="roundRect"><a:avLst/></a:prstGeom>"#
    );
}

#[test]
fn a_preset_the_drawing_library_draws_but_does_not_list_is_kept() {
    let routed = r#"<a:prstGeom prst="bentConnector4"><a:avLst><a:gd name="adj1" fmla="val 20000"/><a:gd name="adj2" fmla="val 80000"/></a:avLst></a:prstGeom>"#;
    assert_eq!(saved_geom(routed), routed);
}

#[test]
fn a_guide_needs_a_separator_after_val() {
    let (spaced, run_on) = (
        r#"<a:prstGeom prst="roundRect"><a:avLst><a:gd name="adj" fmla="val 123"/></a:avLst></a:prstGeom>"#,
        r#"<a:prstGeom prst="roundRect"><a:avLst><a:gd name="adj" fmla="val123"/></a:avLst></a:prstGeom>"#,
    );
    assert_eq!(saved_geom(spaced), spaced);
    assert_eq!(saved_geom(run_on), r#"<a:prstGeom prst="roundRect"><a:avLst/></a:prstGeom>"#);
}
