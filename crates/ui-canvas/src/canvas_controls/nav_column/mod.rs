//! `NavColumn`: a column of press-and-drag buttons beside the canvas, a canvas control.

#[cfg(feature = "suite")]
pub(crate) mod stories;
#[cfg(feature = "testing")]
pub(crate) mod tests;

use crate::buttons::{IconFace, icon_face};
use crate::contract::{Common, Component, Cx, MeasureCx, NoValue, Outcome, PaintUi, PartsCx, Pointer as _, Props as _, Remember as _, Role};
use crate::primitives::IconSpec;
use crate::runtime::env::Label;
use crate::style::{ComponentStyle, Flags, IconLook, StyleCx, SurfaceLook};
use craft_behavior::{
    CursorIcon, GesturePhase, HitLevel, HitPriority, IconId, Input, Insets, Metrics, PartKey, PointerButton, PressPhase, PressState, Sense,
};
use egui::{Rect, Response, Vec2};
use std::borrow::Cow;

/// The part of the whole column, padding and gaps included: it takes a press that lands between the buttons, so no
/// press on the column reaches the canvas's tool.
const COLUMN: PartKey = PartKey::new("column");

/// The part of one button: `BUTTON.at(index)`, the button's index in the column.
pub(crate) const BUTTON: PartKey = PartKey::new("button");

/// Why the column has no focus stop. This departs from the keyboard rule on purpose: the column has no keyboard path
/// of its own because each button's drag repeats what the view's own pointer, wheel and commands already do from the
/// keyboard.
const POINTER_ONLY: &str = "the view's own pointer, wheel and commands move it as a button's drag does";

/// The press slot of a drag on a button: the dragged button's index, so it paints with the on look.
#[derive(Clone, Copy, Default)]
struct DraggedButton(usize);

/// One button of a [`NavColumn`]: an icon and the name it carries.
#[derive(Clone, Debug)]
pub struct NavColumnButton {
    icon: IconId,
    label: Label,
}

impl NavColumnButton {
    /// A button showing `icon`, named `label`.
    pub fn new(icon: IconId, label: impl Into<Label>) -> Self {
        NavColumnButton { icon, label: label.into() }
    }
}

/// A drag on one button of a [`NavColumn`] in a pass.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct NavDrag {
    /// The index of the pressed button.
    pub button: usize,
    /// `Begin` where the press passes slop, `Update` with the pass delta, `Commit` at the release, `Cancel` on Escape,
    /// blur, or the dragged button leaving the column's buttons.
    pub phase: GesturePhase,
    /// How far the pointer moved in this pass, in screen points; a `Begin` carries the movement since the press.
    pub delta: Vec2,
}

/// What a navigation column reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct NavColumnOutput {
    /// The column's response.
    pub response: Response,
    /// The drag on a button in this pass; `None` while no button is pressed.
    pub drag: Option<NavDrag>,
}

impl Outcome for NavColumnOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The style of a navigation column: the icon-button face for each button, stacked with the stack gap inside the
/// control padding.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct NavColumnStyle {
    /// The column's padding and the gap between its buttons.
    #[style(metrics)]
    pub metrics: Metrics,
    /// A button's plate: the icon-button face's surface, whose on look is the pressed button's accent plate.
    pub surface: SurfaceLook,
    /// A button's side: the icon-button face's square.
    pub button: f32,
    /// A button's glyph: the icon-button face's, in the on look's ink while pressed.
    pub glyph: IconLook,
}

/// A token-sized column of press-and-drag buttons: Begin past slop with the movement since the press, Update with the
/// pass delta, Commit at the release, and Cancel on Escape, blur or the dragged button leaving the list. The dragged
/// button paints the accent plate; its node reports no checked or pressed state, as a drag is no value. The buttons
/// are a `Cow` because the furniture builds translated buttons each pass and hands the column to `Placed`, which boxes
/// its child: a borrow of a local would not outlive it, so the host passes an owned `Vec`. The output comes back
/// through `Placed::with_output`.
///
/// - Only the primary button drags a button; a secondary or middle press on the column does nothing, and reaches no
///   tool either.
/// - A press that never passes the drag slop reports nothing: a click with no drag changes nothing.
/// - Each pass reports only what its own input did: a held button with no movement reports no `Update`.
/// - The column has no keyboard path and no focus stop, a deliberate departure from the keyboard rule: each
///   button's drag repeats what the view's own pointer, wheel and commands already do from the keyboard.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(canvas_control, content_painter)]
pub struct NavColumn<'a> {
    #[common]
    common: Common,
    buttons: Cow<'a, [NavColumnButton]>,
    /// What this pass's input did to a button, for the output.
    drag: Option<NavDrag>,
    /// The index of the button a drag holds, from the press slot, for the paint.
    dragged: Option<usize>,
}

impl<'a> NavColumn<'a> {
    /// A column named `label` of `buttons`, top to bottom.
    pub fn new(label: impl Into<Label>, buttons: impl Into<Cow<'a, [NavColumnButton]>>) -> Self {
        NavColumn { common: Common::new(), buttons: buttons.into(), drag: None, dragged: None }.label(label)
    }
}

/// The size of a column of `count` buttons of side `side`, `gap` apart, padding excluded.
fn column_size(count: usize, side: f32, gap: f32) -> Vec2 {
    if count == 0 {
        return Vec2::ZERO;
    }
    Vec2::new(side, count as f32 * side + (count - 1) as f32 * gap)
}

/// The side of each of `count` buttons in `content`: the face's square, shrunk so the column fits a smaller rect.
fn button_side(content: Rect, count: usize, style: &NavColumnStyle) -> f32 {
    let gaps = count.saturating_sub(1) as f32 * style.metrics.gap;
    let fits = (content.height() - gaps) / count.max(1) as f32;
    style.button.min(content.width()).min(fits).max(0.0)
}

/// The rect of the button at `index` in `content`: the buttons stack from the top, `side` square and `gap` apart,
/// centred across the column.
fn button_rect(content: Rect, side: f32, gap: f32, index: usize) -> Rect {
    let top = content.top() + index as f32 * (side + gap);
    Rect::from_min_size(egui::pos2(content.center().x - side / 2.0, top), Vec2::splat(side))
}

/// The phase this pass's press on a button reports, and the movement it carries. Only the primary button drags, as
/// the views' own drags do. `DragStart` begins with the movement since the press, so the slop the pointer crossed
/// before the drag began still moves the view, and `Drag` updates with the pass's own movement, so a pass with none
/// (a second pass of a frame, or a held still button) reports nothing. A press that ends on the button its drag
/// began on (`began`, the press slot's record of the `Begin`) commits or cancels, and one that never began reports
/// nothing. The slot decides, not `passed_slop`, which reads false on a `Release`.
fn drag_phase(press: &PressState, began: bool) -> Option<(GesturePhase, Vec2)> {
    match press.phase {
        PressPhase::DragStart { start, pos, .. } if start.button == PointerButton::Primary => Some((GesturePhase::Begin, pos - start.origin)),
        PressPhase::Drag { start, delta, .. } if start.button == PointerButton::Primary && delta != Vec2::ZERO => Some((GesturePhase::Update, delta)),
        PressPhase::Release { start, .. } if start.button == PointerButton::Primary && began => Some((GesturePhase::Commit, Vec2::ZERO)),
        PressPhase::Cancel { start, .. } if start.button == PointerButton::Primary && began => Some((GesturePhase::Cancel, Vec2::ZERO)),
        _ => None,
    }
}

impl Component for NavColumn<'_> {
    const ROLE: Role = Role::GROUP;
    const INPUT: Input = Input::Pointer;
    const STOPS: bool = false;
    const OVERLAYS: bool = false;
    type Style = NavColumnStyle;
    type Output = NavColumnOutput;

    fn style(cx: &StyleCx<'_>, _: NavColumnStyleKey) -> NavColumnStyle {
        let face: IconFace = icon_face(cx);
        let space = &cx.tokens.space;
        NavColumnStyle {
            metrics: Metrics::new().padding(Insets::uniform(space.pad.control)).gap(space.gap.stack),
            surface: face.surface,
            button: face.metrics.min_size.x.max(face.metrics.min_size.y),
            glyph: face.glyph,
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        column_size(self.buttons.len(), cx.style.button, cx.style.metrics.gap)
    }

    /// The column part under the buttons, then one drag part per button above it. Both rank at `Edge`, above the
    /// canvas tool's `Background` part, so a press anywhere on the column stays with it; the buttons rank above the
    /// column by their sub-rank, not by the order they are declared in. Both take secondary presses
    /// (`Sense::CONTEXT_CLICK`), which do nothing: a shape without it passes a secondary press to the canvas under it.
    /// A middle press stays with them by their drag.
    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        if self.buttons.is_empty() {
            return;
        }
        let style = cx.style;
        let content = cx.content_rect;
        cx.part(COLUMN, rect)
            .sense(Sense::CLICK | Sense::DRAG | Sense::CONTEXT_CLICK)
            .priority(HitPriority::new(HitLevel::Edge, 0))
            .pointer_only(POINTER_ONLY);
        let side = button_side(content, self.buttons.len(), style);
        for (index, button) in self.buttons.iter().enumerate() {
            let name = cx.env.resolve(&button.label);
            cx.part(BUTTON.at(index as u64), button_rect(content, side, style.metrics.gap, index))
                .sense(Sense::DRAG | Sense::CONTEXT_CLICK)
                .priority(HitPriority::new(HitLevel::Edge, 1))
                .cursor(CursorIcon::Grab)
                .drag_cursor(CursorIcon::Grabbing)
                .tooltip(name.clone())
                .node(Role::BUTTON, name.as_str())
                .pointer_only(POINTER_ONLY);
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        for index in 0..self.buttons.len() {
            let began = cx.press_slot::<DraggedButton>().is_some_and(|dragged| dragged.0 == index);
            let Some(result) = cx.part_if_declared(BUTTON.at(index as u64)) else { continue };
            if let Some((phase, delta)) = drag_phase(&result.press, began) {
                match phase {
                    GesturePhase::Begin => *cx.press_slot::<DraggedButton>() = Some(DraggedButton(index)),
                    GesturePhase::Commit | GesturePhase::Cancel => *cx.press_slot::<DraggedButton>() = None,
                    _ => {}
                }
                self.drag = Some(NavDrag { button: index, phase, delta });
            }
        }
        // A button whose drag runs left the list (the host rebuilt the column with fewer buttons): its part is gone, so
        // no press phase will end the drag; it ends here.
        let held = *cx.press_slot::<DraggedButton>();
        if let Some(DraggedButton(index)) = held.filter(|held| held.0 >= self.buttons.len()) {
            *cx.press_slot::<DraggedButton>() = None;
            self.drag = Some(NavDrag { button: index, phase: GesturePhase::Cancel, delta: Vec2::ZERO });
        }
        self.dragged = cx.press_slot::<DraggedButton>().map(|dragged| dragged.0);
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let style = cx.style;
        let draw = ui.draw();
        let side = button_side(cx.content_rect, self.buttons.len(), style);
        for (index, button) in self.buttons.iter().enumerate() {
            let part = BUTTON.at(index as u64);
            if cx.part_if_declared(part).is_none() {
                continue;
            }
            let mut state = cx.part_state(part);
            // The dragged button shows the on look, the accent plate, as a toggle button that is on. The look is the
            // paint's alone: a drag is no checked value, so the part declares no value flag for its node.
            if self.dragged == Some(index) {
                state.flags |= Flags::CHECKED;
                state.t.on = 1.0;
            }
            let rect = button_rect(cx.content_rect, side, style.metrics.gap, index);
            draw.surface_look(rect, &style.surface, &state);
            let glyph = Rect::from_center_size(rect.center(), Vec2::splat(style.glyph.side.min(side)));
            draw.icon(glyph, &IconSpec::from(button.icon.clone()).color(state.resolve(&style.glyph.color)));
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> NavColumnOutput {
        NavColumnOutput { response: cx.response.clone(), drag: self.drag }
    }
}
