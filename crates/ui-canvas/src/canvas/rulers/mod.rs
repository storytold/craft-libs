//! `Rulers`: the strips along the top and left of a canvas and the corner that holds the zero point, a canvas
//! control (20.6). The strips and the corner are parts at handle priority in the canvas's arena. A drag from a strip
//! reports a guide being placed; a drag from the corner moves the zero point.

#[cfg(feature = "suite")]
pub(crate) mod stories;
mod ticks;

pub use ticks::{CENTIMETRE_LABEL_STEP_MIN, INCH_EIGHTHS, INCH_SIXTEENTHS, LABEL_STEP_MIN, RulerTick, StepLadder, TickRule};

use super::words::CanvasWords;
use super::{CanvasRulers, CanvasSpace, GuideDrag, RulerText, Snap, context_menu, readout};
use crate::contract::overlay::Anchor;
use crate::contract::{
    Access, Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Entry, Focus as _, MeasureCx, Name, Outcome, OverlayUi, Overlays as _,
    PaintUi, PartsCx, Pointer as _, Props as _, Role, Styled as _, WordSetCx as _,
};
use crate::menu::Menu;
use crate::primitives::{PaintShape, RectSide, RulerFace, StrokeWidth, TextLayout, TextRun, Tick, TickEdge, TickRank};
use crate::runtime::env::{EnvView, Label, UnitKind};
use crate::runtime::focus::KeyUse;
use crate::runtime::memory::Remember as _;
use crate::style::{ComponentStyle, RuleKind, StyleColor, StyleCx, TextLook, TypeRole, UiTokens};
use craft_behavior::geometry::{SnapKinds, across_axis, coordinate_across, motion_across};
use craft_behavior::kurbo::Point;
use craft_behavior::{
    Axis, CanvasView, CursorIcon, GesturePhase, HitLevel, HitPriority, Insets, Intent, Metrics, PartKey, PointerButton, PressPhase, RulerUnits,
    Sense, resize_cursor,
};
use craft_keymap::Mods;
use craft_theme::{Stateful, TypeTokens};
use egui::{CornerRadius, Pos2, Rect, Response, Vec2};
use std::ops::{Deref, Range};
use std::sync::Arc;

/// The strips: `STRIP.at(0)` along the top, `STRIP.at(1)` along the left.
const STRIP: PartKey = PartKey::new("strip");
const CORNER: PartKey = PartKey::new("corner");

/// The distance an arrow key moves the zero point of a focused corner or a selected guide, in document units; Shift
/// moves it by `NUDGE_FAR`.
pub const NUDGE: f64 = 1.0;
/// The distance Shift moves a nudge by, in document units.
pub const NUDGE_FAR: f64 = 10.0;

/// The zero point is written to this many decimal places' worth of document units.
const ZERO_ROUND: f64 = 1000.0;

/// The part of the rulers a pointer is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RulerPart {
    /// The top ruler, which measures the document's x axis.
    Horizontal,
    /// The left ruler, which measures the document's y axis.
    Vertical,
    /// The square where the rulers meet.
    Corner,
}

impl RulerPart {
    fn part(self) -> craft_behavior::PartRef {
        match self {
            RulerPart::Horizontal => STRIP.at(0),
            RulerPart::Vertical => STRIP.at(1),
            RulerPart::Corner => CORNER.into(),
        }
    }

    /// The axis a guide dragged out of this strip runs along: the top ruler makes horizontal guides.
    fn guide_along(self) -> Axis {
        match self {
            RulerPart::Vertical => Axis::Y,
            _ => Axis::X,
        }
    }
}

/// The commands of the rulers. They are app commands: the app that owns the zero point and the unit choice handles a
/// key bound to one. Reset Zero Point writes the same zero as the rulers' own reset (a double click on the corner, the
/// units menu's row), which goes through the zero bind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, craft_ui_macros::CommandSet)]
#[command(prefix = "canvasRulers")]
#[non_exhaustive]
pub enum RulerCommands {
    /// Put the zero point back at the document's origin.
    #[command(label = "Reset Zero Point")]
    ResetZero,
    /// Measure the rulers in pixels.
    #[command(label = "Pixels", kind = "radio", group = "rulerUnit")]
    UnitPixels,
    /// Measure the rulers in points.
    #[command(label = "Points", kind = "radio", group = "rulerUnit")]
    UnitPoints,
    /// Measure the rulers in picas.
    #[command(label = "Picas", kind = "radio", group = "rulerUnit")]
    UnitPicas,
    /// Measure the rulers in inches.
    #[command(label = "Inches", kind = "radio", group = "rulerUnit")]
    UnitInches,
    /// Measure the rulers in centimetres.
    #[command(label = "Centimetres", kind = "radio", group = "rulerUnit")]
    UnitCentimetres,
    /// Measure the rulers in millimetres.
    #[command(label = "Millimetres", kind = "radio", group = "rulerUnit")]
    UnitMillimetres,
    /// Measure the rulers in percent.
    #[command(label = "Percent", kind = "radio", group = "rulerUnit")]
    UnitPercent,
}

/// The margin bands of the two strips, as document ranges along the x axis (the top strip) and the y axis (the left
/// strip): a page view's margins, a text frame's insets.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct RulerMargins {
    /// Along the x axis.
    pub horizontal: Vec<Range<f64>>,
    /// Along the y axis.
    pub vertical: Vec<Range<f64>>,
}

impl RulerMargins {
    /// Margins `horizontal` along x and `vertical` along y. A reversed range is read the right way round.
    pub fn new(horizontal: impl IntoIterator<Item = Range<f64>>, vertical: impl IntoIterator<Item = Range<f64>>) -> Self {
        RulerMargins { horizontal: horizontal.into_iter().collect(), vertical: vertical.into_iter().collect() }
    }
}

/// The style of the rulers.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct RulersStyle {
    /// Padding, the least size and the gap between parts.
    #[style(metrics)]
    #[style(closed = "the strips lie along the edges of the whole canvas")]
    metrics: Metrics,
    /// The strips' thickness and the corner's side, which a larger size of the labels deepens (`depth`).
    #[style(closed = "the canvas places its view inside strips as thick as the same tokens make them; a `TokenAdjust` changes both")]
    thickness: f32,
    /// How wide an upright number is across the left strip; 0 for stacked numbers.
    #[style(closed = "it is a part of `thickness`, which a larger size of the labels grows with")]
    across: f32,
    /// Whether the strips are tall or slim: the scope's [`RulerStrip`].
    #[style(closed = "the strips are as thick as the same value makes them; an app sets `RulerStrip` at its root")]
    strip: RulerStrip,
    /// Between a tick and its label.
    pub pad: f32,
    /// Above a horizontal label of the edge face, in a slim strip at most what the label and the short tick under it
    /// leave.
    pub above: f32,
    /// The face: the prop's, else the component set's.
    pub face: RulerFace,
    /// How the left strip writes its numbers: the scope's [`RulerNumbers`].
    pub numbers: RulerNumbers,
    /// Whether a locked zero point's corner shows its "+": the scope's [`LockedZeroMark`].
    pub locked_mark: LockedZeroMark,
    /// The strips and the corner.
    pub fill: StyleColor,
    /// The well: the edge face's margin bands, the centred face's bar.
    pub well: StyleColor,
    /// The centred face's margin bands, shaded as the desk round the page.
    pub shade: StyleColor,
    /// The numbers along the strips. A larger size of them deepens the strips.
    pub label: TextLook,
    /// The lines on the strips that follow the pointer, and the corner's "+": `text.normal`.
    pub marker: StyleColor,
    /// The zero point's cross hairs over the view.
    pub cross: StyleColor,
    /// The halo under the cross hairs, so they read on the paper, the pasteboard and any art.
    pub halo: StyleColor,
    /// The side of the "+" the corner shows to mark the draggable zero point.
    pub origin_mark: f32,
}

impl RulersStyle {
    /// The strips' thickness and the corner's side: `thickness`, deeper by what a larger size of the labels adds to the
    /// digits' height, or to an upright number across the left strip.
    #[doc(hidden)]
    pub fn depth(&self, sizes: &TypeTokens) -> f32 {
        let own = sizes.get(LABEL_ROLE).size;
        let larger = if own > 0.0 { self.label.size(sizes) / own - 1.0 } else { 0.0 };
        if larger > 0.0 { (self.thickness + larger * own.max(self.across)).ceil() } else { self.thickness }
    }

    /// The room above a horizontal label of `size` points of the edge face in a strip `depth` deep.
    fn above(&self, tokens: &UiTokens, depth: f32, size: f32) -> f32 {
        match self.strip {
            RulerStrip::Tall => self.above,
            RulerStrip::Slim => (depth - divider_past_digits(tokens) - size - TickRank::Minor.length(0.0)).max(0.0).min(self.above),
        }
    }

    /// The room the line `layout` leaves above and below the label's `size`, which a slim strip has no room for: a
    /// label there stands with it outside its box. 0 in a tall strip.
    fn leading(&self, layout: &TextLayout, size: f32) -> f32 {
        match self.strip {
            RulerStrip::Tall => 0.0,
            RulerStrip::Slim => ((layout.size().y - size) / 2.0).max(0.0),
        }
    }

    /// Where the characters `layouts` of a stacked number stand in the left strip `strip`, whose marks sit in `bar`, for
    /// the labelled tick at `at` with `room` to the next one: centered one under the next at the label's `size`, closer
    /// where the number would not fit in `room` otherwise.
    fn stack(&self, layouts: Vec<TextLayout>, size: f32, strip: Rect, bar: Rect, at: f32, room: f32) -> Vec<(Pos2, TextLayout)> {
        let below = layouts.len().saturating_sub(1).max(1) as f32;
        let leading = layouts.last().map_or(0.0, |layout| self.leading(layout, size));
        let last = layouts.last().map_or(0.0, |layout| layout.size().y - 2.0 * leading);
        let pitch = if self.pad + below * size + last < room {
            size
        } else {
            // A number set closer keeps the pad before the next tick too.
            ((room - 2.0 * self.pad - last) / below).clamp(size * PITCH_LEAST, size)
        };
        let top = match self.face {
            RulerFace::Edge => at + self.pad - leading,
            RulerFace::Centred => at - pitch * layouts.len() as f32 / 2.0 - leading,
        };
        let middle = match (self.face, self.strip) {
            (RulerFace::Edge, RulerStrip::Tall) => strip.center().x,
            // Clear of the short ticks, which take up more of a slim strip.
            (RulerFace::Edge, RulerStrip::Slim) => (strip.left() + bar.right() - TickRank::Minor.length(0.0)) / 2.0,
            (RulerFace::Centred, _) => bar.center().x,
        };
        layouts
            .into_iter()
            .enumerate()
            .map(|(index, layout)| (Pos2::new(middle - layout.size().x / 2.0, top + index as f32 * pitch), layout))
            .collect()
    }
}

/// How the left ruler writes its numbers, app-wide. An app sets it once at its root (`RootEnv::values`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum RulerNumbers {
    /// One character under the next, down the strip, as an image editor's rulers write them.
    #[default]
    Stacked,
    /// Upright, reading across the strip below each labelled tick and cut at its edge, as a video monitor's rulers
    /// write them (FilmCraft's).
    Upright,
}

/// Whether the corner of rulers whose zero point is locked ([`Rulers::origin_locked`]) shows the "+" of the zero
/// point, app-wide. An app sets it once at its root (`RootEnv::values`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum LockedZeroMark {
    /// The corner shows the "+" whether or not the zero point moves.
    #[default]
    Shown,
    /// A locked zero point does not move, so its corner shows no "+" (FilmCraft's monitor rulers).
    Hidden,
}

/// How thick the rulers' strips are, app-wide. An app sets it once at its root (`RootEnv::values`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum RulerStrip {
    /// A body line tall, for an app whose text or page ruler lies along the strips ([`Rulers::strips`]): the markers on
    /// it have room to be drawn and pressed.
    #[default]
    Tall,
    /// As thin as the numbers and the short ticks under them allow, for a drawing canvas, whose strips carry no
    /// markers. The numbers keep their size.
    Slim,
}

/// The type role of the tick labels.
const LABEL_ROLE: TypeRole = TypeRole::Caption;

/// The least distance between the characters of a stacked number, as a share of the label role's size: digits are
/// shorter than their role's size, so they stay apart.
const PITCH_LEAST: f32 = 0.8;

/// The width of a divider a slim strip holds without growing, in points: digits leave that much of their role's size.
const DIVIDER_HELD: f32 = 1.0;

/// The widest number an upright left strip writes whole: hundreds read whole, and a thousand's last digit is cut at the
/// strip's edge.
const UPRIGHT_SAMPLE: &str = "888";

/// The width of the divider along a strip's inner edge past `DIVIDER_HELD`: the thickness an app's wider divider adds to
/// a slim strip.
fn divider_past_digits(tokens: &UiTokens) -> f32 {
    (tokens.stroke.thin - DIVIDER_HELD).max(0.0)
}

/// How wide an upright number is; 0 for stacked numbers. A laid-out label is a whole number of points wide.
fn across(cx: &StyleCx<'_>) -> f32 {
    match cx.env::<RulerNumbers>() {
        RulerNumbers::Stacked => 0.0,
        RulerNumbers::Upright => cx.text_width(LABEL_ROLE, UPRIGHT_SAMPLE).ceil(),
    }
}

/// A tall strip is a body line tall plus the gap above its tick labels, and no thinner than a small icon: taller than the
/// labels need, so that the markers on a text ruler along it are easy to hit. A slim strip is the label role's size and a
/// short tick, rounded up to a whole point and no thinner than a press target, and what a wide divider adds. Upright
/// numbers read across the left strip, so there it is also as thick as an upright number and the gap before it; the two
/// strips stay one thickness, so the corner stays square.
fn thickness(cx: &StyleCx<'_>) -> f32 {
    let tokens = cx.tokens;
    let gap = tokens.space.gap.tight;
    let across = match across(cx) {
        across if across > 0.0 => across + gap,
        none => none,
    };
    let deep = match cx.env::<RulerStrip>() {
        RulerStrip::Tall => tokens.size.icon.sm.max(tokens.typography.get(TypeRole::Body).line_height + gap),
        RulerStrip::Slim => {
            let minor = TickRank::Minor.length(0.0);
            (tokens.typography.get(LABEL_ROLE).size + minor).ceil().max(tokens.size.hit.target) + divider_past_digits(tokens)
        }
    };
    deep.max(across)
}

/// The marks of `marks` beside the numbers in `numbers` (screen boxes) of a strip along `edge` of `bar`: a mark
/// between two labelled ones that runs into a number is shortened to a short tick, and left out when that runs into it
/// too. A labelled mark stays: its number sits beside it. `margin` holds half the painted width and half a pixel for
/// snapping, across the line. Top numbers give way to the minor ticks below them, whose depth holds no digit.
fn beside_edge_numbers(bar: Rect, edge: TickEdge, marks: Vec<Tick>, numbers: &[Rect], margin: f32) -> Vec<Tick> {
    let across = if edge.horizontal() { Vec2::new(margin, 0.0) } else { Vec2::new(0.0, margin) };
    let clear = |mark: &Tick| {
        let (from, to) = mark.span(bar, edge, RulerFace::Edge);
        let line = Rect::from_two_pos(from, to).expand2(across);
        !numbers.iter().any(|number| {
            let mut number = *number;
            if edge.horizontal() {
                number.max.y = number.max.y.min(bar.bottom() - TickRank::Minor.length(0.0));
            }
            number.intersect(line).is_positive()
        })
    };
    marks
        .into_iter()
        .filter_map(|mark| {
            if mark.rank == TickRank::Major || clear(&mark) {
                return Some(mark);
            }
            let short = Tick::new(mark.at, TickRank::Minor);
            clear(&short).then_some(short)
        })
        .collect()
}

/// The top strip, the left strip and the corner inside `rect`.
fn strips(rect: Rect, thickness: f32) -> (Rect, Rect, Rect) {
    let top = Rect::from_min_max(Pos2::new(rect.left() + thickness, rect.top()), Pos2::new(rect.right(), rect.top() + thickness));
    let left = Rect::from_min_max(Pos2::new(rect.left(), rect.top() + thickness), Pos2::new(rect.left() + thickness, rect.bottom()));
    (top, left, Rect::from_min_size(rect.min, Vec2::splat(thickness)))
}

/// `p` written to the zero point's precision.
fn round_zero(p: Point) -> Point {
    let round = |v: f64| (v * ZERO_ROUND).round() / ZERO_ROUND;
    Point::new(round(p.x), round(p.y))
}

/// The app's own snapping of the zero point ([`Rulers::origin_snap`]): from the document point where a corner drag would
/// put it, and the view on screen, to the document point to use.
pub type OriginSnap<'a> = &'a dyn Fn(Point, &CanvasView) -> Point;

/// The place the units menu hangs from.
#[derive(Clone, Copy, Default)]
struct MenuAt(Option<Pos2>);

/// The press of a strip and whether a double press placed a guide when it began, kept so that a change of
/// [`Rulers::double_press_guide`] while the button is down neither starts that press's guide nor drops its end.
#[derive(Clone, Copy, Default)]
struct StripPress {
    /// The press's time and click count. Its origin is left out: a transform around the canvas that changes while the
    /// button is down moves it.
    press: (f64, u32),
    places_guide: bool,
}

/// What a units menu row does.
#[derive(Clone, Copy, Debug, PartialEq)]
enum MenuRow {
    Unit(UnitKind),
    ResetZero,
}

/// The rulers of a canvas: ticks and labels counted from a zero point, level whatever the view's rotation, a pointer
/// marker, the guide drag-out and the zero point's corner.
///
/// Rulers show only through [`Canvas::with_rulers`](super::Canvas::with_rulers): the canvas hands them its space and
/// snap, and shown anywhere else they take no input.
///
/// - Give it to the canvas ([`Canvas::with_rulers`](super::Canvas::with_rulers)), which shows it along the top and
///   left of its rect and lays its view out inside the strips. The units come from the canvas
///   ([`Canvas::rulers`](super::Canvas::rulers)); the rulers hold the zero point's edit.
/// - A drag on the top ruler reports a horizontal guide in [`RulersOutput::guide`] and to the canvas's body
///   ([`ruler_guide`](super::ruler_guide)), one on the left ruler a vertical guide; Alt turns it, Shift snaps it to the ticks, and a release over a ruler or off the document reports no
///   position, which removes the guide.
/// - The corner shows a "+" that marks the zero point. A drag out of the corner moves the zero point: cross hairs show
///   where it lands, Shift snaps to the ticks (otherwise the canvas's [`Snap`]), [`origin_snap`](Rulers::origin_snap)
///   adds the app's own snapping, dropped back on the corner it stays, Esc cancels. A double click
///   on the corner and the menu's Reset Zero Point put the zero point back at the document's origin, one edit through the zero bind. The arrow keys move the focused corner. [`origin_locked`](Rulers::origin_locked)
///   turns the drag and the reset off.
/// - A secondary click on a strip or the corner, or the Menu key or Shift+F10 on the focused corner, opens the units
///   menu when [`units`](Rulers::units) lists units, and reports [`RulersOutput::context`] either way;
///   [`corner_menu`](Rulers::corner_menu) `false` leaves the corner out. [`arrow_pointer`](Rulers::arrow_pointer)
///   keeps the default arrow over the strips and the corner. The menu's rows are also the [`RulerCommands`].
/// - A double press on a strip places a guide at once. With [`double_press_guide`](Rulers::double_press_guide) `false`
///   it reports the strip in [`RulersOutput::double_pressed`] instead, for an app that opens its ruler settings from it.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(canvas_control, content_painter, overlay)]
pub struct Rulers<'a> {
    #[common]
    common: Common,
    zero: Bind<'a, Point>,
    /// Whether the zero point is locked: no drag and no reset.
    #[prop]
    origin_locked: bool,
    /// Whether the rulers take the pointer; `false` paints them only.
    #[prop]
    interactive: bool,
    /// The margin bands of the strips.
    #[prop]
    margins: RulerMargins,
    /// The units the secondary click's menu offers; the unit of the top ruler is checked. Without it the rulers open
    /// no menu.
    #[prop]
    units: Option<&'a [UnitKind]>,
    /// Whether a secondary click on the corner, or the Menu key or Shift+F10 on the focused corner, opens the units
    /// menu and reports [`RulersOutput::context`]. On by default; off, a secondary click on the corner opens nothing
    /// and the strips keep their menu.
    #[prop]
    corner_menu: bool,
    /// Whether the pointer stays the default arrow over the strips and the corner. Off by default: a resize pointer
    /// across each strip and cross hairs over the corner.
    #[prop]
    arrow_pointer: bool,
    /// Whether a double press on a strip places a guide at once. On by default; off, it reports the strip in
    /// [`RulersOutput::double_pressed`] and that press places no guide, also when it goes on as a drag.
    /// A press keeps the value it began with.
    #[prop]
    double_press_guide: bool,
    /// The app's own snapping of the zero point, for an app whose snap targets are not a [`Snap`]'s. Each step of a
    /// corner drag, its release too, passes the document point where the zero point would land (after Shift's ticks or
    /// the canvas's [`Snap`]) with the view on screen in this pass, whose zoom gives the app's snap distance, and takes
    /// the point this gives. The cross hairs, the readout, the ticks and [`RulersOutput::zero`] have that point in the
    /// same pass, while the body's [`CanvasSpace`] still has the zero point the pass began with. It is asked before
    /// the body is shown, only while the drag's edit is open and not while the pointer is over the corner, where the
    /// zero point goes back to its start. If the point or its screen position is not finite, the zero point lands
    /// where it would without the app's snapping.
    #[prop]
    origin_snap: Option<OriginSnap<'a>>,
    /// The face; unset, the scope's component set picks it ([`RulerFace::of`]).
    #[style_key]
    #[prop]
    face: Option<RulerFace>,
    /// The canvas's space and snap in this pass, which the canvas hands to the rulers it shows.
    space: Option<CanvasSpace>,
    /// The depth of the strips the canvas leaves for the rulers it shows; `None` for rulers shown on their own, which
    /// take their style's.
    strips: Option<f32>,
    snap: Option<Snap>,
    guide: Option<GuideDrag>,
    picked: Option<UnitKind>,
    context: Option<RulerPart>,
    double_pressed: Option<RulerPart>,
    /// Keys the top strip (the x axis' ruler) for automation with `key`, a whole key the host supplies.
    #[prop(into)]
    top_key: Option<Arc<str>>,
    /// Keys the left strip (the y axis' ruler) for automation with `key`, a whole key the host supplies.
    #[prop(into)]
    left_key: Option<Arc<str>>,
    /// The rulers count `x` and `y` of their units for each ruler unit of the canvas along that axis: their ticks,
    /// labels, readouts and Shift's snap, while guides and the canvas keep the canvas's units. A monitor whose pixels are
    /// not square passes `1 / pixel_aspect` for `x`, so its top ruler counts frame pixels. A scale that is not finite
    /// and positive counts as 1.
    #[prop(quantity = "ruler units per canvas unit")]
    unit_scale: (f64, f64),
}

impl<'a> Rulers<'a> {
    /// Rulers named `label` that edit the zero point `zero` (document units). The canvas reads its zero from here;
    /// the units are the canvas's ([`Canvas::rulers`](super::Canvas::rulers)).
    pub fn new(label: impl Into<Label>, zero: Bind<'a, Point>) -> Self {
        Rulers {
            common: Common::new(),
            zero,
            origin_locked: false,
            interactive: true,
            margins: RulerMargins::default(),
            units: None,
            corner_menu: true,
            arrow_pointer: false,
            double_press_guide: true,
            origin_snap: None,
            face: None,
            space: None,
            strips: None,
            snap: None,
            guide: None,
            picked: None,
            context: None,
            double_pressed: None,
            top_key: None,
            left_key: None,
            unit_scale: (1.0, 1.0),
        }
        .label(label)
        .ltr_axis()
    }

    /// The canvas's ruler units in `space` as these rulers count them, after [`Rulers::unit_scale`]; a scale that is
    /// not finite and positive counts as 1.
    fn counted(&self, space: &CanvasSpace) -> CanvasRulers {
        let valid = |scale: f64| if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
        let mut rulers = space.rulers();
        rulers.x.units.per_doc *= valid(self.unit_scale.0);
        rulers.y.units.per_doc *= valid(self.unit_scale.1);
        rulers
    }

    /// The part of the canvas's rect `full` inside the strips: where the view lies.
    pub fn content_rect(cx: &StyleCx<'_>, full: Rect) -> Rect {
        Self::content_rect_of(full, Self::shown_depth(cx))
    }

    /// The top strip, the left strip and the corner where they meet inside the canvas's rect `full`, each as thick as
    /// the canvas's own rulers, for a ruler of another component (a text ruler, a page ruler) that lies along them.
    pub fn strips(ui: &egui::Ui, full: Rect) -> (Rect, Rect, Rect) {
        let env = crate::runtime::env::Env::of(ui);
        let cx = StyleCx::of_env(ui.ctx(), &env);
        strips(full, Self::shown_depth(&cx))
    }

    /// The depth of the rulers' strips in the scope of `cx`, in their style as the app left it.
    fn shown_depth(cx: &StyleCx<'_>) -> f32 {
        if !cx.adjusts::<RulersStyle>() {
            return thickness(cx);
        }
        cx.adjusted_style(Rulers::style(cx, RulersStyleKey { face: None })).depth(&cx.tokens.typography)
    }

    /// The ticks of one ruler over `values` (ruler units from the zero point): the one tick rule of every ruler, so a
    /// text ruler or a page view's ruler shows the same ticks as the canvas's. One labelled step beyond each end is
    /// included. `zoom` is screen points per document unit along the axis. Empty when the units are unusable.
    pub fn ticks(units: &RulerUnits, rule: TickRule<'_>, zoom: f64, values: std::ops::RangeInclusive<f64>) -> Vec<RulerTick> {
        ticks::ticks(units, rule, zoom, values)
    }

    /// The zero point the binding holds, which the canvas publishes in its space.
    pub(super) fn zero(&self) -> Point {
        Self::zero_of(self.zero.value())
    }

    /// While the zero point is dragged: the lines through it across the view, and its readout at the pointer.
    fn paint_zero_drag(&self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>, space: &CanvasSpace, zero: Point) {
        let (draw, style) = (ui.draw(), cx.style);
        let visible = space.view.visible();
        for (from, to) in
            [(Point::new(zero.x, visible.y0), Point::new(zero.x, visible.y1)), (Point::new(visible.x0, zero.y), Point::new(visible.x1, zero.y))]
        {
            let path = PaintShape::Path(vec![space.view.to_screen(from), space.view.to_screen(to)]);
            draw.stroke(&path, StrokeWidth::Thick, style.halo);
            draw.stroke(&path, StrokeWidth::Thin, style.cross);
        }
        if let Some(at) = crate::runtime::pointer::frame(&cx.core.ctx).pos {
            let numbers = cx.env.units();
            let rulers = self.counted(space);
            let rows =
                [(Label::from("X"), rulers.x.format_value(&numbers, zero.x, 0.0)), (Label::from("Y"), rulers.y.format_value(&numbers, zero.y, 0.0))];
            readout(cx, at, &rows);
        }
    }

    fn zero_of(value: Option<&Point>) -> Point {
        value.copied().unwrap_or(Point::ZERO)
    }

    /// The canvas's space and snap of this pass, and the `strips` it leaves: the canvas shows the rulers and hands
    /// them over.
    pub(super) fn on_canvas(mut self, space: Option<CanvasSpace>, snap: Option<Snap>, strips: Insets) -> Self {
        self.strips = Some(strips.start);
        self.space = space;
        self.snap = snap;
        self
    }

    /// The units the canvas published, whatever the pass.
    fn published(&self) -> CanvasRulers {
        self.space.map(|space| self.counted(&space)).unwrap_or_default()
    }

    /// The depth of the strips: what the canvas leaves for them, or the style's.
    fn depth(&self, style: &RulersStyle, env: &EnvView<'_>) -> f32 {
        self.strips.unwrap_or_else(|| style.depth(env.type_sizes()))
    }

    /// Where the zero point lands for the pointer at `pos`: with Shift on the nearest tick of the rulers counting from
    /// `start`, where the drag began, else where the canvas's snap puts it, then where
    /// [`origin_snap`](Self::origin_snap) moves that point.
    fn landing(&self, space: &CanvasSpace, pos: Pos2, mods: Mods, start: Point) -> Point {
        let doc = space.view.to_doc(pos);
        let rulers = self.counted(space);
        let snap = self.snap.as_ref();
        let (x, y) = if mods.shift {
            (
                rulers.x.units.snap_to_tick(doc.x, start.x, space.view.zoom_x(), LABEL_STEP_MIN),
                rulers.y.units.snap_to_tick(doc.y, start.y, space.view.zoom, LABEL_STEP_MIN),
            )
        } else if let Some(snap) = snap {
            let at = snap.apply_point(doc, mods, SnapKinds::ALL);
            (at.x, at.y)
        } else {
            (doc.x, doc.y)
        };
        let at = round_zero(Point::new(x, y));
        self.origin_snap
            .map(|snap| snap(at, &space.view))
            .filter(|snapped| snapped.is_finite() && space.view.to_screen(*snapped).is_finite())
            .unwrap_or(at)
    }

    /// Whether a double press on the strip `part` places a guide: as asked when its press began, through its release or
    /// cancel.
    fn places_guide(&self, part: RulerPart, cx: &mut Cx<'_, Self>) -> bool {
        let Some(start) = cx.part(part.part()).press.phase.start() else {
            return self.double_press_guide;
        };
        let press = (start.time, start.clicks);
        let slot = cx.press_slot::<StripPress>();
        match *slot {
            Some(held) if held.press == press => held.places_guide,
            _ => {
                *slot = Some(StripPress { press, places_guide: self.double_press_guide });
                self.double_press_guide
            }
        }
    }

    /// The guide a drag from `part` reports in this pass, if it runs one.
    /// `places_guide` is [`double_press_guide`](Self::double_press_guide) as the press began.
    fn drag_out(&self, part: RulerPart, places_guide: bool, cx: &Cx<'_, Self>, space: &CanvasSpace, zero: Point, content: Rect) -> Option<GuideDrag> {
        let press = cx.part(part.part()).press;
        let start = press.phase.start().filter(|start| start.button == PointerButton::Primary)?;
        if !places_guide && start.clicks >= 2 {
            return None;
        }
        let (phase, pos) = match press.phase {
            PressPhase::DragStart { pos, .. } => (GesturePhase::Begin, pos),
            PressPhase::Drag { pos, .. } => (GesturePhase::Update, pos),
            PressPhase::Release { pos, click: false, .. } => (GesturePhase::Commit, pos),
            PressPhase::Cancel { .. } => (GesturePhase::Cancel, start.origin),
            PressPhase::Down { .. } if press.double_pressed() => (GesturePhase::Commit, start.origin),
            _ => return None,
        };
        let along = if press.mods.alt { across_axis(part.guide_along()) } else { part.guide_along() };
        // PLAN: a double press lies on the strip itself, outside `content`; the guides' bounds decide whether it lands.
        let at = (phase != GesturePhase::Cancel && (press.double_pressed() || content.contains(pos))).then(|| {
            let across = coordinate_across(along, space.view.to_doc(pos));
            if press.mods.shift && self.snap.as_ref().is_none_or(|snap| snap.options().on) {
                let (text, _) = self.counted(space).across(along);
                let (origin, zoom) = match along {
                    Axis::X => (zero.y, space.view.zoom),
                    _ => (zero.x, space.view.zoom_x()),
                };
                text.units.snap_to_tick(across, origin, zoom, LABEL_STEP_MIN)
            } else {
                across
            }
        });
        Some(GuideDrag::new_guide(along, phase, at, press.mods))
    }

    /// The ticks of one ruler along `strip`, each with its screen coordinate along the strip.
    fn axis_ticks(text: &RulerText, level: &CanvasView, strip: Rect, part: RulerPart, zero: Point) -> Vec<(RulerTick, f32)> {
        let vertical = part == RulerPart::Vertical;
        let units = &text.units;
        if !(units.per_doc.is_finite() && units.per_doc > 0.0) {
            return Vec::new();
        }
        let value_at = |pos: Pos2| {
            let doc = level.to_doc(pos);
            (if vertical { doc.y - zero.y } else { doc.x - zero.x }) * units.per_doc
        };
        let screen_at = |value: f64| {
            let along = value / units.per_doc;
            if vertical { level.to_screen(Point::new(zero.x, zero.y + along)).y } else { level.to_screen(Point::new(zero.x + along, zero.y)).x }
        };
        let (a, b) = if vertical { (strip.left_top(), strip.left_bottom()) } else { (strip.left_top(), strip.right_top()) };
        let (v0, v1) = (value_at(a), value_at(b));
        let zoom = if vertical { level.zoom } else { level.zoom_x() };
        ticks::ticks(units, TickRule::Metric, zoom, v0.min(v1)..=v0.max(v1)).into_iter().map(|tick| (tick, screen_at(tick.value))).collect()
    }
}

impl Component for Rulers<'_> {
    const ROLE: Role = Role::GROUP;
    const KEYS: KeyUse = KeyUse::CANVAS;
    type Style = RulersStyle;
    type Output = RulersOutput;

    fn style(cx: &StyleCx<'_>, key: RulersStyleKey) -> RulersStyle {
        let c = &cx.tokens.color;
        let strip = cx.env::<RulerStrip>();
        let pad = cx.tokens.space.gap.tight;
        RulersStyle {
            metrics: Metrics::new(),
            thickness: thickness(cx),
            across: across(cx),
            strip,
            pad,
            above: pad,
            face: key.face.unwrap_or(RulerFace::of(cx.set())),
            numbers: cx.env::<RulerNumbers>(),
            locked_mark: cx.env::<LockedZeroMark>(),
            fill: cx.color(c.surface.chrome),
            well: cx.color(c.surface.sunken),
            shade: cx.color(c.surface.canvas),
            label: TextLook::new(LABEL_ROLE, Stateful::new(cx.color(c.text.muted))),
            marker: cx.color(c.text.normal),
            cross: cx.color(c.overlay.stroke),
            halo: cx.color(c.overlay.halo),
            origin_mark: cx.tokens.size.handle.md,
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::splat(self.depth(cx.style, &cx.env))
    }

    fn bind(&mut self) -> Option<BindMut<'_, Point>> {
        Some(self.zero.reborrow())
    }

    /// The strips and the corner: parts at handle priority. The corner is a Tab stop that the arrow keys move; a
    /// strip's keyboard path is the guide dialog.
    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let (top, left, corner) = strips(rect, self.depth(cx.style, &cx.env));
        let space = self.space;
        let handle = HitPriority::new(HitLevel::Handle, 0);
        for (part, strip) in [(RulerPart::Horizontal, top), (RulerPart::Vertical, left)] {
            let declared = cx.part(part.part(), strip).priority(handle).pointer_only("the New Guide... command places a guide by number");
            if self.interactive {
                // A drag begins a guide under the pointer, so a long hold starts none: a slow click at the strip's edge
                // would place one.
                let declared = declared.sense(Sense::DRAG | Sense::CLICK | Sense::CONTEXT_CLICK);
                if let Some(space) = space.filter(|_| !self.arrow_pointer) {
                    declared.cursor(resize_cursor(&space.view, motion_across(part.guide_along())));
                }
            }
        }
        let declared = cx.part(CORNER, corner).priority(handle);
        if self.interactive {
            // A drag puts the zero point under the pointer, so a long hold starts none.
            let sense = if self.origin_locked {
                Sense::CLICK | Sense::CONTEXT_CLICK
            } else {
                Sense::DRAG | Sense::CLICK | Sense::CONTEXT_CLICK | Sense::TAKE_FOCUS
            };
            let declared = declared.sense(sense);
            if self.origin_locked {
                declared.pointer_only("the zero point is locked");
            } else if self.arrow_pointer {
                declared.focusable();
            } else {
                declared.cursor(CursorIcon::Crosshair).focusable();
            }
        } else {
            declared.pointer_only("the rulers only show");
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let Some(space) = self.space else { return };
        let (_, _, corner) = strips(cx.rect, self.depth(cx.style, &cx.env));
        let content = Rulers::content_rect_of(cx.rect, self.depth(cx.style, &cx.env));
        let zero = Self::zero_of(cx.value());
        let popup = cx.popup("menu");

        for part in [RulerPart::Horizontal, RulerPart::Vertical] {
            let places_guide = self.places_guide(part, cx);
            if let Some(drag) = self.drag_out(part, places_guide, cx, &space, zero, content) {
                self.guide = Some(drag);
            }
            if !places_guide && cx.part(part.part()).press.double_pressed() {
                self.double_pressed = Some(part);
            }
        }

        let press = cx.part(CORNER).press;
        let started = press.phase.start().filter(|start| start.button == PointerButton::Primary);
        if started.is_some() && !self.origin_locked {
            // Every step of the drag proposes where it lands, its start and its release too: a drag of one move lands.
            // A release lands only while the drag's edit is open: a cancelled drag stays cancelled.
            let land = |pos: Pos2, start: Point| if corner.contains(pos) { start } else { self.landing(&space, pos, press.mods, start) };
            if matches!(press.phase, PressPhase::DragStart { .. }) {
                *cx.press_slot::<Point>() = Some(zero);
                cx.begin();
            }
            let open = matches!(cx.gesture(), Some(GesturePhase::Begin | GesturePhase::Update));
            match press.phase {
                PressPhase::DragStart { pos, .. } | PressPhase::Drag { pos, .. } if open => {
                    let start = cx.press_slot::<Point>().unwrap_or(zero);
                    cx.propose(land(pos, start));
                }
                PressPhase::Release { pos, click: false, .. } if open => {
                    let start = cx.press_slot::<Point>().unwrap_or(zero);
                    cx.propose(land(pos, start));
                    cx.commit();
                }
                _ => {}
            }
            if press.double_pressed() {
                cx.set(Point::ZERO);
            }
        }
        let focused = cx.active_part().is_some_and(|part| part.key == CORNER);
        if focused && !self.origin_locked && self.interactive {
            let mut nudged = None;
            while let Some((direction, mods)) = cx.intents().take_nudge() {
                let step = if mods.shift { NUDGE_FAR } else { NUDGE };
                let from = nudged.unwrap_or(zero);
                let mut at = round_zero(Point::new(from.x + f64::from(direction.x) * step, from.y + f64::from(direction.y) * step));
                // The axis the key does not move keeps its exact value, as `origin_snap` may have put it on a target.
                if direction.x == 0.0 {
                    at.x = from.x;
                }
                if direction.y == 0.0 {
                    at.y = from.y;
                }
                nudged = Some(at);
            }
            if let Some(at) = nudged {
                cx.set(at);
            }
        }

        // Without the corner's menu the corner still senses the secondary click and takes the Menu key and Shift+F10,
        // then opens nothing, so neither reaches anything beneath or around it. It is not asked for a menu at all, so
        // it neither offers one nor records a context request.
        if !self.corner_menu && focused {
            cx.intents().take(Intent::ContextMenu);
        }
        let opened = [RulerPart::Horizontal, RulerPart::Vertical, RulerPart::Corner]
            .into_iter()
            .filter(|&part| part != RulerPart::Corner || self.corner_menu)
            .find_map(|part| context_menu(cx, part.part()).map(|at| (part, at)));
        if let Some((part, at)) = opened.filter(|_| self.interactive) {
            self.context = Some(part);
            if self.units.is_some() {
                cx.memory::<MenuAt>().0 = Some(at);
                popup.open(cx);
            }
        }
    }

    /// The units menu: the units with the top ruler's checked, then Reset Zero Point.
    fn overlay(&mut self, ui: &mut OverlayUi<'_>, cx: &mut Cx<'_, Self>) {
        let Some(units) = self.units else { return };
        let popup = cx.popup("menu");
        let numbers = cx.env.units();
        let words = cx.words::<CanvasWords>();
        let shown = self.published().x.kind;
        // A menu row's `&` marks its mnemonic, so the `&` of a unit's name ("Feet & Inches") is doubled to show as written.
        let row_name = |kind: UnitKind| Label::from(numbers.name(kind).as_str().replace('&', "&&"));
        let mut entries: Vec<Entry<MenuRow>> =
            units.iter().map(|&kind| Entry::new(MenuRow::Unit(kind), row_name(kind)).checked(kind == shown)).collect();
        entries.push(Entry::separator());
        entries.push(Entry::new(MenuRow::ResetZero, Label::from(words.ruler_reset_zero.as_str().to_owned())).enabled(!self.origin_locked));
        let name = Label::from(words.ruler_menu.as_str().to_owned());
        let at = cx.memory::<MenuAt>().0.unwrap_or(cx.rect.min);
        let layer = crate::menu::layer(false).anchor(Anchor::Point(at));
        if let Some(pick) = ui.show(popup, layer, |ui, _| Menu::inline(name.clone()).pick(ui, &entries)) {
            match pick.picked {
                Some(MenuRow::Unit(kind)) => self.picked = Some(kind),
                Some(MenuRow::ResetZero) => cx.set(Point::ZERO),
                None => {}
            }
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let style = cx.style;
        let (top, left, corner) = strips(cx.rect, self.depth(cx.style, &cx.env));
        let zero = Self::zero_of(cx.value());
        let space = self.space;
        let rect = |rect: Rect| PaintShape::Rect(rect, CornerRadius::ZERO);
        let dragging = matches!(cx.gesture(), Some(GesturePhase::Begin | GesturePhase::Update));

        if let Some(space) = space.filter(|_| dragging) {
            self.paint_zero_drag(ui, cx, &space, zero);
        }

        let draw = ui.draw();
        draw.fill(&rect(top), style.fill);
        draw.fill(&rect(left), style.fill);

        // The corner: its fill and the "+" that marks the zero point a drag from it moves. Under `LockedZeroMark::Hidden`
        // a locked zero point, which does not move, shows no "+".
        let movable = !self.origin_locked || style.locked_mark == LockedZeroMark::Shown;
        let paint_corner = || {
            draw.fill(&rect(corner), style.fill);
            if !movable {
                return;
            }
            let (c, arm) = (corner.center(), style.origin_mark / 2.0);
            for (from, to) in [(c - Vec2::new(arm, 0.0), c + Vec2::new(arm, 0.0)), (c - Vec2::new(0.0, arm), c + Vec2::new(0.0, arm))] {
                draw.stroke(&PaintShape::Path(vec![from, to]), StrokeWidth::Thin, style.marker);
            }
        };
        let Some(space) = space else {
            paint_corner();
            return;
        };
        let face = style.face;
        let level = space.view.level(zero);
        let rulers = self.counted(&space);
        let text_of = |part: RulerPart| if part == RulerPart::Vertical { rulers.y } else { rulers.x };
        // The divider is painted inside each strip's inner edge; the ticks keep clear of it so they keep their full
        // length, and the centred face's bar is inset in what is left.
        let band = draw.rule_width(RuleKind::Divider);
        let tick_strip = |part: RulerPart, strip: Rect| {
            if part == RulerPart::Vertical {
                Rect::from_min_max(strip.min, Pos2::new(strip.right() - band, strip.bottom()))
            } else {
                Rect::from_min_max(strip.min, Pos2::new(strip.right(), strip.bottom() - band))
            }
        };
        let painter = ui.content_painter(cx);
        let parts = [(RulerPart::Horizontal, top, TickEdge::Bottom), (RulerPart::Vertical, left, TickEdge::Right)];
        let bars = parts.map(|(part, strip, edge)| painter.ruler_bar(tick_strip(part, strip), edge, face));
        if face == RulerFace::Centred {
            for bar in &bars {
                draw.fill(&rect(*bar), style.well);
            }
        }
        // The edge face shades the margin bands across the strip in the well colour; the centred face shades them on
        // its bar, as the text ruler shades its margins.
        let mut margin_bands: [Vec<Rect>; 2] = [Vec::new(), Vec::new()];
        for (((part, strip, _), spans), (bar, bands)) in
            parts.iter().zip([&self.margins.horizontal, &self.margins.vertical]).zip(bars.iter().zip(margin_bands.iter_mut()))
        {
            let vertical = *part == RulerPart::Vertical;
            let across = match face {
                RulerFace::Edge => *strip,
                RulerFace::Centred => *bar,
            };
            for span in spans {
                let at = |along: f64| {
                    let p = if vertical { Point::new(zero.x, along) } else { Point::new(along, zero.y) };
                    let s = level.to_screen(p);
                    if vertical { s.y } else { s.x }
                };
                let (a, b) = (at(span.start), at(span.end));
                let (lo, hi) = (a.min(b), a.max(b));
                let shaded = if vertical {
                    Rect::from_min_max(Pos2::new(across.left(), lo), Pos2::new(across.right(), hi))
                } else {
                    Rect::from_min_max(Pos2::new(lo, across.top()), Pos2::new(hi, across.bottom()))
                };
                let shaded = shaded.intersect(across);
                if shaded.is_positive() {
                    draw.fill(&rect(shaded), if face == RulerFace::Centred { style.shade } else { style.well });
                    bands.push(shaded);
                }
            }
        }

        let numbers = cx.env.units();
        let label = &style.label;
        let color = cx.resolve(&label.color);
        let size = label.size(&ui.env.tokens.typography);
        let above = style.above(&ui.env.tokens, self.depth(cx.style, &cx.env), size);
        // A label is painted where the strip shows it: it overlaps the strip and stays inside the rulers' rect, so a
        // label that hangs off an end of the strip is left out. The centred face numbers no margin band.
        let shows = |strip: Rect, text: Rect| text.intersects(strip) && cx.rect.contains_rect(text);
        for (((part, strip, edge), bar), bands) in parts.into_iter().zip(bars).zip(&margin_bands) {
            let vertical = part == RulerPart::Vertical;
            let ticks = Self::axis_ticks(&text_of(part), &level, strip, part, zero);
            // A label as long along the strip as the room between labelled ticks would run into the next one.
            let majors: Vec<f32> = ticks.iter().filter(|(tick, _)| tick.rank == TickRank::Major).map(|(_, at)| *at).collect();
            let room = majors.windows(2).map(|pair| (pair[1] - pair[0]).abs()).fold(f32::INFINITY, f32::min);
            let origin = if vertical { bar.top() } else { bar.left() };
            let marks: Vec<Tick> = ticks.iter().map(|(tick, at)| Tick::new(*at - origin, tick.rank)).collect();
            let fits = |label: Rect| (if vertical { label.height() } else { label.width() }) + style.pad < room;
            // The box a laid-out label takes: its line, without the leading a slim strip leaves out.
            let boxed_at =
                |min: Pos2, layout: &TextLayout| Rect::from_min_size(min, layout.size()).shrink2(Vec2::new(0.0, style.leading(layout, size)));
            let mut galleys = Vec::new();
            // The top numbers and the whole columns of the stacked numbers: a tick between two characters cuts a
            // number as one through a character does. Upright left numbers keep every tick.
            let mut columns = Vec::new();
            let stacked = vertical && style.numbers == RulerNumbers::Stacked;
            for (tick, at) in ticks.iter().filter(|(tick, _)| tick.rank == TickRank::Major) {
                let text = text_of(part).tick_label(&numbers, tick.value, tick.step);
                if vertical && !stacked {
                    // Upright: the number reads across the strip just below its tick, cut at the strip's edge.
                    let layout = draw.layout(&TextRun::new(text).look(label).color(color), f32::INFINITY);
                    let boxed = match face {
                        RulerFace::Edge => Rect::from_min_size(Pos2::new(strip.left() + style.pad, at + style.pad), layout.size()),
                        RulerFace::Centred => Rect::from_center_size(Pos2::new(bar.center().x, *at), layout.size()),
                    };
                    let column = boxed.intersect(strip);
                    let clear = face == RulerFace::Edge || !bands.iter().any(|band| band.intersects(column));
                    // The ticks between labels run past an upright number as they do in a video monitor's rulers, so
                    // no shorter tick leaves it out (only a stacked column is cut in two by one).
                    if column.is_positive() && cx.rect.contains_rect(column) && clear && fits(boxed) {
                        galleys.push((boxed.min, layout));
                    }
                } else if vertical {
                    // One character per line, centred in the strip: a narrow "1" lines up with a "0".
                    let layouts: Vec<_> =
                        text.chars().map(|ch| draw.layout(&TextRun::new(ch.to_string()).look(label).color(color), f32::INFINITY)).collect();
                    let placed = style.stack(layouts, size, strip, bar, *at, room);
                    let column = placed.iter().fold(Rect::NOTHING, |all, (at, layout)| all.union(boxed_at(*at, layout)));
                    if !fits(column) {
                        continue;
                    }
                    if face == RulerFace::Centred && (!shows(strip, column) || bands.iter().any(|band| band.intersects(column))) {
                        continue;
                    }
                    columns.push(column);
                    for (at, layout) in placed {
                        if shows(strip, boxed_at(at, &layout)) {
                            galleys.push((at, layout));
                        }
                    }
                } else {
                    let layout = draw.layout(&TextRun::new(text).look(label).color(color), f32::INFINITY);
                    let min = match face {
                        RulerFace::Edge => Pos2::new(at + style.pad, strip.top() + above - style.leading(&layout, size)),
                        RulerFace::Centred => RulerFace::centred_number(bar, edge, *at, layout.size()).min,
                    };
                    let boxed = boxed_at(min, &layout);
                    let clear = face == RulerFace::Edge || !bands.iter().any(|band| band.intersects(boxed));
                    if shows(strip, boxed) && clear && fits(boxed) {
                        columns.push(boxed);
                        galleys.push((min, layout));
                    }
                }
            }
            let marks = if face == RulerFace::Edge {
                beside_edge_numbers(bar, edge, marks, &columns, (band + 1.0 / painter.pixels_per_point()) / 2.0)
            } else {
                let boxes: Vec<Rect> = galleys.iter().map(|(at, layout)| boxed_at(*at, layout)).collect();
                face.beside_numbers(edge, origin, marks, &boxes, style.pad)
            };
            painter.ticks(bar, edge, face, &marks);
            if vertical && !stacked {
                draw.clipped(strip, |draw| {
                    for (at, layout) in &galleys {
                        draw.galley(*at, layout);
                    }
                });
            } else {
                for (at, layout) in &galleys {
                    draw.galley(*at, layout);
                }
            }
        }

        if let Some(at) = crate::runtime::pointer::frame(&cx.core.ctx).pos.filter(|at| cx.rect.contains(*at)) {
            for marker in [[Pos2::new(at.x, top.top()), Pos2::new(at.x, top.bottom())], [Pos2::new(left.left(), at.y), Pos2::new(left.right(), at.y)]]
            {
                draw.stroke(&PaintShape::Path(marker.to_vec()), StrokeWidth::Thin, style.marker);
            }
        }

        paint_corner();
        draw.edge_rule(RuleKind::Divider, top, RectSide::Bottom);
        draw.edge_rule(RuleKind::Divider, left, RectSide::Right);
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let words = cx.words::<CanvasWords>();
        let names = [
            (RulerPart::Horizontal, Role::GROUP, &words.ruler_horizontal),
            (RulerPart::Vertical, Role::GROUP, &words.ruler_vertical),
            (RulerPart::Corner, Role::BUTTON, &words.ruler_origin),
        ];
        for (part, role, name) in names {
            let node = access.node(part.part(), role);
            node.name = Name::Text(name.as_str().to_owned());
            let key = match part {
                RulerPart::Horizontal => self.top_key.clone(),
                RulerPart::Vertical => self.left_key.clone(),
                _ => None,
            };
            if let Some(key) = key {
                node.full_key(key);
            }
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> RulersOutput {
        let zero = cx.edit_response();
        let content = Rulers::content_rect_of(cx.rect, self.depth(cx.style, &cx.env));
        RulersOutput { zero, guide: self.guide, unit_picked: self.picked, context: self.context, double_pressed: self.double_pressed, content }
    }
}

impl Rulers<'_> {
    fn content_rect_of(rect: Rect, thickness: f32) -> Rect {
        Rect::from_min_max(rect.min + Vec2::splat(thickness), rect.max)
    }
}

/// What the rulers report in a pass.
#[derive(Debug)]
#[non_exhaustive]
pub struct RulersOutput {
    /// The zero point (document units): a corner drag's gesture, a nudge of the focused corner, or the reset to the
    /// document's origin (a double click on the corner, the menu's Reset Zero Point).
    pub zero: EditResponse<Point>,
    /// The guide a drag from a strip is placing in this pass. The app forwards it to the guides control; it ends
    /// with a `Commit` or a `Cancel`, and a position of `None` removes the guide. A double press on a strip reports
    /// one in phase `Commit` without a `Begin` before it, unless [`Rulers::double_press_guide`] is off.
    pub guide: Option<GuideDrag>,
    /// A unit picked from the rulers' own menu ([`Rulers::units`]): the app keeps it as the ruler unit.
    pub unit_picked: Option<UnitKind>,
    /// A strip or the corner was clicked with the secondary button, or the focused corner asked for its menu (the Menu
    /// key, Shift+F10).
    pub context: Option<RulerPart>,
    /// The strip that was double pressed in this pass, with [`Rulers::double_press_guide`] off. Never the corner, whose
    /// double click resets [`zero`](Self::zero).
    pub double_pressed: Option<RulerPart>,
    content: Rect,
}

impl RulersOutput {
    /// The part of the canvas's rect inside the strips: where the view lies.
    pub fn content_rect(&self) -> Rect {
        self.content
    }
}

impl Deref for RulersOutput {
    type Target = EditResponse<Point>;

    fn deref(&self) -> &Self::Target {
        &self.zero
    }
}

impl Outcome for RulersOutput {
    type Value = Point;

    fn response(&self) -> &Response {
        &self.zero.response
    }

    #[cfg(feature = "testing")]
    fn story_facts(&self) -> crate::testing::StoryOutput {
        self.zero.story_facts()
    }
}
