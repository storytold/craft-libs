//! Sounds embedded the way PowerPoint 97 to 2007 did.

use super::common;

use common::{deck, export, import, part, rewrite};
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

/// The part of `pptx` the slide names as `rid`, as text, with its content type.
fn target(pptx: &[u8], rid: &str) -> (String, String) {
    let rels = part(pptx, "ppt/slides/_rels/slide1.xml.rels");
    let rel = rels.split("<Relationship ").find(|r| r.contains(&format!("Id=\"{rid}\""))).unwrap();
    let name = rel.split("Target=\"../").nth(1).unwrap().split('"').next().unwrap();
    let pkg = craft_opc::Package::open(pptx, &craft_pptx::LIMITS).unwrap();
    let types = String::from_utf8(pkg.get("[Content_Types].xml").unwrap().to_vec()).unwrap();
    let ty = types.split("<Override ").find(|t| t.contains(&format!("\"/ppt/{name}\""))).unwrap_or_default().to_string();
    (part(pptx, &format!("ppt/{name}")), ty)
}

/// The value of the first `attr` after `from` in `xml`.
fn value<'a>(xml: &'a str, from: &str, attr: &str) -> &'a str {
    let at = &xml[xml.find(from).unwrap_or_else(|| panic!("no {from} in {xml}"))..];
    at.split(&format!("{attr}=\"")).nth(1).unwrap().split('"').next().unwrap()
}

#[test]
fn an_embedded_wav_is_a_sound() {
    let sound = picture(7, "Bell", r#"<a:wavAudioFile r:embed="rIdSnd" name="bell.wav"/>"#, "");
    let p = import(&pptx(&sound, "", &[PICTURE, ("rIdSnd", "audio", "media/bell.wav", "audio/wav", "RIFF")]));
    let ShapeKind::Media(clip) = &last(&p).kind else { panic!("{:?}", last(&p).kind) };
    assert!(!clip.video);
    assert_eq!(p.media.iter().find(|m| m.id == clip.media).unwrap().data.as_slice(), b"RIFF");
    let saved = export(&p);
    let slide = part(&saved, "ppt/slides/slide1.xml");
    assert_eq!(target(&saved, value(&slide, "<a:audioFile", "r:link")).0, "RIFF");
}
