//! Layout gates: rules every chart keeps, whatever its data, frame and font size.
//!
//! Every kind laid out as stacks or clusters goes over every spec of the catalogue in
//! `common/gates.rs` at each of 8 frame sizes from 60 × 300 to 960 × 540 pt and each of 7 label
//! font sizes from 6 to 32 pt, and so do both Mekko kinds and line charts, whose lines run across and
//! down; both waterfall kinds do the same with the waterfall catalogue in
//! each of their four orientations (column, flipped column, bar, flipped bar). Text is measured
//! with [`Sized`], the shared test measurer scaled to the font size.
//!
//! - **G1, containment:** every primitive's box (rectangle, line, path, measured text placed by
//!   its anchor) lies inside the frame, within 0.5 pt.
//! - **G2, no unmarked overlaps:** no two labels' text boxes overlap unless the display list
//!   marks both crowded; and every label it marks crowded has a cause: it overlaps another
//!   label, sits on a box, is longer than its slot, or lies flush with the frame's edge (where
//!   a label moved into the frame ends up).
//! - **G3, every label:** every label the spec calls for is drawn: segment labels (one per
//!   visible segment; shares only where the category total is not 0; for waterfalls, as the
//!   independent statement of the rules in `common/waterfall.rs` works them out, a lone total's
//!   label beyond its end), total labels, category labels (with their names) and series labels.
//!
//! A breach fails its gate unless one of the gate's named exceptions covers it; each says why
//! it is allowed. An exception that covers nothing fails the gate too, so a fixed one is taken
//! out. Run with `--nocapture` for the per-kind results.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::common::gates::{
    Bx, FONTS, FRAMES, ORIENTATIONS, Sized, VARIANTS, Variant, WATERFALLS, catalogue_spec, prim_box, slot_shares, tables, twenty_categories,
    waterfall_spec, waterfall_tables,
};
use crate::common::waterfall::bars;
use crate::common::{self, LAID_OUT, MEKKOS};
use craft_bizchart::{
    ChartSpec, Decoration, DisplayList, Kind, Missing, Orientation, Prim, Separators, Series, SeriesLabelPlacement, TextRole, layout,
};

/// G1's tolerance in points.
const G1_TOLERANCE: f64 = 0.5;
/// Overlaps up to this size, in points, are rounding: the boxes touch.
const TOUCH: f64 = 1e-6;
/// The crate's own rounding allowance, for checking that a mark has a cause.
const FIT_EPS: f64 = 1e-9;

/// One layout the gates check.
#[derive(Clone, Debug)]
struct Case {
    kind: Kind,
    /// A waterfall's `orientation` and `flip`, and a line chart's `orientation`; `(None, false)` for
    /// the other kinds.
    orientation: Option<Orientation>,
    flip: bool,
    table: &'static str,
    variant: Variant,
    w: f64,
    h: f64,
    font: f64,
}

impl Case {
    /// The kind, and a waterfall's or a line chart's orientation: "WaterfallBuildUp flipped bars".
    fn shape(&self) -> String {
        if !(self.kind.is_waterfall() || self.kind.is_line()) {
            return format!("{:?}", self.kind);
        }
        let flip = if self.flip { " flipped" } else { "" };
        let turn = if self.orientation == Some(Orientation::Bars) { "bars" } else { "columns" };
        format!("{:?}{flip} {turn}", self.kind)
    }
}

impl std::fmt::Display for Case {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {} {} {}x{} @{}pt", self.shape(), self.table, self.variant.name(), self.w, self.h, self.font)
    }
}

/// What a primitive is, for messages and exceptions.
#[derive(Clone, Debug, PartialEq)]
enum What {
    Segment,
    LabelBox,
    Line,
    Path,
    Marker,
    Text(TextRole, String),
}

impl What {
    fn role(&self) -> Option<TextRole> {
        match self {
            What::Text(r, _) => Some(*r),
            _ => None,
        }
    }

    fn short(&self) -> String {
        match self {
            What::Segment => "segment".into(),
            What::LabelBox => "label box".into(),
            What::Line => "line".into(),
            What::Path => "path".into(),
            What::Marker => "marker".into(),
            What::Text(r, _) => format!("{r:?}"),
        }
    }
}

/// A primitive and the box it covers.
#[derive(Clone, Debug)]
struct Item {
    index: usize,
    what: What,
    b: Bx,
}

/// A gate failure.
#[derive(Clone, Debug)]
enum Breach {
    /// G1: the item reaches outside the frame by more than the tolerance.
    Outside(Item),
    /// G2: two labels overlap and at least one is not marked crowded.
    Unmarked(Item, Item),
    /// G2: a primitive is marked crowded with no cause the gate can see.
    Unfounded(Item),
    /// G3: a role has other than the labels the spec calls for: (role, wanted, drawn).
    Missing(TextRole, usize, usize),
    /// G3: a category label does not read as its name.
    Renamed(Item),
}

impl Breach {
    /// A coarse class for the summary: the roles involved.
    fn class(&self) -> String {
        match self {
            Breach::Outside(i) => format!("{} outside", i.what.short()),
            Breach::Unmarked(a, b) => {
                let (mut x, mut y) = (a.what.short(), b.what.short());
                if x > y {
                    std::mem::swap(&mut x, &mut y);
                }
                format!("{x} / {y} unmarked")
            }
            Breach::Unfounded(i) => format!("{} marked without cause", i.what.short()),
            Breach::Missing(role, ..) => format!("{role:?} count"),
            Breach::Renamed(_) => "category name changed".into(),
        }
    }
}

impl std::fmt::Display for Breach {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let item = |i: &Item| {
            let text = match &i.what {
                What::Text(_, t) => format!(" {t:?}"),
                _ => String::new(),
            };
            format!("#{} {}{} [{:.2}, {:.2}]–[{:.2}, {:.2}]", i.index, i.what.short(), text, i.b.x0, i.b.y0, i.b.x1, i.b.y1)
        };
        match self {
            Breach::Outside(i) => write!(f, "outside the frame: {}", item(i)),
            Breach::Unmarked(a, b) => write!(f, "unmarked overlap: {} and {}", item(a), item(b)),
            Breach::Unfounded(i) => write!(f, "marked without cause: {}", item(i)),
            Breach::Missing(role, want, got) => write!(f, "{role:?}: {got} drawn, {want} wanted"),
            Breach::Renamed(i) => write!(f, "category name changed: {}", item(i)),
        }
    }
}

/// What a gate and its exceptions see of one layout.
struct Ctx<'a> {
    case: &'a Case,
    spec: &'a ChartSpec,
    dl: &'a DisplayList,
    items: Vec<Item>,
}

/// A named exception to a gate.
struct Exception {
    name: &'static str,
    reason: &'static str,
    covers: fn(&Ctx, &Breach) -> bool,
}

/// G1's exceptions.
const G1_EXCEPTIONS: &[Exception] = &[LABEL_LONGER_THAN_THE_FRAME];

/// G2's exceptions: none.
const G2_EXCEPTIONS: &[Exception] = &[];

/// G3's exceptions: none.
const G3_EXCEPTIONS: &[Exception] = &[];

/// A label (or a segment label's box) longer than the frame on an axis cannot lie inside it;
/// the layout keeps every label and never shrinks the font, so it starts it at the frame's
/// edge. Covers an outside breach only if, on each axis, the item is inside the frame or longer
/// than it and starting at its edge.
const LABEL_LONGER_THAN_THE_FRAME: Exception = Exception {
    name: "label-longer-than-the-frame",
    reason: "a label longer than the frame can't fit in it; it keeps its full size, starting \
             at the frame's edge",
    covers: |ctx, breach| {
        let Breach::Outside(i) = breach else {
            return false;
        };
        if !(i.what.role().is_some() || i.what == What::LabelBox) {
            return false;
        }
        // A boxed label goes by its box, which holds the text with a 1 pt margin.
        let b = if i.what.role().is_some() { weighed(ctx, i) } else { i.b };
        let axis_ok = |start: f64, end: f64, limit: f64| {
            let inside = start >= -G1_TOLERANCE && end <= limit + G1_TOLERANCE;
            inside || (end - start > limit && start.abs() <= FIT_EPS)
        };
        axis_ok(b.x0, b.x1, ctx.case.w) && axis_ok(b.y0, b.y1, ctx.case.h)
    },
};

fn items(dl: &DisplayList, measure: &Sized) -> Vec<Item> {
    dl.prims
        .iter()
        .enumerate()
        .map(|(index, p)| Item {
            index,
            what: match p {
                Prim::Rect { series: Some(_), .. } => What::Segment,
                Prim::Rect { series: None, .. } => What::LabelBox,
                Prim::Line { .. } => What::Line,
                Prim::Path { .. } => What::Path,
                Prim::Marker { .. } => What::Marker,
                Prim::Text { role, text, .. } => What::Text(*role, text.clone()),
            },
            b: match p {
                // A line's stroke lies half outside its path.
                Prim::Path { stroke: Some(s), .. } => grown(prim_box(p, measure), s.width / 2.0),
                _ => prim_box(p, measure),
            },
        })
        .collect()
}

fn grown(b: Bx, by: f64) -> Bx {
    Bx { x0: b.x0 - by, y0: b.y0 - by, x1: b.x1 + by, y1: b.y1 + by }
}

fn inside(case: &Case, b: &Bx) -> bool {
    b.x0 >= -G1_TOLERANCE && b.y0 >= -G1_TOLERANCE && b.x1 <= case.w + G1_TOLERANCE && b.y1 <= case.h + G1_TOLERANCE
}

fn meets(a: &Bx, b: &Bx, touch: f64) -> bool {
    let (ox, oy) = a.overlap(b);
    ox > touch && oy > touch
}

fn g1(ctx: &Ctx) -> Vec<Breach> {
    ctx.items.iter().filter(|i| !inside(ctx.case, &i.b)).cloned().map(Breach::Outside).collect()
}

/// Whether the label at `i` is drawn on a box (the primitive just before it).
fn boxed(ctx: &Ctx, i: &Item) -> bool {
    i.index > 0 && ctx.items[i.index - 1].what == What::LabelBox
}

/// A label's box as the crate weighs crowding: the box it is drawn on, or its text.
fn weighed(ctx: &Ctx, i: &Item) -> Bx {
    if boxed(ctx, i) { ctx.items[i.index - 1].b } else { i.b }
}

/// Whether a label marked crowded has a cause the gate can see.
fn has_cause(ctx: &Ctx, i: &Item, labels: &[&Item]) -> bool {
    let b = weighed(ctx, i);
    let overlaps = labels.iter().any(|o| o.index != i.index && meets(&b, &weighed(ctx, o), FIT_EPS));
    let flush = [b.x0, b.y0, ctx.case.w - b.x1, ctx.case.h - b.y1].iter().any(|d| d.abs() <= FIT_EPS);
    let long = ctx.dl.plot.is_some_and(|p| {
        let bars = bars(ctx.spec);
        let n_ser = ctx.spec.data.series.len() as f64;
        let (w, h) = (i.b.x1 - i.b.x0, i.b.y1 - i.b.y0);
        match i.what.role() {
            Some(TextRole::CategoryLabel | TextRole::TotalLabel) => {
                // Drawn in category order, one each, wherever slots differ in length.
                let nth = labels.iter().filter(|o| o.what.role() == i.what.role() && o.index < i.index).count();
                let share = slot_shares(ctx.spec)[nth];
                if bars { h > p.h * share + FIT_EPS } else { w > p.w * share + FIT_EPS }
            }
            Some(TextRole::SeriesLabel) if ctx.spec.labels.series_labels == SeriesLabelPlacement::Legend && !ctx.spec.kind.is_line() => {
                if bars {
                    w > p.w / n_ser + FIT_EPS
                } else {
                    h > p.h / n_ser + FIT_EPS
                }
            }
            _ => false,
        }
    });
    // A line chart's point label with no place clear of the markers.
    let covers = i.what.role() == Some(TextRole::SegmentLabel) && ctx.items.iter().any(|m| m.what == What::Marker && meets(&m.b, &b, FIT_EPS));
    boxed(ctx, i) || overlaps || flush || long || covers
}

fn g2(ctx: &Ctx) -> Vec<Breach> {
    let labels: Vec<&Item> = ctx.items.iter().filter(|i| i.what.role().is_some()).collect();
    let mut out = Vec::new();
    for (k, a) in labels.iter().enumerate() {
        for b in &labels[k + 1..] {
            let marked = ctx.dl.is_crowded(a.index) && ctx.dl.is_crowded(b.index);
            if !marked && meets(&a.b, &b.b, TOUCH) {
                out.push(Breach::Unmarked((*a).clone(), (*b).clone()));
            }
        }
    }
    for &k in &ctx.dl.crowded {
        let i = &ctx.items[k];
        if i.what.role().is_none() || !has_cause(ctx, i, &labels) {
            out.push(Breach::Unfounded(i.clone()));
        }
    }
    out
}

/// How many labels of each role `spec` calls for, worked out from the data alone.
fn wanted(spec: &ChartSpec) -> Vec<(TextRole, usize)> {
    if spec.kind.is_waterfall() {
        return common::waterfall::wanted(spec);
    }
    let d = &spec.data;
    let n_cat = d.categories.len();
    let cells = |i: usize| d.series.iter().filter_map(move |s| s.values[i]);
    // A category draws a segment for each non-zero cell, except a 100% category totalling 0.
    // A unit Mekko's column without a width draws none.
    let widths = spec.data.widths().unwrap();
    let segments = |i: usize| {
        let total: f64 = cells(i).sum();
        let flat = spec.kind == Kind::MekkoUnit && widths[i].is_none_or(|w| w == 0.0);
        if flat || (spec.kind.is_percent() && total == 0.0) { 0 } else { cells(i).filter(|v| *v != 0.0).count() }
    };
    let mut out = vec![(TextRole::CategoryLabel, n_cat)];
    if spec.labels.segments {
        // Shares need a category total that is not 0.
        let n = (0..n_cat).filter(|&i| !spec.labels.percent || cells(i).sum::<f64>() != 0.0).map(segments).sum();
        out.push((TextRole::SegmentLabel, n));
    }
    if spec.kind.is_line() {
        // Beside the end of each line that has a point, whatever the points' labels.
        let drawn = |s: &&Series| s.line.missing == Missing::Zero || s.values.iter().any(Option::is_some);
        out.push((TextRole::SeriesLabel, if d.series.len() > 1 { d.series.iter().filter(drawn).count() } else { 0 }));
    } else if !spec.labels.segments && d.series.len() > 1 {
        let n = match spec.labels.series_labels {
            SeriesLabelPlacement::Legend => d.series.len(),
            _ => segments(0),
        };
        out.push((TextRole::SeriesLabel, n));
    }
    if spec.decorations.contains(&Decoration::TotalLabels) {
        out.push((TextRole::TotalLabel, if spec.kind.is_line() { 0 } else { n_cat }));
    }
    out
}

fn g3(ctx: &Ctx) -> Vec<Breach> {
    let mut out = Vec::new();
    for (role, want) in wanted(ctx.spec) {
        let got = ctx.items.iter().filter(|i| i.what.role() == Some(role)).count();
        if got != want {
            out.push(Breach::Missing(role, want, got));
        }
    }
    // Category labels keep their names: wrapping only turns spaces into line breaks.
    let labels = ctx.items.iter().filter(|i| i.what.role() == Some(TextRole::CategoryLabel));
    for (i, name) in labels.zip(&ctx.spec.data.categories) {
        let What::Text(_, text) = &i.what else {
            continue;
        };
        if !text.split_whitespace().eq(name.split_whitespace()) {
            out.push(Breach::Renamed(i.clone()));
        }
    }
    out
}

/// Per kind: layouts checked, layouts with crowded labels, layouts with no breach at all,
/// breaches found, and breaches excused, by exception and class.
#[derive(Default)]
struct Tally {
    layouts: usize,
    crowded: usize,
    clean: usize,
    breaches: usize,
    excused: BTreeMap<(&'static str, String), usize>,
}

/// Lays out `spec` for `case`, as the gates do.
fn lay(case: &Case, spec: &ChartSpec) -> (DisplayList, Sized) {
    let measure = Sized(case.font);
    let dl = layout(spec, case.w, case.h, &Separators::default(), &measure).unwrap_or_else(|e| panic!("{case}: {e}"));
    (dl, measure)
}

/// Lays out every case, collects `find`'s breaches, and fails on any that no exception covers
/// or on an exception that covers nothing. Prints the per-kind results.
fn run_gate(gate: &str, exceptions: &[Exception], find: fn(&Ctx) -> Vec<Breach>) {
    let tables = tables();
    let wf_tables = waterfall_tables();
    // Each kind, with a waterfall in each of its orientations, and lines across and down.
    let upright = LAID_OUT.iter().chain(&MEKKOS);
    let lines = [None, Some(Orientation::Bars)].map(|o| (Kind::Line, (o, false)));
    let shapes = upright.map(|&k| (k, (None, false))).chain(lines).chain(WATERFALLS.iter().flat_map(|&k| ORIENTATIONS.iter().map(move |&o| (k, o))));
    let mut tally: BTreeMap<String, Tally> = BTreeMap::new();
    let mut unexcused: Vec<(Case, Breach)> = Vec::new();
    for (kind, (orientation, flip)) in shapes {
        let n_tables = if kind.is_waterfall() { wf_tables.len() } else { tables.len() };
        for t in 0..n_tables {
            for variant in VARIANTS {
                for (w, h) in FRAMES {
                    for font in FONTS {
                        let (name, spec) = if kind.is_waterfall() {
                            let wt = &wf_tables[t];
                            let spec = waterfall_spec(kind, wt, variant, (orientation, flip), font);
                            (wt.table.name, spec)
                        } else {
                            let spec = catalogue_spec(kind, &tables[t], variant, font);
                            (tables[t].name, spec.map(|s| ChartSpec { orientation, ..s }))
                        };
                        let Some(spec) = spec else {
                            continue;
                        };
                        let case = Case { kind, orientation, flip, table: name, variant, w, h, font };
                        let (dl, measure) = lay(&case, &spec);
                        let row = tally.entry(case.shape()).or_default();
                        row.layouts += 1;
                        row.crowded += usize::from(!dl.crowded.is_empty());
                        let ctx = Ctx { case: &case, spec: &spec, dl: &dl, items: items(&dl, &measure) };
                        let breaches = find(&ctx);
                        if breaches.is_empty() {
                            row.clean += 1;
                        }
                        for breach in breaches {
                            row.breaches += 1;
                            match exceptions.iter().find(|e| (e.covers)(&ctx, &breach)) {
                                Some(e) => {
                                    *row.excused.entry((e.name, breach.class())).or_default() += 1;
                                }
                                None => unexcused.push((case.clone(), breach)),
                            }
                        }
                    }
                }
            }
        }
    }

    let mut report = format!("{gate}: results by kind\n");
    for (kind, row) in &tally {
        let _ = writeln!(
            report,
            "  {kind:<33} {:>5} layouts ({:>5} with crowded labels), {:>5} with no breach; \
             {:>6} breaches, {:>6} excused",
            row.layouts,
            row.crowded,
            row.clean,
            row.breaches,
            row.excused.values().sum::<usize>(),
        );
        for ((name, class), n) in &row.excused {
            let _ = writeln!(report, "      {name}: {class} {n}");
        }
    }
    for e in exceptions {
        let _ = writeln!(report, "  exception {}: {}", e.name, e.reason);
    }
    println!("{report}");

    let unused: Vec<&str> =
        exceptions.iter().filter(|e| tally.values().all(|t| !t.excused.keys().any(|(name, _)| *name == e.name))).map(|e| e.name).collect();

    if !unexcused.is_empty() {
        let mut classes: BTreeMap<(String, String), (usize, String)> = BTreeMap::new();
        for (case, b) in &unexcused {
            let entry = classes.entry((case.shape(), b.class())).or_insert((0, format!("{case}: {b}")));
            entry.0 += 1;
        }
        let mut msg = format!("{gate}: {} breaches no exception covers\n", unexcused.len());
        for ((kind, class), (n, example)) in &classes {
            let _ = writeln!(msg, "  {kind} {class}: {n}, e.g. {example}");
        }
        panic!("{msg}");
    }
    assert!(unused.is_empty(), "{gate}: exceptions that cover nothing, take them out: {unused:?}");
}

#[test]
fn g1_containment() {
    run_gate("G1", G1_EXCEPTIONS, g1);
}

#[test]
fn g2_no_unmarked_overlaps() {
    run_gate("G2", G2_EXCEPTIONS, g2);
}

#[test]
fn g3_every_label_is_drawn() {
    run_gate("G3", G3_EXCEPTIONS, g3);
}

/// A crowded chart: 20 categories, stacked, with totals, 14 pt labels, at widths from 600 down to
/// 70 pt and heights down to 13 pt, as columns and as bars. All 80 labels (60 segment labels, 20 totals) and the 20 category names are
/// drawn, and the gates hold.
#[test]
fn the_twenty_category_case_keeps_all_80_labels() {
    for kind in [Kind::StackedColumn, Kind::StackedBar] {
        for w in [600.0, 300.0, 150.0, 70.0] {
            for h in [280.0, 140.0, 40.0, 13.0] {
                let mut spec = ChartSpec::new(kind, twenty_categories());
                spec.decorations.push(Decoration::TotalLabels);
                spec.style.label_size = Some(14.0);
                let case = Case { kind, orientation: None, flip: false, table: "crowded", variant: Variant::Values, w, h, font: 14.0 };
                let (dl, measure) = lay(&case, &spec);
                let ctx = Ctx { case: &case, spec: &spec, dl: &dl, items: items(&dl, &measure) };
                let count = |role| ctx.items.iter().filter(|i| i.what.role() == Some(role)).count();
                assert_eq!(count(TextRole::SegmentLabel), 60, "{case}");
                assert_eq!(count(TextRole::TotalLabel), 20, "{case}");
                assert_eq!(count(TextRole::CategoryLabel), 20, "{case}");
                // West's 0.1 and 0.2 show as "0".
                let zeros = ctx.items.iter().filter(|i| i.what == What::Text(TextRole::SegmentLabel, "0".into())).count();
                assert_eq!(zeros, 20, "{case}");
                for breach in g1(&ctx) {
                    assert!((LABEL_LONGER_THAN_THE_FRAME.covers)(&ctx, &breach), "{case}: {breach}");
                }
                let rest = [g2(&ctx), g3(&ctx)].concat();
                assert!(rest.is_empty(), "{case}: {}", rest[0]);
            }
        }
    }
    // Long names wrap to their longest word ("category", 70 pt at 14 pt) in narrow slots, never
    // shortened or hidden.
    let mut spec = ChartSpec::new(Kind::StackedColumn, twenty_categories());
    spec.style.label_size = Some(14.0);
    let dl = layout(&spec, 300.0, 280.0, &Separators::default(), &Sized(14.0)).unwrap();
    let first = dl
        .prims
        .iter()
        .find_map(|p| match p {
            Prim::Text { role: TextRole::CategoryLabel, text, .. } => Some(text.as_str()),
            _ => None,
        })
        .unwrap();
    assert_eq!(first, "Long\ncategory\nname 1");
}

#[test]
fn sized_is_the_shared_measurer_scaled() {
    use crate::common::Measure;
    use craft_bizchart::TextMeasurer;
    for text in ["", "7", "12,345.6", "Series 1"] {
        let at_8 = Sized(crate::common::gates::MEASURE_PT).measure(text, TextRole::TotalLabel);
        assert_eq!(at_8, Measure.measure(text, TextRole::TotalLabel), "{text:?}");
        let (w, h) = Sized(24.0).measure(text, TextRole::TotalLabel);
        assert_eq!((w, h), (at_8.0 * 3.0, at_8.1 * 3.0), "{text:?}");
    }
    // A block: the widest line, every line's height.
    let (w, h) = Sized(16.0).measure("North\nregion", TextRole::CategoryLabel);
    assert_eq!((w, h), (common::CH_W * 2.0 * 6.0, common::CH_H * 2.0 * 2.0));
}

#[test]
fn text_boxes_follow_the_anchor() {
    use crate::common::gates::text_box;
    use craft_bizchart::Anchor;
    let b = |a| {
        let b = text_box(100.0, 50.0, a, (20.0, 10.0));
        (b.x0, b.y0, b.x1, b.y1)
    };
    assert_eq!(b(Anchor::TopLeft), (100.0, 50.0, 120.0, 60.0));
    assert_eq!(b(Anchor::TopCenter), (90.0, 50.0, 110.0, 60.0));
    assert_eq!(b(Anchor::Center), (90.0, 45.0, 110.0, 55.0));
    assert_eq!(b(Anchor::BottomCenter), (90.0, 40.0, 110.0, 50.0));
    assert_eq!(b(Anchor::LeftCenter), (100.0, 45.0, 120.0, 55.0));
    assert_eq!(b(Anchor::RightCenter), (80.0, 45.0, 100.0, 55.0));
}
