//! Labels of several lines: `\n` splits lines, the measurer sizes the whole block, and bands,
//! fitting and placement use that block.

use std::cell::RefCell;

use crate::common::*;
use craft_bizchart::{ChartSpec, DisplayList, Kind, SeriesLabelPlacement, TextMeasurer, TextRole, layout};

/// Measures a block: the widest line's width, every line `CH_H` high. Records every text.
#[derive(Default)]
struct Block(RefCell<Vec<String>>);
impl TextMeasurer for Block {
    fn measure(&self, text: &str, _role: TextRole) -> (f64, f64) {
        self.0.borrow_mut().push(text.to_owned());
        let widest = text.split('\n').map(|l| l.chars().count()).max();
        let n = text.split('\n').count();
        (CH_W * widest.unwrap_or(0) as f64, CH_H * n as f64)
    }
}

fn run_block(s: &ChartSpec, w: f64, h: f64) -> (DisplayList, Vec<String>) {
    let m = Block::default();
    let dl = layout(s, w, h, &Fmt, &m).unwrap();
    (dl, m.0.take())
}

fn data() -> craft_bizchart::DataTable {
    table(
        &["North\nAmerica", "Europe", "Asia\nPacific\nRegion"],
        &[("Hardware\nsales", vec![Some(4.0), Some(5.0), Some(6.0)]), ("Services", vec![Some(3.0), Some(2.0), Some(4.0)])],
    )
}

#[test]
fn category_bands_take_the_tallest_and_widest_block() {
    // Columns: the category band is as tall as the tallest name, three lines.
    let s = spec(Kind::StackedColumn, data());
    let (dl, _) = run_block(&s, 400.0, 300.0);
    let p = dl.plot.unwrap();
    assert_close(p.bottom(), 300.0 - (3.0 * CH_H + 4.0), "plot bottom");
    let cats = texts(&dl, TextRole::CategoryLabel);
    assert_eq!(cats[0].text, "North\nAmerica");
    assert_eq!(cats[2].text, "Asia\nPacific\nRegion");
    assert_close(cats[0].y, p.bottom() + 4.0, "the block's top sits under the plot");

    // Bars: the band is as wide as the widest line, not the whole name.
    let s = spec(Kind::ClusteredBar, data());
    let (dl, _) = run_block(&s, 400.0, 300.0);
    assert_close(dl.plot.unwrap().x, CH_W * 7.0 + 4.0, "\"America\" and \"Pacific\"");
}

#[test]
fn series_and_total_bands_use_blocks_too() {
    // A legend left of the columns: as wide as the widest line of any series name.
    let mut s = with_totals(spec(Kind::StackedColumn, data()));
    s.labels.segments = false;
    // Totals with a unit on a second line: two lines tall.
    s.labels.format_abs.suffix = "\n(m)".into();
    let (dl, seen) = run_block(&s, 400.0, 300.0);
    let p = dl.plot.unwrap();
    assert_close(p.x, CH_W * 8.0 + 6.0, "\"Hardware\" and \"Services\"");
    assert_close(p.y, 2.0 * CH_H + 4.0, "two-line totals");
    let totals = texts(&dl, TextRole::TotalLabel);
    assert_eq!(totals[0].text, "7\n(m)");
    assert!(seen.contains(&"7\n(m)".to_owned()));

    // Bars: the legend runs along the top, as tall as the tallest name (two lines).
    let mut s = spec(Kind::StackedBar, data());
    s.labels.segments = false;
    let (dl, _) = run_block(&s, 400.0, 300.0);
    assert_close(dl.plot.unwrap().y, 2.0 * CH_H + 6.0, "two-line series names");
}

#[test]
fn a_segment_label_fits_only_if_its_whole_block_does_or_is_boxed() {
    // Values with a unit on a second line: 16 pt tall, so a segment needs 18 pt.
    let mut s = spec(Kind::StackedColumn, table(&["A"], &[("Small", vec![Some(1.0)]), ("Big", vec![Some(9.0)])]));
    s.labels.format_abs.suffix = "\nunits".into();
    // Plot 200 - 12 = 188 pt tall: the small segment is 18.8 pt, the big one 169.2 pt.
    // A label's box (series `None`) comes right before it: the labels drawn on one.
    let boxed = |dl: &DisplayList| -> Vec<String> {
        dl.prims
            .windows(2)
            .filter_map(|w| match w {
                [craft_bizchart::Prim::Rect { series: None, .. }, craft_bizchart::Prim::Text { text, .. }] => Some(text.clone()),
                _ => None,
            })
            .collect()
    };
    let (dl, _) = run_block(&s, 200.0, 200.0);
    assert_eq!(texts(&dl, TextRole::SegmentLabel).len(), 2);
    assert!(boxed(&dl).is_empty());
    // At 180 pt the small segment is 16.8 pt: its two lines no longer fit (one line would), so
    // it is kept on a box.
    let (dl, _) = run_block(&s, 200.0, 180.0);
    assert_eq!(texts(&dl, TextRole::SegmentLabel).len(), 2);
    assert_eq!(boxed(&dl), ["1\nunits"]);
    s.labels.format_abs.suffix = " units".into();
    let (dl, _) = run_block(&s, 200.0, 180.0);
    assert_eq!(texts(&dl, TextRole::SegmentLabel).len(), 2);
    assert!(boxed(&dl).is_empty());
}

#[test]
fn labels_beside_the_first_column_push_apart_by_block_height() {
    let mut s = spec(
        Kind::StackedColumn,
        table(&["A"], &[("One\nline\nmore", vec![Some(1.0)]), ("Two", vec![Some(1.0)]), ("Three\nlines", vec![Some(1.0)])]),
    );
    s.labels.segments = false;
    s.labels.series_labels = SeriesLabelPlacement::Beside;
    // Plot 60 - 12 = 48 pt tall: each segment 16 pt, but the blocks are 24, 8 and 16 pt.
    let (dl, _) = run_block(&s, 200.0, 60.0);
    let mut placed: Vec<(f64, f64)> = texts(&dl, TextRole::SeriesLabel).iter().map(|t| (t.y, CH_H * t.text.split('\n').count() as f64)).collect();
    assert_eq!(placed.len(), 3);
    placed.sort_by(|a, b| a.0.total_cmp(&b.0));
    for pair in placed.windows(2) {
        let gap = pair[1].0 - pair[0].0;
        assert!(gap + 1e-9 >= (pair[0].1 + pair[1].1) / 2.0, "blocks overlap: {placed:?}");
    }
    // All within the frame's height.
    assert!(placed[0].0 - placed[0].1 / 2.0 >= -1e-9);
    assert!(placed[2].0 + placed[2].1 / 2.0 <= 60.0 + 1e-9);
}

#[test]
fn carriage_returns_become_newlines() {
    let mut s = with_totals(spec(
        Kind::StackedColumn,
        table(&["North\r\nAmerica", "Old\rMac"], &[("A\r\nB", vec![Some(1.0), Some(2.0)]), ("C", vec![Some(1.0), Some(2.0)])]),
    ));
    s.labels.segments = false;
    s.labels.format_abs.prefix = "\r\n".into();
    let (dl, seen) = run_block(&s, 400.0, 300.0);
    assert!(seen.iter().all(|t| !t.contains('\r')), "{seen:?}");
    for p in &dl.prims {
        if let craft_bizchart::Prim::Text { text, .. } = p {
            assert!(!text.contains('\r'), "{text:?}");
        }
    }
    let cats = texts(&dl, TextRole::CategoryLabel);
    assert_eq!(cats[0].text, "North\nAmerica");
    assert_eq!(cats[1].text, "Old\nMac");
    assert_eq!(texts(&dl, TextRole::SeriesLabel)[0].text, "A\nB");
    assert_eq!(texts(&dl, TextRole::TotalLabel)[0].text, "\n2");
}
