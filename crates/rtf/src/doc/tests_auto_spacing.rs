//! `\sbauto` and `\saauto` ([RTF 1.9.1] paragraph formatting): automatic space before and after a
//! paragraph, which HTML-derived files use, are read and written back.

use super::*;

fn autos(d: &Document) -> Vec<(Option<bool>, Option<bool>)> {
    d.body.iter().filter_map(|b| b.as_para()).map(|p| (p.props.space_before_auto, p.props.space_after_auto)).collect()
}

#[test]
fn automatic_spacing_before_and_after_a_paragraph_survives_a_save() {
    let d = import(br"{\rtf1\ansi\pard\sbauto1\saauto1 A\par\pard\sbauto1 B\par\pard\saauto1\saauto0 C\par\pard D\par}").unwrap();
    let read = autos(&d);
    assert_eq!(read[0], (Some(true), Some(true)));
    assert_eq!(read[1], (Some(true), None));
    // A later `0` turns it off again; `\pard` starts over.
    assert_ne!(read[2].1, Some(true));
    assert_eq!(read[3], (None, None));
    assert_eq!(autos(&import(export(&d).as_bytes()).unwrap()), read);
}
