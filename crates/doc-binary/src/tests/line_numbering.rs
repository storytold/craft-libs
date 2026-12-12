//! Line numbering from original synthetic records ([MS-DOC] §2.6.4 section sprms sprmSLnc,
//! sprmSNLnnMod, sprmSDxaLnn and sprmSLnnMin; §2.6.2 sprmPFNoLineNumb), built with the
//! StructSpec compound-file builder, and through the DOC writer. storytold/wordcraft#7342.

use craft_wordmodel::section::{LineNumberRestart, LineNumbering};

use super::{RichExtra, RichSpec, grpprl, one_section, para0, rich_doc_with, struct_doc};
use crate::read;

#[test]
fn section_line_numbering_and_paragraph_exclusion_import() {
    // Continuous, every third line, starting at 41 (lnnMin is the start less one), 0.25 in out.
    let sepx = grpprl(&[(0x3013, &[2]), (0x5015, &3u16.to_le_bytes()), (0x9016, &360i16.to_le_bytes()), (0x501B, &40u16.to_le_bytes())]);
    let spec = one_section("One\rTwo\r", sepx, vec![(0, 0, Vec::new()), (4, 0, grpprl(&[(0x240C, &[1])]))]);
    let doc = read(&struct_doc(&spec)).expect("opens");
    assert_eq!(doc.last_section.line_numbers, Some(LineNumbering { count_by: 3, start: 41, distance: 18.0, restart: LineNumberRestart::Continuous }));
    let paras: Vec<_> = doc.body.iter().filter_map(|b| b.as_para()).collect();
    assert_eq!(paras[0].props.suppress_line_numbers, None, "the first paragraph is numbered");
    assert_eq!(paras[1].props.suppress_line_numbers, Some(true), "the second paragraph is excluded");
}

#[test]
fn line_numbering_stays_off_without_an_interval() {
    for (label, sepx) in [
        ("no line numbering sprms", Vec::new()),
        ("restart and start without an interval", grpprl(&[(0x3013, &[1]), (0x501B, &9u16.to_le_bytes())])),
        ("an interval of 0", grpprl(&[(0x3013, &[0]), (0x5015, &0u16.to_le_bytes())])),
    ] {
        let doc = read(&struct_doc(&one_section("Text\r", sepx, vec![(0, 0, Vec::new())]))).expect("opens");
        assert_eq!(doc.last_section.line_numbers, None, "{label}");
    }
}

#[test]
fn interval_before_the_other_sprms_keeps_them() {
    let sepx = grpprl(&[(0x5015, &5u16.to_le_bytes()), (0x3013, &[1]), (0x501B, &0u16.to_le_bytes())]);
    let doc = read(&struct_doc(&one_section("Text\r", sepx, vec![(0, 0, Vec::new())]))).expect("opens");
    assert_eq!(doc.last_section.line_numbers, Some(LineNumbering { count_by: 5, start: 1, distance: 0.0, restart: LineNumberRestart::Section }));
}

#[test]
fn written_line_numbering_reads_back() {
    let sepx = grpprl(&[(0x3013, &[2]), (0x5015, &3u16.to_le_bytes()), (0x501B, &40u16.to_le_bytes())]);
    let spec = one_section("One\rTwo\r", sepx, vec![(0, 0, Vec::new()), (4, 0, grpprl(&[(0x240C, &[1])]))]);
    let doc = read(&struct_doc(&spec)).expect("opens");
    let again = read(&crate::write::write(&doc).expect("writes")).expect("reopens");
    assert_eq!(again.last_section.line_numbers, doc.last_section.line_numbers);
    let excluded: Vec<_> = again.body.iter().filter_map(|b| b.as_para()).map(|p| p.props.suppress_line_numbers).collect();
    assert_eq!(excluded, [None, Some(true)]);
}

#[test]
fn a_piece_prm0_sets_and_clears_the_exclusion() {
    // [MS-DOC] §2.9.215: Prm0 isprm 0x0E is sprmPFNoLineNumb, applied after the PAPX's sprms.
    // A Prm0 packs fComplex (bit 0, 0), isprm (bits 1-7) and val (bits 8-15).
    let excluded = |papx: Vec<u8>, prm: u16| {
        let spec = RichSpec {
            text: "Text\r",
            styles: vec![(1, 0x0FFF, "Normal", Vec::new(), Vec::new())],
            fonts: vec!["Times New Roman"],
            chpx_runs: vec![(0, Vec::new())],
            papx_entries: vec![(4, 0, papx)],
        };
        let doc = read(&rich_doc_with(&spec, &RichExtra { prm, ..Default::default() })).expect("opens");
        para0(&doc).props.suppress_line_numbers
    };
    let suppressed = || grpprl(&[(0x240C, &[1])]);
    assert_eq!(excluded(suppressed(), 0x0000), Some(true), "the PAPX's exclusion");
    assert_eq!(excluded(suppressed(), (0x0E << 1) as u16), Some(false), "a Prm0 turns it off");
    assert_eq!(excluded(Vec::new(), 0x0100 | (0x0E << 1) as u16), Some(true), "a Prm0 turns it on");
}
