//! A sheet's zoom and frozen panes, each record assembled here from [MS-XLS]; no Excel-produced file is used.

use super::common;

use common::{bof, cat, compound, eof, read_xls, rec, u16s};
use craft_xls::View;

fn view_of(sheet_records: &[Vec<u8>]) -> Option<View> {
    let xf = rec(0x00E0, &cat(&[&u16s(&[0, 0, 0]), &[0; 14]]));
    let globals = |pos: u32| cat(&[&bof(0x0005), &xf, &rec(0x0085, &cat(&[&pos.to_le_bytes(), &[0, 0, 6, 0], b"Sheet1"])), &eof()]);
    let sheet = cat(&[&bof(0x0010), &sheet_records.concat(), &eof()]);
    let stream = cat(&[&globals(globals(0).len() as u32), &sheet]);
    read_xls(&compound("Workbook", &stream)).unwrap().0.sheets[0].view
}

/// Window2 with the given flags (the gridlines bit is always on).
fn window2(flags: u16) -> Vec<u8> {
    rec(0x023E, &cat(&[&u16s(&[flags | 0x0002, 0, 0]), &[0; 4], &u16s(&[0, 0]), &[0; 4]]))
}

const FROZEN: u16 = 0x0008;

fn scl(n: u16, d: u16) -> Vec<u8> {
    rec(0x00A0, &u16s(&[n, d]))
}

/// Pane: the column split, the row split, the top row and left column of the lower right pane, and the active pane.
fn pane(cols: u16, rows: u16) -> Vec<u8> {
    rec(0x0041, &u16s(&[cols, rows, rows, cols, 0]))
}

#[test]
fn a_frozen_pane_gives_its_rows_and_columns() {
    let v = view_of(&[window2(FROZEN), pane(2, 3)]).unwrap();
    assert_eq!(v.freeze, Some((3, 2)), "rows, then columns");
}

#[test]
fn a_split_that_is_not_frozen_and_a_frozen_flag_without_a_pane_freeze_nothing() {
    assert_eq!(view_of(&[window2(0), pane(2, 3)]).unwrap().freeze, None);
    assert_eq!(view_of(&[window2(FROZEN)]).unwrap().freeze, None);
}

#[test]
fn zoom_is_scls_ratio_in_percent_and_only_when_it_is_not_100() {
    assert_eq!(view_of(&[window2(0)]).unwrap().zoom, None);
    assert_eq!(view_of(&[window2(0), scl(1, 1)]).unwrap().zoom, None, "100%");
    assert_eq!(view_of(&[window2(0), scl(3, 2)]).unwrap().zoom, Some(150));
    let (low, high) = (view_of(&[window2(0), scl(1, 100)]).unwrap().zoom, view_of(&[window2(0), scl(500, 1)]).unwrap().zoom);
    assert!(low.is_some_and(|z| z >= 10) && high.is_some_and(|z| z <= 400), "kept inside Excel's 10 to 400 percent: {low:?} {high:?}");
    assert_eq!(view_of(&[window2(0), scl(1, 0)]).unwrap().zoom, None, "a zero denominator says nothing");
}

#[test]
fn a_second_window_does_not_inherit_the_first_ones_zoom_or_split() {
    let v = view_of(&[window2(0), scl(3, 2), pane(2, 3), window2(FROZEN)]).unwrap();
    assert_eq!((v.zoom, v.freeze), (None, None));
}

#[test]
fn a_truncated_window_does_not_keep_the_zoom_or_split_of_the_one_before() {
    let short_window = rec(0x023E, &u16s(&[FROZEN | 0x0002, 0]));
    let v = view_of(&[window2(FROZEN), scl(3, 2), pane(2, 3), short_window]).map(|v| (v.zoom, v.freeze));
    assert_eq!(v, Some((None, None)));
}

#[test]
fn a_zoom_or_split_after_a_truncated_window_is_not_given_to_the_window_before() {
    let short_window = rec(0x023E, &u16s(&[FROZEN | 0x0002, 0]));
    let v = view_of(&[window2(FROZEN), short_window, scl(3, 2), pane(2, 3)]).map(|v| (v.zoom, v.freeze));
    assert_eq!(v, Some((None, None)));
}
