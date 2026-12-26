//! Where a floating table is (`\tposx` and the words around it) is read and written back.

use super::*;
use craft_wordmodel::para::{Anchor, FloatAlign};
use craft_wordmodel::props::TableFloat;

/// Each table's place and number of rows.
fn tables(d: &Document) -> Vec<(Option<TableFloat>, usize)> {
    d.body.iter().filter_map(|b| b.as_table()).map(|t| (t.props.float, t.rows.len())).collect()
}

fn row(words: &str) -> String {
    format!(r"\trowd{words}\cellx3000\pard\intbl A\cell\row")
}

#[test]
fn a_floating_table_keeps_its_place() {
    let offsets = r"\tphpg\tpvpara\tposnegx-240\tposy600\tdfrmtxtLeft180\tdfrmtxtTop20\tdfrmtxtRight160\tdfrmtxtBottom40\tabsnoovrlp";
    let aligned = r"\tphmrg\tpvpg\tposxc\tposyout";
    let d = import(format!(r"{{\rtf1\ansi {0}{0}\pard between\par {1}\pard after\par}}", row(offsets), row(aligned)).as_bytes()).unwrap();
    let first = TableFloat {
        h_rel: Anchor::Page,
        v_rel: Anchor::Paragraph,
        x: -12.0,
        y: 30.0,
        dist: [9.0, 1.0, 8.0, 2.0],
        overlap: false,
        ..Default::default()
    };
    let second = TableFloat {
        h_rel: Anchor::Margin,
        v_rel: Anchor::Page,
        h_align: Some(FloatAlign::Center),
        v_align: Some(FloatAlign::Outside),
        overlap: true,
        ..Default::default()
    };
    let want = [(Some(first), 2), (Some(second), 1)];
    assert_eq!(tables(&d), want);
    assert_eq!(tables(&import(export(&d).as_bytes()).unwrap()), want, "after a save");
}

/// All rows of a table have the same position, so rows placed elsewhere are another table.
#[test]
fn rows_with_another_place_are_another_table() {
    let d = import(format!(r"{{\rtf1\ansi {}{}{}\pard after\par}}", row(r"\tposx200"), row(""), row("")).as_bytes()).unwrap();
    let got = tables(&d);
    assert_eq!(got.iter().map(|(f, rows)| (f.is_some(), *rows)).collect::<Vec<_>>(), [(true, 1), (false, 2)]);
}

/// Distances from the text are nothing without a position.
#[test]
fn a_distance_alone_leaves_the_table_in_line() {
    let d = import(format!(r"{{\rtf1\ansi {}\pard after\par}}", row(r"\tdfrmtxtLeft180\tabsnoovrlp")).as_bytes()).unwrap();
    assert_eq!(tables(&d), [(None, 1)]);
}
