//! A table row's own height (`\trrh`, negative for exactly) and `\trkeep` ([RTF 1.9.1] table row
//! definition) are read into the row and written back.

use super::*;
use craft_wordmodel::props::HeightRule;

/// Height, its rule and the keep flag of each row of the first table.
fn rows(d: &Document) -> Vec<(Option<f32>, HeightRule, bool)> {
    let t = d.body.iter().find_map(|b| b.as_table()).expect("a table");
    t.rows.iter().map(|r| (r.props.height, r.props.height_rule, r.props.cant_split)).collect()
}

#[test]
fn row_height_and_keep_survive_a_save() {
    let rtf = br"{\rtf1\ansi\trowd\trrh400\trkeep\cellx3000\pard\intbl A\cell\row\trowd\trrh-500\cellx3000\pard\intbl B\cell\row\trowd\cellx3000\pard\intbl C\cell\row\pard\par}";
    let d = import(rtf).unwrap();
    let read = rows(&d);
    assert!(read[0].0.is_some() && read[0].2, "{read:?}");
    assert_eq!(read[0].1, HeightRule::AtLeast);
    assert_eq!(read[1].1, HeightRule::Exact);
    assert_eq!((read[2].0, read[2].2), (None, false));
    assert_eq!(rows(&import(export(&d).as_bytes()).unwrap()), read);
}

#[test]
fn rows_that_share_one_row_definition_share_its_height_and_keep() {
    let d = import(br"{\rtf1\ansi\trowd\trrh400\trkeep\cellx3000\pard\intbl A\cell\row B\cell\row\pard\par}").unwrap();
    let read = rows(&d);
    assert_eq!(read.len(), 2, "{read:?}");
    assert_eq!(read[0], read[1], "{read:?}");
    assert!(read[1].0.is_some() && read[1].2, "{read:?}");
}
