//! A section's document grid, which spaces lines and East Asian characters evenly
//! ([MS-DOC] §2.6.4: `sprmSClm`, `sprmSDyaLinePitch`, `sprmSDxtCharSpace`).

use craft_wordmodel::props::CharProps;
use craft_wordmodel::section::{DocGrid, DocGridType, MAX_CHAR_SPACE, MAX_GRID_PITCH};
use craft_wordmodel::{Document, Paragraph, para_block};

use super::{grpprl, one_section, struct_doc};
use crate::{read, write};

fn grid(prls: &[(u16, &[u8])]) -> Option<DocGrid> {
    let spec = one_section("Body\r", grpprl(prls), vec![(0, 0, Vec::new())]);
    read(&struct_doc(&spec)).expect("opens").last_section.doc_grid
}

#[test]
fn a_section_keeps_its_document_grid() {
    // A 15.6 pt line pitch, characters 1.5 pt closer than the font's size.
    let pitch: (u16, &[u8]) = (0x9031, &[0x38, 1]);
    let space: (u16, &[u8]) = (0x7030, &[0, 0xE8, 0xFF, 0xFF]);
    for (clm, kind) in [(0, DocGridType::Default), (1, DocGridType::LinesAndChars), (2, DocGridType::Lines), (3, DocGridType::SnapToChars)] {
        let read = grid(&[(0x5032, &[clm, 0]), pitch, space]).expect("a grid");
        assert_eq!((read.kind, read.line_pitch, read.char_space), (kind, 15.6, -6144), "{clm}");
    }
    assert_eq!(grid(&[]), None);
}

#[test]
fn hostile_grid_values_stay_in_bounds() {
    let read = grid(&[(0x5032, &[0xFF, 0xFF]), (0x9031, &[0, 0]), (0x9031, &[0xFF, 0xFF]), (0x7030, &[0, 0, 0, 0x80])]).expect("a grid");
    assert_eq!((read.kind, read.line_pitch, read.char_space), (DocGridType::Default, DocGrid::default().line_pitch, -MAX_CHAR_SPACE));
    // A kind is two bytes, and the longest pitch is past what the model takes.
    let read = grid(&[(0x5032, &[1, 1]), (0x9031, &[0xFF, 0x7F])]).expect("a grid");
    assert_eq!((read.kind, read.line_pitch), (DocGridType::Default, MAX_GRID_PITCH));
}

#[test]
fn a_saved_doc_file_keeps_its_document_grid() {
    for kind in [DocGridType::Default, DocGridType::LinesAndChars, DocGridType::Lines, DocGridType::SnapToChars] {
        let grid = Some(DocGrid { kind, line_pitch: 15.6, char_space: -6144 });
        let mut d = Document::from_text("Body");
        d.last_section.doc_grid = grid;
        assert_eq!(read(&write(&d).expect("saves")).expect("opens").last_section.doc_grid, grid);
    }
}

#[test]
fn a_paragraph_and_a_run_can_leave_the_grid() {
    let mut p = Paragraph::with_text("Off the grid", CharProps::default());
    p.props.snap_to_grid = Some(false);
    p.format(0, 3, &|c| c.snap_to_grid = Some(false)).expect("formats");
    let mut d = Document::new();
    d.body = vec![para_block(p)];
    let back = read(&write(&d).expect("saves")).expect("opens");
    let p = back.body[0].as_para().expect("the paragraph");
    assert_eq!((p.props.snap_to_grid, p.props_of_char(0).snap_to_grid, p.props_of_char(5).snap_to_grid), (Some(false), Some(false), None));
}

#[test]
fn a_runs_grid_setting_can_be_relative_to_its_style() {
    let run = |value: u8, style: Option<bool>| {
        let base = CharProps { snap_to_grid: style, ..CharProps::default() };
        let mut p = base.clone();
        for prl in crate::sprm::iter(&grpprl(&[(0x0868, &[value])])) {
            crate::fmt::apply_char(&mut p, &prl, &base, &[]);
        }
        p.snap_to_grid
    };
    // 0x81 is the opposite of the style's, and text keeps to the grid unless told otherwise.
    assert_eq!((run(0x81, None), run(0x81, Some(false)), run(0x80, Some(false))), (Some(false), Some(true), Some(false)));
}
