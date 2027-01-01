//! Pictures corrected in PowerPoint.

use super::common;

use common::{deck, export, import, part, rewrite};
use craft_pptx::ShapeKind;

const XFRM: &str = r#"<a:xfrm><a:off x="0" y="0"/><a:ext cx="1270000" cy="1270000"/></a:xfrm>"#;
const SLIDE: &str = "ppt/slides/slide1.xml";

/// A two-slide deck with each `(part, from, to)` replaced once.
fn changed(edits: &[(&str, &str, &str)]) -> Vec<u8> {
    let mut p = deck();
    common::add_slide(&mut p);
    rewrite(
        &export(&p),
        |name, data| {
            let mut s = String::from_utf8_lossy(data).into_owned();
            for (_, from, to) in edits.iter().filter(|(part, ..)| *part == name) {
                assert!(s.contains(from), "no {from} in {name}: {s}");
                s = s.replacen(from, to, 1);
            }
            Some(s.into_bytes())
        },
        &[],
    )
}

/// A picture PowerPoint sharpened or cut out of its background keeps the original and what was done,
/// until another picture takes its place.
#[test]
fn a_corrected_picture_keeps_its_original() {
    let effects = r#"<a14:imgEffect><a14:backgroundRemoval t="10" b="90" l="0" r="100"><a14:foregroundMark x1="1" y1="2" x2="3" y2="4"/></a14:backgroundRemoval></a14:imgEffect><a14:imgEffect><a14:artisticBlur radius="7"/></a14:imgEffect>"#;
    let pic = format!(
        r#"<p:pic><p:nvPicPr><p:cNvPr id="70" name="Cut out"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="rId71"><a:extLst><a:ext uri="{{BEBA8EAE-BF5A-486C-A8C5-ECC9F3942E4B}}"><a14:imgProps xmlns:a14="http://schemas.microsoft.com/office/drawing/2010/main"><a14:imgLayer r:embed="rId72">{effects}</a14:imgLayer></a14:imgProps></a:ext></a:extLst></a:blip><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr>{XFRM}<a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic></p:spTree>"#
    );
    let photo = "http://schemas.microsoft.com/office/2007/relationships/hdphoto";
    let rels = format!(
        r#"<Relationship Id="rId71" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="../media/made.png"/><Relationship Id="rId72" Type="{photo}" Target="../media/hdphoto1.wdp"/></Relationships>"#
    );
    let types = r#"<Default Extension="wdp" ContentType="image/vnd.ms-photo"/><Default Extension="png" ContentType="image/png"/></Types>"#;
    let rels_part = "ppt/slides/_rels/slide1.xml.rels";
    let pptx = changed(&[(SLIDE, "</p:spTree>", &pic), (rels_part, "</Relationships>", &rels), ("[Content_Types].xml", "</Types>", types)]);
    let pptx = rewrite(&pptx, |_, data| Some(data.to_vec()), &[("ppt/media/made.png", "made"), ("ppt/media/hdphoto1.wdp", "original")]);
    let mut p = import(&pptx);
    let saved = export(&import(&export(&p)));
    assert!(part(&saved, SLIDE).contains(effects), "{}", part(&saved, SLIDE));
    assert!(part(&saved, rels_part).contains(photo));
    // Another prefix for the same namespace.
    let other = rewrite(
        &pptx,
        |_, data| Some(String::from_utf8(data.to_vec()).map_or(data.to_vec(), |s| s.replace("a14:", "fx:").replace(":a14=", ":fx=").into_bytes())),
        &[],
    );
    let xml = part(&export(&import(&other)), SLIDE);
    assert!(xml.contains("<fx:artisticBlur radius=\"7\"/>"), "{xml}");

    let other = p.media.iter().find(|m| m.name.ends_with(".wdp")).unwrap().id;
    let slide = std::sync::Arc::make_mut(&mut p.slides[0]);
    let Some(ShapeKind::Picture { fill }) = slide.shapes.iter_mut().find(|s| s.name == "Cut out").map(|s| &mut s.kind) else { panic!("a picture") };
    (fill.media, fill.artistic) = (other, None);
    assert!(!part(&export(&p), SLIDE).contains("imgEffect"));
}
