//! `ColumnBar`: a bar split into column shares with draggable dividers, as PdfCraft's Create Table of Fields sets its
//! column widths. A divider moves only the two columns it divides (`craft_behavior::divider`, `Give::Pair`); each keeps
//! its least share, and the other columns keep theirs.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use craft_behavior::divider::{Give, Segment, resize, travel};
use craft_behavior::{Axis, Metrics, PartKey};
use craft_ui::contract::{
    Access, Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Focus as _, MeasureCx, Outcome, PaintUi, PartsCx, Pointer as _, Props,
    Role, WordSetCx as _,
};
use craft_ui::docking::divider::{self, Divider, Drag};
use craft_ui::primitives::{PaintShape, StrokeWidth, TextRun};
use craft_ui::runtime::env::Label;
use craft_ui::runtime::focus::KeyUse;
use craft_ui::style::{ComponentStyle, FocusLook, StyleColor, StyleCx, TypeRole};
use egui::{CornerRadius, Pos2, Rect, Response, Vec2};

/// The divider after column `i`: `DIVIDER.at(i)`.
const DIVIDER: PartKey = PartKey::new("divider");
/// Column `i`: `COLUMN.at(i)`, which names the column on hover.
const COLUMN: PartKey = PartKey::new("column");

/// The smallest share a column keeps when a divider moves, or a quarter of what the two columns have between them when
/// that is less, so narrow columns can still be resized.
pub const MIN_SHARE: f64 = 0.04;

/// The share an arrow key moves the focused divider by (PdfCraft: 0.01); Shift moves it by ten times that.
pub const KEY_STEP: f64 = 0.01;

/// The keys' large step as a multiple of the small one.
const JUMP: f32 = 10.0;

craft_ui::words! {
    /// The bar's words.
    pub struct ColumnBarWords {
        /// `{n}` is the number of the column the divider ends.
        divider: template "columnBar.divider" = "Column {n} width";
        /// `{letter}` is the column's spreadsheet letter.
        column: template "columnBar.column" = "Column {letter}";
        /// `{value}` is the column's share in percent.
        percent: template "columnBar.percent" = "{value}%";
    }
}

/// `widths` (any unit) as shares of their sum; equal shares when the sum is not positive and finite.
pub fn shares(widths: &[f64]) -> Vec<f64> {
    let total: f64 = widths.iter().sum();
    let equal = 1.0 / widths.len().max(1) as f64;
    widths.iter().map(|w| if total > 0.0 && total.is_finite() { w / total } else { equal }).collect()
}

/// The style of the column bar.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct ColumnBarStyle {
    /// The least size, which holds the bar's height. The bar draws over its whole rect: a padding only makes it larger.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// The outline round the whole bar: `line.control_edge`.
    pub outline: StyleColor,
    /// A line between two columns: `line.control_edge`.
    pub divider: StyleColor,
    /// A divider while it is hovered, pressed or focused: `accent.indicator`.
    pub divider_active: StyleColor,
    /// The fill of the first column and every second one after it: `accent.soft`.
    pub fill: StyleColor,
    /// The fill of the columns between those: `surface.sunken`.
    pub fill_alt: StyleColor,
    /// Each column's percentage: `text.normal`.
    pub label: StyleColor,
    /// The corners of the bar's outline.
    #[style(closed = "the columns' fills have square corners, which would stand outside a rounder outline")]
    radius: CornerRadius,
    /// How far from a divider the pointer still grabs it.
    pub grab: f32,
}

/// What the column bar reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct ColumnBarOutput {
    /// The edit of the widths: a divider drag is one `Begin` to `Commit`; an arrow press is a `Set`.
    pub edit: EditResponse<Vec<f64>>,
    /// The divider (after this column, 0-based) pressed twice: the app opens its column dialog.
    pub double_clicked: Option<usize>,
}

impl Outcome for ColumnBarOutput {
    type Value = Vec<f64>;

    fn response(&self) -> &Response {
        &self.edit.response
    }

    #[cfg(feature = "screen-testing")]
    fn story_facts(&self) -> craft_ui::testing::StoryOutput {
        self.edit.story_facts()
    }
}

/// The bar over the app's `widths`.
///
/// - The bar is outlined and rounded; each divider is a line, the active one (hovered, dragged or focused) heavier.
///   A column paints its percentage when it is wide enough; its name (the app's, else "Column A") is the hover text.
/// - A divider is dragged with `craft_behavior::divider::resize`; one drag is one edit gesture and Escape cancels it. A
///   double click on a divider is reported for the app's column dialog.
/// - Each divider is a Tab stop (a splitter named "Column {n} width", valued in percent). The arrow keys move the
///   focused divider one [`KEY_STEP`] toward the side they point at, Shift ten steps; a screen reader's SetValue sets
///   the column's percentage. In a right-to-left interface the bar mirrors.
#[derive(Component, Props)]
pub struct ColumnBar<'a> {
    #[common]
    common: Common,
    widths: Bind<'a, Vec<f64>>,
    /// The columns' names (the app's field names), for the hover text.
    #[prop]
    names: &'a [String],
    double_clicked: Option<usize>,
}

impl<'a> ColumnBar<'a> {
    /// A bar named `label` for `widths` (one entry per column).
    pub fn new(label: impl Into<Label>, widths: Bind<'a, Vec<f64>>) -> Self {
        ColumnBar { common: Common::new(), widths, names: &[], double_clicked: None }.label(label).ltr_axis()
    }

    fn name(&self, at: usize, words: &ColumnBarWords) -> String {
        match self.names.get(at) {
            Some(name) => name.clone(),
            None => words.column.fill(&[("letter", letter(at).as_str())]).as_str().to_owned(),
        }
    }
}

/// The columns as segments of the bar `width` wide, for the divider after column `at`: its two columns each keep
/// [`MIN_SHARE`], or a quarter of their pair when that is less.
fn row(shares: &[f64], at: usize, width: f32) -> Vec<Segment> {
    let pair = shares.get(at..at + 2).map_or(0.0, |pair| pair.iter().sum::<f64>());
    let least = MIN_SHARE.min(pair / 4.0) as f32 * width;
    shares.iter().map(|share| Segment::unbounded(*share as f32 * width, least)).collect()
}

/// `widths` after the divider after column `at` moves to `target` from the bar's reading start, in the unit of the
/// widths.
fn resized(widths: &[f64], at: usize, target: f32, width: f32) -> Vec<f64> {
    let total: f64 = widths.iter().sum();
    let current = row(&shares(widths), at, width);
    let extents = resize(&current, at, target, Give::Pair);
    // The widths round-trip through f32 extents, so a divider already at `target` would otherwise come back a few ulps
    // off; it keeps its widths exactly.
    let slack = width * f32::EPSILON * 4.0;
    if current.iter().zip(&extents).all(|(old, new)| (old.extent - new).abs() <= slack) {
        return widths.to_vec();
    }
    let scale = if width > 0.0 { total / f64::from(width) } else { 0.0 };
    // A column the divider did not move keeps its width exactly, and the pair it divides keeps the sum it had, so the
    // total does not drift with the f32 round trip however many columns the bar has.
    let mut moved = (0..widths.len()).filter(|&i| (current[i].extent - extents[i]).abs() > slack);
    let (first, second) = (moved.next(), moved.next());
    let mut out = widths.to_vec();
    if let Some(first) = first {
        out[first] = f64::from(extents[first]) * scale;
    }
    match (first, second) {
        (Some(first), Some(second)) if moved.next().is_none() => out[second] = widths[first] + widths[second] - out[first],
        (_, Some(_)) => return extents.into_iter().map(|extent| f64::from(extent) * scale).collect(),
        _ => {}
    }
    out
}

/// The distance of the divider after column `at` from the bar's reading start, in points.
fn position(shares: &[f64], at: usize, width: f32) -> f32 {
    shares.iter().take(at + 1).map(|share| *share as f32 * width).sum()
}

/// The dividers between the columns, in reading order with their indices: each bar `reach` thick (less when a
/// neighbouring column is narrower), moving as far as the columns beyond let it.
fn dividers(shares: &[f64], rect: Rect, reach: f32) -> Vec<(u64, Divider)> {
    let width = rect.width();
    (0..shares.len().saturating_sub(1))
        .map(|at| {
            let x = rect.left() + position(shares, at, width);
            let (lo, hi) = travel(&row(shares, at, width), at, Give::Pair);
            let reach = reach.min(shares[at].min(shares[at + 1]) as f32 * width);
            (at as u64, Divider::new(Axis::X, x, rect, (x + lo, x + hi), reach))
        })
        .collect()
}

impl Component for ColumnBar<'_> {
    const SINGLE_VALUE: bool = true;
    const ROLE: Role = Role::GROUP;
    const KEYS: KeyUse = KeyUse::SPLITTER;
    const OVERLAYS: bool = false;
    type Style = ColumnBarStyle;
    type Output = ColumnBarOutput;

    fn style(cx: &StyleCx<'_>, _: ColumnBarStyleKey) -> ColumnBarStyle {
        let colors = &cx.tokens.color;
        ColumnBarStyle {
            metrics: Metrics::new().min_size(Vec2::new(0.0, cx.control().height)),
            focus: cx.focus_look(),
            outline: cx.color(colors.line.control_edge),
            divider: cx.color(colors.line.control_edge),
            divider_active: cx.color(colors.accent.indicator),
            fill: cx.color(colors.accent.soft),
            fill_alt: cx.color(colors.surface.sunken),
            label: cx.color(colors.text.normal),
            radius: cx.field().radius,
            grab: cx.tokens.size.hit.target,
        }
    }

    fn fills(&self) -> Option<Axis> {
        Some(Axis::X)
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(0.0, cx.style.metrics.min_size.y)
    }

    fn bind(&mut self) -> Option<BindMut<'_, Vec<f64>>> {
        Some(self.widths.reborrow())
    }

    /// A strip across each column that names it on hover, and a shared divider on each boundary above them.
    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let Some(widths) = cx.value() else { return };
        let (shares, words) = (shares(widths), cx.words::<ColumnBarWords>());
        let mut start = 0.0;
        for (at, share) in shares.iter().enumerate() {
            let end = start + *share as f32 * rect.width();
            let column = Rect::from_x_y_ranges((rect.left() + start)..=(rect.left() + end), rect.y_range());
            cx.part(COLUMN.at(at as u64), column).tooltip(self.name(at, &words)).pointer_only("the divider's name and value describe the column");
            start = end;
        }
        for (at, divider) in dividers(&shares, rect, cx.style.grab) {
            divider::declare_focusing(cx, rect, DIVIDER, at, &divider);
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let Some(widths) = cx.value().cloned() else { return };
        let rect = cx.rect;
        let width = rect.width();
        let shares = shares(&widths);
        let dividers = dividers(&shares, rect, cx.style.grab);
        for (at, divider) in &dividers {
            let part = DIVIDER.at(*at);
            if cx.part(part).press.double_pressed() {
                self.double_clicked = Some(*at as usize);
            }
            let dragged = divider::pointer(cx, DIVIDER, *at, divider);
            if let Some(Drag::Start(_)) = dragged {
                cx.begin();
            }
            match dragged {
                Some(Drag::Start(x) | Drag::To(x)) => cx.propose(resized(&widths, *at as usize, x - rect.left(), width)),
                Some(Drag::Release) => {
                    if cx.gesture().is_some()
                        && let Some(x) = divider::pointer_coord(cx, DIVIDER, *at, divider)
                    {
                        cx.propose(resized(&widths, *at as usize, x - rect.left(), width));
                    }
                    cx.commit();
                }
                _ => {}
            }
            if let Some(percent) = cx.intents().take_set_value_at(part) {
                let start = if *at > 0 { position(&shares, *at as usize - 1, width) } else { 0.0 };
                cx.set(resized(&widths, *at as usize, start + (percent / 100.0) as f32 * width, width));
            }
        }
        let step = KEY_STEP as f32 * width;
        if let Some((at, x)) = divider::keys(cx, DIVIDER, &dividers, step, step * JUMP) {
            cx.set(resized(&widths, at as usize, x - rect.left(), width));
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let Some(widths) = cx.value() else { return };
        let (rect, style) = (cx.rect, &cx.style);
        let shares = shares(widths);
        let draw = ui.draw();
        let words = cx.words::<ColumnBarWords>();
        let units = cx.env.units();
        let focused = cx.focus_visible().then(|| cx.active_part()).flatten().filter(|part| part.key == DIVIDER).and_then(|part| part.index);
        let mut start = 0.0;
        for (at, share) in shares.iter().enumerate() {
            let end = start + *share as f32 * rect.width();
            let column = Rect::from_x_y_ranges((rect.left() + start)..=(rect.left() + end), rect.y_range());
            draw.fill(&PaintShape::Rect(column, CornerRadius::ZERO), if at % 2 == 0 { style.fill } else { style.fill_alt });
            let percent = units.number(*share * 100.0, 0..=0);
            let run = TextRun::new(words.percent.fill(&[("value", percent.as_str())]).as_str().to_owned()).role(TypeRole::Caption).color(style.label);
            let layout = draw.layout(&run, column.width());
            let size = layout.galley.size();
            if size.x <= column.width() {
                draw.galley(column.center() - size / 2.0, &layout);
            }
            start = end;
        }
        draw.stroke(&PaintShape::Rect(rect, style.radius), StrokeWidth::Thin, style.outline);
        for at in 0..shares.len().saturating_sub(1) {
            let x = rect.left() + position(&shares, at, rect.width());
            let active =
                cx.part(DIVIDER.at(at as u64)).hovered || cx.part(DIVIDER.at(at as u64)).press.phase.is_press() || focused == Some(at as u64);
            let (color, width) = if active { (style.divider_active, StrokeWidth::Thick) } else { (style.divider, StrokeWidth::Medium) };
            draw.stroke(&PaintShape::Path(vec![Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())]), width, color);
        }
    }

    /// One splitter per divider, valued by the share of the column before it in percent.
    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let Some(widths) = cx.value() else { return };
        let words = cx.words::<ColumnBarWords>();
        let units = cx.env.units();
        let shares = shares(widths);
        for (at, mut divider) in dividers(&shares, cx.rect, cx.style.grab) {
            let number = units.number((at + 1) as f64, 0..=0);
            (divider.at, divider.lo, divider.hi) = (shares[at as usize] as f32 * 100.0, 0.0, 100.0);
            divider::describe(access, DIVIDER, at, &divider, words.divider.fill(&[("n", number.as_str())]).as_str(), KEY_STEP as f32 * 100.0);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> ColumnBarOutput {
        ColumnBarOutput { edit: cx.edit_response(), double_clicked: self.double_clicked }
    }
}

/// Column `at`'s spreadsheet letter: A to Z, then AA, AB, and so on.
fn letter(at: usize) -> String {
    let mut n = at + 1;
    let mut out = Vec::new();
    while n > 0 {
        n -= 1;
        out.push(char::from(b'A' + (n % 26) as u8));
        n /= 26;
    }
    out.iter().rev().collect()
}
