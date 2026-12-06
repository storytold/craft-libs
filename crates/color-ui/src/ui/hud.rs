//! [`ColorHud`]: the colour area and hue strip in a popover at a point, driven by the host's press.

use super::channels::channel_range;
use super::strip;
use super::{ColorArea, ColorStrip};
use crate::AreaMode;
use craft_behavior::{Axis, EditEvent, EditEvents, Metrics, PartKey, Sense};
use craft_theme::{ModelValues, Srgba};
use craft_ui::contract::{
    Bind, BindMut, Common, Component, Cx, DisabledLook, Edit as _, EditResponse, EscapeEdit, MeasureCx, Outcome, POPOVER_PAD, PaintUi, PartsCx,
    Pattern, Props as _, Role, Show as _, ShowContainer as _, pad_of,
};
use craft_ui::popover::Popover;
use craft_ui::primitives::{PaintShape, StrokeWidth};
use craft_ui::runtime::env::{Env, Label};
use craft_ui::runtime::focus::Initial;
use craft_ui::runtime::overlay::CloseReason;
use craft_ui::runtime::pointer;
use craft_ui::style::{ComponentStyle, DataColor, StyleColor, StyleCx, UiTokens};
use egui::{Color32, CornerRadius, Pos2, Rect, Response, Ui, Vec2, pos2, vec2};

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The model the HUD picks in: saturation and brightness across and down, hue in the strip.
const MODE: AreaMode = AreaMode::Hue;

/// The area's part of the HUD's content: painted as the look of `ColorArea`, which senses nothing.
const AREA: PartKey = PartKey::new("area");

/// The strip's part of the HUD's content: painted as the look of `ColorStrip`.
const STRIP: PartKey = PartKey::new("strip");

/// The colour of a HUD whose binding shows none.
const BLACK: Srgba = Srgba::rgb(0.0, 0.0, 0.0);

/// The markers' mid grey: the hue marker's ring and the lower half of the saturation and brightness marker's ring. A
/// colour of the picked data's scale (half of 255), not of the theme, so it reads the same in every theme.
const MID_GREY: Color32 = Color32::from_gray(127);

/// The stops of the strip's ramps.
const RAMP_STEPS: usize = 24;

/// The segments of the half of the saturation and brightness marker's ring that shows the opening colour.
const HALF_RING_SEGMENTS: usize = 32;

/// The sizes of the HUD's content, from tokens, so that nothing is measured in an earlier pass: the area is a plot
/// square, the strip stands to its right, and a margin round both keeps a marker whole at their edges.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Geometry {
    plot: f32,
    strip_width: f32,
    gap: f32,
    margin: f32,
}

impl Geometry {
    fn of(tokens: &UiTokens) -> Self {
        // The strip's colours are `size.icon.lg` wide with a pointer triangle's room on each side (its own padding).
        // A marker centres on the area's edge at its extremes (full brightness puts it on the top edge) and on the
        // strip's ends: the margin is its ring and half its edge, so the popover's clip leaves it whole.
        let (disc, ring) = Marks::radii(tokens);
        Geometry {
            plot: tokens.size.plot.width,
            strip_width: tokens.size.icon.lg + 2.0 * tokens.size.handle.sm,
            gap: tokens.space.gap.inline,
            margin: disc + ring + tokens.stroke.thin / 2.0,
        }
    }

    fn size(self) -> Vec2 {
        vec2(self.plot + self.gap + self.strip_width, self.plot) + Vec2::splat(2.0 * self.margin)
    }

    /// The area's rect in content whose top left is `min`.
    fn area(self, min: Pos2) -> Rect {
        Rect::from_min_size(min + Vec2::splat(self.margin), Vec2::splat(self.plot))
    }

    /// The strip's rect in content whose top left is `min`.
    fn strip(self, min: Pos2) -> Rect {
        Rect::from_min_size(pos2(min.x + self.margin + self.plot + self.gap, min.y + self.margin), vec2(self.strip_width, self.plot))
    }
}

/// Where the start colour's point stands in the area, relative to the content's top left.
fn start_point(geometry: Geometry, start: Option<Srgba>) -> Pos2 {
    let area = geometry.area(Pos2::ZERO);
    match start {
        Some(color) => {
            let values = MODE.model().from_srgb(color);
            ColorArea::new("", MODE, Bind::given(values)).point_in(area, &values)
        }
        None => area.center(),
    }
}

/// The popover's top left, so that the start colour's point in the area sits at `at`.
fn origin(tokens: &UiTokens, at: Pos2, start: Option<Srgba>) -> Pos2 {
    let point = start_point(Geometry::of(tokens), start);
    let pad = pad_of(tokens, POPOVER_PAD);
    pos2(at.x - pad - point.x, at.y - pad - point.y)
}

/// The sizes and edge of the HUD's look, from tokens: the strip's full-colour band and the two markers.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Marks {
    /// The strip's padding each side of its colours (`size.handle.sm`), as `ColorStrip` lays it out.
    strip_pad: f32,
    /// The width of the strip's inner band, which shows each hue at full saturation and brightness (two
    /// `size.handle.sm`).
    band: f32,
    /// The radius of a marker's disc (half of `size.handle.ring` and `size.handle.sm`).
    disc: f32,
    /// The thickness of a marker's ring round its disc (`size.handle.sm`).
    ring: f32,
    /// The line round the strip and the markers (`line.control_edge`).
    edge: StyleColor,
}

impl Marks {
    /// A marker's disc radius and ring thickness, from `size.handle`.
    fn radii(tokens: &UiTokens) -> (f32, f32) {
        let handle = tokens.size.handle;
        ((handle.ring + handle.sm) / 2.0, handle.sm)
    }

    /// The radius of a marker's ring, without its edge.
    fn outer(self) -> f32 {
        self.disc + self.ring
    }
}

/// The area and hue strip in a popover at `at`, with the start colour under it, driven by the host's press: the pick
/// maps the runtime's pass pointer through `ColorArea` and the strip's `value_at`, on a pass the pointer moved in
/// (a rerun pass of the frame has no move and picks nothing); no pick while the pointer is still `at`; one gesture
/// per open; Escape or `held(false)` commits and closes. The HUD keeps no state.
///
/// The strip shows each hue at the colour's saturation and brightness, with an inner band of the hues at full
/// saturation and brightness. The saturation and brightness marker is a disc of the colour picked now in a ring whose
/// upper half is the start colour and whose lower half mid grey; the hue marker is a mid grey ring round a disc of the
/// colour's hue at full saturation and brightness, on the strip's centre line.
///
/// The host shows the HUD while its press is held and stops showing it once `closed` is reported.
#[must_use = "show the HUD with `show`"]
#[derive(Pattern)]
pub struct ColorHud<'a> {
    label: Label,
    at: Pos2,
    color: Bind<'a, Srgba>,
    start: Option<Srgba>,
    held: bool,
}

impl<'a> ColorHud<'a> {
    /// A HUD named `label` at `at` over `color`.
    pub fn new(label: impl Into<Label>, at: Pos2, color: Bind<'a, Srgba>) -> Self {
        ColorHud { label: label.into(), at, color, start: None, held: true }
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

    /// Draws the HUD.
    pub fn show(self, ui: &mut Ui) -> ColorHudOutput {
        let ColorHud { label, at, mut color, start, held } = self;
        let origin = origin(&Env::of(ui).tokens, at, start);
        let shown = Popover::new(label.clone(), Bind::given(true)).at_point(origin).initial_focus(Initial::First).show(ui, |ui, body| {
            // A released press closes the HUD; the pick below commits in this same pass.
            if !held {
                body.request_close();
            }
            let live = held && body.is_open();
            let edit = HudPick::new(label.clone(), color.reborrowed(), at, start, live).show(ui);
            // A commit while the press is held is Escape's: the picked colour stays and the popover closes.
            if held && (&edit.events).into_iter().any(|event| matches!(event, EditEvent::Commit { .. })) {
                body.request_close_as(CloseReason::Escape);
            }
            edit
        });
        let events = match shown.inner {
            Some(edit) => edit.events,
            None => EditEvents::new(),
        };
        ColorHudOutput { response: shown.output.response, events, closed: shown.output.closed }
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

/// The style of the HUD's picking content: its sizes.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
struct HudPickStyle {
    #[style(metrics)]
    metrics: Metrics,
    plot: f32,
    strip_width: f32,
    gap: f32,
    margin: f32,
    marks: Marks,
}

impl HudPickStyle {
    fn geometry(&self) -> Geometry {
        Geometry { plot: self.plot, strip_width: self.strip_width, gap: self.gap, margin: self.margin }
    }
}

/// The HUD's value component: it shows the area and the strip and owns the colour's gesture. The gesture slot belongs
/// to a value component, which drives it from the pass pointer and its props (the host's press) instead of a press of its own:
/// the first pick begins it, later picks update it, and the host's release or the popover's close commits it. Escape
/// commits too, so the colour stays. It is the popover's one focus stop, so Escape reaches it; the area and strip are
/// the looks of its two parts and take no input.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
// Unregistered: the component suite drives a component through its own keys, presses and assistive actions, and this one
// takes its input only from the pass pointer and `ColorHud`'s props (the host's press). `ColorHud`'s story and the HUD trials
// in `tests/it/color_parts.rs` cover it, and its faces are the registered `ColorArea` and `ColorStrip`.
#[component(content_painter, unregistered)]
struct HudPick<'a> {
    #[common]
    common: Common,
    color: Bind<'a, Srgba>,
    at: Pos2,
    /// The colour the HUD opened with; without one the marker shows the colour picked now in its place.
    start: Option<Srgba>,
    /// Whether the press is held and the popover open.
    live: bool,
}

impl<'a> HudPick<'a> {
    fn new(label: impl Into<Label>, color: Bind<'a, Srgba>, at: Pos2, start: Option<Srgba>, live: bool) -> Self {
        HudPick { common: Common::new(), color, at, start, live }.label(label)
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
        let (tokens, geometry) = (cx.tokens, Geometry::of(cx.tokens));
        let handle = tokens.size.handle;
        let (disc, ring) = Marks::radii(tokens);
        let marks = Marks { strip_pad: handle.sm, band: 2.0 * handle.sm, disc, ring, edge: cx.color(tokens.color.line.control_edge) };
        let Geometry { plot, strip_width, gap, margin } = geometry;
        HudPickStyle { metrics: Metrics::new(), plot, strip_width, gap, margin, marks }
    }

    fn sense(&self) -> Sense {
        Sense::FOCUS
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let geometry = cx.style.geometry();
        cx.part(AREA, geometry.area(rect.min));
        cx.part(STRIP, geometry.strip(rect.min));
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        Geometry::of(cx.tokens).size()
    }

    fn bind(&mut self) -> Option<BindMut<'_, Srgba>> {
        Some(self.color.reborrow())
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let running = cx.gesture().is_some();
        if !self.live {
            if running {
                cx.commit();
            }
            return;
        }
        // Only a pass the pointer moved in picks: a rerun pass of the frame has no move. The press that opened the HUD
        // picks nothing until the pointer leaves `at`, unless a gesture already runs.
        let moved = pointer::with_pass_pointer(&cx.ctx, |pass| pass.stirred.then_some(pass.hover).flatten());
        let Some(pointer) = moved.filter(|pointer| *pointer != self.at || running) else { return };
        let geometry = cx.style.geometry();
        let (area, strip) = (geometry.area(cx.rect.min), geometry.strip(cx.rect.min));
        let current = cx.value().copied().unwrap_or(BLACK);
        let values = MODE.model().from_srgb(current);
        let picked = if area.contains(pointer) {
            Some(ColorArea::new("", MODE, Bind::given(values)).value_at(area, &values, pointer))
        } else if strip.contains(pointer) {
            Some(strip::value_at(strip, MODE, &values, pointer))
        } else {
            None
        };
        let Some(picked) = picked else { return };
        let mut next = MODE.model().to_srgb(&picked.values);
        next.a = current.a;
        if next != current {
            cx.propose(next);
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let model = MODE.model();
        let picked = cx.value().copied().unwrap_or(BLACK);
        let values = model.from_srgb(picked);
        ui.face(AREA, ColorArea::new(Label::from(MODE.name()), MODE, Bind::given(values)));
        ui.face(STRIP, ColorStrip::new(Label::from(model.channels()[MODE.strip()].name.to_owned()), MODE, Bind::given(values)));
        let (geometry, marks) = (cx.style.geometry(), cx.style.marks);
        let (area, strip) = (geometry.area(cx.rect.min), geometry.strip(cx.rect.min));
        let colours = strip.shrink2(vec2(marks.strip_pad, 0.0));
        // The strip's outer parts at the colour's saturation and brightness, over the face's pure hues, which stay in
        // the inner band; then the face's edge again, which the outer parts covered.
        let band_left = colours.center().x - marks.band / 2.0;
        let band_right = colours.center().x + marks.band / 2.0;
        let painter = ui.content_painter(cx);
        let stops = strip_stops(&values);
        for part in [
            Rect::from_min_max(colours.min, pos2(band_left.max(colours.left()), colours.bottom())),
            Rect::from_min_max(pos2(band_right.min(colours.right()), colours.top()), colours.max),
        ] {
            painter.ramp(part, CornerRadius::ZERO, &stops, Axis::Y);
        }
        let draw = ui.draw();
        draw.stroke(&PaintShape::Rect(colours, CornerRadius::ZERO), StrokeWidth::Thin, marks.edge);
        // The hue marker: a mid grey ring round the hue at full saturation and brightness, on the strip's centre line.
        let hue = pos2(colours.center().x, hue_y(colours, &values));
        let pure = model.to_srgb(&MODE.strip_base(&values).values);
        draw.data_fill(&PaintShape::Circle(hue, marks.outer()), DataColor::new(MID_GREY));
        draw.data_fill(&PaintShape::Circle(hue, marks.disc), data_color(pure));
        draw.stroke(&PaintShape::Circle(hue, marks.outer()), StrokeWidth::Thin, marks.edge);
        // The saturation and brightness marker: the picked colour's disc in a ring whose upper half is the opening
        // colour and whose lower half is mid grey.
        let point = ColorArea::new("", MODE, Bind::given(values)).point_in(area, &values);
        let opening = self.start.unwrap_or(picked);
        draw.data_fill(&PaintShape::Circle(point, marks.outer()), DataColor::new(MID_GREY));
        draw.data_fill(&PaintShape::Polygon(upper_half(point, marks.outer())), data_color(opening));
        draw.data_fill(&PaintShape::Circle(point, marks.disc), data_color(picked));
        draw.stroke(&PaintShape::Circle(point, marks.outer()), StrokeWidth::Thin, marks.edge);
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<Srgba> {
        cx.edit_response()
    }
}

/// The stops of the strip's outer parts: each hue, from the top of the range down, at `values`' saturation and
/// brightness.
fn strip_stops(values: &ModelValues) -> Vec<(f32, DataColor)> {
    let model = MODE.model();
    let channel = MODE.strip();
    let range = channel_range(model, channel);
    let (min, max) = (*range.start() as f32, *range.end() as f32);
    (0..=RAMP_STEPS)
        .map(|k| {
            let t = k as f32 / RAMP_STEPS as f32;
            let mut at = *values;
            at.values[channel] = egui::lerp(max..=min, t);
            (t, data_color(model.to_srgb(&at.values)))
        })
        .collect()
}

/// Where the hue of `values` stands down the strip's `colours`, as `ColorStrip` places its pointer.
fn hue_y(colours: Rect, values: &ModelValues) -> f32 {
    let channel = MODE.strip();
    let range = channel_range(MODE.model(), channel);
    let (min, max) = (*range.start() as f32, *range.end() as f32);
    let span = max - min;
    let share = if span > 0.0 { ((values.values[channel] - min) / span).clamp(0.0, 1.0) } else { 0.0 };
    egui::lerp(colours.bottom()..=colours.top(), share)
}

/// The upper half of the circle of `radius` round `center`, as a polygon.
fn upper_half(center: Pos2, radius: f32) -> Vec<Pos2> {
    (0..=HALF_RING_SEGMENTS)
        .map(|k| {
            let angle = std::f32::consts::PI * k as f32 / HALF_RING_SEGMENTS as f32;
            pos2(center.x - radius * angle.cos(), center.y - radius * angle.sin())
        })
        .collect()
}

/// `color`, opaque, as data: a marker shows the colour, not its opacity.
fn data_color(color: Srgba) -> DataColor {
    let mut color = color;
    color.a = 1.0;
    DataColor::new(color.into())
}
