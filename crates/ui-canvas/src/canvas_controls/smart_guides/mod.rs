//! `SmartGuides`: the alignment lines and distances shown while something moves, a canvas control that only paints
//! (20.6). It has no parts, so a press never lands on it.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use crate::canvas::{CanvasRulers, canvas_space};
use crate::contract::{Common, Component, Cx, MeasureCx, Meta as _, PaintUi, Role};
use crate::primitives::{ContentPainterCx, Dashes, PaintShape, Rule, StrokeWidth, TextRun};
use crate::runtime::env::{Env, Units};
use crate::style::{ComponentStyle, DataColor, RuleLook, RuleWidth, StyleColor, StyleCx, TypeRole, UiTokens};
use craft_behavior::geometry::SnapLine;
use craft_behavior::kurbo::{Point, Rect as DocRect};
use craft_behavior::{Axis, CanvasView, Metrics, Sense};
use craft_theme::{Rgba, contrast_ratio};
use egui::emath::GuiRounding as _;
use egui::{Color32, CornerRadius, Pos2, Response, Shape, Stroke, Vec2};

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
}

impl SmartLine {
    /// A solid line from `a` to `b`.
    pub const fn new(a: Point, b: Point) -> Self {
        Self { a, b, extension: false }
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
    start_arrowhead: bool,
    end_arrowhead: bool,
}

impl Measure {
    /// The distance from `a` to `b`, labelled in the canvas's ruler units (`24 px`) along the axis it runs more
    /// along.
    pub fn new(a: Point, b: Point) -> Self {
        Self { a, b, label: None, start_arrowhead: false, end_arrowhead: false }
    }

    /// Replace the tick at `a` with an open arrowhead pointing towards that end.
    #[must_use]
    pub fn with_start_arrowhead(mut self) -> Self {
        self.start_arrowhead = true;
        self
    }

    /// Replace the tick at `b` with an open arrowhead pointing towards that end.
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
    #[style(metrics)]
    metrics: Metrics,
    /// Lines, distances and the labels' fill, unless the app gives a colour.
    smart: StyleColor,
    /// The moving object's bounds.
    bounds: StyleColor,
    /// Label text on a dark fill and on a light one; the one that contrasts more with the fill is used.
    ink_dark: StyleColor,
    ink_light: StyleColor,
    width: f32,
    /// An extension's dashes and the gaps between them: the theme's dash pattern, as the guides draw.
    dash: f32,
    gap: f32,
    /// The end caps of a distance.
    cap: f32,
    /// Around a distance's label.
    pad: Vec2,
    radius: CornerRadius,
}

/// The alignment lines and distances an app shows while something moves (Smart Guides and Alt distances).
///
/// Paint only: the app computes what aligns and how far apart things are. A [`SmartLine`] is a thin line in the smart
/// guide colour, an extension is dashed, a [`Measure`] has end caps and a label on a pill (the distance in the
/// canvas's ruler units unless the app gives the text). [`color`](Self::color)
/// replaces the colour (an app's "Smart Guide Color" preference); the label text stays dark or light, whichever
/// contrasts more with it. [`bounds`](Self::bounds) outlines the moving object. Not in the accessibility tree: they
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
}

impl<'a> SmartGuides<'a> {
    /// Paints the complete control in the supplied canvas space and scoped component style.
    pub(crate) fn paint_in(
        &self,
        painter: &crate::primitives::ContentPainterCx<'_>,
        space: &crate::canvas::CanvasSpace,
        style: &crate::style::StyleCx<'_>,
        env: &Env,
    ) {
        let style = Self::style(style, self.style_key());
        let view = &space.view;
        let fill = self.color.map_or(style.smart.egui(), |color| color.0);
        let ppp = painter.pixels_per_point();
        let line = RuleLook { color: fill, width: RuleWidth::Points(style.width) };
        painter.with_draw(|draw| {
            if let Some(bounds) = self.bounds {
                draw.stroke(&PaintShape::Polygon(view.quad(bounds).to_vec()), StrokeWidth::Thin, style.bounds);
            }
            paint_lines(painter, view, self.lines, &style, self.color);
            let ink = if contrast(fill, style.ink_dark) >= contrast(fill, style.ink_light) { style.ink_dark } else { style.ink_light };
            let (rulers, numbers) = (space.rulers(), env.units());
            for measure in self.measures {
                let (a, b) = (view.to_screen(measure.a), view.to_screen(measure.b));
                painter.painter.extend(Rule::shapes(&line, a, b, ppp));
                let along = (b - a).normalized();
                let cap = Vec2::new(-along.y, along.x) * (style.cap / 2.0);
                for (end, inward, arrowhead) in [(a, along, measure.start_arrowhead), (b, -along, measure.end_arrowhead)] {
                    if arrowhead && along != Vec2::ZERO {
                        painter.painter.add(arrowhead_at(end, inward, fill, ppp));
                    } else {
                        painter.painter.extend(Rule::shapes(&line, end - cap, end + cap, ppp));
                    }
                }
                let text = measure.text(&rulers, &numbers);
                let run = TextRun::new(text.as_str()).role(TypeRole::Caption).color(ink);
                let layout = draw.layout(&run, f32::INFINITY);
                let pill = egui::Rect::from_center_size(a.lerp(b, 0.5), layout.size() + 2.0 * style.pad).round_to_pixels(ppp);
                painter.painter.rect_filled(pill, style.radius, fill);
                let at: Pos2 = pill.center() - layout.size() / 2.0;
                draw.galley(at, &layout);
            }
        });
    }

    /// Shows `lines` and `measures`; both are in document coordinates.
    pub fn new(lines: &'a [SmartLine], measures: &'a [Measure]) -> Self {
        SmartGuides { common: Common::new(), lines, measures, color: None, bounds: None }
    }
}

/// One open stroke keeps both sides of the arrow joined at the exact projected end.
fn arrowhead_at(tip: Pos2, inward: Vec2, color: Color32, pixels_per_point: f32) -> Shape {
    let hairline = RuleWidth::Hairline.points(pixels_per_point);
    let half_span = 4.0 * hairline;
    let base = tip + inward * half_span;
    let across = Vec2::new(-inward.y, inward.x) * half_span;
    Shape::line(vec![base - across, tip, base + across], Stroke::new(hairline, color))
}

/// The line loop of [`SmartGuides`]'s paint: a rule per line, an extension dashed. The tool host paints the snapped
/// lines through it outside a canvas body, where `SmartGuides` paints nothing.
pub(crate) fn paint_lines(
    painter: &ContentPainterCx<'_>,
    view: &CanvasView,
    lines: &[SmartLine],
    style: &SmartGuidesStyle,
    color: Option<DataColor>,
) {
    let fill = color.map_or(style.smart.egui(), |color| color.0);
    let ppp = painter.pixels_per_point();
    let line = RuleLook { color: fill, width: RuleWidth::Points(style.width) };
    for smart in lines {
        let (a, b) = (view.to_screen(smart.a), view.to_screen(smart.b));
        if smart.extension {
            painter.dashed(&[a, b], Dashes::new(style.dash, style.gap), StrokeWidth::Thin, fill);
        } else {
            painter.painter.extend(Rule::shapes(&line, a, b, ppp));
        }
    }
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
            bounds: cx.color(tokens.color.accent.solid),
            ink_dark: cx.color(tokens.color.text.on_strong),
            ink_light: cx.color(tokens.color.text.normal),
            width: tokens.stroke.thin,
            dash: tokens.stroke.dash,
            gap: tokens.stroke.dash_gap,
            cap: tokens.space.gap.tight,
            pad: Vec2::new(tokens.space.pad.control, tokens.space.gap.tight),
            radius: UiTokens::corner(tokens.shape.radius.control),
        }
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::ZERO
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let Some(space) = canvas_space(&cx.env) else { return };
        let painter = ui.content_painter(cx);
        self.paint_in(&painter, &space, &painter.style_cx(), ui.env);
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}
