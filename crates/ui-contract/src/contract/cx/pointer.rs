//! The `Pointer` trait: presses, hover, drags and cursors, on `CxCore` and `Cx`.

use super::context::{Activation, Cx, CxCore};
use crate::contract::{Component, Hover};
use crate::primitives::{PartResult, WheelSteps};
pub use crate::runtime::drag::DragEnd;
use crate::runtime::drag::{self, DragPreview, DropTarget, DropZone, Typed, WindowDropTarget};
use crate::runtime::egui::areas;
use crate::runtime::memory::sub;
use crate::runtime::{cursor, frame, pointer, wheel};
use craft_behavior::nav::{ValueAxes, ValueSteps, WheelRule, wheel_notches};
use craft_behavior::{
    Cursor, CursorPriority, MultiTap, PartKey, PartRef, PointerButton, PressCancel, PressPhase, PressStart, PressState, ScrollSpan, Sense, Wheel,
    WheelPhase, scroll,
};
use egui::{Id, Pos2, Vec2};
use std::any::{Any, TypeId};
use std::ops::Range;
use std::sync::Arc;

/// Pointer state and requests (chapter 8).
pub trait Pointer {
    /// The result of `part` this pass: idle for a part first registered this frame. A part `parts` did not
    /// declare is a debug panic.
    fn part(&self, part: impl Into<PartRef>) -> &PartResult;
    /// The result of `part` this pass, `None` when `parts` did not declare it: for parts that exist only under a
    /// condition. A part an open press is on reads that press until it ends, declared or not, so a drag whose part
    /// scrolls out of view or stops being declared still sees its release or cancel. A scroll bar's parts answer it
    /// too: the track `key`, the thumb `key.at(THUMB)` and, when the span resizes its ends, `key.at(THUMB_START)` and
    /// `key.at(THUMB_END)` (`PartsCx::scroll`).
    fn part_if_declared(&self, part: impl Into<PartRef>) -> Option<&PartResult>;
    /// Where the pointer is over `part` this pass, in the component's layer space; `None` when `part` is not hovered.
    /// The read marks the part as following the pointer (`pointer::follows_pointer`): a memoized view around the
    /// component runs on each move over the part, and the pointer-move gate runs a pass for it. A component that only
    /// asks whether the part is hovered reads `PartResult::hovered`.
    fn hover_pos(&self, part: impl Into<PartRef>) -> Option<Pos2>;
    /// Where the pointer is over whichever of the component's declared parts it is over this pass, as
    /// [`hover_pos`](Self::hover_pos) gives it for that part (which it marks as following the pointer); `None` when no
    /// part is hovered. For a component whose parts tile one surface that reports the pointer's place on it (a lane's
    /// time and level readout), whatever part the pointer is on.
    fn parts_hover_pos(&self) -> Option<Pos2>;
    /// The component's own press.
    fn press(&self) -> &PressState;
    /// The pointer is over the component's own shapes.
    fn hit(&self) -> bool;
    /// The pointer's stay over the component: over it, entered, left, and clicked while it has stayed over. A face
    /// (`PaintUi::face`) reads in `over` whether the pointer is over its part, and nothing else.
    fn hover(&self) -> Hover;
    /// Set only when the component's own shapes won the press and it was released as a click, or
    /// `Intent::Activate` was routed to it.
    fn activation(&self) -> Option<Activation>;
    /// For an arena root, the member activated this pass.
    fn activated_member(&self) -> Option<Id>;
    /// This pass's wheel share, once, with the pointer it came at (`Wheel::at`) in this component's egui layer space (8.3).
    /// `None` for the notches left in a wheel gesture whose run Escape canceled or whose edit target switched; that
    /// gesture's `End` or `Cancel` share still comes, with no scroll, zoom or rotation.
    fn take_wheel(&mut self) -> Option<Wheel>;
    /// [`take_wheel`](Self::take_wheel) for a value control that steps once per notch: part notches carry across the
    /// shares of a gesture ([`WheelCarry`](craft_behavior::nav::WheelCarry)), so the share comes with `lines` set to the
    /// whole notches it completes, and without scroll when it completes none. Point and page scroll count in the
    /// control's notch. The notches of gestures that end and begin in one pass come in a share each, one per pass, when
    /// they go different ways or have different modifiers.
    fn take_value_wheel(&mut self) -> Option<Wheel>;
    /// This pass's tap, once, when it lies in this component's rect and this component (an arena root with its members)
    /// wins a press there.
    fn take_multi_tap(&mut self) -> Option<MultiTap>;
    /// Marks the wheel gesture this component owns, while it runs, as moved (its view changed): later shares of the
    /// gesture report `Wheel::moved`.
    fn mark_wheel_moved(&mut self);
    /// Feeds `pan`, the line pan this pass gave, to this component's wheel ease and returns the eased step for this
    /// pass. `Vec2::ZERO` on a pass with no line pan lets owed motion keep paying.
    fn ease_wheel(&mut self, pan: Vec2) -> Vec2;
    /// Drops this component's wheel ease and the motion it owes.
    fn stop_wheel_ease(&mut self);
    /// Requests `cursor` at `priority`; the highest priority of the pass wins.
    fn cursor(&mut self, cursor: impl Into<Cursor>, priority: CursorPriority);
    /// Ends every captured press of this viewport.
    fn cancel_press(&mut self, reason: PressCancel);
    /// Starts the drag session with `payload`; the context holds one session at a time, and a running one stays.
    fn start_drag<P: Clone + Send + Sync + 'static>(&mut self, payload: P, preview: DragPreview);
    /// Starts the drag session with `payload`, which also carries the payloads `also`, one per type: targets of any of
    /// these types see the one drag.
    fn start_drag_also<P: Clone + Send + Sync + 'static>(
        &mut self,
        payload: P,
        also: Vec<Arc<dyn std::any::Any + Send + Sync>>,
        preview: DragPreview,
    );
    /// The active drag payload of type `P` and the pointer position in this component's egui layer space (8.3), from any
    /// viewport.
    fn dragging<P: Send + Sync + 'static>(&self) -> Option<(Arc<P>, Pos2)>;
    /// Registers `target` over this component's rect for this pass, in `update`. Returns the drop released over it this
    /// pass, when it was the topmost accepting target under the pointer last pass and accepts now.
    fn drop_target<P: Send + Sync + 'static, T: DropTarget<P>>(&mut self, target: &T) -> Option<T::Drop>;
    /// Registers `target` over the whole window of the running viewport for this pass, in `update`; a target over a
    /// component beats it wherever that accepts. By default the payload is read without a pointer position; a target
    /// that requires one waits for it so the target at that position can take the drop.
    fn window_drop_target<P: Send + Sync + 'static, T: WindowDropTarget<P>>(&mut self, target: &T) -> Option<T::Drop>;
    /// How the drag of this component's payload ended, in the pass the release is reported: the operation (`None` when no
    /// target took the drop), the release point in this component's layer space and the payload. The end of the last
    /// drag is still reported in the frame after it, even when a new drag started in that frame. Returns `None` when
    /// there is no reported end or when the drag was canceled.
    fn drag_ended<P: Clone + Send + Sync + 'static>(&self) -> Option<DragEnd<P>>;
    /// The visible range the scroll part `key` moved to this pass (thumb or end drag, page press, or an AccessKit click
    /// on the track, which pages toward the track's centre).
    fn scroll_moved(&self, key: PartKey) -> Option<Range<f64>>;
}

impl Pointer for CxCore<'_> {
    /// Step 12 leaves the report, and `paint_face` gives a face its part's. A run that stopped before step 12 (a sizing
    /// pass) reports no stay, so its output never repeats an `entered` or `left` the real pass reported.
    fn hover(&self) -> Hover {
        if self.stated || self.face_mode { self.hover_report } else { Hover::default() }
    }

    fn part(&self, part: impl Into<PartRef>) -> &PartResult {
        let part = part.into();
        match self.results.get(&(part.key, part.index)) {
            Some(result) => result,
            None => {
                // A run that stopped before step 7 has no parts: its core is blank, so every part reads idle.
                debug_assert!(
                    self.face_mode || !self.parted || crate::runtime::measure::active(&self.ctx) || self.results.is_empty() && self.stated,
                    "`parts` did not declare the part {part:?}"
                );
                &PartResult::IDLE
            }
        }
    }

    fn part_if_declared(&self, part: impl Into<PartRef>) -> Option<&PartResult> {
        let part = part.into();
        self.results.get(&(part.key, part.index))
    }

    fn hover_pos(&self, part: impl Into<PartRef>) -> Option<Pos2> {
        let result = self.part_if_declared(part)?;
        let at = result.hover_pos?;
        pointer::follows_part(&self.ctx, self.response.layer_id, result.rect);
        Some(at)
    }

    fn parts_hover_pos(&self) -> Option<Pos2> {
        // The pointer hovers one part of a component at most: the one that won its hit.
        let result = self.results.values().find(|result| result.hover_pos.is_some())?;
        pointer::follows_part(&self.ctx, self.response.layer_id, result.rect);
        result.hover_pos
    }

    fn press(&self) -> &PressState {
        &self.press
    }

    fn hit(&self) -> bool {
        self.response.hovered()
    }

    fn activation(&self) -> Option<Activation> {
        self.activation
    }

    fn activated_member(&self) -> Option<Id> {
        self.activated_member
    }

    fn take_wheel(&mut self) -> Option<Wheel> {
        let mut wheel = wheel::take(&self.ctx, self.id)?;
        if let Some(map) = areas::layer_map(&self.ctx, self.response.layer_id) {
            wheel.at = wheel.at.map(|at| map.to_layer(at));
            wheel.touch_center = wheel.touch_center.map(|center| map.to_layer(center));
        }
        if !self.wheel_blocked() {
            return Some(wheel);
        }
        // The notches of a blocked gesture are taken and dropped, so they neither step the component nor scroll what
        // holds it. The share that ends the gesture still comes, for a component that counts gestures, without the
        // motion the runtime gathered into it.
        if !matches!(wheel.phase, WheelPhase::End | WheelPhase::Cancel) {
            return None;
        }
        wheel.gathered -= wheel.scroll;
        wheel.zoom_gathered -= wheel.zoom_lines;
        wheel.scroll = Vec2::ZERO;
        wheel.lines = Vec2::ZERO;
        wheel.zoom = 1.0;
        wheel.zoom_lines = Vec2::ZERO;
        wheel.touch_zoom = 1.0;
        wheel.rotation = 0.0;
        wheel.touch_rotation = 0.0;
        wheel.touch_pan = Vec2::ZERO;
        Some(wheel)
    }

    fn take_value_wheel(&mut self) -> Option<Wheel> {
        let wheel = self.take_wheel()?;
        Some(wheel::carry(&self.ctx, self.id, wheel))
    }

    fn take_multi_tap(&mut self) -> Option<MultiTap> {
        let map = areas::layer_map(&self.ctx, self.response.layer_id);
        let to_layer = |at: Pos2| map.as_ref().map_or(at, |map| map.to_layer(at));
        let rect = self.response.rect;
        let tap = pointer::take_multi_tap(&self.ctx, self.id, |at| rect.contains(to_layer(at)))?;
        Some(MultiTap::new(tap.fingers, to_layer(tap.at)))
    }

    fn mark_wheel_moved(&mut self) {
        wheel::mark_moved(&self.ctx, self.id);
    }

    fn ease_wheel(&mut self, pan: Vec2) -> Vec2 {
        wheel::ease(&self.ctx, self.id, pan)
    }

    fn stop_wheel_ease(&mut self) {
        wheel::stop_ease(&self.ctx, self.id);
    }

    fn cursor(&mut self, cursor: impl Into<Cursor>, priority: CursorPriority) {
        if self.cursor.as_ref().is_none_or(|(_, held)| priority > *held) {
            self.cursor = Some((cursor.into(), priority));
        }
    }

    fn cancel_press(&mut self, reason: PressCancel) {
        pointer::cancel_press(&self.ctx, reason);
        frame::note_cancelled_press(&self.ctx);
        self.press_cancel = Some(reason);
    }

    fn start_drag<P: Clone + Send + Sync + 'static>(&mut self, payload: P, preview: DragPreview) {
        drag::start(&self.ctx, self.id, &self.env, Arc::new(payload), Vec::new(), preview);
    }

    fn start_drag_also<P: Clone + Send + Sync + 'static>(
        &mut self,
        payload: P,
        also: Vec<Arc<dyn std::any::Any + Send + Sync>>,
        preview: DragPreview,
    ) {
        drag::start(&self.ctx, self.id, &self.env, Arc::new(payload), also, preview);
    }

    fn dragging<P: Send + Sync + 'static>(&self) -> Option<(Arc<P>, Pos2)> {
        let (payload, at) = self.dragging_of(TypeId::of::<P>())?;
        Some((payload.downcast::<P>().ok()?, at))
    }

    fn drop_target<P: Send + Sync + 'static, T: DropTarget<P>>(&mut self, target: &T) -> Option<T::Drop> {
        self.drop_target_of(TypeId::of::<P>(), &Typed::new(target))
    }

    fn window_drop_target<P: Send + Sync + 'static, T: WindowDropTarget<P>>(&mut self, target: &T) -> Option<T::Drop> {
        let ordinal = drag::take_ordinal(&self.ctx, self.id);
        let covered = drag::window_covered(&self.ctx);
        if target.requires_pointer() && !covered && self.dragging::<P>().is_none() {
            return None;
        }
        // A target under the pointer in another window has the drop of a drag that left this one.
        let payload = drag::active::<P>(&self.ctx)
            .filter(|_| !drag::moves_viewport(&self.ctx) && drag::held_elsewhere(&self.ctx).is_none() && drag::reaches_window(&self.ctx))?;
        let op = drag::current_operation(&self.ctx, craft_behavior::CopyKeys::Alt);
        let drop = target.accept(&payload, op)?;
        let reach = drag::TargetReach { window: true, under_modal: target.under_modal(), covered, refuses: false };
        let shown = drag::Marked { mark: target.mark(&drop), beside: None, place: None };
        drag::register(&self.ctx, (self.id, ordinal), self.response.layer_id, shown, op, self.env.shared_tokens(), reach);
        (!covered && drag::take_drop(&self.ctx, self.id, ordinal, op, TypeId::of::<P>())).then_some(drop)
    }

    fn drag_ended<P: Clone + Send + Sync + 'static>(&self) -> Option<DragEnd<P>> {
        let (op, at, payload, refused) = drag::ended::<P>(&self.ctx, self.id)?;
        let at = areas::layer_map(&self.ctx, self.response.layer_id).map_or(at, |map| map.to_layer(at));
        Some(DragEnd { op, at, payload, refused })
    }

    fn scroll_moved(&self, key: PartKey) -> Option<Range<f64>> {
        let moves = self.scroll_moves.iter().find(|moved| moved.key == key)?;
        moves.pressed.clone().or_else(|| moves.clicked.clone().filter(|_| self.intents.access_click(key.into())))
    }
}

impl CxCore<'_> {
    /// Whether this pass's wheel share, which stays in place, has motion that steps the value of a component that reads
    /// the wheel as `steps` says. A blocked gesture steps nothing.
    pub(crate) fn wheel_steps_value(&self, steps: WheelSteps) -> bool {
        let Some(share) = wheel::peek(&self.ctx, self.id) else { return false };
        let blocked = self.blocked_wheel_gesture();
        if blocked.is_some_and(|gesture| gesture == wheel::read_gesture(&self.ctx, self.id)) {
            return false;
        }
        match steps {
            WheelSteps::Notches => wheel::completes_notch(&self.ctx, self.id, share, blocked),
            WheelSteps::Bar { step } => {
                let steps = ValueSteps::new(0.0, 0.0, 0.0, step, step);
                wheel_notches(&steps, ValueAxes::Both, &share, false, WheelRule::Bar).is_some()
            }
            WheelSteps::Turns => {
                let mut share = share;
                if let Some(map) = areas::layer_map(&self.ctx, self.response.layer_id) {
                    share.at = share.at.map(|at| map.to_layer(at));
                }
                !self.field_wheel_turns(&share, WheelSteps::PAGE_LINES).is_empty()
            }
        }
    }

    /// For a field that took both scroll axes, the pass's ordered vertical turns
    /// in lines and whether each used Shift. A horizontal Shift turn counts too.
    /// A blocked, empty or off-field share contributes no changes.
    pub fn field_wheel_turns(&self, wheel: &Wheel, page_lines: f32) -> Vec<(f64, bool)> {
        if wheel.scroll == Vec2::ZERO || !wheel.at.is_some_and(|at| self.visible.contains(at)) {
            return Vec::new();
        }
        crate::runtime::egui::input::field_turns(&self.ctx, page_lines)
    }

    /// Whether the held press that opened the popup this component is in, dragged since, is over the component, enabled
    /// or not, and nothing covers it there (a submenu over its parent menu's rows).
    pub fn opening_drag_over(&self) -> bool {
        crate::runtime::overlay::opening_drag(&self.ctx) && crate::runtime::pointer::hovers_under_press(&self.ctx, self.id)
    }

    /// The active drag payload whose type is `payload` and the pointer in this component's egui layer space.
    pub(crate) fn dragging_of(&self, payload: TypeId) -> Option<(Arc<dyn Any + Send + Sync>, Pos2)> {
        let (payload, at) = drag::dragging_of(&self.ctx, payload)?;
        Some((payload, areas::layer_map(&self.ctx, self.response.layer_id).map_or(at, |map| map.to_layer(at))))
    }

    /// [`dragging_of`](Self::dragging_of) while another window of the app keeps the pointer from this one: only a drop target
    /// registers with it (`TargetReach::covered`), and nothing else shows or follows the drag.
    pub(crate) fn covered_drag_of(&self, payload: TypeId) -> Option<(Arc<dyn Any + Send + Sync>, Pos2)> {
        let (payload, at) = drag::covered_drag_of(&self.ctx, payload)?;
        Some((payload, areas::layer_map(&self.ctx, self.response.layer_id).map_or(at, |map| map.to_layer(at))))
    }

    /// `Pointer::drop_target` for the payload whose type is `payload_type`, chosen at run time: a collection takes the
    /// payload types its drop kinds name. The target lies over this component's visible shapes on its own layer.
    pub(crate) fn drop_target_of<T: DropTarget<dyn Any + Send + Sync>>(&mut self, payload_type: TypeId, target: &T) -> Option<T::Drop> {
        drag::target_of(&self.ctx, self.id, DropZone::new(self.response.layer_id, self.visible), self.env.shared_tokens(), payload_type, target)
    }
}

impl CxCore<'_> {
    /// How many presses in a row, the primary press that goes down on `part` in this pass included, went down on what
    /// it acts on (`pointer::presses_on`): 2 for the second press of a double click there, 0 in a pass with no such
    /// press. `None` is the component's own press. The component and the parts that show its value are one thing, as a
    /// double click on any of them resets the value; every other part, one that resets by itself too, is its own.
    pub(crate) fn presses_on(&self, part: Option<PartRef>) -> u32 {
        match self.phase_on(part) {
            Some(PressPhase::Down { start, .. }) => self.count_presses(self.pressed_object(part), start),
            _ => 0,
        }
    }

    /// The phase of the press on `part`, or with `None` on the component itself; `None` for a part that is not declared.
    fn phase_on(&self, part: Option<PartRef>) -> Option<PressPhase> {
        match part {
            Some(part) => self.part_if_declared(part).map(|result| result.press.phase),
            None => Some(self.press.phase),
        }
    }

    /// The part that a press on `part` acts on: the part itself, or `None`, the component, for a part that shows its value
    /// and has no reset of its own.
    fn pressed_object(&self, part: Option<PartRef>) -> Option<PartRef> {
        part.filter(|part| {
            let key = (part.key, part.index);
            !self.value_parts.contains(&key) || self.own_reset_parts.contains(&key)
        })
    }

    /// How many presses in a row went down on `object`, one of the component's parts or, with `None`, the component, the
    /// press `start` included.
    fn count_presses(&self, object: Option<PartRef>, start: PressStart) -> u32 {
        // Not the bare id: the component may ask about a target of its own under that one (a strip's empty room).
        pointer::presses_on(&self.ctx, sub(self.id, ("pressed", object)), start)
    }
}

impl<C: Component> Pointer for Cx<'_, C> {
    fn hover(&self) -> Hover {
        self.core.hover()
    }

    fn part(&self, part: impl Into<PartRef>) -> &PartResult {
        self.core.part(part)
    }

    fn part_if_declared(&self, part: impl Into<PartRef>) -> Option<&PartResult> {
        self.core.part_if_declared(part)
    }

    fn hover_pos(&self, part: impl Into<PartRef>) -> Option<Pos2> {
        self.core.hover_pos(part)
    }

    fn parts_hover_pos(&self) -> Option<Pos2> {
        self.core.parts_hover_pos()
    }

    fn press(&self) -> &PressState {
        self.core.press()
    }

    fn hit(&self) -> bool {
        self.core.hit()
    }

    fn activation(&self) -> Option<Activation> {
        self.core.activation()
    }

    fn activated_member(&self) -> Option<Id> {
        self.core.activated_member()
    }

    fn take_wheel(&mut self) -> Option<Wheel> {
        self.core.take_wheel()
    }

    fn take_value_wheel(&mut self) -> Option<Wheel> {
        self.core.take_value_wheel()
    }

    fn take_multi_tap(&mut self) -> Option<MultiTap> {
        self.core.take_multi_tap()
    }

    fn mark_wheel_moved(&mut self) {
        self.core.mark_wheel_moved();
    }

    fn ease_wheel(&mut self, pan: Vec2) -> Vec2 {
        self.core.ease_wheel(pan)
    }

    fn stop_wheel_ease(&mut self) {
        self.core.stop_wheel_ease();
    }

    fn cursor(&mut self, cursor: impl Into<Cursor>, priority: CursorPriority) {
        self.core.cursor(cursor, priority);
    }

    fn cancel_press(&mut self, reason: PressCancel) {
        self.core.cancel_press(reason);
    }

    fn start_drag<P: Clone + Send + Sync + 'static>(&mut self, payload: P, preview: DragPreview) {
        self.core.start_drag(payload, preview);
    }

    fn start_drag_also<P: Clone + Send + Sync + 'static>(
        &mut self,
        payload: P,
        also: Vec<Arc<dyn std::any::Any + Send + Sync>>,
        preview: DragPreview,
    ) {
        self.core.start_drag_also(payload, also, preview);
    }

    fn dragging<P: Send + Sync + 'static>(&self) -> Option<(Arc<P>, Pos2)> {
        self.core.dragging::<P>()
    }

    fn drop_target<P: Send + Sync + 'static, T: DropTarget<P>>(&mut self, target: &T) -> Option<T::Drop> {
        self.core.drop_target(target)
    }

    fn window_drop_target<P: Send + Sync + 'static, T: WindowDropTarget<P>>(&mut self, target: &T) -> Option<T::Drop> {
        self.core.window_drop_target(target)
    }

    fn drag_ended<P: Clone + Send + Sync + 'static>(&self) -> Option<DragEnd<P>> {
        self.core.drag_ended::<P>()
    }

    fn scroll_moved(&self, key: PartKey) -> Option<Range<f64>> {
        self.core.scroll_moved(key)
    }
}

impl<C: Component> Cx<'_, C> {
    /// Takes the AccessKit `SetValue` request on the node of `part`, a part that a drag moves too. It also takes the
    /// request and returns `None` if this pass does not declare the part, the component is read-only or disabled, or a
    /// press on the component or one of its parts is down or ended in this pass: a request never edits a part that is no
    /// longer shown, and never adds to the drag of another part.
    pub fn take_part_value(&mut self, part: impl Into<PartRef>) -> Option<f64> {
        let part = part.into();
        let value = self.core.intents.take_set_value_at(part)?;
        // With no press on the component, a part has a result only when `parts` declared it in this pass.
        let takes = !self.core.refuses_edits() && !self.core.press_busy() && self.core.part_if_declared(part).is_some();
        takes.then_some(value)
    }

    /// Takes the AccessKit `SetValue` request on the node of the scroll bar `key`, whose value is where the visible range
    /// of `span` starts past the start of its content, and gives the range it asks for, kept inside the content. `None`
    /// without a request, for the place the bar already shows, and where
    /// [`take_part_value`](Self::take_part_value) drops the request.
    /// The component must publish a numeric accessibility node that offers `SetValue` for the same part.
    pub fn take_scroll_value(&mut self, key: PartKey, span: &ScrollSpan) -> Option<Range<f64>> {
        let value = self.take_part_value(key)?;
        let offset = span.visible.start - span.content.start;
        let room = (span.content.end - span.content.start - (span.visible.end - span.visible.start)).max(0.0);
        if value == offset.clamp(0.0, room) {
            return None;
        }
        let range = scroll::shifted(span, value - offset);
        (range.start != span.visible.start).then_some(range)
    }

    /// How many presses in a row went down on the component, the primary press that goes down on its own shape in this
    /// pass included: 2 for the second press of a double click, 1 for a press that follows a click on something else. 0
    /// in a pass where no primary press goes down on the component's own shape, also when one goes down on a part: ask
    /// [`part_double_pressed`](Self::part_double_pressed) for a part. An earlier press on a part that shows the value
    /// counts. The component asks in every pass that it may get a press, so that the first press counts.
    #[doc(hidden)]
    pub fn press_count(&self) -> u32 {
        self.core.presses_on(None)
    }

    /// Whether the second press of a double click goes down on the component in this pass, the first one there too
    /// ([`press_count`](Self::press_count)).
    #[doc(hidden)]
    pub fn double_pressed(&self) -> bool {
        self.press_count() >= 2
    }

    /// Whether the second press of a double click goes down on `part` in this pass, the first one there too: a click on
    /// a control beside the part, or on one the click took away, is not the first. A part that shows the value counts
    /// with the component, as the double click that resets the value does. False for a part `parts` did not declare. The
    /// component asks in every pass that the part may get a press, so that the first press counts.
    #[doc(hidden)]
    pub fn part_double_pressed(&self, part: impl Into<PartRef>) -> bool {
        self.core.presses_on(Some(part.into())) >= 2
    }

    /// [`part_double_pressed`](Self::part_double_pressed) for a `part` that is one of several handles of `object`, the
    /// part that stands for what they all act on (a clip's body for its edges): the two presses may go down on any of
    /// its handles.
    #[doc(hidden)]
    pub fn part_double_pressed_as(&self, part: impl Into<PartRef>, object: impl Into<PartRef>) -> bool {
        match self.core.phase_on(Some(part.into())) {
            Some(PressPhase::Down { start, .. }) => self.core.count_presses(Some(object.into()), start) >= 2,
            _ => false,
        }
    }

    /// How many presses in a row went down on what `part` acts on, the primary press that `part` has in this pass
    /// included, in every phase of that press: a handler that acts at the release tells the second click of a double click
    /// there (2) from a first click that follows one on something else (1). 0 while no primary press is on the part. A part
    /// that shows the value counts with the component, as for [`part_double_pressed`](Self::part_double_pressed).
    #[doc(hidden)]
    pub fn part_presses(&self, part: impl Into<PartRef>) -> u32 {
        let part = Some(part.into());
        let start = self.core.phase_on(part).and_then(|phase| phase.start());
        start.map_or(0, |start| self.core.count_presses(self.core.pressed_object(part), start))
    }

    /// Whether the primary press that goes down on one of this component's parts in this pass (`press` reads
    /// `PressPhase::Down`) is the component's alone: no other component wins its click or its drag, and egui gives it
    /// to no widget of the app's own. A part under controls that others show asks this, as a press whose drag a control
    /// on top wins still gives the part its click. It resolves the press among last pass's shapes, so a later pass of the
    /// press may answer otherwise.
    #[doc(hidden)]
    pub fn press_is_own(&self, press: &PressState) -> bool {
        let Some(start) = press.phase.start().filter(|start| start.button == PointerButton::Primary) else { return false };
        let targets = pointer::pass_pointer(&self.ctx).press_targets;
        let under = pointer::under_at(&self.ctx, pointer::press_viewport_origin(&self.ctx, start), targets).press;
        [under.click, under.drag].into_iter().flatten().all(|(winner, _)| winner.owner == self.id)
            && ![targets.click, targets.drag].into_iter().flatten().any(|widget| pointer::foreign_target(&self.ctx, widget))
    }

    /// Whether another component's shape that hovers and takes no press lies on top where `press` went down: a disabled
    /// or loading control, a disabled segment, a label with a tooltip. Read in the pass that
    /// [`press_is_own`](Self::press_is_own) names. A layout container that only places children is no such shape.
    #[doc(hidden)]
    pub fn press_under_hover(&self, press: &PressState) -> bool {
        let Some(start) = press.phase.start() else { return false };
        let targets = pointer::pass_pointer(&self.ctx).press_targets;
        let top = pointer::under_at(&self.ctx, pointer::press_viewport_origin(&self.ctx, start), targets).hover_top;
        top.is_some_and(|(winner, _)| winner.owner != self.id && winner.sense.contains(Sense::HOVER))
    }

    /// The value a primary-button sweep sets on this toggle. Only the toggles of its group participate: those in the
    /// same layout, where a labeled row counts as the toggle it shows, or all those under a container with
    /// `ContainerProps::toggle_sweep`. A control that uses this must sense both clicks and drags.
    ///
    /// A drag that starts on this toggle sets it only once it is a sweep: the pointer has crossed another
    /// toggle of the group, or the button goes up over this one. A drag that does neither is a press released
    /// outside the control and leaves the value as it was.
    pub fn swept_toggle(&self, on: Option<bool>) -> Option<bool> {
        let group = self.pointer_group?;
        let (id, layer) = (self.id, self.response.layer_id);
        let rect = self.rect.expand(C::paint_outset(&self.env.shared_tokens()));
        crate::runtime::replay::note_swept_toggle(&self.ctx, crate::runtime::toggle_sweep::SweptToggle { id, group, layer, rect });
        let target = crate::runtime::toggle_sweep::ToggleTarget {
            id,
            layer,
            visible: self.visible,
            enabled: self.resolved.enabled && !self.resolved.read_only,
            press: self.press().phase,
        };
        crate::runtime::toggle_sweep::value(&self.ctx, target, group, on)
    }
}

/// The cursor requests of the hovered parts' declared cursors, in registration order.
pub(crate) fn declared_cursor(core: &CxCore<'_>) -> Option<Cursor> {
    core.part_cursors.first().cloned()
}

/// Writes the cursor a component asked for into the cursor service.
pub(crate) fn write_cursor(core: &CxCore<'_>) {
    if let Some((cursor, priority)) = core.cursor.clone() {
        cursor::request(&core.ctx, cursor, priority);
    } else if let Some(cursor) = declared_cursor(core) {
        cursor::request(&core.ctx, cursor, CursorPriority::Part);
    }
}
