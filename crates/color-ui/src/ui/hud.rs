//! [`ColorHud`]: the colour area with a hue strip beside it or a hue ring round it, in a popover at a point, driven by
//! the host's press.

use self::ring::HueRing;
pub use self::ring::HueRingStyle;
use super::strip;
use super::{ColorArea, ColorStrip, WheelGeometry};
use crate::AreaMode;
use craft_behavior::geometry::geom::clip_segment;
use craft_behavior::kurbo::{Point, Rect as PlaneRect};
use craft_behavior::{CancelReason, EditEvent, EditEvents, GesturePhase, Insets, Metrics, PartKey, PointerButton, PointerEvent, Sense};
use craft_theme::{ModelValues, Srgba};
use craft_ui::contract::overlay::{PopupRegion, layer_room};
use craft_ui::contract::{
    Access, Bind, BindMut, Common, Component, Cx, DisabledLook, Edit as _, EditResponse, EscapeEdit, MeasureCx, Meta as _, Numeric, Outcome,
    POPOVER_PAD, PaintUi, PartsCx, Pattern, Props as _, Role, Show as _, ShowContainer as _, pad_of,
};
use craft_ui::popover::Popover;
use craft_ui::runtime::env::{Env, Label};
use craft_ui::runtime::focus::Initial;
use craft_ui::runtime::frame;
use craft_ui::runtime::overlay::CloseReason;
use craft_ui::runtime::pointer;
use craft_ui::style::{ComponentStyle, StyleCx, resolve_style};
use egui::emath::TSTransform;
use egui::{Pos2, Rect, Response, Ui, Vec2, pos2, vec2};

mod ring;
#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The model the HUD picks in: saturation and brightness across and down, hue in the strip.
const MODE: AreaMode = AreaMode::Hue;

/// The area's part of the HUD's content: painted as the look of `ColorArea`, which senses nothing.
const AREA: PartKey = PartKey::new("area");

/// The hue control's part of the HUD's content: painted as the look of `ColorStrip`, or as a [`HueRing`].
const HUE: PartKey = PartKey::new("hue");

/// The colour of a HUD whose binding shows none.
const BLACK: Srgba = Srgba::rgb(0.0, 0.0, 0.0);

/// `color` in the HUD's model, with `hue` in place of the hue of a colour that has none: a grey, black or white
/// (saturation or brightness under 1 of 100, as the Color panel reads a grey).
fn values_of(color: Srgba, hue: Option<f32>) -> ModelValues {
    let mut values = MODE.model().from_srgb(color);
    if let Some(hue) = hue
        && (values.values[1] < 1.0 || values.values[2] < 1.0)
    {
        values.values[0] = hue;
    }
    values
}

/// The shape and sizes of a [`ColorHud`], in points, which a host gives through [`ColorHud::geometry`] in place of the
/// strip shape's sizes from theme tokens. Points follow the display scaling, not a document's zoom: the HUD is the same
/// size on screen at every zoom.
///
/// The hue is picked on a strip beside the square ([`HudGeometry::new`]) or on a ring round it ([`HudGeometry::ring`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HudGeometry(Geometry);

impl HudGeometry {
    /// A square `square` wide and tall, and a strip `strip_width` wide, `gap` right of the square and as tall as it.
    /// The width is the strip's whole rect, the room of its markers included. A size below zero, or not a number, is
    /// taken as zero.
    pub fn new(square: Vec2, strip_width: f32, gap: f32) -> Self {
        HudGeometry(Geometry { square: positive(square), hue: HueShape::Strip { width: strip_width.max(0.0), gap: gap.max(0.0) } })
    }

    /// A square `square` wide and tall in the middle of a hue ring `diameter` across, whose band is `band` wide. The
    /// hue runs clockwise from red at the top. A size below zero, or not a number, is taken as zero, and the band is
    /// at most the ring's radius.
    pub fn ring(square: Vec2, diameter: f32, band: f32) -> Self {
        let diameter = diameter.max(0.0);
        HudGeometry(Geometry { square: positive(square), hue: HueShape::Ring { diameter, band: band.max(0.0).min(diameter / 2.0) } })
    }
}

fn positive(size: Vec2) -> Vec2 {
    vec2(size.x.max(0.0), size.y.max(0.0))
}

/// The hue control beside or round the square, and its sizes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum HueShape {
    /// Right of the square and as tall as it.
    Strip { width: f32, gap: f32 },
    /// Round the square, with the same centre.
    Ring { diameter: f32, band: f32 },
}

/// The sizes of the HUD's content, from the style or the host, so that nothing is measured in an earlier pass.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Geometry {
    square: Vec2,
    hue: HueShape,
}

impl Geometry {
    /// The host's sizes, else the style's.
    fn chosen(host: Option<HudGeometry>, style: &HudPickStyle) -> Self {
        host.map_or_else(|| style.geometry(), |host| host.0)
    }

    fn size(self) -> Vec2 {
        match self.hue {
            HueShape::Strip { width, gap } => vec2(self.square.x + gap + width, self.square.y),
            HueShape::Ring { diameter, .. } => self.square.max(Vec2::splat(diameter)),
        }
    }

    /// The area's rect in content whose top left is `min`.
    fn area(self, min: Pos2) -> Rect {
        match self.hue {
            HueShape::Strip { .. } => Rect::from_min_size(min, self.square),
            HueShape::Ring { .. } => Rect::from_center_size(min + self.size() / 2.0, self.square),
        }
    }

    /// The area's field in content whose top left is `min`, inside the padding of its picker: where the pointer picks.
    fn field(self, min: Pos2, padding: Insets) -> Rect {
        ColorArea::field_in(self.area(min), padding)
    }

    /// The hue control's rect in content whose top left is `min`: the strip's, or the one round the ring.
    fn hue(self, min: Pos2) -> Rect {
        match self.hue {
            HueShape::Strip { width, gap } => Rect::from_min_size(pos2(min.x + self.square.x + gap, min.y), vec2(width, self.square.y)),
            HueShape::Ring { diameter, .. } => Rect::from_center_size(min + self.size() / 2.0, Vec2::splat(diameter)),
        }
    }
}

/// An area of no colour, for what every area of the HUD has in common.
fn blank_area() -> ColorArea<'static> {
    ColorArea::new("", MODE, Bind::given(ModelValues::new(MODE.model().id(), &[])))
}

/// Where the start colour's point stands in `field`, the area's.
fn start_point(field: Rect, start: Option<Srgba>) -> Pos2 {
    match start {
        Some(color) => {
            let values = MODE.model().from_srgb(color);
            ColorArea::new("", MODE, Bind::given(values)).point_in(field, &values)
        }
        None => field.center(),
    }
}

/// Where the popovers opened in `ui` are kept, on screen: the window, or the region its host keeps them in.
fn popup_room(ui: &Ui) -> Rect {
    let room = layer_room(ui.ctx());
    Env::of(ui).get::<PopupRegion>().0.map_or(room, |region| region.intersect(room))
}

/// The part of the content that lies in `room`, relative to the content's top left, which stands at `min`; the whole
/// content when none of it does. An unframed HUD opens on this part alone, so the layer has no reason to move it into
/// the room: the room's edge cuts the HUD off, and the start colour's point stays where the host's press is.
fn part_in(room: Rect, min: Pos2, size: Vec2) -> Rect {
    let content = Rect::from_min_size(min, size);
    let part = content.intersect(room);
    if part.is_positive() { part.translate(-min.to_vec2()) } else { Rect::from_min_size(Pos2::ZERO, size) }
}

/// The popover's top left, so that the start colour's point sits at `at`; `field` is the area's field in content whose top
/// left is zero, `pad` the popover's padding.
fn origin(field: Rect, pad: f32, at: Pos2, start: Option<Srgba>) -> Pos2 {
    let point = start_point(field, start);
    pos2(at.x - pad - point.x, at.y - pad - point.y)
}

/// The area and hue strip (or ring, [`HudGeometry::ring`]) in a popover at `at`, with the start colour under it, driven by the host's press: the pick
/// maps the runtime's pass pointer through `ColorArea` and the strip's `value_at`, on a pass the pointer moved in
/// (a rerun pass of the frame has no move and picks nothing); no pick while the pointer is still `at`; one gesture
/// per open; Escape or `held(false)` commits and closes. What the room cuts off an [unframed](ColorHud::unframed) HUD
/// picks nothing.
///
/// The host shows the HUD while its press is held and stops showing it once `closed` is reported. A host that keeps
/// the reported `hue` and gives it back through [`ColorHud::hue`] keeps the hue of a grey, black or white: across opens,
/// and through a gesture that reaches saturation or brightness 0.
#[must_use = "show the HUD with `show`"]
#[derive(Pattern)]
pub struct ColorHud<'a> {
    label: Label,
    at: Pos2,
    color: Bind<'a, Srgba>,
    start: Option<Srgba>,
    held: bool,
    hue: Option<f32>,
    edge_crossing: bool,
    geometry: Option<HudGeometry>,
    unframed: bool,
}

impl<'a> ColorHud<'a> {
    /// A HUD named `label` at `at` over `color`.
    pub fn new(label: impl Into<Label>, at: Pos2, color: Bind<'a, Srgba>) -> Self {
        ColorHud { label: label.into(), at, color, start: None, held: true, hue: None, edge_crossing: false, geometry: None, unframed: false }
    }

    /// The colour under `at` when the host's press began; the popover is placed so this colour's point sits at `at`.
    /// Without it the area's middle sits at `at`.
    pub fn start(mut self, color: Srgba) -> Self {
        self.start = Some(color);
        self
    }

    /// Whether the host's press is still held.
    pub fn held(mut self, held: bool) -> Self {
        self.held = held;
        self
    }

    /// The hue, from 0 to 360, the HUD shows and picks in while the colour has none (a grey, black or white): the hue
    /// last picked. Without it such a colour shows hue 0.
    pub fn hue(mut self, hue: f32) -> Self {
        self.hue = Some(hue);
        self
    }

    /// Picks saturation and brightness where the pointer leaves the square, or what shows of it where the HUD is cut
    /// off. Hue picks only on the painted strip, excluding its first and last screen pixel rows, or on the ring's
    /// painted band. A HUD that was read-only for a while picks at the pointer once it takes edits again. This mode
    /// expects the host's press to be the secondary button, pressed at `at`.
    pub fn with_edge_crossing(mut self) -> Self {
        self.edge_crossing = true;
        self
    }

    /// The shape and sizes of the HUD, in place of the sizes from theme tokens.
    pub fn geometry(mut self, geometry: HudGeometry) -> Self {
        self.geometry = Some(geometry);
        self
    }

    /// Draws the square and the strip or ring straight over what lies under the HUD, without the popover's plate, frame,
    /// padding or shadow: what lies under it shows in the gap between them. The HUD still takes the focus when it
    /// opens, closes on Escape and stands in its own layer above the canvas, as the framed HUD does. One that does not
    /// fit its room (the window, or the region its host keeps popovers in) is cut off at the room's edges, and what is
    /// cut off picks nothing.
    pub fn unframed(mut self) -> Self {
        self.unframed = true;
        self
    }

    /// Draws the HUD.
    pub fn show(self, ui: &mut Ui) -> ColorHudOutput {
        let ColorHud { label, at, mut color, start, held, hue, edge_crossing, geometry: host, unframed } = self;
        let mut shown = hue.unwrap_or(0.0);
        let env = Env::of(ui);
        let style = resolve_style(&StyleCx::of_env(ui.ctx(), &env), HudPickStyleKey, ui.ctx(), HudPick::style);
        let geometry = Geometry::chosen(host, &style);
        let pad = if unframed { 0.0 } else { pad_of(&env.tokens, POPOVER_PAD) };
        // The host gives `at` in its layer; the room and the pointer the pick reads are on screen.
        let to_screen = ui.ctx().layer_transform_to_global(ui.layer_id()).unwrap_or(TSTransform::IDENTITY);
        let at = to_screen * at;
        let origin = origin(geometry.field(Pos2::ZERO, style.field_padding), pad, at, start);
        let cut = unframed.then(|| {
            let room = popup_room(ui);
            Cut { part: part_in(room, origin, geometry.size()), room }
        });
        let origin = to_screen.inverse() * (origin + cut.map_or(Vec2::ZERO, |cut| cut.part.min.to_vec2()));
        let popover = Popover::new(label.clone(), Bind::given(true)).at_point(origin).initial_focus(Initial::First);
        // The popover without a surface keeps its layer, focus, close rules, role and name, and pads nothing.
        // It is placed at the point itself: hung from it, a size rounded up past the room would open above the point.
        let popover = if unframed { popover.content_surface().overlay(|overlay| overlay.body_scroll(false).placed_at(origin)) } else { popover };
        let popover = popover.show(ui, |ui, body| {
            // A released press closes the HUD; the pick below commits in this same pass.
            if !held {
                body.request_close();
            }
            let live = held && body.is_open();
            let edit = HudPick::new(label.clone(), color.reborrowed(), at, live, hue, &mut shown, edge_crossing).sized(host).cut_to(cut).show(ui);
            // A commit while the press is held is Escape's: the picked colour stays and the popover closes.
            if held && (&edit.events).into_iter().any(|event| matches!(event, EditEvent::Commit { .. })) {
                body.request_close_as(CloseReason::Escape);
            }
            edit
        });
        let events = match popover.inner {
            Some(edit) => edit.events,
            None => EditEvents::new(),
        };
        ColorHudOutput { response: popover.output.response, events, closed: popover.output.closed, hue: shown }
    }
}

/// What the HUD reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct ColorHudOutput {
    /// The popover's response.
    pub response: Response,
    /// The edit events of the colour.
    pub events: EditEvents<Srgba>,
    /// Why it closed this pass.
    pub closed: Option<CloseReason>,
    /// The hue, from 0 to 360, the HUD shows after this pass: the colour's own, the one given through
    /// [`ColorHud::hue`] while the colour has none, or the one the pointer picked on the strip or ring.
    pub hue: f32,
}

impl Outcome for ColorHudOutput {
    type Value = Srgba;

    fn response(&self) -> &Response {
        &self.response
    }

    #[cfg(feature = "screen-testing")]
    fn story_facts(&self) -> craft_ui::testing::StoryOutput {
        self.response.story_facts()
    }
}

/// The style of the HUD's picking content: its sizes from tokens.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct HudPickStyle {
    /// The least size. The square and the strip keep their sizes at the start of a larger one, and `gap` spaces them.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The side of the saturation and brightness square: `size.plot.width`.
    #[style(closed = "a host sizes the square with `ColorHud::geometry`, an app with a `TokenAdjust` of `size.plot.width`")]
    plot: f32,
    /// The padding round the square's field, where the pointer picks.
    #[style(closed = "it is the padding of the square's picker; an `Adjust` of `PointPickerStyle` changes both")]
    field_padding: Insets,
    /// The width of the hue strip with the room for its pointers at both sides.
    #[style(closed = "it is the strip's own width; an `Adjust` of `ColorStripStyle` changes both")]
    strip_width: f32,
    /// The gap between the square and the hue strip where the host gives no [`HudGeometry`]: `space.gap.inline`.
    pub gap: f32,
    /// The room at each side of the hue strip that picks no hue under `ColorHud::with_edge_crossing`: the pointers'.
    #[style(closed = "it is where the strip's colours start; an `Adjust` of `ColorStripStyle::pointer_size` changes both")]
    strip_inset: f32,
}

/// Where the room cuts an unframed HUD off.
#[derive(Clone, Copy)]
struct Cut {
    /// The part of the content that shows ([`part_in`]).
    part: Rect,
    /// The room, on screen: nothing is painted past its edges.
    room: Rect,
}

/// The preceding pointer sample and any model components the bound RGB could not represent, for this open only.
#[derive(Clone, Copy, Default)]
struct PickPath {
    open: Option<(Pos2, u64)>,
    previous: Option<Pos2>,
    sampled: Option<(Srgba, ModelValues)>,
    /// The HUD was read-only in the last pass: it picks at the pointer once it takes edits again.
    frozen: bool,
}

impl PickPath {
    fn shown(&mut self, at: Pos2, pass: u64, running: bool) {
        match self.open {
            Some((anchor, last)) if anchor == at && (last..=last.saturating_add(1)).contains(&pass) => {}
            None if !running => self.restart(at),
            _ => self.forget_pointer(),
        }
        self.open = Some((at, pass));
    }

    fn restart(&mut self, at: Pos2) {
        self.previous = Some(at);
        self.sampled = None;
    }

    fn forget_pointer(&mut self) {
        self.previous = None;
        self.sampled = None;
    }

    /// A pass in which the HUD is read-only: its moves are not followed, a hue the RGB could not hold stays.
    fn freeze(&mut self, at: Pos2, pass: u64, running: bool) {
        self.shown(at, pass, running);
        self.previous = None;
        self.frozen = true;
    }

    fn values_for(&mut self, current: Srgba, defaults: ModelValues) -> ModelValues {
        match self.sampled {
            Some((previous, values)) if previous == current => values,
            _ => {
                self.sampled = None;
                defaults
            }
        }
    }
}

/// The square, whole or as far as it shows, is convex, so a segment leaves it at most once: from inside, or after entering it.
fn square_exit(area: Rect, from: Pos2, to: Pos2) -> Option<Pos2> {
    let point = |p: Pos2| Point::new(f64::from(p.x), f64::from(p.y));
    let rect = PlaneRect::new(f64::from(area.min.x), f64::from(area.min.y), f64::from(area.max.x), f64::from(area.max.y));
    clip_segment(point(from), point(to), rect).map(|(_, edge)| pos2(edge.x as f32, edge.y as f32))
}

/// The gradient alone hits, excluding the first and last physical rows it covers.
fn over_strip(painted: Rect, at: Pos2, ppp: f32) -> bool {
    let row = (at.y * ppp).floor();
    at.x >= painted.left() && at.x < painted.right() && row > (painted.top() * ppp).floor() && row < (painted.bottom() * ppp).ceil() - 1.0
}

/// The span that maps to the hue range: the first and last rows [`over_strip`] accepts pick the range's ends.
fn hue_span(painted: Rect, ppp: f32) -> Rect {
    let (top, bottom) = (((painted.top() * ppp).floor() + 2.0) / ppp, ((painted.bottom() * ppp).ceil() - 2.0) / ppp);
    Rect::from_x_y_ranges(painted.x_range(), top..=bottom)
}

/// Where the pointer picks a hue under [`ColorHud::with_edge_crossing`].
#[derive(Clone, Copy)]
enum HueTarget {
    /// The strip's painted colours.
    Strip(Rect),
    Ring(WheelGeometry),
}

impl HueTarget {
    /// `values` with the hue at `at`; `None` off the target.
    fn pick(self, values: &ModelValues, at: Pos2, ppp: f32) -> Option<ModelValues> {
        match self {
            HueTarget::Strip(painted) => over_strip(painted, at, ppp).then(|| strip::value_at(hue_span(painted, ppp), MODE, values, at)),
            HueTarget::Ring(ring) => ring::value_at(&ring, values, at),
        }
    }
}

/// Only what `shown` holds of the square and the hue control takes the pointer; their values stay those of the whole.
fn pick_sample(area: Rect, hue: HueTarget, shown: Rect, ppp: f32, previous: Option<Pos2>, at: Pos2, values: &mut ModelValues) -> bool {
    if previous == Some(at) {
        return false;
    }
    let seen = area.intersect(shown);
    let square = if seen.contains(at) { Some(at) } else { previous.filter(|_| seen.is_positive()).and_then(|from| square_exit(seen, from, at)) };
    if let Some(point) = square {
        *values = ColorArea::new("", MODE, Bind::given(*values)).value_at(area, values, point);
    }
    let picked = shown.contains(at).then(|| hue.pick(values, at, ppp)).flatten();
    if let Some(picked) = picked {
        *values = picked;
    }
    square.is_some() || picked.is_some()
}

impl HudPickStyle {
    fn geometry(&self) -> Geometry {
        Geometry { square: Vec2::splat(self.plot), hue: HueShape::Strip { width: self.strip_width, gap: self.gap } }
    }
}

/// The HUD's value component: it shows the area and the strip or ring and owns the colour's gesture. The gesture slot belongs
/// to a value component, which drives it from the pass pointer and its props (the host's press) instead of a press of its own:
/// the first pick begins it, later picks update it, and the host's release or the popover's close commits it. Escape
/// commits too, so the colour stays. It is the popover's one focus stop, so Escape reaches it; the area and the hue
/// control are the looks of its two parts and take no input.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
// Unregistered: the component suite drives a component through its own keys, presses and assistive actions, and this one
// takes its input only from the pass pointer and `ColorHud`'s props (the host's press). `ColorHud`'s story and the HUD trials
// in `tests/it/color_parts.rs` cover it, and its faces are the registered `ColorArea` and `ColorStrip`, or the
// `HueRing`, which `tests/it/hud_ring.rs` covers.
#[component(unregistered)]
struct HudPick<'a> {
    #[common]
    common: Common,
    color: Bind<'a, Srgba>,
    at: Pos2,
    /// Whether the press is held and the popover open.
    live: bool,
    /// The hue to show while the colour has none.
    hue: Option<f32>,
    /// The hue shown after this pass, reported to the host.
    shown: &'a mut f32,
    edge_crossing: bool,
    /// The host's sizes, in place of the style's.
    host: Option<HudGeometry>,
    /// Where the content is cut off; `None` where all of it shows.
    cut: Option<Cut>,
}

impl<'a> HudPick<'a> {
    fn new(label: impl Into<Label>, color: Bind<'a, Srgba>, at: Pos2, live: bool, hue: Option<f32>, shown: &'a mut f32, edge_crossing: bool) -> Self {
        HudPick { common: Common::new(), color, at, live, hue, shown, edge_crossing, host: None, cut: None }.label(label)
    }

    /// Takes the host's sizes, if it gave any, in place of the style's.
    fn sized(mut self, host: Option<HudGeometry>) -> Self {
        self.host = host;
        self
    }

    /// Shows, and picks on, only what `cut` leaves of the content.
    fn cut_to(mut self, cut: Option<Cut>) -> Self {
        self.cut = cut;
        self
    }

    /// The content's top left when the component stands in `rect`: outside it where the content is cut off.
    fn content_min(&self, rect: Rect) -> Pos2 {
        rect.min - self.cut.map_or(Vec2::ZERO, |cut| cut.part.min.to_vec2())
    }

    /// Where the pointer can pick when the component stands in `rect`: what is painted of a cut HUD, else anywhere.
    fn pickable(&self, rect: Rect) -> Rect {
        self.cut.map_or(Rect::EVERYTHING, |cut| rect.intersect(cut.room))
    }

    /// The host's sizes, else the style's.
    fn geometry(&self, style: &HudPickStyle) -> Geometry {
        Geometry::chosen(self.host, style)
    }

    /// The colour's values, with the hue to show in place of the hue of a colour that has none.
    fn values(&self, color: Srgba) -> ModelValues {
        values_of(color, self.hue)
    }
}

impl Component for HudPick<'_> {
    const SINGLE_VALUE: bool = true;
    const ROLE: Role = Role::GROUP;
    const DISABLED: DisabledLook = DisabledLook::Faded;
    const ESCAPE: EscapeEdit = EscapeEdit::Commit;
    const OVERLAYS: bool = false;
    type Style = HudPickStyle;
    type Output = EditResponse<Srgba>;

    fn style(cx: &StyleCx<'_>, _: HudPickStyleKey) -> HudPickStyle {
        let strip = ColorStrip::new(Label::default(), MODE, Bind::given(ModelValues::new(MODE.model().id(), &[])));
        let strip = cx.adjusted_style(ColorStrip::style(cx, strip.style_key()));
        let padding = strip.metrics.padding;
        HudPickStyle {
            metrics: Metrics::new(),
            plot: cx.tokens.size.plot.width,
            field_padding: blank_area().field_padding(cx),
            strip_width: (strip.width(cx.tokens) + (padding.start + padding.end)).max(strip.metrics.min_size.x),
            gap: cx.tokens.space.gap.inline,
            strip_inset: strip.pointer_size.x,
        }
    }

    fn sense(&self) -> Sense {
        Sense::FOCUS
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let geometry = self.geometry(cx.style);
        let min = self.content_min(rect);
        cx.part(AREA, geometry.area(min));
        cx.part(HUE, geometry.hue(min));
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        self.cut.map_or_else(|| self.geometry(cx.style).size(), |cut| cut.part.size())
    }

    fn bind(&mut self) -> Option<BindMut<'_, Srgba>> {
        Some(self.color.reborrow())
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let current = cx.value().copied().unwrap_or(BLACK);
        *self.shown = self.values(current).values[0];
        let phase = cx.gesture();
        let running = phase.is_some();
        // A HUD that refuses edits picks nothing, its hue included: it keeps showing the hue it was given.
        let editable = cx.resolved.enabled && !cx.resolved.read_only;
        if !self.live {
            if running {
                // The release's own pass still holds the moves that came before it.
                if self.edge_crossing && editable {
                    self.pick(cx, current, phase, running);
                }
                cx.commit();
            }
            return;
        }
        if editable {
            self.pick(cx, current, phase, running);
        } else if self.edge_crossing
            && let Some(frame) = frame::running(&cx.ctx)
        {
            cx.core.memory.shown::<PickPath>(cx.core.id).freeze(self.at, frame.pass_nr, running);
        }
    }

    /// The hue control's value is only shown: the HUD takes no steps and no value from assistive technology.
    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let hue = self.values(cx.value().copied().unwrap_or(BLACK)).values[MODE.strip()];
        access.node(HUE, Role::SLIDER).numeric = Some(Numeric::new(f64::from(hue), 0.0..=360.0).settable(false));
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let model = MODE.model();
        let values = self.values(cx.value().copied().unwrap_or(BLACK));
        ui.face(AREA, ColorArea::new(Label::from(MODE.name()), MODE, Bind::given(values)));
        let hue = Label::from(model.channels()[MODE.strip()].name.to_owned());
        match self.geometry(cx.style).hue {
            HueShape::Strip { .. } => ui.face(HUE, ColorStrip::new(hue, MODE, Bind::given(values))),
            HueShape::Ring { band, .. } => ui.face(HUE, HueRing::new(hue, Bind::given(values), band)),
        };
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<Srgba> {
        let edit = cx.edit_response();
        if self.edge_crossing {
            let path = cx.core.memory.shown::<PickPath>(cx.core.id);
            if !self.live {
                *path = PickPath::default();
            } else {
                match edit.events.ended() {
                    // A host that stores the colour rounded cancels after each pick: the pointer is still tracked.
                    None | Some(EditEvent::Cancel { reason: CancelReason::HostChanged, .. }) => {}
                    Some(_) => path.forget_pointer(),
                }
            }
        }
        edit
    }
}

impl HudPick<'_> {
    /// Samples the pass's pointer and proposes the pick.
    fn pick(&mut self, cx: &mut Cx<'_, Self>, current: Srgba, phase: Option<GesturePhase>, running: bool) {
        let geometry = self.geometry(cx.style);
        let min = self.content_min(cx.rect);
        let field = geometry.field(min, cx.style.field_padding);
        let hue_rect = geometry.hue(min);
        let pickable = self.pickable(cx.rect);
        // A cancelled pass still samples its moves, as the default picker does.
        if self.edge_crossing && phase == Some(GesturePhase::Commit) {
            return;
        }
        let model = MODE.model();
        let stored = self.values(current);
        let (values, path, picked) = if self.edge_crossing {
            let ctx = cx.ctx.clone();
            let Some(frame) = frame::running(&ctx) else { return };
            let target = match geometry.hue {
                HueShape::Strip { .. } => HueTarget::Strip(hue_rect.shrink2(vec2(cx.style.strip_inset, 0.0))),
                HueShape::Ring { band, .. } => HueTarget::Ring(ring::place(hue_rect, band)),
            };
            let ppp = ctx.pixels_per_point();
            let path = cx.core.memory.shown::<PickPath>(cx.core.id);
            path.shown(self.at, frame.pass_nr, running);
            let thawed = std::mem::take(&mut path.frozen);
            let mut values = path.values_for(current, stored);
            let picked = pointer::with_pass_pointer(&ctx, |pass| {
                let end_tracking = |path: &mut PickPath, values: &mut ModelValues| {
                    path.forget_pointer();
                    // Reset the sampled color. A host that explicitly remembers hue keeps the last pick.
                    let retained_hue = self.hue.map(|_| values.values[0]);
                    *values = values_of(model.to_srgb(&values.values), retained_hue);
                };
                let mut picked = false;
                // The end of a read-only stretch is no move: it picks where the pointer went meanwhile.
                if thawed
                    && !pass.events.iter().any(|event| matches!(event, PointerEvent::Moved { .. }))
                    && let Some(at) = pass.hover.filter(|pointer| *pointer != self.at || running)
                {
                    picked = pick_sample(field, target, pickable, ppp, None, at, &mut values);
                    path.previous = Some(at);
                }
                // Reruns and modifier-only passes contain no moves. Keep the actual order when a frame has several.
                for event in &pass.events {
                    match *event {
                        PointerEvent::Moved { at, .. } => {
                            picked |= pick_sample(field, target, pickable, ppp, path.previous, at, &mut values);
                            path.previous = Some(at);
                        }
                        PointerEvent::Pressed { button: PointerButton::Secondary, pos, .. } if pos == self.at => {
                            path.restart(self.at);
                            values = stored;
                            picked = false;
                        }
                        PointerEvent::Released { button: PointerButton::Secondary, .. } | PointerEvent::Gone => end_tracking(path, &mut values),
                        _ => {}
                    }
                }
                // The flag has no place among the batch's events, so it ends tracking after the batch's picks.
                if pass.focus_lost {
                    end_tracking(path, &mut values);
                }
                picked
            });
            (values, Some(path), picked)
        } else {
            let moved = pointer::with_pass_pointer(&cx.ctx, |pass| pass.stirred.then_some(pass.hover).flatten());
            let Some(pointer) = moved.filter(|pointer| (*pointer != self.at || running) && pickable.contains(*pointer)) else { return };
            let square = field.contains(pointer).then(|| ColorArea::new("", MODE, Bind::given(stored)).value_at(field, &stored, pointer));
            let from = square.unwrap_or(stored);
            let hue = match geometry.hue {
                HueShape::Strip { .. } => (square.is_none() && hue_rect.contains(pointer)).then(|| strip::value_at(hue_rect, MODE, &from, pointer)),
                // A ring narrower than the square is painted over it, so its band picks there as well.
                HueShape::Ring { band, .. } => ring::value_at(&ring::place(hue_rect, band), &from, pointer),
            };
            let Some(values) = hue.or(square) else { return };
            (values, None, true)
        };
        // Use the same hue for picks and for the preview, even when RGB cannot represent it.
        *self.shown = values.values[0];
        self.hue = Some(values.values[0]);
        if !picked {
            return;
        }
        let mut next = model.to_srgb(&values.values);
        next.a = current.a;
        if let Some(path) = path.filter(|path| path.previous.is_some()) {
            path.sampled = Some((next, values));
        }
        if next != current {
            cx.propose(next);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use craft_ui::testing::trial;

    use super::*;

    const CENTER: Pos2 = pos2(1000.0, 450.0);
    const AREA: Rect = Rect { min: pos2(923.0, 373.0), max: pos2(1075.0, 526.0) };
    const BAR: Rect = Rect { min: pos2(1100.0, 373.0), max: pos2(1130.0, 526.0) };

    fn start() -> ModelValues {
        MODE.model().from_srgb(Srgba::rgb(0.5, 0.25, 0.25))
    }

    #[trial]
    fn a_square_departure_picks_the_crossed_edge_even_in_the_gap() {
        for (from, to, saturation, brightness) in [
            (CENTER, pos2(960.0, 300.0), 37.0, 100.0),
            (CENTER, pos2(1200.0, 400.0), 100.0, 62.0),
            (CENTER, pos2(1085.0, 400.0), 100.0, 80.0),
            (CENTER, pos2(850.0, 450.0), 0.0, 50.0),
            (CENTER, pos2(960.0, 650.0), 41.0, 0.0),
            (pos2(940.0, 500.0), pos2(1040.0, 300.0), 52.0, 100.0),
            // From outside, across the whole square, to outside.
            (pos2(960.0, 650.0), pos2(960.0, 300.0), 24.0, 100.0),
        ] {
            let mut values = start();
            assert!(pick_sample(AREA, HueTarget::Strip(BAR), Rect::EVERYTHING, 1.0, Some(from), to, &mut values));
            let [h, s, b, ..] = values.values;
            assert_eq!(h, start().values[0]);
            assert!((s.round() - saturation).abs() <= 1.0 && (b.round() - brightness).abs() <= 1.0, "{from:?} → {to:?}: {s}/{b}");
        }
    }

    #[trial]
    fn strip_arrival_picks_both_the_square_edge_and_hue_then_only_valid_regions_pick() {
        let mut values = start();
        let strip_point = pos2(1117.0, 400.0);
        assert!(pick_sample(AREA, HueTarget::Strip(BAR), Rect::EVERYTHING, 1.0, Some(CENTER), strip_point, &mut values));
        assert_eq!(values.values[0], strip::value_at(hue_span(BAR, 1.0), MODE, &start(), strip_point).values[0]);
        assert!((values.values[1] - 100.0).abs() <= 1.0 && (values.values[2] - 71.0).abs() <= 1.0);

        let after_strip = values;
        let mut previous = strip_point;
        for at in [pos2(1117.0, 370.0), pos2(1200.0, 400.0), pos2(1085.0, 420.0), pos2(1117.0, 526.0)] {
            assert!(!pick_sample(AREA, HueTarget::Strip(BAR), Rect::EVERYTHING, 1.0, Some(previous), at, &mut values));
            assert_eq!(values, after_strip);
            previous = at;
        }
        assert!(pick_sample(AREA, HueTarget::Strip(BAR), Rect::EVERYTHING, 1.0, Some(previous), pos2(1117.0, 470.0), &mut values));
        assert_ne!(values.values[0], after_strip.values[0]);
        let hue = values.values[0];
        assert!(pick_sample(AREA, HueTarget::Strip(BAR), Rect::EVERYTHING, 1.0, Some(pos2(1117.0, 470.0)), CENTER, &mut values));
        assert_eq!(values.values[0], hue);
        assert!((values.values[1] - 50.0).abs() <= 1.0 && (values.values[2] - 50.0).abs() <= 1.0);
    }

    #[trial]
    fn painted_strip_excludes_the_gap_and_one_physical_row_at_each_end() {
        let painted = Rect::from_min_max(pos2(10.0, 20.0), pos2(20.0, 30.0));
        for ppp in [1.0, 2.0] {
            let px = 1.0 / ppp;
            assert!(!over_strip(painted, pos2(9.0, 25.0), ppp));
            assert!(!over_strip(painted, pos2(15.0, 20.0 + 0.5 * px), ppp));
            assert!(over_strip(painted, pos2(15.0, 20.0 + 1.5 * px), ppp));
            assert!(over_strip(painted, pos2(15.0, 30.0 - 1.5 * px), ppp));
            assert!(!over_strip(painted, pos2(15.0, 30.0 - 0.5 * px), ppp));
        }
        for y in [373.0, 525.5] {
            let mut values = start();
            assert!(pick_sample(AREA, HueTarget::Strip(BAR), Rect::EVERYTHING, 1.0, Some(CENTER), pos2(1117.0, y), &mut values));
            assert_eq!(values.values[0], start().values[0], "an end row only clips the square pick");
            assert_ne!(values, start());
        }
    }

    #[trial]
    fn the_strips_outermost_accepted_rows_pick_the_ends_of_the_hue_range() {
        for ppp in [1.0, 2.0] {
            let px = 1.0 / ppp;
            let hue_at = |y: f32| {
                let mut values = start();
                values.values[0] = 180.0;
                assert!(pick_sample(AREA, HueTarget::Strip(BAR), Rect::EVERYTHING, ppp, None, pos2(1117.0, y), &mut values));
                values.values[0]
            };
            for within_row in [0.0, 0.9 * px] {
                assert!(hue_at(BAR.top() + px + within_row) > 359.5);
                assert!(hue_at(BAR.bottom() - 2.0 * px + within_row) < 0.5);
            }
        }
    }

    #[trial]
    fn what_is_cut_off_picks_nothing_and_the_square_is_left_at_the_cut() {
        let shown = Rect::from_min_max(AREA.min, pos2(BAR.right(), 450.0));
        let pick = |from: Pos2, to: Pos2| {
            let mut values = start();
            pick_sample(AREA, HueTarget::Strip(BAR), shown, 1.0, Some(from), to, &mut values).then_some(values)
        };
        // The cut-off square and strip.
        for (from, to) in [(pos2(1000.0, 480.0), pos2(1000.0, 500.0)), (pos2(1117.0, 480.0), pos2(1117.0, 500.0))] {
            assert_eq!(pick(from, to), None, "{from:?} → {to:?}");
        }
        // Onto the cut-off square: the edge is the cut, and the value is the one painted there.
        let left = pick(pos2(1000.0, 400.0), pos2(1000.0, 500.0)).expect("the pointer left what shows of the square");
        assert_eq!(left, ColorArea::new("", MODE, Bind::given(start())).value_at(AREA, &start(), pos2(1000.0, 450.0)));
    }

    #[trial]
    fn a_skipped_pass_or_cancellation_cannot_invent_a_square_exit() {
        let outside = pos2(1200.0, 400.0);
        for skipped in [true, false] {
            let mut path = PickPath::default();
            let mut values = start();
            path.shown(CENTER, 1, false);
            assert!(
                pick_sample(AREA, HueTarget::Strip(BAR), Rect::EVERYTHING, 1.0, path.previous, outside, &mut values),
                "a fresh opening can sample from the press"
            );

            let inside = pos2(940.0, 500.0);
            path.previous = Some(inside);
            path.shown(CENTER, 2, true);
            assert_eq!(path.previous, Some(inside), "a continuous gesture keeps its last pointer");
            path.sampled = Some((BLACK, values));
            let (next_pass, running) = if skipped {
                (4, true)
            } else {
                path.forget_pointer();
                (3, false)
            };
            path.shown(CENTER, next_pass, running);
            let mut values = start();
            assert!(!pick_sample(AREA, HueTarget::Strip(BAR), Rect::EVERYTHING, 1.0, path.previous, outside, &mut values));
            assert_eq!(values, start(), "there was no observed departure from the square");
            assert!(path.sampled.is_none());
        }
    }

    #[trial]
    fn latent_hue_survives_black_but_an_external_color_wins() {
        let mut values = MODE.model().from_srgb(BLACK);
        let at = BAR.center();
        assert!(pick_sample(AREA, HueTarget::Strip(BAR), Rect::EVERYTHING, 1.0, None, at, &mut values));
        assert_ne!(values.values[0], 0.0);
        assert_eq!(MODE.model().to_srgb(&values.values), BLACK);
        let mut path = PickPath { sampled: Some((BLACK, values)), ..Default::default() };
        let mut picked = path.values_for(BLACK, MODE.model().from_srgb(BLACK));
        assert!(pick_sample(AREA, HueTarget::Strip(BAR), Rect::EVERYTHING, 1.0, Some(at), CENTER, &mut picked));
        assert_eq!(picked.values[0], values.values[0]);

        let changed = Srgba::rgb(0.4, 0.6, 0.8);
        let changed_values = MODE.model().from_srgb(changed);
        assert_eq!(path.values_for(changed, changed_values), changed_values);
        assert!(path.sampled.is_none());
    }
}
