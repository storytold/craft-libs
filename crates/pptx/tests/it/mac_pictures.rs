use super::common::{deck, export, import, part, rewrite};
use craft_pptx::ShapeKind;

const XFRM: &str = r#"<a:xfrm><a:off x="0" y="0"/><a:ext cx="1270000" cy="1270000"/></a:xfrm>"#;
const SLIDE: &str = "ppt/slides/slide1.xml";

/// PowerPoint for Mac has some pictures twice: in PDF, for itself, and in PNG, for the others.
#[test]
fn a_picture_keeps_the_pdf_of_powerpoint_for_mac() {
    let fill = |rel: &str| format!(r#"<p:blipFill><a:blip r:embed="{rel}"/><a:srcRect l="10000"/><a:stretch><a:fillRect/></a:stretch></p:blipFill>"#);
    let pic = format!(
        r#"<p:pic><p:nvPicPr><p:cNvPr id="70" name="Pasted"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><mc:Choice xmlns:ma="http://schemas.microsoft.com/office/mac/drawingml/2008/main" Requires="ma">{}</mc:Choice><mc:Fallback>{}</mc:Fallback></mc:AlternateContent><p:spPr>{XFRM}<a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic></p:spTree>"#,
        fill("rId71"),
        fill("rId72")
    );
    let image = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image";
    let rels = format!(
        r#"<Relationship Id="rId71" Type="{image}" Target="../media/image71.pdf"/><Relationship Id="rId72" Type="{image}" Target="../media/image72.png"/></Relationships>"#
    );
    let types = r#"<Default Extension="pdf" ContentType="application/pdf"/><Default Extension="png" ContentType="image/png"/></Types>"#;
    let rels_part = "ppt/slides/_rels/slide1.xml.rels";
    let pptx = rewrite(
        &export(&deck()),
        |name, data| {
            let s = String::from_utf8_lossy(data);
            Some(match name {
                SLIDE => s.replace("</p:spTree>", &pic).into_bytes(),
                "ppt/slides/_rels/slide1.xml.rels" => s.replace("</Relationships>", &rels).into_bytes(),
                "[Content_Types].xml" => s.replace("</Types>", types).into_bytes(),
                _ => data.to_vec(),
            })
        },
        &[("ppt/media/image71.pdf", "%PDF"), ("ppt/media/image72.png", "png")],
    );
    let mut p = import(&export(&import(&pptx)));
    let fill_of = |p: &mut craft_pptx::Presentation| {
        let slide = std::sync::Arc::make_mut(&mut p.slides[0]);
        let Some(ShapeKind::Picture { fill }) = slide.shapes.iter().find(|s| s.name == "Pasted").map(|s| s.kind.clone()) else { panic!("a picture") };
        fill
    };
    let fill = fill_of(&mut p);
    let copy = fill.pdf.unwrap();
    assert_eq!((copy.of, fill.crop[0]), (fill.media, 0.1));
    assert_eq!(&p.media(fill.media).unwrap().data[..], b"png");
    assert_eq!(&p.media(copy.pdf).unwrap().data[..], b"%PDF");
    let saved = export(&p);
    assert!(part(&saved, rels_part).contains(".pdf\""), "{}", part(&saved, rels_part));
    assert!(part(&saved, "[Content_Types].xml").contains("application/pdf"));
    let xml = part(&saved, SLIDE);
    assert_eq!(xml.matches(r#"<a:srcRect l="10000""#).count(), 2, "{xml}");

    // With another picture in its place, it is no longer a copy.
    let slide = std::sync::Arc::make_mut(&mut p.slides[0]);
    let Some(ShapeKind::Picture { fill }) = slide.shapes.iter_mut().find(|s| s.name == "Pasted").map(|s| &mut s.kind) else { panic!("a picture") };
    fill.media = copy.pdf;
    assert!(!part(&export(&p), SLIDE).contains("drawingml/2008/main"));
}
