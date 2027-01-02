//! The begin hook's routing: key presses, shortcuts and AccessKit requests to the intents of their owners.

use super::input::chrome_toggle_of;
use super::{
    Batch, EscapePress, HeldAcross, Item, LeftClip, MenuKey, Node, Nudge, Press, Released, Routed, Shortcut, Shortcuts, Source, Taken, current,
    scalar, with,
};
use crate::runtime::commands::{self, ClipContent, EditOrigin, FirePhase};
use crate::runtime::egui::input::{Action, ActionKind, Leftover, leftover};
use crate::runtime::focus::{self, StopRec};
use crate::runtime::frame::request_chrome_toggle;
use crate::runtime::overlay;
use craft_behavior::focus::{EscapeRouting, key_owner};
use craft_behavior::keys;
use craft_behavior::{EditCommand, Intent, KeyOwner, MoveMods, NavMove, OwnerClass};
use craft_host::target::Os;
use craft_keymap::{Chord, Key, KeyInput, Layout, Mods};
use egui::{Context, Event, Id, IdMap, Vec2, ViewportId};
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::sync::Arc;

/// The begin hook's intents: the pass's key events, AccessKit requests and claimed chords, routed to the
/// focused component (or to the component that owns a requested node). Returns how the pass's Escapes split
/// between the captured press and the components.
pub(crate) fn begin(ctx: &Context, press_captured: bool) -> EscapeRouting {
    let os = crate::runtime::windows::os_of(ctx);
    let target = focus::focused_rec(ctx);
    let after_discard = !crate::runtime::egui::pass::first_of_frame(ctx);
    let (batch, nodes, captures, held_claims, alt_claims, fired_claims, hover_keys, scalar_rows) = current(ctx, |stage| {
        stage.routed.clear();
        stage.fired.clear();
        stage.intents_read = false;
        stage.contexts.clear();
        stage.claimed.clear();
        stage.tab_captures.clear();
        stage.activated.clear();
        let held_claims = std::mem::take(&mut stage.claims);
        stage.last_claims.clone_from(&held_claims);
        stage.last_open_edits = std::mem::take(&mut stage.open_edits);
        // A request names a node of the access tree a shown pass left, and a pass egui discarded shows nothing: what it
        // registered need not be what it would have shown, so the nodes requests reach stay the last shown pass's (as a
        // memoized view's kept record does, `lazy::ran`).
        let registered = std::mem::take(&mut stage.nodes);
        if !after_discard {
            stage.last_nodes = registered;
        }
        let alt_claims = std::mem::take(&mut stage.alt_claims);
        let fired = std::mem::take(&mut stage.fired_claims);
        (
            std::mem::take(&mut stage.batch),
            stage.last_nodes.clone(),
            std::mem::take(&mut stage.captures),
            held_claims,
            alt_claims,
            fired,
            std::mem::take(&mut stage.hover_keys),
            std::mem::take(&mut stage.scalar_rows),
        )
    });
    let alt_tapped = alt_claims.first().copied().filter(|_| batch.alt_tap);
    let modal = overlay::any_open(ctx, overlay::OpenFilter::Modal);
    let hover = if !modal
        && !ctx.text_edit_focused()
        && target.as_ref().is_none_or(|rec| !rec.stop.text && !matches!(rec.stop.keys.owner, OwnerClass::Text | OwnerClass::Recorder))
    {
        crate::runtime::pointer::with_hover(ctx, crate::runtime::egui::pass::current_viewport(ctx), |under, captured| {
            if captured {
                return None;
            }
            let under = under?;
            let owner = under.press.click.or(under.press.drag).or(under.hover_top).map(|(_, owner)| owner)?;
            hover_keys.iter().find(|(id, _)| *id == owner).copied()
        })
    } else {
        None
    };
    let canvas = if target.is_some() { None } else { unfocused_canvas(ctx) };
    // Space over the window's document canvas is the canvas's (its momentary Hand, or its Zoom with Cmd or Alt), not the
    // activation of a control focused elsewhere, such as the panel row clicked last: the reference application pans
    // with Space wherever the keyboard is, short of a text field. A repeat of a Space that holds the Hand activates no
    // control either, whatever modifiers it now carries: the key stays the command's it fired, so a menu opened while it
    // is held (the Hand's right-click menu) keeps its rows.
    let plain_stop = !modal
        && !ctx.text_edit_focused()
        && target.as_ref().is_some_and(|rec| !rec.stop.text && !matches!(rec.stop.keys.owner, OwnerClass::Text | OwnerClass::Recorder));
    // A menu or popup, with the focus inside it, keeps its Space: its row's activation, wherever the pointer rests. A
    // floating panel takes keys by its focus scope only, and its controls are no popup's rows.
    let focused_layer =
        target.as_ref().and_then(|_| overlay::popup_layers(ctx).into_iter().rev().find(|layer| focus::focus_in_layer(ctx, *layer) == Some(true)));
    // Only the framework's canvas keeps Space as it does with the focus (its momentary keys); what Space does on an
    // app's own canvas (`host_canvas`) the framework does not know, so there the focused control keeps it.
    let over_canvas = plain_stop
        && focused_layer.is_none()
        && target.as_ref().is_some_and(|rec| !rec.stop.keys.chrome_key && !focus::is_canvas_member(ctx, rec))
        && focus::document_canvas(ctx).filter(|canvas| !canvas.stop.host).is_some_and(|canvas| {
            crate::runtime::pointer::with_hover(ctx, crate::runtime::egui::pass::current_viewport(ctx), |under, captured| {
                let ours = |id: Id| id == canvas.stop.id || id == canvas.stop.root;
                !captured
                    && under
                        .and_then(|under| under.press.click.or(under.press.drag).or(under.hover_top))
                        .is_some_and(|(winner, root)| ours(winner.owner) || ours(root))
            })
        });
    // Space alone, or Space with modifiers when the shortcut runs a momentary command at the document canvas
    // (Cmd+Space's Zoom In, Alt+Space's Zoom Out).
    let document = focus::document_canvas(ctx).map(|canvas| canvas.stop.id);
    let driven = target.as_ref().and_then(|rec| Driven::of(ctx, rec));
    let field_list = target.as_ref().filter(|_| driven.is_none()).and_then(|rec| list_of_field(ctx, rec));
    let keyboard_popup = driven.or(field_list).and_then(|driven| driven.layer).or(focused_layer);
    let space_types = target.as_ref().is_some_and(|rec| rec.stop.text || rec.stop.keys.owner == OwnerClass::Text);
    // As `owned_shortcuts` keeps it: the clipboard event that stands for a chord has no press of its own, and a press
    // whose text the stop takes (a list's type-ahead) is the stop's.
    let left_by_stop = |shortcut: &Shortcut, press: Option<&Press>| {
        let scopes = target.as_ref().map(|rec| focus::scope_chain(ctx, rec)).unwrap_or_default();
        let owner = owner_at(ctx, target.as_ref(), &scopes, None);
        if keeps_key(owner, shortcut.input.typed.or(shortcut.input.physical), shortcut.input.mods) {
            return false;
        }
        let Some((rec, press)) = target.as_ref().zip(press) else { return true };
        let typed = press.text.and_then(|at| batch.texts.get(at)).filter(|typed| !typed.claimed);
        let typed = typed.is_some_and(|typed| !text_route(rec, driven, &typed.text).is_empty());
        matches!(press_route(ctx, os, rec, press, driven.or(field_list)), PressRoute::Free)
            && (canvas_key_runs(ctx, rec, press) || !holds_press(owner, Some(rec), press, false, typed))
    };
    let momentary = momentary_spaces(ctx, &batch, document, over_canvas, left_by_stop);
    let canvas_chord = |press: &Press| press.key == Key::Space && (press.mods.is_none() || momentary.contains(&press.place));
    let fresh_space = |press: &Press| !press.repeat && canvas_chord(press);
    // Whether the Space held down from an earlier pass began as the canvas's, and whether the one held down at the end of
    // this batch does: a fresh Space sets it by where it began, a release of the key ends it.
    let space_change = batch
        .presses
        .iter()
        .filter(|press| fresh_space(press))
        .map(|press| (press.place, over_canvas))
        .chain(batch.releases.iter().filter(|up| up.key == Key::Space).map(|up| (up.place, false)))
        .max_by_key(|(place, _)| *place);
    let earlier_canvas_space = current(ctx, |stage| {
        let before = stage.canvas_space_down;
        if let Some((_, now)) = space_change {
            stage.canvas_space_down = now;
        }
        before
    });
    // Whether a repeat's hold fired a command, or began as the canvas's. Its press is the latest fresh press of its key
    // before it in this batch: a fresh canvas Space fires its command only after the routing, so its repeats follow it as
    // they would once the board holds the key, and any other fresh press fires none. With no such press the hold began
    // earlier: the board's record answers, and so does the canvas's Space of an earlier pass that fired no command that
    // holds the key (a plain command, a disabled one, a hold binding still waiting), unless a release of the key before
    // the repeat in this batch ended that hold, which the board has not read yet either.
    let holds_command = |press: &Press| {
        press.repeat
            && press.release.is_some_and(|key| {
                let begun = batch.presses.iter().rev().find(|earlier| !earlier.repeat && earlier.release == Some(key) && earlier.place < press.place);
                match begun {
                    Some(earlier) => over_canvas && fresh_space(earlier),
                    None => {
                        !batch.releases.iter().any(|up| up.key == key && up.place < press.place)
                            && (commands::board::holds_key(ctx, key) || (earlier_canvas_space && key == Key::Space))
                    }
                }
            })
    };
    let canvas_space = |press: &Press| plain_stop && ((over_canvas && fresh_space(press)) || (press.key == Key::Space && holds_command(press)));
    let held_over = capture_holds_across_layers(ctx, &batch, modal, keyboard_popup);
    // The app reads the chord of a command it runs itself from egui's input, so a repeat with the chord's modifiers stays
    // there, as a fresh press of the chord does.
    let command_owns = |chord: &Chord| {
        let viewport = crate::runtime::egui::pass::current_viewport(ctx);
        commands::runs_now(ctx, viewport, chord) || commands::app_runs_now(ctx, viewport, chord)
    };
    let hold_of =
        |key, place| held_over.iter().find(|&&(held, _, end)| held == key && end.is_none_or(|end| place < end)).map(|&(_, across, _)| across);
    let held_at = |key, mods: Mods, place| {
        hold_of(key, place).is_some_and(|across| match across {
            HeldAcross::Modal => true,
            HeldAcross::Popup => {
                // Modified Enter can activate a row or submit a field, unless a command owns the chord.
                (mods.is_none() && !(key == Key::Space && space_types)) || (key == Key::Enter && !command_owns(&Chord::new(mods, key)))
            }
        })
    };
    let held_press = |press: &Press| press.repeat && press.release.is_some_and(|key| held_at(key, press.mods, press.place));
    // The repeat of a popup's Enter that a command owns is that command's alone: the control the focus went to does not
    // take it, though it takes a fresh press of the chord.
    let command_repeat =
        |press: &Press| press.repeat && press.release == Some(Key::Enter) && hold_of(Key::Enter, press.place).is_some() && !held_press(press);
    let mut routed: HashMap<Option<Id>, Routed> = HashMap::new();
    let mut activated: IdMap<(Id, bool)> = IdMap::default();
    let mut consumed = vec![Taken::No; batch.presses.len()];
    let scalar_owned = route_scalar_rows(ctx, &scalar_rows, target.as_ref(), press_captured, &batch, &mut routed, &mut consumed);
    // Whether a component took each text of the pass, as typing, type-ahead or digits; and whether the framework took
    // it from egui's input, so no egui text widget reads it in this pass (`withdraw_taken`).
    let mut taken_texts = vec![false; batch.texts.len()];
    // The canvas's Space types nothing, and its text is no component's: the press stays the shortcut's.
    // So does the Space a pressed control leaves to its command (`pressed_leaves_space`): no list reads it as type-ahead.
    let left_space = |press: &Press| target.as_ref().is_some_and(|rec| pressed_leaves_space(ctx, rec, press));
    let canvas_texts: Vec<usize> =
        batch.presses.iter().filter(|press| canvas_space(press) || left_space(press)).filter_map(|press| press.text).collect();
    // A held-over repeat's text is withdrawn as a claim's is: no field types it.
    let mut withdrawn_texts: Vec<usize> = batch
        .texts
        .iter()
        .enumerate()
        .filter(|(_, typed)| typed.claimed)
        .map(|(at, _)| at)
        .chain(batch.presses.iter().filter(|press| held_press(press)).filter_map(|press| press.text))
        .chain(canvas_texts.iter().copied())
        .collect();
    if let Some(rec) = &target {
        for (press, taken) in batch.presses.iter().zip(&mut consumed).filter(|(press, taken)| !press.canvas && **taken == Taken::No) {
            *taken = if let Some((id, intent)) = hover
                .filter(|(id, _)| Some(*id) != target.as_ref().map(|rec| rec.stop.id))
                .and_then(|(id, held)| Some((id, hover_intent(os, held, press)?)))
            {
                push(&mut routed, Some(id), intent, false);
                Taken::Hover
            } else if held_press(press) {
                Taken::Yes
            } else if canvas_space(press) || command_repeat(press) {
                // Left to the shortcuts, and to the app for a command it runs itself.
                Taken::No
            } else {
                let route = press_route(ctx, os, rec, press, driven.or(field_list));
                apply_press(ctx, rec, press, route, &mut routed, &mut activated)
            };
            stamp(&mut routed, Source { place: press.place, shift: press.mods.shift, mods: press.mods, keypad_enter: press.keypad_enter });
        }
        // The focused stop reads its typing from egui's input when it is a text field (its egui text widget) or an app's
        // own widget; any other taker reads the text as an intent only, and the text leaves egui's input.
        let reads_egui = rec.stop.host || rec.stop.keys.owner == OwnerClass::Text;
        for (at, (typed, taken)) in batch.texts.iter().zip(&mut taken_texts).enumerate() {
            // A claimed text (a claim's, or an Alt shortcut's that the keymap binds) is withdrawn and is no component's
            // typing: its press is not the focused stop's to hold, so the shortcut it comes with still reaches the
            // key stage from a text field or a list, as Alt+F7 or Alt+Q does from a word processor's page.
            if typed.claimed || canvas_texts.contains(&at) {
                continue;
            }
            // A held-over repeat's text is withdrawn and taken with its press.
            if withdrawn_texts.contains(&at) {
                *taken = true;
                continue;
            }
            let route = text_route(rec, driven, &typed.text);
            *taken = !route.is_empty();
            if route.iter().any(|(to, _)| !(reads_egui && *to == rec.stop.id)) {
                withdrawn_texts.push(at);
            }
            for (to, intent) in route {
                push(&mut routed, Some(to), intent, false);
            }
            stamp(&mut routed, Source { place: typed.place, shift: false, mods: Mods::NONE, keypad_enter: false });
        }
    } else {
        // With nothing focused, a plain Enter submits to the window, as an unfocused Escape cancels: a tool's pending
        // edit or a dialog's default button takes it. The arrows nudge the window's canvas content (a tool or the
        // session control on a canvas), unless a modal layer is open. The window's document canvas is its key target
        // (`focus::host_canvas`): Page Up and Down, Home and End page it as they do while it has the focus. What the
        // canvas takes is its alone, as while it has the focus: the app's shortcuts do not run with it too. It takes the
        // arrows with the modifiers it acts on (`KeyUse::nudge_mods`); the others are the app's, as is a page key or an
        // arrow that belongs to a bound command (`canvas_key_runs`).
        let nudges = |press: &Press| {
            canvas.as_ref().is_none_or(|canvas| canvas.stop.keys.nudge_mods.contains(press.mods) && !canvas_key_runs(ctx, canvas, press))
        };
        for (press, taken) in batch.presses.iter().zip(&mut consumed).filter(|(press, taken)| !press.canvas && **taken == Taken::No) {
            if let Some((id, intent)) = hover.and_then(|(id, held)| Some((id, hover_intent(os, held, press)?))) {
                push(&mut routed, Some(id), intent, false);
                *taken = Taken::Hover;
            } else if press.key == Key::Enter && press.mods.is_none() && !press.repeat {
                push(&mut routed, None, Intent::Submit, false);
                *taken = Taken::Yes;
            } else if !modal
                && nudges(press)
                && let Some(nudge) = nudge_of(press)
            {
                routed.entry(None).or_default().nudge = Some(nudge);
                *taken = if canvas.is_some() { Taken::Canvas } else { Taken::Yes };
            } else if let Some(canvas) = &canvas
                && let Some(Intent::Move(mv @ (NavMove::PageUp | NavMove::PageDown | NavMove::Start | NavMove::End), mods)) =
                    keys::intent(os, press.key, press.mods, canvas.stop.role)
                && !canvas_key_runs(ctx, canvas, press)
            {
                push(&mut routed, Some(canvas.stop.id), Intent::Move(mv, mods), false);
                *taken = Taken::Canvas;
            }
        }
    }
    let focused = target.as_ref().map(|rec| rec.stop.id);
    let root = target.as_ref().filter(|rec| rec.stop.root != rec.stop.id && !rec.stop.text).map(|rec| rec.stop.root);
    let record = focus::record(ctx, crate::runtime::egui::pass::current_viewport(ctx));
    let (menu, menu_bar) = (record.menu, record.menu_bar);
    // The web sends a chord's key press and its clipboard event: the command reaches the component once, in the
    // press's place among the frame's events, so an editor reads a paste in order with the keys and texts around it.
    // Undo and Redo have no clipboard event: each of theirs is a press of its own and takes its own step.
    let mut clips = batch.clips.clone();
    clips.dedup_by(|(command, _, _), (before, _, _)| command == before && !matches!(command, EditCommand::Undo | EditCommand::Redo));
    for (command, place, shortcut_chord) in clips {
        let source = Some(Source { place, shift: false, mods: Mods::NONE, keypad_enter: false });
        routed.entry(focused).or_default().items.push(Item {
            intent: Intent::Edit(command),
            discarded: false,
            horizontal: false,
            source,
            reported: None,
            edit_origin: EditOrigin { shortcut_chord, ..EditOrigin::default() },
        });
    }
    let queued = current(ctx, |stage| std::mem::take(&mut stage.queued_edits));
    for (command, edit_origin) in queued {
        push_edit(&mut routed, focused, command, edit_origin);
    }
    let over: Vec<bool> = batch.presses.iter().map(held_press).collect();
    let command_enter = batch.presses.iter().any(command_repeat)
        && batch.presses.iter().zip(&over).filter(|(press, _)| press.key == Key::Enter).all(|(press, over)| *over || command_repeat(press));
    let (shortcuts, held) = owned_shortcuts(ctx, target.as_ref(), &batch, &consumed, &taken_texts, &over, &scalar_owned);
    // The app's own widget, focused or the window's canvas, reads its keys from egui.
    let host = target.as_ref().or(canvas.as_ref()).is_some_and(|rec| rec.stop.host);
    withdraw_taken(ctx, host, &batch, &held, &withdrawn_texts, &scalar_owned);
    let pasted = batch.paste.clone().zip(focused).map(|(content, id)| (id, content));
    // PLAN: a repeat Tab of a held-over key is not gated; `take_nav` reads `batch.tabs` before this hook runs (owner: focus).
    // One Escape press cancels once: its repeats cancel nothing more, in the layer it closed or in what that uncovered.
    let kept: Vec<&EscapePress> = batch.escapes.iter().filter(|escape| !escape.repeat).collect();
    let escapes = craft_behavior::focus::route_escapes(kept.len(), press_captured);
    let mut cancel_mods = None;
    // With a captured press the first kept Escape is the press's; the others are the components' cancels.
    for escape in kept.iter().skip(usize::from(escapes.cancels_press)) {
        // A row's child that claims Escape keeps it; any other returns focus to its row. A text field in a dialog whose
        // fields Escape leaves first (`FocusPolicy::escape_leaves_fields`) takes it to leave the field, as outside a row.
        let claims_escape = target.as_ref().is_some_and(|rec| {
            rec.stop.keys.claims.iter().any(|chord| chord.key == Key::Escape)
                || current(ctx, |stage| stage.last_open_edits.contains(&rec.stop.id))
                || (rec.stop.text && focus::escape_leaves_dialog_fields(ctx))
        });
        if !claims_escape && target.as_ref().is_some_and(|rec| focus::leave_row(ctx, rec.stop.key()).is_some()) {
            continue;
        }
        let source = Some(Source { place: escape.place, shift: false, mods: escape.mods, keypad_enter: false });
        let cancel = Item { intent: Intent::Cancel, discarded: false, horizontal: false, source, reported: None, edit_origin: EditOrigin::default() };
        routed.entry(focused).or_default().items.push(cancel);
        cancel_mods = Some(escape.mods);
    }
    // The Escapes the windows opened from this one handed on are the window's. A modal that opened meanwhile blocks the
    // window they were pressed in, so they reach nothing.
    let handed = current(ctx, |stage| std::mem::take(&mut stage.handed_cancels));
    if !handed.is_empty() && overlay::app_modal_viewport(ctx).is_none() {
        for mods in handed {
            push(&mut routed, None, Intent::Cancel, false);
            cancel_mods = Some(mods);
        }
        // A view that reads what is sent (`Input::Sent`) runs for them as for a key of the window's own.
        current(ctx, |stage| stage.sent += 1);
    }
    // A text opener's list keys arrive as claimed chords, withheld from its text part: they go to the list. The chords
    // fired commands stood for go to the owners of their claims.
    let mut claimed: Vec<(Id, Chord, Option<usize>)> = fired_claims.into_iter().map(|(id, chord)| (id, chord, None)).collect();
    let claim_routes = batch.claimed.iter().enumerate().filter_map(|(at, chord)| {
        let place = batch.claimed_places.get(at).copied();
        let held =
            matches!(chord.key, Key::Enter | Key::Space) && place.is_some_and(|at| batch.repeats.contains(&at) && held_at(chord.key, chord.mods, at));
        (!held).then_some((chord, place))
    });
    for (chord, place) in claim_routes {
        match driven.and_then(|driven| driven.intent_of(chord)) {
            // The intent keeps the chord's place, which tells a held key's auto-repeats from its press.
            Some(intent) => {
                let source = place.map(|place| Source { place, shift: false, mods: chord.mods, keypad_enter: false });
                let item = Item { intent, discarded: false, horizontal: false, source, reported: None, edit_origin: EditOrigin::default() };
                routed.entry(driven.map(|driven| driven.list)).or_default().items.push(item);
            }
            None => {
                // A capture's owner, else the claim's: the focused component's own, then its arena root's, then its
                // menu level's, then the registered menu bar's (keytips hold their letters with no focus), then the
                // document canvas's with nothing focused: a state-dependent claim it holds, else one it declares
                // (`KeyUse::claims`).
                let held = |owner: Option<Id>| held_claims.iter().find(|(id, held)| Some(*id) == owner && held == chord).map(|(id, _)| *id);
                let owner = captures.iter().find(|(_, held)| held == chord).map(|(owner, _)| *owner);
                // An unfocused canvas's delete-key claim is its automatic fallback: one it holds, or one a framework
                // canvas declares (`KeyUse::claims`). An app's own canvas (`Stop::host`) reads a declared chord from
                // egui, so it keeps it. A collection taking bare Delete or Backspace under the pointer keeps it when no explicit
                // owner has it.
                if !press_captured
                    && owner.is_none()
                    && focused.is_none()
                    && menu.is_none()
                    && held(root).is_none()
                    && held(menu_bar).is_none()
                    && (held(record.canvas).is_some()
                        || canvas.as_ref().is_some_and(|canvas| !canvas.stop.host && canvas.stop.keys.claims.contains(chord)))
                    && let Some((id, intent)) = claimed_hover_delete(chord, hover)
                {
                    let source = place.map(|place| Source { place, shift: false, mods: chord.mods, keypad_enter: false });
                    let delete = Item { intent, discarded: false, horizontal: false, source, reported: None, edit_origin: EditOrigin::default() };
                    routed.entry(Some(id)).or_default().items.push(delete);
                    continue;
                }
                claimed.extend(
                    owner
                        .or_else(|| held(focused))
                        .or_else(|| held(root))
                        .or_else(|| held(menu))
                        .or_else(|| held(menu_bar))
                        .or_else(|| held(record.canvas))
                        .or(focused)
                        .or_else(|| canvas.as_ref().map(|canvas| canvas.stop.id))
                        .map(|id| (id, *chord, place)),
                );
            }
        }
    }
    // A release goes to the stop focused when it arrived: an AccessKit request before it may have moved focus.
    let (mut released, mut release_to) = (0, focused);
    for request in &batch.access {
        released += route_releases(batch.releases.get(released..).unwrap_or_default(), Some(request.1), release_to, &mut routed);
        route_access_at(ctx, request, &nodes, &mut routed, &mut activated, &scalar_rows, press_captured);
        if released < batch.releases.len() {
            release_to = focus::focused_rec(ctx).map(|rec| rec.stop.id);
        }
    }
    route_releases(batch.releases.get(released..).unwrap_or_default(), None, release_to, &mut routed);
    sort_release_readers(&mut routed);
    current(ctx, |stage| {
        stage.scalar_rows = scalar_rows;
        stage.scalar_rows.clear();
        stage.routed = routed;
        stage.routed_text_field =
            target.as_ref().filter(|rec| rec.stop.keys.owner == OwnerClass::Text && !rec.stop.keys.is_document_editor()).map(|rec| rec.stop.id);
        stage.command_enter = command_enter;
        stage.escape_places = batch.escapes.iter().filter(|escape| !escape.repeat).map(|escape| escape.place).collect();
        stage.events = batch.events;
        stage.key_plain = batch.presses.iter().map(|press| (press.place, !press.mods.alt && !press.mods.ctrl && !press.mods.cmd)).collect();
        stage.repeats = batch.repeats;
        stage.claimed = claimed;
        stage.activated = activated;
        stage.menu = batch.menu;
        if std::mem::take(&mut stage.fired_menu) {
            stage.menu.push(MenuKey::Focus);
        }
        stage.shortcuts = shortcuts;
        stage.left_clips = batch.left_clips;
        stage.passed = batch.passed;
        if !stage.shortcuts.keys.is_empty() {
            stage.shortcuts.layout = stage.layout.clone();
        }
        stage.pasted = pasted;
        stage.modal_open = modal;
        stage.keyboard_popup = keyboard_popup;
        stage.escape_mods = cancel_mods;
        stage.alt_tapped = alt_tapped;
    });
    take_from_opener(ctx, batch.place + 1);
    escapes
}

/// The Alt and Shift held at the press of the pass's last Escape that became a `Cancel`; `None` when the pass had none.
pub fn escape_mods(ctx: &Context) -> Option<Mods> {
    current(ctx, |stage| stage.escape_mods)
}

/// The window's document canvas as the key target of the running viewport while nothing has the focus: none while a
/// modal layer is open. It takes the window's nudges and page keys, and a fired command whose chord it claims, as it
/// does while it has the focus.
pub(super) fn unfocused_canvas(ctx: &Context) -> Option<StopRec> {
    if overlay::any_open(ctx, overlay::OpenFilter::Modal) { None } else { focus::document_canvas(ctx) }
}

/// The intent a collection under the pointer that takes `held` there reads for `press`, if it takes the press: a plain
/// Delete or Backspace, the platform's rename key, or a fresh Enter, which activates its lead.
fn hover_intent(os: Os, held: super::HoverKeys, press: &Press) -> Option<Intent> {
    if !press.mods.is_none() {
        return None;
    }
    let rename = || keys::intent(os, press.key, press.mods, keys::KeyRole::new().rename(true)) == Some(Intent::Rename);
    match press.key {
        Key::Delete | Key::Backspace if held.delete => Some(Intent::delete(press.key == Key::Delete, craft_behavior::Granularity::Unit)),
        Key::Enter if held.activate && !press.repeat => Some(Intent::Activate),
        _ if held.rename && rename() => Some(Intent::Rename),
        _ => None,
    }
}

/// Give a hovered collection a bare delete key, preserving its forward/backward meaning.
fn claimed_hover_delete(chord: &Chord, hover: Option<(Id, super::HoverKeys)>) -> Option<(Id, Intent)> {
    let (id, target) = hover?;
    if !target.delete || !chord.mods.is_none() {
        return None;
    }
    match chord.key {
        Key::Delete | Key::Backspace => Some((id, Intent::delete(chord.key == Key::Delete, craft_behavior::Granularity::Unit))),
        _ => None,
    }
}

/// Rewrites the indices of `mods`, which count the entries of a list, to count only the entries `kept` says stay.
fn remap_mods(mods: &[(usize, Mods)], kept: &[bool]) -> Vec<(usize, Mods)> {
    mods.iter().map(|(at, held)| (kept.get(..*at).unwrap_or(kept).iter().filter(|stays| **stays).count(), *held)).collect()
}

/// Captures holds already in progress at a layer transition. A repeat before the release still belongs to that hold.
fn capture_holds_across_layers(ctx: &Context, batch: &Batch, modal: bool, popup: Option<Id>) -> Vec<(Key, HeldAcross, Option<usize>)> {
    current(ctx, |stage| {
        let modal_changed = modal != stage.modal_open;
        let popup_changed = popup != stage.keyboard_popup;
        let held: Vec<_> = batch
            .previous_holds
            .iter()
            .filter_map(|&(key, end)| {
                let across = if modal_changed {
                    Some(HeldAcross::Modal)
                } else {
                    stage
                        .held_over
                        .iter()
                        .find(|(held, _)| *held == key)
                        .map(|(_, across)| *across)
                        .or_else(|| (popup_changed && matches!(key, Key::Enter | Key::Space)).then_some(HeldAcross::Popup))
                };
                across.map(|across| (key, across, end))
            })
            .collect();
        stage.held_over = held.iter().filter(|(_, _, end)| end.is_none()).map(|&(key, across, _)| (key, across)).collect();
        held
    })
}

/// Whether `press`, a page key (Page Up or Down, Home, End), an arrow with Cmd, Ctrl or Alt, or Enter with Cmd or Ctrl,
/// of the window's document canvas `canvas`, focused or the unfocused window's key target, belongs to the command the
/// window's keymap binds it to: that app shortcut goes ahead of the canvas's page scroll (Q370), of its nudge and of the
/// forced submit (`Intent::SubmitForce`). A page key or Enter does when its command runs now (`commands::runs_now`). An
/// arrow does when its binding applies to the canvas (`commands::binds_on_canvas`), also while the command is disabled,
/// so a repeated Zoom Out nudges nothing at the smallest zoom; another panel's binding leaves the arrow a nudge. A plain
/// arrow and one with Shift alone are the canvas's steps whatever is bound to them. A canvas's editor part keeps its keys
/// as its input.
fn canvas_key_runs(ctx: &Context, canvas: &StopRec, press: &Press) -> bool {
    let keys = &canvas.stop.keys;
    if !keys.chrome_key || keys.is_document_editor() {
        return false;
    }
    let (viewport, chord) = (crate::runtime::egui::pass::current_viewport(ctx), Chord { mods: press.mods, key: press.key });
    match press.key {
        Key::PageUp | Key::PageDown | Key::Home | Key::End => commands::runs_now(ctx, viewport, &chord),
        Key::Enter if press.mods.cmd || press.mods.ctrl => commands::runs_now(ctx, viewport, &chord),
        key if is_arrow(key) && (press.mods.cmd || press.mods.ctrl || press.mods.alt) => {
            commands::binds_on_canvas(ctx, viewport, canvas.stop.id, &chord)
        }
        _ => false,
    }
}

pub(super) fn push(routed: &mut HashMap<Option<Id>, Routed>, target: Option<Id>, intent: Intent, horizontal: bool) {
    routed.entry(target).or_default().items.push(Item {
        intent,
        discarded: false,
        horizontal,
        source: None,
        reported: None,
        edit_origin: EditOrigin::default(),
    });
}

/// Routes the edit `command` a command fired to `target`, with its shortcut origin.
fn push_edit(routed: &mut HashMap<Option<Id>, Routed>, target: Option<Id>, command: EditCommand, edit_origin: EditOrigin) {
    let edit = Item { intent: Intent::Edit(command), discarded: false, horizontal: false, source: None, reported: None, edit_origin };
    routed.entry(target).or_default().items.push(edit);
}

/// Routes the releases of `releases` that arrived before the event at `until` (all of them when `None`) to the focused
/// stop `focused`. Returns how many releases it went through.
fn route_releases(releases: &[Released], until: Option<usize>, focused: Option<Id>, routed: &mut HashMap<Option<Id>, Routed>) -> usize {
    let count = releases.iter().take_while(|release| until.is_none_or(|until| release.place < until)).count();
    let Some(focused) = focused.filter(|_| count > 0) else { return count };
    let items = &mut routed.entry(Some(focused)).or_default().items;
    for release in releases.iter().take(count) {
        let source = Some(Source { place: release.place, shift: false, mods: Mods::NONE, keypad_enter: false });
        let intent = Intent::release(release.key, release.pointer);
        items.push(Item { intent, discarded: false, horizontal: false, source, reported: None, edit_origin: EditOrigin::default() });
    }
    count
}

/// Puts the intents of each stop that took a release in the order their events arrived, AccessKit ones included.
/// Intents of no one event (a queued edit) keep their order after them.
fn sort_release_readers(routed: &mut HashMap<Option<Id>, Routed>) {
    for routed in routed.values_mut().filter(|routed| routed.items.iter().any(|item| matches!(item.intent, Intent::Release { .. }))) {
        routed.items.sort_by_key(|item| item.source.map_or(usize::MAX, |source| source.place));
    }
}

/// Gives the intents routed so far without a source the press or text `source` they came from: routing stamps each
/// event's intents right after it pushed them, so only that event's are without one.
fn stamp(routed: &mut HashMap<Option<Id>, Routed>, source: Source) {
    for item in routed.values_mut().flat_map(|routed| routed.items.iter_mut()) {
        item.source.get_or_insert(source);
    }
}

/// Who owns the keys at the stop `target`, whose scope chain is `scopes`: its own class and the class of the layer
/// it is in, or `Blocked` under a modal layer. With `below`, only the layers under the layer `below` count.
pub(crate) fn owner_at(ctx: &Context, target: Option<&StopRec>, scopes: &[Id], below: Option<Id>) -> KeyOwner {
    let layer = overlay::key_layer(ctx, scopes, below);
    let mut present: Vec<OwnerClass> = target.map(|rec| rec.stop.keys.owner).into_iter().collect();
    if let overlay::LayerKeys::Class(class) = layer {
        present.push(class);
    }
    key_owner(layer == overlay::LayerKeys::Blocked, &present)
}

/// A modal dialog's Cancel discards its edits together, so a field's draft does not hold Escape there. A modeless
/// window's edits belong to the app, and its field must cancel its own draft first.
pub(crate) fn focus_in_modal_dialog(ctx: &Context) -> bool {
    focus::focused_rec(ctx).is_some_and(|rec| {
        let scopes = focus::scope_chain(ctx, &rec);
        overlay::key_layer(ctx, &scopes, None) == overlay::LayerKeys::Class(OwnerClass::Dialog)
            && scopes.iter().find_map(|id| overlay::entry(ctx, *id)).is_some_and(|entry| entry.rank.is_modal())
    })
}

/// Routes each plain or Shift Up and Down press of the batch to the scalar row the router chooses (`scalar::choose`):
/// the row takes it as a scalar move, and no other route sees it. Interest comes from real components in last pass's
/// draw order, never from a synthetic focus stop. Returns which presses the row took; empty when no row was declared.
fn route_scalar_rows(
    ctx: &Context,
    rows: &[scalar::ScalarRow],
    target: Option<&StopRec>,
    press_captured: bool,
    batch: &Batch,
    routed: &mut HashMap<Option<Id>, Routed>,
    consumed: &mut [Taken],
) -> Vec<bool> {
    let mut owned = if rows.is_empty() { Vec::new() } else { vec![false; batch.presses.len()] };
    let Some(row) = scalar::choose(ctx, rows, target, press_captured) else { return owned };
    for (at, press) in batch.presses.iter().enumerate() {
        let movement = match press.key {
            Key::Up => NavMove::Up,
            Key::Down => NavMove::Down,
            _ => continue,
        };
        if press.canvas || !(press.mods.is_none() || press.mods == Mods::SHIFT) || batch.claimed.contains(&Chord::new(press.mods, press.key)) {
            continue;
        }
        let modifiers = MoveMods::new(press.mods == Mods::SHIFT, false, MoveMods::PLAIN.by);
        routed.entry(Some(row.owner)).or_default().scalar_moves.push((movement, modifiers));
        owned[at] = true;
        consumed[at] = Taken::Yes;
    }
    owned
}

/// The places of the fresh presses of Space with modifiers that run a momentary command at the canvas `document`. The
/// command board counts only the shortcuts that reach it toward a double press: those the canvas takes (`over_canvas`)
/// and those the focused stop leaves (`left_by_stop`, given the shortcut and its press, if it has one).
fn momentary_spaces(
    ctx: &Context,
    batch: &Batch,
    document: Option<Id>,
    over_canvas: bool,
    left_by_stop: impl Fn(&Shortcut, Option<&Press>) -> bool,
) -> Vec<usize> {
    let chord = |press: &Press| press.key == Key::Space && !press.mods.is_none();
    let mut places = Vec::new();
    let Some(document) = document.filter(|_| batch.presses.iter().any(|press| !press.repeat && chord(press))) else { return places };
    let mut reached = Vec::new();
    for shortcut in batch.shortcuts.iter().filter(|shortcut| shortcut.phase == FirePhase::Press) {
        let press = shortcut.press.and_then(|at| batch.presses.get(at));
        let canvas = press.is_some_and(|press| {
            let momentary = chord(press) && commands::board::holds_momentary(ctx, shortcut, &reached, document);
            if momentary {
                places.push(press.place);
            }
            press.canvas || (over_canvas && press.key == Key::Space && (press.mods.is_none() || momentary))
        });
        if canvas || left_by_stop(shortcut, press) {
            reached.push(*shortcut);
        }
    }
    places
}

/// The shortcut events the key owner leaves to the app (9.3), and the presses the focused component holds
/// (`holds_press`). The owner is the focused component's class, or `Blocked` while a modal layer is stacked above the
/// focus; inside a layer its `Overlay.keys` class ranks with the component's. A `Recorder` keeps every key and a `Menu`
/// its navigation keys (`keeps_key`); a text field keeps the text its presses typed. `consumed` is what
/// routing did with each press, `taken_texts` whether a component took each text of the pass, `over` whether each
/// press is a repeat of a key held across a modal or popup transition, which runs no shortcut either, and
/// `scalar_owned` whether a scalar row took each press.
fn owned_shortcuts(
    ctx: &Context,
    target: Option<&StopRec>,
    batch: &Batch,
    consumed: &[Taken],
    taken_texts: &[bool],
    over: &[bool],
    scalar_owned: &[bool],
) -> (Shortcuts, Vec<bool>) {
    let scopes = target.map(|rec| focus::scope_chain(ctx, rec)).unwrap_or_default();
    let owner = owner_at(ctx, target, &scopes, None);
    let own = target.map(|rec| rec.stop.keys.owner);
    let dialog = owner == KeyOwner::Class(OwnerClass::Dialog);
    // The focused component keeps its own keys inside a dialog: a text field its typing, a widget its activation.
    let typing = owner != KeyOwner::Blocked && own == Some(OwnerClass::Text);
    let command_keys = typing && target.is_some_and(|rec| rec.stop.keys.command_keys);
    let held: Vec<bool> = batch
        .presses
        .iter()
        .zip(consumed)
        // The canvas's Space is never the focused stop's; a press the unfocused window's canvas took is the canvas's.
        .enumerate()
        .map(|(at, (press, taken))| {
            // Text an input method committed for the press goes to the text stop that has the IME.
            let typed = press.text.is_some_and(|at| taken_texts[at]) || (press.ime && target.is_some_and(|rec| rec.stop.text));
            // A field also reads Enter from egui, so skipping its held repeat during intent routing would still submit it.
            let held_activation = over[at] && matches!(press.key, Key::Enter | Key::Space) && target.is_some_and(|rec| !rec.stop.host);
            scalar_owned.get(at).copied().unwrap_or(false)
                || held_activation
                || (!press.canvas
                    && !target.is_some_and(|rec| canvas_key_runs(ctx, rec, press))
                    && (matches!(*taken, Taken::Canvas | Taken::Hover) || holds_press(owner, target, press, *taken == Taken::Yes, typed)))
        })
        .collect();
    // Only Up/Down are scalar presses. Summarize paired releases once rather than scanning all presses per shortcut.
    let scalar_releases = batch.presses.iter().zip(scalar_owned).fold([false; 2], |mut held, (press, owned)| {
        if *owned {
            match press.release {
                Some(Key::Up) => held[0] = true,
                Some(Key::Down) => held[1] = true,
                _ => {}
            }
        }
        held
    });
    // A shortcut without a press of its own (a release, or the clipboard event that stands for ⌘C) follows the owner by
    // its modifiers, as its press would.
    let kept: Vec<bool> = batch
        .shortcuts
        .iter()
        .map(|shortcut| {
            let key = shortcut.input.typed.or(shortcut.input.physical);
            // A release in the same batch belongs to its scalar press too; later releases are withheld by the strip.
            // A release that names its own press is judged by that press below (`held`), which already knows whether it
            // was scalar's: only a release with no press of its own is paired to a scalar press by its key here.
            let scalar_release = shortcut.phase == FirePhase::Release
                && shortcut.press.is_none()
                && match key {
                    Some(Key::Up) => scalar_releases[0],
                    Some(Key::Down) => scalar_releases[1],
                    _ => false,
                };
            !scalar_release && !keeps_key(owner, key, shortcut.input.mods) && !shortcut.press.is_some_and(|at| held[at] || over[at])
        })
        .collect();
    let keys = batch.shortcuts.iter().zip(&kept).filter(|(_, stays)| **stays).map(|(shortcut, _)| *shortcut).collect();
    let mods = remap_mods(&batch.mods, &kept);
    (
        Shortcuts {
            keys,
            typing,
            command_keys,
            dialog,
            layout: Layout::default(),
            mods,
            focus_lost: batch.focus_lost,
            pasted: batch.app_paste.clone(),
        },
        held,
    )
}

/// Whether the focused stop `target`, whose keys `owner` owns, holds `press`: the press is its own and reaches neither
/// egui's input, where the app reads its own keys, nor the app's shortcuts. A widget or popup holds the presses its
/// routing `taken`, the keys its filter keeps from the key stage, and the presses whose text it took (`typed`: the
/// type-ahead of a list). A text field holds the presses whose text it took, its typing; the egui text widget behind it
/// reads the text, not the press, and the editing keys, which stay in egui's input. A recorder holds every press and a
/// menu its navigation keys (`keeps_key`), except that a text field in a menu (a menu's search field) keeps the text
/// field's rule: the editing chords it lists reach it as edits before routing (`Strip::press`). The letters a menu's
/// rows' mnemonics name are the menu's claims, held before routing. A key the document canvas leaves to a bound
/// command (`canvas_key_runs`) is not its own: the callers ask that first.
fn holds_press(owner: KeyOwner, target: Option<&StopRec>, press: &Press, taken: bool, typed: bool) -> bool {
    let Some(keys) = target.map(|rec| &rec.stop.keys) else { return false };
    let text = keys.owner == OwnerClass::Text;
    if keeps_key(owner, Some(press.key), press.mods) && !text {
        return true;
    }
    let open = owner != KeyOwner::Blocked;
    let widget = open && matches!(keys.owner, OwnerClass::Widget | OwnerClass::Popup | OwnerClass::PassivePopup);
    // A plain Tab routing left untaken is a scoped command's (`press_route`).
    let tab = keys.keep.keeps_tab() && press.key == Key::Tab && (taken || !press.mods.is_none());
    let arrows = match keys.keep {
        focus::KeepKeys::InlineArrows => matches!(press.key, Key::Left | Key::Right),
        focus::KeepKeys::VerticalArrows => matches!(press.key, Key::Up | Key::Down),
        keep => keep.keeps_block_arrows() && is_arrow(press.key),
    };
    let kept = (tab || arrows) && (!is_arrow(press.key) || keys.keeps_arrow_mods(press.mods));
    (widget && (taken || typed || kept)) || (open && text && typed)
}

/// Whether the key owner `owner` keeps a press of `key` with `mods` held from egui's input and the app's shortcuts
/// (9.3). A `Recorder` keeps every key. A `Menu` keeps its navigation keys, Escape, Enter and the arrows, without Cmd or
/// Ctrl; its rows' mnemonic letters are its claims. Any other key reaches the app: a tool key picks its tool under an
/// open menu, and running a command from a key closes the open popups (`overlay::close_popups`), so ⌘⌥P under an open
/// menu works as it does with the menu closed.
fn keeps_key(owner: KeyOwner, key: Option<Key>, mods: Mods) -> bool {
    match owner {
        KeyOwner::Class(OwnerClass::Recorder) => true,
        KeyOwner::Class(OwnerClass::Menu) => {
            !(mods.cmd || mods.ctrl) && key.is_some_and(|key| matches!(key, Key::Escape | Key::Enter | Key::Left | Key::Right | Key::Up | Key::Down))
        }
        _ => false,
    }
}

/// Where the focused stop `rec` sends the typed `text`, and as what: a digits stop takes its digits, and the rest goes
/// to the list `driven` drives, or to a text or type-ahead stop. Empty when no component takes the text.
fn text_route(rec: &StopRec, driven: Option<Driven>, text: &str) -> Vec<(Id, Intent)> {
    let mut route = Vec::new();
    let rest;
    let text = if rec.stop.role.digits {
        let (found, left) = keys::split_digits(text);
        route.extend(found.into_iter().map(|digit| (rec.stop.id, Intent::Digit(digit))));
        rest = left;
        rest.as_str()
    } else {
        text
    };
    if text.is_empty() {
        return route;
    }
    let letters = !text.trim().is_empty();
    let to = if let Some(driven) = driven.filter(|driven| !driven.text && letters) {
        Some(driven.list)
    } else if matches!(rec.stop.keys.owner, OwnerClass::Text) || (rec.stop.role.type_ahead && letters) {
        Some(rec.stop.id)
    } else {
        None
    };
    route.extend(to.map(|to| (to, Intent::Text(Arc::from(text)))));
    route
}

/// The text a press of `chord` types: a space, or the character of a letter, digit or symbol key, pressed with no Cmd,
/// Ctrl or Alt held (`Chord::is_plain`, the chords typing would trigger).
fn text_of(chord: Chord) -> Option<&'static str> {
    let key = chord.key;
    if !chord.is_plain() {
        return None;
    }
    if key == Key::Space { Some(" ") } else { (key.is_letter() || key.is_digit() || key.is_symbol()).then(|| key.name()) }
}

/// Whether the focused component of the running viewport holds a press of `chord`, as routing decides for the press:
/// it or its menu claims the chord, its routing takes the press or the text the press types (a list's type-ahead), or a
/// menu or recorder has the keys, or the chord is a bare Tab that moves focus from it rather than toggling the panels
/// (`tab_toggles_now`). No app command bound to the chord runs while the component has the focus, and the press reaches
/// egui's input only for the app's own widget (`Stop::host`), which reads its keys there.
pub fn focus_holds(ctx: &Context, chord: Chord) -> bool {
    let Some(rec) = focus::focused_rec(ctx) else { return false };
    let viewport = crate::runtime::egui::pass::current_viewport(ctx);
    let record = focus::record(ctx, viewport);
    if current(ctx, |stage| super::input::focused_claims(&record, stage)).contains(&chord) {
        return true;
    }
    let press = Press {
        keypad_enter: false,
        key: chord.key,
        mods: chord.mods,
        repeat: false,
        in_egui: None,
        release: None,
        text: None,
        canvas: false,
        place: 0,
        held: Vec::new(),
        ime: false,
    };
    if canvas_key_runs(ctx, &rec, &press) {
        return false;
    }
    let driven = Driven::of(ctx, &rec);
    let route = press_route(ctx, crate::runtime::windows::os_of(ctx), &rec, &press, driven.or_else(|| list_of_field(ctx, &rec)));
    let taken = !matches!(route, PressRoute::Free);
    let typed = !pressed_leaves_space(ctx, &rec, &press) && text_of(chord).is_some_and(|text| !text_route(&rec, driven, text).is_empty());
    let owner = owner_at(ctx, Some(&rec), &focus::scope_chain(ctx, &rec), None);
    let bare_tab = chord.key == Key::Tab && !chord.mods.cmd && !chord.mods.ctrl && !chord.mods.alt;
    let traverses = bare_tab && !(super::input::tab_toggles_now(ctx, chord.mods.shift) && super::input::is_chrome_chord(ctx, &chord));
    holds_press(owner, Some(&rec), &press, taken, typed) || traverses
}

/// Takes what the framework handed to one taker out of the running pass's egui input, where the app and egui's text
/// widgets read their keys: one press, one action, and one text, one reader. `held` marks the presses the focused
/// component (or the unfocused window's canvas) holds; the app's own widget (`Stop::host`, `host`) reads its keys from
/// egui, so its presses stay, except the scalar-row presses (`scalar_owned`) the framework routed. `texts` are the
/// places in `Batch::texts` of the texts a claim or a framework taker took. A held press whose release has not come yet
/// leaves its release to the strip.
fn withdraw_taken(ctx: &Context, host: bool, batch: &Batch, held: &[bool], texts: &[usize], scalar_owned: &[bool]) {
    let presses: Vec<&Press> = batch
        .presses
        .iter()
        .zip(held)
        .enumerate()
        .filter(|(at, (press, held))| (!host || scalar_owned.get(*at).copied().unwrap_or(false)) && **held && press.in_egui.is_some())
        .map(|(_, (press, _))| press)
        .collect();
    if presses.is_empty() && texts.is_empty() {
        return;
    }
    let places: Vec<usize> = presses.iter().filter_map(|press| press.in_egui).collect();
    let text_places: Vec<usize> = texts.iter().filter_map(|at| batch.texts.get(*at).and_then(|typed| typed.in_egui)).collect();
    let open = crate::runtime::egui::input::withdraw(ctx, &places, &text_places);
    current(ctx, |stage| {
        for key in presses.iter().zip(open).filter(|(_, open)| *open).filter_map(|(press, _)| press.release) {
            if !stage.consumed.contains(&key) {
                stage.consumed.push(key);
            }
        }
    });
}

/// The keyboard layout of the running viewport.
pub(crate) fn layout_of(ctx: &Context) -> Layout {
    current(ctx, |stage| stage.layout.clone())
}

/// Takes what the opener's window routed this frame to the dropdown lists the running viewport, a popup window, shows:
/// the opener keeps the focus, so the list keys arrive in its window, whose pass runs around this one. Each window counts
/// the places of its own events ([`Batch::place`]), so the taken ones move to the places from `after` on, which follow the
/// ones of this window.
fn take_from_opener(ctx: &Context, after: usize) {
    let Some(opener) = crate::runtime::windows::popup_opener(ctx, crate::runtime::egui::pass::current_viewport(ctx)) else { return };
    let lists = focus::registration::dropdown_lists(ctx);
    if lists.is_empty() {
        return;
    }
    let (taken, repeats) = with(ctx, opener, |stage| {
        let taken: Vec<(Id, Routed)> = lists.iter().filter_map(|list| Some((*list, stage.routed.remove(&Some(*list))?))).collect();
        (taken, stage.repeats.clone())
    });
    current(ctx, |stage| {
        for (list, mut routed) in taken {
            for source in routed.items.iter_mut().filter_map(|item| item.source.as_mut()) {
                let repeat = repeats.contains(&source.place);
                source.place += after;
                stage.repeats.extend(repeat.then_some(source.place));
            }
            match stage.routed.entry(Some(list)) {
                Entry::Occupied(mut own) => own.get_mut().items.extend(routed.items),
                Entry::Vacant(own) => {
                    own.insert(routed);
                }
            }
        }
    });
}

/// Whether the running viewport is the popup window of a dropdown, where the press `shortcut` types text. The key belongs
/// to the opener's typing or to the list, whichever window has the OS focus when it arrives, so it runs no command.
fn types_in_dropdown(in_dropdown: bool, shortcut: &Shortcut) -> bool {
    let key = shortcut.input.typed.or(shortcut.input.physical);
    in_dropdown && shortcut.phase != FirePhase::Release && key.is_some_and(|key| text_of(Chord::new(shortcut.input.mods, key)).is_some())
}

/// Takes the shortcut events the key stage left to the app this pass, for the dispatcher at H7.
///
/// The popup window of a dropdown leaves out the presses that type text (`types_in_dropdown`).
///
/// A press of a chord a chrome command is rebound to fires that command here: it toggles the running viewport's panels
/// and goes no further. A bare Tab never does: the panels' Tab is the nav leg's, behind `tab_toggles_now`, and a bare Tab
/// reaches this list only when the focused stop kept it, so the press is the stop's. Nor does a press a text component
/// that has the keys keeps from the app's commands under the app's typing rule (`waits_for_text`): it stays in the list,
/// where the dispatcher holds it for the text as it holds every other command's chord.
pub(crate) fn take_shortcuts(ctx: &Context) -> Shortcuts {
    let mut shortcuts = current(ctx, |stage| std::mem::take(&mut stage.shortcuts));
    let viewport = crate::runtime::egui::pass::current_viewport(ctx);
    let in_dropdown = crate::runtime::windows::popup_opener(ctx, viewport).is_some() && focus::registration::shows_dropdown(ctx);
    let kept: Vec<bool> = shortcuts
        .keys
        .iter()
        .map(|shortcut| {
            if types_in_dropdown(in_dropdown, shortcut) {
                return false;
            }
            let fires = shortcut.phase == FirePhase::Press && !bare_tab(&shortcut.input) && !waits_for_text(ctx, &shortcuts, shortcut);
            let toggle = fires.then(|| chrome_toggle_of(ctx, &shortcut.input)).flatten();
            toggle.inspect(|toggle| request_chrome_toggle(ctx, viewport, *toggle)).is_none()
        })
        .collect();
    shortcuts.mods = remap_mods(&shortcuts.mods, &kept);
    let mut stays = kept.iter().copied();
    shortcuts.keys.retain(|_| stays.next().unwrap_or(true));
    shortcuts
}

/// Whether a text component that has the keys keeps `shortcut`'s press from the app's commands, as the dispatcher's
/// `typing_at` reads it: a press the window's canvas took is the canvas's, a bound Alt chord the key stage read as the
/// command's (`Shortcut::alt_command`, its key's text the shortcut's own, not an input method's commit) is the
/// command's, and the press's first chord candidate is the one the typing rule is asked about.
fn waits_for_text(ctx: &Context, shortcuts: &Shortcuts, shortcut: &Shortcut) -> bool {
    shortcuts.typing
        && !shortcut.canvas
        && !shortcut.alt_command
        && shortcuts.layout.candidates(&shortcut.input).first().is_some_and(|chord| commands::typing_keeps(ctx, chord, shortcuts.command_keys))
}

/// Tab with no modifier but Shift.
fn bare_tab(input: &KeyInput) -> bool {
    let Mods { cmd, ctrl, alt, .. } = input.mods;
    !(cmd || ctrl || alt) && (input.typed == Some(Key::Tab) || input.physical == Some(Key::Tab))
}

/// Records that the shortcut dispatcher fired a command for the press `input` in the running pass, or holds it for a
/// hold binding's wait, so [`leftover_events`] leaves the press, its auto-repeats until its release, the release and the
/// clipboard event that stood for it to the command. With `repeat`, the command fired for an auto-repeat of a press
/// the dispatcher left (the viewport's `CommandInput::shortcut_repeats` list, else `RootEnv::shortcuts_repeat`): that repeat alone is the command's, and the press's release goes
/// the way of the press.
pub(crate) fn note_fired(ctx: &Context, input: &KeyInput, repeat: bool) {
    let held = input.physical.or(input.typed).filter(|_| !repeat);
    current(ctx, |stage| {
        stage.fired.push((*input, repeat));
        if let Some(key) = held.filter(|key| !stage.fired_down.contains(key)) {
            stage.fired_down.push(key);
        }
    });
}

/// The key, text and clipboard events of the running pass that nothing took, whatever has keyboard focus, in the order
/// they arrived.
///
/// They are the events [`leftover_events`] gives, by the same rules and from the same routing record, except that a
/// focused component does not empty the list: a host that plays keys as its own input beside the focused component (an
/// on-screen keyboard played from the computer keyboard) reads them here. What a component claimed is still not in it:
/// the presses the focused component holds (a text field's typing, a list's keys), the key stage's own keys and the
/// keys a command fired for. While a text field has the keys, the text and clipboard events are its typing, which its
/// egui text widget reads from the input, so none of them is in it either. An app's own egui widget reads its presses
/// from egui's input, where they stay, so the framework knows no claim of it: they are in it.
///
/// Call it once the viewport's content has run. The same in every call of a pass: it reads the pass and changes
/// nothing. A second pass of a frame gets none of the frame's events from egui, so it gets none here: a host reads it
/// every pass and plays each event once.
pub fn unclaimed_events(ctx: &Context) -> Vec<Event> {
    let viewport = crate::runtime::egui::pass::current_viewport(ctx);
    untaken_events(ctx, focus::typing(ctx, viewport))
}

/// The key, text and clipboard events of the running pass that nothing took, in the order they arrived.
///
/// They are the `Key`, `Text`, `Copy`, `Cut`, `Paste` and `PasteImage` events, for a host that runs shortcuts of its own
/// on the input of a window the framework gives it no commands for: an OS window of a dock, whose keys egui hands to
/// that window only. Call it once the viewport's content has run. Other events (pointer, IME, window events) are never
/// in it.
///
/// An event is left over when no component of the viewport has keyboard focus (a framework stop or an app's own
/// widget), the key stage neither took it for itself (Escape, Tab and focus moves, claimed and edit chords, the menu
/// bar's keys) nor handed it to a component (typing, a list's keys), no widget has read it from egui's input since,
/// and the shortcut dispatcher fired no command for it. A press a command fired for holds its key: the key's
/// auto-repeats are the command's too, whether or not they fire it again (the viewport's
/// `CommandInput::shortcut_repeats` list decides first, `RootEnv::shortcuts_repeat` is the fallback), and so is its
/// release. The hold ends at any release of the key, wherever it lands, so the next press and release of the key are
/// left over; a press of it that is no repeat ends it too, at that press, whose own place in the pass keeps the events
/// before it the command's. A press is no repeat as the platform sends it, even where egui reads it as one because the
/// key's release went to another window. A press the dispatcher declined (a chord whose commands are all disabled) is
/// left over, and so are its repeats that fire nothing.
///
/// A clipboard chord the key stage turns into a shortcut press, which no component lists the command of, comes back
/// as the `Copy`, `Cut` or `Paste` event (`PasteImage` for a pasted image), in its place among the other events: each of
/// them keeps its own place beside the events egui still holds, equal ones apart. The event stands for its chord by its
/// typed key and modifiers, so it is the command's where the press that fired the chord carried another physical key (a
/// layout that types the chord's key on another key). That press's own key is the one its command holds, so a release of
/// the chord's typed key, of a press the host holds from an earlier pass, is left over to the host. Empty while a
/// component has focus, as that component owns the keys then. The same in every call of a pass: it reads the pass and
/// changes nothing.
pub fn leftover_events(ctx: &Context) -> Vec<Event> {
    let viewport = crate::runtime::egui::pass::current_viewport(ctx);
    let record = focus::record(ctx, viewport);
    if record.focused.is_some() || record.foreign || crate::runtime::egui::focus::focused(ctx).is_some() {
        return Vec::new();
    }
    untaken_events(ctx, false)
}

/// The key, text and clipboard events of the running pass that neither a component, the key stage nor a command took,
/// read from the pass's routing record whatever has focus: the body of [`leftover_events`] and [`unclaimed_events`].
/// With `typing`, a text field has the keys and the text and clipboard events egui still holds are its typing.
fn untaken_events(ctx: &Context, typing: bool) -> Vec<Event> {
    let platform = craft_keymap::egui::platform(ctx);
    // The keys whose press a command took in an earlier pass and that are still held as this pass's events begin. The
    // key stage ends the hold for the passes after this one (`note_fired_up`); this reading ends it where a fresh press
    // of the key comes, which is where it ends in this pass.
    let (fired, clips, ends, passed, mut down) = current(ctx, |stage| {
        (stage.fired.clone(), stage.left_clips.clone(), stage.hold_ends.clone(), stage.passed.clone(), stage.fired_before.clone())
    });
    let key_of = |input: &KeyInput| input.physical.or(input.typed);
    let same = |input: &KeyInput, other: &KeyInput| key_of(input) == key_of(other) && input.mods == other.mods;
    // A clipboard event carries the chord's typed key alone, as the platform sends no physical key with it, so it stands
    // for a press of another physical key where the layout types the chord's key on another key (Cmd+V, typed on the key
    // I): the event and the press that fired the command are the chord's own.
    let clip_same =
        |input: &KeyInput, other: &KeyInput| key_of(input) == key_of(other) || input.typed.is_some_and(|typed| other.typed == Some(typed));
    // The key a command holds once it took the press `input` stands for, and `None` when no command took it. The key is
    // the fired press's own, which is not always the chord's typed key: Cmd+V typed on the key I holds I, so the release
    // of a V the host holds from an earlier pass stays the host's. A fired press that names no key holds the clip's own,
    // which is the chord's (a clip names its chord's key).
    let took = |input: &KeyInput| -> Option<Key> {
        let (taken, _) = fired.iter().find(|(fired, by_repeat)| !by_repeat && fired.mods == input.mods && clip_same(fired, input))?;
        key_of(taken).or_else(|| key_of(input))
    };
    let mut clips = clips.into_iter().peekable();
    let mut ends = ends.into_iter().peekable();
    let events = ctx.input(|input| input.events.clone());
    let mut left = Vec::with_capacity(events.len());
    // Where each event the input still holds stood among the events the strip left, found from the end, so each event
    // takes its own entry. egui's own consumers take every equal event, so equal events either all stay or all go; for
    // one an app takes by hand from a run of equal events, the one still here is taken to be the last of them, as a
    // widget that reads the input in order takes the first it meets. An event carries no identity to do better.
    let mut places = vec![0; events.len()];
    let mut from = passed.len();
    for (index, event) in events.iter().enumerate().rev() {
        from = passed.get(..from).and_then(|kept| kept.iter().rposition(|kept| kept == event)).unwrap_or(from);
        places[index] = from;
    }
    for (index, event) in events.into_iter().enumerate() {
        // A clip goes back before the first event the strip left after it.
        let place = places[index];
        // The hold of a key the platform sent a fresh press of ends where that press came, so the events before it stay
        // the command's.
        while let Some((key, _)) = ends.next_if(|(_, at)| *at <= place) {
            down.retain(|held| *held != key);
        }
        // A clip at the place a hold ends at is left after it: a press a command fired for holds its key again
        // (`leave_clip`), and an end read after the clip would take that hold back.
        while let Some(clip) = clips.next_if(|clip| clip.at <= place) {
            leave_clip(clip, took, &mut down, &mut left);
        }
        match leftover(&event) {
            Leftover::Key { pressed, repeat } => {
                let Some(input) = KeyInput::from_egui(&event, platform) else { continue };
                // A press of a held key that egui reads as no repeat ends the hold here too, as a press the platform sent
                // as fresh ended it at its own place (`Stage::hold_ends`): this pass's events before the press stay the
                // command's, and the press itself is a fresh one.
                if pressed
                    && !repeat
                    && let Some(at) = key_of(&input).and_then(|key| down.iter().position(|held| *held == key))
                {
                    down.swap_remove(at);
                }
                if pressed && fired.iter().any(|(fired, by_repeat)| *by_repeat == repeat && same(fired, &input)) {
                    // A press a command took holds its key until its release.
                    if let Some(key) = key_of(&input).filter(|key| !repeat && !down.contains(key)) {
                        down.push(key);
                    }
                    continue;
                }
                // A later pass's repeat of a key a command took at its press is the command's whether or not the repeat
                // fires it again (the viewport's `CommandInput::shortcut_repeats` list, else `RootEnv::shortcuts_repeat`): it is known by the key staying down since that press.
                if pressed && repeat && key_of(&input).is_some_and(|key| down.contains(&key)) {
                    continue;
                }
                if !pressed && let Some(at) = key_of(&input).and_then(|key| down.iter().position(|held| *held == key)) {
                    down.swap_remove(at);
                    continue;
                }
                left.push(event);
            }
            Leftover::Plain if !typing => left.push(event),
            Leftover::Plain => {}
            Leftover::Other => {}
        }
    }
    for clip in clips {
        leave_clip(clip, took, &mut down, &mut left);
    }
    left
}

/// Puts `clip` in `left` in [`leftover_events`] when no command took the press it stands for (`took`); a press a command
/// took holds the key `took` names for it in `down` until its release, as a key's own press does.
fn leave_clip(clip: LeftClip, took: impl Fn(&KeyInput) -> Option<Key>, down: &mut Vec<Key>, left: &mut Vec<Event>) {
    let Some(key) = took(&clip.input) else {
        left.push(clip.event);
        return;
    };
    if !down.contains(&key) {
        down.push(key);
    }
}

/// Asks the focused component of the running viewport to take `command` as `Intent::Edit`: in this pass when no
/// component has read its intents in it yet (a system menu pick the host dispatches before the UI), else in the next
/// pass (a pick in the window's own menus or bars, which run in the UI).
/// `false` when it does not list the command, or is the app's own widget (`Stop::host`), whose edits are the app's. A paste asks the platform for the clipboard text, which arrives as
/// the paste event that becomes the intent. Focus is read as it is now: a menu pick returns focus in its pass
/// before its command fires, and the command goes where focus returned. Undo or Redo the component has no step for carries the shortcut origin on (`commands::fall_through`).
pub(crate) fn queue_edit(ctx: &Context, command: EditCommand, edit_origin: EditOrigin) -> bool {
    let viewport = crate::runtime::egui::pass::current_viewport(ctx);
    let Some(id) = focus::focused_rec(ctx).filter(|rec| !rec.stop.host && rec.stop.keys.edits.contains(command)).map(|rec| rec.stop.id) else {
        return false;
    };
    if command == EditCommand::Paste {
        crate::runtime::egui::clipboard::request_paste(ctx);
    } else if with(ctx, viewport, |stage| {
        if !stage.intents_read {
            push_edit(&mut stage.routed, Some(id), command, edit_origin);
        } else {
            stage.queued_edits.push((command, edit_origin));
        }
        stage.intents_read
    }) {
        crate::runtime::egui::repaint::request_of(ctx, viewport);
    }
    true
}

/// The paste the focused component `id` takes this pass.
pub(crate) fn pasted(ctx: &Context, id: Id) -> Option<ClipContent> {
    current(ctx, |stage| stage.pasted.as_ref().filter(|(owner, _)| *owner == id).map(|(_, content)| content.clone()))
}

/// The text of the paste the focused component `id` takes this pass.
pub(crate) fn pasted_text(ctx: &Context, id: Id) -> Option<Arc<str>> {
    pasted(ctx, id).and_then(|content| content.text)
}

/// The collection that takes the list keys of the focused stop: the collection of an open `KeepAnchor` dropdown whose
/// opener has the key focus, or the collection a text field drives.
#[derive(Clone, Copy)]
struct Driven {
    /// The dropdown layer the keys belong to, which Escape closes; `None` for a field outside any dropdown layer.
    layer: Option<Id>,
    /// The collection that takes the keys.
    list: Id,
    /// The focused stop is a field of the collection itself, or one in a popover opened from inside the layer: it keeps
    /// these keys, and only the key that closes the layer (Alt+Up) is not its own.
    inside: bool,
    /// The focused stop is a text opener: its typing and caret keys stay with it, and Tab goes to the list.
    text: bool,
    /// Home and End go to the list; a text stop keeps them for its caret while it holds text.
    ends: bool,
    /// Left and Right go to the list too (a tree): a text stop keeps them for its caret while it holds text.
    tree: bool,
    /// Enter goes to the list; off, a text opener keeps it (its layer's `FocusPolicy::list_enter`), and so does a field
    /// that drives a collection with no lead row.
    enter: bool,
}

/// The collection a text stop inside an open `KeepAnchor` dropdown layer (a search field) or a text field that drives
/// one hands its list keys to. The layer is the innermost `KeepAnchor` scope above the stop; without a driven
/// collection the list is found as for the layer's opener, and Home and End go to it. The layer's popup window does not
/// show the opener, so there the list is the one the layer names.
///
/// A field of a collection (in a row, in the body below the rows, or the one that renames an item) and a field in a
/// popover opened from inside the dropdown keep their keys (`Driven::inside`), as outside a dropdown: Home and End move
/// the caret, Enter submits the field, and Up, Down and the Page keys take the focus out of a row.
///
/// Typed text stays with the field, so the result's `text` is false.
fn list_of_field(ctx: &Context, rec: &StopRec) -> Option<Driven> {
    if !matches!(rec.stop.keys.owner, OwnerClass::Text) {
        return None;
    }
    // Whether a layer above the dropdown, such as a popover opened from inside it, shows the field.
    let mut above = false;
    let layer = focus::scope_chain(ctx, rec).into_iter().find_map(|scope| {
        focus::with(ctx, |state| {
            let record = state.last_scopes.get(&scope)?;
            let dropdown = record.policy.initial == focus::Initial::KeepAnchor;
            above |= !dropdown && record.entering.is_some();
            dropdown.then_some((scope, record.opener))
        })
    });
    match (focus::registration::driven(ctx, rec.stop.id), layer) {
        (Some(drive), layer) => Some(Driven {
            layer: layer.map(|(layer, _)| layer),
            list: drive.list,
            inside: false,
            text: false,
            ends: drive.empty,
            tree: drive.empty && focus::registration::is_tree(ctx, drive.list),
            // With no lead row to activate, Enter stays the field's submit, so the dialog's default button takes it.
            enter: !focus::registration::lacks_lead(ctx, drive.list),
        }),
        (None, Some((layer, opener))) => {
            let (layer, list) = match opener {
                Some(opener) => focus::registration::dropdown_target(ctx, opener).map(|(layer, list, _)| (layer, list))?,
                None => (layer, focus::registration::list_in_popup(ctx, layer)?),
            };
            let inside =
                above || rec.stop.arena == Some(list) || focus::is_row_child(ctx, &rec.stop) || focus::registration::renames(ctx, rec.stop.id);
            Some(Driven { layer: Some(layer), list, inside, text: false, ends: true, tree: false, enter: true })
        }
        (None, None) => None,
    }
}

/// The keys an opener hands to its dropdown's list. Left, Right and Space stay with the opener.
const LIST_KEYS: [Key; 8] = [Key::Up, Key::Down, Key::PageUp, Key::PageDown, Key::Home, Key::End, Key::Enter, Key::Tab];

/// A text opener's popup can open or close while drawing. Register its claims from the finished pass so the next
/// input batch sends the keys to the list only while it is open.
pub(crate) fn claim_dropdown_keys(ctx: &Context) {
    let Some(opener) = focus::focused_rec(ctx).filter(|rec| rec.stop.keys.owner == OwnerClass::Text && !rec.stop.host) else { return };
    let Some(driven) = Driven::of(ctx, &opener) else { return };
    current(ctx, |stage| {
        stage.claims.extend(LIST_KEYS.into_iter().filter(|key| driven.intent(*key).is_some()).map(|key| (opener.stop.id, Chord::plain(key))));
    });
}

impl Driven {
    fn of(ctx: &Context, opener: &StopRec) -> Option<Driven> {
        let (layer, list, policy) = focus::registration::dropdown_target(ctx, opener.stop.key())?;
        let text = matches!(opener.stop.keys.owner, OwnerClass::Text);
        Some(Driven { layer: Some(layer), list, inside: false, text, ends: !text, tree: false, enter: !text || policy.list_enter })
    }

    /// The intent a claimed chord of the opener becomes for the list.
    fn intent_of(self, chord: &Chord) -> Option<Intent> {
        chord.mods.is_none().then(|| self.intent(chord.key)).flatten()
    }

    /// The list intent of a plain key the focused stop hands on: vertical moves and Page keys, Home and End where
    /// `ends` says, Left and Right of a tree, and Enter as the activation where `enter` says. A text opener's Tab accepts the lead too:
    /// there Tab is not the way to the next stop while the list is open. A field `inside` the list hands on none.
    fn intent(self, key: Key) -> Option<Intent> {
        if self.inside {
            return None;
        }
        let moved = |mv| Some(Intent::Move(mv, MoveMods::PLAIN));
        match key {
            Key::Up => moved(NavMove::Up),
            Key::Down => moved(NavMove::Down),
            Key::PageUp => moved(NavMove::PageUp),
            Key::PageDown => moved(NavMove::PageDown),
            Key::Home if self.ends => moved(NavMove::Start),
            Key::End if self.ends => moved(NavMove::End),
            Key::Left if self.tree => moved(NavMove::Back),
            Key::Right if self.tree => moved(NavMove::Forward),
            Key::Enter if self.enter => Some(Intent::Activate),
            Key::Tab if self.text => Some(Intent::Activate),
            _ => None,
        }
    }
}

/// Where one key press of the focused component goes, as `press_route` decides it; `apply_press` acts on it.
enum PressRoute {
    /// Nothing takes it: the press is a shortcut candidate.
    Free,
    /// The intent of a list key, for the focused stop's `Driven` collection, or the menu key of a row part, for the
    /// row's collection.
    List(Id, Intent),
    /// The press as a chord, for a recorder.
    Chord,
    /// A move: out of a row to its collection, along the roving group around the stop, or to the stop itself.
    Move(NavMove, MoveMods),
    /// The stop's activation.
    Activate,
    /// A close of the dropdown layer whose opener has the focus.
    Close(Id),
    /// An intent of the stop.
    Intent(Intent),
    /// A nudge of the stop's content.
    Nudge(Nudge),
}

/// Whether `press` is a plain Space that the focused control `rec` leaves to the command the window's keymap runs with
/// it now (`commands::runs_now`): a pointer press put the focus on the control, so the keyboard never went to it, and
/// Space stays what it was before the click (a video editor's Play after a click on a clip, a toolbar button or a
/// tool) instead of pressing the control a second time. A control the keyboard or a request moved the focus to keeps
/// its Space, and so do a collection, whose Space is its own action (`KeyRole::space`), a text field, a recorder, the
/// controls of a modal layer and the rows of a menu or popup with the focus in it. In a window whose keymap runs
/// nothing with a plain Space, nothing changes.
fn pressed_leaves_space(ctx: &Context, rec: &StopRec, press: &Press) -> bool {
    let stop = &rec.stop;
    press.key == Key::Space
        && press.mods.is_none()
        && !stop.text
        && !stop.role.space
        && stop.keys.owner == OwnerClass::Widget
        && focus::origin(ctx, rec) == Some(focus::FocusOrigin::Press)
        && !ctx.text_edit_focused()
        && !overlay::any_open(ctx, overlay::OpenFilter::Modal)
        && !overlay::popup_layers(ctx).into_iter().any(|layer| focus::focus_in_layer(ctx, layer) == Some(true))
        && commands::runs_now(ctx, crate::runtime::egui::pass::current_viewport(ctx), &Chord { mods: press.mods, key: press.key })
}

/// Where one key press of the focused component goes: the table's row, else the activation keys, else a nudge. The
/// list keys of the focused stop's `Driven` collection go to it first. Reads state only, so a query can ask it.
fn press_route(ctx: &Context, os: Os, rec: &StopRec, press: &Press, driven: Option<Driven>) -> PressRoute {
    let stop = &rec.stop;
    let plain = press.mods.is_none();
    if pressed_leaves_space(ctx, rec, press) {
        return PressRoute::Free;
    }
    if let Some(driven) = driven
        && plain
        && let Some(intent) = driven.intent(press.key)
    {
        return PressRoute::List(driven.list, intent);
    }
    if matches!(stop.keys.owner, OwnerClass::Recorder) {
        // A recorder reads every press as a chord; no intent of the key table applies to it.
        return PressRoute::Chord;
    }
    let chord = Chord { mods: press.mods, key: press.key };
    // A stop that keeps the arrows keeps only those pressed with the modifiers it declares (`nudge_mods`): any other
    // arrow is the shortcuts', ahead of the stop, its roving group and the scroll owner (Cmd+Right past a timeline's
    // time area to the app's nudge), whatever the table makes of it (Alt+Up and Alt+Down past a piano roll that keeps
    // no Alt to the app's commands, not Open and Close). The arrow key, not its move, decides: on macOS Cmd+Left and
    // Cmd+Right are line moves (Start, End), which no stop keeps as arrows, yet a divider must still leave them to the
    // shortcuts. A stop that acts on its moves (`KeyUse::moves`) speaks for its arrows as one that keeps them does.
    // The document canvas leaves the keys of a bound command too (`canvas_key_runs`).
    if undeclared_arrow(&stop.keys, press.key, press.mods) || canvas_key_runs(ctx, rec, press) {
        return PressRoute::Free;
    }
    match keys::intent(os, press.key, press.mods, stop.role) {
        Some(Intent::Move(mv, mods)) => {
            // Up, Down, Page, Home and End leave a row's children: the collection takes the move. A component stop keeps
            // its declared arrows from the roving group around it; a part stop belongs to the component's own group.
            let caret = caret_move(mv, stop.keys.owner);
            let leaves_row = !caret && is_vertical(mv) && focus::is_row_child(ctx, stop);
            let kept = caret || (stop.part.is_none() && stop.keys.keep.keeps_arrow(mv));
            // A stop that does not act on its moves leaves a move key a scoped command around it binds to that
            // command, ahead of its roving group and the scroll owner.
            if !leaves_row && !kept && !stop.role.moves && commands::binds_scoped(ctx, &chord) {
                PressRoute::Free
            } else {
                PressRoute::Move(mv, mods)
            }
        }
        Some(Intent::Activate) => PressRoute::Activate,
        // A collection or focused part that activates on Enter accepts modifiers (in a new tab or window, say); the
        // component reads them. Fields and dialogs keep SubmitForce.
        // A chord that a scoped command of the focused chain binds (Cmd+Enter of a panel's Load as Selection) is that
        // command's, not the stop's activation.
        Some(Intent::SubmitForce) if press.key == Key::Enter && (stop.role.space || stop.part.is_some()) && stop.keys.activate.enter() => {
            if commands::binds_scoped(ctx, &chord) {
                PressRoute::Free
            } else {
                PressRoute::Activate
            }
        }
        Some(Intent::Close) => match driven {
            Some(Driven { layer: Some(layer), .. }) => PressRoute::Close(layer),
            _ => PressRoute::Intent(Intent::Close),
        },
        // The menu key on a part of a collection row (a thumbnail that is a button) asks for the row's menu: the
        // collection opens it at its lead and names the focused part, as a secondary click names the part under the
        // pointer. A child component of the row keeps the key for a menu of its own.
        Some(Intent::ContextMenu) => match stop.part.is_some().then(|| focus::row_collection(ctx, stop)).flatten() {
            Some(list) => PressRoute::List(list, Intent::ContextMenu),
            None => PressRoute::Intent(Intent::ContextMenu),
        },
        Some(intent) => PressRoute::Intent(intent),
        // Enter the key table leaves unbound activates a stop that takes Enter with any modifier held; the component
        // reads the modifiers (Alt+Enter adds the way Alt+click does); a chord a scoped command binds is that command's,
        // not an activation. Enter elsewhere submits with Alt and Shift held or not, which the component reads (a
        // polygonal lasso closes straight on Alt+Enter); Enter chords with Cmd or Ctrl the table leaves unbound are the
        // app's.
        None if press.key == Key::Enter && stop.keys.activate.enter() && (plain || !commands::binds_scoped(ctx, &chord)) => PressRoute::Activate,
        // A stop that takes no Enter and types no text leaves an Enter a scoped command around it binds to that command
        // (a grid's Enter that its host runs as a command), ahead of the submit.
        None if press.key == Key::Enter && stop.keys.owner != OwnerClass::Text && commands::binds_scoped(ctx, &chord) => PressRoute::Free,
        None if press.key == Key::Enter && !press.mods.cmd && !press.mods.ctrl => PressRoute::Intent(Intent::Submit),
        None if press.key == Key::Space && plain && stop.keys.activate.space() => PressRoute::Activate,
        // A control that keeps Tab from the focus order (a node graph) leaves it to a scoped command around it that binds
        // it; a text stop's Tab is its typing.
        None if press.key == Key::Tab && plain && stop.keys.keep.keeps_tab() => {
            if stop.keys.owner != OwnerClass::Text && commands::binds_scoped(ctx, &chord) {
                PressRoute::Free
            } else {
                PressRoute::Intent(Intent::Tab)
            }
        }
        // A document canvas's editor reads Shift+Tab itself (a word processor's outdent, the previous slot of an
        // equation). No other stop that keeps Tab gets it as an intent.
        None if press.key == Key::Tab && press.mods == Mods::SHIFT && stop.keys.keep.keeps_tab() && stop.keys.is_document_editor() => {
            PressRoute::Intent(Intent::BackTab)
        }
        None if stop.role.nudge => nudge_of(press).map_or(PressRoute::Free, PressRoute::Nudge),
        None => PressRoute::Free,
    }
}

/// Whether a stop that keeps `keep` keeps the arrow `key` itself, whatever move the key maps to on this platform.
fn keeps_arrow_key(keep: focus::KeepKeys, key: Key) -> bool {
    match key {
        Key::Left => keep.keeps_arrow(craft_behavior::NavMove::Back),
        Key::Right => keep.keeps_arrow(craft_behavior::NavMove::Forward),
        Key::Up => keep.keeps_arrow(craft_behavior::NavMove::Up),
        Key::Down => keep.keeps_arrow(craft_behavior::NavMove::Down),
        _ => false,
    }
}

/// Whether an arrow `key` pressed with `mods` is one a stop with `keys` takes yet leaves to the shortcuts: the stop
/// keeps or acts on that arrow, but not with these modifiers (`KeyUse::nudge_mods`).
pub(super) fn undeclared_arrow(keys: &focus::KeyUse, key: Key, mods: Mods) -> bool {
    is_arrow(key) && (keeps_arrow_key(keys.keep, key) || keys.moves) && !keys.keeps_arrow_mods(mods)
}

fn is_arrow(key: Key) -> bool {
    matches!(key, Key::Left | Key::Right | Key::Up | Key::Down)
}

fn is_vertical(mv: NavMove) -> bool {
    matches!(mv, NavMove::Up | NavMove::Down | NavMove::PageUp | NavMove::PageDown | NavMove::Start | NavMove::End)
}

/// Whether the move `mv` of a stop with the key class `owner` is its caret's: Home and End of a text field (a row's
/// rename editor, a search field in a toolbar), which neither its row nor a roving group around it takes.
fn caret_move(mv: NavMove, owner: OwnerClass) -> bool {
    matches!(mv, NavMove::Start | NavMove::End) && owner == OwnerClass::Text
}

/// Whether a press of `key` with `mods` takes the focus off the text field that has it in `viewport`, as `apply_press`
/// moves it. Read by the input hook.
pub(super) fn leaves_field(ctx: &Context, viewport: ViewportId, os: Os, key: Key, mods: Mods) -> bool {
    matches!(key, Key::Up | Key::Down | Key::PageUp | Key::PageDown)
        && focus::field_left_by(ctx, viewport, |stop| match keys::intent(os, key, mods, stop.role) {
            Some(Intent::Move(mv, mods)) if !caret_move(mv, stop.keys.owner) => Some((mv, mods)),
            _ => None,
        })
}

/// Acts on the route `press_route` gave `press` of the focused stop `rec`. Returns whether the component's intents
/// took the press.
fn apply_press(
    ctx: &Context,
    rec: &StopRec,
    press: &Press,
    route: PressRoute,
    routed: &mut HashMap<Option<Id>, Routed>,
    activated: &mut IdMap<(Id, bool)>,
) -> Taken {
    let stop = &rec.stop;
    let id = Some(stop.id);
    match route {
        PressRoute::Free => return Taken::No,
        PressRoute::List(list, intent) => push(routed, Some(list), intent, false),
        // Repeats are no chords.
        PressRoute::Chord if press.repeat => {}
        PressRoute::Chord => routed.entry(id).or_default().chords.push(Chord { mods: press.mods, key: press.key }),
        PressRoute::Move(mv, mods) => {
            let horizontal = matches!(press.key, Key::Left | Key::Right);
            let caret = caret_move(mv, stop.keys.owner);
            let kept = caret || (stop.part.is_none() && stop.keys.keep.keeps_arrow(mv));
            if let Some(owner) = (!caret && is_vertical(mv)).then(|| focus::leave_row(ctx, stop.key())).flatten() {
                push(routed, Some(owner), Intent::Move(mv, mods), horizontal);
            } else if kept || focus::roving_move(ctx, stop.key(), mv, mods, horizontal).is_none() {
                // Page, Home and End go to the scroll owner around the stop.
                push(routed, id, Intent::Move(mv, mods), horizontal);
            }
        }
        PressRoute::Activate => route_activate(ctx, rec, press.repeat, routed, activated),
        PressRoute::Close(layer) => overlay::request_close(ctx, layer, overlay::CloseReason::Requested),
        PressRoute::Intent(intent) => push(routed, id, intent, false),
        PressRoute::Nudge(nudge) => routed.entry(id).or_default().nudge = Some(nudge),
    }
    Taken::Yes
}

/// `Activate` of a group member goes to the group's root, which reads `activated_member`. A child or part of a
/// collection row activates itself. `repeat` tells an auto-repeat of a held key; a member that a press and repeats
/// activate in one pass is activated by the press.
fn route_activate(ctx: &Context, rec: &StopRec, repeat: bool, routed: &mut HashMap<Option<Id>, Routed>, activated: &mut IdMap<(Id, bool)>) {
    let target = if rec.stop.group.is_some() && !focus::is_row_child(ctx, &rec.stop) {
        let id = rec.stop.id;
        let pressed = activated.get(&rec.stop.root).is_some_and(|&(member, repeat)| member == id && !repeat);
        activated.insert(rec.stop.root, (id, repeat && !pressed));
        rec.stop.root
    } else {
        rec.stop.id
    };
    push(routed, Some(target), Intent::Activate, false);
}

/// An arrow press as a nudge: a unit direction, with the modifiers and the keys held at the press.
fn nudge_of(press: &Press) -> Option<Nudge> {
    let direction = match press.key {
        Key::Left => -Vec2::X,
        Key::Right => Vec2::X,
        Key::Up => -Vec2::Y,
        Key::Down => Vec2::Y,
        _ => return None,
    };
    Some(Nudge { direction, mods: press.mods, held: press.held.clone() })
}

/// Whether `node` is a component's own focusable sub-node with no focus stop of its own (a radial menu item): a Focus
/// or Click request on it reaches its owner as `Intent::Access` naming the part. A collection item's node is not one:
/// the focus request makes its row the current item, and a Click activates the collection as before.
fn stopless_part(ctx: &Context, node: &Node) -> bool {
    node.part.is_some_and(|part| part.key != super::ITEM_NODE) && focus::stop_rec(ctx, (node.owner, node.part)).is_none()
}

/// Routes an AccessKit action request to the owner of its target node, whatever the focus (9.2 rule 2). A request
/// that acts on a disabled node, or sets a value to NaN or infinity, is dropped before it moves focus.
fn route_access(
    ctx: &Context,
    request: &Action,
    nodes: &HashMap<u64, Node>,
    routed: &mut HashMap<Option<Id>, Routed>,
    activated: &mut IdMap<(Id, bool)>,
    scalar_rows: &[scalar::ScalarRow],
    press_captured: bool,
) {
    if (request.edits_text() || request.selects_text())
        && request
            .1
            .as_ref()
            .is_some_and(|report| crate::runtime::access::text::reported(ctx, report.owner).is_none_or(|live| live.edit_target != report.edit_target))
    {
        return;
    }
    let node = nodes.get(&request.node()).or_else(|| {
        if request.edits_text() || request.selects_text() {
            request.1.as_ref().and_then(|report| {
                let live = crate::runtime::access::text::reported(ctx, report.owner)?;
                if live.edit_target == report.edit_target { nodes.get(&report.owner) } else { None }
            })
        } else {
            None
        }
    });
    let Some(node) = node.copied() else { return };
    // A node behind a modal layer is inert: no request on it focuses, acts or reaches its owner. Nor does one on a node of
    // a layer that fades out.
    if node.inert || node.exiting || (!node.enabled && request.acts()) {
        return;
    }
    if matches!(request.kind(), ActionKind::SetValue(value) if !value.is_finite()) {
        return;
    }
    let owner = Some(node.owner);
    let stopless = stopless_part(ctx, &node);
    // A request that only scrolls (a screen reader's Scroll Into View) shows the node and leaves focus where it is, as
    // does a Click on a node whose press keeps the focus.
    let keeps = node.keeps_focus && matches!(request.kind(), ActionKind::Click);
    if node.focusable && nodes.contains_key(&request.node()) && !request.scrolls() && !keeps {
        let target = node.part.map_or(focus::FocusTarget::Id(node.owner), |part| focus::FocusTarget::Part(node.owner, part));
        focus::request_now(ctx, target);
    }
    if matches!(request.kind(), ActionKind::Click) {
        routed.entry(owner).or_default().access_click = Some(node.part);
    }
    if matches!(request.kind(), ActionKind::Increment | ActionKind::Decrement)
        && (node.part.is_none() || node.focusable)
        && let Some(row) = scalar_rows.iter().find(|row| node.owner == row.slider || Some(node.owner) == row.editor)
    {
        if !scalar::captured(ctx, press_captured) && scalar::allowed(ctx, row) {
            let movement = if matches!(request.kind(), ActionKind::Increment) { NavMove::Forward } else { NavMove::Back };
            routed.entry(Some(row.owner)).or_default().scalar_moves.push((movement, MoveMods::PLAIN));
        }
        return;
    }
    match request.kind() {
        // A focusable row of a collection reaches the collection as a request for that row too: Focus moves the lead,
        // Click picks the row it names (and activates the item as a pointer click on the row does), and ShowContextMenu
        // opens the row's menu.
        ActionKind::Focus | ActionKind::Click | ActionKind::ShowContextMenu if node.part.is_some_and(|part| part.key == super::ITEM_NODE) => {
            push(routed, owner, Intent::Access(request.request(node.part)), false);
            if let (ActionKind::Click, Some(item)) = (request.kind(), node.item) {
                push(routed, Some(item), Intent::Activate, false);
            }
        }
        // In any component, a focusable sub-node with no focus stop of its own (a pointer-only part, such as a radial
        // menu item) reaches its owner as `Intent::Access(Focus)` naming the part: the component decides what focusing
        // it means. A sub-node with a stop, and the component's own node, take the focus above and send no intent.
        ActionKind::Focus if node.focusable && !stopless => {}
        ActionKind::Expand | ActionKind::Collapse if node.expanded.is_some() => {
            if node.expanded == Some(matches!(request.kind(), ActionKind::Collapse)) {
                // The request on a part with no stop that says its click opens and closes (`SubNode::expands_by_click`)
                // becomes a click in its owner's inputs step, if the owner takes a click this pass.
                let clicked = node.part.filter(|_| node.expands_by_click && (!node.focusable || stopless));
                if let Some(part) = clicked {
                    routed.entry(owner).or_default().expand_clicks.push(part);
                }
                // A submenu never toggles on a click. Give it the direction, as for a chevron with no stop.
                if node.submenu || clicked.is_some() || (node.part.is_some() && !node.focusable) {
                    push(routed, owner, Intent::Access(request.request(node.part)), false);
                    return;
                }
                // A popup that a part with no node opens (a corner mark) is opened and closed by that part.
                if let Some(part) = node.toggle {
                    push(routed, owner, Intent::Access(request.request(Some(part))), false);
                    return;
                }
                match focus::stop_rec(ctx, (node.owner, node.part)).filter(|rec| rec.stop.group.is_some()) {
                    Some(rec) => route_activate(ctx, &rec, false, routed, activated),
                    None => push(routed, owner, Intent::Activate, false),
                }
            }
        }
        ActionKind::Click if node.part.is_some() && (!node.focusable || stopless) => {
            push(routed, owner, Intent::Access(request.request(node.part)), false);
        }
        // A part's context menu is that part's, whether it holds a stop or not (`Cx::part_context_menu`).
        ActionKind::ShowContextMenu if node.part.is_some() => push(routed, owner, Intent::Access(request.request(node.part)), false),
        ActionKind::Click => match focus::stop_rec(ctx, (node.owner, node.part)).filter(|rec| rec.stop.group.is_some()) {
            Some(rec) => route_activate(ctx, &rec, false, routed, activated),
            None => push(routed, owner, Intent::Activate, false),
        },
        ActionKind::Increment | ActionKind::Decrement if node.part.is_some() && (node.numeric || !node.focusable) => {
            push(routed, owner, Intent::Access(request.request(node.part)), false);
            if let Some(part) = node.part.filter(|_| node.numeric && node.focusable) {
                routed.entry(owner).or_default().numeric_parts.push(part);
            }
        }
        ActionKind::Increment => push(routed, owner, Intent::Move(NavMove::Forward, MoveMods::PLAIN), false),
        ActionKind::Decrement => push(routed, owner, Intent::Move(NavMove::Back, MoveMods::PLAIN), false),
        ActionKind::ShowContextMenu => push(routed, owner, Intent::ContextMenu, false),
        ActionKind::SetValue(value) => routed.entry(owner).or_default().set_value = Some((node.part, value)),
        ActionKind::Focus | ActionKind::Expand | ActionKind::Collapse | ActionKind::Other => {
            push(routed, owner, Intent::Access(request.request(node.part)), false)
        }
    }
}

/// `route_access`, with the intents the request routes given its place `place` among the frame's events, so an editor
/// reads them in order with its keys and text. Intents routed before it keep their sources.
fn route_access_at(
    ctx: &Context,
    (request, place): &(Action, usize),
    nodes: &HashMap<u64, Node>,
    routed: &mut HashMap<Option<Id>, Routed>,
    activated: &mut IdMap<(Id, bool)>,
    scalar_rows: &[scalar::ScalarRow],
    press_captured: bool,
) {
    let starts: HashMap<_, _> = routed.iter().map(|(owner, routed)| (*owner, routed.items.len())).collect();
    route_access(ctx, request, nodes, routed, activated, scalar_rows, press_captured);
    for (owner, routed) in routed.iter_mut() {
        for item in routed.items.iter_mut().skip(starts.get(owner).copied().unwrap_or(0)) {
            item.source = Some(Source { place: *place, shift: false, mods: Mods::NONE, keypad_enter: false });
            item.reported.clone_from(&request.1);
        }
    }
}

/// The components the running pass's intents are routed to (keys, AccessKit requests, edits): a memoized view that
/// holds one runs, so the component takes them.
pub(crate) fn routed_to(ctx: &Context) -> Vec<Id> {
    let (mut routed, menu_keys) = current(ctx, |stage| (stage.routed.keys().flatten().copied().collect::<Vec<_>>(), !stage.menu.is_empty()));
    // The menu keys of the pass go to the menu bar the last pass registered.
    if menu_keys {
        routed.extend(focus::menu_bar(ctx, crate::runtime::egui::pass::current_viewport(ctx)));
    }
    routed
}

/// The member whose `Activate` the group `root` reads this pass. A layer that fades out takes no input, so while its
/// body is drawn no member is activated: a delayed request for a member of a dismissed menu changes no selection.
pub(crate) fn activated_member(ctx: &Context, root: Id) -> Option<Id> {
    if overlay::drawing_exiting(ctx) {
        return None;
    }
    current(ctx, |stage| stage.activated.get(&root).map(|&(member, _)| member))
}

/// Whether only the auto-repeats of a held key activated the member that `activated_member` names for `root`.
pub(crate) fn member_repeats(ctx: &Context, root: Id) -> bool {
    !overlay::drawing_exiting(ctx) && current(ctx, |stage| stage.activated.get(&root).is_some_and(|&(_, repeat)| repeat))
}
