//! Line numbering from original synthetic records ([MS-DOC] §2.6.4 section sprms sprmSLnc,
//! sprmSNLnnMod, sprmSDxaLnn and sprmSLnnMin; §2.6.2 sprmPFNoLineNumb), built with the
//! StructSpec compound-file builder, and through the DOC writer. storytold/wordcraft#7342.

use craft_wordmodel::section::{LineNumberRestart, LineNumbering};

use super::{grpprl, one_section, struct_doc};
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
