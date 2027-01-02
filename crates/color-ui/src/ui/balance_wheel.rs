//! A colour balance wheel with an optional lightness control.

use std::ops::RangeInclusive;

use super::channels::primary;
use super::wheel::{RING_RATIO, WheelGeometry, ring_mesh};
use craft_behavior::flow::Axis;
use craft_behavior::{AccessAction, HitShape, Metrics, NavMove, PartKey, PressPhase, Sense};
use craft_ui::contract::{
    Access, Bind, BindMut, Common, Component, Cx, DisabledLook, Edit as _, EditResponse, Focus as _, Input, MeasureCx, Name, Outcome, PaintUi,
    PartsCx, Pointer as _, Props as _, Remember as _, Role, WordSetCx as _,
};
use craft_ui::primitives::{Marker, PaintShape, StrokeWidth};
use craft_ui::runtime::env::Label;
use craft_ui::runtime::focus::{ActivateKeys, FocusShape, KeepKeys, KeyUse};
use craft_ui::style::{ComponentStyle, FocusLook, MarkerLook, StyleColor, StyleCx};
use craft_ui::value_drag::Slider;
use egui::{Rect, Response, Vec2, vec2};

#[cfg(feature = "suite")]
pub(crate) mod stories;

const WELL: PartKey = PartKey::new("well");

/// The edit target of the last pass; `seen` is false before the first one.
#[derive(Clone, Default)]
struct LastTarget {
    seen: bool,
    key: Option<egui::IdSalt>,
}

craft_ui::words! {
    /// Accessible words for the balance wheel.
    pub struct BalanceWheelWords {
        value: template "balanceWheel.value" = "{x}, {y}";
        lightness: "balanceWheel.lightness" = "Lightness";
    }
}

/// The style of a balance wheel, derived from existing theme tokens.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct BalanceWheelStyle {
    /// The least size. The wheel fills its rect: padding only makes it larger, and `gap` spaces its parts.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// The least width of the hue ring, `size.icon.sm`, up to `ring_max`.
    pub ring_min: f32,
    /// The largest width of the hue ring: `size.control.md`.
    pub ring_max: f32,
    /// The gap between the wheel's area and the ring: `space.gap.tight`.
    pub inset: f32,
    /// The width of the lightness slider's column: the control's icon side.
    pub slider_width: f32,
    /// The gap between the lightness slider and the wheel.
    pub gap: f32,
    /// The largest height the wheel asks for: `size.plot.width`.
    pub most: f32,
    /// The length of the centre cross's two lines: `size.icon.sm`.
    pub cross_size: f32,
    /// The disc inside the ring: `surface.sunken`.
    pub well: StyleColor,
    /// The centre cross: `text.faint`.
    pub cross: StyleColor,
    /// The puck that marks the offset.
    pub knob: MarkerLook,
}

/// The edits reported by a balance wheel.
#[derive(Debug)]
#[non_exhaustive]
pub struct BalanceWheelOutput {
    /// The puck's offset edit.
    pub offset: EditResponse<[f64; 2]>,
    /// The lightness edit, when the slider is present.
    pub lightness: Option<EditResponse<f64>>,
}

impl Outcome for BalanceWheelOutput {
    type Value = [f64; 2];
    fn response(&self) -> &Response {
        &self.offset.response
    }
    #[cfg(feature = "screen-testing")]
    fn story_facts(&self) -> craft_ui::testing::StoryOutput {
        self.offset.story_facts()
    }
}

/// A hue ring and a puck editing a two-dimensional colour balance offset.
/// A wheel reused across selections names what it edits with [`edit_target`](BalanceWheel::edit_target).
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(content_painter)]
pub struct BalanceWheel<'a> {
    #[common]
    common: Common,
    offset: Bind<'a, [f64; 2]>,
    lightness: Option<(Bind<'a, f64>, RangeInclusive<f64>)>,
    lightness_output: Option<EditResponse<f64>>,
    /// What the offset and the lightness belong to, set by [`edit_target`](Self::edit_target).
    edit_target: Option<egui::IdSalt>,
}

impl<'a> BalanceWheel<'a> {
    /// Creates a wheel named `label`, bound to an offset with positive y upwards.
    pub fn new(label: impl Into<Label>, offset: Bind<'a, [f64; 2]>) -> Self {
        Self { common: Common::new(), offset: offset.reset([0.0, 0.0]), lightness: None, lightness_output: None, edit_target: None }
            .label(label)
            .ltr_axis()
    }

    /// Adds a vertical lightness slider over `range`.
    pub fn lightness(mut self, value: Bind<'a, f64>, range: RangeInclusive<f64>) -> Self {
        self.lightness = Some((value, range));
        self
    }

    /// Identifies what the wheel edits, for a wheel reused across selections or clips. Changing the key cancels a drag
    /// of the puck or of the lightness slider (`CancelReason::HostChanged`), even when the two targets hold equal values,
    /// so the rest of that press changes neither target. A wheel run on the lightness slider ends the same way.
    #[must_use]
    pub fn edit_target(mut self, key: impl egui::AsIdSalt) -> Self {
        self.edit_target = Some(egui::IdSalt::new(key));
        self
    }

    fn wheel_rect(&self, rect: Rect, style: &BalanceWheelStyle) -> Rect {
        let start = if self.lightness.is_some() { style.slider_width + style.gap } else { 0.0 };
        let room = Rect::from_min_max(rect.min + vec2(start.min(rect.width()), 0.0), rect.max);
        Rect::from_center_size(room.center(), Vec2::splat(room.width().min(room.height()).max(0.0)))
    }

    fn geometry(&self, rect: Rect, style: &BalanceWheelStyle) -> WheelGeometry {
        WheelGeometry::new(self.wheel_rect(rect, style), style.inset, (style.ring_min, style.ring_max), RING_RATIO, style.inset)
    }
}

fn bounded([x, y]: [f64; 2]) -> [f64; 2] {
    let (x, y) = (if x.is_finite() { x } else { 0.0 }, if y.is_finite() { y } else { 0.0 });
    let length = x.hypot(y).max(1.0);
    [x / length, y / length]
}

impl Component for BalanceWheel<'_> {
    const DISABLED: DisabledLook = DisabledLook::Faded;
    const SINGLE_VALUE: bool = true;
    const ROLE: Role = Role::GROUP;
    const KEYS: KeyUse = KeyUse::of(Input::Pointer).with_keep(KeepKeys::BlockArrows).with_activate(ActivateKeys::Neither);
    const OVERLAYS: bool = false;
    type Style = BalanceWheelStyle;
    type Output = BalanceWheelOutput;

    fn style(cx: &StyleCx<'_>, _: BalanceWheelStyleKey) -> BalanceWheelStyle {
        let t = cx.tokens;
        BalanceWheelStyle {
            metrics: Metrics::new(),
            focus: cx.focus_look(),
            ring_min: t.size.icon.sm,
            ring_max: t.size.control.md,
            inset: t.space.gap.tight,
            // The lightness slider's column holds its thumb across the track, a round knob or a tab: the control's icon
            // side. The pointer's hit target is a least reach, narrower than a knob in a compact theme, which cut the
            // knob to a sliver.
            slider_width: cx.control().icon,
            gap: t.space.gap.tight,
            most: t.size.plot.width,
            cross_size: t.size.icon.sm,
            well: cx.color(t.color.surface.sunken),
            // The cross is a mark to aim by, in the faint ink: a divider's line would sink into the dark well.
            cross: cx.color(t.color.text.faint),
            knob: cx.marker(),
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let extra = if self.lightness.is_some() { cx.style.slider_width + cx.style.gap } else { 0.0 };
        // The wheel shrinks with the room it is given down to its parts: the ring at its full width on either side of
        // the centre cross. A row of wheels in a narrow inspector shrinks them rather than running past its edge.
        let least = 2.0 * (cx.style.inset + cx.style.ring_max) + cx.style.cross_size;
        cx.picture_size(least + extra, f32::INFINITY, |width| (width - extra).max(least).min(cx.style.most.max(least)))
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let g = self.geometry(rect, cx.style);
        cx.part(WELL, HitShape::circle(g.center, g.outer))
            .sense(Sense::DRAG | Sense::SETS_ON_PRESS | Sense::CLICK)
            .focusable()
            .focus_shape(FocusShape::Circle)
            .value_part();
    }

    fn bind(&mut self) -> Option<BindMut<'_, [f64; 2]>> {
        Some(self.offset.reborrow())
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        // A press carried over from the old target has no gesture left, so the rest of it changes nothing.
        let last = std::mem::replace(cx.memory::<LastTarget>(), LastTarget { seen: true, key: self.edit_target });
        if last.seen && last.key != self.edit_target {
            cx.drop_edit(self);
        }
        let g = self.geometry(cx.rect, cx.style);
        let press = cx.part(WELL).press;
        if primary(&press) && matches!(press.phase, PressPhase::Down { .. }) {
            cx.focus_part(WELL);
        }
        // Press phases are events of this pass; a second pass receives no repeated input.
        // The contract's update step emits the reset on the second press of a double click.
        if !press.double_pressed() {
            cx.follow_press(WELL, |pos| Some(bounded([f64::from((pos.x - g.center.x) / g.inner), f64::from((g.center.y - pos.y) / g.inner)])));
        }
        let running = cx.gesture().is_some();
        let mut value = cx.value().copied().unwrap_or([0.0, 0.0]);
        while let Some((movement, mods)) = cx.intents().take_move() {
            if running {
                continue;
            }
            let step = if mods.extend { 0.1 } else { 0.01 };
            match movement {
                NavMove::Forward => value[0] += step,
                NavMove::Back => value[0] -= step,
                NavMove::Up => value[1] += step,
                NavMove::Down => value[1] -= step,
                _ => continue,
            }
            value = bounded(value);
            cx.set(value);
        }
        while let Some(request) = cx.intents().take_access() {
            if request.target != Some(WELL.into()) || running {
                continue;
            }
            let step = match request.action {
                AccessAction::Increment => 0.01,
                AccessAction::Decrement => -0.01,
                _ => continue,
            };
            value[0] += step;
            value = bounded(value);
            cx.set(value);
        }
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let node = access.node(WELL, Role::GROUP);
        node.name = Name::Text(cx.resolved.label.to_owned());
        node.steps();
        if let Some([x, y]) = cx.value().copied() {
            let words = cx.words::<BalanceWheelWords>();
            node.value(words.value.fill(&[("x", &format!("{x:.2}")), ("y", &format!("{y:.2}"))]));
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let g = self.geometry(cx.rect, cx.style);
        ui.content_painter(cx).painter.add(ring_mesh(&g));
        let draw = ui.draw();
        draw.fill(&PaintShape::Circle(g.center, g.inner), cx.style.well);
        if let Some(value) = cx.value().copied() {
            let [x, y] = bounded(value);
            let at = g.center + vec2(x as f32, -(y as f32)) * g.inner;
            draw.marker(&cx.style.knob, &Marker::hollow(at));
        }
        // The centre cross lies over the puck, so a puck at rest reads as a crosshair circle.
        let half = cx.style.cross_size / 2.0;
        for axis in [vec2(half, 0.0), vec2(0.0, half)] {
            draw.stroke(&PaintShape::Path(vec![g.center - axis, g.center + axis]), StrokeWidth::Thin, cx.style.cross);
        }
        if let Some((value, range)) = &mut self.lightness {
            let rect = Rect::from_min_size(cx.rect.min, vec2(cx.style.slider_width.min(cx.rect.width()), cx.rect.height()));
            let words = cx.words::<BalanceWheelWords>();
            let slider = Slider::new(value.reborrowed(), range.clone()).axis(Axis::Y).label(words.lightness.clone());
            let slider = match self.edit_target {
                Some(target) => slider.edit_target(target),
                None => slider,
            };
            self.lightness_output = Some(ui.child("lightness", rect, slider));
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> BalanceWheelOutput {
        BalanceWheelOutput { offset: cx.edit_response(), lightness: self.lightness_output }
    }
}
