//! `\cbpat`, the background colour of a paragraph ([RTF 1.9.1] paragraph shading), is read from the
//! colour table and written back.

use super::*;

fn shades(d: &Document) -> Vec<Option<Rgb>> {
    d.body.iter().filter_map(|b| b.as_para()).map(|p| p.props.shading).collect()
}

#[test]
fn paragraph_shading_survives_a_save() {
    let rtf = br"{\rtf1\ansi{\colortbl;\red200\green10\blue20;\red0\green90\blue40;}\pard\cbpat1 A\par\pard\cbpat2 B\par\pard C\par}";
    let d = import(rtf).unwrap();
    let read = shades(&d);
    assert_eq!(read, [Some(Rgb(200, 10, 20)), Some(Rgb(0, 90, 40)), None]);
    assert_eq!(shades(&import(export(&d).as_bytes()).unwrap()), read);
}

#[test]
fn shading_in_a_note_survives_a_save() {
    let d = import(br"{\rtf1\ansi{\colortbl;\red200\green10\blue20;}\pard Body{\footnote\pard\cbpat1 Note\par}\par}").unwrap();
    let saved = export(&d);
    assert!(saved.contains(r"\cbpat"), "the note's shading is gone: {saved}");
}
