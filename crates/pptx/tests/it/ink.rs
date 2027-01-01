//! Ink drawn with a pen, which PowerPoint saves next to a picture of it.

use super::common;

use common::{deck, export, import, part, rewrite};
use craft_pptx::{Shape, ShapeKind, Xfrm};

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

/// The value of `attr` on the tag `from` starts itself.
fn on_tag<'a>(xml: &'a str, from: &str, attr: &str) -> Option<&'a str> {
    let at = &xml[xml.find(from).unwrap_or_else(|| panic!("no {from} in {xml}"))..];
    at.split('>').next()?.split(&format!(" {attr}=\"")).nth(1)?.split('"').next()
}

/// Ink as PowerPoint writes it: the strokes in a part of their own, and a picture of them.
fn ink() -> Vec<u8> {
    let shape = format!(
        r#"<mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main"><mc:Choice Requires="p14"><p:contentPart p14:bwMode="auto" r:id="rIdInk"><p14:nvContentPartPr><p14:cNvPr id="5" name="Ink 4"/><p14:cNvContentPartPr/><p14:nvPr/></p14:nvContentPartPr><p14:xfrm><a:off x="1397000" y="1397000"/><a:ext cx="2286000" cy="1016000"/></p14:xfrm></p:contentPart></mc:Choice><mc:Fallback>{}</mc:Fallback></mc:AlternateContent>"#,
        picture(5, "Ink 4", "", "")
    );
    pptx(&shape, "", &[PICTURE, ("rIdInk", "customXml", "ink/ink1.xml", "application/inkml+xml", "<ink>strokes</ink>")])
}

#[test]
fn ink_is_kept_with_its_picture() {
    let p = import(&ink());
    let ShapeKind::Opaque { preview, label, .. } = &last(&p).kind else { panic!("{:?}", last(&p).kind) };
    assert_eq!(label, "Ink");
    assert_eq!(p.media.iter().find(|m| Some(m.id) == *preview).unwrap().data.as_slice(), b"a picture");
    let saved = export(&p);
    let slide = part(&saved, "ppt/slides/slide1.xml");
    let (strokes, ty) = target(&saved, value(&slide, "<p:contentPart", "r:id"));
    assert_eq!(strokes, "<ink>strokes</ink>");
    assert!(ty.contains("application/inkml+xml"), "{ty}");
    assert_eq!(target(&saved, value(&slide, "<mc:Fallback", "r:embed")).0, "a picture");
    // Both forms are the same object.
    assert_eq!(value(&slide, "<p14:cNvPr", "id"), value(&slide, "<mc:Fallback", "id"));
    let again = import(&saved);
    assert_eq!((&last(&again).name, last(&again).xfrm), (&last(&p).name, last(&p).xfrm));
    assert!(matches!(last(&again).kind, ShapeKind::Opaque { .. }));
}

#[test]
fn moved_ink_takes_its_strokes_along() {
    let mut p = import(&ink());
    let slide = std::sync::Arc::make_mut(&mut p.slides[0]);
    // From (100, 100) and 200 × 100 to twice the size, 100 further down.
    slide.shapes.last_mut().unwrap().xfrm = Some(Xfrm::new(100.0, 200.0, 400.0, 200.0));
    let slide = part(&export(&p), "ppt/slides/slide1.xml");
    let at = |of: &str| ["x", "y", "cx", "cy"].map(|a| value(&slide, of, a).parse::<i64>().unwrap() / 12_700);
    assert_eq!(at("<mc:Fallback"), [100, 200, 400, 200]);
    assert_eq!(at("<p14:xfrm"), [120, 220, 360, 160]);
}

/// The ink turns about the middle of its picture, in every form the file has it, and a picture
/// without a place in the file gets one.
#[test]
fn turned_ink_stays_on_its_picture() {
    let slide = |change: &dyn Fn(String) -> String, to: Xfrm| {
        let src = rewrite(
            &ink(),
            |name, data| {
                Some(if name == "ppt/slides/slide1.xml" { change(String::from_utf8(data.to_vec()).unwrap()).into_bytes() } else { data.to_vec() })
            },
            &[],
        );
        let mut p = import(&src);
        std::sync::Arc::make_mut(&mut p.slides[0]).shapes.last_mut().unwrap().xfrm = Some(to);
        let slide = part(&export(&p), "ppt/slides/slide1.xml");
        common::assert_prefixes_bound("the slide", slide.as_bytes());
        slide
    };
    let at = |slide: &str, of: &str| ["x", "y", "cx", "cy"].map(|a| value(slide, of, a).parse::<i64>().unwrap() / 12_700);
    // The picture is 200 × 100 at (100, 100); this ink, 160 × 60 at (110, 110), is up and to the left of its middle.
    let twice = |s: String| {
        let s = s.replace(r#"cx="2286000" cy="1016000""#, r#"cx="2032000" cy="762000""#);
        let (from, to) = (s.find("<mc:Choice").unwrap(), s.find("<mc:Fallback>").unwrap());
        format!("{}{}{}", &s[..to], &s[from..to], &s[to..])
    };
    let turned = slide(&twice, Xfrm { rot: 90.0, ..Xfrm::new(100.0, 100.0, 200.0, 100.0) });
    let second = &turned[turned.rfind("<mc:Choice").unwrap()..];
    for form in [turned.as_str(), second] {
        assert_eq!(at(form, "<p14:xfrm"), [130, 110, 160, 60]);
        assert_eq!(on_tag(form, "<p14:xfrm", "rot"), Some("5400000"));
    }
    // Mirrored, and turned after that.
    for (rot, y, turn) in [(0.0, 110, None), (90.0, 130, Some("5400000"))] {
        let flipped = slide(&twice, Xfrm { rot, flip_h: true, ..Xfrm::new(100.0, 100.0, 200.0, 100.0) });
        let second = &flipped[flipped.rfind("<mc:Choice").unwrap()..];
        for form in [flipped.as_str(), second] {
            assert_eq!(at(form, "<p14:xfrm"), [130, y, 160, 60]);
        }
        for (form, of) in [(flipped.as_str(), "<p14:xfrm"), (second, "<p14:xfrm"), (second, "<a:xfrm")] {
            assert_eq!(on_tag(form, of, "flipH"), Some("1"), "{form}");
            assert_eq!(on_tag(form, of, "rot"), turn, "{form}");
        }
    }

    // Ink on its side: the picture gets twice as wide, and so the ink twice as high.
    let on_its_side = |s: String| {
        s.replace(
            r#"<p14:xfrm><a:off x="1397000" y="1397000"/><a:ext cx="2286000" cy="1016000"/>"#,
            r#"<p14:xfrm rot="5400000"><a:off x="2159000" y="889000"/><a:ext cx="762000" cy="2032000"/>"#,
        )
    };
    assert_eq!(at(&slide(&on_its_side, Xfrm::new(100.0, 100.0, 400.0, 100.0)), "<p14:xfrm"), [270, -10, 60, 320]);

    let picture = |s: &str| s[s.find("<mc:Fallback").unwrap()..].to_string();
    for (without, to) in [(XFRM, ""), (r#"<a:off x="1270000" y="1270000"/>"#, "")] {
        let bare = |s: String| {
            let i = s.find("<mc:Fallback").unwrap();
            format!("{}{}", &s[..i], s[i..].replacen(without, to, 1))
        };
        assert_eq!(at(&picture(&slide(&bare, Xfrm::new(10.0, 20.0, 30.0, 40.0))), "<a:xfrm"), [10, 20, 30, 40]);
    }
}

/// The ink's prefixes may be declared around it.
#[test]
fn ink_in_a_group_keeps_its_prefixes() {
    let src = rewrite(
        &ink(),
        |name, data| {
            let s = String::from_utf8_lossy(data);
            const P14: &str = r#" xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main""#;
            let group =
                format!(r#"<p:grpSp{P14}><p:nvGrpSpPr><p:cNvPr id="8" name="Group"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><mc:Alt"#);
            Some(match name {
                "ppt/slides/slide1.xml" => s
                    .replacen(P14, "", 1)
                    .replacen("<mc:Alt", &group, 1)
                    .replacen("</mc:AlternateContent>", "</mc:AlternateContent></p:grpSp>", 1)
                    .into_bytes(),
                _ => data.to_vec(),
            })
        },
        &[],
    );
    let slide = part(&export(&import(&src)), "ppt/slides/slide1.xml");
    assert!(slide.contains("<p14:xfrm"), "{slide}");
    common::assert_prefixes_bound("the slide", slide.as_bytes());
}
