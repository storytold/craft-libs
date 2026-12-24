# craft-bizchart

Layout for business charts: stacked, 100% and clustered charts and waterfalls, as columns and as
bars, Mekkos, scatter and bubble charts, and line charts, with segment labels, totals and series names.

A `ChartSpec` (kind, categories × series data, label options, decorations) goes in. A display list
of rectangles, lines, markers, paths and text anchors comes out, in points, with the origin at the
top left of the chart frame. Each app draws that list with its own renderer and theme colours, so a chart
looks the same in every app that shows it. The display list also reports the plot area
(`DisplayList::plot`), the part of the frame inside the label bands, so apps can align other
objects to it.

The layout never measures or formats text itself. The app passes in a `TextMeasurer` and a
`NumberFormatter`, so labels use the app's own fonts and locale. Each chart carries its number
formats (`labels.formatAbs` for values and totals, `labels.formatPct` for shares: decimals,
magnitude, prefix and suffix, sign, negatives, separators), and `NumberFormat::apply` is a
reference formatter an app can call so every app writes a chart's numbers alike.

## What it draws

- Thirteen kinds: `stackedColumn`, `stackedBar`, `percentColumn`, `percentBar`, `clusteredColumn`,
  `clusteredBar`, `waterfallBuildUp`, `waterfallBuildDown`, `mekkoPercent`, `mekkoUnit`, `scatter`,
  `bubble` and `line`. The other kinds can be read and written, and `layout` returns
  `LayoutError::UnsupportedKind` for them.
- Of the decorations, `totalLabels`, and `connectors` on waterfalls. The others are kept in the spec
  and not drawn yet.

## Rules

- **Order.** Stacks follow the sheet: the first series is at the top of a column and at the left of
  a bar. `SegmentOrder::Reverse` is the mirror image.
- **Totals.** A total is the signed sum of its category. It sits beyond the end on its own side of
  zero, so a negative total goes below its column, or left of its bar.
- **Waterfalls.** Each column is a step that floats from the running level, or a total that stands
  on the baseline. The cells listed in `waterfall.totals` are computed from the steps. Build-up runs
  from the left and build-down from the right. A break starts the sum again from 0, and a ground
  moves its run of columns so the chosen edge sits on the baseline; grounds that can't both hold are
  reported in `DisplayList::warnings`. The steps as shown add up to the totals as shown: 100.04, 50.03
  and 99.93 into 250.0 show 100.1, 50.0 and 99.9. With `waterfall.rounding: "each"` every number is
  rounded on its own, and a total its steps miss shows both numbers. `orientation` and `flip` turn a
  waterfall into bars or mirror it, and `style.waterfall` colours rises, falls and totals.
- **Mekkos.** The columns touch and fill the plot. In `mekkoPercent` each is 100% tall and as wide as
  its total, so a segment's area shows its value. In `mekkoUnit` the heights are the values and the
  widths have a row of their own (`data.widths`, `DataTable::set_widths`), in any unit. A column
  without a width draws no segments, and `DisplayList::warnings` says so. Names wrap to their own
  column.
- **Scatter and bubble charts.** A category is a point: the first series holds the values across, the
  second the values up, and a bubble chart's third the sizes. Points can be in groups (`data.groups`,
  `DataTable::set_groups`), which share a colour and, on a scatter chart, a marker shape;
  `ChartSpec::styled_names` lists them in the order of their colours. A bubble's area follows its size,
  or its diameter with `markers.sizeBy: "diameter"`. A point with a number missing is not drawn, and
  `DisplayList::warnings` says so.
- **Axes** (`axes`, on scatter and bubble charts) end on round steps and cover the values with room for
  the markers. They need not include 0; where 0 lies inside one, a line marks it. An end or a step set
  by hand is used while it holds the values. `DisplayList::scale` and `DisplayList::x_scale` report what
  was used. An axis is named after its series until it gets a title.
- **Point names** go on their bubble when they fit on it, and otherwise beside their marker, where they
  cover no other marker or name. More than `MAX_POINT_LABELS` points show no names, with a warning.
- **Line charts.** Each series is a line with a point in the middle of each category's slot; with
  `orientation: "bars"` the lines run down the page. `series[].line` sets a line's width, whether it is
  dashed or smooth (a smooth line never leaves the values it runs between), its markers, and whether an
  empty cell is passed over or counts as 0. Each name is level with its line's last point. Points show
  their values when `labels.segments` is on, clear of the lines and markers where there is room, and
  up to `MAX_POINT_LABELS` of them. `DisplayList::lines` says which path is which series'.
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
  names when the data is replaced (on a point chart, with the group and the point). Labels inside segments are painted `Paint::TextOn(fill)`, so the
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
