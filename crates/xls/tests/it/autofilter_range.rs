//! The AutoFilter range from the sheet's `_FilterDatabase` name, assembled here from [MS-XLS]; no Excel-produced file is used.

use super::common;

use common::{bof, cat, compound, eof, read_xls, rec, u16s};
use craft_xls::Range;

/// A sheet with a filter whose `_FilterDatabase` name is `Sheet1!area` (rows `r0..=r1`, columns `c0..=c1`).
fn filter_range(r0: u16, r1: u16, c0: u16, c1: u16) -> Option<Range> {
    let area = cat(&[&[0x3B], &0u16.to_le_bytes(), &u16s(&[r0, r1, c0, c1])]);
    let lbl = rec(0x0018, &cat(&[&u16s(&[0x0021]), &[0, 1], &u16s(&[area.len() as u16, 0, 1]), &[0; 4], &[0, 13], &area]));
    let names = cat(&[&rec(0x01AE, &u16s(&[1, 0x0401])), &rec(0x0017, &cat(&[&u16s(&[1]), &u16s(&[0, 0, 0])])), &lbl]);
    let xf = rec(0x00E0, &cat(&[&u16s(&[0, 0, 0]), &[0; 14]]));
    let globals = |pos: u32| cat(&[&bof(0x0005), &xf, &names, &rec(0x0085, &cat(&[&pos.to_le_bytes(), &[0, 0, 6, 0], b"Sheet1"])), &eof()]);
    let sheet = cat(&[&bof(0x0010), &rec(0x009D, &u16s(&[1])), &eof()]);
    let stream = cat(&[&globals(globals(0).len() as u32), &sheet]);
    read_xls(&compound("Workbook", &stream)).unwrap().0.sheets[0].autofilter
}

#[test]
fn a_filter_over_whole_columns_ends_at_the_last_row_of_the_sheet() {
    let whole = filter_range(0, 0xFFFF, 0, 4).unwrap();
    assert_eq!((whole.first.row, whole.first.col, whole.last.col), (0, 0, 4));
    assert!(whole.last.row <= u32::from(u16::MAX), "past the last row of an .xls sheet: {}", whole.last.row);
}

#[test]
fn a_filter_over_a_block_keeps_its_rows() {
    assert_eq!(filter_range(2, 9, 1, 3), Range::parse("B3:D10"));
}
