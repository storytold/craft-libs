//! Document settings in the RTF header (`\facingp`, `\margmirror`, `\deftab`, [RTF 1.9.1] document
//! formatting): read into the document's settings and written back.

use super::*;

#[test]
fn facing_pages_mirrored_margins_and_the_default_tab_survive_a_save() {
    let d = import(br"{\rtf1\ansi\deftab360\facingp\margmirror\pard A\par}").unwrap();
    let settings = |d: &Document| (d.settings.even_odd_headers, d.settings.mirror_margins, d.settings.default_tab);
    let read = settings(&d);
    assert!(read.0 && read.1, "{read:?}");
    assert_eq!(read.2, 18.0);
    assert_eq!(settings(&import(export(&d).as_bytes()).unwrap()), read);
    // Left out, they are off and the tab stop is the model's own.
    let plain = import(br"{\rtf1\ansi\pard A\par}").unwrap();
    assert!(!plain.settings.even_odd_headers && !plain.settings.mirror_margins);
    assert_eq!(plain.settings.default_tab, craft_wordmodel::Settings::default().default_tab);
}
