//! Page setup, each record assembled here from [MS-XLS]; no Excel-produced file is used.

use super::common;

use common::{bof, cat, compound, eof, read_xls, rec, u16s, xlstr};
use craft_xls::{PageSetup, Workbook};

fn try_read(sheet_records: &[Vec<u8>]) -> Result<Workbook, craft_xls::Error> {
    let xf = rec(0x00E0, &cat(&[&u16s(&[0, 0, 0]), &[0; 14]]));
    let globals = |pos: u32| cat(&[&bof(0x0005), &xf, &rec(0x0085, &cat(&[&pos.to_le_bytes(), &[0, 0, 6, 0], b"Sheet1"])), &eof()]);
    let sheet = cat(&[&bof(0x0010), &sheet_records.concat(), &eof()]);
    let stream = cat(&[&globals(globals(0).len() as u32), &sheet]);
    read_xls(&compound("Workbook", &stream)).map(|(wb, _)| wb)
}

fn read(sheet_records: &[Vec<u8>]) -> Workbook {
    try_read(sheet_records).unwrap()
}

fn page(sheet_records: &[Vec<u8>]) -> PageSetup {
    read(sheet_records).sheets[0].page.clone()
}

const LEFT_TO_RIGHT: u16 = 0x0001;
const PORTRAIT: u16 = 0x0002;
const NO_PRINTER: u16 = 0x0004;
const NO_ORIENTATION: u16 = 0x0040;
const USE_FIRST_PAGE: u16 = 0x0080;

/// Setup: paper, scale, first page, fit width and height, flags, the header and footer margins.
fn setup(paper: u16, scale: u16, first: u16, fit: (u16, u16), flags: u16, margins: (f64, f64)) -> Vec<u8> {
    rec(0x00A1, &cat(&[&u16s(&[paper, scale, first, fit.0, fit.1, flags, 600, 600]), &margins.0.to_le_bytes(), &margins.1.to_le_bytes(), &[1, 0]]))
}

fn f64_rec(id: u16, v: f64) -> Vec<u8> {
    rec(id, &v.to_le_bytes())
}

#[test]
fn a_sheet_without_page_records_has_biffs_defaults() {
    let p = page(&[]);
    assert_eq!(p, PageSetup::default());
    assert!(!p.has_setup && p.paper_size.is_none());
}

#[test]
fn setup_gives_paper_scale_orientation_fit_and_the_first_page() {
    let p = page(&[setup(9, 85, 3, (2, 4), USE_FIRST_PAGE, (0.4, 0.6)), rec(0x0081, &u16s(&[0x0100]))]);
    assert!(p.has_setup && p.landscape && p.fit_to_page, "bit 1 clear is landscape");
    assert_eq!((p.paper_size, p.scale, p.first_page, p.fit_width, p.fit_height), (Some(9), 85, Some(3), 2, 4));
    assert_eq!((p.header_margin, p.footer_margin), (0.4, 0.6));
    let q = page(&[setup(9, 100, 3, (1, 1), PORTRAIT | LEFT_TO_RIGHT, (0.3, 0.3))]);
    assert!(!q.landscape && q.over_then_down && q.first_page.is_none() && !q.fit_to_page);
}

#[test]
fn the_printer_fields_mean_nothing_when_the_printer_was_never_set() {
    // fNoPls: the paper, the scale and the orientation bit are void, whatever they hold.
    let p = page(&[setup(9, 300, 1, (1, 1), NO_PRINTER, (0.3, 0.3))]);
    assert!(p.has_setup);
    assert_eq!((p.paper_size, p.scale, p.landscape), (None, 100, false));
    // fNoOrient alone leaves the orientation unset: portrait, though bit 1 is clear.
    assert!(!page(&[setup(9, 100, 1, (1, 1), NO_ORIENTATION, (0.3, 0.3))]).landscape);
}

#[test]
fn a_stated_margin_replaces_only_its_own_default() {
    let (set, none) = (page(&[f64_rec(0x0026, 0.5), f64_rec(0x0028, 1.25)]), PageSetup::default());
    assert_eq!((set.left, set.top), (0.5, 1.25));
    assert_eq!((set.right, set.bottom), (none.right, none.bottom));
    assert!(page(&[f64_rec(0x0027, f64::MAX)]).right <= 50.0, "kept sane");
}

#[test]
fn centring_gridlines_headings_headers_footers_and_breaks() {
    let p = page(&[
        rec(0x0083, &u16s(&[1])),
        rec(0x0084, &u16s(&[0])),
        rec(0x002B, &u16s(&[1])),
        rec(0x002A, &u16s(&[1])),
        rec(0x0014, &xlstr("&CHeader text")),
        rec(0x0015, &[]),
        rec(0x001B, &cat(&[&u16s(&[2]), &u16s(&[10, 0, 255]), &u16s(&[30, 0, 255])])),
        rec(0x001A, &cat(&[&u16s(&[1]), &u16s(&[4, 0, 65535])])),
    ]);
    assert_eq!((p.center_h, p.center_v, p.gridlines, p.headings), (true, false, true, true));
    assert_eq!((p.header.as_str(), p.footer.as_str()), ("&CHeader text", ""));
    assert_eq!((p.row_breaks, p.col_breaks), (vec![10, 30], vec![4]));
}

#[test]
fn damaged_page_records_never_panic() {
    let good = [setup(9, 85, 3, (2, 4), 0, (0.4, 0.6)), rec(0x0014, &xlstr("&CTitle")), rec(0x001B, &cat(&[&u16s(&[2]), &u16s(&[10, 0, 255])]))];
    for record in good {
        for cut in 0..record.len() - 4 {
            let mut r = record[..4 + cut].to_vec();
            r[2..4].copy_from_slice(&(cut as u16).to_le_bytes());
            // A damaged record is an error or is read as far as it goes; it never panics.
            let _ = try_read(&[r]);
        }
    }
}

#[test]
fn a_negative_first_page_number_keeps_its_sign() {
    let p = page(&[setup(9, 100, 0xFFFF, (1, 1), USE_FIRST_PAGE, (0.3, 0.3))]);
    assert_eq!(p.first_page, Some(-1));
}

#[test]
fn a_nan_margin_leaves_the_default() {
    let p = page(&[f64_rec(0x0026, f64::NAN), f64_rec(0x0029, f64::NAN), f64_rec(0x0027, 0.5)]);
    let d = PageSetup::default();
    assert_eq!((p.left, p.bottom, p.right), (d.left, d.bottom, 0.5));
    let q = page(&[setup(9, 100, 1, (1, 1), PORTRAIT, (f64::NAN, 0.4))]);
    assert_eq!((q.header_margin, q.footer_margin), (d.header_margin, 0.4));
}
