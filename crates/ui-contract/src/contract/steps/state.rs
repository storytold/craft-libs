//! Step 12, state: flags, eased state and the reset a control registers with its label.

use super::paint::surface_ink;
use crate::contract::run::ErasedPass;
use crate::contract::{Component, Cx, Hover, Validity};
use crate::runtime::access::scope;
use crate::runtime::env::Forced;
use crate::runtime::motion::{Drives as _, spec};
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

/// The eased hover, press and on values of a component, kept in its `Shown` record; a face shows its targets.
fn ease(p: &mut dyn ErasedPass<'_>, targets: [bool; 3]) -> StateMix {
    let [hover, press, on] = targets;
    if p.core().face_mode {
        return StateMix::new(f32::from(u8::from(hover)), f32::from(u8::from(press)), f32::from(u8::from(on)));
    }
    let mut tweens = p.shown_state().tweens.take();
    let [hover, press, on] = p.core().driver().state_anims(&mut tweens, [hover, press, on], [spec::HOVER, spec::HOVER, spec::CHECK]);
    p.shown_state().tweens = tweens;
    StateMix::new(hover, press, on)
}

/// The component's shown value when it is a `bool`: a two-state value, on or off.
pub(crate) fn shown_bool<C: Component>(cx: &Cx<'_, C>) -> Option<bool> {
    cx.shown.as_deref().and_then(|value| (value as &dyn std::any::Any).downcast_ref::<bool>()).copied()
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
pub(crate) fn state(p: &mut dyn ErasedPass<'_>, style: &dyn StyleView, open: bool, expanded: bool, inherited: Ink) {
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
    if core.text_invalid {
        flags |= Flags::INVALID;
    }
    core.sync_focus();
    // A faded component shows no hover or press: its rest look is its disabled look.
    let forced = core.env.forced();
    let (hovered, pressed) = if core.faded { (false, false) } else { (core.response.hovered(), core.press.phase.is_press()) };
    // A forced state changes the look only: the hover report and the click below read the real pointer.
    let (shows_hover, shows_press) =
        if core.faded { (false, false) } else { (hovered || forced == Some(Forced::Hover), pressed || forced == Some(Forced::Pressed)) };
    let forced_focus = forced == Some(Forced::Focused);
    let (focused, visible) = (core.focus.focused || forced_focus, core.focus.visible || forced_focus);
    if focused {
        flags |= Flags::FOCUSED;
    }
    if visible {
        flags |= Flags::FOCUS_VISIBLE;
    }
    let core_live = core.looks_enabled() && core.resolved.enabled;
    let state = if !core.looks_enabled() {
        State::Disabled
    } else if !core.resolved.enabled {
        State::Rest
    } else if shows_press || flags.contains(Flags::OPEN) {
        State::Pressed
    } else if shows_hover {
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
    // A face shows a look, not a stay of the pointer: it keeps no report.
    if !face {
        let core = p.core();
        *core.memory.shown::<Hover>(super::ShownState::hover_slot(core.id)) = report;
    }
    // An open control (`Flags::OPEN`) shows the press it counts as.
    let open = flags.contains(Flags::OPEN) && core_live;
    let t = ease(p, [shows_hover, shows_press || open, flags.intersects(Flags::ON)]);
    let core = p.core();
    core.state = StateSet::new(state, flags, t);
    core.ink = surface_ink(style.surface(), &core.state, inherited);
    core.stated = true;
}
