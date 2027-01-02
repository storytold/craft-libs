//! [`WarpBend`]: the one handle a preset warp style (Arc, Arch, Bulge, ...) shows in Warp mode. It sits on the warped
//! box (the host says where) and dragging it sets the style's Bend; the host rebuilds the warp from the new value.

use craft_behavior::kurbo::{Point, Vec2 as DocVec};
use craft_behavior::{CancelReason, HitLevel, HitPriority, HitShape, Metrics, PartKey, PointerButton, PressPhase, PressState, Sense, resize_cursor};
use craft_ui::canvas::{CanvasSpace, canvas_space};
use craft_ui::contract::{
    Access, Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Focus as _, MeasureCx, Name, Outcome, PaintUi, PartsCx, Pointer as _,
    Props as _, Remember as _, Role, Styled as _, WordSetCx as _,
};
use craft_ui::primitives::HandleShape;
use craft_ui::runtime::env::Label;
use craft_ui::runtime::focus::KeyUse;
use craft_ui::style::{ComponentStyle, HandleLook, StyleCx};
use egui::{Rect, Response, Vec2};

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The handle.
const HANDLE: PartKey = PartKey::new("handle");

/// Bend runs from -100 to 100 (percent), as the options bar's field does.
const BEND_LIMIT: f64 = 100.0;

/// An arrow key moves Bend by this much, Shift ten times as much.
const KEY_STEP: f64 = 1.0;
const KEY_STEP_FAR: f64 = 10.0;

craft_ui::words! {
    /// The accessible name of the bend handle.
    pub struct WarpBendWords {
        bend: "warpBend.bend" = "Bend";
    }
}

/// The look of the bend handle: a handle square, as the reference application draws it (photocraft#22370).
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct WarpBendStyle {
    /// The padding and the least size.
    #[style(metrics)]
    #[style(closed = "it is shown at the canvas's rect and paints in document units, whatever the padding and the least size say")]
    metrics: Metrics,
    /// The bend handle's square: its side, fill and outline.
    pub handle: HandleLook,
    /// How far from the handle a press takes it: change it with `handle`.
    pub reach: f32,
}

/// The host's way to turn a drag into a bend: [`WarpBend::rule`].
pub struct WarpBendRule<'a>(Box<dyn Fn(f64, Point) -> f64 + 'a>);

impl<'a> WarpBendRule<'a> {
    /// The rule `rule`: the bend for the handle dragged to a document point, from the bend at the press.
    pub fn new(rule: impl Fn(f64, Point) -> f64 + 'a) -> Self {
        WarpBendRule(Box::new(rule))
    }
}

/// A press on the handle: where it began and the bend then, which every move is applied to.
#[derive(Clone, Debug, Default)]
struct Press {
    origin: Point,
    /// Where the handle was at the press: a press off its centre keeps that offset through the drag.
    at: Point,
    bend: f64,
    began: bool,
}

/// The bend handle of a preset warp over `bend` (percent, -100..100).
///
/// - Look: one handle square at [`at`](Self::new), the document point the host puts it on.
/// - Pointer: a press within the hit reach takes it; a drag asks the host's [`rule`](Self::rule) for the bend that
///   puts the handle where the drag took it, or by default moves Bend by the drag's length along `per_unit` (the
///   handle's move in document units for one unit of Bend) over that vector's length. One drag is one gesture (`Begin` on the first move, `Commit` on release); Esc cancels
///   it. A press that does not move changes nothing.
/// - Keyboard: one Tab stop; the arrows along the axis move Bend by 1 (Shift 10) as one `Set`, the arrows across it
///   do nothing.
/// - Bend stays within -100..100.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(canvas_control)]
pub struct WarpBend<'a> {
    #[common]
    common: Common,
    bend: Bind<'a, f64>,
    at: Point,
    per_unit: DocVec,
    /// The bend for the handle dragged to a document point, from the bend at the press; by default the drag's
    /// length along `per_unit`.
    #[prop(func = "Fn(f64, Point) -> f64")]
    rule: Option<WarpBendRule<'a>>,
}

impl<'a> WarpBend<'a> {
    /// The bend handle named `label` over `bend`, drawn at the document point `at`; `per_unit` is how far the
    /// handle moves for one unit of Bend.
    pub fn new(label: impl Into<Label>, bend: Bind<'a, f64>, at: Point, per_unit: DocVec) -> Self {
        WarpBend { common: Common::new(), bend, at, per_unit, rule: None }.label(label)
    }

    /// The bend for the handle dragged by `by` in document units from the press, where Bend was `bend` and the
    /// handle at `from`: the host's rule, or the drag's length along the axis in units of Bend; within the limits.
    /// `None` when there is no answer (a non-finite one, or an axis of no length), so the drag keeps the bend it
    /// last proposed instead of falling back to the one at the press.
    fn bend_for_drag(&self, bend: f64, from: Point, by: DocVec) -> Option<f64> {
        let next = match &self.rule {
            Some(rule) => (rule.0)(bend, from + by),
            None => {
                let len2 = self.per_unit.hypot2();
                if !len2.is_finite() || len2 <= 0.0 {
                    return None;
                }
                bend + by.dot(self.per_unit) / len2
            }
        };
        next.is_finite().then(|| next.clamp(-BEND_LIMIT, BEND_LIMIT))
    }

    fn run_press(&mut self, cx: &mut Cx<'_, Self>, space: &CanvasSpace, press: PressState) {
        let view = &space.view;
        match press.phase {
            PressPhase::Down { start, .. } if start.button == PointerButton::Primary => {
                let Some(bend) = cx.value().copied() else { return };
                *cx.press_slot::<Press>() = Some(Press { origin: view.to_doc(start.origin), at: self.at, bend, began: false });
            }
            PressPhase::DragStart { start, pos, .. } | PressPhase::Drag { start, pos, .. } if start.button == PointerButton::Primary => {
                let Some(mut held) = cx.press_slot::<Press>().clone() else { return };
                if !held.began {
                    cx.begin();
                    held.began = true;
                    *cx.press_slot::<Press>() = Some(held.clone());
                }
                if let Some(bend) = self.bend_for_drag(held.bend, held.at, view.to_doc(pos) - held.origin) {
                    cx.propose(bend);
                }
            }
            PressPhase::Release { .. } => {
                if cx.press_slot::<Press>().take().is_some_and(|held| held.began) {
                    cx.commit();
                }
            }
            PressPhase::Cancel { .. } if cx.press_slot::<Press>().take().is_some_and(|held| held.began) => {
                cx.cancel(CancelReason::Escape);
            }
            _ => {}
        }
    }

    /// The arrows along the axis move Bend by one step each (Shift ten), all of a pass as one `Set`. The nudges are taken
    /// from the intents, so a second pass finds none. While a drag of the handle is under way the nudges are taken and
    /// dropped: a `Set` then would leave the binding out of step with the drag, which Esc must still undo.
    fn run_keys(&mut self, cx: &mut Cx<'_, Self>, space: &CanvasSpace, bend: f64) {
        if cx.active_part().is_none_or(|part| part.key != HANDLE) {
            return;
        }
        let dragging = cx.press_slot::<Press>().as_ref().is_some_and(|held| held.began);
        let mut next = None;
        while let Some((direction, mods)) = cx.intents().take_nudge() {
            let along = space.view.unmap_vec(direction).dot(self.per_unit);
            if along.abs() > 1e-12 {
                let step = if mods.shift { KEY_STEP_FAR } else { KEY_STEP };
                next = Some((next.unwrap_or(bend) + step * along.signum()).clamp(-BEND_LIMIT, BEND_LIMIT));
            }
        }
        if let Some(next) = next.filter(|_| !dragging) {
            cx.set(next);
        }
    }
}

/// What the bend handle reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct WarpBendOutput {
    /// The edit of Bend.
    pub bend: EditResponse<f64>,
}

impl Outcome for WarpBendOutput {
    type Value = f64;

    fn response(&self) -> &Response {
        &self.bend.response
    }

    #[cfg(feature = "screen-testing")]
    fn story_facts(&self) -> craft_ui::testing::StoryOutput {
        self.bend.story_facts()
    }
}

impl Component for WarpBend<'_> {
    const ROLE: Role = Role::GROUP;
    const OVERLAYS: bool = false;
    const KEYS: KeyUse = KeyUse::CANVAS;
    type Style = WarpBendStyle;
    type Output = WarpBendOutput;

    fn style(cx: &StyleCx<'_>, _: WarpBendStyleKey) -> WarpBendStyle {
        WarpBendStyle { metrics: Metrics::new(), handle: cx.handle(), reach: cx.tokens.size.hit.target }
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::ZERO
    }

    fn bind(&mut self) -> Option<BindMut<'_, f64>> {
        Some(self.bend.reborrow())
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        let Some(space) = canvas_space(&cx.env) else { return };
        let view = &space.view;
        let reach = cx.style.reach;
        cx.part(HANDLE, HitShape::circle(view.to_screen(self.at), reach))
            .sense(Sense::DRAG | Sense::TAKE_FOCUS | Sense::PASSES_MIDDLE)
            .priority(HitPriority::new(HitLevel::Handle, 0))
            .cursor(resize_cursor(view, self.per_unit))
            .focusable();
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let Some(space) = canvas_space(&cx.env) else { return };
        let Some(bend) = cx.value().copied() else { return };
        if let Some(result) = cx.part_if_declared(HANDLE) {
            self.run_press(cx, &space, result.press);
        }
        self.run_keys(cx, &space, bend);
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let Some(space) = canvas_space(&cx.env) else { return };
        let (draw, look) = (ui.draw(), &cx.style.handle);
        let fill = if cx.part_if_declared(HANDLE).is_some() { cx.resolve_part(HANDLE, &look.fill) } else { cx.resolve(&look.fill) };
        let square = look.outline(HandleShape::Square, space.view.to_screen(self.at), look.side);
        draw.fill(&square, fill);
        draw.stroke(&square, look.rim(), look.stroke);
    }

    /// One node for the handle, named Bend and valued by the bend.
    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let Some(bend) = cx.value().copied() else { return };
        let words = cx.words::<WarpBendWords>();
        let node = access.node(HANDLE, Role::GRAPHICS_OBJECT);
        node.name = Name::Text(words.bend.as_str().to_owned());
        node.description = Some(format!("{bend:.1}"));
    }

    fn finish(self, cx: Cx<'_, Self>) -> WarpBendOutput {
        WarpBendOutput { bend: cx.edit_response() }
    }
}
