//! What the sheet preview draws besides the sheet: the hatches and dotted outlines of the Standard view, the rows of
//! the Text view and the dimensions of the Paper view.

use craft_behavior::Flow;
use craft_ui::primitives::{ContentPainterCx, Draw, PaintShape, StrokeWidth, TextRun, Wrap};
use craft_ui::runtime::env::{UnitKind, Units};
use craft_ui::style::{RuleLook, StyleColor, TypeRole};
use egui::{CornerRadius, Pos2, Rect, Vec2, pos2, vec2};

/// What the print preview shows of a sheet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PrintPreviewView {
    /// The sheet as it prints: the pages or the image box with the marks and outlines.
    #[default]
    Standard,
    /// The sheet's details as a list of labels and values.
    Text,
    /// The paper with its size and the four unprintable margins as dimensions, and the outline of what prints on it.
    Paper,
}

impl PrintPreviewView {
    /// The views in the order the control lists them and a click on the drawing steps through them.
    pub(super) const ALL: [PrintPreviewView; 3] = [PrintPreviewView::Standard, PrintPreviewView::Text, PrintPreviewView::Paper];

    /// The view after this one; the first after the last.
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            PrintPreviewView::Standard => PrintPreviewView::Text,
            PrintPreviewView::Text => PrintPreviewView::Paper,
            PrintPreviewView::Paper => PrintPreviewView::Standard,
        }
    }

    /// The view's automation name.
    pub(super) const fn key(self) -> &'static str {
        match self {
            PrintPreviewView::Standard => "standard",
            PrintPreviewView::Text => "text",
            PrintPreviewView::Paper => "paper",
        }
    }

    /// The view the automation name `key` names.
    pub(super) fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|view| view.key() == key)
    }
}

/// The lines of a hatch over `area`, `step` apart: rising to the right, or falling with `falling`. Every line is one of
/// a set fixed on the screen, so the hatches of areas that touch run on into each other.
fn hatch_lines(area: Rect, step: f32, falling: bool) -> Vec<[Pos2; 2]> {
    if !(area.is_finite() && area.is_positive() && step > 0.0) {
        return Vec::new();
    }
    // Lines `step` apart stand this far apart along the x axis.
    let pace = step * std::f32::consts::SQRT_2;
    // A rising line is x + y = c on a screen whose y grows downwards, a falling one x - y = c.
    let (low, high) = if falling { (area.min.x - area.max.y, area.max.x - area.min.y) } else { (area.min.x + area.min.y, area.max.x + area.max.y) };
    let first = (low / pace).ceil();
    let count = ((high / pace).floor() - first + 1.0).max(0.0) as usize;
    (0..count)
        .map(|at| {
            let c = (first + at as f32) * pace;
            if falling {
                let (from, to) = (area.min.x.max(c + area.min.y), area.max.x.min(c + area.max.y));
                [pos2(from, from - c), pos2(to, to - c)]
            } else {
                let (from, to) = (area.min.x.max(c - area.max.y), area.max.x.min(c - area.min.y));
                [pos2(from, c - from), pos2(to, c - to)]
            }
        })
        .collect()
}

/// The parts of `paper` outside `printable`: above, below, left and right of it; the whole paper when the two do not
/// meet.
fn unprintable(paper: Rect, printable: Rect) -> Vec<Rect> {
    let inside = printable.intersect(paper);
    if !inside.is_positive() {
        return vec![paper];
    }
    vec![
        Rect::from_min_max(paper.min, pos2(paper.max.x, inside.min.y)),
        Rect::from_min_max(pos2(paper.min.x, inside.max.y), paper.max),
        Rect::from_min_max(pos2(paper.min.x, inside.min.y), pos2(inside.min.x, inside.max.y)),
        Rect::from_min_max(pos2(inside.max.x, inside.min.y), pos2(paper.max.x, inside.max.y)),
    ]
}

/// The edges of `area` inside `within`, each cut where it leaves it. An edge outside is left out rather than drawn along
/// the border, where the area does not end.
pub(super) fn edges_within(area: Rect, within: Rect) -> Vec<[Pos2; 2]> {
    let seen = area.intersect(within);
    if !seen.is_positive() {
        return Vec::new();
    }
    let level = [area.min.y, area.max.y].into_iter().filter(|y| within.y_range().contains(*y));
    let upright = [area.min.x, area.max.x].into_iter().filter(|x| within.x_range().contains(*x));
    level.map(|y| [pos2(seen.min.x, y), pos2(seen.max.x, y)]).chain(upright.map(|x| [pos2(x, seen.min.y), pos2(x, seen.max.y)])).collect()
}

/// Hatches the band of `paper` outside `printable`, both in screen points, with lines `step` apart.
pub(super) fn paint_unprintable(painter: &ContentPainterCx<'_>, paper: Rect, printable: Rect, step: f32, color: StyleColor) {
    painter.with_draw(|draw| {
        for [from, to] in unprintable(paper, printable).into_iter().flat_map(|part| hatch_lines(part, step, false)) {
            draw.stroke_path(vec![from, to], StrokeWidth::Thin, color);
        }
    });
}

/// Outlines `area` in dots, as far as it lies on `paper`.
pub(super) fn paint_dotted(painter: &ContentPainterCx<'_>, area: Rect, paper: Rect, look: &RuleLook) {
    painter.with_draw(|draw| {
        let gap = draw.dashes().gap;
        for [from, to] in edges_within(area, paper) {
            draw.dotted_rule_with(look, from, to, gap);
        }
    });
}

/// How the areas that miss the paper look.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct OverflowLook {
    /// The fill, which lets the page show through.
    pub(super) fill: StyleColor,
    /// The lines of the cross hatch.
    pub(super) line: StyleColor,
}

/// Fills and cross-hatches the part of `area` on `paper`, with lines `step` apart.
pub(super) fn paint_overflow(painter: &ContentPainterCx<'_>, area: Rect, paper: Rect, step: f32, look: OverflowLook) {
    let seen = area.intersect(paper);
    if !seen.is_positive() {
        return;
    }
    painter.with_draw(|draw| {
        draw.fill(&PaintShape::Rect(seen, CornerRadius::ZERO), look.fill);
        for [from, to] in [false, true].into_iter().flat_map(|falling| hatch_lines(seen, step, falling)) {
            draw.stroke_path(vec![from, to], StrokeWidth::Thin, look.line);
        }
    });
}

/// A text of the Text or Paper view as it is read out, and where it stands.
#[derive(Clone, Debug)]
pub(super) struct Detail {
    /// The label and the value.
    pub(super) text: String,
    /// Where it is painted.
    pub(super) rect: Rect,
}

/// `label` and `value` as one text.
pub(super) fn spoken(label: &str, value: &str) -> String {
    let (label, value) = (label.trim(), value.trim());
    if label.is_empty() || value.is_empty() {
        format!("{label}{value}")
    } else if label.ends_with(':') {
        format!("{label} {value}")
    } else {
        format!("{label}: {value}")
    }
}

/// A cell of the rows the Text and Paper views list.
fn cell(text: &str) -> TextRun<'_> {
    TextRun::new(text).wrap(Wrap::Wrap)
}

/// The two columns of the rows the Text view lists in the drawing's place and the Paper view under it: the labels as wide
/// as the widest, up to half the room, the values in the rest.
pub(super) struct DetailRows {
    label: f32,
    value: f32,
    gap: f32,
    heights: Vec<f32>,
}

impl DetailRows {
    /// The columns of `rows` in a room `width` wide, `gap` between columns and rows; `size` lays a text out in a width.
    pub(super) fn new(rows: &[(String, String)], width: f32, gap: f32, size: impl Fn(&TextRun<'_>, f32) -> Vec2) -> Self {
        // A whole point, so a label laid out in the column does not wrap by a rounding of its own width.
        let widest = rows.iter().map(|(label, _)| size(&TextRun::new(label.as_str()), f32::INFINITY).x).fold(0.0, f32::max).ceil();
        let label = widest.min((width - gap).max(0.0) / 2.0);
        let value = (width - gap - label).max(0.0);
        let heights = rows.iter().map(|(name, text)| size(&cell(name), label).y.max(size(&cell(text), value).y)).collect();
        DetailRows { label, value, gap, heights }
    }

    /// The height of the rows.
    pub(super) fn height(&self) -> f32 {
        self.heights.iter().sum::<f32>() + self.gap * self.heights.len().saturating_sub(1) as f32
    }

    /// Paints `rows` from the top of `room`, the labels in `ink`, and says where each row stands.
    pub(super) fn paint(&self, painter: &ContentPainterCx<'_>, rows: &[(String, String)], room: Rect, ink: StyleColor, rtl: bool) -> Vec<Detail> {
        let mut top = room.min.y;
        painter.with_draw(|draw| {
            rows.iter()
                .zip(&self.heights)
                .map(|((label, value), height)| {
                    let rect = Rect::from_min_size(pos2(room.min.x, top), vec2(room.width(), *height));
                    let line = Flow::new(rect, rtl);
                    let _ = draw.text(line.span(0.0, self.label), &cell(label).color(ink));
                    let _ = draw.text(line.span(self.label + self.gap, self.value), &cell(value));
                    top += height + self.gap;
                    Detail { text: spoken(label, value), rect }
                })
                .collect()
        })
    }
}

/// `points` in `unit`, with the unit; in points for a unit that is no length.
pub(super) fn length(units: &Units, unit: UnitKind, points: f32) -> String {
    let inches = f64::from(points) / UnitKind::POINTS_PER_INCH;
    match unit.per_inch(UnitKind::POINTS_PER_INCH) {
        Some(per_inch) => units.show(unit, inches * per_inch),
        None => units.show(UnitKind::Points, f64::from(points)),
    }
}

/// A dimension's number.
pub(super) fn number(text: &str) -> TextRun<'_> {
    TextRun::new(text).role(TypeRole::Caption)
}

/// The line of a dimension from `from` to `to`, with a tick `tick` long across each end.
pub(super) fn dimension_line(draw: &Draw<'_>, from: Pos2, to: Pos2, tick: f32, color: StyleColor) {
    let across = (to - from).normalized().rot90() * tick / 2.0;
    for (a, b) in [(from, to), (from - across, from + across), (to - across, to + across)] {
        draw.stroke_path(vec![a, b], StrokeWidth::Thin, color);
    }
}
