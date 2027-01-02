//! When a layer closes by itself (15.4): presses outside, Escape, and activations that keep it open.

use super::host::{FocusSeen, Layer, LayerMemory};
use super::opener::{Opener, Opening, opener_anchor};
use super::place::{Anchor, Place};
use super::props::{OpenerEscape, Outside, Overlay, UnfocusedEscape};
use crate::contract::{Component, Cx};
use crate::runtime::commands::FireSource;
use crate::runtime::egui::{areas, pass, viewports};
use crate::runtime::focus::{self, FocusPolicy, Initial};
use crate::runtime::overlay::{self, CloseReason, Rank};
use crate::runtime::{frame, keys, pointer, sampler};
use craft_behavior::CancelRule;
use craft_keymap::Mods;
use egui::{Context, Id, Rect};
use smallvec::SmallVec;

/// The dismissal rules of 15.4, decided after the body ran so a field inside still commits in the press pass.
pub(super) fn dismissal(
    ctx: &Context,
    layer: &Layer<'_>,
    rect: Rect,
    anchor: Rect,
    scope: Option<FocusPolicy>,
    memory: &mut LayerMemory,
) -> Option<CloseReason> {
    let dismiss = layer.overlay.dismiss;
    // Both start from actual layer membership; any opt-in opener Escape eligibility is handled separately.
    let (inside, was_inside) = memory.focus.follow(focus::focus_rests_in_layer(ctx, layer.id), |seen| &mut seen.inside);
    let (held, was_held) = memory.focus.follow(focus::focus_in_layer(ctx, layer.id), |seen| &mut seen.held);
    if let Some(reason) = escape(ctx, layer, scope, held, was_held) {
        return Some(reason);
    }
    // A layer that stays open under a modal (an alert its own field raised) leaves the modal's presses and focus to it,
    // and its opener, blocked by the modal, is still there.
    let under_modal = !dismiss.modal && overlay::modal_above(ctx, layer.id);
    // A disabled opener is gone. So is one a scroll moved out of its view, when the layer hangs from the opener: a
    // layer hung from a rect apart from it or from the pointer stays open, and so does one whose dismissal leaves out
    // the opener out of view (a drawer hung beside its rail, whose rect also takes in the padding under the rail's view).
    if dismiss.anchor_gone
        && !under_modal
        && layer.overlay.opener.as_ref().is_some_and(|first| {
            let (opener, opening) = first.active(ctx, layer.id, memory.opening);
            !opener.enabled || (dismiss.opener_out_of_view && !opener.shown && hangs_from_opener(opener, opening, &layer.overlay.place))
        })
    {
        return Some(CloseReason::AnchorGone);
    }
    // A popup of the root window that closes on outside presses also closes on a press in another window of the app,
    // such as a palette window that stays shown beside it. So does one of a document window, whose layers stay in it
    // also at the palette level (a floating document kept above the main window): a press in the main window closes it.
    // A popup inside a modal closes in any window on a press that the modal blocks in another one.
    if matches!(dismiss.outside, Outside::Close | Outside::Absorb)
        && layer.overlay.rank == Rank::Popup
        && !overlay::opening(ctx, layer.id)
        && pressed_in_another_window(ctx, layer)
    {
        return Some(CloseReason::Outside);
    }
    // The input hook recorded the press (and removed a primary one) as the lone point it landed on; the record stands
    // for the layers the pass already had. A press outside the top absorbing chain may still be inside an ancestor
    // chain, so each absorbing layer checks its own zone.
    if under_modal {
        // The modal's press, not one beside this layer.
    } else if dismiss.outside == Outside::Absorb {
        // A layer that appears in this pass opened after the press was made, so the press is not outside it: `opening`
        // is what tells it from the layers the record stands for. While a child that lets presses through stands on top
        // of the family (a popover a flyout's button opened on the dialog host), the hook takes none: a press beside
        // the family reaches the pass and closes this layer as it closes the child.
        let outside = overlay::absorbed_press_outside(ctx, layer.id) || (!overlay::absorbs_presses(ctx) && press_outside(ctx, layer, rect, anchor));
        if outside && !overlay::opening(ctx, layer.id) {
            return Some(CloseReason::Outside);
        }
    } else if press_outside(ctx, layer, rect, anchor) {
        if dismiss.outside == Outside::Close {
            // A press navigation takes (a stand-in's orbit) changes only the view: the layer stays open over it.
            if !overlay::press_navigates(ctx) {
                return Some(CloseReason::Outside);
            }
        } else {
            // `Keep` and `Ask` leave the layer open and tell its owner. The input hook already marked an `Ask` layer's
            // press for the canvas tools (`overlay::press_beside_asking`), before any canvas of the pass ran.
            overlay::note_pressed_outside(ctx, layer.id);
        }
    }
    if dismiss.on_activate && overlay::closed_by_activation(ctx, layer.id) {
        // An activation closes the menus as a row's run does, and focus leaves them the same way.
        focus::return_from_pick(ctx, focus::PickedIn::Menus(layer.id));
        return Some(CloseReason::Activated);
    }
    if dismiss.enter && scope.is_some() && overlay::top(ctx) == Some(layer.id) && keys::take_submit(ctx) {
        return Some(CloseReason::Enter);
    }
    let left = was_inside && inside == Some(false) && !under_modal;
    if let Some(reason) = focus_left(ctx, layer, scope, left, memory, |memory| &mut memory.focus) {
        return Some(reason);
    }
    if let Some(timeout) = dismiss.timeout {
        let now = frame::clock(ctx);
        let since = *memory.since.get_or_insert(now);
        let due = since + f64::from(timeout);
        if now >= due {
            return Some(CloseReason::Timeout);
        }
        crate::runtime::egui::repaint::request_after(ctx, crate::runtime::egui::pass::current_viewport(ctx), due - now);
    }
    None
}

/// The dismissal of a layer that leaves the focus on its opener (`Initial::KeepAnchor`) and shows in a popup window of
/// its own, decided in its opener's pass: the opener's window has the keys, so the Escape, the Enter and the focus
/// moves that close the layer are read there. The popup's own pass decides the rest, and the same three for the keys its
/// window gets after a press in it ([`dismissal`]).
pub(super) fn opener_dismissal(ctx: &Context, layer: &Layer<'_>, scope: FocusPolicy, memory: &mut LayerMemory) -> Option<CloseReason> {
    let dismiss = layer.overlay.dismiss;
    let seen = &mut memory.focus_at_opener;
    let (inside, was_inside) = seen.follow(focus::focus_rests_in_layer(ctx, layer.id), |seen| &mut seen.inside);
    let (held, was_held) = seen.follow(focus::focus_in_layer(ctx, layer.id), |seen| &mut seen.held);
    if let Some(reason) = escape(ctx, layer, Some(scope), held, was_held) {
        return Some(reason);
    }
    if dismiss.enter && overlay::top(ctx) == Some(layer.id) && keys::take_submit(ctx) {
        return Some(CloseReason::Enter);
    }
    let under_modal = !dismiss.modal && overlay::modal_above(ctx, layer.id);
    let left = was_inside && inside == Some(false) && !under_modal;
    focus_left(ctx, layer, Some(scope), left, memory, |memory| &mut memory.focus_at_opener)
}

/// The close of `Dismiss::focus_left`, where the focus has `left` the layer in the running viewport since its last pass.
/// `seen` picks the record of the focus that viewport keeps in the layer's memory.
fn focus_left(
    ctx: &Context,
    layer: &Layer<'_>,
    scope: Option<FocusPolicy>,
    left: bool,
    memory: &mut LayerMemory,
    seen: fn(&mut LayerMemory) -> &mut FocusSeen,
) -> Option<CloseReason> {
    let dismiss = layer.overlay.dismiss;
    // A layer a pointer opened beside the stop that kept the focus (`Initial::FirstUnlessPointed`) stood open with the
    // focus there: the focus coming back to that stop, as a child popover closes onto it, is not the focus leaving.
    let back_on_kept = memory.kept_on.is_some_and(|kept| focus::focused_stop(ctx) == Some(kept));
    let pressed_before = std::mem::take(&mut seen(memory).opener_pressed);
    if !dismiss.focus_left
        || !left
        || scope.is_none_or(|policy| policy.kind == craft_behavior::ScopeKind::Group)
        || back_on_kept
        || !overlay::is_open(ctx, layer.id)
        || (dismiss.outside == Outside::Close && overlay::press_navigates(ctx))
    {
        return None;
    }
    let on_opener = opener_focus(ctx, layer, memory.opening);
    if on_opener.is_none() || !(on_opener == Some(true) || pressed_before) {
        return Some(CloseReason::FocusLeft(focus::move_this_pass(ctx)));
    }
    // The click of a press on the opener that took the focus is the opener's to answer: it closes the layer, and
    // one that found the layer closed by the press already would open it again. The focus counts as inside until
    // the pass after the release, which closes a layer the release left open (the pointer had left the opener).
    let opener_pressed = on_opener == Some(true);
    *seen(memory) = FocusSeen { inside: true, held: true, opener_pressed };
    crate::runtime::replay::note_unsettled(ctx);
    if !opener_pressed {
        crate::runtime::egui::repaint::request(ctx);
    }
    None
}

/// Whether the opener of `layer` is pressed with the primary button, `None` when the focus is not on it.
fn opener_focus(ctx: &Context, layer: &Layer<'_>, opening: Option<Opening>) -> Option<bool> {
    let (opener, _) = layer.overlay.opener.as_ref()?.active(ctx, layer.id, opening);
    focus::focused_rec(ctx).is_some_and(|rec| rec.stop.id == opener.id).then_some(opener.pressed)
}

/// Whether a press in another window closes the popup `layer`, which its own window shows. A popup that stays open under
/// a modal (`Dismiss::modal` off) leaves every press to the modal, in whichever window the modal shows.
fn pressed_in_another_window(ctx: &Context, layer: &Layer<'_>) -> bool {
    let dismiss = layer.overlay.dismiss;
    let (viewport, any_button) = (pass::current_viewport(ctx), dismiss.outside == Outside::Absorb);
    let layers_stay = viewport == egui::ViewportId::ROOT || crate::runtime::windows::is_document(ctx, viewport);
    let under_modal = overlay::popup_under_any_modal(ctx, layer.id);
    (layers_stay && (dismiss.modal || !under_modal) && crate::runtime::windows::pressed_outside_window(ctx, layer.id, viewport, any_button))
        || (!under_modal && crate::runtime::windows::blocked_press_outside_window(ctx, layer.id, viewport, any_button))
}

/// Whether a layer `opener` opened hangs from the opener: from its own rect, or from a rect that overlaps it (a submenu
/// from its row's frame). A layer hung from a rect apart from the opener, a point, the pointer, a corner or its parent
/// does not. One beside the opener's panel does only once the panel is out of its view too. A `Panel` still here had no
/// panel to hang from, so the layer is at the opener.
fn hangs_from_opener(opener: &Opener, opening: Opening, place: &Place) -> bool {
    if opener.on_panel {
        return !opener.panel_shown;
    }
    match opener_anchor(opener, opening, place) {
        Anchor::Response | Anchor::Panel => true,
        Anchor::Rect(rect) => rect.intersect(opener.rect).is_positive(),
        _ => false,
    }
}

/// The rect in screen space a press on which is not outside a layer of `overlay` placed from `anchor`: the opener's for
/// a layer beside the opener's panel, whose other controls are outside the layer, else `anchor`. Only the part of the
/// opener its view shows counts, and none of one a scroll moved out of it: another control may show where the rest of
/// its rect is. `stored` is the opening the layer decided.
pub(super) fn press_anchor(ctx: &Context, id: Id, overlay: &Overlay, stored: Option<Opening>, anchor: Rect) -> Rect {
    let Some(opener) = overlay.opener.as_ref().map(|first| first.active(ctx, id, stored).0).filter(|opener| opener.on_panel) else {
        return anchor;
    };
    if opener.visible.is_positive() { areas::layer_to_screen(ctx, opener.layer) * opener.visible } else { Rect::NOTHING }
}

/// The dismissal of a layer shown in the popup window `popup`, decided in its opener's pass, beside what the popup's
/// own pass decides: a layer that closes on outside presses closes on one in the opener outside it and its anchor
/// (absorbed or not, as its rule says), and on one in any other window of the app; a menu or a list of choices also
/// closes once the app has no focus ([`Overlay::closes_when_app_away`](super::props::Overlay::closes_when_app_away)).
/// An absorbing layer can't keep a press in another OS window from reaching that window. A press in the window of a
/// layer in its family (a popup a host's dialog showed from it, which the opener's window opened) is inside it.
/// A press that a modal blocks counts for a layer inside the modal; one that stays open under a modal takes no press.
pub(super) fn popup_dismissal(ctx: &Context, layer: &Layer<'_>, rect: Rect, anchor: Rect, popup: egui::ViewportId) -> Option<CloseReason> {
    let here = match layer.overlay.dismiss.outside {
        Outside::Keep | Outside::Ask => return None,
        Outside::Absorb => overlay::absorbed_press_outside(ctx, layer.id),
        Outside::Close => press_outside(ctx, layer, rect, anchor) && !overlay::press_navigates(ctx),
    };
    let away = layer.overlay.closes_when_app_away() && crate::runtime::windows::app_away(ctx);
    let under_modal = overlay::popup_under_any_modal(ctx, layer.id);
    if under_modal && !layer.overlay.dismiss.modal {
        return away.then_some(CloseReason::Outside);
    }
    let appeared = overlay::appeared_this_frame(ctx, layer.id);
    let members =
        overlay::family(ctx, layer.id).into_iter().filter(|id| *id != layer.id && overlay::entry(ctx, *id).is_some_and(|entry| entry.window));
    let family: SmallVec<[egui::ViewportId; 4]> = std::iter::once(popup).chain(members.map(viewports::viewport_id)).collect();
    (here || away || crate::runtime::windows::pressed_elsewhere(ctx, &family, appeared, !under_modal)).then_some(CloseReason::Outside)
}

/// Whether a primary press landed outside the layer, its anchor and the layers opened from inside it. A press the
/// canvas the layer keeps open took (a colour sampled under the Color Picker) is the canvas's, not one beside the layer.
fn press_outside(ctx: &Context, layer: &Layer<'_>, rect: Rect, anchor: Rect) -> bool {
    let Some(press) = pointer::primary_press(ctx) else {
        return false;
    };
    let inside_family = overlay::family(ctx, layer.id).iter().filter_map(|id| overlay::entry(ctx, *id)).any(|entry| entry.rect.contains(press));
    let sampled = || sampler::through(ctx, pass::current_viewport(ctx), layer.id).is_some() && sampler::admitted_press(ctx, press);
    !rect.contains(press) && !anchor.contains(press) && !inside_family && !sampled()
}

/// Whether the focused stop sits in no scope that belongs to a shown layer.
fn focus_in_no_layer(ctx: &Context) -> bool {
    focus::focused_rec(ctx).is_none_or(|rec| focus::scope_chain(ctx, &rec).iter().all(|scope| overlay::entry(ctx, *scope).is_none()))
}

/// Escape reaches only the top layer, and only when focus is inside its scope (a modal also when it is in no layer):
/// a component inside that takes the Escape (a gesture, a draft outside a dialog) keeps it, and a captured press goes
/// first. A text draft in a dialog whose Escape closes it ends without taking the Escape, so one Escape cancels the
/// dialog (`focus::escape_closes_dialog`).
/// A dialog whose fields Escape leaves first (`FocusPolicy::escape_leaves_fields`) also owns Escape while no stop is
/// focused and the focus was last inside it (`was_inside`): the field an Escape left gave the focus up, and the next
/// Escape closes the dialog.
/// A layer that takes the window's Escape (`UnfocusedEscape::Layer`) owns it while nothing is focused; the window's
/// intents hold it back from their readers meanwhile (`overlay::top_takes_unfocused_escape`).
fn escape(ctx: &Context, layer: &Layer<'_>, scope: Option<FocusPolicy>, inside: Option<bool>, was_inside: bool) -> Option<CloseReason> {
    let policy = scope?;
    if policy.cancel == CancelRule::Ignore || !overlay::escape_reaches(ctx, layer.id) {
        return None;
    }
    // A modal on top also owns Escape while the focus is in no layer (nothing focused, or a stop of the window
    // below): its card may have nothing to focus. So does a popup, whose body may have nothing to focus, and a
    // keep-anchor popup, which leaves the focus where it was.
    let owns_loose = layer.overlay.rank.is_modal()
        || layer.overlay.rank == Rank::Popup
        || policy.initial == Initial::KeepAnchor
        || (policy.escape_leaves_fields && was_inside && focus::focused_rec(ctx).is_none())
        || (layer.overlay.dismiss.unfocused_escape == UnfocusedEscape::Layer && focus::focused_rec(ctx).is_none());
    // An opt-in opener rule is an Escape eligibility decision, not focus-scope membership. Match only the
    // actual registered root of the explicit active opener, not a mutable scope-restoration opener or parent.
    let opener = if layer.overlay.rank == Rank::Popup && layer.overlay.dismiss.opener_escape != OpenerEscape::Default {
        layer.overlay.opener.as_ref().and_then(|first| {
            let (opener, _) = first.active(ctx, layer.id, None);
            opener.enabled.then(|| focus::stop_rec(ctx, (opener.id, None))).flatten().filter(|rec| focus::focused_stop(ctx) == Some(rec.stop.key()))
        })
    } else {
        None
    };
    if inside != Some(true) && !(owns_loose && focus_in_no_layer(ctx)) && opener.is_none() {
        return None;
    }
    // The focus may be in no record of the layer's host: the Escape is read from the events of the frame.
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Sent);
    // A Menu may close after its OWN child's captured press has already been cancelled by this Escape. The
    // first Escape still goes only to that press: do not manufacture a component Cancel or relax another scope's
    // capture priority. Require the current actual area and the arena's same-pass Escape outcome, not a latched
    // native press target, old registration or merely a capture that has disappeared.
    let cancelled_menu_press = policy.kind == craft_behavior::ScopeKind::Menu
        && policy.cancel == CancelRule::Close
        && layer.overlay.rank == Rank::Popup
        && matches!(pointer::cancel_of_pass(ctx), Some(craft_behavior::PressCancel::Escape))
        && overlay::current_egui_layer(ctx, layer.id).is_some_and(|area| crate::primitives::sensing::escape_cancelled_in_layer(ctx, area));
    let step = if cancelled_menu_press {
        craft_behavior::focus::EscapeStep::CloseScope
    } else {
        keys::scope_escape(ctx, policy.cancel, pointer::press_captured(ctx), false)?
    };
    if !matches!(step, craft_behavior::focus::EscapeStep::CloseScope) {
        return None;
    }
    if layer.overlay.dismiss.opener_escape == OpenerEscape::CloseAndBlur
        && let Some(opener) = opener
    {
        focus::surrender_stop(ctx, opener.stop.key());
    }
    Some(CloseReason::Escape)
}

impl<C: Component> Cx<'_, C> {
    /// This activation runs but does not close the layer chain it happened in (`Dismiss::on_activate`).
    pub fn keep_open(&mut self) {
        self.core.keep_open = true;
    }

    /// Injects an activation for this component, from `source`: the pipeline runs its bound command with that
    /// source, reports it to `Component::activated` readers and closes the layer chain as for a click.
    pub fn activate(&mut self, source: FireSource) {
        self.core.injected = Some(source);
    }

    /// The modifiers held this frame, Alt alone included. A tracked input: a memoized view that reads them runs when
    /// they change.
    pub fn modifiers(&self) -> Mods {
        pointer::mods(&self.core.ctx)
    }
}
