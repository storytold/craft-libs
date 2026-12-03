//! Formatting runs of shared strings, assembled here from [MS-XLS] (SST, FormatRun, Font); no Excel-produced file is used.

use super::common;

use common::{at, bof, cat, compound, eof, read_xls, rec, u16s};
use craft_xls::{TextRun, Workbook};

/// A FONT record: height in twips, flags (bit 0 italic... bit 1 is bold via the weight), colour index, weight, script, underline, family, charset, name.
fn font(weight: u16, name: &str) -> Vec<u8> {
    let mut p = u16s(&[200, 0, 0x7FFF, weight, 0]);
    p.extend_from_slice(&[0, 0, 0, 0]);
    p.push(name.len() as u8);
    p.push(0);
    p.extend_from_slice(name.as_bytes());
    rec(0x0031, &p)
}

/// One SST entry: the text with the given runs (first character, font index).
fn rich(text: &str, runs: &[(u16, u16)]) -> Vec<u8> {
    let flags = if runs.is_empty() { 0 } else { 0x08 };
    let mut v = (text.len() as u16).to_le_bytes().to_vec();
    v.push(flags);
    if !runs.is_empty() {
        v.extend_from_slice(&(runs.len() as u16).to_le_bytes());
    }
    v.extend_from_slice(text.as_bytes());
    for (start, font) in runs {
        v.extend_from_slice(&u16s(&[*start, *font]));
    }
    v
}

/// A workbook with `fonts` and the shared strings `strings`; cell A1..An (row 0..) hold string 0..n.
fn book(fonts: &[Vec<u8>], strings: &[Vec<u8>]) -> Workbook {
    let n = strings.len() as u32;
    let sst = rec(0x00FC, &cat(&[&n.to_le_bytes(), &n.to_le_bytes(), &strings.concat()]));
    let xf = rec(0x00E0, &cat(&[&u16s(&[0, 0, 0]), &[0; 14]]));
    let globals =
        |pos: u32| cat(&[&bof(0x0005), &fonts.concat(), &xf, &rec(0x0085, &cat(&[&pos.to_le_bytes(), &[0, 0, 6, 0], b"Sheet1"])), &sst, &eof()]);
    let cells: Vec<u8> = (0..strings.len()).flat_map(|i| rec(0x00FD, &cat(&[&u16s(&[i as u16, 0, 0]), &(i as u32).to_le_bytes()]))).collect();
    let sheet = cat(&[&bof(0x0010), &cells, &eof()]);
    let stream = cat(&[&globals(globals(0).len() as u32), &sheet]);
    read_xls(&compound("Workbook", &stream)).unwrap().0
}

fn runs(wb: &Workbook, a1: &str) -> Option<Vec<TextRun>> {
    wb.sheets[0].cells.get(&at(a1)).and_then(|c| c.runs.as_ref()).map(|r| r.to_vec())
}

#[test]
fn a_shared_string_keeps_its_runs_and_a_plain_one_has_none() {
    let wb = book(&[font(400, "Plain"), font(700, "Heavy")], &[rich("abcdef", &[(0, 0), (3, 1)]), rich("plain", &[])]);
    assert_eq!(runs(&wb, "A1"), Some(vec![TextRun { start: 0, font: 0 }, TextRun { start: 3, font: 1 }]));
    assert_eq!(runs(&wb, "A2"), None);
}

#[test]
fn a_run_names_a_font_of_the_table_with_the_numbering_that_skips_index_4() {
    // Fonts 0 to 3, then index 4 is never written: the fifth record is index 5.
    let names = ["F0", "F1", "F2", "F3", "F5"];
    let fonts: Vec<Vec<u8>> = names.iter().map(|n| font(400, n)).collect();
    let wb = book(&fonts, &[rich("ab", &[(0, 5), (1, 2)])]);
    let r = runs(&wb, "A1").unwrap();
    assert_eq!(wb.font(r[0].font).name.as_deref(), Some("F5"));
    assert_eq!(wb.font(r[1].font).name.as_deref(), Some("F2"));
    assert_eq!(wb.fonts.len(), names.len(), "the table as the file has it");
}

#[test]
fn a_bold_font_run_reads_as_bold() {
    let wb = book(&[font(400, "Plain"), font(700, "Heavy")], &[rich("ab", &[(1, 1)])]);
    assert!(wb.font(runs(&wb, "A1").unwrap()[0].font).bold);
}
