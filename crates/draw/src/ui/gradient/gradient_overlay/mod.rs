//! [`GradientOverlay`]: a gradient drawn on the canvas as the live Gradient tool draws it, a line between a start and an
//! end handle with the colour stops and midpoint diamonds on it (round its circle for Angle). A canvas control (20.6):
//! every part is in the canvas's arena, so a press on a part stays with the overlay and one elsewhere reaches the
//! canvas's tool.

mod keys;
mod parts;
pub(crate) mod pointer;
#[cfg(feature = "suite")]
pub(crate) mod stories;

use std::sync::Arc;

use craft_behavior::kurbo::Point;
use craft_behavior::{EditEvent, GesturePhase, Metrics, Mixed};
use craft_keymap::{Chord, Key, Mods};
use craft_theme::Srgba;
use craft_ui::canvas::{canvas_snap, canvas_space};
use craft_ui::contract::{
    Access, Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Focus as _, MeasureCx, Name, Outcome, PaintUi, PartsCx, Pointer as _,
    Props, Remember as _, Role, Styled as _, WordSetCx as _,
};
use craft_ui::primitives::{Dashes, Marker, MarkerSize, PaintShape, StrokeWidth};
use craft_ui::runtime::env::Label;
use craft_ui::runtime::focus::KeyUse;
use craft_ui::style::{ComponentStyle, MarkerLook, StyleColor, StyleCx};
use egui::{Color32, Pos2, Rect, Response, Vec2, vec2};

use super::gradient_line::{at_screen, midpoint_location};
use super::{GradientStyle, LineGradient, LinePart};
use craft_color_ui::ui::gradient::{GradientWords, Sampler, StopColor, StopRef, StopRow, StopRows, StopRules, marker_texts};
use parts::{ASPECT_RATIO, END, LINE, MIDPOINT, START, STOP, line_part, midpoint_diamond};

craft_ui::words! {
    /// The names a screen reader reads for the overlay's group and parts.
    pub struct GradientLineWords {
        /// The group.
        group: "gradient.group" = "Gradient";
        /// The line between the handles.
        line: "gradient.line" = "Gradient line";
        /// The start handle.
        start: "gradient.start" = "Start point";
        /// The end handle.
        end: "gradient.end" = "End point";
        /// An end handle's value. `{x}` and `{y}` stand for its coordinates in the canvas's units.
        point_value: template "gradient.pointValue" = "{x}, {y}";
        /// The group's value when the host gives none. `{n}` stands for the number of colour stops.
        stops: count "gradient.lineStops" = "{n} stop" | "{n} stops";
    }
}

craft_ui::words! {
    /// Additional words for the opt-in elliptical gradient controls. Kept separate so existing
    /// exhaustive [`GradientLineWords`] literals retain their public shape.
    pub struct EllipticalGradientWords {
        /// The handle that changes the perpendicular radius.
        aspect_ratio: "gradient.aspectRatio" = "Elliptical ratio";
    }
}

pub(super) const ENTER: Chord = Chord::plain(Key::Enter);
pub(super) const SPACE: Chord = Chord::plain(Key::Space);
pub(super) const INSERT: Chord = Chord::plain(Key::Insert);
pub(super) const CMD_ENTER: Chord = Chord::new(Mods::CMD, Key::Enter);

/// Keys the focused overlay keeps from the app's shortcuts: Insert and Cmd/Ctrl+Enter add a stop.
const CLAIMS: &[Chord] = &[INSERT, CMD_ENTER];

/// The style of the gradient overlay.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct GradientOverlayStyle {
    /// The control takes its canvas's rect.
    #[style(metrics, closed = "it is shown over the whole canvas and draws where the view puts the document")]
    metrics: Metrics,
    /// The rings at the ends, at its `large` radius, and the aspect ratio's handle, at its `radius`. The colour stops
    /// and an Angle gradient's centre take its colours only: their sizes are the overlay's own.
    pub marker: MarkerLook,
    /// How far a ring at an end reaches by the tokens.
    #[style(closed = "it is what the ring in `marker` starts from, which tells one an adjustment enlarged")]
    own_reach: f32,
    /// The line, the style shape, and the fill of the diamonds, the aspect ratio's handle and an Angle gradient's centre.
    pub line: StyleColor,
    /// The outline beside the line and the style shape, and round the diamonds.
    pub halo: StyleColor,
    /// The outline on a midpoint reached by keyboard.
    #[style(focus)]
    pub focus: StyleColor,
    /// Length of a dash of the mirrored style shape.
    pub dash: f32,
    /// Length of the gap between dashes of the mirrored style shape.
    pub gap: f32,
    /// Radius of a midpoint's diamond on an Angle gradient's circle. The other styles' diamonds stand off the line at a
    /// size of their own.
    pub diamond_radius: f32,
    /// Distance from the line past which a dragged stop is torn off.
    pub tear_off: f32,
}

/// Distance in points from the line at which a dragged stop is torn off.
const TEAR_OFF: f32 = 36.0;

/// A gradient's line over a canvas: the line between its handles, the circle, square or mirrored half its style adds,
/// and the colour stops and midpoint diamonds on it, as the live Gradient tool draws them. The host holds the
/// gradient and passes the line and stops as the value.
///
/// - Look: the line over its halo, the style shape in the line's style (the mirrored half dashed, no halo), rings at the ends,
///   a disc in each stop's colour with a ring round it, and a diamond between stops. Points go through the canvas's
///   view, so a rotated, flipped or stretched view draws the line where the document has it. Under
///   [`StopRows::Split`] and [`StopRows::ColorOnly`] a stop's disc is opaque; under [`StopRows::Combined`] its colour
///   shows its opacity over a backing. Nothing mirrors in a right-to-left interface.
/// - Pointer: the end, start, nearest stop, nearest midpoint and the line are parts in that priority. A drag begins past
///   the click slop. An end follows the pointer (Shift: 45 degree steps about the other end), the line moves both ends, a stop moves to the location under the pointer and is torn off, removed when
///   the drag ends there, past the style's tear-off distance from the line, or at or past a finite positive
///   [`tear_off_distance`](Self::tear_off_distance) when one is set, while its row is above `rules.min`, a
///   midpoint moves within its segment. Alt drags a copy of a stop with [`alt_copies`](Self::alt_copies). Every update is
///   the whole edit of the gradient at the press. Ends and the line snap through the canvas's `Snap`.
/// - A press on a stop or midpoint selects it, a press on an end the colour stop at it (stop 0 or the last, swapped under
///   `reverse`), and the selection follows a dragged stop. A click on the line does nothing;
///   a click in the band beside it (up to 23 points each side, and up to 22 before the start on its extension, under
///   every other part, with the copy cursor) adds a colour stop at its projection onto the line and selects it, while a
///   drag from that band is the canvas tool's. Angle lays the stops round its circle instead: clockwise on screen from
///   the ray through the end, the end handle 50 points beyond the circle on that ray (a drag sets the end 50 points
///   nearer the start than the pointer), the midpoints 20 points inside it, a filled disc at the start, and a click
///   within 23 points of the circle adds a colour stop at the pointer's angle. A double-click on a stop, or on an end for the stop there, sets
///   [`color_requested`](GradientOverlayOutput::color_requested). A secondary click sets
///   [`context`](GradientOverlayOutput::context).
/// - Keys (one Tab stop): Page Down and Page Up pick the next and previous part, Home and End the first and last: the
///   line, the start, the stops and midpoints in location order, the end. Picking a stop or midpoint selects it. The
///   arrows move a picked stop or midpoint by 1 %, 10 % with Shift, Left always lowering the location, and a picked end
///   or the line by 1 document unit, 10 with Shift. With [`arrows_turn`](Self::arrows_turn), Left and Right instead
///   turn the line about its start, 1 degree (15 with Shift), Right clockwise on screen, and Up and Down do nothing,
///   while the line, an end or a stop is picked; a picked midpoint keeps its arrows. Delete and Backspace remove a stop;
///   on an end with its stop selected they set [`delete_requested`](GradientOverlayOutput::delete_requested) and change
///   nothing. Insert and Cmd/Ctrl+Enter add one
///   halfway after the picked stop. Enter and Space on a colour stop or an end set `color_requested`. Each change is one
///   Set.
/// - With [`shared_selection`](Self::shared_selection) the overlay and a [`GradientEditor`](craft_color_ui::ui::gradient::GradientEditor) share one selected stop.
#[derive(Component, Props)]
#[component(canvas_control)]
pub struct GradientOverlay<'a> {
    #[common]
    common: Common,
    value: Bind<'a, LineGradient>,
    /// The row layout and the fewest and most stops and the midpoint range the host gives its gradient editor.
    #[prop]
    rules: StopRules,
    /// Colours a stop added by a key, and by a click without an [`added_color`](Self::added_color); the default
    /// sampler of the rules' rows by default.
    #[prop]
    sampler: Option<&'a Sampler>,
    /// The colour of a stop a click beside the line adds (the live Gradient tool's: the foreground colour); without it
    /// the sampler's colour there.
    #[prop]
    added_color: Option<Srgba>,
    /// Whether midpoint diamonds show.
    #[prop]
    midpoints: bool,
    /// Whether the gradient runs from the end to the start.
    #[prop(flag)]
    reverse: bool,
    /// The gradient's style, which draws its shape round the line (SG-66).
    #[prop]
    style: GradientStyle,
    /// Whether an Alt-drag on a stop drags a copy of it; off, Alt is the tool's.
    #[prop(flag)]
    alt_copies: bool,
    /// A Shift-drag from an end, the line or a colour stop requests a fresh, unsnapped line instead of editing
    /// this gradient. Shift may be pressed during the drag; once requested, the new line owns the gesture until
    /// release or cancel. Off by default, preserving endpoint snapping and the existing edits.
    #[prop(flag)]
    shift_draws_line: bool,
    /// Whether Left and Right turn the line about its start (Shift: farther) and Up and Down do nothing, except on a
    /// picked midpoint; off, the arrows move the picked part.
    #[prop(flag)]
    arrows_turn: bool,
    /// The distance from the line, in screen points, at which a dragged stop tears off, in place of the style's
    /// tear-off distance. A finite positive override includes its boundary: a stop exactly that far from the line tears
    /// off. Without an override, or with an invalid one (zero, negative, NaN or infinite), the style's default applies
    /// with its own boundary, which it excludes; an invalid override never disables tear-off.
    #[prop(quantity = "the pointer travel threshold in screen points")]
    tear_off_distance: Option<f32>,
    /// Whether Radial and Diamond have an elliptical outline and perpendicular radius handle.
    /// Off by default, preserving the host's existing style outlines and parts.
    #[prop(flag)]
    elliptical: bool,
    /// Decimals of a stop's location in its accessible value.
    #[prop(quantity = "decimals")]
    location_decimals: u8,
    /// The selected stop or midpoint, shared with the host's gradient editor. Without it the overlay keeps its own.
    #[prop]
    shared_selection: Option<Bind<'a, Option<StopRef>>>,
    /// The group's accessible value; "{n} stops" by default.
    #[prop(into)]
    value_text: Option<Label>,
    report: Report,
}

/// What the overlay reports beyond the edit.
#[derive(Debug, Default)]
struct Report {
    color_requested: Option<StopColor>,
    picked: Option<LinePart>,
    hovered: Option<LinePart>,
    context: Option<LinePart>,
    selected: Option<StopRef>,
    /// The dragged stop is torn off the line: the drag's release removes it.
    torn: bool,
    /// An arrow turned the line this pass.
    turned: bool,
    delete_requested: bool,
    line_draw: Option<GradientLineDraw>,
}

impl<'a> GradientOverlay<'a> {
    /// Elliptical geometry is an opt-in restricted to the two supported styles.
    fn has_ellipse(&self) -> bool {
        self.elliptical && matches!(self.style, GradientStyle::Radial | GradientStyle::Diamond)
    }

    /// An overlay named `label` over `value`, the line and stops in document units.
    pub fn new(label: impl Into<Label>, value: Bind<'a, LineGradient>) -> Self {
        GradientOverlay {
            common: Common::new(),
            value,
            rules: StopRules::default(),
            sampler: None,
            added_color: None,
            midpoints: true,
            reverse: false,
            style: GradientStyle::Linear,
            alt_copies: false,
            shift_draws_line: false,
            arrows_turn: false,
            tear_off_distance: None,
            elliptical: false,
            location_decimals: 0,
            shared_selection: None,
            value_text: None,
            report: Report::default(),
        }
        .label(label)
        .ltr_axis()
    }

    /// The selected stop or midpoint: the shared binding's, or the overlay's own.
    fn selection(&mut self, cx: &mut Cx<'_, Self>) -> Option<StopRef> {
        match self.shared_selection.as_mut() {
            Some(bind) => match bind.reborrow().read(cx) {
                Some(Mixed::Same(selected)) => selected,
                _ => None,
            },
            None => cx.keep::<OwnSelection>().0,
        }
    }

    /// Selects `next` (a stop or midpoint, or nothing) in the shared binding or the overlay's own slot.
    fn select(&mut self, cx: &mut Cx<'_, Self>, next: Option<StopRef>) {
        let before = self.selection(cx);
        if before == next {
            return;
        }
        match self.shared_selection.as_mut() {
            Some(bind) => {
                let label: Arc<str> = Arc::from(cx.words::<GradientLineWords>().group.as_str());
                let event = EditEvent::set(Mixed::Same(before), next, label, None);
                bind.reborrow().write(cx, &event);
            }
            None => cx.keep::<OwnSelection>().0 = next,
        }
    }

    /// The colour a part asks for: a colour stop's, or the one at an end handle (stop 0 or the last, swapped under
    /// `reverse`).
    fn color_request(&self, value: &LineGradient, part: LinePart) -> Option<StopColor> {
        let index = match part {
            LinePart::Stop(i) => i,
            LinePart::Start | LinePart::End => self.end_stop(value, part)?,
            _ => return None,
        };
        let stop = value.stops.color.get(index)?;
        let request = craft_ui::runtime::requests::ColorRequest::new("gradient.stop", stop.color);
        Some(StopColor::new(index, stop.tag, request))
    }

    /// The group's accessible value.
    fn group_value(&self, cx: &Cx<'_, Self>, value: &LineGradient) -> String {
        match &self.value_text {
            Some(text) => cx.env.resolve(text).as_str().to_owned(),
            None => {
                let n = value.stops.color.len() as u64;
                cx.words::<GradientLineWords>().stops.text(n, &cx.format().integer(n))
            }
        }
    }
}

/// The selection the overlay keeps when the host binds none.
#[derive(Clone, Copy, Default)]
struct OwnSelection(Option<StopRef>);

/// What the overlay reports.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct GradientLineDraw {
    /// The original press and current pointer, in document units, without endpoint or canvas snapping.
    pub line: super::GradientLine,
    /// The request starts past click slop, updates, and ends once by commit or cancel. A click requests no line.
    pub phase: GesturePhase,
}

/// What the overlay reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct GradientOverlayOutput {
    /// The edit of the line and stops: a drag is one `Begin` to `Commit`; a key, or a click beside the line that adds a
    /// stop, is a `Set`.
    pub edit: EditResponse<LineGradient>,
    /// A double-click, Enter or Space asked for the colour of a colour stop.
    pub color_requested: Option<StopColor>,
    /// The part the keys act on.
    pub picked: Option<LinePart>,
    /// The part under the pointer.
    pub hovered: Option<LinePart>,
    /// A secondary click on a part, for the host's context menu.
    pub context: Option<LinePart>,
    /// The selected stop or midpoint after this pass.
    pub selected: Option<StopRef>,
    /// An arrow turned the line about its start this pass, under [`arrows_turn`](GradientOverlay::arrows_turn): the
    /// edit's `Set` is that turn.
    pub turned: bool,
    /// Delete or Backspace on an end handle with its colour stop selected. The stop at an end is not removed on the
    /// canvas: the host removes the whole gradient (a gradient fill layer, say).
    pub delete_requested: bool,
    /// The opt-in fresh line gesture. It leaves `edit`'s original gradient unchanged, including when Shift is
    /// pressed after an ordinary drag has already proposed an edit.
    pub line_draw: Option<GradientLineDraw>,
}

impl Outcome for GradientOverlayOutput {
    type Value = LineGradient;

    fn response(&self) -> &Response {
        &self.edit.response
    }
}

impl Component for GradientOverlay<'_> {
    const ROLE: Role = Role::GROUP;
    const KEYS: KeyUse = KeyUse::CANVAS.with_deletes().with_chrome_key(false).with_claims(CLAIMS);
    type Style = GradientOverlayStyle;
    type Output = GradientOverlayOutput;

    fn style(cx: &StyleCx<'_>, _: GradientOverlayStyleKey) -> GradientOverlayStyle {
        let (overlay, size, stroke) = (&cx.tokens.color.overlay, &cx.tokens.size, &cx.tokens.stroke);
        GradientOverlayStyle {
            metrics: Metrics::new().min_size(Vec2::splat(size.handle.md)),
            own_reach: Marker::reach(&cx.marker(), MarkerSize::Large),
            marker: cx.marker(),
            line: cx.color(overlay.handle_fill),
            halo: cx.color(overlay.halo),
            focus: cx.color(cx.tokens.color.line.focus),
            dash: stroke.dash,
            gap: stroke.dash_gap,
            diamond_radius: size.handle.sm,
            tear_off: TEAR_OFF,
        }
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::ZERO
    }

    fn bind(&mut self) -> Option<BindMut<'_, LineGradient>> {
        Some(self.value.reborrow())
    }

    fn parts(&mut self, _rect: Rect, cx: &mut PartsCx<'_, Self>) {
        self.declare_parts(cx);
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let (Some(space), Some(value)) = (canvas_space(&cx.env), cx.value().cloned()) else { return };
        let snap = canvas_snap(&cx.env);
        self.run_pointer(cx, &space, snap.as_ref(), &value);
        self.run_keys(cx, &value, space.view.flip_x);
        self.report.selected = self.selection(cx);
        self.report.picked = cx.active_part().and_then(line_part);
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let (Some(space), Some(value)) = (canvas_space(&cx.env), cx.value()) else { return };
        self.paint_gradient(ui, cx, &space.view, value);
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let (Some(space), Some(value)) = (canvas_space(&cx.env), cx.value()) else { return };
        let words = cx.words::<GradientLineWords>();
        let group = self.group_value(cx, value);
        access.value(group.clone());
        let line = access.node(LINE, Role::BUTTON);
        line.name = Name::Text(words.line.as_str().to_owned());
        line.value(group);
        let units = cx.env.units();
        let rulers = space.rulers();
        let end_value = |p: Point| {
            let (x, y) = (rulers.x.format_value(&units, p.x, rulers.zero.x), rulers.y.format_value(&units, p.y, rulers.zero.y));
            words.point_value.fill(&[("x", x.as_str()), ("y", y.as_str())])
        };
        for (key, name, point) in [(START, &words.start, value.line.start), (END, &words.end, value.line.end)] {
            let node = access.node(key, Role::BUTTON);
            node.name = Name::Text(name.as_str().to_owned());
            node.value(end_value(point));
        }
        if self.has_ellipse() {
            let node = access.node(ASPECT_RATIO, Role::BUTTON);
            node.name = Name::Text(cx.words::<EllipticalGradientWords>().aspect_ratio.as_str().to_owned());
            node.value(cx.format().number(f64::from(valid_ratio(value.aspect_ratio)), 4));
        }
        let gradient_words = cx.words::<GradientWords>();
        let units = cx.env.units();
        let text =
            |marker: StopRef| marker_texts(&gradient_words, &units, self.rules.rows, &value.stops, marker, usize::from(self.location_decimals));
        for i in 0..value.stops.color.len() {
            let (name, shown) = text(StopRef::Color(i));
            let node = access.node(STOP.at(i as u64), Role::BUTTON);
            node.name = Name::Text(name);
            node.value(shown);
            if self.midpoints && midpoint_location(&value.stops, i).is_some() {
                let (name, shown) = text(StopRef::Midpoint(StopRow::Color, i));
                let node = access.node(MIDPOINT.at(i as u64), Role::BUTTON);
                node.name = Name::Text(name);
                node.value(shown);
            }
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> GradientOverlayOutput {
        let Report { color_requested, picked, hovered, context, selected, turned, delete_requested, line_draw, .. } = self.report;
        GradientOverlayOutput { edit: cx.edit_response(), color_requested, picked, hovered, context, selected, turned, delete_requested, line_draw }
    }
}

/// A screen point as the line has it.
pub(super) fn screen_line(view: &craft_behavior::CanvasView, value: &LineGradient) -> (Pos2, Pos2) {
    (view.to_screen(value.line.start), view.to_screen(value.line.end))
}

// These are interaction offsets in screen points, independent of document zoom.
const ANGLE_END_OFFSET: f32 = 50.0;
const ANGLE_MIDPOINT_INSET: f32 = 20.0;

impl GradientOverlay<'_> {
    pub(super) fn endpoint_at(&self, start: Pos2, end: Pos2) -> Pos2 {
        if self.style != GradientStyle::Angle {
            return end;
        }
        let ray = end - start;
        let direction = if ray.length() > 0.0 { ray.normalized() } else { vec2(1.0, 0.0) };
        start + direction * (ray.length() + ANGLE_END_OFFSET)
    }

    /// A stop follows its angular location clockwise; the final stop shares the outer endpoint.
    pub(super) fn marker_at(&self, start: Pos2, end: Pos2, location: f32, midpoint: bool, style: &GradientOverlayStyle) -> Pos2 {
        if self.style != GradientStyle::Angle {
            return at_screen(start, end, location, self.reverse);
        }
        let t = if self.reverse { 1.0 - location } else { location };
        if !midpoint && t >= 1.0 {
            return self.endpoint_at(start, end);
        }
        let ray = end - start;
        // Keep the whole diamond outside the higher-priority centre hit disk when space allows.
        let clearance = Marker::reach(&style.marker, MarkerSize::Large) + style.diamond_radius;
        let inset = if midpoint { ANGLE_MIDPOINT_INSET.min((ray.length() - clearance).max(0.0)) } else { 0.0 };
        let radius = (ray.length() - inset).max(0.0);
        let angle = ray.angle() + t * std::f32::consts::TAU;
        start + vec2(angle.cos(), angle.sin()) * radius
    }

    /// The diamond of the midpoint at screen point `at`: centred on it inside Angle's circle, standing off the line
    /// for the other styles.
    pub(super) fn midpoint_shape(&self, start: Pos2, end: Pos2, at: Pos2, style: &GradientOverlayStyle) -> Vec<Pos2> {
        if self.style != GradientStyle::Angle {
            return midpoint_diamond(start, end, at);
        }
        let r = style.diamond_radius;
        vec![at + vec2(r, 0.0), at + vec2(0.0, r), at - vec2(r, 0.0), at - vec2(0.0, r)]
    }

    fn paint_gradient(&self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>, view: &craft_behavior::CanvasView, value: &LineGradient) {
        let style = &cx.style;
        let (start, end) = screen_line(view, value);
        let marked =
            |key, part: LinePart| cx.part(key).press.phase.is_drag() || (cx.is_focused() && cx.active_part().and_then(line_part) == Some(part));
        let keyboard_part = cx.active_part().filter(|_| cx.focus_visible()).and_then(line_part);
        let selected = self.report.selected;
        let start_location = if self.reverse { 1.0 } else { 0.0 };
        let ends = [
            (start, start_location, marked(START, LinePart::Start)),
            (self.endpoint_at(start, end), 1.0 - start_location, marked(END, LinePart::End)),
        ];
        let visible = |i: usize| !(self.report.torn && cx.part(STOP.at(i as u64)).press.phase.is_drag());
        // These looks are paint-only. The arena uses the original marker metrics for hit zones.
        let mut rest = style.marker;
        rest.ring_width = 1.0;
        rest.halo_width = 0.0;
        let mut picked = style.marker;
        picked.ring_width = 2.0;
        picked.halo_width = 2.0;
        picked.halo = picked.selected;
        let draw = ui.draw();
        draw.clipped(cx.rect, |draw| {
            let outlined = |shape: &PaintShape| {
                draw.stroke(shape, StrokeWidth::Thick, style.halo);
                draw.stroke(shape, StrokeWidth::Medium, style.line);
            };
            let d = end - start;
            if self.has_ellipse() {
                // A bounded path follows the document axes through the view, including flips and stretching.
                let axis = value.line.end - value.line.start;
                let perpendicular = craft_behavior::kurbo::Vec2::new(axis.y, -axis.x) / f64::from(valid_ratio(value.aspect_ratio));
                let mut outline = Vec::with_capacity(97);
                for i in 0..=96 {
                    let (sin, cos) = (f64::from(i) * std::f64::consts::TAU / 96.0).sin_cos();
                    outline.push(view.to_screen(value.line.start + axis * cos + perpendicular * sin));
                }
                outlined(&PaintShape::Path(outline));
                let at = view.to_screen(ratio_handle(value));
                draw.marker(&style.marker, &Marker::filled(at, style.line.egui()).selected(marked(ASPECT_RATIO, LinePart::AspectRatio)));
            } else {
                match self.style {
                    GradientStyle::Linear => {}
                    GradientStyle::Radial | GradientStyle::Angle => outlined(&PaintShape::Circle(start, d.length())),
                    GradientStyle::Diamond => {
                        let turned = vec2(-d.y, d.x);
                        outlined(&PaintShape::Polygon(vec![start + d, start + turned, start - d, start - turned]));
                    }
                    GradientStyle::Reflected => draw.dashed(&[start, start - d], Dashes::new(style.dash, style.gap), StrokeWidth::Medium, style.line),
                }
            }
            outlined(&PaintShape::Path(vec![start, end]));
            if self.midpoints {
                for i in 0..value.stops.color.len() {
                    let Some(t) = midpoint_location(&value.stops, i) else { continue };
                    let at = self.marker_at(start, end, t, true, style);
                    let diamond = PaintShape::Polygon(self.midpoint_shape(start, end, at, style));
                    draw.fill(&diamond, cx.resolve_part(MIDPOINT.at(i as u64), &style.handle.fill));
                    let (width, ink) = if keyboard_part == Some(LinePart::Midpoint(i)) {
                        (StrokeWidth::Medium, style.focus)
                    } else {
                        (StrokeWidth::Thin, style.halo)
                    };
                    draw.stroke(&diamond, width, ink);
                }
            }
            if self.style == GradientStyle::Angle {
                let focused = marked(START, LinePart::Start);
                draw.marker(&style.marker, &Marker::filled(start, style.line.egui()).radius(if focused { 7.5 } else { 4.5 }).selected(focused));
            }
            for (at, location, focused) in ends {
                if self.style == GradientStyle::Angle && at == start {
                    continue;
                }
                if !value.stops.color.iter().enumerate().any(|(i, stop)| stop.location == location && visible(i)) {
                    draw.marker(&style.marker, &Marker::hollow(at).size(MarkerSize::Large).selected(focused));
                }
            }
            for (i, stop) in value.stops.color.iter().enumerate() {
                if !visible(i) {
                    continue;
                }
                let at = self.marker_at(start, end, stop.location, false, style);
                let color = Color32::from(stop.color);
                let color = match self.rules.rows {
                    StopRows::Combined => color,
                    _ => Color32::from_rgb(color.r(), color.g(), color.b()),
                };
                let focused_end = ends
                    .iter()
                    .any(|&(at, location, focused)| (self.style != GradientStyle::Angle || at != start) && stop.location == location && focused);
                let (radius, look) = if selected == Some(StopRef::Color(i)) || focused_end { (7.5, &picked) } else { (4.5, &rest) };
                draw.marker(look, &Marker::filled(at, color).radius(radius));
            }
        });
    }
}

/// Host input can be stale or non-finite; it must not make an unbounded or invalid outline.
fn valid_ratio(ratio: f32) -> f32 {
    if ratio.is_finite() { ratio.clamp(1.0, 20.0) } else { 1.0 }
}

fn ratio_handle(value: &LineGradient) -> Point {
    let axis = value.line.end - value.line.start;
    value.line.start + craft_behavior::kurbo::Vec2::new(axis.y, -axis.x) / f64::from(valid_ratio(value.aspect_ratio))
}

/// Radius divided by the pointer's distance along the perpendicular axis; crossing the centre clamps at 20.
fn ratio_at(line: &super::GradientLine, pointer: Point) -> f32 {
    let axis = line.end - line.start;
    let radius = axis.hypot();
    if !radius.is_finite() || radius <= f64::EPSILON {
        return 1.0;
    }
    let perpendicular = craft_behavior::kurbo::Vec2::new(axis.y, -axis.x) / radius;
    let distance = (pointer - line.start).dot(perpendicular);
    if !distance.is_finite() {
        return 1.0;
    }
    valid_ratio((radius / distance.max(radius / 20.0)) as f32)
}
