//! Footnote reference marks ([MS-DOC] `PlcffndRef`, `FRD`): a note whose mark the author typed has
//! that character at its reference CP, and the note keeps it as its custom mark.

use craft_wordmodel::para::{InlineObject, NoteKind};

use super::{StructSpec, grpprl, plc, struct_doc, structured_spec};
use crate::read;

#[test]
fn a_footnote_with_a_typed_mark_is_a_note_that_keeps_the_mark() {
    let text = "Word* here\r";
    let ccp = text.chars().count() as u32;
    let spec = StructSpec {
        text,
        note_stories: vec!["Note body\r"],
        // The reference is at CP 4 and not auto-numbered (`FRD.nAuto` 0); one story, the whole subdocument.
        extra_pairs: vec![(2, plc(&[4, ccp], &0u16.to_le_bytes())), (3, plc(&[0, 10], &[]))],
        ..structured_spec(text, ccp)
    };
    let doc = read(&struct_doc(&spec)).expect("opens");
    let p = doc.body.first().and_then(|b| b.as_para()).expect("a paragraph");
    assert_eq!(p.text, "Word\u{FFFC} here");
    let Some(InlineObject::NoteRef { kind, id, custom }) = p.objects.first() else { panic!("no note: {:?}", p.objects) };
    assert_eq!((*kind, custom.as_str()), (NoteKind::Footnote, "*"));
    let part = doc.parts.get(id).expect("the note's story");
    assert!(part.blocks.iter().any(|b| b.as_para().is_some_and(|q| q.text.contains("Note body"))));
}

#[test]
fn a_typed_symbol_mark_is_the_symbol_not_its_placeholder() {
    let text = "Word( here\r";
    let ccp = text.chars().count() as u32;
    // sprmCSymbol: font 0 and the dagger, over the placeholder `(` at CP 4.
    let sym = [0u16.to_le_bytes(), 0x2020u16.to_le_bytes()].concat();
    let spec = StructSpec {
        text,
        note_stories: vec!["Note body\r"],
        chpx_runs: vec![(0, Vec::new()), (4, grpprl(&[(0x6A09, &sym)])), (5, Vec::new())],
        extra_pairs: vec![(2, plc(&[4, ccp], &0u16.to_le_bytes())), (3, plc(&[0, 10], &[]))],
        ..structured_spec(text, ccp)
    };
    let doc = read(&struct_doc(&spec)).expect("opens");
    let p = doc.body.first().and_then(|b| b.as_para()).expect("a paragraph");
    let Some(InlineObject::NoteRef { custom, .. }) = p.objects.first() else { panic!("no note: {:?}", p.objects) };
    assert_eq!(custom, "\u{2020}");
}
