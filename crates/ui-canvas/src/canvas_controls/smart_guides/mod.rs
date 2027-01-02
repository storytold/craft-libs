//! `SmartGuides`: the alignment lines and distances shown while something moves, a canvas control that only paints
//! (20.6). It has no parts, so a press never lands on it.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use crate::canvas::{CanvasRulers, CanvasSpace, canvas_space};
use crate::contract::{Common, Component, Cx, MeasureCx, PaintUi, Role};
use crate::primitives::{ContentPainterCx, Dashes, PaintShape, Rule, Span, StrokeWidth, TextRun, dashed};
use crate::runtime::env::{Env, Units};
use crate::style::{ComponentStyle, DataColor, RuleLook, RuleWidth, StyleColor, StyleCx, TypeRole};
use craft_behavior::geometry::{EqualGap, SnapLine};
use craft_behavior::kurbo::{Point, Rect as DocRect};
use craft_behavior::{Axis, Metrics, Sense};
use craft_theme::{Rgba, contrast_ratio};
use egui::emath::GuiRounding as _;
use egui::{Color32, Pos2, Rect, Response, Vec2};

/// An alignment line of [`SmartGuides`], in document coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct SmartLine {
    /// One end of the line.
    pub a: Point,
    /// The other end of the line.
    pub b: Point,
    /// An extension from an object's edge to a distance: dashed.
    pub extension: bool,
    /// An extension drawn in dots as wide as a line with gaps as wide, in place of the theme's dashes.
    pub dotted: bool,
}

impl SmartLine {
    /// A solid line from `a` to `b`.
    pub const fn new(a: Point, b: Point) -> Self {
        Self { a, b, extension: false, dotted: false }
    }

    /// The line of `line` the host draws for a snap: a line with no span runs across `visible`.
    pub fn of(line: &SnapLine, visible: DocRect) -> SmartLine {
        let visible = visible.abs();
        if line.along == Axis::Y {
            let (y0, y1) = line.span.unwrap_or((visible.y0, visible.y1));
            SmartLine::new(Point::new(line.position, y0), Point::new(line.position, y1))
        } else {
            let (x0, x1) = line.span.unwrap_or((visible.x0, visible.x1));
            SmartLine::new(Point::new(x0, line.position), Point::new(x1, line.position))
        }
    }

    /// The same line as a dashed extension.
    #[must_use]
    pub const fn dashed(mut self) -> Self {
        self.extension = true;
        self.dotted = false;
        self
    }

    /// The same line as a dotted extension: dots as wide as a line, gaps as wide as the dots (a measured distance's
    /// extensions).
    #[must_use]
    pub const fn dotted(mut self) -> Self {
        self.extension = true;
        self.dotted = true;
        self
    }
}

/// A distance of [`SmartGuides`]: a line with end caps and a label, in document coordinates.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Measure {
    /// One end of the distance.
    pub a: Point,
    /// The other end of the distance.
    pub b: Point,
    /// The app's text in place of the distance in the canvas's units.
    pub label: Option<String>,
    /// An equal gap ([`Measure::gap`]): open arrowheads in place of end caps, the label beside the line instead of
    /// on it.
    pub gap: bool,
    /// Open arrowheads in place of the end caps at `a` and at `b`, pointing at that end
    /// ([`Measure::with_start_arrowhead`], [`Measure::with_end_arrowhead`]).
    start_arrowhead: bool,
    end_arrowhead: bool,
}

impl Measure {
    /// The distance from `a` to `b`, labelled in the canvas's ruler units (`24 px`) along the axis it runs more
    /// along.
    pub fn new(a: Point, b: Point) -> Self {
        Self { a, b, label: None, gap: false, start_arrowhead: false, end_arrowhead: false }
    }

    /// The line across an equal gap of a move ([`SnapTargets::equal_gaps`](craft_behavior::geometry::SnapTargets::equal_gaps)),
    /// an arrow with an open head at each end pointing outwards, its label beside it: below a line that runs across the
    /// screen, left of one that runs down it.
    pub fn gap(gap: &EqualGap) -> Self {
        let (a, b) = gap.ends();
        Self { a, b, label: None, gap: true, start_arrowhead: false, end_arrowhead: false }
    }

    /// The same distance with an open arrowhead in place of the end cap at `a`, its tip on `a`, pointing at it: a
    /// distance that runs to the canvas edge there.
    #[must_use]
    pub fn with_start_arrowhead(mut self) -> Self {
        self.start_arrowhead = true;
        self
    }

    /// The same distance with an open arrowhead in place of the end cap at `b`, its tip on `b`, pointing at it.
    #[must_use]
    pub fn with_end_arrowhead(mut self) -> Self {
        self.end_arrowhead = true;
        self
    }

    /// The same distance labelled `label`.
    #[must_use]
    pub fn labelled(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// The label: the app's, else the distance in the unit of the axis the measure runs more along.
    fn text(&self, rulers: &CanvasRulers, numbers: &Units) -> String {
        if let Some(label) = &self.label {
            return label.clone();
        }
        let (ruler, from, to) =
            if (self.b.x - self.a.x).abs() >= (self.b.y - self.a.y).abs() { (rulers.x, self.a.x, self.b.x) } else { (rulers.y, self.a.y, self.b.y) };
        ruler.format(numbers, from.max(to), from.min(to), ruler.kind.decimals())
    }
}

/// The style of the smart guides.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct SmartGuidesStyle {
    /// Padding, the least size and the gap between parts.
    #[style(metrics)]
    #[style(closed = "it is shown over the whole canvas and draws where the view puts the document")]
    metrics: Metrics,
    /// Lines, distances and the labels' fill, unless the app gives a colour.
    pub smart: StyleColor,
    /// The moving object's bounds.
    pub bounds: StyleColor,
    /// Label text on a dark fill and on a light one; the one that contrasts more with the fill is used.
    pub ink_dark: StyleColor,
    /// The second label ink `ink_dark` is compared with: `text.normal`.
    pub ink_light: StyleColor,
    /// The width of the guide lines, in points: `stroke.thin`.
    pub width: f32,
    /// An extension's dashes and the gaps between them: the theme's dash pattern, as the guides draw.
    pub dash: f32,
    /// The gap between an extension's dashes: `stroke.dash_gap`.
    pub gap: f32,
    /// The end caps of a distance.
    pub cap: f32,
    /// The legs of an equal gap's arrowheads, at 45 degrees to the line.
    pub head: f32,
    /// How deep an arrowhead at a distance's end is, and half as wide: its legs at 45 degrees to the line.
    pub end_head: f32,
    /// Left of a distance's label text, inside its fill.
    pub pad_start: f32,
    /// Right of a distance's label text, inside its fill: `size.tag.pad_end`.
    pub pad_end: f32,
    /// Above and below a distance's label text, inside its fill: `space.gap.tight`.
    pub pad_y: f32,
    /// From an equal gap's line to its label.
    pub beside: f32,
    /// The least height of a distance's label.
    pub label_height: f32,
    /// Between the line through a distance's middle and the left edge of its label.
    pub label_gap: f32,
    /// The side of the square left out of each corner of a label, in whole physical pixels.
    pub notch: f32,
    /// The label's text size as a share of the caption's, so the text is the theme's tag text size.
    pub text_scale: f32,
}

/// The alignment lines and distances an app shows while something moves (Smart Guides and Alt distances).
///
/// Paint only: the app computes what aligns and how far apart things are. A [`SmartLine`] is a thin line in the smart
/// guide colour, an extension is dashed or dotted, a [`Measure`] has end caps and a label (the distance in the canvas's
/// ruler units unless the app gives the text, at the theme's tag text size with tabular figures, so labels of as many
/// digits are as wide) beside its middle on a square fill with the theme's tag notch left out of each corner.
/// [`color`](Self::color) replaces the colour (an app's "Smart Guide Color" preference); the label text stays dark or
/// light, whichever contrasts more with it. [`bounds`](Self::bounds) outlines the moving object. Not in the
/// accessibility tree: they
/// are hints during a gesture, whose result the moved object's own value reports.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(canvas_control, content_painter)]
pub struct SmartGuides<'a> {
    #[common]
    common: Common,
    lines: &'a [SmartLine],
    measures: &'a [Measure],
    /// The colour of the lines and distances, in place of the theme's smart guide colour.
    #[prop]
    color: Option<DataColor>,
    /// The document bounds of the object being moved, drawn as an outline under the lines.
    #[prop]
    bounds: Option<DocRect>,
    /// The guides of the canvas that publishes `space`, shown by the canvas itself over its body from outside it (its
    /// body's snapped lines).
    #[prop(name = "on_canvas", vis = "pub(crate)")]
    space: Option<CanvasSpace>,
}

impl<'a> SmartGuides<'a> {
    /// Paints the complete control in the supplied canvas space and style.
    pub(crate) fn paint_in(
        &self,
        painter: &crate::primitives::ContentPainterCx<'_>,
        space: &crate::canvas::CanvasSpace,
        style: &SmartGuidesStyle,
        env: &Env,
    ) {
        let view = &space.view;
        painter.with_draw(|draw| {
            if let Some(bounds) = self.bounds {
                draw.stroke(&PaintShape::Polygon(view.quad(bounds).to_vec()), StrokeWidth::Thin, style.bounds);
            }
        });
        paint_lines(painter, space, self.lines, style, self.color);
        paint_measures(painter, space, self.measures, style, self.color, &env.units());
    }

    /// Shows `lines` and `measures`; both are in document coordinates.
    pub fn new(lines: &'a [SmartLine], measures: &'a [Measure]) -> Self {
        SmartGuides { common: Common::new(), lines, measures, color: None, bounds: None, space: None }
    }
}

/// Where the label of a distance whose middle is `middle` goes, `size` points large: beside the middle, its left edge
/// `label_gap` right of a line drawn up through the middle, and on a level line through it, centred on that line and
/// at least `label_height` tall, with as many physical pixels above the line as below. Every edge is on a pixel edge.
fn label_rect(middle: Pos2, size: Vec2, style: &SmartGuidesStyle, ppp: f32) -> egui::Rect {
    let ppp = ppp.max(f32::EPSILON);
    let line = RuleWidth::Points(style.width).pixels(ppp);
    // The centre of a line through `v` (physical pixels), snapped as `Rule` snaps it.
    let centre = |v: f32| if line % 2.0 == 1.0 { v.floor() + 0.5 } else { v.round() };
    let (x, y) = (centre(middle.x * ppp), centre(middle.y * ppp));
    let need = (size.y * ppp).ceil();
    let mut height = need.max((style.label_height * ppp).round());
    // The same parity as the line, so the line runs through the middle of the label.
    if height % 2.0 != line % 2.0 {
        height += if height - 1.0 >= need { -1.0 } else { 1.0 };
    }
    let left = x + line / 2.0 + (style.label_gap * ppp).round();
    let top = y - height / 2.0;
    egui::Rect::from_min_size(Pos2::new(left, top), Vec2::new((size.x * ppp).ceil(), height)) / ppp
}

/// The line loop of [`SmartGuides`]'s paint: a rule per line, an extension dashed. The tool host paints the snapped
/// lines through it outside a canvas body, where `SmartGuides` paints nothing.
pub(crate) fn paint_lines(
    painter: &ContentPainterCx<'_>,
    space: &CanvasSpace,
    lines: &[SmartLine],
    style: &SmartGuidesStyle,
    color: Option<DataColor>,
) {
    let fill = color.map_or(style.smart.egui(), |color| color.0);
    let ppp = painter.pixels_per_point();
    let line = RuleLook { color: fill, width: RuleWidth::Points(style.width) };
    for smart in lines {
        let (a, b) = (space.view.to_screen(smart.a), space.view.to_screen(smart.b));
        if smart.dotted {
            painter.painter.extend(Rule::dotted(&line, a, b, style.width, ppp));
        } else if smart.extension {
            painter.painter.extend(dashed(&[a, b], Dashes::new(style.dash, style.gap), style.width, fill, painter.painter.clip_rect()));
        } else if space.whole_pixel_smart_lines() {
            painter.painter.extend(Rule::shapes(&line, a, b, ppp));
        } else {
            painter.painter.extend(line_on_edge(&line, a, b, ppp));
        }
    }
}

/// The solid line from `a` to `b`, centred on its document position: a level or upright line one physical pixel wide is
/// drawn on the two pixels it reaches into, each as strong as the share of the line on it, so what is under it shows
/// through. On a pixel boundary, where a layer's edge lies, that is half on each side; on a pixel's middle it is that
/// one pixel, opaque. [`Rule::shapes`] would put it opaque on one pixel wherever it lies. A slanted line, a wider one
/// and any other scale than one pixel per point are drawn as [`Rule::shapes`] draws them.
fn line_on_edge(line: &RuleLook, a: Pos2, b: Pos2, ppp: f32) -> Vec<egui::Shape> {
    /// How far (points) the ends of a level or upright line may be apart across it: the view's rounding.
    const STRAIGHT: f32 = 0.01;
    let one_to_one = (ppp - 1.0).abs() < f32::EPSILON && line.width.pixels(ppp) < 1.5;
    let (level, upright) = ((a.y - b.y).abs() < STRAIGHT, (a.x - b.x).abs() < STRAIGHT);
    if !one_to_one || level == upright {
        return Rule::shapes(line, a, b, ppp);
    }
    // The line's near side, the pixel it lies in, and how much of the line reaches into the next one.
    let near = if level { a.y } else { a.x } - 0.5;
    let pixel = near.floor();
    let next = near - pixel;
    [(pixel + 0.5, 1.0 - next), (pixel + 1.5, next)]
        .into_iter()
        // A share too small to show is the view's rounding.
        .filter(|(_, share)| *share > STRAIGHT)
        .flat_map(|(middle, share)| {
            let (from, to) = if level { (Pos2::new(a.x, middle), Pos2::new(b.x, middle)) } else { (Pos2::new(middle, a.y), Pos2::new(middle, b.y)) };
            Rule::shapes(&RuleLook { color: line.color.gamma_multiply(share), width: line.width }, from, to, ppp)
        })
        .collect()
}

/// `rect` (on whole physical pixels) as square-cornered rects that leave out a square of `notch` physical pixels,
/// rounded to whole pixels, at each corner: a middle band across the full width and a band above and below it between
/// the notches. They don't overlap, so a translucent fill stays even, and their edges lie on pixel edges, so no edge
/// is antialiased.
fn notched(rect: Rect, notch: f32, ppp: f32) -> Vec<Rect> {
    // At most half of each side, in whole physical pixels, so an odd side doesn't put a band edge on a half pixel.
    let half = |side: f32| (side * ppp / 2.0).floor() / ppp;
    let notch = (notch.round() / ppp).min(half(rect.width())).min(half(rect.height()));
    if notch <= 0.0 {
        return vec![rect];
    }
    let (x0, x1, y0, y1) = (rect.min.x, rect.max.x, rect.min.y, rect.max.y);
    vec![
        Rect::from_min_max(Pos2::new(x0 + notch, y0), Pos2::new(x1 - notch, y0 + notch)),
        Rect::from_min_max(Pos2::new(x0, y0 + notch), Pos2::new(x1, y1 - notch)),
        Rect::from_min_max(Pos2::new(x0 + notch, y1 - notch), Pos2::new(x1 - notch, y1)),
    ]
}

/// The distance loop of [`SmartGuides`]'s paint: a line per measure with end caps and its label on a notched square fill
/// beside its middle, or for an equal gap no caps and the label beside the line. The tool host paints the measures a tool added
/// through it.
pub(crate) fn paint_measures(
    painter: &ContentPainterCx<'_>,
    space: &CanvasSpace,
    measures: &[Measure],
    style: &SmartGuidesStyle,
    color: Option<DataColor>,
    numbers: &Units,
) {
    if measures.is_empty() {
        return;
    }
    let view = &space.view;
    let fill = color.map_or(style.smart.egui(), |color| color.0);
    let ppp = painter.pixels_per_point();
    let line = RuleLook { color: fill, width: RuleWidth::Points(style.width) };
    let ink = if contrast(fill, style.ink_dark) >= contrast(fill, style.ink_light) { style.ink_dark } else { style.ink_light };
    let rulers = space.rulers();
    painter.with_draw(|draw| {
        for measure in measures {
            let (a, b) = (view.to_screen(measure.a), view.to_screen(measure.b));
            painter.painter.extend(Rule::shapes(&line, a, b, ppp));
            let along = (b - a).normalized();
            if !measure.gap {
                let cap = Vec2::new(-along.y, along.x) * (style.cap / 2.0);
                let heads = [measure.start_arrowhead, measure.end_arrowhead].map(|head| head && along != Vec2::ZERO);
                for (end, head) in [a, b].into_iter().zip(heads) {
                    if !head {
                        painter.painter.extend(Rule::shapes(&line, end - cap, end + cap, ppp));
                    }
                }
                painter.painter.extend(arrowheads(&line, a, b, heads, style.end_head, ppp));
            } else if along != Vec2::ZERO {
                let (tip_a, tip_b) = gap_arrow_tips(a, b, ppp);
                let reach = (style.head * std::f32::consts::FRAC_1_SQRT_2).min((tip_b - tip_a).length() / 2.0);
                painter.painter.extend(arrowheads(&line, tip_a, tip_b, [true; 2], reach, ppp));
            }
            let text = measure.text(&rulers, numbers);
            let run = TextRun::spans(vec![Span::new(text.as_str()).tabular()]).role(TypeRole::Caption).size_scale(style.text_scale).color(ink);
            let layout = draw.layout(&run, f32::INFINITY);
            let size = layout.size() + Vec2::new(style.pad_start + style.pad_end, 2.0 * style.pad_y);
            let middle = a.lerp(b, 0.5);
            let pill = if !measure.gap { label_rect(middle, size, style, ppp) } else { gap_pill(a, b, size, style.beside, ppp) };
            for part in notched(pill, style.notch, ppp) {
                painter.painter.rect_filled(part, 0.0, fill);
            }
            draw.galley(Pos2::new(pill.min.x + style.pad_start, pill.center().y - layout.size().y / 2.0), &layout);
        }
    });
}

/// The least height of a label beside a vertical equal gap, in points.
const GAP_LABEL_HEIGHT: f32 = 19.0;

/// Where the tips of an equal gap's arrowheads go for a gap from `a` to `b`: half a physical pixel inside each end, so
/// the tips and the stroke's corners stay on the gap's own rows or columns and no arrow pixel lands on the objects. A gap
/// shorter than a pixel gets less, a quarter of its length at most, so the tips stay apart and keep the gap's direction.
/// The caller caps the heads' reach at half the distance between the tips, so the legs end inside the gap too.
fn gap_arrow_tips(a: Pos2, b: Pos2, ppp: f32) -> (Pos2, Pos2) {
    let along = (b - a).normalized();
    let inset = (0.5 / ppp.max(f32::EPSILON)).min((b - a).length() / 4.0);
    (a + along * inset, b - along * inset)
}

/// The label of an equal gap from `a` to `b`, `size` points large: beside the line, `beside` away from it, centred on
/// the gap's middle. Beside a vertical gap it is at least [`GAP_LABEL_HEIGHT`] tall; beside a horizontal one it keeps
/// its size.
fn gap_pill(a: Pos2, b: Pos2, size: Vec2, beside: f32, ppp: f32) -> egui::Rect {
    let middle = a.lerp(b, 0.5);
    if (b.x - a.x).abs() >= (b.y - a.y).abs() {
        egui::Rect::from_center_size(middle + Vec2::new(0.0, beside + size.y / 2.0), size).round_to_pixels(ppp)
    } else {
        let size = Vec2::new(size.x, size.y.max(GAP_LABEL_HEIGHT));
        egui::Rect::from_center_size(middle - Vec2::new(beside + size.x / 2.0, 0.0), size).round_to_pixels(ppp)
    }
}

/// The open heads of an arrow from `a` to `b` drawn as `line`, at the ends `ends` marks (`a`, `b`): two legs at 45
/// degrees to the line, each reaching `reach` points along it and as far across, their tip on the end and on the line
/// as [`Rule::shapes`] snaps it, pointing outwards.
fn arrowheads(line: &RuleLook, a: Pos2, b: Pos2, ends: [bool; 2], reach: f32, ppp: f32) -> Vec<egui::Shape> {
    let ppp = ppp.max(f32::EPSILON);
    let physical = line.width.pixels(ppp);
    // Across the line, where `Rule::shapes` puts it: an odd physical width on a pixel centre, an even one on an edge.
    let snap = |v: f32| (if physical % 2.0 == 1.0 { (v * ppp).floor() + 0.5 } else { (v * ppp).round() }) / ppp;
    let level = (a.y - b.y).abs() <= (a.x - b.x).abs();
    let on_line = |p: Pos2| if level { Pos2::new(p.x, snap(p.y)) } else { Pos2::new(snap(p.x), p.y) };
    let along = (b - a).normalized();
    let across = Vec2::new(-along.y, along.x);
    let stroke = egui::Stroke::new(physical / ppp, line.color);
    let mut shapes = Vec::new();
    for ((tip, inward), _) in [(on_line(a), along), (on_line(b), -along)].into_iter().zip(ends).filter(|(_, end)| *end) {
        for side in [across, -across] {
            shapes.push(egui::Shape::line_segment([tip, tip + (inward + side) * reach], stroke));
        }
    }
    shapes
}

fn contrast(fill: Color32, ink: StyleColor) -> f64 {
    let rgba = |color: Color32| Rgba(color.to_array());
    contrast_ratio(rgba(ink.egui()), rgba(fill))
}

impl Component for SmartGuides<'_> {
    const ROLE: Role = Role::None;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const INPUT: craft_behavior::Input = craft_behavior::Input::Display;
    const SHOWS_LABEL: bool = false;
    const OVERLAYS: bool = false;
    type Style = SmartGuidesStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, _: SmartGuidesStyleKey) -> SmartGuidesStyle {
        let tokens = cx.tokens;
        SmartGuidesStyle {
            metrics: Metrics::new(),
            smart: cx.color(tokens.color.data.magenta),
            bounds: cx.color(tokens.color.overlay.line),
            ink_dark: cx.color(tokens.color.text.on_picture),
            ink_light: cx.color(tokens.color.text.normal),
            width: tokens.stroke.thin,
            dash: tokens.stroke.dash,
            gap: tokens.stroke.dash_gap,
            cap: tokens.space.gap.tight,
            head: tokens.space.gap.inline,
            end_head: tokens.space.gap.inline,
            pad_start: tokens.size.tag.pad_start,
            pad_end: tokens.size.tag.pad_end,
            pad_y: tokens.space.gap.tight,
            beside: tokens.space.gap.item + tokens.stroke.thin,
            label_height: tokens.size.control.sm,
            label_gap: tokens.space.gap.item,
            notch: tokens.size.tag.notch,
            text_scale: tokens.size.tag.text / tokens.typography.get(TypeRole::Caption).size.max(1.0),
        }
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::ZERO
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let Some(space) = self.space.or_else(|| canvas_space(&cx.env)) else { return };
        let painter = ui.content_painter(cx);
        self.paint_in(&painter, &space, cx.style, ui.env);
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}
