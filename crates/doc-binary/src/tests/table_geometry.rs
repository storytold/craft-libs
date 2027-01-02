//! Where a table stands and how wide it is: row properties assembled from [MS-DOC]
//! (sprmTTableWidth, sprmTWidthIndent, sprmTDxaGapHalf, TDefTableOperand, TC80, TCGRF, Fts),
//! with invented text, not documents or observations from another application.

use craft_wordmodel::table::Table;

use super::{StructSpec, grpprl, read, struct_doc};

const T_DXA_LEFT: u16 = 0x9601;
const T_DXA_GAP_HALF: u16 = 0x9602;
const T_TABLE_WIDTH: u16 = 0xF614;
const T_MERGE: u16 = 0x5624;
const T_WIDTH_INDENT: u16 = 0xF661;
/// `Fts` units.
const PERCENT: u8 = 2;
const DXA: u8 = 3;

/// An `FtsWWidth` operand: the unit, then the size.
fn fts(unit: u8, w: i16) -> [u8; 3] {
    let [lo, hi] = w.to_le_bytes();
    [unit, lo, hi]
}

/// A `sprmTDefTable` Prl for `edges` (twips) whose TC80s state the preferred widths `cells`
/// (unit, size) in `tcgrf.ftsWidth` and `wWidth`, with no borders.
fn def_table(edges: &[i16], cells: &[(u8, u16)]) -> Vec<u8> {
    let mut body = vec![cells.len() as u8];
    for e in edges {
        body.extend_from_slice(&e.to_le_bytes());
    }
    for (unit, w) in cells {
        body.extend_from_slice(&(u16::from(*unit) << 9).to_le_bytes());
        body.extend_from_slice(&w.to_le_bytes());
        body.extend_from_slice(&[0; 16]);
    }
    let mut v = 0xD608u16.to_le_bytes().to_vec();
    v.extend_from_slice(&((body.len() + 1) as u16).to_le_bytes());
    v.extend_from_slice(&body);
    v
}

/// The table of a document whose rows hold `cells` cells each, every row ending in a row-end
/// mark that carries `row_end`.
fn table_of(cells: usize, rows: &[Vec<u8>]) -> Table {
    let in_tbl = grpprl(&[(0x2416, &[1]), (0x6649, &[1, 0, 0, 0])]);
    let mut text = String::new();
    let mut papx = Vec::new();
    for row_end in rows {
        papx.push((text.chars().count() as u32, 0, in_tbl.clone()));
        text.push_str(&"cell\u{7}".repeat(cells));
        let ttp = grpprl(&[(0x2416, &[1]), (0x2417, &[1]), (0x6649, &[1, 0, 0, 0])]);
        papx.push((text.chars().count() as u32, 0, [ttp, row_end.clone()].concat()));
        text.push('\u{7}');
    }
    papx.push((text.chars().count() as u32, 0, Vec::new()));
    text.push_str("after\r");
    let text: &'static str = text.leak();
    let spec = StructSpec {
        text,
        header_stories: vec![],
        sections: vec![(text.chars().count() as u32, Vec::new())],
        chpx_runs: vec![(0, Vec::new())],
        papx_entries: papx,
        plf_lst: Vec::new(),
        plf_lfo: Vec::new(),
        note_stories: vec![],
        endnote_stories: vec![],
        extra_pairs: Vec::new(),
        data_stream: Vec::new(),
    };
    let doc = read(&struct_doc(&spec)).expect("opens");
    doc.body.iter().find_map(|b| b.as_table()).expect("a table").clone()
}

/// The widths of the cells of row `r`.
fn widths(t: &Table, r: usize) -> Vec<Option<f32>> {
    t.rows[r].cells.iter().map(|c| c.props.width).collect()
}

/// storytold/wordcraft#12816: a narrow table indented to the right half of the page, as Word
/// 2000 and later write it. Its width, indent and cell widths were dropped, so it was laid out
/// at the margin and as wide as its text asked for.
#[test]
fn a_table_keeps_its_preferred_width_indent_and_cell_widths() {
    // The table's left edge is its indent less the cell's left margin (the half gap).
    let (indent, gap, width) = (3000i16, 100i16, 4000i16);
    let row = |w: i16| {
        [
            grpprl(&[(T_DXA_GAP_HALF, &gap.to_le_bytes())]),
            def_table(&[indent - gap, indent - gap + w], &[(DXA, w as u16)]),
            grpprl(&[(T_TABLE_WIDTH, &fts(DXA, width)), (T_WIDTH_INDENT, &fts(DXA, indent))]),
        ]
        .concat()
    };
    // The second row's cell is narrower than the table.
    let t = table_of(1, &[row(width), row(width - 400)]);
    assert_eq!(t.props.width, Some(t.total_width()), "the preferred width is the first row's width");
    assert_eq!(t.props.width_pct, None);
    assert_eq!(t.props.indent, Some(f32::from(indent) / 20.0));
    assert_eq!(widths(&t, 0), [t.props.width]);
    assert_eq!(widths(&t, 1), [Some(f32::from(width - 400) / 20.0)], "each row's cells keep their own widths");
}

#[test]
fn a_percentage_width_is_a_share_not_a_length() {
    // 50ths of a percent: 2500 is half the text width, 1250 a quarter of the table's.
    let row = [def_table(&[0, 1000, 4000], &[(PERCENT, 1250), (PERCENT, 3750)]), grpprl(&[(T_TABLE_WIDTH, &fts(PERCENT, 2500))])].concat();
    let t = table_of(2, &[row]);
    assert_eq!((t.props.width, t.props.width_pct), (None, Some(50.0)));
    assert_eq!(widths(&t, 0), [None, None]);
    assert_eq!(t.rows[0].cells.iter().map(|c| c.props.width_pct).collect::<Vec<_>>(), [Some(25.0), Some(75.0)]);
}

#[test]
fn widths_without_a_unit_state_nothing() {
    // Word 97 leaves the TC80's unit bits zero (nil) whatever wWidth holds; automatic (1) asks
    // for no width either, for a cell or the table.
    let table = |unit: u8| {
        let sizes = grpprl(&[(T_TABLE_WIDTH, &fts(unit, 2000)), (T_WIDTH_INDENT, &fts(unit, 2000))]);
        table_of(1, &[[def_table(&[0, 2000], &[(unit, 2000)]), sizes].concat()])
    };
    for unit in [0, 1] {
        let t = table(unit);
        assert_eq!((t.props.width, t.props.width_pct, t.props.indent), (None, None, None), "unit {unit}");
        assert_eq!(widths(&t, 0), [None], "unit {unit}");
        assert_eq!(t.grid, [100.0], "the edges still size the column");
    }
    let t = table(DXA);
    assert_eq!((t.props.width, t.props.indent, widths(&t, 0)), (Some(100.0), Some(100.0), vec![Some(100.0)]), "the same sizes in twips");
}

#[test]
fn a_cell_width_sprm_overrides_the_tc80() {
    // sprmTCellWidth for cell 1 only, after the sprmTDefTable.
    let cell_width = [&0xD635u16.to_le_bytes()[..], &[5, 1, 2, DXA], &3000u16.to_le_bytes()].concat();
    let t = table_of(2, &[[def_table(&[0, 1000, 3000], &[(DXA, 1000), (DXA, 2000)]), cell_width].concat()]);
    assert_eq!(widths(&t, 0), [Some(50.0), Some(150.0)]);
}

/// The preferred widths of the cells of row 0, each as (points, percentage).
fn preferred(t: &Table) -> Vec<(Option<f32>, Option<f32>)> {
    t.rows[0].cells.iter().map(|c| (c.props.width, c.props.width_pct)).collect()
}

#[test]
fn a_cell_width_in_another_unit_replaces_the_earlier_one() {
    // A cell has one preferred width: the later sprm's, whole. A width left over in the other
    // unit would win in a writer that looks at that unit first.
    let cell_width = |unit: u8, w: u16| [&0xD635u16.to_le_bytes()[..], &[5, 1, 2, unit], &w.to_le_bytes()].concat();
    // Over a TC80 in twips, a percentage; over a TC80 with a percentage, twips.
    let t = table_of(2, &[[def_table(&[0, 1000, 3000], &[(DXA, 1000), (DXA, 2000)]), cell_width(PERCENT, 2500)].concat()]);
    assert_eq!(preferred(&t), [(Some(50.0), None), (None, Some(50.0))]);
    let t = table_of(2, &[[def_table(&[0, 1000, 3000], &[(PERCENT, 1250), (PERCENT, 3750)]), cell_width(DXA, 3000)].concat()]);
    assert_eq!(preferred(&t), [(None, Some(25.0)), (Some(150.0), None)]);
    // The same between two sprmTCellWidths, and for a sprmTDefTable that comes last.
    let edges = def_table(&[0, 1000, 3000], &[(0, 0), (0, 0)]);
    let t = table_of(2, &[[edges.clone(), cell_width(DXA, 3000), cell_width(PERCENT, 2500)].concat()]);
    assert_eq!(preferred(&t), [(None, None), (None, Some(50.0))]);
    let t = table_of(2, &[[edges, cell_width(PERCENT, 2500), cell_width(DXA, 3000)].concat()]);
    assert_eq!(preferred(&t), [(None, None), (Some(150.0), None)]);
    let t = table_of(2, &[[cell_width(PERCENT, 2500), def_table(&[0, 1000, 3000], &[(DXA, 1000), (DXA, 2000)])].concat()]);
    assert_eq!(preferred(&t), [(Some(50.0), None), (Some(100.0), None)]);
}

#[test]
fn the_stated_indent_wins_over_the_word_97_origin() {
    // sprmTDxaLeft and sprmTDxaGapHalf place the Word 97 origin; sprmTWidthIndent is the indent
    // itself, wherever it stands among them.
    let origin = grpprl(&[(T_DXA_GAP_HALF, &100i16.to_le_bytes()), (T_DXA_LEFT, &500i16.to_le_bytes())]);
    let stated = grpprl(&[(T_WIDTH_INDENT, &fts(DXA, -240))]);
    let edges = def_table(&[0, 2000], &[(DXA, 2000)]);
    let alone = table_of(1, &[[origin.clone(), edges.clone()].concat()]).props.indent;
    for row in [[stated.clone(), origin.clone(), edges.clone()].concat(), [origin, edges, stated].concat()] {
        let indent = table_of(1, &[row]).props.indent;
        assert_eq!(indent, Some(-12.0));
        assert_ne!(indent, alone);
    }
}

#[test]
fn merged_cells_are_as_wide_as_their_parts_together() {
    let edges = def_table(&[0, 1000, 3000, 4000], &[(DXA, 1000), (DXA, 2000), (DXA, 1000)]);
    let t = table_of(3, &[[edges, grpprl(&[(T_MERGE, &[0, 2])])].concat()]);
    assert_eq!(t.rows[0].cells.iter().map(|c| c.span()).collect::<Vec<_>>(), [2, 1]);
    assert_eq!(widths(&t, 0), [Some(150.0), Some(50.0)]);
}
