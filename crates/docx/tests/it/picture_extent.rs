//! A picture states its size twice: the frame's (`wp:extent`) and its own
//! (`pic:spPr/a:xfrm/a:ext`). A file where they differ keeps both through a save; the picture's
//! own was rewritten to the frame's.

use std::io::{Read, Write};

use craft_wordmodel::para::GroupChild;
use craft_wordmodel::{Block, InlineObject};

const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// A package with one inline picture: its frame is `frame` EMUs, its own extent `own`.
fn docx(frame: (u32, u32), own: (u32, u32)) -> Vec<u8> {
    package(frame, "http://schemas.openxmlformats.org/drawingml/2006/picture", &picture(own))
}

/// A `pic:pic` whose own extent is `own` EMUs.
fn picture(own: (u32, u32)) -> String {
    format!(
        r#"<pic:pic><pic:blipFill><a:blip r:embed="rId1"/></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{}" cy="{}"/></a:xfrm></pic:spPr></pic:pic>"#,
        own.0, own.1
    )
}

/// A package with one inline drawing, `frame` EMUs, holding `payload` as its `uri` graphic data.
fn package(frame: (u32, u32), uri: &str, payload: &str) -> Vec<u8> {
    let root = format!(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{REL}/officeDocument" Target="word/document.xml"/></Relationships>"#
    );
    let rels = format!(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{REL}/image" Target="media/image1.png"/></Relationships>"#
    );
    let document = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="{REL}" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><w:body><w:p><w:r><w:drawing><wp:inline><wp:extent cx="{}" cy="{}"/><wp:docPr id="1" name="Picture 1"/><a:graphic><a:graphicData uri="{uri}">{payload}</a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p><w:sectPr/></w:body></w:document>"#,
        frame.0, frame.1
    );
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(2, 2, image::Rgba([20, 90, 200, 255]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in [
        ("_rels/.rels", root.into_bytes()),
        ("word/document.xml", document.into_bytes()),
        ("word/_rels/document.xml.rels", rels.into_bytes()),
        ("word/media/image1.png", png),
    ] {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(&bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// The saved picture's (frame extent, own extent), EMUs.
fn extents(bytes: &[u8]) -> ((u32, u32), (u32, u32)) {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut xml = String::new();
    zip.by_name("word/document.xml").unwrap().read_to_string(&mut xml).unwrap();
    let pair = |open: &str| {
        let tag = xml.split(open).nth(1).unwrap_or_else(|| panic!("no {open} in {xml}"));
        assert!(xml.split(open).nth(2).is_none(), "more than one {open} in {xml}");
        let n = |name: &str| tag.split(&format!(r#"{name}=""#)).nth(1).and_then(|v| v.split('"').next()).and_then(|v| v.parse().ok()).expect(name);
        (n("cx"), n("cy"))
    };
    (pair("<wp:extent "), pair("<pic:spPr"))
}

#[test]
fn a_pictures_own_extent_that_differs_from_its_frames_survives_two_saves() {
    let (frame, own) = ((1_270_000, 1_270_000), (1_270_000, 635_000));
    let once = craft_docx::write(&craft_docx::read(&docx(frame, own)).unwrap()).unwrap();
    assert_eq!(extents(&once), (frame, own));
    let twice = craft_docx::write(&craft_docx::read(&once).unwrap()).unwrap();
    assert_eq!(extents(&twice), (frame, own));
}

#[test]
fn a_resized_picture_is_saved_with_its_new_size_in_both_places() {
    let mut d = craft_docx::read(&docx((1_270_000, 1_270_000), (1_270_000, 635_000))).unwrap();
    let Block::Para(p) = std::sync::Arc::make_mut(&mut d.body[0]) else { panic!("no paragraph") };
    let picture = p.objects.iter_mut().find(|o| matches!(o, InlineObject::Image { .. })).expect("the picture");
    picture.set_size(50.0, 50.0);
    let (frame, own) = extents(&craft_docx::write(&d).unwrap());
    assert_eq!(frame, own);
    assert_ne!(frame, (1_270_000, 1_270_000));
}

#[test]
fn a_picture_filled_shape_does_not_take_the_extent_of_a_picture_in_its_text() {
    let frame = (1_270_000, 1_270_000);
    let nested = format!(
        r#"<w:drawing><wp:inline><wp:extent cx="254000" cy="127000"/><wp:docPr id="2" name="Picture 2"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture">{}</a:graphicData></a:graphic></wp:inline></w:drawing>"#,
        picture((254_000, 127_000))
    );
    let shape = format!(
        r#"<wps:wsp><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{}" cy="{}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:blipFill><a:blip r:embed="rId1"/><a:stretch><a:fillRect/></a:stretch></a:blipFill></wps:spPr><wps:txbx><w:txbxContent><w:p><w:r>{nested}</w:r></w:p></w:txbxContent></wps:txbx><wps:bodyPr/></wps:wsp>"#,
        frame.0, frame.1
    );
    let d = craft_docx::read(&package(frame, "http://schemas.microsoft.com/office/word/2010/wordprocessingShape", &shape)).unwrap();
    let (saved_frame, own) = extents(&craft_docx::write(&d).unwrap());
    assert_eq!(saved_frame, frame);
    assert_eq!(own, saved_frame);
}

#[test]
fn an_extent_equal_to_the_frames_in_the_file_is_saved_equal_to_it() {
    // Not a whole number of the model's points: the frame's size is not exact once read.
    let size = (13_004_801, 9_000_001);
    let (frame, own) = extents(&craft_docx::write(&craft_docx::read(&docx(size, size)).unwrap()).unwrap());
    assert_eq!(own, frame);
}

#[test]
fn a_picture_moved_into_a_group_is_saved_with_its_size_there() {
    let mut d = craft_docx::read(&docx((1_270_000, 1_270_000), (1_270_000, 635_000))).unwrap();
    let Block::Para(p) = std::sync::Arc::make_mut(&mut d.body[0]) else { panic!("no paragraph") };
    let slot = p.objects.iter_mut().find(|o| matches!(o, InlineObject::Image { .. })).expect("the picture");
    let InlineObject::Image { w, h, .. } = *slot else { unreachable!() };
    let member = GroupChild { x: 0.0, y: 0.0, obj: slot.clone(), link: None };
    *slot = InlineObject::Group { w, h, float: Default::default(), ch_w: w, ch_h: h, children: vec![member], canvas: None };
    let (frame, own) = extents(&craft_docx::write(&d).unwrap());
    assert_eq!(own, frame);
}

#[test]
fn a_picture_whose_size_was_set_on_its_fields_is_saved_with_that_size_in_both_places() {
    let mut d = craft_docx::read(&docx((1_270_000, 1_270_000), (1_270_000, 635_000))).unwrap();
    let Block::Para(p) = std::sync::Arc::make_mut(&mut d.body[0]) else { panic!("no paragraph") };
    let InlineObject::Image { w, .. } = p.objects.iter_mut().find(|o| matches!(o, InlineObject::Image { .. })).expect("the picture") else {
        unreachable!()
    };
    *w /= 2.0;
    let saved = craft_docx::write(&d).unwrap();
    let (frame, own) = extents(&saved);
    assert_eq!(frame, own);
    assert_ne!(frame, (1_270_000, 1_270_000));
    assert_eq!(extents(&craft_docx::write(&craft_docx::read(&saved).unwrap()).unwrap()), (frame, own));
}

#[test]
fn a_picture_resized_and_then_sized_back_is_saved_with_that_size_in_both_places() {
    let mut d = craft_docx::read(&docx((1_270_000, 1_270_000), (1_270_000, 635_000))).unwrap();
    let before = d.clone();
    let Block::Para(p) = std::sync::Arc::make_mut(&mut d.body[0]) else { panic!("no paragraph") };
    let picture = p.objects.iter_mut().find(|o| matches!(o, InlineObject::Image { .. })).expect("the picture");
    let (w, h, _) = picture.frame().expect("its size");
    picture.set_size(w / 2.0, h / 2.0);
    picture.set_size(w, h);
    let (frame, own) = extents(&craft_docx::write(&d).unwrap());
    assert_eq!(frame, (1_270_000, 1_270_000));
    assert_eq!(own, frame);
    // An undo puts the object back as it was, and its extent with it.
    assert_eq!(extents(&craft_docx::write(&before).unwrap()), ((1_270_000, 1_270_000), (1_270_000, 635_000)));
}
