//! Embedded objects without a picture.

use super::common;

use common::{deck, export, import, rewrite};
use craft_pptx::{Shape, ShapeKind};

const OFF: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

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

fn last(p: &craft_pptx::Presentation) -> &Shape {
    p.slides[0].shapes.last().unwrap()
}

#[test]
fn an_object_without_a_picture_still_has_none_after_a_save() {
    let ole = r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="9" name="E"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x="0" y="0"/><a:ext cx="1270000" cy="635000"/></p:xfrm><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/presentationml/2006/ole"><p:oleObj spid="_x0000_s9" name="Equation" r:id="rIdOle" imgW="0" imgH="0" progId="Equation.3"><p:embed/></p:oleObj></a:graphicData></a:graphic></p:graphicFrame>"#;
    let parts = [("rIdOle", "oleObject", "embeddings/oleObject1.bin", "application/vnd.openxmlformats-officedocument.oleObject", "ole")];
    let p = import(&pptx(ole, "", &parts));
    for p in [&p, &import(&export(&p))] {
        assert!(matches!(last(p).kind, ShapeKind::Opaque { preview: None, .. }), "{:?}", last(p).kind);
    }
}
