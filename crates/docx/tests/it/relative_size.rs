//! An anchored object's size as a share of the page or a margin (`wp14:sizeRelH` / `wp14:sizeRelV`
//! with `wp14:pctWidth` / `wp14:pctHeight`), which Word sizes it by: a built-in cover page's
//! sidebar is 100 % of the page's height whatever its `wp:extent` (wordcraft#6770). It was neither
//! read nor written.

use craft_wordmodel::para::{RelSize, SizeFrom};
use std::io::{Read, Write};

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

fn docx(rel: &str) -> Vec<u8> {
    let root = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let doc = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{W}" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape" xmlns:wp14="http://schemas.microsoft.com/office/word/2010/wordprocessingDrawing"><w:body><w:p><w:r><w:drawing><wp:anchor distT="0" distB="0" distL="0" distR="0" simplePos="0" relativeHeight="1" behindDoc="1" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="page"><wp:align>right</wp:align></wp:positionH><wp:positionV relativeFrom="page"><wp:align>top</wp:align></wp:positionV><wp:extent cx="2000000" cy="5000000"/><wp:effectExtent l="0" t="0" r="0" b="0"/><wp:wrapNone/><wp:docPr id="1" name="Rect"/><wp:cNvGraphicFramePr/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:cNvSpPr/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="2000000" cy="5000000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val="2E75B6"/></a:solidFill></wps:spPr><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic>{rel}</wp:anchor></w:drawing></w:r><w:r><w:t>text</w:t></w:r></w:p></w:body></w:document>"#
    );
    let mut zw = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, xml) in [("_rels/.rels", root), ("word/document.xml", doc.as_str())] {
        zw.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zw.write_all(xml.as_bytes()).unwrap();
    }
    zw.finish().unwrap().into_inner()
}

fn float_of(d: &craft_wordmodel::Document) -> craft_wordmodel::para::Float {
    d.body[0].as_para().unwrap().objects.iter().find_map(|o| o.frame().map(|(_, _, f)| f.clone())).expect("an anchored object")
}

fn document_xml(bytes: &[u8]) -> String {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut s = String::new();
    z.by_name("word/document.xml").unwrap().read_to_string(&mut s).unwrap();
    s
}

#[test]
fn an_anchored_objects_relative_size_is_read_and_saved() {
    let rel = r#"<wp14:sizeRelH relativeFrom="page"><wp14:pctWidth>0</wp14:pctWidth></wp14:sizeRelH><wp14:sizeRelV relativeFrom="page"><wp14:pctHeight>100000</wp14:pctHeight></wp14:sizeRelV>"#;
    let d = craft_docx::read(&docx(rel)).unwrap();
    let f = float_of(&d);
    assert_eq!(f.rel_w, Some(RelSize { from: SizeFrom::Page, pct: 0 }), "a share of 0 is kept: it leaves the object its own width");
    assert_eq!(f.rel_h, Some(RelSize { from: SizeFrom::Page, pct: 100_000 }));
    let saved = craft_docx::write(&d).unwrap();
    let xml = document_xml(&saved);
    let at = |s: &str| xml.find(s).unwrap_or_else(|| panic!("{s} missing: {xml}"));
    assert!(at("</a:graphic>") < at("<wp14:sizeRelH") && at("<wp14:sizeRelH") < at("<wp14:sizeRelV"), "after the graphic, width first");
    assert!(xml.contains(r#"<wp14:sizeRelV relativeFrom="page"><wp14:pctHeight>100000</wp14:pctHeight></wp14:sizeRelV>"#), "{xml}");
    assert_eq!(float_of(&craft_docx::read(&saved).unwrap()), f, "read back the same");
}

/// A size set outright replaces the share for the side it changes, so a save keeps what was set:
/// Word would otherwise size the object by the share.
#[test]
fn a_resize_drops_the_share_of_the_side_it_changes() {
    let rel = r#"<wp14:sizeRelH relativeFrom="page"><wp14:pctWidth>40000</wp14:pctWidth></wp14:sizeRelH><wp14:sizeRelV relativeFrom="page"><wp14:pctHeight>100000</wp14:pctHeight></wp14:sizeRelV>"#;
    let mut d = craft_docx::read(&docx(rel)).unwrap();
    let para = std::sync::Arc::make_mut(&mut d.body[0]);
    let craft_wordmodel::Block::Para(p) = para else { panic!("a paragraph") };
    let o = p.objects.iter_mut().find(|o| o.frame().is_some()).unwrap();
    let (w, _, _) = o.frame().unwrap();
    o.set_size(w, 200.0);
    let f = o.frame().unwrap().2.clone();
    assert_eq!((f.rel_w.map(|r| r.pct), f.rel_h), (Some(40_000), None), "the width kept its share, the height lost it");
    let xml = document_xml(&craft_docx::write(&d).unwrap());
    assert!(xml.contains("wp14:sizeRelH") && !xml.contains("wp14:sizeRelV"), "{xml}");
}

#[test]
fn every_relative_from_reads_and_a_bad_one_gives_none() {
    for (from, horizontal, want) in [
        ("margin", true, Some(SizeFrom::Margin)),
        ("leftMargin", true, Some(SizeFrom::LeftMargin)),
        ("rightMargin", true, Some(SizeFrom::RightMargin)),
        ("insideMargin", true, Some(SizeFrom::InsideMargin)),
        ("outsideMargin", false, Some(SizeFrom::OutsideMargin)),
        ("topMargin", false, Some(SizeFrom::TopMargin)),
        ("bottomMargin", false, Some(SizeFrom::BottomMargin)),
        ("topMargin", true, None),
        ("leftMargin", false, None),
        ("column", true, None),
    ] {
        let rel = if horizontal {
            format!(r#"<wp14:sizeRelH relativeFrom="{from}"><wp14:pctWidth>50000</wp14:pctWidth></wp14:sizeRelH>"#)
        } else {
            format!(r#"<wp14:sizeRelV relativeFrom="{from}"><wp14:pctHeight>50000</wp14:pctHeight></wp14:sizeRelV>"#)
        };
        let f = float_of(&craft_docx::read(&docx(&rel)).unwrap());
        let got = if horizontal { f.rel_w } else { f.rel_h };
        assert_eq!(got.map(|r| r.from), want, "{from} ({horizontal})");
    }
    // A share past ten times the length is read as that.
    let rel = r#"<wp14:sizeRelV relativeFrom="page"><wp14:pctHeight>99999999</wp14:pctHeight></wp14:sizeRelV>"#;
    assert_eq!(float_of(&craft_docx::read(&docx(rel)).unwrap()).rel_h.map(|r| r.pct), Some(RelSize::MAX_PCT));
    assert_eq!(RelSize { from: SizeFrom::Page, pct: 50_000 }.of(841.9), Some(420.95));
    assert_eq!(RelSize { from: SizeFrom::Page, pct: 0 }.of(841.9), None);
}
