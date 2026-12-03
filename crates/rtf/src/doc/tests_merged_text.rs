//! Text in a cell that is merged away (`\clmrg` into the cell before it, `\clvmrg` into the cell
//! above, [RTF 1.9.1] table cell merging) is kept, in the cell it joins.

use super::*;

/// The text of each cell of the first table of `rtf`, row by row.
fn cells(rtf: &str) -> Vec<Vec<String>> {
    let f = parse(rtf.as_bytes()).unwrap();
    let Some(FBlock::Table(t)) = f.blocks.iter().find(|b| matches!(b, FBlock::Table(_))) else { panic!("no table") };
    t.rows.iter().map(|r| r.iter().map(|c| c.text()).collect()).collect()
}

#[test]
fn text_in_a_cell_merged_into_the_one_before_it_stays() {
    let t = cells(r"{\rtf1\ansi\trowd\clmgf\cellx2000\clmrg\cellx4000\cellx6000 \pard\intbl Alpha\cell Beta\cell Gamma\cell\row\pard\par}");
    let first = &t[0][0];
    assert!(first.contains("Alpha") && first.contains("Beta"), "{t:?}");
    assert!(first.find("Alpha") < first.find("Beta"), "{t:?}");
    assert!(t[0].iter().any(|c| c.contains("Gamma")), "{t:?}");
}

#[test]
fn text_in_a_cell_merged_into_the_one_above_it_stays() {
    let t = cells(
        r"{\rtf1\ansi\trowd\clvmgf\cellx3000\cellx6000 \pard\intbl Top\cell Right\cell\row\trowd\clvmrg\cellx3000\cellx6000 \pard\intbl Below\cell Other\cell\row\pard\par}",
    );
    assert!(t[0][0].contains("Top") && t[0][0].contains("Below"), "{t:?}");
    // The cell beside it is not touched.
    assert!(t[1].iter().any(|c| c.contains("Other")), "{t:?}");
}

#[test]
fn text_merged_up_goes_to_the_cell_in_its_own_grid_column() {
    // The upper row starts with a cell spanning two columns, so the lower row's third cell is below the second.
    let t = cells(
        r"{\rtf1\ansi\trowd\clmgf\cellx1000\clmrg\cellx2000\clvmgf\cellx3000\cellx4000 \pard\intbl A\cell \cell Top\cell Side\cell\row\trowd\cellx1000\cellx2000\clvmrg\cellx3000\cellx4000 \pard\intbl Left\cell Middle\cell Below\cell Other\cell\row\pard\par}",
    );
    let owner = t[0].iter().position(|c| c.contains("Below")).expect("the text is kept");
    assert!(t[0][owner].contains("Top"), "{t:?}");
    assert!(!t[0].iter().any(|c| c.contains("Side") && c.contains("Below")), "{t:?}");
}
