//! Step 9's scrub: a drag on the side label, the body or a part changes the value.

use super::erased::{ScrubSources, ValueSteps};
use crate::contract::cx::CxCore;
use crate::contract::{Component, Cx, Edit as _, ValueOf};
use crate::runtime::access::scope;
use crate::runtime::env::ScrubDrags;
use crate::runtime::focus::FocusRequest;
use crate::runtime::memory::sub;
use crate::runtime::pointer_hold::hold_pointer;
use craft_behavior::{Axis, CancelReason, Cursor, CursorIcon, CursorPriority, DragSegments, Gesture, GesturePhase, PressPhase, ValueDrag};

/// Which of a scrub's label and body sources the root's `ScrubDrags` leaves on, as `(label, field)`. A part's source
/// is the component's own and is never gated.
fn scrub_sources(core: &CxCore<'_>) -> (bool, bool) {
    match core.env.get::<ScrubDrags>() {
        ScrubDrags::FieldAndLabel => (true, true),
        ScrubDrags::LabelOnly | ScrubDrags::Handle => (true, false),
        _ => (false, false),
    }
}

/// Whether the press that carries a scrub is on one of its `parts`, as `press_of` prefers it.
pub(super) fn part_pressed(parts: &[(craft_behavior::PartRef, ValueDrag)], core: &CxCore<'_>) -> bool {
    parts.iter().any(|(part, _)| core.results.get(&(part.key, part.index)).is_some_and(|result| result.press.phase.is_press()))
}

/// The press that carries a scrub and the drag it scrubs by: a scrub part's, the side label's, or the field's own
/// while its text part leaves it the pointer.
pub(super) fn press_of(scrub: &ScrubSources<'_>, core: &CxCore<'_>) -> Option<(craft_behavior::PressState, ValueDrag)> {
    let (label_on, field_on) = scrub_sources(core);
    let pressed = |press: &craft_behavior::PressState| press.phase.is_press();
    let part = scrub.parts.iter().find_map(|(part, drag)| {
        let press = core.results.get(&(part.key, part.index)).map(|result| result.press)?;
        pressed(&press).then(|| (press, drag.clone()))
    });
    let label = || (scrub.by_label && label_on).then(|| side_label(core)).flatten().map(|(press, _)| press).filter(pressed);
    let field = || (scrub.on_field && field_on && !core.text_takes_pointer).then_some(core.press).filter(pressed);
    part.or_else(|| label().or_else(field).map(|press| (press, scrub.drag.clone())))
}

/// The press and hover of the side label a `by_label` scrub reads: the inside label's part when the control declared
/// one (`PartsCx::label_part`), else the label scope's label.
fn side_label(core: &CxCore<'_>) -> Option<(craft_behavior::PressState, bool)> {
    match core.results.get(&(crate::contract::InsideLabel::PART, None)) {
        Some(part) => Some((part.press, part.hovered)),
        None => scope::field_label(&core.ctx).map(|label| (label.press, label.hovered)),
    }
}

/// Whether a scrub starts in this pass: a drag starts on one of the scrub's sources as `press_of` reads them (a scrub
/// part, the side label of a `by_label` scrub the root's `ScrubDrags` leaves on, the body while the text leaves it the
/// pointer). A drag on another part that senses one (a presets chevron) starts no scrub, and neither does a press of an
/// earlier edit target.
pub(crate) fn scrub_drag_started(scrub: Option<&ScrubSources<'_>>, core: &CxCore<'_>) -> bool {
    scrub
        .and_then(|scrub| press_of(scrub, core))
        .is_some_and(|(press, _)| matches!(press.phase, craft_behavior::PressPhase::DragStart { .. }) && !scrub_press_blocked(core, press))
}

/// Whether a press on the handle of a stepped drag went down in this pass, or its drag starts in it: the typed draft
/// applies then, so the drag counts from the typed value. A drag starts in a later pass than its press goes down.
pub(crate) fn handle_pressed(scrub: Option<&ScrubSources<'_>>, core: &CxCore<'_>) -> bool {
    scrub.and_then(|scrub| press_of(scrub, core)).is_some_and(|(press, drag)| {
        drag.is_stepped() && matches!(press.phase, PressPhase::Down { .. } | PressPhase::DragStart { .. }) && !scrub_press_blocked(core, press)
    })
}

/// The value a label scrub started from.
#[derive(Clone, Default)]
struct ScrubStart(f64);

/// The text part's restore point was set aside for a label scrub (`Cx::focus_from_label_scrub`) and the scrub's end has
/// not given it back yet. It outlives the scrub's gesture, which a host's value change can end before the press does.
#[derive(Clone, Default)]
struct ScrubTextMarked(bool);

impl<C: Component> Cx<'_, C> {
    /// The press the side label carries. `None` when the label does not scrub or its press belongs to an earlier edit
    /// target.
    fn label_press(&self) -> Option<craft_behavior::PressState> {
        let (press, _) = side_label(self.core).filter(|_| scrub_sources(self.core).0)?;
        (!scrub_press_blocked(self.core, press)).then_some(press)
    }

    /// The press of a running or just ended scrub that the side label carries. `None` when the label does not scrub or
    /// its press belongs to an earlier edit target.
    fn label_scrub_press(&self) -> Option<craft_behavior::PressState> {
        self.label_press().filter(|_| self.gesture().is_some())
    }

    /// Whether a drag on the side label is scrubbing the value of a component that takes the focus with it
    /// (`focus_from_label_scrub`): a press that carries the gesture as the component's own do (`CxCore::press_held`).
    /// A label drag of a component that does not call it is no held press, so its wheel runs stay as they were.
    pub(crate) fn label_scrub_held(&self) -> bool {
        self.core.memory.recall::<ScrubTextMarked>(sub(self.core.id, "scrub_text_marked")).0
            && matches!(self.gesture(), Some(GesturePhase::Begin | GesturePhase::Update))
            && self.label_scrub_press().is_some_and(|press| press.phase.is_drag())
    }

    /// Focuses the component with a drag on its side label, as an options bar's field does: the drag's start takes the
    /// focus, so the wheel and the keys reach the field from then on, and its end leaves the whole text selected and
    /// the dragged value the one an Escape keeps. The end of the press gives the text's restore point back also when
    /// the scrub's gesture ended before it (a host's value change cancelled it) or the root turned the label's scrub
    /// off meanwhile. Called from `update` in every pass; a pass without the start or the end of a label press changes
    /// nothing.
    pub fn focus_from_label_scrub(&mut self) {
        let marked = sub(self.core.id, "scrub_text_marked");
        // The end of the label's press is read whatever the root's `ScrubDrags` leaves on now: a host that turns the
        // label's scrub off during the drag does not take the end from the text's restore point.
        let ended = side_label(self.core)
            .is_some_and(|(press, _)| matches!(press.phase, craft_behavior::PressPhase::Release { .. } | craft_behavior::PressPhase::Cancel { .. }));
        match (self.label_press().map(|press| press.phase), self.gesture()) {
            (Some(craft_behavior::PressPhase::DragStart { .. }), Some(GesturePhase::Begin | GesturePhase::Update)) => {
                self.request_focus(FocusRequest::Take);
                crate::contract::text::scrub_sets_escape_value(self.core, true);
                self.core.memory.shown::<ScrubTextMarked>(marked).0 = true;
                self.select_all_text();
            }
            (_, gesture) if ended && self.core.memory.recall::<ScrubTextMarked>(marked).0 => {
                crate::contract::text::scrub_sets_escape_value(self.core, false);
                self.core.memory.shown::<ScrubTextMarked>(marked).0 = false;
                // A field a cancelled drag left (Escape) keeps no selection to make.
                if matches!(gesture, Some(GesturePhase::Commit | GesturePhase::Cancel))
                    || crate::runtime::focus::is_focused(&self.core.ctx, self.core.id)
                {
                    self.select_all_text();
                }
            }
            _ => {}
        }
    }

    /// Goes on with a drag on the side label from `at`, the number a wheel notch gave during it, so the notch adds to
    /// the drag instead of being lost to its next move or its release. Without a running label drag it does nothing.
    pub fn rebase_label_scrub(&mut self, at: f64) {
        if !self.label_scrub_held() {
            return;
        }
        let core = &mut *self.core;
        core.memory.shown::<ScrubStart>(sub(core.id, "scrub_start")).0 = at;
        core.memory.shown::<ScrubSegments>(sub(core.id, "scrub_segments")).0.rebase(at);
    }
}

/// Presses from the previous edit target that cannot start or continue a scrub.
#[derive(Clone, Default)]
struct ScrubBlocked(Vec<PressKey>);

/// The starts of presses as this field first observed them, before any coordinate remapping.
#[derive(Clone, Default)]
struct ScrubSeen(Vec<PressKey>);

/// Non-scrub parts keep press history only through the held press and its release.
#[derive(Clone, Default)]
struct PartPresses {
    seen: ScrubSeen,
    blocked: Vec<PressKey>,
}

type PressKey = craft_behavior::PressStart;

impl ScrubSeen {
    /// Keeps a hidden source's held press until its button is released or another press replaces it.
    fn retain_hidden(
        &mut self,
        previous: &Self,
        buttons: craft_behavior::Buttons,
        release: Option<craft_behavior::PointerButton>,
        press: Option<PressKey>,
    ) {
        let mut retained = craft_behavior::Buttons::default();
        for key in previous.0.iter().rev() {
            if buttons.contains(craft_behavior::Buttons::of(key.button))
                && release != Some(key.button)
                && press.is_none_or(|press| press.button != key.button)
                && !retained.contains(craft_behavior::Buttons::of(key.button))
                && !self.0.contains(key)
            {
                self.0.push(*key);
                retained |= craft_behavior::Buttons::of(key.button);
            }
        }
    }
}

/// Whether this press belongs to an earlier edit target, including after coordinate remapping.
pub fn scrub_press_blocked(core: &CxCore<'_>, press: craft_behavior::PressState) -> bool {
    // Idle and hover have no press key. Avoid reading the component's press history on every idle pass.
    if !press.phase.is_press() {
        return false;
    }
    if let Some(parts) = core.memory.recall_press::<PartPresses>(sub(core.id, "part_presses"))
        && press_key(&parts.seen, press).is_some_and(|key| parts.blocked.contains(&key))
    {
        return true;
    }
    let seen = core.memory.recall::<ScrubSeen>(sub(core.id, "scrub_seen"));
    press_start_blocked(core, press_key(&seen, press))
}

/// Whether a sensed or text press started on an earlier edit target.
pub(crate) fn press_start_blocked(core: &CxCore<'_>, press: Option<craft_behavior::PressStart>) -> bool {
    let blocked = core.memory.recall::<ScrubBlocked>(sub(core.id, "scrub_blocked"));
    press.is_some_and(|key| blocked.0.contains(&key))
}

/// A pointer click belongs to an earlier target if its root, text widget or clicking part carries an old press.
pub(crate) fn click_blocked(core: &CxCore<'_>) -> bool {
    scrub_press_blocked(core, core.press)
        || crate::contract::text::press_blocked(core)
        || core.results.values().any(|result| result.press.phase.is_click() && scrub_press_blocked(core, result.press))
}

/// Keeps the first observed start through a held press's coordinate remapping. A new Down uses its own origin,
/// distinguishing presses whose time and click count match after a distant press resets the click run in one batch.
fn press_key(seen: &ScrubSeen, press: craft_behavior::PressState) -> Option<PressKey> {
    let start = press.phase.start()?;
    if matches!(press.phase, craft_behavior::PressPhase::Down { .. }) {
        return Some(start);
    }
    Some(seen.0.iter().find(|key| key.button == start.button && key.time == start.time && key.clicks == start.clicks).copied().unwrap_or(start))
}

/// The modifier segments of the running label scrub: Shift or Alt pressed mid-scrub scales only the travel after it.
#[derive(Clone, Default)]
struct ScrubSegments(DragSegments);

/// The value the segments of a stepped drag's press within slop began at.
#[derive(Clone, Default)]
struct HeldStart(f64);

/// Drops the segments of a stepped drag that began at another value than `start`: the value changed under the press, and
/// the drag counts its whole travel from the value it finds.
fn drop_stale_segments(core: &mut CxCore<'_>, start: f64) {
    let id = core.id;
    let held = &mut core.memory.shown::<HeldStart>(sub(id, "scrub_held_start")).0;
    if std::mem::replace(held, start) != start {
        *core.memory.shown::<ScrubSegments>(sub(id, "scrub_segments")) = ScrubSegments::default();
    }
}

/// Clears the segments of an ended press so a new press that skips `Down` starts fresh.
fn clear_ended_scrub_segments(core: &mut CxCore<'_>, phase: PressPhase) {
    if matches!(phase, PressPhase::Release { .. } | PressPhase::Cancel { .. }) {
        *core.memory.shown::<ScrubSegments>(sub(core.id, "scrub_segments")) = ScrubSegments::default();
    }
}

/// Step 9, before the component: a drag on a source of the component's `Component::scrub` (its side label, its body,
/// a part) scrubs its value. A label scrub registers the control with its label scope so the label senses the drag
/// from the next pass on.
pub(crate) fn scrub_by_label<C: Component>(comp: &mut C, cx: &mut Cx<'_, C>) {
    scrub_by_label_in(&mut cx.steps(comp));
}

/// Blocks a carried press after sensing, leaving a fresh press and keyboard typing available.
pub(crate) fn block_edit_target_scrub<C: Component>(_comp: &mut C, cx: &mut Cx<'_, C>) {
    block_held_scrub(cx.core);
    let slot = crate::contract::cx::gesture_key(cx.core.id);
    cx.core.memory.shown::<Gesture<ValueOf<C>>>(slot).dead = false;
}

/// Blocks the currently carried pointer scrub while leaving keyboard edits available.
pub(crate) fn block_held_scrub(core: &mut CxCore<'_>) {
    crate::contract::text::block_edit_target_press(core);
    let part_id = sub(core.id, "part_presses");
    if let Some(mut parts) = core.memory.recall_press::<PartPresses>(part_id) {
        parts.blocked = parts.seen.0.clone();
        *core.memory.press::<PartPresses>(part_id) = Some(parts);
    }
    let presses = [Some(core.press), side_label(core).map(|(press, _)| press)];
    let parts = core.results.values().map(|result| Some(result.press));
    let seen = core.memory.recall::<ScrubSeen>(sub(core.id, "scrub_seen"));
    // A press delivered in an earlier pass belongs to the old target, including across a discarded pass.
    let buttons = crate::runtime::pointer::frame_raw(&core.ctx).buttons;
    let carried: Vec<_> = presses
        .into_iter()
        .chain(parts)
        .flatten()
        .filter_map(|press| press_key(&seen, press))
        .filter(|key| seen.0.contains(key))
        // A hidden source cannot report its press in this pass, but its held button still carries it.
        .chain(seen.0.iter().copied().filter(|key| buttons.contains(craft_behavior::Buttons::of(key.button))))
        .collect();
    let blocked_id = sub(core.id, "scrub_blocked");
    if !carried.is_empty() || !core.memory.recall::<ScrubBlocked>(blocked_id).0.is_empty() {
        core.memory.shown::<ScrubBlocked>(blocked_id).0 = carried;
    }
}

/// Tracks sensed parts without allocating a scrub slot or keeping an idle press slot.
fn track_part_presses(core: &mut CxCore<'_>) {
    let id = sub(core.id, "part_presses");
    let previous = core.memory.recall_press::<PartPresses>(id);
    if previous.is_none() && !core.results.values().any(|result| result.press.phase.button_down() || result.press.phase.is_click()) {
        return;
    }
    let mut parts = previous.clone().unwrap_or_default();
    let seen = parts.seen.clone();
    parts.seen = ScrubSeen::default();
    for press in core.results.values().map(|result| result.press) {
        if let Some(key) = press_key(&seen, press)
            && (press.phase.button_down() || previous.as_ref().is_some_and(|parts| parts.seen.0.contains(&key)))
            && !parts.seen.0.contains(&key)
        {
            parts.seen.0.push(key);
        }
    }
    if let Some(previous) = &previous {
        crate::runtime::pointer::with_pass_raw(&core.ctx, |pointer| {
            if let Some(frame) = &pointer.frame {
                parts.seen.retain_hidden(&previous.seen, frame.buttons, frame.release, frame.press);
            }
        });
    }
    parts.blocked.retain(|key| parts.seen.0.contains(key));
    if !parts.seen.0.is_empty() || previous.is_some() {
        *core.memory.press::<PartPresses>(id) = (!parts.seen.0.is_empty()).then_some(parts);
    }
}

/// [`scrub_by_label`] apart from the component type. It reads the component's scrub twice, once for its sources and
/// its numbers and once for the press (`ValueSteps::scrub_press`).
fn scrub_by_label_in(v: &mut dyn ValueSteps<'_>) {
    let has_scrub = v.read_scrub();
    let core = v.core();
    if !has_scrub || core.memory.recall_press::<PartPresses>(sub(core.id, "part_presses")).is_some() {
        track_part_presses(core);
    }
    let seen_id = sub(core.id, "scrub_seen");
    let blocked_id = sub(core.id, "scrub_blocked");
    if !has_scrub && core.memory.recall::<ScrubSeen>(seen_id).0.is_empty() && core.memory.recall::<ScrubBlocked>(blocked_id).0.is_empty() {
        return;
    }
    let previous = core.memory.recall::<ScrubSeen>(seen_id);
    let mut seen = ScrubSeen::default();
    for key in [Some(core.press), side_label(core).map(|(press, _)| press)]
        .into_iter()
        .flatten()
        .chain(core.results.values().map(|result| result.press))
        .filter_map(|press| press_key(&previous, press))
    {
        if !seen.0.contains(&key) {
            seen.0.push(key);
        }
    }
    crate::runtime::pointer::with_pass_raw(&core.ctx, |pointer| {
        if let Some(frame) = &pointer.frame {
            seen.retain_hidden(&previous, frame.buttons, frame.release, frame.press);
        }
    });
    if !seen.0.is_empty() || !previous.0.is_empty() {
        *core.memory.shown::<ScrubSeen>(seen_id) = seen.clone();
    }
    let mut blocked = core.memory.recall::<ScrubBlocked>(blocked_id);
    // Retain each old press while its button is held, even if its part disappears, and through its release phase.
    if !blocked.0.is_empty() {
        let buttons = crate::runtime::pointer::frame_raw(&core.ctx).buttons;
        blocked.0.retain(|key| {
            buttons.contains(craft_behavior::Buttons::of(key.button))
                || Some(*key) == press_key(&seen, core.press)
                || side_label(core).is_some_and(|(press, _)| Some(*key) == press_key(&seen, press))
                || core.results.values().any(|result| Some(*key) == press_key(&seen, result.press))
                || crate::contract::text::click_press(core) == Some(*key)
        });
        *core.memory.shown::<ScrubBlocked>(blocked_id) = blocked;
    }
    if !has_scrub {
        return;
    }
    let running = v.gesture().is_some_and(|phase| matches!(phase, GesturePhase::Begin | GesturePhase::Update));
    if v.core_ref().resolved.read_only || !v.core_ref().resolved.enabled {
        if running {
            v.cancel(CancelReason::Dismissed);
        }
        return;
    }
    let single = v.is_single();
    let Some((scrub, core)) = v.kept_scrub() else { return };
    let (label_on, field_on) = scrub_sources(core);
    let by_label = scrub.by_label && label_on;
    if by_label && scope::field_label(&core.ctx).is_some() {
        scope::register_scrub(&core.ctx);
    }
    let label = by_label.then(|| side_label(core)).flatten();
    // Match press_of: a part can scrub along a different axis from the field and its label.
    let part_drag = scrub.parts.iter().find_map(|(part, drag)| core.results.get(&(part.key, part.index))?.hovered.then_some(drag));
    let field_hovered = scrub.on_field && field_on && !core.text_takes_pointer && core.response.hovered();
    let label_hovered = label.is_some_and(|(_, hovered)| hovered);
    // A mixed value has no number for steps to count from, so a stepped drag leaves it alone.
    let takes = |drag: &ValueDrag| single || !drag.is_stepped();
    if let Some(drag) = part_drag.or((field_hovered || label_hovered).then_some(scrub.drag)).filter(|drag| takes(drag)) {
        let icon = match drag.travel_axis() {
            _ if drag.is_stepped() => CursorIcon::Grab,
            Axis::Y => CursorIcon::ResizeVertical,
            _ => CursorIcon::ResizeHorizontal,
        };
        crate::runtime::cursor::request(&core.ctx, Cursor::System(icon), CursorPriority::Part);
    }
    let press = v.scrub_press();
    let core = v.core();
    let Some((press, drag)) = press else { return };
    if scrub_press_blocked(core, press) {
        return;
    }
    if v.gesture_dead() {
        clear_ended_scrub_segments(v.core(), press.phase);
        return;
    }
    let stepped = drag.is_stepped();
    // A stepped drag that a host's change or a mixed value stopped stays stopped until the next press.
    if stepped && !running && (!single || matches!(press.phase, PressPhase::Drag { .. })) {
        clear_ended_scrub_segments(v.core(), press.phase);
        return;
    }
    if stepped && press.phase.button_down() {
        crate::runtime::cursor::request(&v.core().ctx, Cursor::System(CursorIcon::Grabbing), CursorPriority::Drag);
    }
    let core = v.core();
    let start_id = sub(core.id, "scrub_start");
    let rtl = core.env.direction().is_rtl() && !core.resolved.ltr_axis;
    match press.phase {
        // A new press starts with no segments.
        PressPhase::Down { .. } => *core.memory.shown::<ScrubSegments>(sub(core.id, "scrub_segments")) = ScrubSegments::default(),
        // Within slop: a modifier pressed or released before the drag starts scales only the travel made while it is
        // down (photocraft#19750).
        PressPhase::Held { .. } => {
            let start = v.scrub_start();
            let core = v.core();
            if stepped {
                drop_stale_segments(core, start);
            }
            drag.hold_segments(start, &press, rtl, &mut core.memory.shown::<ScrubSegments>(sub(core.id, "scrub_segments")).0);
        }
        PressPhase::DragStart { .. } => {
            let start = v.scrub_start();
            let core = v.core();
            if stepped {
                drop_stale_segments(core, start);
            }
            core.memory.shown::<ScrubStart>(start_id).0 = start;
            if drag.holds_pointer() {
                hold_pointer(&core.ctx);
            }
            // Seeded with the factors held within slop and the one held now, so a modifier pressed on the first `Drag`
            // pass leaves the travel so far at its factors rather than scaling it from the press.
            let held = core.memory.shown::<ScrubSegments>(sub(core.id, "scrub_segments")).0;
            let mut segments = drag.begin_held_segments(start, &press, rtl, held);
            // The move that crossed the slop is the scrub's first move: it lands in this pass.
            let first = drag.value_segmented(start, &press, rtl, &mut segments);
            *core.memory.shown::<ScrubSegments>(sub(core.id, "scrub_segments")) = ScrubSegments(segments);
            v.begin();
            if let Some(next) = first {
                v.scrub_to(start, next, stepped);
            }
        }
        PressPhase::Drag { .. } => {
            if drag.holds_pointer() {
                hold_pointer(&core.ctx);
            }
            let start = core.memory.shown::<ScrubStart>(start_id).0;
            let segments = &mut core.memory.shown::<ScrubSegments>(sub(core.id, "scrub_segments")).0;
            if let Some(next) = drag.value_segmented(start, &press, rtl, segments) {
                v.scrub_to(start, next, stepped);
            }
        }
        PressPhase::Release { .. } if running => {
            // A release reports where the pointer let go, which may lie past the last move the scrub saw.
            let core = v.core();
            let start = core.memory.shown::<ScrubStart>(start_id).0;
            let segments = &mut core.memory.shown::<ScrubSegments>(sub(core.id, "scrub_segments")).0;
            if let Some(next) = drag.value_segmented(start, &press, rtl, segments) {
                v.scrub_to(start, next, stepped);
            }
            v.commit();
        }
        PressPhase::Cancel { reason, .. } if running => v.cancel(reason.into()),
        _ => {}
    }
    clear_ended_scrub_segments(v.core(), press.phase);
}

/// The press count used by memory regression trials, without exposing the stored type.
#[cfg(feature = "testing")]
pub(crate) fn scrub_seen_presses(ctx: &egui::Context, id: egui::Id) -> usize {
    crate::runtime::memory::MemoryStage::peek::<ScrubSeen>(ctx, sub(id, "scrub_seen")).0.len()
}
