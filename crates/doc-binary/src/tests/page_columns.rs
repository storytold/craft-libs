//! A section's text columns ([MS-DOC] §2.6.4): their number, widths, spacing and dividing line.

use craft_wordmodel::Document;
use craft_wordmodel::section::Columns;

use super::{grpprl, one_section, struct_doc};
use crate::{read, write};

fn columns(prls: &[(u16, &[u8])]) -> Columns {
    let spec = one_section("Body\r", grpprl(prls), vec![(0, 0, Vec::new())]);
    read(&struct_doc(&spec)).expect("opens").last_section.columns
}

#[test]
fn columns_keep_their_widths_spacing_and_line() {
    // Two columns of 100 and 200 pt, 30 pt apart; the line between them stated first, as Word does.
    let sepx: [(u16, &[u8]); 7] = [
        (0x3019, &[1]),
        (0x500B, &[1, 0]),
        (0x3005, &[0]),
        (0x900C, &[0xD0, 2]),
        (0xF203, &[0, 0xD0, 7]),
        (0xF204, &[0, 0x58, 2]),
        (0xF203, &[1, 0xA0, 15]),
    ];
    let own = columns(&sepx);
    assert_eq!((own.count, own.separator), (2, true));
    assert_eq!(own.widths, [(100.0, 30.0), (200.0, 0.0)]);
    // Evenly spaced columns share the width out.
    let even = columns(&[(0x500B, &[2, 0]), (0x900C, &[0x68, 1])]);
    assert_eq!((even.count, even.space, even.separator, even.widths.len()), (3, 18.0, false, 0));
}

#[test]
fn columns_without_a_width_each_share_the_width_out() {
    for sepx in [
        // The second column's width is missing, is zero, or there is one too many.
        &[(0x500B, &[1u8, 0][..]), (0x3005, &[0]), (0xF203, &[0, 0xD0, 7])][..],
        &[(0x500B, &[1, 0]), (0x3005, &[0]), (0xF203, &[0, 0xD0, 7]), (0xF203, &[1, 0, 0])],
        &[(0x500B, &[1, 0]), (0x3005, &[0]), (0xF203, &[0, 0xD0, 7]), (0xF203, &[1, 0xD0, 7]), (0xF203, &[255, 0xD0, 7]), (0xF203, &[2, 0xD0, 7])],
        // Evenly spaced, stated before the widths and after them.
        &[(0x500B, &[1, 0]), (0x3005, &[1]), (0xF203, &[0, 0xD0, 7]), (0xF203, &[1, 0xD0, 7])],
        &[(0x500B, &[1, 0]), (0xF203, &[0, 0xD0, 7]), (0xF203, &[1, 0xD0, 7]), (0x3005, &[1])],
    ] {
        let columns = columns(sepx);
        assert_eq!((columns.count, columns.widths.len()), (2, 0), "{sepx:?}");
    }
}

#[test]
fn a_saved_doc_file_keeps_its_columns() {
    let own = Columns { count: 2, separator: true, widths: vec![(100.0, 30.0), (200.0, 0.0)], ..Default::default() };
    let even = Columns { count: 3, space: 18.0, ..Default::default() };
    for columns in [own, even] {
        let mut d = Document::from_text("Body");
        d.last_section.columns = columns.clone();
        assert_eq!(read(&write(&d).expect("saves")).expect("opens").last_section.columns, columns);
    }
}
