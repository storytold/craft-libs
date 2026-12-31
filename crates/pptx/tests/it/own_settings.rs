//! Settings of the presentation the model does not use, which a save writes back.

use super::common;

use common::{deck, export, import, part, rewrite};

/// A two-slide deck with each `(part, from, to)` replaced once.
fn changed(edits: &[(&str, &str, &str)]) -> Vec<u8> {
    let mut p = deck();
    common::add_slide(&mut p);
    rewrite(
        &export(&p),
        |name, data| {
            let mut s = String::from_utf8_lossy(data).into_owned();
            for (_, from, to) in edits.iter().filter(|(part, ..)| *part == name) {
                assert!(s.contains(from), "no {from} in {name}: {s}");
                s = s.replacen(from, to, 1);
            }
            Some(s.into_bytes())
        },
        &[],
    )
}

#[test]
fn the_settings_of_the_presentation_stay() {
    let name = "ppt/presentation.xml";
    let out = export(&import(&changed(&[(name, "<p:presentation ", r#"<p:presentation autoCompressPictures="0" removePersonalInfoOnSave="1" "#)])));
    let xml = part(&out, name);
    assert!(xml.contains(r#"autoCompressPictures="0""#) && xml.contains(r#"removePersonalInfoOnSave="1""#), "{xml}");
}
