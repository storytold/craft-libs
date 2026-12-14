//! The binding margin (`\gutter` for the document, `\guttersxn` for a section, [RTF 1.9.1] page
//! information) is read into the section and written back.

use super::*;

#[test]
fn the_gutter_of_the_document_and_of_a_section_survive_a_save() {
    let d = import(br"{\rtf1\ansi\paperw12240\paperh15840\margl1800\margr1800\gutter360\sectd A\sect\sectd\guttersxn720 B\par}").unwrap();
    let sections = |d: &Document| d.sections().into_iter().map(|(_, s)| s.gutter).collect::<Vec<_>>();
    let read = sections(&d);
    assert!(read[0] > 0.0 && read[1] > read[0], "{read:?}");
    assert_eq!(sections(&import(export(&d).as_bytes()).unwrap()), read);
}

#[test]
fn a_section_without_a_gutter_keeps_none_beside_a_section_with_one() {
    let d = import(br"{\rtf1\ansi\paperw12240\paperh15840\margl1800\margr1800\sectd\guttersxn0 A\sect\sectd\guttersxn360 B\par}").unwrap();
    let sections = |d: &Document| d.sections().into_iter().map(|(_, s)| s.gutter).collect::<Vec<_>>();
    let read = sections(&d);
    assert!(read[0] == 0.0 && read[1] > 0.0, "{read:?}");
    assert_eq!(sections(&import(export(&d).as_bytes()).unwrap()), read);
}
