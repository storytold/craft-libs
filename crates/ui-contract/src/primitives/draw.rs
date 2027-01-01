//! `Draw`: what a component paints content with. It takes only `StyleColor` or `DataColor`.

use super::FlagMark;
use super::content::{DocRun, DocText, FaceRun};
use super::plan_text::{MarkKind, PlanText};
use super::record::PaintRecord;
use super::rule::{RectSide, RuleKind};
use super::surface::{Surface, shrink_radius};
use super::text::{TextEnv, TextLayout, TextRun};
use crate::fonts::document::DocumentFaces;
use crate::fonts::stack_facts;
use crate::fonts::{FaceBytes, FaceState, FontRef};
use crate::runtime::egui::{LayerId, areas, memory};
use crate::style::{Corners, DataColor, Ink, StyleColor, SurfaceKind, SurfaceStyle, TypeRole, UiTokens, ink_color, rule_look, surface_style};
use craft_i18n::Direction;
use craft_theme::Srgba;
use egui::emath::{GuiRounding as _, Rot2, TSTransform};
use egui::epaint::{CircleShape, RectShape};
use egui::{Color32, CornerRadius, Painter, Pos2, Rangef, Rect, Shape, Stroke, StrokeKind, TextureId, Vec2};
use std::cell::RefCell;
use std::sync::Arc;

/// The "no colour" diagonal of a well stops this share of the well's height short of its edges.
const NONE_DIAGONAL_INSET: f32 = 0.15;

/// The round well's own, larger inset: the diagonal's ends sit well inside the circle, clear of its edge.
const NONE_DISC_DIAGONAL_INSET: f32 = 0.25;

/// The most times a mark is scaled down to fit the room it is painted in.
const MARK_FITS: usize = 4;

/// The share of a pixel a mark may lie outside its room: what the arithmetic from points to pixels is off by.
const PIXEL_SLACK: f32 = 0.01;

/// Where a mark goes along one axis of its room, in physical pixels. A line of text is painted from a whole pixel, which
/// egui rounds its origin to.
struct PixelFit {
    /// The whole pixel the mark's origin is at: the nearest one to the middle of the room that keeps the mark inside it.
    origin: f32,
    /// Whether the room holds the mark painted from `origin`.
    fits: bool,
    /// The factor that brings the mark to the pixels the room has for it, a pixel at least: 1 for a mark that fits.
    shrink: f32,
}

impl PixelFit {
    /// The place in `room` of a mark that covers `ink` when its origin is at 0.
    fn new(room: Rangef, ink: Rangef) -> Self {
        let middle = (room.center() - ink.center()).round();
        let first = (room.min - ink.min - PIXEL_SLACK).ceil();
        let last = (room.max - ink.max + PIXEL_SLACK).floor();
        if first <= last {
            return Self { origin: middle.clamp(first, last), fits: true, shrink: 1.0 };
        }
        let size = ink.span();
        Self { origin: middle, fits: false, shrink: ((size - (first - last)).max(1.0) / size).min(1.0) }
    }

    /// The origin of the mark and the pixels it is cut to, for this place of `ink` in `room`. A mark that fits keeps its
    /// place and is not cut. One that does not is cut to the whole pixels inside `room`, or to the pixel that holds its
    /// middle where it has none. A renderer rounds each edge of a clip rect to the nearest pixel, so `room` itself could
    /// let a neighboring pixel show, or none.
    fn cut(&self, room: Rangef, ink: Rangef) -> (f32, Rangef) {
        if self.fits {
            return (self.origin, Rangef::new(room.min.floor(), room.max.ceil()));
        }
        let (first, last) = ((room.min - PIXEL_SLACK).ceil(), (room.max + PIXEL_SLACK).floor());
        let middle = room.center().floor();
        let pixels = if first < last { Rangef::new(first, last) } else { Rangef::new(middle, middle + 1.0) };
        (Self::new(pixels, ink).origin, pixels)
    }
}

/// The corners of the polygon a round well's checkerboard is cut to.
const DISC_CHECKER_CORNERS: usize = 32;

/// How far a layer's zoom may be from 1 before its text is laid out again at the zoomed size: closer, the stretch is
/// below a device pixel on a long label.
const SHARP_SCALE_TOLERANCE: f32 = 1e-3;

/// The galley of a layout as a layer paints it, and the factor on the layout's sizes it is laid out at.
pub(crate) type Painted = (Arc<egui::Galley>, f32);

/// The galley of `layout` as `layer` paints it, and the factor on the layout's sizes it is laid out at. On a zoomed
/// layer the text is laid out at the size it shows at and shrunk back, so it stays sharp.
pub(super) fn painted_on(ctx: &egui::Context, layer: LayerId, layout: &TextLayout) -> Painted {
    let scale = areas::layer_to_screen(ctx, layer).scaling;
    (scale.is_finite() && scale > 0.0 && (scale - 1.0).abs() > SHARP_SCALE_TOLERANCE)
        .then(|| super::text::galley_at_scale(ctx, &layout.galley, layout.order.as_ref(), scale, layout.starts_right))
        .flatten()
        .map_or_else(|| (layout.galley.clone(), 1.0), |galley| (galley, scale))
}

/// What a swatch well shows.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum WellFill {
    /// A colour.
    Color(Srgba),
    /// The mixed mark: the values differ.
    Mixed,
    /// The mixed mark as a question mark in `text.muted`: the values differ.
    Question,
    /// The mixed mark as a black question mark on a white well, painted as data so it reads the same in every theme:
    /// the values differ. An inactive part shows the [`WellFill::Question`] look instead, as its data colours all
    /// paint as the one disabled fill.
    QuestionOnWhite,
    /// The sunken "no colour" diagonal in `status.bad`.
    None,
    /// The sunken well with no mark: the base of a swatch icon.
    Empty,
}

/// The mark a well shows for a mixed value: the dash, or a question mark.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MixedMark {
    /// A dash across the middle of the well.
    #[default]
    Dash,
    /// A question mark in the middle of the well.
    Question,
    /// A black question mark on a white well, whatever the theme: a host whose picker opens a mixed value at white
    /// shows the well it starts from.
    QuestionOnWhite,
}

impl MixedMark {
    /// The well of a mixed value with this mark.
    pub const fn fill(self) -> WellFill {
        match self {
            MixedMark::Dash => WellFill::Mixed,
            MixedMark::Question => WellFill::Question,
            MixedMark::QuestionOnWhite => WellFill::QuestionOnWhite,
        }
    }

    /// The well of `color`, or of a mixed value with this mark for `None`.
    pub fn well(self, color: Option<Srgba>) -> WellFill {
        color.map_or(self.fill(), WellFill::Color)
    }
}

impl From<Option<Srgba>> for WellFill {
    /// A colour, or the mixed mark for no colour of its own.
    fn from(color: Option<Srgba>) -> WellFill {
        color.map_or(WellFill::Mixed, WellFill::Color)
    }
}

/// A shape `Draw::fill` and `Draw::stroke` paint.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum PaintShape {
    /// A rect with corners.
    Rect(Rect, CornerRadius),
    /// A circle.
    Circle(Pos2, f32),
    /// A closed polygon, convex or not, whose edges don't cross.
    Polygon(Vec<Pos2>),
    /// An open path.
    Path(Vec<Pos2>),
}

impl PaintShape {
    /// Where `Draw::stroke` puts the shape's stroke.
    fn stroke_place(&self) -> StrokePlace {
        match self {
            PaintShape::Rect(..) => StrokePlace::Inside,
            PaintShape::Circle(..) => StrokePlace::Outside,
            PaintShape::Polygon(_) | PaintShape::Path(_) => StrokePlace::Centre,
        }
    }
}

/// Where a stroke lies against the edge of a closed shape (`Rect`, `Circle`, `Polygon`); an open `Path` always strokes
/// on its centre line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrokePlace {
    /// Wholly inside the edge, so the shape keeps its outer size.
    Inside,
    /// Centred on the edge.
    Centre,
    /// Wholly outside the edge, so the stroke covers nothing the shape covers.
    Outside,
}

/// A line width from the theme, so content never picks a literal one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum StrokeWidth {
    /// One physical pixel.
    Hairline,
    /// `stroke.thin`.
    Thin,
    /// `stroke.medium`.
    Medium,
    /// `stroke.thick`.
    Thick,
    /// `stroke.heavy`.
    Heavy,
}

impl StrokeWidth {
    /// The width in points on a display of `pixels_per_point`: the one place a named width becomes a number.
    #[doc(hidden)]
    pub fn points(self, tokens: &UiTokens, pixels_per_point: f32) -> f32 {
        let stroke = &tokens.stroke;
        match self {
            StrokeWidth::Hairline => 1.0 / pixels_per_point.max(f32::EPSILON),
            StrokeWidth::Thin => stroke.thin,
            StrokeWidth::Medium => stroke.medium,
            StrokeWidth::Thick => stroke.thick,
            StrokeWidth::Heavy => stroke.heavy,
        }
    }
}

/// A line width the data gives (a path's thickness, a pen size), in screen points: the caller maps a document width
/// through its view first. `Draw::stroke` and `Draw::dashed` take one beside the named [`StrokeWidth`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DataWidth(f32);

impl DataWidth {
    /// A width of `points`.
    pub const fn points(points: f32) -> Self {
        DataWidth(points)
    }
}

/// The width of a stroke: a named theme width or one from the document.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum DataStrokeWidth {
    /// A width the theme names.
    Named(StrokeWidth),
    /// A width the document gives.
    Data(DataWidth),
}

impl From<StrokeWidth> for DataStrokeWidth {
    fn from(width: StrokeWidth) -> Self {
        DataStrokeWidth::Named(width)
    }
}

impl DataStrokeWidth {
    /// The width with a document width multiplied by `scale` (a view's zoom); a theme width stays as the theme names
    /// it.
    pub fn scaled(self, scale: f32) -> Self {
        match self {
            DataStrokeWidth::Data(DataWidth(points)) => DataStrokeWidth::Data(DataWidth(points * scale)),
            named @ DataStrokeWidth::Named(_) => named,
        }
    }
}

impl From<DataWidth> for DataStrokeWidth {
    fn from(width: DataWidth) -> Self {
        DataStrokeWidth::Data(width)
    }
}

/// The colour of a stroke: a theme colour or one from the data.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum StrokeColor {
    /// A colour the theme gives.
    Theme(StyleColor),
    /// A colour the data gives (a chart series, a pen colour).
    Data(DataColor),
}

impl From<StyleColor> for StrokeColor {
    fn from(color: StyleColor) -> Self {
        StrokeColor::Theme(color)
    }
}

impl From<DataColor> for StrokeColor {
    fn from(color: DataColor) -> Self {
        StrokeColor::Data(color)
    }
}

/// The lengths of a dashed stroke, in points along the path.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Dashes {
    /// The length of one dash.
    pub dash: f32,
    /// The length of the gap after a dash.
    pub gap: f32,
    /// How far along the pattern the path starts (animates marching ants).
    pub phase: f32,
}

impl Dashes {
    /// Dashes of `dash` with gaps of `gap`, starting at the pattern's beginning.
    pub fn new(dash: f32, gap: f32) -> Self {
        Dashes { dash, gap, phase: 0.0 }
    }

    /// Dashes of `length` with gaps of the same length, starting at the pattern's beginning.
    pub fn even(length: f32) -> Self {
        Dashes { dash: length, gap: length, phase: 0.0 }
    }

    /// The pattern advanced by `phase` points.
    pub fn phase(mut self, phase: f32) -> Self {
        self.phase = phase;
        self
    }
}

/// What a `Draw` reads from the env of the component it paints for.
#[derive(Clone, Copy)]
#[doc(hidden)]
pub struct DrawEnv<'a> {
    pub tokens: &'a UiTokens,
    pub direction: Direction,
    pub ink: Ink,
    /// The shape used to paint the layout's flagged spans.
    pub mark: FlagMark,
}

/// How a `Draw` paints colours from data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DataMode {
    /// As they are.
    Full,
    /// At `Opacity::DISABLED`, for a component that paints its Disabled state: the data can't be used now but is
    /// still what it is, so each colour keeps its hue.
    Dimmed,
    /// In the theme's disabled fill, for an inactive part (a switched-off clip): the data is off.
    Inactive,
}

impl DataMode {
    /// The mode of a component painting in `state`: `Dimmed` in its Disabled state, which step 12 gives a disabled
    /// component that is not faded as a whole.
    pub(crate) fn of(state: &crate::style::StateSet) -> Self {
        if state.is_disabled() { DataMode::Dimmed } else { DataMode::Full }
    }

    /// A colour from data as this mode paints it.
    pub(crate) fn color(self, tokens: &UiTokens, color: Color32) -> Color32 {
        self.map(crate::style::rgba_color(tokens.color.state.disabled_fill), color)
    }

    /// Maps every colour of `shape` (fills, strokes, mesh vertices, glyphs) as [`Self::color`] maps one.
    pub(crate) fn shape(self, tokens: &UiTokens, shape: &mut Shape) {
        if self == DataMode::Full {
            return;
        }
        let inactive = crate::style::rgba_color(tokens.color.state.disabled_fill);
        egui::epaint::shape_transform::adjust_colors(shape, move |color| *color = self.map(inactive, *color));
    }

    /// The one mapping, with `inactive` the theme's disabled fill. `Color32::PLACEHOLDER` passes through, so a
    /// galley's fallback ink still resolves when it is painted.
    fn map(self, inactive: Color32, color: Color32) -> Color32 {
        match self {
            _ if color == Color32::PLACEHOLDER => color,
            DataMode::Full => color,
            DataMode::Dimmed => color.gamma_multiply(craft_theme::Opacity::DISABLED),
            DataMode::Inactive => inactive,
        }
    }
}

/// The content-paint API `PaintUi::draw` gives.
pub struct Draw<'a> {
    painter: &'a Painter,
    record: &'a RefCell<PaintRecord>,
    env: DrawEnv<'a>,
    data: DataMode,
    /// The paragraph direction of text: the env's direction unless the caller sets the interface's.
    text_direction: Direction,
    /// Paints for a part (`PaintUi::draw_part`): a run it cuts is the part's, not the component's tooltip text.
    part: bool,
    /// The component painting, whose eviction drops the meshes [`Draw::kept_mesh`] keeps; `None` outside a
    /// component's paint.
    owner: Option<egui::Id>,
}

impl<'a> Draw<'a> {
    #[doc(hidden)]
    pub fn new(painter: &'a Painter, record: &'a RefCell<PaintRecord>, env: DrawEnv<'a>) -> Self {
        Draw { painter, record, env, data: DataMode::Full, text_direction: env.direction, part: false, owner: None }
    }

    /// The same painter painting for a part: the text it cuts is the part's.
    pub(crate) fn for_part(mut self) -> Self {
        self.part = true;
        self
    }

    /// The same painter painting for the component `owner`: the meshes it keeps go when `owner` is evicted.
    pub(crate) fn owned_by(mut self, owner: egui::Id) -> Self {
        self.owner = Some(owner);
        self
    }

    /// The same painter with `direction` as the paragraph direction of its text, while `env.direction` stays the
    /// flow that icons and surfaces mirror with.
    pub(crate) fn text_direction(mut self, direction: Direction) -> Self {
        self.text_direction = direction;
        self
    }

    /// The same painter painting data colours in `data`.
    pub(crate) fn data(mut self, data: DataMode) -> Self {
        self.data = data;
        self
    }

    /// The egui painter and the tokens this `Draw` paints with: what [`Glyph::paint`](super::Glyph::paint) takes.
    pub(crate) fn painter_and_tokens(&self) -> (&'a Painter, &'a UiTokens) {
        (self.painter, self.env.tokens)
    }

    fn text_env(&self) -> TextEnv<'a> {
        TextEnv {
            tokens: self.env.tokens,
            direction: self.text_direction,
            ink: ink_color(self.env.tokens, self.env.ink),
            fonts: stack_facts(self.painter.ctx()),
        }
    }

    /// A colour role of the scope's theme, for content that paints a state with no style of its own: a selected row in
    /// `draw.role(|c| c.state.selected)`, its text in `|c| c.text.on_selected`. It is the colour a style function
    /// gets from `cx.color(cx.tokens.color.…)` for the same role.
    pub fn role(&self, pick: impl FnOnce(&craft_theme::ColorTokens) -> craft_theme::Rgba) -> StyleColor {
        StyleColor(crate::style::rgba_color(pick(&self.env.tokens.color)))
    }

    #[doc(hidden)]
    pub fn width(&self, width: StrokeWidth) -> f32 {
        width.points(self.env.tokens, self.painter.pixels_per_point())
    }

    /// Lays `run` out in `rect`'s width and paints it placed in `rect`'s width by the run's alignment (Start at the
    /// reading start). A single line is centred vertically in a taller `rect`, so a label in a control or a row sits at
    /// the same place whatever the room; a wrapped run starts at the top. Records the elision and the first baseline.
    pub fn text(&self, rect: Rect, run: &TextRun<'_>) -> TextLayout {
        let (layout, at, painted) = self.place_text(rect, run, true);
        self.painted_galley(at, &layout, painted);
        layout
    }

    /// Lays the text of a row plan out in the `room` of its block ([`BlockExtent::room`](craft_behavior::BlockExtent::room))
    /// and paints it from the top of `rect`, the block's place, at the side its alignment says. It has the size and the
    /// lines of the block. The room is not taken from `rect`: the difference of two edges can be a little less, and break
    /// a line.
    pub fn plan_text(&self, rect: Rect, room: f32, text: &PlanText<'_>) -> TextLayout {
        let (layout, at, painted) = self.place_plan_text(rect, room, text, true);
        self.under_plan_text(at, &layout, text);
        self.painted_galley(at, &layout, painted);
        layout
    }

    /// Paints what lies behind the letters of `text`, whose `layout` stands at `at`: backgrounds, dotted lines and marks.
    pub(crate) fn under_plan_text(&self, at: Pos2, layout: &TextLayout, text: &PlanText<'_>) {
        if text.under.is_empty() && text.marks.is_empty() {
            return;
        }
        let tokens = self.env.tokens;
        let color = |color: craft_theme::Rgba| StyleColor(crate::style::rgba_color(color));
        if !text.under.is_empty() {
            let rects = layout.span_rects();
            for (span, background, dotted) in &text.under {
                for rect in rects.iter().filter(|(of, _)| of == span).map(|(_, rect)| rect.translate(at.to_vec2())) {
                    if let Some(tone) = background {
                        self.fill(&PaintShape::Rect(rect, CornerRadius::ZERO), color(tone.soft_fill(tokens)));
                    }
                    if let Some(tone) = dotted {
                        let look = crate::style::RuleLook {
                            color: color(tone.ink(tokens)).egui(),
                            width: crate::style::RuleWidth::Points(tokens.stroke.thin),
                        };
                        let y = rect.bottom() - tokens.stroke.thin / 2.0;
                        self.dotted_rule_with(&look, Pos2::new(rect.left(), y), Pos2::new(rect.right(), y), 2.0 * tokens.stroke.thin);
                    }
                }
            }
        }
        for ((_, kind), rect) in text.mark_rects(layout) {
            let rect = rect.translate(at.to_vec2());
            let shape = PaintShape::Rect(rect, CornerRadius::ZERO);
            match kind {
                MarkKind::Match => self.fill(&shape, color(tokens.color.state.r#match)),
                MarkKind::CurrentMatch => {
                    self.fill(&shape, color(tokens.color.state.match_current));
                    self.stroke(&shape, StrokeWidth::Thin, color(tokens.color.text.normal));
                }
                MarkKind::Located => {
                    self.fill(&shape, color(tokens.color.accent.soft));
                    let line = rect.with_min_y(rect.bottom() - self.width(StrokeWidth::Heavy));
                    self.fill(&PaintShape::Rect(line, CornerRadius::ZERO), color(tokens.color.accent.indicator));
                }
            }
        }
    }

    /// `text` laid out in `room`, where [`plan_text`](Self::plan_text) paints it; `sharp` is that of
    /// [`place_text`](Self::place_text).
    pub(crate) fn place_plan_text(&self, rect: Rect, room: f32, text: &PlanText<'_>, sharp: bool) -> (TextLayout, Pos2, Option<Painted>) {
        let run = &text.run;
        let layout = run.layout(self.painter.ctx(), &self.text_env(), room);
        let (x, painted) = self.placed_x(rect, &layout, run.align, self.text_direction == Direction::Rtl && !run.ltr, sharp);
        (layout, Pos2::new(x, rect.top()), painted)
    }

    /// `run` laid out in `rect`'s width, where `text` paints it, and its galley at the layer's zoom where finding the place
    /// took it. `sharp` says whether the caller paints it laid out again at a layer's zoom, as [`galley`](Self::galley)
    /// does, or paints the layout itself.
    pub(crate) fn place_text(&self, rect: Rect, run: &TextRun<'_>, sharp: bool) -> (TextLayout, Pos2, Option<Painted>) {
        let layout = run.layout(self.painter.ctx(), &self.text_env(), rect.width());
        let (x, painted) = self.placed_x(rect, &layout, run.align, self.text_direction == Direction::Rtl && !run.ltr, sharp);
        let spare = if layout.galley.rows.len() <= 1 { (rect.height() - layout.size().y).max(0.0) } else { 0.0 };
        (layout, Pos2::new(x, rect.top() + spare / 2.0), painted)
    }

    /// Where `layout` of `run` starts in `rect`'s width: the free room shared out by the run's alignment, the reading
    /// start being the right edge in a right-to-left paragraph.
    pub fn text_x(&self, rect: Rect, run: &TextRun<'_>, layout: &TextLayout) -> f32 {
        self.run_x(rect, run, layout).0
    }

    /// [`text_x`](Self::text_x), and the galley of `layout` at the layer's zoom where finding the place took it.
    fn run_x(&self, rect: Rect, run: &TextRun<'_>, layout: &TextLayout) -> (f32, Option<Painted>) {
        self.placed_x(rect, layout, run.align, self.text_direction == Direction::Rtl && !run.ltr, true)
    }

    /// Where `layout` starts in `rect`'s width by `align`, painted `sharp` or not ([`place_text`](Self::place_text)). Text
    /// that starts at the right edge and whose glyphs reach past one edge of `rect` moves back by whole pixels, only as far
    /// as the room between the glyphs and the other edge. The edges are the pixel edges the renderers round `rect` to, and
    /// the glyphs are where egui draws them with its `round_text_to_pixels` on, as it is by default. A turned
    /// run does not run along `rect`'s width, so it does not move. Returns the galley it read the glyphs from as well, for
    /// [`painted_galley`](Self::painted_galley); `None` where it read none.
    fn placed_x(&self, rect: Rect, layout: &TextLayout, align: super::text::HAlign, rtl: bool, sharp: bool) -> (f32, Option<Painted>) {
        let x = rect.left() + (rect.width() - layout.size().x).max(0.0) * super::text::free_room_before(align, rtl);
        if !super::text::starts_right(align, rtl) || layout.rotation != 0.0 {
            return (x, None);
        }
        let to_pixels = self.to_pixels();
        let (galley, drawn) = if sharp { self.sharp(layout) } else { (layout.galley.clone(), 1.0) };
        let glyphs = super::text::drawn_range(&galley) * (to_pixels.scaling / drawn);
        let (origin, edges) = ((to_pixels * Pos2::new(x, 0.0)).x.round(), (to_pixels * rect).x_range());
        let before = origin + glyphs.min - edges.min.round();
        let after = edges.max.round() - origin - glyphs.max;
        let taken = |from: f32, short: f32| (-short - PIXEL_SLACK).ceil().min((from + PIXEL_SLACK).floor()).max(0.0);
        let moved = taken(after, before) - taken(before, after);
        let x = if moved == 0.0 { x } else { (to_pixels.inverse() * Pos2::new(origin + moved, 0.0)).x };
        (x, Some((galley, drawn)))
    }

    /// From the points of this layer to the pixels of the screen.
    fn to_pixels(&self) -> TSTransform {
        let ctx = self.painter.ctx();
        let to_screen = areas::layer_to_screen(ctx, self.painter.layer_id());
        let to_screen = if to_screen.is_valid() && to_screen.scaling > 0.0 { to_screen } else { TSTransform::IDENTITY };
        TSTransform::from_scaling(ctx.pixels_per_point()) * to_screen
    }

    /// Paints a one-line `run` as `text` does, with the middle of its lowercase letters (the x-height) on the middle
    /// of `rect`'s height. A chevron or icon centred on the same rect then sits on the text's centre line.
    pub fn text_on_centre_line(&self, rect: Rect, run: &TextRun<'_>) -> TextLayout {
        let layout = run.layout(self.painter.ctx(), &self.text_env(), rect.width());
        let small = Some(crate::style::LetterCase::AsWritten);
        let letters = TextRun { spans: vec![super::text::Span::new("x")], rotation: 0.0, case: small, ..run.clone() }.layout(
            self.painter.ctx(),
            &self.text_env(),
            f32::INFINITY,
        );
        let (x, painted) = self.run_x(rect, run, &layout);
        self.painted_galley(Pos2::new(x, rect.center().y - letters.galley.mesh_bounds.center().y), &layout, painted);
        layout
    }

    /// Paints a one-line `run` as `text` does, on the baseline of a line of `line` centred on the middle of `rect`'s
    /// height ([`line_baseline`](Self::line_baseline)): a field's unit, in a smaller role than the field's text, sits
    /// on the text's baseline.
    pub fn text_on_line(&self, rect: Rect, run: &TextRun<'_>, line: TypeRole) -> TextLayout {
        self.text_on_line_at(rect, run, line, 1.0)
    }

    /// [`text_on_line`](Self::text_on_line) for a line whose text is set at `scale` times its role's size, as a text
    /// look's `scale` sets it.
    #[doc(hidden)]
    pub fn text_on_line_at(&self, rect: Rect, run: &TextRun<'_>, line: TypeRole, scale: f32) -> TextLayout {
        let layout = run.layout(self.painter.ctx(), &self.text_env(), rect.width());
        let (x, painted) = self.run_x(rect, run, &layout);
        let baseline = super::text::line_baseline(self.painter.ctx(), &self.text_env(), line, scale, rect.center().y);
        self.painted_galley(Pos2::new(x, baseline - layout.first_baseline), &layout, painted);
        layout
    }

    /// The baseline of a control's line of `role` whose centre line lies at `centre`: every text in the line sits on
    /// it, whatever its face or size (`text::line_baseline`).
    pub fn line_baseline(&self, centre: f32, role: TypeRole) -> f32 {
        super::text::line_baseline(self.painter.ctx(), &self.text_env(), role, 1.0, centre)
    }

    /// [`line_baseline`](Self::line_baseline) for a line of text set in `look`.
    pub fn look_baseline(&self, centre: f32, look: &crate::style::TextLook) -> f32 {
        let line = self.layout(&TextRun::new("x").look(look), f32::INFINITY);
        centre - line.size().y / 2.0 + line.first_baseline
    }

    /// Records the screen y `center` as the component's line, which a row label beside it lines up with. The text the
    /// component paints then sets no baseline: a slider's captions stand under its track.
    pub fn line_center(&self, center: f32) {
        self.record.borrow_mut().line_center = Some(center);
    }

    /// Lays `text` out in `rect`'s width and paints it top aligned, its block placed in `rect` by `text.align` (Start
    /// and End swap sides under right-to-left). Each run keeps its own font, size and colour; a disabled component's
    /// runs paint at `Opacity::DISABLED`, as `data_fill` does.
    pub fn doc(&self, rect: Rect, text: &DocText<'_>) -> TextLayout {
        let text = DocText { wrap: Some(rect.width()), ..*text };
        let layout = text.layout(self.painter.ctx(), self.env.tokens, self.text_direction);
        let anchored = super::text::anchored_at_start(layout.galley.clone());
        let layout = layout.with_galley(anchored);
        let (x, painted) = self.placed_x(rect, &layout, text.align, self.text_direction == Direction::Rtl, true);
        // The runs' colours are data.
        if self.data == DataMode::Dimmed {
            self.faded(craft_theme::Opacity::DISABLED, |draw| draw.painted_galley(Pos2::new(x, rect.top()), &layout, painted));
        } else {
            self.painted_galley(Pos2::new(x, rect.top()), &layout, painted);
        }
        layout
    }

    /// Paints `run` in its document face with the start of its first baseline at `start`, and returns its layout, whose
    /// top lies at `start.y - layout.first_baseline` ([`FaceRun`] says how the face, its fallback and the size are
    /// chosen). `load` gives the face's bytes and index, which the caller holds, the first time `run.key` is drawn while
    /// the face is kept; a `None` leaves the run in the interface face. The paragraph is left to right. A disabled
    /// component's run paints at `Opacity::DISABLED`, as `doc` does.
    pub fn face_run(&self, start: Pos2, run: &FaceRun<'_>, load: impl FnOnce() -> Option<FaceBytes>) -> TextLayout {
        let ctx = self.painter.ctx();
        let font = match DocumentFaces::over_interface(ctx, run.key, load) {
            FaceState::Ready(font) => font,
            _ => FontRef::proportional(),
        };
        let runs = [DocRun::new(run.text, font, run.drawn_size(ctx), run.color)];
        let layout = DocText::new(&runs).layout(ctx, self.env.tokens, Direction::Ltr);
        let at = Pos2::new(start.x, start.y - layout.first_baseline);
        if self.data == DataMode::Dimmed {
            self.faded(craft_theme::Opacity::DISABLED, |draw| draw.galley(at, &layout));
        } else {
            self.galley(at, &layout);
        }
        layout
    }

    /// Lays `run` out in `max_width` without painting it: the one text layout path for painters that measure before
    /// they paint (the same layout `text` paints with).
    pub fn layout(&self, run: &TextRun<'_>, max_width: f32) -> TextLayout {
        run.layout(self.painter.ctx(), &self.text_env(), max_width)
    }

    /// The width of `run` at its readable least ([`TextRun::READABLE_CHARACTERS`]).
    pub(crate) fn least_width(&self, run: &TextRun<'_>) -> f32 {
        run.least(self.painter.ctx(), &self.text_env()).width
    }

    /// Records that the face dropped its label, so the component's tooltip text does not count it.
    pub fn drop_label(&self) {
        self.record.borrow_mut().label_dropped = true;
    }

    /// Paints a laid-out run at `pos`. Records the first baseline and, when the layout cut text, the full text, as
    /// `text` does.
    pub fn galley(&self, pos: Pos2, layout: &TextLayout) {
        self.painted_galley(pos, layout, None);
    }

    /// Paints as [`galley`](Self::galley) does, with the galley `painted` that finding the place of `layout` took on this
    /// layer; `None` lays it out at the layer's zoom here.
    fn painted_galley(&self, pos: Pos2, layout: &TextLayout, painted: Option<Painted>) {
        let mut record = self.record.borrow_mut();
        record.baseline.get_or_insert(pos.y + layout.first_baseline);
        if layout.elided && !self.part && record.elided.is_none() {
            record.elided = Some(layout.full().to_owned());
        }
        drop(record);
        // A run cut to nothing (an elided label in no room) has no glyphs, and egui gives it NaN bounds.
        if !layout.galley.mesh_bounds.is_finite() {
            return;
        }
        let ink = ink_color(self.env.tokens, self.env.ink);
        let (galley, scale) = painted.unwrap_or_else(|| self.sharp(layout));
        let galley = super::text::note_painted(self.painter.ctx(), galley, layout);
        // The marks lie under the letters as painted, whose rows a zoom can place elsewhere than the layout's.
        let flagged = (!layout.flags.is_empty()).then(|| galley.clone());
        let mut shape = egui::epaint::TextShape::new(Pos2::new(pos.x * scale, pos.y * scale), galley, ink);
        if layout.rotation != 0.0 {
            shape = shape.with_angle_and_anchor(layout.rotation, egui::Align2::LEFT_TOP);
        }
        let mut shape = Shape::Text(shape);
        if scale != 1.0 {
            shape.transform(egui::emath::TSTransform::from_scaling(1.0 / scale));
        }
        self.painter.add(shape);
        if let Some(galley) = flagged {
            let flags: Vec<_> =
                layout.flags.iter().map(|(range, tone)| (range.clone(), crate::style::rgba_color(tone.ink(self.env.tokens)))).collect();
            let (mark, width) = (self.env.mark, self.env.tokens.stroke.thin);
            super::flag_mark::paint_flags_at_scale(self.painter, pos, layout.rotation, (&galley, scale), &flags, mark, width);
        }
    }

    /// The galley of `layout` as this layer paints it ([`painted_on`]).
    fn sharp(&self, layout: &TextLayout) -> Painted {
        painted_on(self.painter.ctx(), self.painter.layer_id(), layout)
    }

    /// Paints a flag mark with the document stroke's colour and width, inheriting clipping and data opacity.
    pub fn flag_mark(&self, a: Pos2, b: Pos2, mark: FlagMark, width: impl Into<DataStrokeWidth>, color: impl Into<StrokeColor>) {
        let stroke = self.line(width.into(), color.into());
        super::paint_flag_mark(self.painter, a, b, mark, stroke.color, stroke.width);
    }

    /// Paints a shared handle in `state`, inheriting this draw's clipping and opacity.
    pub fn handle(&self, look: &crate::style::HandleLook, shape: super::HandleShape, center: Pos2, state: &crate::style::StateSet) {
        let mut shapes = super::Handle::shapes(look, shape, center, state);
        for shape in &mut shapes {
            self.data.shape(self.env.tokens, shape);
        }
        self.painter.extend(shapes);
    }

    /// Paints `icon` centred in `rect`, in the colour or ink the spec names, mirrored under right-to-left when it is
    /// directional, with its badge at the bottom-trailing corner.
    pub fn icon(&self, rect: Rect, icon: &super::IconSpec<'_>) {
        let color = icon.color_in(self.env.tokens);
        let side = rect.width().min(rect.height());
        let square = Rect::from_center_size(rect.center(), Vec2::splat(side));
        match icon.source {
            super::IconSource::Swatch(_) | super::IconSource::NoColorSwatch => {
                // The mixed or theme-decided colour keeps its dash.
                let fill =
                    if let super::IconSource::Swatch(color) = icon.source { color.map_or(WellFill::Mixed, WellFill::Color) } else { WellFill::None };
                self.swatch_well(square, CornerRadius::ZERO, fill);
                self.paint(&PaintShape::Rect(square, CornerRadius::ZERO), None, Some(Stroke::new(self.width(StrokeWidth::Thin), color)));
                return;
            }
            super::IconSource::DiscSwatch(_) | super::IconSource::NoColorDisc => {
                let fill = if let super::IconSource::DiscSwatch(color) = icon.source {
                    color.map_or(WellFill::Mixed, WellFill::Color)
                } else {
                    WellFill::None
                };
                self.swatch_disc_well(square, fill);
                let edge = Stroke::new(self.width(StrokeWidth::Thin), color);
                self.paint_placed(&PaintShape::Circle(square.center(), side / 2.0), None, Some(edge), StrokePlace::Inside);
                return;
            }
            super::IconSource::Initial(letter) => {
                self.initial(rect, letter, StyleColor(color));
                return;
            }
            super::IconSource::Glyph(glyph) => glyph.paint_draw(self, square, color, super::icon::glyph_mirrored(glyph, icon, self.env.direction)),
            _ => {
                super::icon::paint(self.painter, self.env.tokens, self.env.direction, rect, icon, self.data != DataMode::Full, self.env.ink.on_fill())
            }
        }
        match icon.badge {
            Some(super::IconMark::Dot(badge)) => {
                let radius = self.env.tokens.size.handle.sm / 2.0;
                let centre = if self.env.direction == Direction::Rtl {
                    square.left_bottom() + Vec2::new(radius, -radius)
                } else {
                    square.right_bottom() - Vec2::splat(radius)
                };
                let ring = Stroke::new(self.width(StrokeWidth::Thin), color);
                self.paint(&PaintShape::Circle(centre, radius), Some(self.data_color(badge)), Some(ring));
            }
            Some(super::IconMark::Bar { color: bar, weight }) => {
                // The bar lies inside the square at its bottom, so it never leaves the icon's box.
                let thickness = weight.unwrap_or_else(|| self.width(StrokeWidth::Thick)).clamp(0.0, side.max(0.0));
                let strip = Rect::from_min_max(Pos2::new(square.min.x, square.max.y - thickness), square.max);
                self.data_fill(&PaintShape::Rect(strip, CornerRadius::ZERO), bar);
            }
            None => {}
        }
    }

    /// Paints `icon` as `icon` does, in the data colour `color` in place of the icon's own colour or ink: an icon drawn in
    /// document content. The colour paints as `data_fill` paints one (dimmed or inactive with the component).
    pub fn data_icon(&self, rect: Rect, icon: &super::IconSpec<'_>, color: DataColor) {
        self.icon(rect, &icon.clone().data_color(DataColor::new(self.data_color(color))));
    }

    /// `letter` in caption text centred in an outlined box that fills the square of `rect`'s shorter side.
    fn initial(&self, rect: Rect, letter: char, color: StyleColor) {
        let side = rect.width().min(rect.height());
        let square = Rect::from_center_size(rect.center(), Vec2::splat(side));
        let radius = UiTokens::corner(self.env.tokens.shape.radius.sm);
        let width = self.width(StrokeWidth::Thin);
        self.paint(&PaintShape::Rect(square.shrink(width / 2.0), radius), None, Some(Stroke::new(width, color.egui())));
        let run = TextRun::new(letter.to_string()).role(TypeRole::Caption).color(color);
        let layout = self.layout(&run, f32::INFINITY);
        self.galley(square.center() - layout.size() / 2.0, &layout);
    }

    /// Paints the auto-scroll mark of `look` at `anchor`.
    pub fn auto_scroll_mark(&self, look: &crate::style::AutoScrollMarkLook, anchor: Pos2) {
        self.painter.extend(super::AutoScrollMark::shapes(look, anchor));
    }

    /// Paints the app's own icon for the [mark](crate::style::marks) `name` in `rect`; `false` when the app gave none,
    /// so the caller draws the shared mark. A mark that points along the line flips in a right-to-left interface.
    pub fn own_mark(&self, name: &'static str, rect: Rect, color: impl Into<StrokeColor>) -> bool {
        let color = match color.into() {
            StrokeColor::Theme(color) => color.egui(),
            StrokeColor::Data(color) => self.data_color(color),
        };
        let mirrored = self.env.direction == Direction::Rtl && crate::style::marks::flips(name);
        super::icon::paint_own_mark(self.painter, self.env.tokens, rect, name, color, mirrored)
    }

    /// The check mark in `square`, or the app's own.
    pub fn check_mark(&self, square: Rect, color: StyleColor) {
        if !self.own_mark(crate::style::marks::CHECK, square, color) {
            self.stroke(&super::glyph::check(square), StrokeWidth::Medium, color);
        }
    }

    /// The dash of a mixed value across `square`, or the app's own mark.
    pub fn mixed_mark(&self, square: Rect, color: StyleColor) {
        if !self.own_mark(crate::style::marks::MIXED, square, color) {
            self.stroke(&super::glyph::dash(square), StrokeWidth::Medium, color);
        }
    }

    /// The dot of the radio or status [mark](crate::style::marks) `name` at `center` in a mark `side` points wide, or the
    /// app's own.
    pub fn dot_mark(&self, name: &'static str, center: Pos2, side: f32, color: StyleColor) {
        if !self.own_mark(name, Rect::from_center_size(center, Vec2::splat(side)), color) {
            self.fill(&super::glyph::dot(center, side), color);
        }
    }

    /// The filled ring of a chosen radio row at `center` in a mark `side` points wide, or the app's own: the size of the
    /// ring the other rows show ([`empty_radio_mark`](Self::empty_radio_mark)), so a column of marks stays even.
    pub fn filled_radio_mark(&self, center: Pos2, side: f32, color: StyleColor) {
        if !self.own_mark(crate::style::marks::RADIO, Rect::from_center_size(center, Vec2::splat(side)), color) {
            let ring = super::glyph::ring(center, side);
            self.fill(&ring, color);
            self.stroke(&ring, StrokeWidth::Thin, color);
        }
    }

    /// The ring of an empty radio mark at `center` in a mark `side` points wide, or the app's own.
    pub fn empty_radio_mark(&self, center: Pos2, side: f32, color: StyleColor) {
        if !self.own_mark(crate::style::marks::RADIO_EMPTY, Rect::from_center_size(center, Vec2::splat(side)), color) {
            self.stroke(&super::glyph::ring(center, side), StrokeWidth::Thin, color);
        }
    }

    /// Paints the reset mark of `look` centred on `center`: the dot while the value `differs`, else the ring; or the
    /// app's own icon for either.
    pub fn reset_mark(&self, look: &crate::style::ResetMarkLook, center: Pos2, differs: bool) {
        let name = if differs { crate::style::marks::RESET_DIFFERS } else { crate::style::marks::RESET_AT_DEFAULT };
        let square = Rect::from_center_size(center, Vec2::splat(look.diameter));
        let color = if differs { look.color } else { look.ring };
        if self.own_mark(name, square, color) {
            return;
        }
        self.painter.extend(super::ResetMark::shapes(look, center, differs));
    }

    /// Paints `marker` in `look`. A filled marker's fill is a data colour, painted as `data_fill` paints it.
    pub fn marker(&self, look: &crate::style::MarkerLook, marker: &super::Marker) {
        let marker = match marker.fill() {
            Some(color) => marker.with_fill(self.data_color(DataColor::new(color))),
            None => *marker,
        };
        self.painter.extend(marker.fill_shapes(look));
        // The app's icon takes the place of the ring and its halo.
        let square = Rect::from_center_size(marker.at(), Vec2::splat(2.0 * marker.outer_radius(look)));
        let color = if marker.is_selected() { look.selected } else { look.ring };
        if !self.own_mark(crate::style::marks::MARKER, square, color) {
            self.painter.extend(marker.ring_shapes(look));
        }
    }

    /// Paints the line of `kind` from `from` to `to`.
    pub fn rule(&self, kind: RuleKind, from: Pos2, to: Pos2) {
        let look = rule_look(self.env.tokens, kind);
        self.painter.extend(super::rule::Rule::shapes(&look, from, to, self.painter.pixels_per_point()));
    }

    /// Paints the line of `kind` along the `side` edge of `rect`, on the physical pixels just inside it
    /// (`Rule::edge`): a row's bottom rule, a cell's gridline, a strip's edge toward its neighbour.
    pub fn edge_rule(&self, kind: RuleKind, rect: Rect, side: RectSide) {
        let look = rule_look(self.env.tokens, kind);
        self.painter.extend(super::rule::Rule::edge(&look, rect, side, self.painter.pixels_per_point()));
    }

    /// Paints the line `look` along the `side` edge of `rect`, as `edge_rule` does: a rule in a component's own colour or
    /// width.
    pub fn edge_rule_with(&self, look: &crate::style::RuleLook, rect: Rect, side: RectSide) {
        self.painter.extend(super::rule::Rule::edge(look, rect, side, self.painter.pixels_per_point()));
    }

    /// Paints the scroll bar in `track` along `axis` for `span`, in the bar's `state` (`ScrollBar::shapes`;
    /// `CxCore::scroll_bar_state` gives it).
    pub fn scroll_bar(
        &self,
        look: &crate::style::ScrollBarLook,
        track: Rect,
        axis: craft_behavior::Axis,
        rtl: bool,
        span: &craft_behavior::ScrollSpan,
        state: &crate::style::StateSet,
    ) {
        self.painter.extend(super::ScrollBar::shapes(look, track, axis, rtl, span, state));
    }

    /// The width in points of the line `rule` paints for `kind`.
    pub fn rule_width(&self, kind: RuleKind) -> f32 {
        rule_look(self.env.tokens, kind).width.points(self.painter.pixels_per_point())
    }

    /// Paints the line `look` from `from` to `to`, snapped to physical pixels as `rule` is: a rule in a component's own
    /// colour or width.
    pub fn rule_with(&self, look: &crate::style::RuleLook, from: Pos2, to: Pos2) {
        self.painter.extend(super::rule::Rule::shapes(look, from, to, self.painter.pixels_per_point()));
    }

    /// Paints the line between two parts of a panel in `look` from `from` to `to`, its glow at most `room` points high
    /// on each side (`Rule::panel`). A component that paints one declares the reach as its `paint_outset`.
    pub fn panel_rule(&self, look: &crate::style::PanelRuleLook, from: Pos2, to: Pos2, room: f32) {
        self.painter.extend(super::rule::Rule::panel(look, from, to, room, self.painter.pixels_per_point()));
    }

    /// Paints the line `look` from `from` to `to` as dots `gap` points apart (`Rule::dotted`): a dotted line.
    pub fn dotted_rule_with(&self, look: &crate::style::RuleLook, from: Pos2, to: Pos2, gap: f32) {
        self.painter.extend(super::rule::Rule::dotted(look, from, to, gap, self.painter.pixels_per_point()));
    }

    /// Paints the line `look` from `from` to `to` as ticks `across` points long, `gap` points apart (`Rule::ticks`):
    /// a grip's row of marks.
    pub fn ticked_rule_with(&self, look: &crate::style::RuleLook, from: Pos2, to: Pos2, gap: f32, across: f32) {
        self.painter.extend(super::rule::Rule::ticks(look, from, to, gap, across, self.painter.pixels_per_point()));
    }

    /// Paints `count` upright ticks of `look` centred on `centre`, side by side on a level line, `gap` points apart and
    /// `across` points tall (`Rule::ticks`): a grip's row of marks, `count` of them at every display scale.
    pub fn grip_ticks(&self, look: &crate::style::RuleLook, centre: Pos2, count: u16, gap: f32, across: f32) {
        let ppp = self.painter.pixels_per_point().max(f32::EPSILON);
        let (side, gap_px) = (look.width.pixels(ppp), (gap * ppp).round().max(1.0));
        // The run `Rule::ticks` fits exactly `count` marks into: their sides, the gaps between them and the one free
        // pixel it keeps.
        let length = f32::from(count) * side + f32::from(count.saturating_sub(1)) * gap_px + 1.0;
        let half = egui::vec2(length / ppp / 2.0, 0.0);
        self.ticked_rule_with(look, centre - half, centre + half, gap, across);
    }

    /// Paints a surface of `kind` (tracks, plot wells).
    pub fn surface(&self, rect: Rect, kind: SurfaceKind, corners: Corners) {
        let style = surface_style(self.env.tokens, kind);
        let mut shapes = Surface::shapes(&style, None, rect, corners, self.env.direction, self.painter.pixels_per_point());
        super::fit_to_frame(self.painter.ctx(), self.painter.layer_id(), &mut shapes);
        self.painter.extend(shapes);
    }

    /// Paints the edge alone of a surface of `kind` over `rect`, with no shadow or fill: a floating window draws its
    /// edge again over its content, which covers it where it reaches the window's sides.
    pub fn surface_edge(&self, rect: Rect, kind: SurfaceKind) {
        let mut style = surface_style(self.env.tokens, kind);
        style.shadow = None;
        style.fill = egui::Color32::TRANSPARENT;
        self.painter.extend(Surface::shapes(&style, None, rect, Corners::All, self.env.direction, self.painter.pixels_per_point()));
    }

    /// Paints a surface of an already resolved `style` (a kind's look with one field changed, as a knob's round radius).
    pub fn surface_styled(&self, rect: Rect, style: &SurfaceStyle) {
        self.painter.extend(Surface::shapes(style, None, rect, Corners::All, self.env.direction, self.painter.pixels_per_point()));
    }

    /// Paints `look` over `rect` in `state`, as the paint step paints a component's surface: a part's own surface (an
    /// indicator's well) keeps the kind's edge and bevel. Returns the rect inside the edge, where content painted over
    /// the surface (a bar's fill) starts, so it never covers the edge.
    pub fn surface_look(&self, rect: Rect, look: &crate::style::SurfaceLook, state: &crate::style::StateSet) -> Rect {
        let ppp = self.painter.pixels_per_point();
        self.painter.extend(surface_look_shapes(self.env.tokens, look, state, rect, self.env.direction, self.env.ink, ppp));
        look.content_rect(self.env.tokens, state, rect, ppp)
    }

    /// Fills `shape`.
    pub fn fill(&self, shape: &PaintShape, color: StyleColor) {
        self.paint(shape, Some(color.egui()), None);
    }

    /// Strokes `shape` at a theme width or a width from the document, in a theme colour or a colour from data (a
    /// chart series, a curve). A data colour paints as `data_fill` paints it. A rect strokes inside its edge, a circle
    /// outside it and a polygon on it; [`stroke_placed`](Self::stroke_placed) picks the place.
    pub fn stroke(&self, shape: &PaintShape, width: impl Into<DataStrokeWidth>, color: impl Into<StrokeColor>) {
        self.stroke_placed(shape, shape.stroke_place(), width, color);
    }

    /// Move an open path into the painter with the same theme and data stroke as an ordinary path.
    pub fn stroke_path(&self, points: Vec<Pos2>, width: impl Into<DataStrokeWidth>, color: impl Into<StrokeColor>) {
        self.painter.add(Shape::line(points, self.line(width.into(), color.into())));
    }

    /// Strokes `shape` as [`stroke`](Self::stroke) does, with the stroke `place`d against the shape's edge: an outline
    /// around a selected item that must not cover it strokes `Outside`.
    pub fn stroke_placed(&self, shape: &PaintShape, place: StrokePlace, width: impl Into<DataStrokeWidth>, color: impl Into<StrokeColor>) {
        self.paint_placed(shape, None, Some(self.line(width.into(), color.into())), place);
    }

    /// Fills `shape` with a colour from data (a swatch well, a layer label dot, an avatar). A component that paints its
    /// Disabled state fills at `Opacity::DISABLED`, keeping the colour's hue; a `Draw` for an inactive part
    /// (`PaintUi::draw_part`) fills with the theme's disabled fill instead.
    pub fn data_fill(&self, shape: &PaintShape, color: DataColor) {
        let fill = self.data_color(color);
        self.paint(shape, Some(fill), None);
    }

    /// Fills the polygons `pieces`, which tile one area edge to edge, as one mesh with no feathered edges, in a colour
    /// from data as `data_fill` paints it. Feathered pieces would each fade out along the edges they share, so a
    /// translucent fill would show a seam of what lies beneath along every shared edge; unfeathered triangles meet
    /// with no gap and no overlap.
    pub fn data_fill_tiled(&self, pieces: &[Vec<Pos2>], color: DataColor) {
        let fill = self.data_color(color);
        let mut mesh = egui::Mesh::default();
        for piece in pieces {
            mesh.append(super::kit::fill_polygon(piece, fill, 0.0));
        }
        if !mesh.is_empty() {
            self.painter.add(Shape::mesh(mesh));
        }
    }

    /// Fills the area a disc of `radius` swept along `points` covers (a brush stroke's footprint), with round joins
    /// and ends and each point painted once, so a translucent stroke shows no darker spots where its parts meet
    /// ([`fill_swept_disc`](super::kit::fill_swept_disc)).
    pub fn fill_swept_disc(&self, points: &[Pos2], radius: f32, color: StyleColor) {
        let mesh = super::kit::fill_swept_disc(points, radius, color.egui(), self.feather_reach());
        if !mesh.is_empty() {
            self.painter.add(Shape::mesh(mesh));
        }
    }

    /// Paints the part `uv` of `texture` (from `TextureCache` or a `TextureStore`) into `rect`, untinted. The picture
    /// is data: a disabled component paints it at `Opacity::DISABLED`, and a `Draw` for an inactive part fills `rect`
    /// with the theme's disabled fill instead, as `data_fill` does.
    pub fn texture(&self, rect: Rect, texture: TextureId, uv: Rect) {
        data_picture(self.painter, self.env.tokens, self.data, texture, rect, uv, CornerRadius::ZERO);
    }

    /// Paints `uv` of `texture` onto the clockwise quad `corners` (from `uv`'s top left), untinted, as data: a
    /// disabled component paints it at `Opacity::DISABLED`, and for an inactive part the quad is filled with the
    /// theme's disabled fill. A quad has square corners.
    pub fn texture_quad(&self, corners: [Pos2; 4], texture: TextureId, uv: Rect) {
        data_quad(self.painter, self.env.tokens, self.data, texture, corners, uv);
    }

    /// The texture for `key` from the `TextureCache` of the context this painter paints in, for [`texture`](Self::texture):
    /// `image()` is built on the first request only (see `TextureCache::texture`). A painter with no `egui::Context`
    /// of its own, such as a canvas tool's paint call, loads its pictures through here.
    pub fn cached_texture<K: std::hash::Hash + 'static>(&self, key: K, image: impl FnOnce() -> egui::ColorImage) -> TextureId {
        super::TextureCache::texture(self.painter.ctx(), key, image)
    }

    /// Paints `checker` over `rect` with corners `radius`, a light cell at the rect's top left. It shows through data,
    /// so it paints as the data over it: at `Opacity::DISABLED` for a disabled component, and for an inactive part as
    /// the theme's disabled fill, as `data_fill` does.
    pub fn checker(&self, checker: &super::Checker, rect: Rect, radius: CornerRadius) {
        data_checker(self.painter, self.env.tokens, self.data, checker, rect, radius);
    }

    /// Paints the well of a colour swatch over `well` with corners `radius`: the colour, over a checkerboard where it is
    /// translucent; else the empty well in `surface.sunken`, with a `text.muted` dash for `Mixed` or question mark for
    /// `Question`, a `status.bad`
    /// diagonal from the bottom start to the top end for `None`, and nothing for `Empty`. An `Option<Srgba>` is a
    /// colour or, for `None` (no colour of its own, or a mixed one), the dash. `QuestionOnWhite` paints a black question
    /// mark on a white well as data, the same in every theme; for an inactive part it paints as `Question`. `Swatch`, the
    /// square swatch icons and the paint chip paint their wells with it and add their own edges; the round swatch icons use
    /// [`swatch_disc_well`](Self::swatch_disc_well).
    pub fn swatch_well(&self, well: Rect, radius: CornerRadius, fill: impl Into<WellFill>) {
        self.well_of(&PaintShape::Rect(well, radius), well, None, fill.into(), |draw| draw.checker(&super::Checker::new(), well, radius));
    }

    /// The well of a mixed value: [`Self::swatch_well`] with `mark` centered in `room`, the part of `well` that nothing
    /// painted later covers. The mark keeps the size it has in a whole well, or is smaller where `room` holds less. A
    /// `room` with no area leaves the mark out.
    pub fn mixed_well_in(&self, well: Rect, radius: CornerRadius, mark: MixedMark, room: Rect) {
        self.well_of(&PaintShape::Rect(well, radius), well, Some(room), mark.fill(), |_| {});
    }

    /// [`Self::swatch_well`] over the circle that fills the square of `well`'s shorter side (a round label swatch): the
    /// same parts, the checkerboard cut to the circle and the `None` diagonal kept inside it.
    pub fn swatch_disc_well(&self, well: Rect, fill: impl Into<WellFill>) {
        let radius = well.width().min(well.height()) / 2.0;
        let center = well.center();
        let bounds = Rect::from_center_size(center, Vec2::splat(2.0 * radius));
        self.well_of(&PaintShape::Circle(center, radius), bounds, None, fill.into(), |draw| {
            let corners: Vec<Pos2> = (0..DISC_CHECKER_CORNERS)
                .map(|i| center + Vec2::angled(i as f32 * std::f32::consts::TAU / DISC_CHECKER_CORNERS as f32) * radius)
                .collect();
            data_polygon_checker(draw.painter, draw.env.tokens, draw.data, &super::Checker::new(), &corners, bounds.min);
        });
    }

    /// [`Self::swatch_well`] over the convex polygon `corners` (a honeycomb cell): the same parts, the checkerboard and
    /// the marks cut to the polygon.
    pub fn swatch_polygon_well(&self, corners: &[Pos2], fill: impl Into<WellFill>) {
        let bounds = Rect::from_points(corners);
        self.well_of(&PaintShape::Polygon(corners.to_vec()), bounds, None, fill.into(), |draw| {
            data_polygon_checker(draw.painter, draw.env.tokens, draw.data, &super::Checker::new(), corners, bounds.min);
        });
    }

    /// The parts of a swatch well in `shape` within `bounds`: the colour over the checkerboard `checker` paints where it
    /// is translucent, or the empty well with its mark. A mixed mark is centered in `room`, and in `bounds` for `None`.
    fn well_of(&self, shape: &PaintShape, bounds: Rect, room: Option<Rect>, fill: WellFill, checker: impl FnOnce(&Self)) {
        let colors = &self.env.tokens.color;
        let sunken = Some(crate::style::rgba_color(colors.surface.sunken));
        // An inactive part paints every data colour as the one disabled fill, so a black mark on a white well would
        // vanish into it: that part shows the themed question mark instead.
        let fill = match fill {
            WellFill::QuestionOnWhite if self.data == DataMode::Inactive => WellFill::Question,
            fill => fill,
        };
        match fill {
            WellFill::Color(color) => {
                if color.a < 1.0 {
                    checker(self);
                }
                self.data_fill(shape, DataColor::new(Color32::from(color)));
            }
            WellFill::Mixed => {
                self.paint(shape, sunken, None);
                let color = StyleColor(crate::style::rgba_color(colors.text.muted));
                let mut width = self.width(StrokeWidth::Medium);
                let (mut mark, mut own) = (bounds, bounds);
                if let Some(room) = room {
                    if !room.is_positive() {
                        return;
                    }
                    // `glyph::dash` is half as long as its rect is wide.
                    mark = Rect::from_center_size(room.center(), Vec2::new(bounds.width().min(2.0 * room.width()), room.height()));
                    own = Rect::from_center_size(room.center(), bounds.size().min(room.size()));
                    width = width.min(room.height());
                }
                if !self.own_mark(crate::style::marks::MIXED, own, color) {
                    self.paint(&super::glyph::dash(mark), None, Some(Stroke::new(width, color.egui())));
                }
            }
            WellFill::Question => {
                self.paint(shape, sunken, None);
                let run = TextRun::new("?").role(TypeRole::Caption).color(StyleColor(crate::style::rgba_color(colors.text.muted)));
                self.question(&run, bounds, room);
            }
            WellFill::QuestionOnWhite => {
                self.data_fill(shape, DataColor::new(Color32::from(Srgba::WHITE)));
                let ink = DataColor::new(self.data_color(DataColor::new(Color32::from(Srgba::BLACK))));
                let run = TextRun::new("?").role(TypeRole::Caption).data_color(ink);
                self.question(&run, bounds, room);
            }
            WellFill::None => {
                self.paint(shape, sunken, None);
                // A circle's diagonal stops further in, so its ends stay inside the edge.
                let inset = if matches!(shape, PaintShape::Circle(..)) { NONE_DISC_DIAGONAL_INSET } else { NONE_DIAGONAL_INSET };
                let inner = bounds.shrink(bounds.height() * inset);
                let (from, to) = if self.env.direction == Direction::Rtl {
                    (inner.right_bottom(), inner.left_top())
                } else {
                    (inner.left_bottom(), inner.right_top())
                };
                let mark = Stroke::new(self.width(StrokeWidth::Medium), crate::style::rgba_color(colors.status.bad.solid));
                self.paint(&PaintShape::Path(vec![from, to]), None, Some(mark));
            }
            WellFill::Empty => self.paint(shape, sunken, None),
        }
    }

    /// Paints the question mark `run` of a mixed well as a line of text centered in `bounds`, or inside `room`.
    fn question(&self, run: &TextRun<'_>, bounds: Rect, room: Option<Rect>) {
        if let Some(room) = room {
            self.mark_within(run, room);
        } else {
            let layout = self.layout(run, f32::INFINITY);
            self.galley(bounds.center() - layout.size() / 2.0, &layout);
        }
    }

    /// Paints `run`, a mark of a glyph or two, with the glyphs' own bounds, turned as the run is, centered in `room` to the
    /// nearest pixel, scaled down where the whole pixels of `room` hold less. A glyph takes a pixel at least: where no size
    /// fits, the last one tried is cut to the whole pixels inside `room`. Along an axis where `room` has no whole pixel
    /// inside it, the mark is cut to the pixel at the middle of `room`, which reaches less than a pixel outside it. A `room`
    /// with no area, or one a hundredth of a pixel wide or high at most, paints nothing.
    pub fn mark_within(&self, run: &TextRun<'_>, room: Rect) {
        let to_pixels = self.to_pixels();
        let room_pixels = to_pixels * room;
        // Two rects that only touch can meet in a room a rounding error wide.
        if !room.is_positive() || room_pixels.size().min_elem() <= PIXEL_SLACK {
            return;
        }
        let (mut scale, mut tries) = (1.0, 0);
        loop {
            let layout = self.layout(&run.clone().size_scale(run.size_scale * scale), f32::INFINITY);
            let (galley, drawn) = self.sharp(&layout);
            // The glyph's own bounds are centered: a line of text has more room above its letters than below them.
            let ink = galley.mesh_bounds.rotate_bb(Rot2::from_angle(layout.rotation)) * (to_pixels.scaling / drawn);
            if !ink.is_finite() {
                // The font draws nothing for the mark.
                return self.galley(room.center(), &layout);
            }
            let (x, y) = (PixelFit::new(room_pixels.x_range(), ink.x_range()), PixelFit::new(room_pixels.y_range(), ink.y_range()));
            let origin = to_pixels.inverse() * Pos2::new(x.origin, y.origin);
            let shrink = x.shrink.min(y.shrink);
            if x.fits && y.fits {
                return self.painted_galley(origin, &layout, Some((galley, drawn)));
            }
            if tries == MARK_FITS || shrink >= 1.0 {
                let (left, columns) = x.cut(room_pixels.x_range(), ink.x_range());
                let (top, rows) = y.cut(room_pixels.y_range(), ink.y_range());
                let origin = to_pixels.inverse() * Pos2::new(left, top);
                let cut = to_pixels.inverse() * Rect::from_x_y_ranges(columns, rows);
                return self.clipped(cut, |draw| draw.painted_galley(origin, &layout, Some((galley, drawn))));
            }
            // A glyph is drawn in whole pixels, so one scaled to fit can come out a pixel larger and is scaled again.
            scale *= shrink;
            tries += 1;
        }
    }

    /// The `tokens.color.data` colour of `channel` from the env's tokens, through the same data mode as a data colour
    /// (dimmed when disabled): for a body that paints a data colour where no style step runs.
    pub fn data_channel(&self, channel: crate::style::DataChannel) -> Color32 {
        let tokens = self.env.tokens;
        self.data.color(tokens, crate::style::rgba_color(channel.token(&tokens.color.data)))
    }

    /// A data colour as `self.data` paints it.
    fn data_color(&self, color: DataColor) -> Color32 {
        self.data.color(self.env.tokens, color.0)
    }

    /// Strokes the open path `path` as dashes (copy marks, drag previews, reference lines), with the width and colour
    /// [`Self::stroke`] takes. `kit::dashed` is the one implementation; the kit painter's `dashed` calls it too.
    pub fn dashed(&self, path: &[Pos2], pattern: Dashes, width: impl Into<DataStrokeWidth>, color: impl Into<StrokeColor>) {
        let line = self.line(width.into(), color.into());
        self.painter.extend(super::kit::dashed(path, pattern, line.width, line.color, self.painter.clip_rect()));
    }

    /// The broken outline of a part a component paints itself (a lamp), inside `rect`, where `state` is disabled at high
    /// contrast: in `text.disabled`, or in the surface's ink on an accent fill or a picture.
    /// Returns whether it applies there: the caller paints the part's ordinary edge when it does not.
    pub fn disabled_outline(&self, rect: Rect, radius: impl Into<CornerRadius>, state: &crate::style::StateSet) -> bool {
        self.disabled_outline_in(rect, radius, state, self.disabled_ink())
    }

    /// The ink [`disabled_outline`](Self::disabled_outline) draws in, for a mark inside the outline.
    pub fn disabled_ink(&self) -> StyleColor {
        super::DisabledOutline::ink(self.env.tokens, self.env.ink)
    }

    /// [`disabled_outline`](Self::disabled_outline) in `ink`, for a part on a fill where the panel's disabled ink may not
    /// read, such as the accent under the disabled half of a split button.
    pub fn disabled_outline_in(&self, rect: Rect, radius: impl Into<CornerRadius>, state: &crate::style::StateSet, ink: StyleColor) -> bool {
        let tokens = self.env.tokens;
        let applies = super::DisabledOutline::applies(tokens, state);
        if applies {
            let shape = PaintShape::Rect(rect, radius.into());
            self.painter.extend(super::DisabledOutline::shapes(tokens, ink, &shape, self.painter.pixels_per_point()));
        }
        applies
    }

    /// The theme's dash pattern: `stroke.dash` dashes with `stroke.dash_gap` gaps.
    pub fn dashes(&self) -> Dashes {
        let stroke = &self.env.tokens.stroke;
        Dashes::new(stroke.dash, stroke.dash_gap)
    }

    /// The width in points and colour a stroke of `width` and `color` paints with.
    fn line(&self, width: DataStrokeWidth, color: StrokeColor) -> Stroke {
        let points = match width {
            DataStrokeWidth::Named(width) => self.width(width),
            DataStrokeWidth::Data(DataWidth(points)) => points,
        };
        let color = match color {
            StrokeColor::Theme(color) => color.egui(),
            StrokeColor::Data(color) => self.data_color(color),
        };
        Stroke::new(points, color)
    }

    /// The rect painting is cut to: the part of the content in view. A mark placed at an edge of what shows (a name at
    /// the end of a lane wider than its view) keeps inside it.
    pub fn clip_rect(&self) -> Rect {
        self.painter.clip_rect()
    }

    /// Runs `paint` with a `Draw` whose painting is cut to `rect` (inside the clip already in force): scrolled content
    /// under a frozen band, a bracket cut at a lane's edge.
    pub fn clipped(&self, rect: Rect, paint: impl FnOnce(&Draw<'_>)) {
        let painter = self.painter.with_clip_rect(rect);
        paint(&Draw {
            painter: &painter,
            record: self.record,
            env: self.env,
            data: self.data,
            text_direction: self.text_direction,
            part: self.part,
            owner: self.owner,
        });
    }

    /// Runs `paint` with a `Draw` whose fills, strokes, text runs, icons and pictures are all `share` as opaque as
    /// they would be (1 paints as `self` does, 0 paints nothing). Fades stack: a faded `Draw` faded again multiplies
    /// the shares. The share is the app's runtime value, such as an animation's progress; a value outside 0 to 1 is
    /// clamped and a non-finite one leaves the opacity as it was.
    pub fn faded(&self, share: f32, paint: impl FnOnce(&Draw<'_>)) {
        let painter = faded_painter(self.painter, share);
        paint(&Draw {
            painter: &painter,
            record: self.record,
            env: self.env,
            data: self.data,
            text_direction: self.text_direction,
            part: self.part,
            owner: self.owner,
        });
    }

    /// Shades off what is painted so far at the bottom of `rect`: over the lowest `length` points, from nothing to `ground`,
    /// the fill under it. So a text that is cut there looks as if it went on.
    pub fn fade_out_below(&self, rect: Rect, length: f32, ground: StyleColor) {
        let band = rect.with_min_y(rect.bottom() - length.clamp(0.0, rect.height().max(0.0)));
        if band.is_positive() {
            self.painter.add(Shape::gradient_rect(band, egui::Direction::TopDown, [Color32::TRANSPARENT, ground.egui()]));
        }
    }

    /// Paints `shape` with its stroke where [`stroke`](Self::stroke) puts it.
    fn paint(&self, shape: &PaintShape, fill: Option<Color32>, stroke: Option<Stroke>) {
        self.paint_placed(shape, fill, stroke, shape.stroke_place());
    }

    fn paint_placed(&self, shape: &PaintShape, fill: Option<Color32>, stroke: Option<Stroke>, place: StrokePlace) {
        self.shapes_placed(shape, fill, stroke, place, |shape| {
            self.painter.add(shape);
        });
    }

    /// The egui shapes of `shape` with its stroke `place`d, in paint order, each passed to `out`: what `paint_placed`
    /// adds to the painter and what [`MeshShapes`] collects.
    fn shapes_placed(&self, shape: &PaintShape, fill: Option<Color32>, stroke: Option<Stroke>, place: StrokePlace, mut out: impl FnMut(Shape)) {
        let fill_color = fill.unwrap_or(Color32::TRANSPARENT);
        let stroke = stroke.unwrap_or(Stroke::NONE);
        let kind = match place {
            StrokePlace::Inside => StrokeKind::Inside,
            StrokePlace::Centre => StrokeKind::Middle,
            StrokePlace::Outside => StrokeKind::Outside,
        };
        let shape = match shape {
            PaintShape::Rect(rect, radius) => Shape::Rect(RectShape::new(*rect, *radius, fill_color, stroke, kind)),
            PaintShape::Circle(center, radius) => {
                // egui strokes a circle outside its radius, so the fill and the stroke paint as two circles when the
                // stroke moves in.
                let offset = match place {
                    StrokePlace::Inside => -stroke.width,
                    StrokePlace::Centre => -stroke.width / 2.0,
                    StrokePlace::Outside => 0.0,
                };
                if offset != 0.0 && fill.is_some() {
                    out(Shape::Circle(CircleShape { center: *center, radius: *radius, fill: fill_color, stroke: Stroke::NONE }));
                }
                let fill_color = if offset == 0.0 { fill_color } else { Color32::TRANSPARENT };
                let radius = (*radius + offset).max(0.0);
                Shape::Circle(CircleShape { center: *center, radius, fill: fill_color, stroke })
            }
            PaintShape::Polygon(points) => {
                if fill.is_some() {
                    let pixels_per_point = self.painter.pixels_per_point() * self.layer_scale();
                    let feather = self
                        .painter
                        .ctx()
                        .tessellation_options(|options| if options.feathering { options.feathering_size_in_pixels / pixels_per_point } else { 0.0 });
                    let mesh = super::kit::fill_polygon(points, fill_color, feather);
                    if !mesh.is_empty() {
                        out(Shape::mesh(mesh));
                    }
                }
                if stroke.is_empty() {
                    return;
                }
                let mut line = egui::epaint::PathStroke::from(stroke);
                line.kind = kind;
                Shape::closed_line(points.clone(), line)
            }
            PaintShape::Path(points) => Shape::line(points.clone(), stroke),
        };
        out(shape);
    }

    /// Paints the shapes `build` adds as one mesh, which the context keeps under `id` with `key`. A later call with the
    /// same `id` and an equal `key` paints the kept mesh without calling `build` while the pixels per point, the
    /// tessellation options, the theme's stroke widths and the way this `Draw` paints data colors stay the same. Use it
    /// for many small marks that rarely change (the anchors and handles of thousands of paths): `key` must stand for
    /// everything `build` reads. The context keeps one mesh for each `id` and type of `key`, and drops it with the
    /// shown state of the component that painted it last. A `Draw` from a face or from outside a component's paint keeps it until `id` is painted no
    /// more and its grace runs out, as a component's shown state goes.
    ///
    /// The shapes are tessellated with the context's options, except that a small filled circle is a polygon rather
    /// than a disc from the font atlas, and they are not culled one by one against the clip. On a layer the context
    /// scales, they are tessellated for the scaled size, so the edges stay as soft as the layer's other shapes. A fill of
    /// a circle or a rectangle followed straight away by an opaque stroke of the same shape is tessellated as one shape
    /// with both, which shares one ring of vertices between the fill's edge and the stroke, but only while the painter's
    /// opacity is 1: under a fade below that they stay two shapes. They also stay two shapes when the stroke is no wider
    /// than 0.9 of the feathering, or when a rectangle has a rounded corner that the stroke's width makes rounder. A
    /// kept mesh is tessellated again, calling `build`,
    /// whenever the painter's opacity moves between 1 and below 1.
    pub fn kept_mesh<K>(&self, id: egui::Id, key: &K, build: impl FnOnce(&mut MeshShapes<'_, 'a>))
    where
        K: Clone + PartialEq + Send + Sync + 'static,
    {
        let ctx = self.painter.ctx();
        // A face registers no id of its own, so its mesh lives by its own id as one painted outside a component does.
        let owner = match self.owner {
            Some(owner) if crate::runtime::memory::owner_pass(ctx, owner).is_some() => owner,
            _ => {
                crate::runtime::memory::register_owner(ctx, id);
                id
            }
        };
        // egui moves a transformed layer's shapes before it tessellates them, so a mesh made in the layer's points
        // would have its feathering scaled with them.
        let pixels_per_point = self.painter.pixels_per_point() * self.layer_scale();
        let options = ctx.tessellation_options(|options| *options);
        let widths =
            [StrokeWidth::Hairline, StrokeWidth::Thin, StrokeWidth::Medium, StrokeWidth::Thick, StrokeWidth::Heavy].map(|width| self.width(width));
        let inactive = crate::style::rgba_color(self.env.tokens.color.state.disabled_fill);
        // The painter multiplies its opacity into the finished mesh, so under a fade an opaque stroke turns
        // translucent and a fill joined into it would no longer show through.
        let join_fills = self.painter.opacity() >= 1.0;
        let made = KeptMeshFor { pixels_per_point, options, widths, data: self.data, inactive, join_fills };
        let mesh = match memory::peek_with(ctx, id, |kept: Option<&KeptMesh<K>>| {
            kept.filter(|kept| kept.made == made && kept.key == *key).map(|kept| Arc::clone(&kept.mesh))
        }) {
            Some(mesh) => {
                // The mesh goes with the owner that paints it now, not the one that first built it.
                crate::runtime::memory::adopt::<KeptMesh<K>>(ctx, owner, id);
                mesh
            }
            None => {
                // egui tessellates a stroke no wider than 0.9 of the feathering as a translucent ridge.
                let thin_line = if options.feathering { 0.9 * (options.feathering_size_in_pixels * (1.0 / pixels_per_point)) } else { 0.0 };
                let mut shapes = MeshShapes { draw: self, shapes: Vec::new(), last_fill: None, join_fills, thin_line };
                build(&mut shapes);
                // Without the font atlas's prepared discs a small filled circle is tessellated as a polygon, so the
                // mesh holds no texture coordinates that a later change to the atlas would leave wrong.
                let mut tessellator = egui::epaint::Tessellator::new(pixels_per_point, options, [1, 1], Vec::new());
                let mut mesh = egui::Mesh::default();
                for shape in shapes.shapes {
                    tessellator.tessellate_shape(shape, &mut mesh);
                }
                let mesh = Arc::new(mesh);
                #[cfg(feature = "testing")]
                memory::with(ctx, |builds: &mut KeptMeshBuilds| builds.0 += 1);
                memory::put(ctx, id, KeptMesh { key: key.clone(), made, mesh: Arc::clone(&mesh) });
                crate::runtime::memory::adopt::<KeptMesh<K>>(ctx, owner, id);
                mesh
            }
        };
        if !mesh.is_empty() {
            self.painter.add(Shape::Mesh(mesh));
        }
    }

    /// How far in this painter's layer points a shape's feathered edge spans when tessellated into
    /// [`kept_mesh`](Self::kept_mesh) (`0.0` when feathering is off).
    pub fn feather_reach(&self) -> f32 {
        areas::feather_reach(self.painter.ctx(), self.painter.layer_id())
    }

    /// How much the context scales this painter's layer, 1 for a layer it does not transform.
    fn layer_scale(&self) -> f32 {
        areas::layer_scale(self.painter.ctx(), self.painter.layer_id())
    }
}

/// The shapes [`Draw::kept_mesh`] tessellates into one mesh, added in paint order with the widths and colors the
/// `Draw` methods of the same names give them.
pub struct MeshShapes<'d, 'a> {
    draw: &'d Draw<'a>,
    shapes: Vec<Shape>,
    /// The circle or rectangle the last call filled, its fill color and the index of its first shape, which an opaque
    /// stroke of the same shape straight after joins.
    last_fill: Option<(PaintShape, Color32, usize)>,
    /// Whether a fill and an opaque stroke may join: only while the painter paints at full opacity.
    join_fills: bool,
    /// The widest stroke, in points, that egui tessellates as a translucent ridge, which never joins a fill.
    thin_line: f32,
}

impl MeshShapes<'_, '_> {
    /// Fills `shape`, as [`Draw::fill`] does.
    pub fn fill(&mut self, shape: &PaintShape, color: StyleColor) {
        self.add(shape, Some(color.egui()), None);
    }

    /// Fills `shape` with a color from data, as [`Draw::data_fill`] does.
    pub fn data_fill(&mut self, shape: &PaintShape, color: DataColor) {
        let fill = self.draw.data_color(color);
        self.add(shape, Some(fill), None);
    }

    /// Strokes `shape`, as [`Draw::stroke`] does.
    pub fn stroke(&mut self, shape: &PaintShape, width: impl Into<DataStrokeWidth>, color: impl Into<StrokeColor>) {
        let line = self.draw.line(width.into(), color.into());
        self.add(shape, None, Some(line));
    }

    fn add(&mut self, shape: &PaintShape, fill: Option<Color32>, stroke: Option<Stroke>) {
        // An opaque stroke of the shape the last call filled replaces that fill's shapes with one shape holding both. A
        // translucent stroke stays apart, so the fill still shows through it.
        // A stroke thin enough to be a translucent ridge, or one that makes a rectangle's rounded corners rounder than
        // its fill's, stays apart too: egui widens a rounded corner, which it first makes 0.4 points rounder, to the
        // stroke's width and 0.1 points.
        let joins = |stroke: Stroke| {
            let corners = match shape {
                PaintShape::Rect(_, radius) => {
                    [radius.nw, radius.ne, radius.sw, radius.se].iter().all(|&corner| corner == 0 || f32::from(corner) + 0.4 >= stroke.width + 0.1)
                }
                _ => true,
            };
            stroke.color.is_opaque() && stroke.width > self.thin_line && corners
        };
        let opaque = self.join_fills && stroke.is_some_and(joins);
        let (fill, start) = match self.last_fill.take() {
            Some((filled, color, start)) if fill.is_none() && opaque && filled == *shape => (Some(color), start),
            _ => (fill, self.shapes.len()),
        };
        self.shapes.truncate(start);
        let shapes = &mut self.shapes;
        self.draw.shapes_placed(shape, fill, stroke, shape.stroke_place(), |shape| shapes.push(shape));
        if stroke.is_none() && matches!(shape, PaintShape::Circle(..) | PaintShape::Rect(..)) {
            self.last_fill = fill.map(|color| (shape.clone(), color, start));
        }
    }
}

/// What a kept mesh was tessellated under besides its key.
#[derive(Clone, Copy, PartialEq)]
struct KeptMeshFor {
    pixels_per_point: f32,
    options: egui::epaint::TessellationOptions,
    widths: [f32; 5],
    data: DataMode,
    /// The theme's disabled fill, which an inactive part paints its data colors in.
    inactive: Color32,
    /// Whether fills and opaque strokes of the same shape were joined, which only a painter at full opacity does.
    join_fills: bool,
}

/// The mesh [`Draw::kept_mesh`] keeps in the context's memory from frame to frame, with its key and the conditions it
/// was made for.
#[derive(Clone)]
struct KeptMesh<K> {
    key: K,
    made: KeptMeshFor,
    mesh: Arc<egui::Mesh>,
}

/// How many meshes [`Draw::kept_mesh`] has tessellated in a context.
#[cfg(feature = "testing")]
#[derive(Default)]
struct KeptMeshBuilds(usize);

/// The meshes [`Draw::kept_mesh`] tessellated in `ctx` since the last call, for tests that check a kept mesh is reused.
#[cfg(feature = "testing")]
#[doc(hidden)]
pub fn take_kept_mesh_builds(ctx: &egui::Context) -> usize {
    memory::with(ctx, |builds: &mut KeptMeshBuilds| std::mem::take(&mut builds.0))
}

/// Paints the part `uv` of `texture` into `rect` with corners `radius` as data in `mode`: tinted as `mode` maps a
/// colour, or for an inactive part `rect` in the theme's disabled fill. `Draw::texture` and `ContentPainterCx::picture`
/// paint through it.
pub(super) fn data_picture(painter: &Painter, tokens: &UiTokens, mode: DataMode, texture: TextureId, rect: Rect, uv: Rect, radius: CornerRadius) {
    if mode == DataMode::Inactive {
        painter.rect_filled(rect, radius, mode.color(tokens, Color32::TRANSPARENT));
    } else {
        crate::runtime::egui::textures::paint(painter, texture, rect, uv, mode.color(tokens, super::textures::UNTINTED), radius);
    }
}

/// Paints `uv` of `texture` onto the clockwise quad `corners` as the data in `mode`: untinted through `paint_quad`,
/// or for an inactive part the quad filled with the disabled fill, as `data_picture` fills its rect.
fn data_quad(painter: &Painter, tokens: &UiTokens, mode: DataMode, texture: TextureId, corners: [Pos2; 4], uv: Rect) {
    if mode == DataMode::Inactive {
        let fill = mode.color(tokens, Color32::TRANSPARENT);
        painter.add(Shape::convex_polygon(corners.to_vec(), fill, Stroke::NONE));
    } else {
        crate::runtime::egui::textures::paint_quad(painter, texture, corners, uv, mode.color(tokens, super::textures::UNTINTED));
    }
}

/// Paints `checker` over `rect` with corners `radius`, a light cell at the rect's top left, as the data over it in
/// `mode`: mapped as `mode` maps a colour, or for an inactive part `rect` in the theme's disabled fill. `Draw::checker`
/// and `ContentPainterCx::checker_with` paint through it.
pub(super) fn data_checker(painter: &Painter, tokens: &UiTokens, mode: DataMode, checker: &super::Checker, rect: Rect, radius: CornerRadius) {
    if mode == DataMode::Inactive {
        painter.rect_filled(rect, radius, mode.color(tokens, Color32::TRANSPARENT));
    } else {
        let mut shape = checker.shape(painter.ctx(), tokens, super::CheckerArea::Rect(rect, radius), rect.min);
        mode.shape(tokens, &mut shape);
        painter.add(shape);
    }
}

/// The checkerboard over the convex polygon `corners`, as [`data_checker`] paints a rect: for an inactive `mode` the
/// polygon in the theme's disabled fill.
fn data_polygon_checker(painter: &Painter, tokens: &UiTokens, mode: DataMode, checker: &super::Checker, corners: &[Pos2], origin: Pos2) {
    if mode == DataMode::Inactive {
        painter.add(Shape::convex_polygon(corners.to_vec(), mode.color(tokens, Color32::TRANSPARENT), Stroke::NONE));
    } else {
        let mut shape = checker.polygon_shape(painter.ctx(), tokens, corners, origin);
        mode.shape(tokens, &mut shape);
        painter.add(shape);
    }
}

/// `painter` with its opacity multiplied by `share`: the one fade `Draw::faded` and `ContentPainterCx::faded` share.
pub(super) fn faded_painter(painter: &Painter, share: f32) -> Painter {
    let mut painter = painter.clone();
    painter.multiply_opacity(share);
    painter
}

/// The shapes of `look` over `rect` in `state`: the kind's surface (its edge and bevel) with the state fill, or the
/// fill alone without a kind, then the state border and the inner line. A ring that shows in `state` takes the outer
/// edge, and the rest stands inside it ([`SurfaceLook::edges`](crate::style::SurfaceLook::edges)). At high contrast a
/// disabled look that shows any edge draws its fill and one broken outline in place of them all, in the ink that reads
/// on a surface of ink `host`; an inner line that shows stays, whole and two hairlines inside it, and both take its color
/// unless a clear fill shows a `host` that color does not read on.
pub(crate) fn surface_look_shapes(
    tokens: &UiTokens,
    look: &crate::style::SurfaceLook,
    state: &crate::style::StateSet,
    rect: Rect,
    direction: Direction,
    host: Ink,
    ppp: f32,
) -> Vec<egui::Shape> {
    let fill = state.resolve(&look.fill);
    let (style, ring, border_width) = look.edges(tokens, state, ppp);
    // A kind's surface lies on the pixel grid, so the lines over it do too and a state line covers a bevel ring exactly.
    let outer = if style.is_some() { rect.round_to_pixels(ppp) } else { rect };
    let outer_radius = look.corners.apply(look.radius, direction);
    let broken = super::DisabledOutline::applies(tokens, state);
    if broken && look.shows_edge(tokens, state, ppp) {
        let radius = style.map_or(outer_radius, |style| look.corners.apply(style.radius, direction));
        let mut shapes = super::StateLayer::shapes(super::StateLayerKind::Fill, fill, outer, radius, 0.0);
        // Neither line reads in the inner line's own color where a clear fill shows the host's.
        let inner = look.disabled_inner(state);
        let own = inner.filter(|_| !super::DisabledOutline::shows_host(fill, host));
        let ink = own.unwrap_or_else(|| super::DisabledOutline::ink_on(tokens, fill, host));
        shapes.extend(super::DisabledOutline::shapes(tokens, ink, &PaintShape::Rect(outer, radius), ppp));
        if inner.is_some() {
            let (line, inset) = (tokens.stroke.thin, 2.0 * tokens.stroke.thin);
            shapes.extend(super::StateLayer::shapes(super::StateLayerKind::Outline, ink, outer.shrink(inset), shrink_radius(radius, inset), line));
        }
        return shapes;
    }
    let inset = if ring.is_some() { look.ring_width } else { 0.0 };
    let (rect, radius) = (outer.shrink(inset), shrink_radius(outer_radius, inset));
    let mut shapes = match style {
        Some(mut style) => {
            style.radius = shrink_radius(style.radius, inset);
            Surface::shapes(&style, Some(fill.egui()), rect, look.corners, direction, ppp)
        }
        None => super::StateLayer::shapes(super::StateLayerKind::Fill, fill, rect, radius, 0.0),
    };
    if let Some(border) = &look.border {
        shapes.extend(super::StateLayer::shapes(super::StateLayerKind::Outline, state.resolve(border), rect, radius, border_width));
    }
    // A disabled look that reaches here at high contrast is not on, though a mixed value resolves to the inner line's color.
    if let Some(inner) = look.inner.as_ref().filter(|_| !broken).map(|inner| state.resolve(inner)).filter(|inner| inner.egui().a() > 0) {
        shapes.extend(super::StateLayer::shapes(
            super::StateLayerKind::Outline,
            inner,
            rect.shrink(border_width),
            shrink_radius(radius, border_width),
            border_width,
        ));
    }
    if let Some(ring) = ring {
        shapes.extend(super::StateLayer::shapes(super::StateLayerKind::Outline, ring, outer, outer_radius, look.ring_width));
    }
    shapes
}
