//! Chart parts (`c:chartSpace`) → [`Chart`]. The original XML is kept in `Chart.raw`.

use crate::chart::{Chart, ChartDataTable, ChartType, ErrorBars, SHARED_VALUE_AXIS, Series, Trendline, TrendlineType};
use crate::style::Fill;
use std::collections::HashMap;

use craft_xml::{El, Local, value};

use crate::read as dml;

/// Fills of chart parts never reference images we keep; read colour and pattern fills only.
fn simple_fill(sp: Option<&El>) -> Option<Fill> {
    let sp = sp?;
    for e in sp.elements() {
        match e.local() {
            "noFill" => return Some(Fill::None),
            "solidFill" => return dml::color(e).map(|color| Fill::Solid { color }),
            "gradFill" => return Some(Fill::Gradient(dml::gradient(e))),
            "pattFill" => return Some(Fill::Pattern(dml::pattern(e))),
            _ => {}
        }
    }
    None
}

fn simple_line(sp: Option<&El>) -> Option<crate::style::Line> {
    let ln = sp?.child(Local("ln"))?;
    let mut l = crate::style::Line { width: dml::pt(ln, "w"), ..Default::default() };
    l.fill = simple_fill(Some(ln));
    Some(l)
}

pub fn rich_text(t: &El) -> Option<String> {
    let tx = t.child(Local("tx"))?;
    if let Some(r) = tx.child(Local("rich")) {
        let s = r.children(Local("p")).map(|p| p.deep_text()).collect::<Vec<_>>().join("\n");
        return Some(s);
    }
    tx.find(Local("v")).map(|v| v.deep_text())
}

/// Most category/value/size slots one chart may decode across all its series and caches, so
/// sparse `ptCount`/`idx` declarations can't expand far beyond the XML they came from.
pub const MAX_CHART_POINTS: usize = 1_000_000;
/// Data slots (values and categories) the charts of one presentation may hold in all; a chart past
/// it is read as a placeholder frame. Each frame that references a chart decodes its own copy.
pub const MAX_PRESENTATION_CHART_POINTS: usize = 4_000_000;

/// Chart part bytes all chart frames of a presentation may decode, counting every attempt: a
/// chart that is rejected, or has no data slots, would otherwise be decoded again for each frame
/// that shows it.
pub const MAX_CHART_DECODE_BYTES: usize = 256 * 1024 * 1024;

/// Slots a decoded chart holds, counting the chart itself as at least one.
pub fn point_count(c: &Chart) -> usize {
    let series = |s: &crate::chart::Series| {
        let bars = s.error_bars.as_ref().map_or(0, |e| e.plus.len().saturating_add(e.minus.len()));
        s.values.len().saturating_add(s.x_values.len()).saturating_add(s.sizes.len()).saturating_add(bars)
    };
    let levels: usize = c.category_levels.iter().map(Vec::len).sum();
    1usize.saturating_add(c.categories.len()).saturating_add(levels).saturating_add(c.series.iter().map(series).fold(0, usize::saturating_add))
}

/// Most slots one cache may hold.
const MAX_CACHE_POINTS: usize = 100_000;

/// String values from `c:cat`/`c:tx` (str or num refs, caches or literals). Every slot returned
/// is taken from `budget`; once it runs out the values are cut short.
fn strings(e: &El, budget: &mut usize) -> Vec<String> {
    let cap = MAX_CACHE_POINTS.min(*budget);
    let out = strings_capped(e, cap);
    *budget = budget.saturating_sub(out.len());
    out
}

fn strings_capped(e: &El, cap: usize) -> Vec<String> {
    let cache =
        e.find(Local("strCache")).or_else(|| e.find(Local("numCache"))).or_else(|| e.find(Local("strLit"))).or_else(|| e.find(Local("numLit")));
    if let Some(c) = cache {
        let n = (c.child(Local("ptCount")).and_then(|p| p.attr_local("val").and_then(value::to_u32_lossy)).unwrap_or(0) as usize).min(cap);
        let mut out = vec![String::new(); n];
        for pt in c.children(Local("pt")).take(MAX_CACHE_POINTS) {
            let i = pt.attr_local("idx").and_then(value::to_u32_lossy).unwrap_or(0) as usize;
            if i >= cap {
                continue;
            }
            let v = pt.child(Local("v")).map(|v| v.deep_text()).unwrap_or_default();
            if i >= out.len() {
                out.resize(i + 1, String::new());
            }
            if let Some(s) = out.get_mut(i) {
                *s = v;
            }
        }
        return out;
    }
    if let Some(ml) = e.find(Local("multiLvlStrCache")) {
        // Use the innermost level.
        if let Some(l) = ml.child(Local("lvl")) {
            return l.children(Local("pt")).take(cap).map(|p| p.child(Local("v")).map(|v| v.deep_text()).unwrap_or_default()).collect();
        }
    }
    if cap > 0
        && let Some(v) = e.child(Local("v"))
    {
        return vec![v.deep_text()];
    }
    vec![]
}

fn numbers(e: &El, budget: &mut usize) -> Vec<Option<f64>> {
    strings(e, budget).into_iter().map(|s| s.trim().parse::<f64>().ok().filter(|v| v.is_finite())).collect()
}

/// Parse a chart part. Returns `None` for something that isn't a chart we can read.
pub fn read_chart_xml(bytes: &[u8]) -> Option<Chart> {
    let mut c = read_chart_model(bytes, false)?;
    c.raw = Some(String::from_utf8_lossy(bytes).into_owned());
    Some(c)
}

/// The modeled fields, without cloning the source XML into the result.
pub(super) fn read_chart_model(bytes: &[u8], legacy: bool) -> Option<Chart> {
    let mut root = crate::xmlx::parse(bytes).ok()?;
    crate::xmlx::resolve_mc(&mut root);
    if !root.is(Local("chartSpace")) {
        return None;
    }
    chart_within(&root, MAX_CHART_POINTS, legacy)
}

pub fn chart_from(root: &El) -> Option<Chart> {
    chart_within(root, MAX_CHART_POINTS, false)
}

/// [`chart_from`] decoding at most `budget` data slots in all.
fn chart_within(root: &El, mut budget: usize, legacy: bool) -> Option<Chart> {
    let ch = root.child(Local("chart"))?;
    let pa = ch.child(Local("plotArea"))?;
    let mut c = Chart { categories: vec![], series: vec![], title: None, legend: None, gridlines: false, ..Default::default() };
    c.style = root.child(Local("style")).and_then(|c| c.attr_local("val")).and_then(|v| v.parse().ok()).unwrap_or(2);
    if let Some(t) = ch.child(Local("title")) {
        c.title = Some(rich_text(t).unwrap_or_else(|| "Chart Title".into()));
    }
    if on(ch.child(Local("autoTitleDeleted"))) {
        c.title = None;
    }
    c.legend = ch.child(Local("legend")).map(|l| l.child(Local("legendPos")).and_then(|c| c.attr_local("val")).unwrap_or("r").to_string());
    c.legend_overlay = on(ch.child(Local("legend")).and_then(|l| l.child(Local("overlay"))));
    c.legend_entries = legend_entries(ch.child(Local("legend")));
    c.chart_fill = simple_fill(root.child(Local("spPr")));
    c.plot_fill = simple_fill(pa.child(Local("spPr")));

    let mut kinds: Vec<ChartType> = vec![];
    let val_axes: HashMap<_, _> = pa.children(Local("valAx")).filter_map(|a| Some((axis_id(a)?, a))).collect();
    let primary = primary_value_axis(pa, &val_axes, legacy);
    let primary_val = primary.map(|(_, id)| id);
    let mut secondary_val = None;
    let mut secondary_kind = None;
    let mut category_axis = None;
    let mut category_secondary = true;
    let mut numeric_categories = Vec::new();
    let mut numeric_format = None;
    for g in pa.elements() {
        let name = g.local();
        if !name.ends_with("Chart") {
            continue;
        }
        let Some(kind) = group_chart_type(name, g) else { continue };
        if name == "stockChart" {
            c.up_down_bars = g.child(Local("upDownBars")).is_some();
        }
        let group_labels = read_group_settings(g, &mut c);
        kinds.push(kind);
        let val_axis = group_value_axis(&val_axes, g, legacy);
        let shares_primary = !legacy
            && primary.zip(val_axis).is_some_and(|((primary_group, primary_id), id)| {
                let numeric = |group: &El| matches!(group.local(), "scatterChart" | "bubbleChart");
                numeric(primary_group) != numeric(g)
                    && val_axes
                        .get(primary_id)
                        .zip(val_axes.get(id))
                        .is_some_and(|(main, axis)| !secondary_placed(pa, axis, false) && shared_value_axis(main, axis))
            });
        let secondary = val_axis.is_some() && val_axis != primary_val && !shares_primary;
        if secondary && (secondary_val.is_none() || (!legacy && secondary_kind == Some(ChartType::Bubble) && kind != ChartType::Bubble)) {
            secondary_val = val_axis;
            secondary_kind = Some(kind);
        }
        if !legacy
            && (category_axis.is_none() || (category_secondary && !secondary))
            && let Some(axis) = category_plot_axis(pa, g)
        {
            category_axis = Some(axis);
            category_secondary = secondary;
        }
        let (categories, format) = if !legacy && matches!(kind, ChartType::Scatter | ChartType::Bubble) {
            (&mut numeric_categories, &mut numeric_format)
        } else {
            (&mut c.categories, &mut c.category_format)
        };
        for s in g.children(Local("ser")).take(1000) {
            let needs_categories = categories.is_empty();
            let ser = read_series(s, g, (kind, secondary, group_labels), categories, &mut budget);
            if needs_categories && !categories.is_empty() {
                *format = category_format(pa, &val_axes, g, s, legacy);
            }
            c.series.push(ser);
        }
    }
    // `autoTitleDeleted val="0"` without `c:title`: PowerPoint and LibreOffice draw the series name as the title of a single-series chart.
    if ch.child(Local("title")).is_none()
        && ch.child(Local("autoTitleDeleted")).and_then(|a| a.attr_local("val").and_then(value::to_bool)) == Some(false)
        && c.series.len() == 1
    {
        c.title = c.series.first().map(|s| s.name.clone()).filter(|n| !n.is_empty());
    }
    let first = *kinds.first()?;
    c.kind = if kinds.iter().any(|k| *k != first) || (!legacy && c.series.iter().any(|s| s.secondary_axis)) { ChartType::Combo } else { first };
    if kinds.iter().all(|kind| matches!(kind, ChartType::Scatter | ChartType::Bubble)) && !legacy {
        c.categories = numeric_categories;
        c.category_format = numeric_format;
    }
    if c.kind != ChartType::Combo {
        for s in &mut c.series {
            s.kind = None;
            s.secondary_axis = false;
        }
    }
    c.lang = root.child(Local("lang")).and_then(|c| c.attr_local("val")).map(str::to_string);
    // A bare `<c:date1904/>` means true, as in the schema's default.
    c.date_1904 = root.child(Local("date1904")).is_some_and(|d| d.attr_local("val").and_then(value::to_bool).unwrap_or(true));
    c.pivot_source = root.path(&[Local("pivotSource"), Local("name")]).map(|n| n.deep_text().trim().to_string()).filter(|n| !n.is_empty());
    c.data_table = pa.child(Local("dTable")).map(|t| {
        let flag = |name: &str| t.child(Local(name)).is_some_and(|e| e.attr_local("val").and_then(value::to_bool).unwrap_or(true));
        ChartDataTable {
            show_keys: flag("showKeys"),
            horizontal_border: flag("showHorzBorder"),
            vertical_border: flag("showVertBorder"),
            outline: flag("showOutline"),
        }
    });
    // Keep the X bounds of the retained numeric plot. When several groups share
    // a chart type, take the primary group's bounds regardless of XML order.
    let numeric_kind = if kinds.iter().all(|&kind| kind == ChartType::Bubble) { "bubbleChart" } else { "scatterChart" };
    let numeric_plot = primary.map(|(group, _)| group).filter(|group| group.is(Local(numeric_kind))).or_else(|| pa.child(Local(numeric_kind)));
    if !legacy && let Some(ax) = numeric_plot.and_then(|g| group_x_axis(&val_axes, g)) {
        let scaling = ax.child(Local("scaling"));
        c.x_min = scaling.and_then(|s| axis_number(s, "min"));
        c.x_max = scaling.and_then(|s| axis_number(s, "max"));
    }
    if legacy {
        for s in &mut c.series {
            s.scatter_lines = false;
            if s.marker.as_deref() == Some("none") {
                s.marker = None;
            }
        }
    }
    let category_axis =
        category_axis.filter(|_| c.kind == ChartType::Combo && kinds.iter().any(|k| matches!(k, ChartType::Scatter | ChartType::Bubble)));
    let (val_ax, cat_ax) = read_axes(&mut c, pa, primary_val, secondary_val, category_axis, legacy);
    read_text_styles(&mut c, root, ch, val_ax, cat_ax);
    Some(c)
}

fn group_axis_ids(g: &El) -> impl Iterator<Item = &str> {
    g.children(Local("axId")).filter_map(|a| a.attr_local("val"))
}

/// Prefer the vertical value axis. When a numeric plot stores both axes at the
/// same edge, the references are in X, Y order.
fn group_value_axis<'a>(val_axes: &HashMap<&str, &El>, g: &'a El, legacy: bool) -> Option<&'a str> {
    let mut axes = group_axis_ids(g).filter_map(|id| Some((id, *val_axes.get(id)?)));
    let first = axes.next()?;
    let vertical = |axis| matches!(axis_position(axis), Some("l" | "r"));
    if legacy {
        return Some(if vertical(first.1) { first.0 } else { axes.find(|(_, a)| vertical(a)).unwrap_or(first).0 });
    }
    let Some(second) = axes.next() else { return Some(first.0) };
    match (vertical(first.1), vertical(second.1)) {
        (true, false) => Some(first.0),
        (false, true) => Some(second.0),
        _ if matches!(g.local(), "scatterChart" | "bubbleChart") => Some(second.0),
        _ => Some(first.0),
    }
}

fn group_x_axis<'a>(val_axes: &HashMap<&str, &'a El>, g: &El) -> Option<&'a El> {
    let y = group_value_axis(val_axes, g, false)?;
    group_axis_ids(g).filter(|id| *id != y).find_map(|id| val_axes.get(id).copied())
}

fn axis_id(a: &El) -> Option<&str> {
    a.child(Local("axId"))?.attr_local("val")
}

fn axis_position(a: &El) -> Option<&str> {
    a.child(Local("axPos"))?.attr_local("val")
}

fn crosses_reversed_category(pa: &El, a: &El) -> bool {
    let cross_id = a.child(Local("crossAx")).and_then(|c| c.attr_local("val"));
    cross_id.is_some()
        && pa.elements().any(|cat| {
            matches!(cat.local(), "catAx" | "dateAx")
                && axis_id(cat) == cross_id
                && cat.path(&[Local("scaling"), Local("orientation")]).and_then(|o| o.attr_local("val")) == Some("maxMin")
        })
}

fn secondary_placed(pa: &El, a: &El, legacy: bool) -> bool {
    // A maximum crossing places a value axis at the normal edge when the category axis is reversed.
    matches!(axis_position(a), Some("r" | "t"))
        || (a.child(Local("crosses")).and_then(|c| c.attr_local("val")) == Some("max") && (legacy || !crosses_reversed_category(pa, a)))
}

fn axis_number(a: &El, key: &str) -> Option<f64> {
    a.child(Local(key))?.attr_local("val")?.parse::<f64>().ok().filter(|v| v.is_finite())
}

fn shared_value_axis(a: &El, b: &El) -> bool {
    // Distinct axis references can represent one scale when the writer links the pairs.
    // Honor that link while the scale and its display settings still agree.
    let links_to = |from: &El, to: &El| {
        let target = from.child(Local("extLst")).and_then(|list| {
            list.children(Local("ext"))
                .find(|ext| ext.attr_local("uri") == Some(SHARED_VALUE_AXIS))
                .and_then(|ext| ext.child(Local("sharedValueAxis")))
                .and_then(|axis| axis.attr_local("val"))
        });
        target.is_some() && target == axis_id(to)
    };
    let scaling = |axis: &El, name| axis.child(Local("scaling")).and_then(|scale| axis_number(scale, name));
    // Imported horizontal overlays may put both Y axes at the bottom. Matching
    // fixed endpoints there distinguish a shared scale from two automatic axes.
    let matching_horizontal_range = axis_position(a) == Some("b")
        && axis_position(b) == Some("b")
        && ["min", "max"].into_iter().all(|name| scaling(a, name).is_some() && scaling(a, name) == scaling(b, name));
    let orientation = |axis: &El| axis.path(&[Local("scaling"), Local("orientation")]).and_then(|o| o.attr_local("val")) == Some("maxMin");
    (links_to(a, b) || links_to(b, a) || matching_horizontal_range)
        && ["min", "max", "logBase"].into_iter().all(|name| scaling(a, name) == scaling(b, name))
        && orientation(a) == orientation(b)
        && ["majorUnit", "numFmt", "title", "delete", "tickLblPos", "majorGridlines", "minorGridlines"]
            .into_iter()
            .all(|name| a.child(Local(name)) == b.child(Local(name)))
}

/// The primary value axis is the one on the left (bottom for bar charts); the secondary one
/// sits on the right or top, or crosses the category axis at its maximum.
fn primary_value_axis<'a>(pa: &'a El, val_axes: &HashMap<&str, &El>, legacy: bool) -> Option<(&'a El, &'a str)> {
    let has_scatter = pa.child(Local("scatterChart")).is_some();
    let used: Vec<_> = pa
        .elements()
        .filter(|g| g.local().ends_with("Chart") && (legacy || !has_scatter || g.local() != "bubbleChart"))
        .filter_map(|g| Some((g, group_value_axis(val_axes, g, legacy)?)))
        .collect();
    let primary_axes = || used.iter().filter(|(_, id)| val_axes.get(id).is_some_and(|a| !secondary_placed(pa, a, legacy)));
    // A reversed horizontal bar plot defines the main scale of a range chart.
    // The scatter overlay's left axis can also look primary by placement alone.
    if !legacy
        && has_scatter
        && let Some(plot) = primary_axes().find(|(g, id)| {
            matches!(g.local(), "barChart" | "bar3DChart")
                && g.child(Local("barDir")).and_then(|d| d.attr_local("val")) == Some("bar")
                && val_axes.get(id).is_some_and(|axis| crosses_reversed_category(pa, axis))
        })
    {
        return Some(*plot);
    }
    primary_axes().next().or(used.first()).copied()
}

/// The chart type of a plot group (`name` is its element name), or `None` for an unknown group.
fn group_chart_type(name: &str, g: &El) -> Option<ChartType> {
    let grouping = g.child(Local("grouping")).and_then(|c| c.attr_local("val")).unwrap_or("clustered");
    Some(match name {
        "barChart" | "bar3DChart" => {
            let bar = g.child(Local("barDir")).and_then(|c| c.attr_local("val")) == Some("bar");
            match (bar, grouping) {
                (false, "stacked") => ChartType::StackedColumn,
                (false, "percentStacked") => ChartType::PercentColumn,
                (false, _) => ChartType::Column,
                (true, "stacked") => ChartType::StackedBar,
                (true, "percentStacked") => ChartType::PercentBar,
                (true, _) => ChartType::Bar,
            }
        }
        "lineChart" | "line3DChart" => {
            let markers = g.child(Local("marker")).and_then(|c| c.attr_local("val")).is_some_and(|v| v == "1" || v == "true")
                && g.children(Local("ser")).all(|s| s.path(&[Local("marker"), Local("symbol")]).and_then(|m| m.attr_local("val")) != Some("none"));
            match grouping {
                "stacked" | "percentStacked" => ChartType::StackedLine,
                _ if markers => ChartType::LineMarkers,
                _ => ChartType::Line,
            }
        }
        "areaChart" | "area3DChart" => {
            if matches!(grouping, "stacked" | "percentStacked") {
                ChartType::StackedArea
            } else {
                ChartType::Area
            }
        }
        "pieChart" | "pie3DChart" | "ofPieChart" => ChartType::Pie,
        "doughnutChart" => ChartType::Doughnut,
        "scatterChart" => ChartType::Scatter,
        "bubbleChart" => ChartType::Bubble,
        "radarChart" => {
            if g.child(Local("radarStyle")).and_then(|c| c.attr_local("val")) == Some("filled") {
                ChartType::FilledRadar
            } else {
                ChartType::Radar
            }
        }
        "stockChart" => ChartType::Stock,
        "surfaceChart" | "surface3DChart" => ChartType::Surface,
        _ => return None,
    })
}

/// Chart-wide settings a plot group carries (vary colours, gap, overlap, hole, data labels).
/// Returns the group's own data-label setting.
fn read_group_settings(g: &El, c: &mut Chart) -> Option<bool> {
    // A missing <c:varyColors> means "vary by point" (the schema default is true), as PowerPoint draws it.
    c.vary_colors = g.child(Local("varyColors")).and_then(|c| c.attr_local("val")).is_none_or(|v| v == "1" || v == "true");
    // A bar group without c:gapWidth / c:overlap takes the schema's defaults (150 %, 0 %),
    // not the 219 % / -27 % PowerPoint writes into its new charts.
    let bar_group = g.is(Local("barChart")) || g.is(Local("bar3DChart"));
    if let Some(v) = g.child(Local("gapWidth")).and_then(|c| c.attr_local("val")).and_then(|v| v.parse::<f64>().ok()) {
        c.gap_width = (v / 100.0).clamp(0.0, 5.0);
    } else if bar_group {
        c.gap_width = 1.5;
    }
    if let Some(v) = g.child(Local("overlap")).and_then(|c| c.attr_local("val")).and_then(|v| v.parse::<f64>().ok()) {
        c.overlap = (v / 100.0).clamp(-1.0, 1.0);
    } else if bar_group {
        c.overlap = 0.0;
    }
    if let Some(v) = g.child(Local("holeSize")).and_then(|c| c.attr_local("val")).and_then(|v| v.parse::<f64>().ok()) {
        c.hole_size = (v / 100.0).clamp(0.0, 0.9);
    }
    if let Some(v) = g.child(Local("firstSliceAng")).and_then(|c| c.attr_local("val")).and_then(|v| v.trim().parse::<u16>().ok()) {
        c.first_slice_angle = v % 360;
    }
    // `<c:showVal/>` without a val attribute means true, as in the schema's default.
    // The setting belongs to this plot group: a group that asks for no labels keeps them
    // off, even when another group of a combo chart asks for them (#868).
    let group_labels = g.path(&[Local("dLbls"), Local("showVal")]).map(|v| v.attr_local("val").and_then(value::to_bool).unwrap_or(true));
    if group_labels == Some(true) {
        c.data_labels = true;
    }
    group_labels
}

/// Data labels' number format: the series' labels', the group's, else the source data's.
fn label_number_format(s: &El, g: &El) -> Option<String> {
    let label_fmt = |d: Option<&El>| {
        d.and_then(|d| d.child(Local("numFmt")))
            .filter(|n| n.attr_local("sourceLinked") != Some("1"))
            .and_then(|n| n.attr_local("formatCode"))
            .map(str::to_string)
    };
    let source = s
        .child(Local("val"))
        .or_else(|| s.child(Local("yVal")))
        .and_then(|v| v.find(Local("numCache")))
        .and_then(|c| c.child(Local("formatCode")))
        .map(|f| f.deep_text());
    label_fmt(s.child(Local("dLbls"))).or_else(|| label_fmt(g.child(Local("dLbls")))).or(source).filter(|f| !f.is_empty())
}

/// Error bars on the values: a scatter chart's y bars, any other chart's only ones.
fn read_error_bars(s: &El, kind: ChartType, budget: &mut usize) -> Option<ErrorBars> {
    let e = s.children(Local("errBars")).find(|e| {
        e.child(Local("errDir")).and_then(|c| c.attr_local("val")).is_none_or(|d| d == "y" || !matches!(kind, ChartType::Scatter | ChartType::Bubble))
    })?;
    let d = ErrorBars::default();
    Some(ErrorBars {
        bar_type: e.child(Local("errBarType")).and_then(|c| c.attr_local("val")).unwrap_or("both").to_string(),
        val_type: e.child(Local("errValType")).and_then(|c| c.attr_local("val")).unwrap_or("fixedVal").to_string(),
        value: e
            .child(Local("val"))
            .and_then(|c| c.attr_local("val"))
            .and_then(|v| v.parse().ok())
            .filter(|v: &f64| v.is_finite())
            .unwrap_or(d.value),
        plus: e.child(Local("plus")).map(|p| numbers(p, budget)).unwrap_or_default(),
        minus: e.child(Local("minus")).map(|p| numbers(p, budget)).unwrap_or_default(),
        end_cap: !on(e.child(Local("noEndCap"))),
    })
}

/// One `c:ser` of group `g`. `group` is (chart type, on the secondary axis, the group's data-label
/// setting); the first series with categories sets `categories`.
fn read_series(s: &El, g: &El, group: (ChartType, bool, Option<bool>), categories: &mut Vec<String>, budget: &mut usize) -> Series {
    let (kind, secondary, group_labels) = group;
    let sp = s.child(Local("spPr"));
    let line = simple_line(sp);
    // A series stroke overrides the scatter group style (MS-OI29500, ST_ScatterStyle).
    let scatter_lines = kind == ChartType::Scatter
        && super::scatter_line_override(line.as_ref()).unwrap_or_else(|| {
            g.child(Local("scatterStyle"))
                .and_then(|style| style.attr_local("val"))
                .is_some_and(|style| matches!(style, "line" | "lineMarker" | "smooth" | "smoothMarker"))
        });
    let mut ser = Series {
        name: s.child(Local("tx")).map(|t| strings(t, budget)).and_then(|v| v.into_iter().next()).unwrap_or_default(),
        fill: simple_fill(sp),
        line,
        smooth: on(s.child(Local("smooth"))),
        marker: s.path(&[Local("marker"), Local("symbol")]).and_then(|m| m.attr_local("val")).map(String::from),
        scatter_lines,
        kind: Some(kind),
        secondary_axis: secondary,
        ..Default::default()
    };
    // `<c:showVal/>` without a val attribute means true, as in the schema's default.
    if let Some(d) =
        s.child(Local("dLbls")).and_then(|d| d.child(Local("showVal"))).map(|v| v.attr_local("val").and_then(value::to_bool).unwrap_or(true))
    {
        ser.data_labels = Some(d);
    } else if let Some(false) = group_labels {
        // The group asks for no labels and the series does not say otherwise.
        ser.data_labels = Some(false);
    }
    for t in s.children(Local("trendline")).take(16) {
        if let Some(t) = trendline(t) {
            ser.trendlines.push(t);
        }
    }
    ser.number_format = label_number_format(s, g);
    for dp in s.children(Local("dPt")) {
        if let (Some(i), Some(f)) =
            (dp.child(Local("idx")).and_then(|i| i.attr_local("val").and_then(value::to_u32_lossy)), simple_fill(dp.child(Local("spPr"))))
        {
            ser.point_fills.push((i as usize, f));
        }
    }
    if let Some(cat) = s.child(Local("cat")).or_else(|| s.child(Local("xVal"))) {
        let cats = strings(cat, budget);
        if matches!(kind, ChartType::Scatter | ChartType::Bubble) {
            ser.x_values = cats.iter().map(|v| v.trim().parse::<f64>().ok()).collect();
        }
        if categories.is_empty() {
            *categories = cats;
        }
    }
    if let Some(v) = s.child(Local("val")).or_else(|| s.child(Local("yVal"))) {
        ser.values = numbers(v, budget);
    }
    ser.error_bars = read_error_bars(s, kind, budget);
    if let Some(b) = s.child(Local("bubbleSize")) {
        ser.sizes = numbers(b, budget);
    }
    let f = |e: Option<&El>| data_ref(e?);
    ser.refs = crate::chart::SeriesRefs {
        name: f(s.child(Local("tx"))),
        categories: f(s.child(Local("cat")).or_else(|| s.child(Local("xVal")))),
        values: f(s.child(Local("val")).or_else(|| s.child(Local("yVal")))),
        sizes: f(s.child(Local("bubbleSize"))),
    };
    ser
}

/// The formula of a data source (`c:numRef`, `c:strRef` or `c:multiLvlStrRef`), if it has one.
fn data_ref(e: &El) -> Option<String> {
    let r = e.elements().find(|r| matches!(r.local(), "numRef" | "strRef" | "multiLvlStrRef"))?;
    let f = r.child(Local("f"))?.text();
    let f = f.trim();
    // Formulas are short; a huge one is not kept.
    (!f.is_empty() && f.len() <= 8192).then(|| f.to_string())
}

/// Axis scaling, titles, number formats and visibility. Returns the primary value axis and the
/// category axis.
fn read_axes<'a>(
    c: &mut Chart,
    pa: &'a El,
    primary_val: Option<&str>,
    secondary_val: Option<&str>,
    category_axis: Option<&'a El>,
    legacy: bool,
) -> (Option<&'a El>, Option<&'a El>) {
    let vertical = |a: &&El| matches!(a.child(Local("axPos")).and_then(|c| c.attr_local("val")), Some("l" | "r"));
    let by_id =
        |id: Option<&str>| pa.children(Local("valAx")).find(|a| id.is_some() && a.child(Local("axId")).and_then(|c| c.attr_local("val")) == id);
    let val_ax = by_id(primary_val).or_else(|| pa.children(Local("valAx")).find(vertical)).or_else(|| pa.children(Local("valAx")).last());
    let log_base = |sc: &El| axis_number(sc, "logBase").filter(|base| *base >= 2.0);
    // An axis' number format: its own unless linked to the source (`sourceLinked="1"`, or no
    // c:numFmt at all), in which case the data's format of the first series plotted on it.
    let source_format = |ax: &El| {
        let id = ax.child(Local("axId")).and_then(|c| c.attr_local("val"));
        pa.elements()
            .filter(|g| g.children(Local("axId")).any(|a| a.attr_local("val") == id))
            .flat_map(|g| g.children(Local("ser")))
            .find_map(|s| {
                s.child(Local("val"))
                    .or_else(|| s.child(Local("yVal")))
                    .and_then(|v| v.find(Local("numCache")))
                    .and_then(|c| c.child(Local("formatCode")))
                    .map(|f| f.deep_text())
            })
            .filter(|f| !f.is_empty() && f != "General")
    };
    let format_code = |a: &El| match a.child(Local("numFmt")) {
        Some(n) if n.attr_local("sourceLinked") != Some("1") => n.attr_local("formatCode").map(str::to_string),
        n => source_format(a).or_else(|| n.and_then(|n| n.attr_local("formatCode")).map(str::to_string)),
    };
    // `c:delete` removes the axis; `c:tickLblPos val="none"` keeps it but hides its labels.
    // Either way it shows no labels (`deleted`), and only the first is the axis deleted.
    let axis_deleted = |a: &El| on(a.child(Local("delete")));
    let deleted = |a: &El| axis_deleted(a) || a.child(Local("tickLblPos")).and_then(|c| c.attr_local("val")) == Some("none");
    // A gridline whose `c:spPr/a:ln` has `a:noFill` is not drawn, though the element is there.
    let grid = |a: &El, k: &str| {
        a.child(Local(k))
            .is_some_and(|g| g.child(Local("spPr")).and_then(|p| p.child(Local("ln"))).is_none_or(|l| l.child(Local("noFill")).is_none()))
    };
    if c.kind == ChartType::Combo && c.series.iter().any(|s| s.secondary_axis) {
        let primary_id = val_ax.and_then(|a| a.child(Local("axId")).and_then(|c| c.attr_local("val")));
        let secondary = if legacy {
            pa.children(Local("valAx")).find(|a| a.child(Local("axId")).and_then(|c| c.attr_local("val")) != primary_id && vertical(a))
        } else {
            by_id(secondary_val)
        };
        if let Some(a) = secondary {
            let sc = a.child(Local("scaling"));
            c.y2_min = sc.and_then(|s| axis_number(s, "min"));
            c.y2_max = sc.and_then(|s| axis_number(s, "max"));
            c.y2_major = axis_number(a, "majorUnit");
            if !legacy {
                c.y2_log_base = sc.and_then(log_base);
                c.y2_title = axis_title(a);
            }
            c.y2_format = format_code(a);
            c.y2_hidden = deleted(a);
        }
    }
    // The category axis is the one the primary value axis crosses: a combo chart's secondary
    // pair has a category axis of its own (often deleted), which may come first.
    let cross = val_ax.and_then(|v| v.child(Local("crossAx")).and_then(|c| c.attr_local("val")));
    let is_cat = |a: &&El| matches!(a.local(), "catAx" | "dateAx") || (a.is(Local("valAx")) && !vertical(a));
    let cat_ax = category_axis
        .or_else(|| cross.and_then(|id| pa.elements().filter(is_cat).find(|a| axis_id(a) == Some(id))))
        .or_else(|| pa.child(Local("catAx")))
        .or_else(|| pa.child(Local("dateAx")))
        .or_else(|| pa.children(Local("valAx")).find(|a| !vertical(a)));
    if let Some(v) = val_ax {
        c.gridlines = grid(v, "majorGridlines");
        c.minor_gridlines = grid(v, "minorGridlines");
        let sc = v.child(Local("scaling"));
        c.y_min =
            sc.and_then(|s| s.child(Local("min")).and_then(|c| c.attr_local("val"))).and_then(|v| v.parse().ok()).filter(|v: &f64| v.is_finite());
        c.y_max =
            sc.and_then(|s| s.child(Local("max")).and_then(|c| c.attr_local("val"))).and_then(|v| v.parse().ok()).filter(|v: &f64| v.is_finite());
        c.axis_titles.1 = axis_title(v);
        c.y_major = axis_number(v, "majorUnit");
        c.y_log_base = sc.and_then(log_base);
        c.y_format = format_code(v);
        c.y_hidden = deleted(v);
        c.y_deleted = axis_deleted(v);
    }
    if let Some(a) = cat_ax {
        c.cat_hidden = deleted(a);
        c.cat_deleted = axis_deleted(a);
        c.cat_reversed =
            a.child(Local("scaling")).and_then(|s| s.child(Local("orientation")).and_then(|c| c.attr_local("val"))).is_some_and(|o| o == "maxMin");
        c.axis_titles.0 = axis_title(a);
    }
    (val_ax, cat_ax)
}

fn axis_title(axis: &El) -> Option<String> {
    axis.child(Local("title")).map(|t| rich_text(t).unwrap_or_else(|| "Axis Title".into()))
}

fn category_plot_axis<'a>(pa: &'a El, group: &El) -> Option<&'a El> {
    pa.elements()
        .filter(|axis| matches!(axis.local(), "catAx" | "dateAx"))
        .find(|axis| axis_id(axis).is_some_and(|id| group.children(Local("axId")).any(|reference| reference.attr_local("val") == Some(id))))
}

/// The number format of the category labels, for categories that are numbers or dates: the category
/// axis' own format, unless it is linked to the source (`sourceLinked`, or no `c:numFmt`), in which
/// case the format code of the category cells. `None` when the categories are text (their cached
/// strings show as they are) or the file gives only General.
fn category_format(pa: &El, val_axes: &HashMap<&str, &El>, group: &El, series: &El, legacy: bool) -> Option<String> {
    // Called only when the budgeted series read first supplies categories. Never rescan caches
    // or take a format from a skipped series or another plot group's axis.
    let cat = series.child(Local("cat")).or_else(|| series.child(Local("xVal")))?;
    let cat_ax = category_plot_axis(pa, group).or_else(|| {
        if legacy {
            pa.children(Local("valAx"))
                .find(|axis| matches!(axis_position(axis), Some("b" | "t")) && axis_id(axis).is_some_and(|id| group_axis_ids(group).any(|a| a == id)))
        } else {
            group_x_axis(val_axes, group)
        }
    });
    if cat.find(Local("strCache")).or_else(|| cat.find(Local("strLit"))).is_some() {
        return None;
    }
    let cache = cat.find(Local("numCache")).or_else(|| cat.find(Local("numLit")))?;
    let source = cache.child(Local("formatCode")).map(|f| f.deep_text()).filter(|f| !f.is_empty() && f != "General");
    let numfmt = cat_ax.and_then(|a| a.child(Local("numFmt")));
    let own = numfmt.and_then(|n| n.attr_local("formatCode")).filter(|f| !f.is_empty()).map(str::to_string);
    match numfmt {
        // An explicit format wins, "General" included (serial numbers, not dates).
        Some(n) if n.attr_local("sourceLinked").and_then(value::to_bool) != Some(true) => own.or(source),
        _ => source.or(own.filter(|f| f != "General")),
    }
}

/// Text sizes and colours as the file sets them.
fn read_text_styles(c: &mut Chart, root: &El, ch: &El, val_ax: Option<&El>, cat_ax: Option<&El>) {
    // Text sizes as the file sets them (PowerPoint draws chart text at these sizes, not scaled to
    // the chart): the axes' and legend's, else the whole chart's; the title's own.
    let chart_size = text_size(root.child(Local("txPr")));
    c.text_size = [val_ax, cat_ax, ch.child(Local("legend"))].into_iter().flatten().find_map(|e| text_size(e.child(Local("txPr")))).or(chart_size);
    // Text colour likewise: the axes' and legend's, else the whole chart's.
    c.text_color = [val_ax, cat_ax, ch.child(Local("legend")), Some(root)].into_iter().flatten().find_map(|e| text_color(e.child(Local("txPr"))));
    c.title_size = ch
        .child(Local("title"))
        .and_then(|t| text_size(t.child(Local("tx")).and_then(|x| x.child(Local("rich")))).or_else(|| text_size(t.child(Local("txPr")))));
}

/// A `CT_Boolean` element: on when it is there, with `val` true or no `val` (the schema's
/// default is true); off when it is missing or its `val` is false.
fn on(e: Option<&El>) -> bool {
    e.is_some_and(|e| e.attr_local("val").and_then(value::to_bool).unwrap_or(true))
}

fn trend_num(e: &El, k: &str) -> Option<f64> {
    e.child(Local(k)).and_then(|c| c.attr_local("val")).and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite() && v.abs() <= 1.0e12)
}

fn trend_name(s: &str) -> Option<String> {
    let cleaned: String =
        s.chars().filter(|c| matches!(c, '\t' | '\n' | '\r') || (*c >= ' ' && *c != '\u{FFFE}' && *c != '\u{FFFF}')).take(255).collect();
    let cleaned = cleaned.trim();
    if cleaned.is_empty() { None } else { Some(cleaned.to_string()) }
}

/// One `c:trendline`. Unknown types are skipped.
fn trendline(e: &El) -> Option<Trendline> {
    let kind = TrendlineType::from_xml(e.child(Local("trendlineType")).and_then(|c| c.attr_local("val"))?)?;
    Some(Trendline {
        kind,
        name: e.child(Local("name")).map(|n| n.deep_text()).as_deref().and_then(trend_name),
        order: if kind == TrendlineType::Poly {
            e.child(Local("order")).and_then(|o| o.attr_local("val").and_then(value::to_u32_lossy)).map(|v| v.clamp(2, 6))
        } else {
            None
        },
        period: if kind == TrendlineType::MovingAvg {
            e.child(Local("period")).and_then(|o| o.attr_local("val").and_then(value::to_u32_lossy)).map(|v| v.clamp(2, 255))
        } else {
            None
        },
        forward: trend_num(e, "forward"),
        backward: trend_num(e, "backward"),
        intercept: trend_num(e, "intercept"),
        disp_eq: on(e.child(Local("dispEq"))),
        disp_r_sqr: on(e.child(Local("dispRSqr"))),
    })
}

/// The colour of the first `a:defRPr` or `a:rPr` with a solid fill under `e`.
fn text_color(e: Option<&El>) -> Option<crate::style::ColorRef> {
    fn rec(e: &El, depth: usize) -> Option<crate::style::ColorRef> {
        if depth > 8 {
            return None;
        }
        for c in e.elements() {
            if (c.is(Local("defRPr")) || c.is(Local("rPr")))
                && let Some(Fill::Solid { color }) = simple_fill(Some(c))
            {
                return Some(color);
            }
            if let Some(v) = rec(c, depth + 1) {
                return Some(v);
            }
        }
        None
    }
    rec(e?, 0)
}

/// Legend entries read from one chart; a legend lists at most one per series or category.
const MAX_LEGEND_ENTRIES: usize = 1024;

/// The legend's entries it leaves out (`c:legendEntry/c:delete`) or that have text of their own
/// (`c:legendEntry/c:txPr`), over the legend's.
fn legend_entries(legend: Option<&El>) -> Vec<crate::chart::LegendEntry> {
    legend
        .into_iter()
        .flat_map(|l| l.children(Local("legendEntry")))
        .take(MAX_LEGEND_ENTRIES)
        .filter_map(|e| {
            let idx = e.child(Local("idx")).and_then(|i| i.attr_local("val")).and_then(|v| v.parse().ok())?;
            // `c:delete` and `c:txPr` are a choice: a deleted entry has no text to set. A bare
            // `c:delete` deletes (CT_Boolean's `val` defaults to true).
            if e.child(Local("delete")).is_some_and(|d| d.attr_local("val").and_then(value::to_bool).unwrap_or(true)) {
                return Some(crate::chart::LegendEntry { idx, deleted: true, ..Default::default() });
            }
            // The paragraph's own run properties first, then the list style's defaults
            // (`a:lstStyle` comes before `a:p`, and is the less specific of the two).
            let tx = e.child(Local("txPr"));
            let para = tx.and_then(|t| t.child(Local("p")));
            let entry = crate::chart::LegendEntry {
                idx,
                deleted: false,
                size: text_size(para).or_else(|| text_size(tx)),
                bold: text_bold(para).or_else(|| text_bold(tx)),
                color: text_color(para).or_else(|| text_color(tx)),
            };
            (entry.size.is_some() || entry.bold.is_some() || entry.color.is_some()).then_some(entry)
        })
        .collect()
}

/// The weight (`b`) of the first `a:defRPr` or `a:rPr` that sets one under `e`.
fn text_bold(e: Option<&El>) -> Option<bool> {
    fn rec(e: &El, depth: usize) -> Option<bool> {
        if depth > 8 {
            return None;
        }
        for c in e.elements() {
            if (c.is(Local("defRPr")) || c.is(Local("rPr")))
                && let Some(b) = c.attr_local("b").and_then(value::to_bool)
            {
                return Some(b);
            }
            if let Some(v) = rec(c, depth + 1) {
                return Some(v);
            }
        }
        None
    }
    rec(e?, 0)
}

/// The size in points of the first `a:defRPr` or `a:rPr` with one under `e` (`sz` in hundredths).
fn text_size(e: Option<&El>) -> Option<f64> {
    fn rec(e: &El, depth: usize) -> Option<f64> {
        if depth > 8 {
            return None;
        }
        for c in e.elements() {
            if (c.is(Local("defRPr")) || c.is(Local("rPr")))
                && let Some(v) = c.attr_local("sz").and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite() && *v > 0.0)
            {
                return Some((v / 100.0).clamp(1.0, 400.0));
            }
            if let Some(v) = rec(c, depth + 1) {
                return Some(v);
            }
        }
        None
    }
    rec(e?, 0)
}

#[cfg(test)]
mod tests {
    // Original XML generated here from ECMA-376 chart elements; no user-deck content.
    const REVERSED_BAR_SCATTER: &[u8] = br#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart><c:plotArea>
          <c:barChart><c:barDir val="bar"/><c:grouping val="stacked"/>
            <c:ser><c:idx val="0"/><c:val><c:numLit><c:ptCount val="1"/><c:pt idx="0"><c:v>300</c:v></c:pt></c:numLit></c:val></c:ser>
            <c:axId val="10"/><c:axId val="20"/>
          </c:barChart>
          <c:scatterChart><c:scatterStyle val="lineMarker"/>
            <c:ser><c:idx val="1"/><c:marker><c:symbol val="none"/></c:marker>
              <c:xVal><c:numLit><c:ptCount val="2"/><c:pt idx="0"><c:v>350</c:v></c:pt><c:pt idx="1"><c:v>350</c:v></c:pt></c:numLit></c:xVal>
              <c:yVal><c:numLit><c:ptCount val="2"/><c:pt idx="0"><c:v>0</c:v></c:pt><c:pt idx="1"><c:v>1</c:v></c:pt></c:numLit></c:yVal>
            </c:ser><c:axId val="30"/><c:axId val="40"/>
          </c:scatterChart>
          <c:valAx><c:axId val="30"/><c:scaling><c:min val="100"/><c:max val="700"/></c:scaling><c:axPos val="b"/><c:crossAx val="40"/></c:valAx>
          <c:valAx><c:axId val="40"/><c:scaling><c:min val="0"/><c:max val="1"/></c:scaling><c:axPos val="l"/><c:crossAx val="30"/></c:valAx>
          <c:valAx><c:axId val="20"/><c:scaling><c:max val="700"/><c:min val="100"/></c:scaling><c:axPos val="b"/><c:crossAx val="10"/><c:crosses val="max"/></c:valAx>
          <c:catAx><c:axId val="10"/><c:scaling><c:orientation val="maxMin"/></c:scaling><c:axPos val="r"/><c:crossAx val="20"/></c:catAx>
        </c:plotArea></c:chart></c:chartSpace>"#;

    fn scatter_first(xml: &str) -> String {
        let start = xml.find("<c:barChart>").unwrap();
        let middle = xml.find("<c:scatterChart>").unwrap();
        let end = xml.find("</c:scatterChart>").unwrap() + "</c:scatterChart>".len();
        format!("{}{}{}{}", &xml[..start], &xml[middle..end], &xml[start..middle], &xml[end..])
    }

    #[test]
    fn reversed_horizontal_bars_keep_their_axis_with_a_scatter_overlay() {
        let xml = std::str::from_utf8(REVERSED_BAR_SCATTER).unwrap();
        let scatter_first = scatter_first(xml);
        for xml in [xml, scatter_first.as_str()] {
            let c = super::read_chart_xml(xml.as_bytes()).expect("generated chart");
            assert_eq!(c.kind, ChartType::Combo);
            let bars = c.series.iter().find(|s| s.kind == Some(ChartType::StackedBar)).unwrap();
            let scatter = c.series.iter().find(|s| s.kind == Some(ChartType::Scatter)).unwrap();
            assert!(!bars.secondary_axis, "bars use the primary value scale");
            assert!(scatter.secondary_axis, "scatter y values use a separate scale");
            assert!(c.y_min.is_some_and(|min| min > c.y2_max.unwrap_or_default()));
            assert!(c.x_max.is_some_and(|max| max > scatter.x_values[0].unwrap_or_default()));
            assert!(scatter.scatter_lines);
            assert_eq!(scatter.marker.as_deref(), Some("none"));
        }
    }

    #[test]
    fn horizontal_bars_and_scatter_share_y_when_both_y_axes_are_at_the_bottom() {
        // The horizontal range fixture with both value axes on the bottom edge.
        let xml = scatter_first(std::str::from_utf8(REVERSED_BAR_SCATTER).unwrap())
            .replace(r#"<c:orientation val="maxMin"/>"#, "")
            .replace(r#"<c:crosses val="max"/>"#, "")
            .replace(r#"<c:axPos val="l"/>"#, r#"<c:axPos val="b"/>"#)
            .replace(r#"<c:max val="700"/><c:min val="100"/>"#, r#"<c:max val="1"/><c:min val="0"/>"#);
        let mut chart = read_chart_xml(xml.as_bytes()).unwrap();
        chart.title = Some("Revised range".into());
        let (xml, kept) = crate::chart::write::chart_xml(&chart);
        assert!(!kept);
        for chart in [chart, read_chart_xml(&xml).unwrap()] {
            assert!(chart.series.iter().all(|s| !s.secondary_axis));
            assert!(chart.y_max.unwrap() < chart.x_min.unwrap());
        }
    }

    #[test]
    fn a_bubble_plot_before_a_scatter_overlay_does_not_supply_its_bounds() {
        let xml = std::str::from_utf8(REVERSED_BAR_SCATTER).unwrap();
        let bubble = r#"<c:bubbleChart><c:ser><c:idx val="2"/><c:order val="2"/></c:ser><c:axId val="50"/><c:axId val="60"/></c:bubbleChart>
          <c:valAx><c:axId val="50"/><c:scaling><c:max val="10"/><c:min val="0"/></c:scaling><c:axPos val="b"/><c:crossAx val="60"/></c:valAx>
          <c:valAx><c:axId val="60"/><c:axPos val="r"/><c:crossAx val="50"/></c:valAx>"#;
        let source = read_chart_xml(REVERSED_BAR_SCATTER).unwrap();
        let mut combo = read_chart_xml(xml.replace("<c:barChart>", &format!("{bubble}<c:barChart>")).as_bytes()).unwrap();
        combo.title = Some("Edited chart".into());
        let (xml, kept) = crate::chart::write::chart_xml(&combo);
        assert!(!kept);
        let rebuilt = read_chart_xml(&xml).unwrap();
        for chart in [combo, rebuilt] {
            assert_eq!((chart.x_min, chart.x_max), (source.x_min, source.x_max));
            assert_eq!((chart.y2_min, chart.y2_max), (source.y2_min, source.y2_max));
        }
    }

    fn legacy_reversed_bar_scatter() -> serde_json::Value {
        legacy_range_chart(std::str::from_utf8(REVERSED_BAR_SCATTER).unwrap())
    }

    fn legacy_range_chart(xml: &str) -> serde_json::Value {
        let mut legacy = read_chart_model(xml.as_bytes(), true).unwrap();
        assert!(legacy.series[0].secondary_axis);
        legacy.raw = Some(xml.to_owned());
        let mut stored = serde_json::to_value(legacy).unwrap();
        stored.as_object_mut().unwrap().remove("xMin");
        stored.as_object_mut().unwrap().remove("xMax");
        for series in stored["series"].as_array_mut().unwrap() {
            series.as_object_mut().unwrap().remove("scatterLines");
        }
        stored
    }

    #[test]
    fn unchanged_legacy_reversed_bar_scatter_keeps_its_original_xml() {
        let restored: Chart = serde_json::from_value(legacy_reversed_bar_scatter()).unwrap();
        let (xml, kept) = crate::chart::write::chart_xml(&restored);
        assert!(kept, "rebuilding the unedited chart would discard unmodelled XML");
        let back = read_chart_xml(&xml).unwrap();
        assert!(!back.series[0].secondary_axis);
        assert!(back.series[1].scatter_lines);
        assert_eq!(back.series[1].marker.as_deref(), Some("none"));
    }

    #[test]
    fn edited_legacy_range_chart_keeps_its_scatter_overlay_when_rebuilt() {
        let source = read_chart_xml(REVERSED_BAR_SCATTER).unwrap();
        let mut stored = legacy_reversed_bar_scatter();
        let title = "Revised forecast";
        let new_max = source.y2_max.unwrap() * 2.0;
        assert!(new_max < source.y_min.unwrap());
        stored["title"] = serde_json::json!(title);
        stored["yMax"] = serde_json::json!(new_max);
        stored["yMin"] = serde_json::json!(0.1);
        stored["yLogBase"] = serde_json::json!(10.0);
        let restored: Chart = serde_json::from_value(stored).unwrap();
        let (xml, kept) = crate::chart::write::chart_xml(&restored);
        assert!(!kept, "the stored edits require a rebuild");

        for chart in [restored, read_chart_xml(&xml).unwrap()] {
            assert_eq!(chart.title.as_deref(), Some(title));
            assert_eq!((chart.y_min, chart.y_max), (source.y_min, source.y_max));
            assert_eq!((chart.y2_min, chart.y2_max), (Some(0.1), Some(new_max)));
            assert_eq!((chart.y_log_base, chart.y2_log_base), (source.y_log_base, Some(10.0)));
            assert_eq!((chart.x_min, chart.x_max), (source.x_min, source.x_max));
            assert!(chart.cat_reversed);
            let bars = chart.series.iter().find(|s| s.kind == Some(ChartType::StackedBar)).unwrap();
            let scatter = chart.series.iter().find(|s| s.kind == Some(ChartType::Scatter)).unwrap();
            assert!(!bars.secondary_axis);
            assert!(scatter.secondary_axis);
            assert_eq!(scatter.x_values, source.series[1].x_values);
            assert!(scatter.scatter_lines);
            assert_eq!(scatter.marker.as_deref(), Some("none"));
        }
    }

    #[test]
    fn edited_legacy_scatter_assignment_follows_the_bar_scale() {
        let mut stored = legacy_reversed_bar_scatter();
        stored["series"][1]["secondaryAxis"] = serde_json::json!(true);
        let restored: Chart = serde_json::from_value(stored).unwrap();
        let (xml, kept) = crate::chart::write::chart_xml(&restored);
        assert!(!kept);
        let rebuilt = read_chart_xml(&xml).unwrap();
        for chart in [restored, rebuilt] {
            let scatter = chart.series.iter().find(|s| s.kind == Some(ChartType::Scatter)).unwrap();
            assert!(!scatter.secondary_axis, "the edited scatter series targets the bar scale");
        }
    }

    #[test]
    fn edited_legacy_y_title_follows_its_axis() {
        let title = |label| format!(r#"<c:title><c:tx><c:rich><a:p><a:r><a:t>{label}</a:t></a:r></a:p></c:rich></c:tx></c:title>"#);
        let xml = std::str::from_utf8(REVERSED_BAR_SCATTER)
            .unwrap()
            .replace("<c:chartSpace ", r#"<c:chartSpace xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" "#)
            .replace(r#"<c:crossAx val="30"/>"#, &format!(r#"{}<c:crossAx val="30"/>"#, title("Reference")))
            .replace(r#"<c:crossAx val="10"/>"#, &format!(r#"{}<c:crossAx val="10"/>"#, title("Revenue")));
        let mut stored = legacy_range_chart(&xml);
        stored["axisTitles"][1] = serde_json::json!("Reference scale");
        let restored: Chart = serde_json::from_value(stored).unwrap();
        let (xml, kept) = crate::chart::write::chart_xml(&restored);
        assert!(!kept);
        for chart in [restored, read_chart_xml(&xml).unwrap()] {
            assert_eq!(chart.axis_titles.1.as_deref(), Some("Revenue"));
            assert_eq!(chart.y2_title.as_deref(), Some("Reference scale"));
        }
    }

    #[test]
    fn legacy_scatter_bounds_keep_explicit_edits_and_recover_compatible_bounds() {
        let source = read_chart_xml(REVERSED_BAR_SCATTER).unwrap();
        let original_min = source.x_min.unwrap();
        let original_max = source.x_max.unwrap();
        let outside_max = original_max + 1.0;
        let outside_min = original_min - 1.0;
        let inside = (original_min + original_max) / 2.0;
        for (field, edit, expected) in [
            ("xMin", Some(outside_max), (Some(outside_max), None)),
            ("xMax", Some(outside_min), (None, Some(outside_min))),
            ("xMin", Some(inside), (Some(inside), Some(original_max))),
            ("xMax", None, (Some(original_min), None)),
        ] {
            let mut stored = legacy_reversed_bar_scatter();
            stored[field] = serde_json::json!(edit);
            let restored: Chart = serde_json::from_value(stored).unwrap();
            let (xml, kept) = crate::chart::write::chart_xml(&restored);
            assert!(!kept);
            for chart in [restored, read_chart_xml(&xml).unwrap()] {
                assert_eq!((chart.x_min, chart.x_max), expected);
                assert_eq!((chart.y_min, chart.y_max), (source.y_min, source.y_max));
                assert_eq!((chart.y2_min, chart.y2_max), (source.y2_min, source.y2_max));
                assert!(chart.series.iter().map(|s| s.secondary_axis).eq(source.series.iter().map(|s| s.secondary_axis)));
            }
        }
    }

    use super::*;

    #[test]
    fn scatter_series_with_no_line_fill_keeps_only_its_markers() {
        // Original minimal chart with both series sharing the same line-and-marker style.
        let xml = br#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
          <c:chart><c:plotArea><c:scatterChart><c:scatterStyle val="lineMarker"/>
            <c:ser><c:idx val="0"/><c:spPr><a:ln><a:noFill/></a:ln></c:spPr><c:marker><c:symbol val="circle"/></c:marker></c:ser>
            <c:ser><c:idx val="1"/><c:marker><c:symbol val="circle"/></c:marker></c:ser>
          </c:scatterChart></c:plotArea></c:chart>
        </c:chartSpace>"#;
        let chart = read_chart_xml(xml).expect("scatter chart");
        assert!(!chart.series[0].scatter_lines);
        assert_eq!(chart.series[0].marker.as_deref(), Some("circle"));
        assert!(chart.series[1].scatter_lines);
    }

    #[test]
    fn point_count_charges_every_retained_vector() {
        let mut c = Chart { categories: vec!["a".into()], category_levels: vec![vec!["x".into(); 2], vec!["y".into(); 3]], ..Default::default() };
        let mut s = crate::chart::Series { values: vec![Some(1.0); 4], x_values: vec![None; 5], sizes: vec![None; 6], ..Default::default() };
        s.error_bars = Some(crate::chart::ErrorBars { plus: vec![None; 7], minus: vec![None; 8], ..Default::default() });
        c.series = vec![s];
        assert_eq!(point_count(&c), 1 + 1 + 5 + 4 + 5 + 6 + 15);
    }

    #[test]
    fn sparse_caches_share_one_chart_wide_budget() {
        // Every series declares 100000 points but writes one: without a chart-wide budget each
        // would expand to the full count.
        let ser = |n: usize| {
            format!(
                r#"<c:ser><c:idx val="{n}"/><c:val><c:numRef><c:numCache><c:ptCount val="100000"/><c:pt idx="0"><c:v>{n}</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser>"#
            )
        };
        let sers: String = (0..5).map(ser).collect();
        let xml = format!(
            r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart><c:plotArea><c:barChart><c:barDir val="col"/>{sers}</c:barChart></c:plotArea></c:chart></c:chartSpace>"#
        );
        let doc = crate::xmlx::parse(xml.as_bytes()).unwrap();
        let c = chart_within(&doc, 250_000, false).unwrap();
        let total: usize = c.series.iter().map(|s| s.values.len()).sum();
        assert!(total <= 250_000, "{total}");
        assert_eq!(c.series.len(), 5);
        assert_eq!(c.series[0].values.len(), 100_000);
        assert_eq!(c.series[0].values[0], Some(0.0));
        assert!(c.series[4].values.is_empty(), "the budget ran out before the last series");
        // A small chart is untouched by the default budget.
        let c = chart_from(&doc).unwrap();
        assert!(c.series.iter().all(|s| s.values.len() == 100_000));
    }

    #[test]
    fn minor_gridlines_are_read_and_written_back() {
        let mut c = Chart::sample(ChartType::Line);
        c.minor_gridlines = true;
        let back = read_chart_xml(&crate::chart::write::chart_xml(&c).0).unwrap();
        assert!(back.gridlines && back.minor_gridlines);
        c.minor_gridlines = false;
        assert!(!read_chart_xml(&crate::chart::write::chart_xml(&c).0).unwrap().minor_gridlines);
    }

    #[test]
    fn series_pattern_fills_are_read_and_written_back() {
        // A pattern-filled series and an empty one with an outline, as PowerPoint writes them.
        let xml = br#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><c:chart><c:plotArea><c:barChart><c:barDir val="col"/><c:ser><c:idx val="0"/><c:spPr><a:pattFill prst="openDmnd"><a:fgClr><a:schemeClr val="accent4"/></a:fgClr><a:bgClr><a:schemeClr val="bg1"/></a:bgClr></a:pattFill></c:spPr><c:val><c:numLit><c:ptCount val="1"/><c:pt idx="0"><c:v>5</c:v></c:pt></c:numLit></c:val></c:ser><c:ser><c:idx val="1"/><c:spPr><a:noFill/><a:ln w="19050"><a:solidFill><a:schemeClr val="accent4"/></a:solidFill></a:ln></c:spPr><c:val><c:numLit><c:ptCount val="1"/><c:pt idx="0"><c:v>3</c:v></c:pt></c:numLit></c:val></c:ser></c:barChart></c:plotArea></c:chart></c:chartSpace>"#;
        let c = read_chart_xml(xml).unwrap();
        let accent4 = crate::style::ColorRef::scheme(crate::color::SchemeSlot::Accent4);
        let pattern = crate::style::PatternFill {
            preset: "openDmnd".into(),
            fg: accent4.clone(),
            bg: crate::style::ColorRef::scheme(crate::color::SchemeSlot::Bg1),
        };
        assert_eq!(c.series[0].fill, Some(Fill::Pattern(pattern.clone())));
        assert_eq!(c.series[1].fill, Some(Fill::None));
        assert_eq!(c.series[1].line.as_ref().and_then(|l| l.fill.clone()), Some(Fill::solid(accent4)));
        // Written out from the model (an edited chart), the pattern survives.
        let mut edited = c.clone();
        edited.raw = None;
        edited.title = Some("Edited".into());
        let back = read_chart_xml(&crate::chart::write::chart_xml(&edited).0).unwrap();
        assert_eq!(back.series[0].fill, Some(Fill::Pattern(pattern)));
        assert_eq!(back.series[1].fill, Some(Fill::None));
    }

    #[test]
    fn log_base_is_read() {
        let xml = br#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart><c:plotArea><c:lineChart><c:axId val="1"/><c:axId val="2"/></c:lineChart><c:catAx><c:axId val="1"/></c:catAx><c:valAx><c:axId val="2"/><c:scaling><c:logBase val="10"/><c:orientation val="minMax"/></c:scaling></c:valAx></c:plotArea></c:chart></c:chartSpace>"#;
        assert_eq!(read_chart_xml(xml).unwrap().y_log_base, Some(10.0));
    }

    #[test]
    fn error_bars_are_read() {
        let xml = br#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart><c:plotArea><c:barChart><c:barDir val="col"/><c:ser><c:idx val="0"/><c:errBars><c:errBarType val="plus"/><c:errValType val="percentage"/><c:noEndCap val="1"/><c:val val="20"/></c:errBars><c:val><c:numLit><c:ptCount val="1"/><c:pt idx="0"><c:v>5</c:v></c:pt></c:numLit></c:val></c:ser></c:barChart></c:plotArea></c:chart></c:chartSpace>"#;
        let c = read_chart_xml(xml).unwrap();
        let e = c.series[0].error_bars.clone().unwrap();
        assert_eq!((e.bar_type.as_str(), e.val_type.as_str(), e.value, e.end_cap), ("plus", "percentage", 20.0, false));
    }

    #[test]
    fn legend_position_and_overlay_are_read() {
        let legend = r#"<c:legend><c:legendPos val="r"/><c:overlay val="1"/></c:legend>"#;
        let xml = format!(
            r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart><c:plotArea><c:barChart><c:barDir val="col"/></c:barChart></c:plotArea>{legend}</c:chart></c:chartSpace>"#
        );
        let c = read_chart_xml(xml.as_bytes()).unwrap();
        assert_eq!(c.legend.as_deref(), Some("r"));
        assert!(c.legend_overlay);
        let xml = br#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart><c:plotArea><c:barChart><c:barDir val="col"/></c:barChart></c:plotArea><c:legend/></c:chart></c:chartSpace>"#;
        let c = read_chart_xml(xml).unwrap();
        assert_eq!(c.legend.as_deref(), Some("r"));
        assert!(!c.legend_overlay);
    }

    #[test]
    fn combo_chart_with_a_secondary_axis() {
        // Columns on axes 1/2, a line on axes 3/4 whose value axis is on the right.
        let xml = br##"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><c:lang val="ru-RU"/><c:chart><c:plotArea>
<c:barChart><c:barDir val="col"/><c:grouping val="clustered"/><c:ser><c:idx val="0"/><c:tx><c:v>Spend</c:v></c:tx><c:cat><c:strLit><c:ptCount val="2"/><c:pt idx="0"><c:v>W1</c:v></c:pt><c:pt idx="1"><c:v>W2</c:v></c:pt></c:strLit></c:cat><c:val><c:numLit><c:ptCount val="2"/><c:pt idx="0"><c:v>200000</c:v></c:pt><c:pt idx="1"><c:v>310000</c:v></c:pt></c:numLit></c:val></c:ser><c:axId val="1"/><c:axId val="2"/></c:barChart>
<c:lineChart><c:grouping val="standard"/><c:ser><c:idx val="1"/><c:tx><c:v>Clicks</c:v></c:tx><c:spPr><a:ln w="28575"><a:solidFill><a:srgbClr val="00B050"/></a:solidFill></a:ln></c:spPr><c:val><c:numLit><c:ptCount val="2"/><c:pt idx="0"><c:v>6000</c:v></c:pt><c:pt idx="1"><c:v>7400</c:v></c:pt></c:numLit></c:val></c:ser><c:marker val="1"/><c:axId val="3"/><c:axId val="4"/></c:lineChart>
<c:catAx><c:axId val="1"/><c:axPos val="b"/><c:crossAx val="2"/></c:catAx><c:valAx><c:axId val="2"/><c:axPos val="l"/><c:numFmt formatCode="#,##0" sourceLinked="1"/><c:crossAx val="1"/><c:majorUnit val="100000"/></c:valAx>
<c:valAx><c:axId val="4"/><c:scaling><c:max val="8000"/></c:scaling><c:axPos val="r"/><c:numFmt formatCode="0.0" sourceLinked="0"/><c:crossAx val="3"/></c:valAx><c:catAx><c:axId val="3"/><c:delete val="1"/><c:axPos val="b"/><c:crossAx val="4"/></c:catAx>
</c:plotArea></c:chart></c:chartSpace>"##;
        let c = read_chart_xml(xml).unwrap();
        assert_eq!(c.kind, ChartType::Combo);
        assert_eq!(c.series.len(), 2);
        assert!(!c.series[0].secondary_axis);
        assert!(c.series[1].secondary_axis);
        assert_eq!(c.series[1].kind, Some(ChartType::LineMarkers));
        assert!(c.series[1].line.as_ref().is_some_and(|l| l.width.is_some_and(|w| (w - 2.25).abs() < 0.01)));
        // Each value axis' number format, bounds and unit; the chart's language.
        assert_eq!(c.y_format.as_deref(), Some("#,##0"));
        assert_eq!((c.y_major, c.y2_max, c.y2_format.as_deref()), (Some(100000.0), Some(8000.0), Some("0.0")));
        assert_eq!(c.lang.as_deref(), Some("ru-RU"));
        // Group order doesn't decide: columns on the right-hand axis are the secondary series even
        // when their group comes first, and the line on the left is primary.
        let swapped = String::from_utf8_lossy(xml)
            .replace(
                "<c:axPos val=\"l\"/><c:numFmt formatCode=\"#,##0\"",
                "<c:axPos val=\"r\"/><c:crosses val=\"max\"/><c:numFmt formatCode=\"#,##0\"",
            )
            .replace("<c:axPos val=\"r\"/><c:numFmt formatCode=\"0.0\"", "<c:axPos val=\"l\"/><c:numFmt formatCode=\"0.0\"");
        let c2 = read_chart_xml(swapped.as_bytes()).unwrap();
        assert!(c2.series[0].secondary_axis && !c2.series[1].secondary_axis);
        assert_eq!((c2.y_format.as_deref(), c2.y2_format.as_deref()), (Some("0.0"), Some("#,##0")));
        // A chart of one type on one axis has no secondary series.
        let single = String::from_utf8_lossy(xml)
            .replace("<c:axId val=\"3\"/><c:axId val=\"4\"/></c:lineChart>", "<c:axId val=\"1\"/><c:axId val=\"2\"/></c:lineChart>");
        let c = read_chart_xml(single.as_bytes()).unwrap();
        assert!(c.series.iter().all(|s| !s.secondary_axis));
    }

    #[test]
    fn linked_axis_formats_come_from_the_data() {
        // No c:numFmt on the value axis, or a source-linked one: the series' own format.
        let xml = |ax_fmt: &str| {
            format!(
                r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><c:chart><c:plotArea><c:barChart><c:barDir val="col"/><c:ser><c:idx val="0"/><c:val><c:numRef><c:numCache><c:formatCode>#,##0</c:formatCode><c:ptCount val="1"/><c:pt idx="0"><c:v>1200</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser><c:axId val="1"/><c:axId val="2"/></c:barChart><c:catAx><c:axId val="1"/></c:catAx><c:valAx><c:axId val="2"/>{ax_fmt}<c:axPos val="l"/></c:valAx></c:plotArea></c:chart></c:chartSpace>"#
            )
        };
        let fmt = |x: &str| read_chart_xml(xml(x).as_bytes()).unwrap().y_format;
        assert_eq!(fmt("").as_deref(), Some("#,##0"));
        assert_eq!(fmt(r#"<c:numFmt formatCode="General" sourceLinked="1"/>"#).as_deref(), Some("#,##0"));
        assert_eq!(fmt(r#"<c:numFmt formatCode="0.0" sourceLinked="0"/>"#).as_deref(), Some("0.0"));
    }

    #[test]
    fn text_colour_is_read_from_the_axes() {
        // LibreOffice's templates set light axis text for dark slides on the axes' c:txPr.
        let xml = r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><c:chart><c:plotArea><c:barChart><c:barDir val="col"/><c:ser><c:idx val="0"/><c:val><c:numRef><c:numCache><c:ptCount val="1"/><c:pt idx="0"><c:v>1</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser><c:axId val="1"/><c:axId val="2"/></c:barChart><c:catAx><c:axId val="1"/><c:txPr><a:bodyPr/><a:p><a:pPr><a:defRPr sz="1000"><a:solidFill><a:srgbClr val="FFFFFF"/></a:solidFill></a:defRPr></a:pPr></a:p></c:txPr></c:catAx><c:valAx><c:axId val="2"/></c:valAx></c:plotArea></c:chart></c:chartSpace>"#;
        let c = read_chart_xml(xml.as_bytes()).unwrap();
        assert_eq!(c.text_color, Some(crate::style::ColorRef::rgb(crate::color::Rgba::rgb(255, 255, 255))));
        assert!(!c.cat_reversed);
        let rev = read_chart_xml(
            xml.replace("<c:catAx><c:axId val=\"1\"/>", "<c:catAx><c:axId val=\"1\"/><c:scaling><c:orientation val=\"maxMin\"/></c:scaling>")
                .as_bytes(),
        )
        .unwrap();
        assert!(rev.cat_reversed, "maxMin reverses the category axis");
        // No c:gapWidth / c:overlap: the schema's 150 % and 0 %.
        assert_eq!((c.gap_width, c.overlap), (1.5, 0.0));
    }

    #[test]
    fn text_sizes_are_read_from_the_file() {
        // PowerPoint's new charts set the axes' and legend's text to 11.97 pt and the title's to
        // 18.62 pt; a chart that only sets its overall text size uses it everywhere.
        let ns =
            r#"xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main""#;
        let tx = |sz: u32| format!(r#"<c:txPr><a:bodyPr/><a:p><a:pPr><a:defRPr sz="{sz}"/></a:pPr></a:p></c:txPr>"#);
        let xml = format!(
            r#"<c:chartSpace {ns}><c:chart><c:title><c:tx><c:rich><a:bodyPr/><a:p><a:pPr><a:defRPr sz="1862"/></a:pPr><a:r><a:t>T</a:t></a:r></a:p></c:rich></c:tx></c:title><c:plotArea><c:barChart><c:barDir val="col"/><c:axId val="1"/><c:axId val="2"/></c:barChart><c:catAx><c:axId val="1"/>{}</c:catAx><c:valAx><c:axId val="2"/>{}</c:valAx></c:plotArea></c:chart></c:chartSpace>"#,
            tx(1197),
            tx(1197)
        );
        let c = read_chart_xml(xml.as_bytes()).unwrap();
        assert_eq!((c.text_size, c.title_size), (Some(11.97), Some(18.62)));
        let xml = format!(
            r#"<c:chartSpace {ns}><c:chart><c:plotArea><c:barChart><c:barDir val="col"/></c:barChart></c:plotArea></c:chart>{}</c:chartSpace>"#,
            tx(1400)
        );
        let c = read_chart_xml(xml.as_bytes()).unwrap();
        assert_eq!((c.text_size, c.title_size), (Some(14.0), None));
        let xml = format!(
            r#"<c:chartSpace {ns}><c:chart><c:plotArea><c:barChart><c:barDir val="col"/></c:barChart></c:plotArea></c:chart></c:chartSpace>"#
        );
        assert_eq!(read_chart_xml(xml.as_bytes()).unwrap().text_size, None, "no sizes: the renderer picks one");
    }

    #[test]
    fn hidden_labels_and_unfilled_gridlines_are_read() {
        let xml = |ax: &str| {
            format!(
                r#"<c:chartSpace xmlns:c="{NS_C}" xmlns:a="{NS_A}"><c:chart><c:plotArea><c:barChart><c:barDir val="col"/><c:axId val="1"/><c:axId val="2"/></c:barChart><c:catAx><c:axId val="1"/></c:catAx><c:valAx><c:axId val="2"/>{ax}</c:valAx></c:plotArea></c:chart></c:chartSpace>"#
            )
        };
        let no_fill = r#"<c:spPr><a:ln w="9525"><a:noFill/></a:ln></c:spPr>"#;
        let c = read_chart_xml(xml(r#"<c:majorGridlines/><c:minorGridlines/><c:tickLblPos val="nextTo"/>"#).as_bytes()).unwrap();
        assert!(c.gridlines && c.minor_gridlines && !c.y_hidden);
        let c = read_chart_xml(
            xml(&format!(
                r#"<c:majorGridlines>{no_fill}</c:majorGridlines><c:minorGridlines>{no_fill}</c:minorGridlines><c:tickLblPos val="none"/>"#
            ))
            .as_bytes(),
        )
        .unwrap();
        assert!(!c.gridlines && !c.minor_gridlines && c.y_hidden);
    }

    #[test]
    fn trendlines_are_read() {
        let xml = br#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart><c:plotArea><c:lineChart><c:grouping val="standard"/><c:ser><c:idx val="0"/><c:tx><c:v>Spend</c:v></c:tx>
<c:trendline><c:name>Fit &amp; forecast</c:name><c:trendlineType val="linear"/><c:forward val="1"/><c:backward val="0.5"/><c:intercept val="0"/><c:dispRSqr val="1"/><c:dispEq val="1"/></c:trendline>
<c:trendline><c:trendlineType val="poly"/><c:order val="9"/></c:trendline>
<c:trendline><c:trendlineType val="movingAvg"/><c:period val="3"/></c:trendline>
<c:trendline><c:trendlineType val="notAType"/></c:trendline>
<c:val><c:numLit><c:ptCount val="1"/><c:pt idx="0"><c:v>1</c:v></c:pt></c:numLit></c:val></c:ser></c:lineChart></c:plotArea></c:chart></c:chartSpace>"#;
        let c = read_chart_xml(xml).unwrap();
        let t = &c.series[0].trendlines;
        assert_eq!(t.len(), 3);
        assert_eq!(t[0].name.as_deref(), Some("Fit & forecast"));
        assert_eq!(t[0].kind, TrendlineType::Linear);
        assert_eq!((t[0].forward, t[0].backward, t[0].intercept), (Some(1.0), Some(0.5), Some(0.0)));
        assert!(t[0].disp_eq && t[0].disp_r_sqr);
        assert_eq!((t[1].kind, t[1].order), (TrendlineType::Poly, Some(6)));
        assert_eq!((t[2].kind, t[2].period), (TrendlineType::MovingAvg, Some(3)));
    }

    /// A `CT_Boolean` element with no `val` is on, as `val="1"` is: the schema's default is
    /// true (#3828).
    #[test]
    fn a_bare_boolean_element_reads_as_true() {
        // Every flag element below gets the same `val` (or none).
        let xml = |v: &str| {
            format!(
                r#"<c:chartSpace xmlns:c="{NS_C}" xmlns:a="{NS_A}"><c:chart><c:title><c:tx><c:rich><a:p><a:r><a:t>Mine</a:t></a:r></a:p></c:rich></c:tx></c:title><c:autoTitleDeleted{v}/><c:plotArea><c:lineChart><c:grouping val="standard"/><c:ser><c:idx val="0"/><c:trendline><c:trendlineType val="linear"/><c:dispRSqr{v}/><c:dispEq{v}/></c:trendline><c:errBars><c:errBarType val="plus"/><c:errValType val="percentage"/><c:noEndCap{v}/><c:val val="20"/></c:errBars><c:val><c:numLit><c:ptCount val="2"/><c:pt idx="0"><c:v>1</c:v></c:pt><c:pt idx="1"><c:v>2</c:v></c:pt></c:numLit></c:val><c:smooth{v}/></c:ser><c:axId val="1"/><c:axId val="2"/></c:lineChart><c:catAx><c:axId val="1"/><c:crossAx val="2"/></c:catAx><c:valAx><c:axId val="2"/><c:delete{v}/><c:crossAx val="1"/></c:valAx></c:plotArea><c:legend><c:legendPos val="r"/><c:overlay{v}/></c:legend></c:chart></c:chartSpace>"#
            )
        };
        // The part's own XML, kept for an unedited save, differs; nothing read from it may.
        let read = |v: &str| Chart { raw: None, ..read_chart_xml(xml(v).as_bytes()).unwrap() };
        let flags = |c: &Chart| {
            let s = &c.series[0];
            let e = s.error_bars.as_ref().unwrap();
            let t = &s.trendlines[0];
            [c.title.is_none(), c.legend_overlay, s.smooth, !e.end_cap, t.disp_eq, t.disp_r_sqr, c.y_hidden]
        };
        assert_eq!(flags(&read(r#" val="1""#)), [true; 7], "val=\"1\" turns each on");
        assert_eq!(flags(&read(r#" val="0""#)), [false; 7], "val=\"0\" turns each off");
        assert_eq!(read(""), read(r#" val="1""#), "a bare element reads as val=\"1\"");
    }

    const NS_C: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";
    const NS_A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";

    fn chart(auto_deleted: &str, title: &str, series: usize) -> Chart {
        let val = r#"<c:val><c:numLit><c:ptCount val="1"/><c:pt idx="0"><c:v>1</c:v></c:pt></c:numLit></c:val>"#;
        let ser: String = (0..series).map(|i| format!(r#"<c:ser><c:idx val="{i}"/><c:tx><c:v>S{i}</c:v></c:tx>{val}</c:ser>"#)).collect();
        let plot = format!(r#"<c:plotArea><c:barChart><c:barDir val="col"/>{ser}</c:barChart></c:plotArea>"#);
        let xml = format!(r#"<c:chartSpace xmlns:c="{NS_C}" xmlns:a="{NS_A}"><c:chart>{title}{auto_deleted}{plot}</c:chart></c:chartSpace>"#);
        read_chart_xml(xml.as_bytes()).unwrap()
    }

    #[test]
    fn single_series_gets_automatic_title() {
        assert_eq!(chart(r#"<c:autoTitleDeleted val="0"/>"#, "", 1).title.as_deref(), Some("S0"));
    }

    #[test]
    fn no_automatic_title_when_deleted_or_multi_series() {
        assert_eq!(chart(r#"<c:autoTitleDeleted val="1"/>"#, "", 1).title, None);
        assert_eq!(chart("", "", 1).title, None);
        assert_eq!(chart(r#"<c:autoTitleDeleted val="0"/>"#, "", 2).title, None);
    }

    #[test]
    fn explicit_title_wins() {
        let t = "<c:title><c:tx><c:rich><a:p><a:r><a:t>Mine</a:t></a:r></a:p></c:rich></c:tx></c:title>";
        assert_eq!(chart(r#"<c:autoTitleDeleted val="0"/>"#, t, 1).title.as_deref(), Some("Mine"));
    }

    const NS_CHART: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";

    fn vary_xml(vary: &str) -> String {
        let ser = r#"<c:ser><c:idx val="0"/><c:order val="0"/></c:ser>"#;
        let bar = format!(r#"<c:barChart><c:barDir val="col"/><c:grouping val="clustered"/>{vary}{ser}</c:barChart>"#);
        format!(r#"<c:chartSpace xmlns:c="{NS_CHART}"><c:chart><c:plotArea>{bar}</c:plotArea></c:chart></c:chartSpace>"#)
    }

    #[test]
    fn missing_vary_colors_means_vary_by_point() {
        assert!(read_chart_xml(vary_xml("").as_bytes()).is_some_and(|c| c.vary_colors));
    }

    #[test]
    fn explicit_vary_colors_is_respected() {
        assert!(read_chart_xml(vary_xml(r#"<c:varyColors val="0"/>"#).as_bytes()).is_some_and(|c| !c.vary_colors));
        assert!(read_chart_xml(vary_xml(r#"<c:varyColors val="1"/>"#).as_bytes()).is_some_and(|c| c.vary_colors));
    }
    /// A line chart over `cat` (a `c:cat` body) with the category axis element `ax` (a `c:dateAx`
    /// or `c:catAx` body) and `extra` after `c:chart`'s siblings (`c:date1904`).
    fn category_chart(cat: &str, ax: &str, extra: &str) -> Chart {
        let xml = format!(
            r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">{extra}<c:chart><c:plotArea><c:lineChart><c:ser><c:idx val="0"/><c:cat>{cat}</c:cat><c:val><c:numRef><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val="2"/><c:pt idx="0"><c:v>1</c:v></c:pt><c:pt idx="1"><c:v>2</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser><c:axId val="1"/><c:axId val="2"/></c:lineChart>{ax}<c:valAx><c:axId val="2"/><c:axPos val="l"/></c:valAx></c:plotArea></c:chart></c:chartSpace>"#
        );
        read_chart_xml(xml.as_bytes()).unwrap()
    }

    fn num_cat(format_code: &str) -> String {
        let code = if format_code.is_empty() { String::new() } else { format!("<c:formatCode>{format_code}</c:formatCode>") };
        format!(
            r#"<c:numRef><c:numCache>{code}<c:ptCount val="2"/><c:pt idx="0"><c:v>45292</c:v></c:pt><c:pt idx="1"><c:v>45323</c:v></c:pt></c:numCache></c:numRef>"#
        )
    }

    #[test]
    fn date_categories_use_the_cell_format_and_the_axis_format() {
        // category cache format, axis element, Excel shows (first category, second category)
        let own = r#"<c:dateAx><c:axId val="1"/><c:numFmt formatCode="mmm-yy" sourceLinked="0"/></c:dateAx>"#;
        let linked = r#"<c:dateAx><c:axId val="1"/><c:numFmt formatCode="General" sourceLinked="1"/></c:dateAx>"#;
        let bare = r#"<c:dateAx><c:axId val="1"/></c:dateAx>"#;
        let general = r#"<c:dateAx><c:axId val="1"/><c:numFmt formatCode="General" sourceLinked="0"/></c:dateAx>"#;
        for (cell, ax, excel) in [
            ("m/d/yyyy", own, ("Jan-24", "Feb-24")),
            ("", own, ("Jan-24", "Feb-24")),
            ("m/d/yyyy", linked, ("1/1/2024", "2/1/2024")),
            ("m/d/yyyy", bare, ("1/1/2024", "2/1/2024")),
            ("mmmm d", linked, ("January 1", "February 1")),
            // an axis that says General shows the serial numbers, whatever the cells say
            ("m/d/yyyy", general, ("45292", "45323")),
            // nothing says a date: the cached text, as before
            ("", bare, ("45292", "45323")),
            ("General", linked, ("45292", "45323")),
            ("", linked, ("45292", "45323")),
        ] {
            let c = category_chart(&num_cat(cell), ax, "");
            assert_eq!((c.category_label(0).as_str(), c.category_label(1).as_str()), excel, "cell {cell:?}, axis {ax}");
            // the cached categories are kept as the file has them
            assert_eq!(c.categories, ["45292", "45323"]);
        }
        // a category index past the data has no label
        assert_eq!(category_chart(&num_cat("m/d/yyyy"), bare, "").category_label(5), "");
    }

    #[test]
    fn the_category_format_comes_from_the_series_that_gave_the_categories() {
        // The first series has multi-level text categories, the second numeric dates.
        let xml = format!(
            r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart><c:plotArea><c:lineChart><c:ser><c:idx val="0"/><c:cat><c:multiLvlStrRef><c:multiLvlStrCache><c:ptCount val="1"/><c:lvl><c:pt idx="0"><c:v>2024</c:v></c:pt></c:lvl></c:multiLvlStrCache></c:multiLvlStrRef></c:cat><c:val><c:numLit><c:ptCount val="1"/><c:pt idx="0"><c:v>1</c:v></c:pt></c:numLit></c:val></c:ser><c:ser><c:idx val="1"/><c:cat>{}</c:cat><c:val><c:numLit><c:ptCount val="1"/><c:pt idx="0"><c:v>1</c:v></c:pt></c:numLit></c:val></c:ser><c:axId val="1"/><c:axId val="2"/></c:lineChart><c:dateAx><c:axId val="1"/></c:dateAx><c:valAx><c:axId val="2"/></c:valAx></c:plotArea></c:chart></c:chartSpace>"#,
            num_cat("m/d/yyyy")
        );
        let c = read_chart_xml(xml.as_bytes()).unwrap();
        assert_eq!(c.categories, ["2024"]);
        assert_eq!(c.category_format, None);
        assert_eq!(c.category_label(0), "2024");
    }

    #[test]
    fn category_formats_follow_the_retained_series_and_its_plot_axis() {
        let skipped = format!(r#"<c:ser><c:idx val="1000"/><c:cat>{}</c:cat></c:ser>"#, num_cat("m/d/yyyy"));
        let over_budget = format!("{}{}", r#"<c:ser><c:idx val="0"/></c:ser>"#.repeat(1000), skipped);
        let text = r#"<c:strLit><c:ptCount val="1"/><c:pt idx="0"><c:v>2024</c:v></c:pt></c:strLit>"#;
        for (first, second, expected) in [(String::new(), num_cat("m/d/yyyy"), "Jan-24"), (over_budget, text.to_string(), "2024")] {
            let xml = format!(
                r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart><c:plotArea><c:barChart>{first}<c:axId val="1"/><c:axId val="2"/></c:barChart><c:lineChart><c:ser><c:idx val="0"/><c:cat>{second}</c:cat></c:ser><c:axId val="3"/><c:axId val="4"/></c:lineChart><c:catAx><c:axId val="1"/><c:numFmt formatCode="0.00" sourceLinked="0"/></c:catAx><c:valAx><c:axId val="2"/><c:axPos val="l"/></c:valAx><c:dateAx><c:axId val="3"/><c:numFmt formatCode="mmm-yy" sourceLinked="0"/></c:dateAx><c:valAx><c:axId val="4"/><c:axPos val="r"/></c:valAx></c:plotArea></c:chart></c:chartSpace>"#
            );
            let c = read_chart_xml(xml.as_bytes()).unwrap();
            assert_eq!(c.category_label(0), expected);
        }
    }

    #[test]
    fn scatter_category_format_uses_the_horizontal_axis_regardless_of_id_order() {
        let xml = format!(
            r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart><c:plotArea><c:scatterChart><c:ser><c:idx val="0"/><c:xVal>{}</c:xVal></c:ser><c:axId val="4"/><c:axId val="3"/></c:scatterChart><c:valAx><c:axId val="4"/><c:axPos val="l"/><c:numFmt formatCode="0.00" sourceLinked="0"/></c:valAx><c:valAx><c:axId val="3"/><c:axPos val="b"/><c:numFmt formatCode="mmm-yy" sourceLinked="0"/></c:valAx></c:plotArea></c:chart></c:chartSpace>"#,
            num_cat("m/d/yyyy")
        );
        let c = read_chart_xml(xml.as_bytes()).unwrap();
        assert_eq!(c.category_label(0), "Jan-24");
    }

    #[test]
    fn text_categories_ignore_the_axis_number_format() {
        let strs = r#"<c:strRef><c:strCache><c:ptCount val="2"/><c:pt idx="0"><c:v>2024</c:v></c:pt><c:pt idx="1"><c:v>Q2</c:v></c:pt></c:strCache></c:strRef>"#;
        let ax = r#"<c:catAx><c:axId val="1"/><c:numFmt formatCode="0.00" sourceLinked="0"/></c:catAx>"#;
        let c = category_chart(strs, ax, "");
        assert_eq!(c.category_format, None);
        assert_eq!((c.category_label(0).as_str(), c.category_label(1).as_str()), ("2024", "Q2"));
    }

    #[test]
    fn the_1904_date_system_is_read_from_the_chart() {
        let cat = r#"<c:numRef><c:numCache><c:formatCode>m/d/yyyy</c:formatCode><c:ptCount val="1"/><c:pt idx="0"><c:v>43830</c:v></c:pt></c:numCache></c:numRef>"#;
        let ax = r#"<c:dateAx><c:axId val="1"/></c:dateAx>"#;
        // Excel shows 1/1/2024 for 43830 in a 1904 workbook, 12/31/2019 in a 1900 one.
        for (extra, date_1904, excel) in [
            ("", false, "12/31/2019"),
            (r#"<c:date1904 val="0"/>"#, false, "12/31/2019"),
            (r#"<c:date1904 val="1"/>"#, true, "1/1/2024"),
            ("<c:date1904/>", true, "1/1/2024"),
        ] {
            let c = category_chart(cat, ax, extra);
            assert_eq!((c.date_1904, c.category_label(0).as_str()), (date_1904, excel), "{extra}");
        }
    }

    #[test]
    fn data_table_first_slice_angle_and_pivot_source_roundtrip() {
        let xml = format!(
            r#"<c:chartSpace xmlns:c="{NS_C}"><c:pivotSource><c:name>[Book.xlsx]Sheet1!PivotTable1</c:name><c:fmtId val="0"/></c:pivotSource><c:chart><c:plotArea><c:barChart><c:barDir val="col"/><c:grouping val="clustered"/><c:ser><c:idx val="0"/><c:val><c:numLit><c:ptCount val="1"/><c:pt idx="0"><c:v>5</c:v></c:pt></c:numLit></c:val></c:ser></c:barChart><c:dTable><c:showHorzBorder/><c:showVertBorder val="0"/><c:showOutline val="1"/><c:showKeys/></c:dTable></c:plotArea></c:chart></c:chartSpace>"#
        );
        let c = read_chart_xml(xml.as_bytes()).unwrap();
        assert_eq!(c.pivot_source.as_deref(), Some("[Book.xlsx]Sheet1!PivotTable1"));
        assert_eq!(c.data_table, Some(ChartDataTable { show_keys: true, horizontal_border: true, vertical_border: false, outline: true }));
        let mut edited = c.clone();
        edited.raw = None;
        let (written, kept) = crate::chart::write::chart_xml(&edited);
        assert!(!kept);
        let back = read_chart_xml(&written).unwrap();
        assert_eq!(back.pivot_source, c.pivot_source);
        assert_eq!(back.data_table, c.data_table);

        let pie_xml = format!(
            r#"<c:chartSpace xmlns:c="{NS_C}"><c:chart><c:plotArea><c:pieChart><c:ser><c:idx val="0"/><c:val><c:numLit><c:ptCount val="1"/><c:pt idx="0"><c:v>5</c:v></c:pt></c:numLit></c:val></c:ser><c:firstSliceAng val="450"/></c:pieChart></c:plotArea></c:chart></c:chartSpace>"#
        );
        let mut pie = read_chart_xml(pie_xml.as_bytes()).unwrap();
        assert_eq!(pie.first_slice_angle, 90);
        pie.raw = None;
        let (pie_written, _) = crate::chart::write::chart_xml(&pie);
        assert_eq!(read_chart_xml(&pie_written).unwrap().first_slice_angle, 90);
    }
}
