//! Formatting a video or a group states without having any.

use super::common;

use common::{deck, export, import, rewrite};
use craft_pptx::{Shape, ShapeKind};

const OFF: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const XFRM: &str = r#"<a:xfrm><a:off x="1270000" y="1270000"/><a:ext cx="2540000" cy="1270000"/></a:xfrm>"#;

/// A slide with `shapes`, `after` its shape tree, and parts: (relationship, type, name, content type, data).
fn pptx(shapes: &str, after: &str, parts: &[(&str, &str, &str, &str, &str)]) -> Vec<u8> {
    let rels: String = parts.iter().map(|(id, ty, name, ..)| format!(r#"<Relationship Id="{id}" Type="{OFF}/{ty}" Target="../{name}"/>"#)).collect();
    let types: String = parts.iter().map(|(_, _, name, ct, _)| format!(r#"<Override PartName="/ppt/{name}" ContentType="{ct}"/>"#)).collect();
    let extra: Vec<(String, &str)> = parts.iter().map(|(_, _, name, _, data)| (format!("ppt/{name}"), *data)).collect();
    let extra: Vec<(&str, &str)> = extra.iter().map(|(name, data)| (name.as_str(), *data)).collect();
    let mut p = deck();
    if p.slides.is_empty() {
        common::add_slide(&mut p);
    }
    rewrite(
        &export(&p),
        |name, data| {
            let s = String::from_utf8_lossy(data);
            Some(match name {
                "ppt/slides/slide1.xml" => s.replace("</p:spTree>", &format!("{shapes}</p:spTree>{after}")).into_bytes(),
                "ppt/slides/_rels/slide1.xml.rels" => s.replace("</Relationships>", &format!("{rels}</Relationships>")).into_bytes(),
                "[Content_Types].xml" => s.replace("</Types>", &format!("{types}</Types>")).into_bytes(),
                _ => data.to_vec(),
            })
        },
        &extra,
    )
}

fn picture(id: u32, name: &str, nvpr: &str, sppr: &str) -> String {
    format!(
        r#"<p:pic><p:nvPicPr><p:cNvPr id="{id}" name="{name}"/><p:cNvPicPr/><p:nvPr>{nvpr}</p:nvPr></p:nvPicPr><p:blipFill><a:blip r:embed="rIdPic"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr>{XFRM}<a:prstGeom prst="rect"><a:avLst/></a:prstGeom>{sppr}</p:spPr></p:pic>"#
    )
}

const PICTURE: (&str, &str, &str, &str, &str) = ("rIdPic", "image", "media/shown.png", "image/png", "a picture");

fn last(p: &craft_pptx::Presentation) -> &Shape {
    p.slides[0].shapes.last().unwrap()
}

#[test]
fn a_video_keeps_that_it_has_no_fill() {
    let video = picture(7, "Film", r#"<a:videoFile r:link="rIdFilm"/>"#, "<a:noFill/>");
    let p = import(&pptx(&video, "", &[PICTURE, ("rIdFilm", "video", "media/film.mp4", "video/mp4", "film")]));
    let again = import(&export(&p));
    for p in [&p, &again] {
        assert!(matches!(last(p).kind, ShapeKind::Media(_)));
        assert_eq!(last(p).fill, Some(craft_pptx::style::Fill::None));
    }
}

/// An empty effect list says that the group has no effects, whatever its theme.
#[test]
fn a_group_keeps_its_empty_effect_list() {
    let group = format!(
        r#"<p:grpSp><p:nvGrpSpPr><p:cNvPr id="8" name="G"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr>{XFRM}<a:effectLst/></p:grpSpPr>{}</p:grpSp>"#,
        picture(9, "P", "", "")
    );
    let p = import(&pptx(&group, "", &[PICTURE]));
    assert!(last(&p).effects.is_some());
    assert_eq!(last(&import(&export(&p))).effects, last(&p).effects);
}
