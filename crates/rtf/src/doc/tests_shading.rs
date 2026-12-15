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

#[test]
fn a_style_gives_its_shading_to_paragraphs_unless_they_set_their_own() {
    let rtf = br"{\rtf1\ansi{\colortbl;\red200\green10\blue20;\red0\green90\blue40;}{\stylesheet{\s1 Base;}{\s2\sbasedon1\cbpat2 Shaded;}{\s3\sbasedon2 Child;}}\pard\s2 A\par\pard\s3 B\par\pard\s2\cbpat1 C\par\pard\s2\cbpat0 D\par\pard\s1 E\par}";
    let d = import(rtf).unwrap();
    let green = Some(Rgb(0, 90, 40));
    assert_eq!(shades(&d), [green, green, Some(Rgb(200, 10, 20)), None, None]);
    let again = import(export(&d).as_bytes()).unwrap();
    assert_eq!(shades(&again), shades(&d));
}

#[test]
fn a_shading_index_past_the_colour_table_leaves_the_style_shading() {
    let rtf = br"{\rtf1\ansi{\colortbl;\red200\green10\blue20;}{\stylesheet{\s1 Base;}{\s2\sbasedon1\cbpat1 Shaded;}}\pard\s2\cbpat99 A\par\pard\s2\cbpat0 B\par}";
    assert_eq!(shades(&import(rtf).unwrap()), [Some(Rgb(200, 10, 20)), None]);
}

#[test]
fn a_style_whose_shading_index_is_past_the_colour_table_inherits_its_bases() {
    let rtf = br"{\rtf1\ansi{\colortbl;\red200\green10\blue20;}{\stylesheet{\s1\cbpat1 Base;}{\s2\sbasedon1\cbpat99 Child;}{\s3\sbasedon1\cbpat0 Clear;}}\pard\s2 A\par\pard\s3 B\par}";
    assert_eq!(shades(&import(rtf).unwrap()), [Some(Rgb(200, 10, 20)), None]);
}

#[test]
fn a_colour_defined_at_index_0_is_a_shading() {
    let rtf = br"{\rtf1\ansi{\colortbl\red200\green10\blue20;}\pard\cbpat0 A\par}";
    assert_eq!(shades(&import(rtf).unwrap()), [Some(Rgb(200, 10, 20))]);
}
