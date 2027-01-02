//! Step 9, update: activation, gestures and edit intents around `C::update`, and what it leaves untaken.

use super::erased::ValueSteps;
use super::scroll_owner::route_to_scroll_owner;
use crate::contract::cx::CxCore;
use crate::contract::{Component, Cx, EscapeEdit, Resolved};
use crate::runtime::commands::CommandKind;
use crate::runtime::focus::{self};
use crate::runtime::keys;
use craft_behavior::{CancelReason, GesturePhase, Input, Intent, PartRef, PressPhase};

/// Whether the component takes edit activations (a click, a key, AccessKit `Click`): disabled and read-only ones refuse them.
pub(crate) fn takes_activation(resolved: &Resolved<'_>) -> bool {
    resolved.enabled && !resolved.read_only
}

/// A key or AccessKit activation in this pass, with the modifiers held in it: the press that routed
/// `Intent::Activate` carries them, and the pass's pointer frame reads them from the same input a pointer activation's
/// modifiers come from (Alt+Enter adds the way Alt+click does).
/// `repeat` tells an auto-repeat of a held key.
pub(crate) fn key_activation(ctx: &egui::Context, repeat: bool) -> crate::contract::Activation {
    crate::contract::Activation { by_key: true, mods: crate::runtime::pointer::frame_raw(ctx).mods, repeat }
}

/// Whether an activation flips what the framework itself knows to flip: a bound command that switches something on or
/// off, which a focused part runs too, or the popup of the focused part.
fn flips_bound(core: &CxCore<'_>) -> bool {
    core.command.as_deref().is_some_and(|command| command.kind == CommandKind::Toggle || command.checked.is_some())
        || core.active_now().is_some_and(|part| core.toggles.iter().any(|toggle| toggle.part == part))
}

/// Step 9, update, the part the library writes: the keyboard activation. While the activation flips something (`flips`,
/// `Component::flips_on_activation`), the auto-repeats of a held key activate nothing.
pub(crate) fn update_inputs(core: &mut CxCore<'_>, flips: bool) {
    // Only a pointer activation or a reported click can be cleared here. Keep routing
    // keyboard and accessibility intents even on passes with neither.
    if (core.activation.is_some() || core.response.flags.contains(egui::response::Flags::CLICKED))
        && !core.activation.is_some_and(|activation| activation.by_key)
        && super::label::click_blocked(core)
    {
        core.activation = None;
        core.response.flags.remove(egui::response::Flags::CLICKED);
    }
    let flips = flips || flips_bound(core);
    // A group member's activation comes with the core, not as an intent.
    if flips && core.activation.is_some_and(|activation| activation.repeat) {
        core.activation = None;
    }
    // A click in the pass of a repeat stands.
    if let Some((mods, repeat)) = core.intents.take_activation(&core.ctx, flips)
        && !(repeat && core.activation.is_some())
    {
        let activation = crate::contract::Activation { by_key: true, mods, repeat };
        if takes_activation(core.resolved) {
            core.activation = Some(activation);
        } else if core.resolved.enabled && core.resolved.read_only {
            core.selection_activation = Some(activation);
        }
    }
    // An AccessKit click on a part is a click on the component as a pointer click on the part is: the response
    // reports it, and a toggling part or a part reader takes it as it takes the pointer's.
    if core.intents.any_access_click() && takes_activation(core.resolved) {
        if core.activation.is_none_or(|activation| activation.repeat) {
            core.activation = Some(crate::contract::Activation { by_key: false, mods: craft_keymap::Mods::NONE, repeat: false });
        }
        core.part_clicked = true;
    }
}

/// Turns Expand and Collapse on a part whose click opens and closes (`SubNode::expands_by_click`) into its click. The
/// component may have turned read-only, dropped the part, or opened or closed it since the node offered them, so this
/// pass's state decides.
pub(crate) fn expand_clicks<C: Component>(comp: &C, core: &mut CxCore<'_>) {
    let (takes, results) = (takes_activation(core.resolved), &core.results);
    core.intents
        .settle_expand_clicks(|part, shown| takes && results.contains_key(&(part.key, part.index)) && comp.part_expanded(part, shown) == Some(shown));
}

/// Step 9, before the component: a gesture canceled under its press is live again once the press is released, and from
/// the next pass on when both came in this pass. A press that goes down in this pass did not carry that gesture, so it
/// can start one of its own.
pub(crate) fn gesture_gate<C: Component>(comp: &mut C, cx: &mut Cx<'_, C>) {
    gesture_gate_in(&mut cx.steps(comp));
}

/// [`gesture_gate`] apart from the component type.
fn gesture_gate_in(v: &mut dyn ValueSteps<'_>) {
    let held = v.core_ref().press_carried()
        || v.scrub_press().is_some_and(|(press, _)| {
            press.phase.button_down() && !matches!(press.phase, PressPhase::Down { .. }) && !super::label::scrub_press_blocked(v.core_ref(), press)
        });
    // A side label's release is left out: its scrub writes nothing on a release once its gesture has ended.
    let released = v.core_ref().press_released();
    v.revive_gesture(held, released);
}

/// Step 9, the edit intents the library takes before `C::update`: Escape or a cancelled press ends a running gesture
/// (Escape as `C::ESCAPE` says), and a reset becomes a `Set` of the binding's reset value, unless the value is already
/// that. In a dialog Escape is the dialog's Cancel, which discards the gesture with the dialog's other edits: a gesture
/// there ends on a cancelled press only.
pub(crate) fn edit_intents<C: Component>(comp: &mut C, cx: &mut Cx<'_, C>) {
    edit_intents_in(&mut cx.steps(comp), C::INPUT, C::ESCAPE);
}

/// [`edit_intents`] apart from the component type. `input` and `escape` are the component's `INPUT` and `ESCAPE`.
fn edit_intents_in(v: &mut dyn ValueSteps<'_>, input: Input, escape: EscapeEdit) {
    if v.gesture().is_some_and(|phase| matches!(phase, GesturePhase::Begin | GesturePhase::Update)) {
        let core = v.core();
        // Typing in a dialog whose Escape closes it ends with the dialog: the typing is cancelled and the Escape is
        // left for the dialog, so one Escape cancels both (`focus::escape_closes_dialog`).
        let dialog_escape = !core.escape_to_list
            && matches!(input, Input::Text)
            && core.intents.untaken(&Intent::Cancel)
            && focus::escape_closes_dialog(&core.ctx)
            && !focus::escape_leaves_dialog_fields(&core.ctx);
        let escapes = !core.escape_to_list && !crate::runtime::keys::focus_in_modal_dialog(&core.ctx);
        let reason = if dialog_escape {
            // A dialog that keeps typing on Escape (`FocusPolicy::escape_keeps_typing`) commits it instead.
            if focus::escape_keeps_typing(&core.ctx) {
                v.commit();
            } else {
                v.cancel(CancelReason::Escape);
            }
            None
        } else if escapes && core.intents.take(Intent::Cancel) {
            Some(CancelReason::Escape)
        } else {
            core.press_cancelled().map(CancelReason::from)
        };
        match reason {
            Some(CancelReason::Escape) if escape == EscapeEdit::Commit => v.commit(),
            Some(reason) => v.cancel(reason),
            None => {}
        }
        // An Escape in the pass of a new press ended the gesture from before it.
        gesture_gate_in(v);
    }
    let core = v.core();
    let reset = core.intents.take_reset();
    let double = double_click(core).filter(|_| !matches!(input, Input::Text | Input::Editor));
    if reset.is_some() || double.is_some() {
        let part = match reset {
            Some(whole) => core.active.filter(|_| !whole),
            None => double.flatten(),
        };
        if let Some(part) = part.filter(|part| core.own_reset_parts.contains(&(part.key, part.index))) {
            core.reset_part = Some(part);
        } else {
            v.reset();
        }
    }
}

/// A second press of a double click went down on the component's root (`Some(None)`) or one of its value parts
/// (`Some(Some(part))`) this pass (10.2), after a first one there (`CxCore::presses_on`).
fn double_click(core: &CxCore<'_>) -> Option<Option<PartRef>> {
    if core.presses_on(None) >= 2 && !super::label::scrub_press_blocked(core, core.press) {
        return Some(None);
    }
    core.value_parts.iter().map(|&(key, index)| PartRef { key, index }).find_map(|part| {
        let double = core.presses_on(Some(part)) >= 2
            && core.results.get(&(part.key, part.index)).is_some_and(|result| !super::label::scrub_press_blocked(core, result.press));
        double.then_some(Some(part))
    })
}

/// Whether this pass releases the secondary button over the component, its text part included (a widget of its own
/// over it): a right click on it.
pub(crate) fn secondary_click(core: &CxCore<'_>) -> bool {
    crate::runtime::pointer::frame_raw(&core.ctx).release == Some(craft_behavior::PointerButton::Secondary)
        && (core.response.hovered()
            || (!core.response.enabled() && crate::runtime::pointer::hovers(&core.ctx, core.id))
            || core.texts.as_ref().is_some_and(|(key, _)| {
                core.ctx.read_response(crate::primitives::text_adapter::text_id(core.id, *key)).is_some_and(|text| text.hovered())
            }))
}

/// Step 9, after `update`: a secondary release on the component (its text part included, which is a widget of its
/// own over it), or a `ContextMenu` intent it did not take, records a context request that the overlay step and the
/// popups shown after it read in this pass (9.2 rule 3), as does an AccessKit `ShowContextMenu` on a part's node it did
/// not take. The request is at the part under the pointer for a release, at the active part for the intent, at the
/// named part for the AccessKit request, else at the component.
pub(crate) fn record_context(core: &CxCore<'_>) {
    let (part, source) = if core.intents.untaken(&Intent::ContextMenu) {
        (focus::active_part(&core.ctx, core.id), keys::ContextSource::KeyOrAccess)
    } else if let Some(part) = core.intents.access_context() {
        (Some(part), keys::ContextSource::KeyOrAccess)
    } else if secondary_click(core) {
        (core.results.iter().find(|(_, result)| result.hovered).map(|(&(key, index), _)| PartRef { key, index }), keys::ContextSource::Pointer)
    } else {
        return;
    };
    let part = part.and_then(|part| core.results.get(&(part.key, part.index)).map(|result| (part, result.rect)));
    keys::request_context(&core.ctx, core.id, part.map_or(core.rect, |(_, rect)| rect), part.map(|(part, _)| part), source);
}

/// Writes back what the component left untaken, and its state-dependent claims for the next frames.
pub(crate) fn after_update(core: &mut CxCore<'_>) {
    #[cfg(feature = "suite")]
    keys::count_value_requests(&core.ctx, Some(core.id), &core.intents);
    route_to_scroll_owner(core);
    keys::write_back(&core.ctx, Some(core.id), &core.intents);
    keys::give_back(&core.ctx, core.id, std::mem::take(&mut core.lent));
    for chord in std::mem::take(&mut core.claims) {
        keys::claim(&core.ctx, core.id, chord);
    }
}
