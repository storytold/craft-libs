//! Step 12, state: flags, eased state and the reset a control registers with its label.

use super::paint::surface_ink;
use crate::contract::run::ErasedPass;
use crate::contract::{Component, Cx, Hover, Validity, ValueOf};
use crate::runtime::access::{Role, scope};
use crate::runtime::env::ListItemMotion;
use crate::runtime::motion::Drives as _;
use crate::style::{Flags, Ink, StateSet, StyleView};
use craft_behavior::Input;
use craft_theme::{State, StateMix};

/// Step 12: a control with a reset value tells its label scope whether its value differs from it, and the reset value
/// as the control words it (10.2).
pub(crate) fn register_reset<C: Component>(comp: &mut C, cx: &Cx<'_, C>) {
    if matches!(C::INPUT, Input::Editor) {
        return;
    }
    let Some(reset) = comp.bind().and_then(|bind| bind.reset_value().cloned()) else { return };
    let differs = cx.mixed || cx.shown.as_deref() != Some(&reset);
    let default = comp.word_value(&reset, cx);
    scope::register_reset(&cx.core.ctx, cx.core.id, differs, default);
}

/// The eased hover, press and on values of a component, kept in its `Shown` record; a face shows its targets. In the
/// pass that enables or disables the component the on value is at its target: the enabled and the disabled looks do
/// not blend, so easing it would paint the old value in the new look.
fn ease(p: &mut dyn ErasedPass<'_>, targets: [bool; 4], immediate: bool, open: bool) -> (StateMix, f32) {
    let [hover, press, on, focus] = targets;
    if p.core().face_mode {
        return (StateMix::new(f32::from(u8::from(hover)), f32::from(u8::from(press)), f32::from(u8::from(on))), f32::from(u8::from(focus)));
    }
    let mut tweens = p.shown_state().tweens.take();
    if p.core().enabled_changed
        && let Some(tweens) = &mut tweens
    {
        tweens.set_on(on);
    }
    let [hover, press, on, focus] = p.core().driver().state_anims(&mut tweens, targets, immediate, open);
    p.shown_state().tweens = tweens;
    (StateMix::new(hover, press, on), focus)
}

/// The component's shown value when it is a `bool`: a two-state value, on or off.
pub(crate) fn shown_bool<C: Component>(cx: &Cx<'_, C>) -> Option<bool> {
    cx.shown.as_deref().and_then(|value| (value as &dyn std::any::Any).downcast_ref::<bool>()).copied()
}

/// Whether the component shows a `bool`, or several that differ.
pub(crate) fn shows_two_states<C: Component>(cx: &Cx<'_, C>) -> bool {
    (cx.shown.is_some() || cx.mixed) && std::any::TypeId::of::<ValueOf<C>>() == std::any::TypeId::of::<bool>()
}

/// The flags of step 12 that the component's own inputs give, for a run, a face and a collection member alike: its
/// own `flags`, READ_ONLY and SELECTED from its props, CHECKED from a shown `bool`, MIXED from a mixed binding and the
/// binding's validity.
pub(crate) fn value_flags<C: Component>(comp: &C, cx: &Cx<'_, C>) -> Flags {
    let mut flags = comp.flags();
    if cx.core.resolved.read_only {
        flags |= Flags::READ_ONLY;
    }
    if cx.core.resolved.selected == Some(true) {
        flags |= Flags::SELECTED;
    }
    if cx.core.resolved.live == crate::contract::Live::Recording {
        flags |= Flags::RECORDING;
    }
    if shown_bool(cx) == Some(true) {
        flags |= Flags::CHECKED;
    }
    if cx.mixed {
        flags |= Flags::MIXED;
    }
    match &cx.validity {
        Validity::Refuse(_) | Validity::Error(_) => flags |= Flags::INVALID,
        Validity::Warn(_) => flags |= Flags::WARN,
        _ => {}
    }
    flags
}

/// Step 12, state: flags first (`value_flags`, OPEN from a popup shown this pass, EXPANDED from the container's own open body, CHECKED from a command's checked state), then `state`; animates hover, press and on; the ink of the surface, else `inherited`.
pub(crate) fn state(p: &mut dyn ErasedPass<'_>, style: &dyn StyleView, open: bool, expanded: bool, inherited: Ink, role: Role) {
    let mut flags = p.value_flags();
    let core = p.core();
    if open {
        flags |= Flags::OPEN;
    }
    if expanded {
        flags |= Flags::EXPANDED;
    }
    if core.command.as_deref().and_then(|command| command.checked) == Some(true) {
        flags |= Flags::CHECKED;
    }
    if let Some(facts) = core.env.facts_of(core.id) {
        flags |= facts.flags;
    }
    if core.text_invalid || core.text_misread {
        flags |= Flags::INVALID;
    }
    core.sync_focus();
    // A faded component shows no hover or press: its rest look is its disabled look.
    let (hovered, pressed) = if core.faded { (false, false) } else { (core.response.hovered(), core.press.phase.is_press()) };
    let (focused, visible) = (core.focus.focused, core.focus.visible);
    if focused {
        flags |= Flags::FOCUSED;
    }
    if visible {
        flags |= Flags::FOCUS_VISIBLE;
    }
    let enabled = core.resolved.enabled;
    let core_live = core.looks_enabled() && enabled;
    let state = if !core.looks_enabled() {
        State::Disabled
    } else if !core.resolved.enabled {
        State::Rest
    } else if pressed || flags.contains(Flags::OPEN) {
        State::Pressed
    } else if hovered {
        State::Hover
    } else {
        State::Rest
    };
    let clicked = crate::runtime::egui::response::pointer_clicked(&core.response);
    let face = core.face_mode;
    let shown = p.shown_state();
    let was = shown.last_state.0;
    shown.last_state = (hovered, visible);
    // The click is held while the pointer stays over the control and dropped in the pass it leaves. A pass that sees
    // no click (a second pass of a frame gets no input) keeps what the first pass held.
    shown.clicked_over = hovered && (clicked || shown.clicked_over);
    let report = Hover { over: hovered, entered: hovered && !was, left: was && !hovered, clicked: shown.clicked_over };
    let enabled_changed = shown.enabled.replace(enabled).is_some_and(|was| was != enabled);
    // A face shows a look, not a stay of the pointer: it keeps no report.
    if !face {
        p.core().hover_report = report;
        p.core().enabled_changed = enabled_changed;
    }
    // An open control (`Flags::OPEN`) shows the press it counts as.
    let open = flags.contains(Flags::OPEN) && core_live;
    let on_look = p.core().on_look;
    let immediate = !core_live
        || matches!(role, Role::MENU_ITEM | Role::MENU_ITEM_CHECK_BOX | Role::MENU_ITEM_RADIO | Role::LIST_BOX_OPTION)
        || ListItemMotion::applies_to(role) && p.core().env.get::<ListItemMotion>() == ListItemMotion::Immediate;
    // A component can supply its own focused look. Only live keyboard focus owns the ring.
    let paint_focused = flags.contains(Flags::FOCUSED);
    let (t, focus) = ease(p, [hovered, pressed || open, flags.intersects(Flags::ON) || on_look, paint_focused], immediate, open);
    let mut tween = p.shown_state().ring.take();
    let face = p.core().face_mode;
    // A pointer can change the active thumb or lead row while focus stays on the control.
    // End keyboard indication before painting the new target. Keyboard blur still fades.
    let pointer_focus = focused && !visible;
    let ring = p.core().driver().ring_mix(&mut tween, focused && visible, immediate || face || pointer_focus);
    p.shown_state().ring = tween;
    if paint_focused || focus == 0.0 {
        p.shown_state().focus_visible = flags.contains(Flags::FOCUS_VISIBLE);
    }
    if focused && visible {
        p.shown_state().ring_part = p.core().active;
    } else if ring == 0.0 {
        p.shown_state().ring_part = None;
    }
    let shown = p.shown_state();
    let paint = (shown.focus_visible, shown.ring_part);
    let core = p.core();
    core.state = StateSet::new(state, flags, t).focus_paint(focus, ring, paint);
    core.ink = surface_ink(style.surface(), &core.state, inherited);
    core.stated = true;
}
