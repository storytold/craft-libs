//! A list level's number format, start number and level text (`\levelnfc`, `\levelstartat`,
//! `\leveltext`, [RTF 1.9.1] list table) are written back, so a list that counts in letters from 3 and
//! shows `(a)` is not turned into a decimal list.

use super::*;

/// The format, start and text of the level of the first list paragraph of `d`.
fn level(d: &Document) -> (craft_wordmodel::section::NumFormat, u32, String) {
    let n = d.body.iter().find_map(|b| b.as_para().and_then(|p| p.props.numbering)).expect("a list paragraph");
    let l = d.numbering.level(n.num, n.level).expect("its level");
    (l.format, l.start, l.text.clone())
}

#[test]
fn a_list_level_keeps_its_format_start_and_text_through_a_save() {
    let rtf = br"{\rtf1\ansi{\*\listtable{\list\listtemplateid1{\listlevel\levelnfc4\levelnfcn4\leveljc0\leveljcn0\levelfollow0\levelstartat3\levelspace0\levelindent0{\leveltext\'03(\'00);}{\levelnumbers\'02;}\fi-360\li720}{\listname ;}\listid1}}{\*\listoverridetable{\listoverride\listid1\listoverridecount0\ls1}}\pard\ls1\ilvl0 One\par\pard\ls1\ilvl0 Two\par}";
    let d = import(rtf).unwrap();
    let read = level(&d);
    assert_eq!(read.1, 3, "{read:?}");
    assert_ne!(read.0, craft_wordmodel::section::NumFormat::Decimal, "{read:?}");
    assert!(read.2.contains('(') && read.2.contains(')'), "{read:?}");
    assert_eq!(level(&import(export(&d).as_bytes()).unwrap()), read);
}
