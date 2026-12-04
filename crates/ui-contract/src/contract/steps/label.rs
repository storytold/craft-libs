//! Step 9's scrub: a drag on the side label, the body or a part changes the value.

use super::erased::{ScrubSources, ValueSteps};
use crate::contract::cx::CxCore;
use crate::contract::{Component, Cx, Edit as _, ValueOf};
use crate::runtime::access::scope;
use crate::runtime::env::ScrubDrags;
use crate::runtime::memory::sub;
use crate::runtime::windows::WindowHost;
use craft_behavior::{CancelReason, Cursor, CursorPriority, DragWarp, Gesture, GesturePhase, PaintedCursor, ValueDrag};
use egui::{Pos2, Vec2};

/// Which of a scrub's label and body sources the root's `ScrubDrags` leaves on, as `(label, field)`. A part's source
/// is the component's own and is never gated.
fn scrub_sources(core: &CxCore<'_>) -> (bool, bool) {
    match core.env.get::<ScrubDrags>() {
        ScrubDrags::FieldAndLabel => (true, true),
        ScrubDrags::LabelOnly => (true, false),
        _ => (false, false),
    }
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

/// The value a label scrub started from.
#[derive(Clone, Default)]
struct ScrubStart(f64);

/// The pointer warps of the running label scrub.
#[derive(Clone, Default)]
struct ScrubWarp(DragWarp);

/// The total warp of the running scrub. A scrub that warps moves the pointer to the other side of the window when
/// it reaches an edge, once the pointer from the last warp has shown up at its new place; a platform that cannot
/// warp leaves the drag as it is.
fn scrub_warp(core: &mut CxCore<'_>, drag: &ValueDrag, pos: Pos2) -> Vec2 {
    if !drag.warps() {
        return Vec2::ZERO;
    }
    let id = sub(core.id, "scrub_warp");
    let ctx = core.ctx.clone();
    let warp = &mut core.memory.shown::<ScrubWarp>(id).0;
    let shift = warp.shift(pos);
    if warp.pending() {
        return shift;
    }
    let Some(screen) = crate::runtime::pointer::frame_raw(&ctx).pos else { return shift };
    let hosts = WindowHost::of(&ctx);
    if let (Some(by), Some(desktop)) = (drag.warp_by(screen, ctx.content_rect()), hosts.desktop_pointer())
        && hosts.warp_pointer(desktop + by)
    {
        warp.sent(pos, by);
    }
    shift
}

/// Step 9, before the component: a drag on a source of the component's `Component::scrub` (its side label, its body,
/// a part) scrubs its value. A label scrub registers the control with its label scope so the label senses the drag
/// from the next pass on.
pub(crate) fn scrub_by_label<C: Component>(comp: &mut C, cx: &mut Cx<'_, C>) {
    scrub_by_label_in(&mut cx.steps(comp));
}

/// Cancels the old edit target's gesture, keeping a running scrub cancelled while its source's press is held.
pub(crate) fn cancel_edit_target<C: Component>(comp: &mut C, cx: &mut Cx<'_, C>) {
    let slot = crate::contract::cx::gesture_key(cx.core.id);
    let running = cx.core.memory.shown::<Gesture<ValueOf<C>>>(slot).is_running();
    let held = cx.steps(comp).scrub_press().is_some_and(|(press, _)| press.phase.button_down());
    cx.cancel(CancelReason::HostChanged);
    if running && held {
        cx.core.memory.shown::<Gesture<ValueOf<C>>>(slot).dead = true;
    }
}

/// [`scrub_by_label`] apart from the component type. It reads the component's scrub twice, once for its sources and
/// its numbers and once for the press (`ValueSteps::scrub_press`).
fn scrub_by_label_in(v: &mut dyn ValueSteps<'_>) {
    use craft_behavior::{PressCancel, PressPhase};
    if !v.read_scrub() {
        return;
    }
    let running = v.gesture().is_some_and(|phase| matches!(phase, GesturePhase::Begin | GesturePhase::Update));
    if v.core_ref().resolved.read_only || !v.core_ref().resolved.enabled {
        if running {
            v.cancel(CancelReason::Dismissed);
        }
        return;
    }
    let Some((scrub, core)) = v.kept_scrub() else { return };
    let (label_on, field_on) = scrub_sources(core);
    let by_label = scrub.by_label && label_on;
    if by_label && scope::field_label(&core.ctx).is_some() {
        scope::register_scrub(&core.ctx);
    }
    let label = by_label.then(|| side_label(core)).flatten();
    // A scrub's source shows the horizontal resize cursor under the pointer.
    let part_hovered = scrub.parts.iter().any(|(part, _)| core.results.get(&(part.key, part.index)).is_some_and(|result| result.hovered));
    let field_hovered = scrub.on_field && field_on && !core.text_takes_pointer && core.response.hovered();
    if part_hovered || field_hovered || label.is_some_and(|(_, hovered)| hovered) {
        crate::runtime::cursor::request(&core.ctx, Cursor::System(craft_behavior::CursorIcon::ResizeHorizontal), CursorPriority::Part);
    }
    let Some((press, drag)) = v.scrub_press() else { return };
    if v.gesture_dead() {
        return;
    }
    let core = v.core();
    let start_id = sub(core.id, "scrub_start");
    let rtl = core.env.direction().is_rtl();
    match press.phase {
        PressPhase::DragStart { .. } => {
            let start = v.scrub_start();
            let core = v.core();
            core.memory.shown::<ScrubStart>(start_id).0 = start;
            *core.memory.shown::<ScrubWarp>(sub(core.id, "scrub_warp")) = ScrubWarp::default();
            hide_scrub_cursor(core, &drag);
            v.begin();
        }
        PressPhase::Drag { pos, .. } => {
            hide_scrub_cursor(core, &drag);
            let start = core.memory.shown::<ScrubStart>(start_id).0;
            let shift = scrub_warp(core, &drag, pos);
            if let Some(next) = drag.value_shifted(start, &press, rtl, shift) {
                v.scrub_to(next);
            }
        }
        PressPhase::Release { .. } if running => v.commit(),
        PressPhase::Cancel { reason, .. } if running => v.cancel(match reason {
            PressCancel::Escape => CancelReason::Escape,
            PressCancel::Removed => CancelReason::Removed,
            _ => CancelReason::Blur,
        }),
        _ => {}
    }
}

/// A scrub that hides the pointer asks for no cursor while it runs.
fn hide_scrub_cursor(core: &CxCore<'_>, drag: &ValueDrag) {
    if drag.hides_cursor() {
        crate::runtime::cursor::request(&core.ctx, Cursor::Painted(PaintedCursor::Hidden), CursorPriority::Drag);
    }
}
