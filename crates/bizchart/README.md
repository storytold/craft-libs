# craft-bizchart

Layout for business charts: stacked, 100% and clustered charts, as columns and as bars, with
segment labels, totals and series names.

A `ChartSpec` (kind, categories × series data, label options, decorations) goes in. A display list
of rectangles, lines, paths and text anchors comes out, in points, with the origin at the top left
of the chart frame. Each app draws that list with its own renderer and theme colours, so a chart
looks the same in every app that shows it. The display list also reports the plot area
(`DisplayList::plot`), the part of the frame inside the label bands, so apps can align other
objects to it.

The layout never measures or formats text itself. The app passes in a `TextMeasurer` and a
`NumberFormatter`, so labels use the app's own fonts and locale. Each chart carries its number
formats (`labels.formatAbs` for values and totals, `labels.formatPct` for shares: decimals,
magnitude, prefix and suffix, sign, negatives, separators), and `NumberFormat::apply` is a
reference formatter an app can call so every app writes a chart's numbers alike.

## What it draws

- Six kinds: `stackedColumn`, `stackedBar`, `percentColumn`, `percentBar`, `clusteredColumn` and
  `clusteredBar`. The other kinds can be read and written, and `layout` returns
  `LayoutError::UnsupportedKind` for them.
- Of the decorations, `totalLabels`. The others are kept in the spec and not drawn yet.

## Rules

- **Order.** Stacks follow the sheet: the first series is at the top of a column and at the left of
  a bar. `SegmentOrder::Reverse` is the mirror image.
- **Totals.** A total is the signed sum of its category. It sits beyond the end on its own side of
  zero, so a negative total goes below its column, or left of its bar.
- **Labels are never dropped or shrunk.** A segment label too big for its segment stays centred on
  it, on a box in the segment's colour. A category name wider than its slot wraps at spaces down to
  its longest word. The plot keeps at least a third of the frame. Every label stays inside the
  frame, unless it is longer than the frame. Labels that overlap another or overhang their place
  are listed in `DisplayList::crowded`, so apps can warn.
- **Lines.** A `\n` in a name, or in a number format's prefix or suffix, splits the label.
- **Shares** are rounded each on its own, as a cell showing the share would be: three equal thirds
  show 33%, 33% and 33%. With `labels.sumToTotal` a category's shares are rounded to add up to 100
  (`round_preserving_total`).
- **Colours set by hand** on a series or a single segment are stored in the spec (`style.cells`),
  so they survive every redraw. `ChartSpec::replace_data` moves them with their series and category
  names when the data is replaced. Labels inside segments are painted `Paint::TextOn(fill)`, so the
  app can pick a text colour that reads on that fill (`contrasting_text` is the rule).
- **JSON.** The spec is versioned. Keys a build does not know are kept and written back, so saving
  a chart from a newer build loses nothing.
- Every input limit is checked and reported as a `LayoutError`.

## Example

```rust
use craft_bizchart::{
    layout, ChartSpec, DataTable, Kind, Separators, Series, TextMeasurer, TextRole,
};

struct Measure;
impl TextMeasurer for Measure {
    fn measure(&self, text: &str, _role: TextRole) -> (f64, f64) {
        (6.0 * text.chars().count() as f64, 10.0)
    }
}

let data = DataTable::new(
    vec!["2025".into(), "2026".into()],
    vec![
        Series::new("North", vec![Some(4.0), Some(5.0)]),
        Series::new("South", vec![Some(2.0), None]),
    ],
);
let spec = ChartSpec::new(Kind::StackedColumn, data);
// `Separators` is the reference number formatter, here with English separators.
let list = layout(&spec, 300.0, 200.0, &Separators::default(), &Measure).unwrap();
assert!(!list.prims.is_empty());
```
