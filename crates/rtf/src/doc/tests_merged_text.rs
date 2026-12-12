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

#[test]
fn text_merged_up_from_inside_a_wider_cell_goes_to_that_cell() {
    // The upper cell spans two grid columns; the lower row's merged cell starts in its second one.
    let t = cells(
        r"{\rtf1\ansi\trowd\clvmgf\clmgf\cellx2000\clmrg\cellx4000\cellx6000 \pard\intbl Top\cell \cell Side\cell\row\trowd\cellx1000\clvmrg\cellx4000\cellx6000 \pard\intbl Left\cell Below\cell Other\cell\row\pard\par}",
    );
    let owner = t[0].iter().position(|c| c.contains("Below")).expect("the text is kept");
    assert!(t[0][owner].contains("Top"), "{t:?}");
    assert!(!t[1].iter().any(|c| c.contains("Below")), "{t:?}");
}

#[test]
fn a_page_number_in_a_merged_away_cell_stays() {
    let d = import(
        br"{\rtf1\ansi\trowd\clvmgf\cellx3000\cellx6000 \pard\intbl Top\cell Right\cell\row\trowd\clvmrg\cellx3000\cellx6000 \pard\intbl\chpgn\cell Other\cell\row\pard\par}",
    )
    .unwrap();
    let t = d.body.iter().find_map(|b| if let craft_wordmodel::Block::Table(t) = &**b { Some(t) } else { None }).expect("a table");
    let pages = |c: &craft_wordmodel::table::Cell| {
        c.blocks
            .iter()
            .filter_map(|b| if let craft_wordmodel::Block::Para(p) = &**b { Some(p) } else { None })
            .flat_map(|p| &p.objects)
            .filter(|o| matches!(o, craft_wordmodel::para::InlineObject::Field { instr, .. } if instr.trim() == "PAGE"))
            .count()
    };
    assert_eq!(pages(&t.rows[0].cells[0]), 1, "{t:?}");
    assert_eq!(pages(&t.rows[1].cells[0]), 0, "{t:?}");
}

#[test]
fn text_merged_up_follows_the_cell_edges_when_the_grid_is_coarsened() {
    // A one-twip column in the lower row is folded into the grid, which moves where its cells start; the
    // continuation still belongs to the cell above it by its own edges.
    let t = cells(
        r"{\rtf1\ansi\trowd\cellx2000\clvmgf\cellx3000\cellx4000\cellx5000 \pard\intbl One\cell Top\cell Three\cell Four\cell\row\trowd\cellx1999\cellx2000\clvmrg\cellx3000\cellx5000 \pard\intbl A\cell B\cell Below\cell Other\cell\row\pard\par}",
    );
    let owner = t[0].iter().position(|c| c.contains("Below")).expect("the text is kept");
    assert!(t[0][owner].contains("Top"), "{t:?}");
}

#[test]
fn text_merged_up_does_not_go_to_a_cell_without_width() {
    let t = cells(
        r"{\rtf1\ansi\trowd\cellx2000\cellx2000\clvmgf\cellx4000 \pard\intbl One\cell Thin\cell Top\cell\row\trowd\cellx2000\clvmrg\cellx3000\cellx4000 \pard\intbl A\cell Below\cell Other\cell\row\pard\par}",
    );
    let owner = t[0].iter().position(|c| c.contains("Below")).expect("the text is kept");
    assert!(t[0][owner].contains("Top"), "{t:?}");
}
