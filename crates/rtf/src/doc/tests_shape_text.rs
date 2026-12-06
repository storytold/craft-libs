//! A shape of a type the reader has no shape for still keeps the text it holds (`\shptxt`, [RTF 1.9.1]
//! drawing objects): as a text box, so the words are not lost.

use super::*;
use craft_wordmodel::para::{InlineObject, ShapeKind};

#[test]
fn text_in_a_shape_of_another_type_stays_in_a_text_box() {
    // Shape type 20 is a line, which has no text of its own to speak of; the file puts some in it anyway.
    let rtf = r"{\rtf1\ansi Before\par{\shp{\*\shpinst\shpleft0\shptop0\shpright3000\shpbottom900{\sp{\sn shapeType}{\sv 20}}{\shptxt \pard Carried words\par}}}After\par}";
    let d = import(rtf.as_bytes()).unwrap();
    let boxes: Vec<_> = d
        .body
        .iter()
        .filter_map(|b| b.as_para())
        .flat_map(|p| p.objects.iter())
        .filter_map(|o| match o {
            InlineObject::Shape { kind, story, .. } => Some((
                *kind,
                story
                    .and_then(|id| d.parts.get(&id))
                    .map(|p| p.blocks.iter().filter_map(|b| b.as_para()).map(|p| p.plain_text()).collect::<Vec<_>>().join(" ")),
            )),
            _ => None,
        })
        .collect();
    assert_eq!(boxes.len(), 1, "{boxes:?}");
    assert_eq!(boxes[0].0, ShapeKind::TextBox);
    assert_eq!(boxes[0].1.as_deref(), Some("Carried words"));
    // A shape of that type with no text is still left out.
    let empty = r"{\rtf1\ansi{\shp{\*\shpinst\shpleft0\shptop0\shpright3000\shpbottom900{\sp{\sn shapeType}{\sv 20}}}}x\par}";
    let d = import(empty.as_bytes()).unwrap();
    assert!(d.body.iter().filter_map(|b| b.as_para()).all(|p| p.objects.is_empty()));
}
