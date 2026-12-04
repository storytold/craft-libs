//! Hyperlinks: each HLink record is assembled here from [MS-XLS] 2.4.140 and [MS-OSHARED] 2.3.7;
//! no Excel-produced file is used.

use super::common;

use common::{at, bof, cat, compound, eof, read_xls, rec, u16s};
use craft_xls::Workbook;

fn read(sheet_records: &[Vec<u8>]) -> (Workbook, Vec<String>) {
    let xf = rec(0x00E0, &cat(&[&u16s(&[0, 0, 0]), &[0; 14]]));
    let globals = |pos: u32| cat(&[&bof(0x0005), &xf, &rec(0x0085, &cat(&[&pos.to_le_bytes(), &[0, 0, 6, 0], b"Sheet1"])), &eof()]);
    let sheet = cat(&[&bof(0x0010), &sheet_records.concat(), &eof()]);
    let stream = cat(&[&globals(globals(0).len() as u32), &sheet]);
    let (wb, report) = read_xls(&compound("Workbook", &stream)).unwrap();
    (wb, report.warnings)
}

fn utf16z(s: &str) -> Vec<u8> {
    s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

/// A HyperlinkString: the count of UTF-16 units with the closing null, then them.
fn hstr(s: &str) -> Vec<u8> {
    let units = utf16z(s);
    cat(&[&((units.len() / 2) as u32).to_le_bytes(), &units])
}

const HAS_MONIKER: u32 = 0x01;
const HAS_LOCATION: u32 = 0x08;
const HAS_DISPLAY: u32 = 0x10;
const MONIKER_AS_STRING: u32 = 0x100;
const URL_MONIKER: [u8; 16] = [0xE0, 0xC9, 0xEA, 0x79, 0xF9, 0xBA, 0xCE, 0x11, 0x8C, 0x82, 0x00, 0xAA, 0x00, 0x4B, 0xA9, 0x0B];
const FILE_MONIKER: [u8; 16] = [0x03, 0x03, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
const HYPERLINK_CLSID: [u8; 16] = [0xD0, 0xC9, 0xEA, 0x79, 0xF9, 0xBA, 0xCE, 0x11, 0x8C, 0x82, 0x00, 0xAA, 0x00, 0x4B, 0xA9, 0x0B];

/// An HLink record over rows `r0..=r1` and columns `c0..=c1`: the cells, the class id, the stream version (2), the flags and the parts.
fn hlink(cells: [u16; 4], flags: u32, parts: &[&[u8]]) -> Vec<u8> {
    let [r0, r1, c0, c1] = cells;
    rec(0x01B8, &cat(&[&u16s(&[r0, r1, c0, c1]), &HYPERLINK_CLSID, &2u32.to_le_bytes(), &flags.to_le_bytes(), &parts.concat()]))
}

fn url_moniker(url: &str) -> Vec<u8> {
    let units = utf16z(url);
    cat(&[&URL_MONIKER, &(units.len() as u32).to_le_bytes(), &units])
}

/// A file moniker with `up` levels up and an ANSI path, or (when `unicode` is given) its UTF-16 path as well.
fn file_moniker(up: u16, ansi: &str, unicode: Option<&str>) -> Vec<u8> {
    let ansi = [ansi.as_bytes(), &[0]].concat();
    let mut v = cat(&[&FILE_MONIKER, &up.to_le_bytes(), &(ansi.len() as u32).to_le_bytes(), &ansi, &[0; 24]]);
    match unicode {
        None => v.extend_from_slice(&0u32.to_le_bytes()),
        Some(path) => {
            let units: Vec<u8> = path.encode_utf16().flat_map(u16::to_le_bytes).collect();
            v.extend_from_slice(&((units.len() + 6) as u32).to_le_bytes());
            v.extend_from_slice(&(units.len() as u32).to_le_bytes());
            v.extend_from_slice(&[3, 0]);
            v.extend_from_slice(&units);
        }
    }
    v
}

/// HLinkTooltip: rt, the cells it belongs to, then the text.
fn tip(cells: [u16; 4], text: &str) -> Vec<u8> {
    let [r0, r1, c0, c1] = cells;
    rec(0x0800, &cat(&[&u16s(&[0x0800, r0, r1, c0, c1]), &utf16z(text)]))
}

#[test]
fn reads_a_link_to_a_url_with_its_tooltip() {
    let (wb, warnings) = read(&[
        hlink([1, 1, 2, 3], HAS_MONIKER | HAS_DISPLAY, &[&hstr("shown text"), &url_moniker("https://example.org/page")]),
        tip([1, 1, 2, 3], "a tip"),
    ]);
    let links = &wb.sheets[0].hyperlinks;
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].target, "https://example.org/page");
    assert_eq!((links[0].range.first, links[0].range.last), (at("C2"), at("D2")));
    assert_eq!(links[0].tooltip.as_deref(), Some("a tip"));
    assert!(warnings.is_empty(), "{warnings:?}");
}

#[test]
fn a_tip_belongs_to_the_link_over_the_same_cells_only() {
    let (wb, _) = read(&[
        hlink([0, 0, 0, 0], HAS_MONIKER, &[&url_moniker("https://example.org/a")]),
        hlink([5, 5, 0, 0], HAS_MONIKER, &[&url_moniker("https://example.org/b")]),
        tip([5, 5, 0, 0], "for b"),
        tip([9, 9, 9, 9], "for nothing"),
    ]);
    let tips: Vec<_> = wb.sheets[0].hyperlinks.iter().map(|h| h.tooltip.as_deref()).collect();
    assert_eq!(tips, [None, Some("for b")]);
}

#[test]
fn a_file_link_is_a_path_with_forward_slashes_and_its_levels_up() {
    let (wb, _) = read(&[
        hlink([0, 0, 0, 0], HAS_MONIKER, &[&file_moniker(2, "reports\\q1.dat", None)]),
        // The UTF-16 path wins over the ANSI one when both are there.
        hlink([1, 1, 0, 0], HAS_MONIKER, &[&file_moniker(0, "ansi.dat", Some("wide\\name.dat"))]),
    ]);
    let l = &wb.sheets[0].hyperlinks;
    assert_eq!((l[0].target.as_str(), l[1].target.as_str()), ("../../reports/q1.dat", "wide/name.dat"));
}

#[test]
fn a_place_in_this_workbook_has_no_target() {
    let (wb, _) = read(&[hlink([6, 6, 0, 0], HAS_LOCATION, &[&hstr("Other!C7")])]);
    let l = &wb.sheets[0].hyperlinks[0];
    assert_eq!((l.target.as_str(), l.location.as_str()), ("", "Other!C7"));
    // A moniker given as a plain string, with a place in it.
    let (wb, _) = read(&[hlink([0, 0, 0, 0], HAS_MONIKER | MONIKER_AS_STRING | HAS_LOCATION, &[&hstr("https://example.org/"), &hstr("top")])]);
    let l = &wb.sheets[0].hyperlinks[0];
    assert_eq!((l.target.as_str(), l.location.as_str()), ("https://example.org/", "top"));
}

#[test]
fn a_link_that_cannot_be_read_is_skipped_with_a_warning_and_the_others_stay() {
    let composite = [0x09, 0x03, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
    let (wb, warnings) =
        read(&[hlink([0, 0, 0, 0], HAS_MONIKER, &[&composite]), hlink([1, 1, 0, 0], HAS_MONIKER, &[&url_moniker("https://example.org/ok")])]);
    assert_eq!(wb.sheets[0].hyperlinks.len(), 1);
    assert!(warnings.iter().any(|w| w.contains("hyperlinks")), "{warnings:?}");
}

#[test]
fn a_record_cut_anywhere_is_skipped_without_a_panic() {
    let good =
        hlink([0, 0, 0, 0], HAS_MONIKER | HAS_DISPLAY | HAS_LOCATION, &[&hstr("shown"), &url_moniker("https://example.org/x"), &hstr("place")]);
    for cut in 4..good.len() {
        let mut r = good[..cut].to_vec();
        r[2..4].copy_from_slice(&((cut - 4) as u16).to_le_bytes());
        let (wb, _) = read(&[r]);
        assert!(wb.sheets[0].hyperlinks.len() <= 1, "cut at {cut}");
    }
}

#[test]
fn a_file_link_keeps_every_level_up() {
    let (wb, _) = read(&[hlink([0, 0, 0, 0], HAS_MONIKER, &[&file_moniker(65, "a.dat", None)])]);
    assert_eq!(wb.sheets[0].hyperlinks[0].target, format!("{}a.dat", "../".repeat(65)));
}

#[test]
fn a_tooltip_without_its_terminator_or_past_the_length_limit_is_dropped_with_a_warning() {
    let link = || hlink([1, 1, 2, 3], HAS_MONIKER, &[&url_moniker("https://example.org/page")]);
    let cells = u16s(&[0x0800, 1, 1, 2, 3]);
    let units = |text: &str| text.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
    let unterminated = rec(0x0800, &cat(&[&cells, &units("cut sho")]));
    let too_long = tip([1, 1, 2, 3], &"x".repeat(256));
    for damaged in [unterminated, too_long] {
        let (wb, warnings) = read(&[link(), damaged]);
        assert_eq!(wb.sheets[0].hyperlinks[0].tooltip, None);
        assert!(warnings.iter().any(|w| w.contains("hyperlinks")), "{warnings:?}");
    }
    let longest = "x".repeat(255);
    let (wb, warnings) = read(&[link(), tip([1, 1, 2, 3], &longest)]);
    assert_eq!(wb.sheets[0].hyperlinks[0].tooltip.as_deref(), Some(longest.as_str()));
    assert!(warnings.is_empty(), "{warnings:?}");
}
