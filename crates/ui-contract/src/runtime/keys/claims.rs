//! Chord claims and captures, and the held Escape of an edit run.

use super::{CaptureClaimed, ReturnedPress, current, insert_claimed};
use craft_keymap::{Chord, Key};

crate::stays!(Chord);
use egui::{Context, Id};

/// Whether a press of `chord` claimed for `id` is held from its reader this pass: it was
/// claimed by a capture outside any dialog while an established modal stands
/// (`publish_outside_hold`), so reading it before the dialog host runs -- as the window
/// move and size modes do, in the app UI ahead of the host -- must not take it under the
/// modal. It stays claimed and recorded, so the host returns it for the modal's capture
/// or one above it, or, when the modal has closed, turned modeless or been revealed, the
/// host lifts the hold and the owner reading after it takes the press in that same pass.
/// A press only a state-dependent claim owns is no capture's and is never held here.
fn held_outside(stage: &super::Stage, id: Id, chord: Chord) -> bool {
    stage.outside_held.is_some()
        && stage.capture_claimed.iter().any(|claimed| claimed.owner == id && claimed.chord == chord && claimed.under.is_none())
}

/// Reads the claimed chord: whether it arrived this pass for `id`, consuming it. Also true for a chord
/// withheld from the component's text or editor part. A press held under an established
/// modal (`held_outside`) reads as not arrived until the dialog host lifts or returns it.
#[doc(hidden)]
pub fn take_claimed(ctx: &Context, id: Id, chord: Chord) -> bool {
    if crate::runtime::measure::active(ctx) {
        return false;
    }
    current(ctx, |stage| {
        if held_outside(stage, id, chord) {
            return false;
        }
        match stage.claimed.iter().position(|(owner, claimed, _)| *owner == id && *claimed == chord) {
            Some(at) => {
                stage.claimed.remove(at);
                true
            }
            None => false,
        }
    })
}

/// Reads the earliest claimed chord of `id` that is one of `chords`, consuming it: the claimed chords of a frame come
/// back in the order they were pressed.
#[doc(hidden)]
pub fn take_first_claimed(ctx: &Context, id: Id, chords: &[Chord]) -> Option<Chord> {
    take_first_claimed_placed(ctx, id, chords).map(|(chord, _)| chord)
}

/// Like `take_first_claimed`, and also returns the chord's place among the frame's events, which intents carry too
/// (`Intents::take_where_placed`); a fired command's claim has none.
pub fn take_first_claimed_placed(ctx: &Context, id: Id, chords: &[Chord]) -> Option<(Chord, Option<usize>)> {
    if crate::runtime::measure::active(ctx) {
        return None;
    }
    current(ctx, |stage| {
        let at =
            stage.claimed.iter().position(|(owner, claimed, _)| *owner == id && chords.contains(claimed) && !held_outside(stage, id, *claimed))?;
        let (_, chord, place) = stage.claimed.remove(at);
        Some((chord, place))
    })
}

/// Records that `owner` has an open edit run: the next Escape cancels the run and stays with the component. Like the
/// claims below, a replay of the run that recorded it records it again: a focused view replays while nothing reaches it.
pub(crate) fn hold_escape(ctx: &Context, owner: Id) {
    crate::runtime::replay::journal(ctx, || owner, |ctx, &owner| hold_escape(ctx, owner));
    current(ctx, |stage| stage.open_edits.push(owner));
}

/// A state-dependent claim of `owner`, held from the next frame's input hook on while `owner` is the focused
/// component, or the window's document canvas while nothing has focus and no modal layer is open.
#[doc(hidden)]
pub fn claim(ctx: &Context, owner: Id, chord: Chord) {
    crate::runtime::replay::journal(ctx, || (owner, chord), |ctx, &(owner, chord)| claim(ctx, owner, chord));
    current(ctx, |stage| stage.claims.push((owner, chord)));
}

/// Claims bare Escape for a focused component's ongoing primary pointer edit. A later Escape in the same input
/// batch as that press's release waits until the release has ended the edit, just like an unclaimed Escape.
#[doc(hidden)]
pub fn claim_primary_drag_escape(ctx: &Context, owner: Id) {
    crate::runtime::replay::journal(ctx, || owner, |ctx, &owner| claim_primary_drag_escape(ctx, owner));
    current(ctx, |stage| {
        stage.primary_drag_escape = Some(owner);
        stage.claims.push((owner, Chord::plain(Key::Escape)));
    });
}

/// The tool host claims the next pass's lone Alt tap for `owner` at the end of a pass, as it claims chords.
#[doc(hidden)]
pub fn claim_alt_tap(ctx: &Context, owner: Id) {
    current(ctx, |stage| stage.alt_claims.push(owner));
}

/// Reads this pass's lone Alt tap for the claimer `owner`.
#[doc(hidden)]
pub fn take_alt_tap(ctx: &Context, owner: Id) -> bool {
    if crate::runtime::measure::active(ctx) {
        return false;
    }
    current(ctx, |stage| (stage.alt_tapped == Some(owner)).then(|| stage.alt_tapped = None).is_some())
}

/// Hands the first of `chords` (a fired command's keys, in binding order) that the focused component claims, as it is
/// focused now, to the claim's owner in the next pass, as a press of the chord arrives: a command run from a menu or
/// the palette whose key a component claims (a canvas tool's Delete) reaches the component as that key, so key and
/// menu share one path. A menu pick returns focus in its pass before its command fires. With nothing focused the
/// window's document canvas stands for the focused component, as it takes the window's nudges
/// (`route::unfocused_canvas`). `false` when that component claims none of them.
pub(crate) fn fire_claimed(ctx: &Context, chords: &[Chord]) -> bool {
    let Some(rec) = crate::runtime::focus::focused_rec(ctx).or_else(|| super::route::unfocused_canvas(ctx)) else { return false };
    let root = (rec.stop.root != rec.stop.id && !rec.stop.text).then_some(rec.stop.root);
    let found = current(ctx, |stage| {
        let held = |chord: &Chord| {
            let owns = |owner: &Id| *owner == rec.stop.id || Some(*owner) == root;
            let state = stage.last_claims.iter().chain(&stage.claims).find(|(owner, held)| held == chord && owns(owner));
            state.map(|(owner, _)| *owner).or_else(|| rec.stop.keys.claims.contains(chord).then_some(rec.stop.id))
        };
        chords.iter().find_map(|chord| held(chord).map(|owner| (owner, *chord)))
    });
    let Some(claim) = found else { return false };
    current(ctx, |stage| stage.fired_claims.push(claim));
    crate::runtime::egui::repaint::request_of(ctx, crate::runtime::egui::pass::current_viewport(ctx));
    true
}

/// Holds `chord` for `owner` from the next input hook on, whichever component has focus: the key stage withholds
/// it from every component and `take_claimed` reads it. Used while a container is in a mode that owns the arrow
/// keys, Enter and Escape (the window move and size modes, 16.3); the claim lapses when it is not renewed.
/// Every press is delivered, auto-repeats included: a held arrow keeps moving the window.
#[doc(hidden)]
pub fn capture(ctx: &Context, owner: Id, chord: Chord) {
    capture_presses(ctx, owner, chord, false, crate::runtime::overlay::running_dialog(ctx), false);
}

/// Like [`capture`], but the hold is deliberate past the dialog closing: a footer's held Enter
/// and button letters stay held for one frame after its question closes, so the press that
/// answered it cannot act again underneath. Only a footer registers this; an ordinary capture
/// of a closing dialog ends with it (`end_dialog_captures`).
#[doc(hidden)]
pub fn capture_holdover(ctx: &Context, owner: Id, chord: Chord) {
    capture_presses(ctx, owner, chord, false, crate::runtime::overlay::running_dialog(ctx), true);
}

/// Like [`capture`], but only a fresh press is delivered: an auto-repeat of the held chord is
/// withheld from every component like a fresh press, yet reaches no one, so holding the chord
/// cannot act again. For one-shot chords (an access key, a toggle shortcut) whose owner must
/// act once per physical press; the first capture of a chord owns it, so registering this
/// before another consumer's capture of the same chord gives this owner the chord.
#[doc(hidden)]
pub fn capture_fresh(ctx: &Context, owner: Id, chord: Chord) {
    capture_presses(ctx, owner, chord, true, crate::runtime::overlay::running_dialog(ctx), false);
}

/// Ends the captures `dialog` registered: it closed, so the next pass's press must not be claimed
/// for an owner that is gone and read by no one, fresh-only or plain (a sampling Escape, a resample
/// Alt+key). Captures of other owners stay: a live owner outside the dialog, or in a dialog under
/// it, still takes its press, and a deliberate holdover (`capture_holdover`, a footer's held Enter
/// and button letters) keeps its one frame after the question closes. A capture still wanted is
/// renewed by its owner in the pass after the change, as captures lapse when not renewed.
/// Gives a returned press back to the outside owner it was taken from, unread: the covering
/// modal closed, or its hold lifted, before any capture took the press, so the owner
/// reading after the host takes it in this same pass, as the hold's own documentation
/// promises. It is claimed and recorded again, so a later hold this pass can return it
/// once more and `held_outside` reads it as it did before the return.
fn restore_outside(stage: &mut super::Stage, press: ReturnedPress) {
    if let Some((owner, under, holdover)) = press.restore {
        insert_claimed(&mut stage.claimed, (owner, press.chord, press.place));
        stage.capture_claimed.push(CaptureClaimed { owner, chord: press.chord, under, holdover, repeat: press.repeat, place: press.place });
    }
}

pub(crate) fn end_dialog_captures(ctx: &Context, dialog: Id) {
    current(ctx, |stage| {
        // The modal whose hold covered outside captures is gone, whether it closed between
        // passes or during the show: the hold lifts at once, so an outside owner reading
        // before the host in the first pass after the close, or after it in the closing
        // pass, takes its press again.
        if stage.outside_hold == Some(dialog) {
            stage.outside_hold = None;
        }
        if stage.outside_held == Some(dialog) {
            stage.outside_held = None;
        }
        stage.captures.retain(|(_, _, _, under, holdover)| *holdover || *under != Some(dialog));
        // A press returned for the closed dialog's own capture has nowhere to go, unless it
        // was taken from an owner outside any dialog, which takes it back unread; one
        // returned for a dialog under the closed one still waits for that dialog's capture.
        // The closed dialog also leaves every waiting press's eligible list: a successor
        // opening under the same id is a new question and must not inherit a pending key
        // meant for the opening that closed.
        for press in std::mem::take(&mut stage.returned_presses) {
            if press.covering == dialog {
                restore_outside(stage, press);
            } else {
                let mut press = press;
                press.above.retain(|above| *above != dialog);
                stage.returned_presses.push(press);
            }
        }
    });
}

/// Ends the captures registered under `dialogs`: a modal stands over them, so an owner there
/// that renews its capture while covered (a sampling row's Escape, registered with no
/// top-modal gate) must not claim the next pass's press from under the modal. The host calls
/// this after showing its dialogs, so a renewal made during the show is ended before the
/// next pass claims anything; captures outside any dialog and in the modal or above it stay.
pub(crate) fn end_captures_under(ctx: &Context, dialogs: &[Id]) {
    if dialogs.is_empty() {
        return;
    }
    current(ctx, |stage| {
        stage.captures.retain(|(_, _, _, under, _)| under.is_none_or(|under| !dialogs.contains(&under)));
        // A press still waiting for a capture under the modal expires with those captures:
        // the covered dialog renewing during its show must not read it under the cover.
        // One whose eligible list still names a dialog not under the modal waits for that
        // dialog's capture instead.
        stage.returned_presses.retain(|press| !dialogs.contains(&press.covering) || press.above.iter().any(|above| !dialogs.contains(above)));
    });
}

/// A dialog newly took the top (`dialog`): captures registered beneath it end, and a press this
/// pass already claimed for an owner beneath it is returned, to be delivered in the next pass to
/// whoever captures the chord then, as the covering dialog's own access key or shortcut does
/// from its first show. Without this, a dialog opened without a `Context` (plain `open`,
/// `open_child`, a child request, the startup queue) retains the covered dialog's capture for
/// one pass: the press is claimed for an owner that no longer reads it and the covering dialog
/// never sees it, whether the covering dialog is modal or modeless (a hosted dialog registers
/// its shortcut only while it is topmost). A modal also ends and returns the captures outside
/// any dialog, which it blocks; a modeless cover leaves those live owners their press, as it
/// leaves the captures of the dialogs in `above` (modeless dialogs over a modal taking effect)
/// and in `keep` (a modal newly taking effect under a newly opened modeless top, whose own
/// press is still its own though only the top dialog's capture may take a returned press; an
/// established modal beneath the new top is not kept, so its topmost-only capture ends and
/// returns like any covered dialog's). A deliberate holdover
/// beneath the cover is returned like an ordinary capture: the dialog is covered, not closed,
/// so its footer neither registers nor reads the chord this pass; the holdover exception is
/// only for a close (`end_dialog_captures`). A press this hold keeps stays recorded, so a
/// second hold in the same pass (a modal taking effect under a new modeless top, held first)
/// can still return it, and a press already read is not returned.
pub(crate) fn return_beneath_claims(ctx: &Context, dialog: Id, modal: bool, above: &[Id], keep: &[Id]) {
    current(ctx, |stage| {
        let kept = |under: &Option<Id>| {
            *under == Some(dialog) || under.is_some_and(|under| above.contains(&under) || keep.contains(&under)) || (under.is_none() && !modal)
        };
        stage.captures.retain(|(_, _, _, under, _)| kept(under));
        // A press already waiting for a capture this cover now stands over expires: the
        // covered dialog renewing its capture during its show must not take it under the
        // cover, and it is not returned again for the new top. One taken from an owner
        // outside any dialog goes back to that owner when the cover is modeless, as a
        // modeless cover leaves live outside owners their press; a modal cover keeps it
        // from them, and it expires. A waiting press whose covering dialog is kept waits
        // on, its eligible list pruned to the dialogs still kept.
        for press in std::mem::take(&mut stage.returned_presses) {
            if kept(&Some(press.covering)) {
                let mut press = press;
                press.above.retain(|above| kept(&Some(*above)));
                stage.returned_presses.push(press);
            } else if !modal {
                restore_outside(stage, press);
            }
        }
        for claimed in std::mem::take(&mut stage.capture_claimed) {
            if kept(&claimed.under) {
                stage.capture_claimed.push(claimed);
                continue;
            }
            // The press itself, by its place: another press of the same chord read already
            // is not this one, and this one's repeat flag is its own.
            if let Some(at) =
                stage.claimed.iter().position(|(held, chord, place)| *held == claimed.owner && *chord == claimed.chord && *place == claimed.place)
            {
                stage.claimed.remove(at);
                stage.returned_presses.push(ReturnedPress {
                    chord: claimed.chord,
                    repeat: claimed.repeat,
                    covering: dialog,
                    above: above.to_vec(),
                    waited: false,
                    place: claimed.place,
                    restore: None,
                });
            }
        }
    });
}

/// A modal (`dialog`) stands established, the same top modal as the last run: a press this pass
/// claimed for an owner outside any dialog that renews its capture under the modal (a window
/// move mode registering and reading before the host runs, or after it) is returned for the
/// modal's own capture, or one in the modeless dialogs `above` it, as when the modal first
/// took effect. The press was not readable before the host ran (`held_outside`), so
/// returning it here is not undoing a read. The outside registration itself stays: when the
/// modal closes or turns modeless, or a dialog over it closes and reveals it, that pass
/// holds nothing and the renewed capture takes its press again without re-registering
/// first. Presses claimed under a dialog stay recorded for any other hold this pass.
pub(crate) fn return_outside_claims(ctx: &Context, dialog: Id, above: &[Id]) {
    current(ctx, |stage| {
        for claimed in std::mem::take(&mut stage.capture_claimed) {
            if claimed.under.is_some() {
                stage.capture_claimed.push(claimed);
                continue;
            }
            if let Some(at) =
                stage.claimed.iter().position(|(held, chord, place)| *held == claimed.owner && *chord == claimed.chord && *place == claimed.place)
            {
                stage.claimed.remove(at);
                stage.returned_presses.push(ReturnedPress {
                    chord: claimed.chord,
                    repeat: claimed.repeat,
                    covering: dialog,
                    above: above.to_vec(),
                    waited: false,
                    place: claimed.place,
                    restore: Some((claimed.owner, claimed.under, claimed.holdover)),
                });
            }
        }
    });
}

/// Publishes, after a dialog host showed its dialogs, whether an established modal
/// (`dialog`, the same top modal standing at the end of the show as at its start, or one
/// that newly took effect or opened during it) holds outside captures in the next pass:
/// a press claimed there for an owner outside any dialog is then not readable before the
/// host runs (`held_outside`), and the host returns it as `return_outside_claims` does.
/// Publishing no dialog -- the modal closed or turned modeless, or a dialog over it closed
/// or turned modeless and revealed the one under it, which holds nothing in the pass it
/// is revealed -- lifts this pass's hold too, so an owner reading after the host takes
/// that pass's press in the same pass; an owner that already read before the host takes
/// the next press instead, as it does a pass after a close it could not see coming. The
/// host republishes after every show, so a hold it stops publishing lapses at the next
/// pass's begin (`route::begin`).
pub(crate) fn publish_outside_hold(ctx: &Context, dialog: Option<Id>) {
    current(ctx, |stage| {
        stage.outside_hold = dialog;
        if stage.outside_held != dialog {
            // The hold lifts this pass: a press returned from an outside owner for the
            // modal that held it, still unread, goes back to that owner, which reading
            // after the host takes it in this same pass.
            if dialog.is_none()
                && let Some(held) = stage.outside_held
            {
                for press in std::mem::take(&mut stage.returned_presses) {
                    if press.covering == held && press.restore.is_some() {
                        restore_outside(stage, press);
                    } else {
                        stage.returned_presses.push(press);
                    }
                }
            }
            stage.outside_held = None;
        }
    });
}

/// Takes the presses of `chord` still in egui's input this pass and returns how many were
/// fresh: a press that arrived before any capture of the chord was registered (a dialog's
/// first pass, before its shortcut capture holds) reaches egui unclaimed, and the owner that
/// registers the capture in that pass takes it here instead of reading raw key events. A
/// press a capture already claimed was withheld from egui, so it is never counted twice; a
/// repeat (the event's own, a press of a key already down in this pass with no release
/// between, or a press of a key held down from an earlier pass, however the platform
/// marked it) is taken and counts for nothing, as a fresh-only capture withholds it, and a
/// fresh press after a release counts again. The chord matches exactly, modifiers included,
/// so Alt+Shift+P is not Alt+P.
#[doc(hidden)]
pub fn take_unclaimed_presses(ctx: &Context, chord: Chord) -> usize {
    let down = current(ctx, |stage| stage.down_before_pass.clone());
    crate::runtime::egui::input::take_chord_presses(ctx, crate::runtime::windows::os_of(ctx), &[chord], false, &down)
}

/// Drops the repeats of `chords` still in egui's input this pass, leaving fresh presses: a
/// repeat that arrived before any capture of the chord was registered (access keys on a
/// dialog's first pass) would otherwise leak to egui widgets, while a fresh press keeps its
/// place and reaches the capture from the next pass. Repeat and exact-chord matching are as
/// [`take_unclaimed_presses`].
#[doc(hidden)]
pub fn drop_unclaimed_repeats(ctx: &Context, chords: &[Chord]) {
    let down = current(ctx, |stage| stage.down_before_pass.clone());
    crate::runtime::egui::input::take_chord_presses(ctx, crate::runtime::windows::os_of(ctx), chords, true, &down);
}

/// Ends every capture registered so far: a modal opened over the capturers, before it first shows, so
/// the next pass's press must not be claimed for an owner beneath it and read by no one. The modal's
/// own captures, registered from its first show on, are not among them and stay.
pub(crate) fn end_captures(ctx: &Context) {
    current(ctx, |stage| stage.captures.clear());
}

fn capture_presses(ctx: &Context, owner: Id, chord: Chord, fresh_only: bool, dialog: Option<Id>, holdover: bool) {
    crate::runtime::replay::journal(
        ctx,
        || (owner, chord, fresh_only, dialog, holdover),
        |ctx, &(owner, chord, fresh_only, dialog, holdover)| capture_presses(ctx, owner, chord, fresh_only, dialog, holdover),
    );
    // The captured chord reaches `owner` wherever the focus is: a run that captures reads what is sent.
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Sent);
    current(ctx, |stage| {
        match stage.captures.iter_mut().find(|(held, held_chord, _, _, _)| *held == owner && *held_chord == chord) {
            // Registered again, perhaps under another dialog (or none) or as the other kind: the
            // latest registration says whose it is and how it behaves.
            Some(held) => (held.2, held.3, held.4) = (fresh_only, dialog, holdover),
            None => stage.captures.push((owner, chord, fresh_only, dialog, holdover)),
        }
        // A press returned for a covering dialog whose capture registers only in this pass
        // (its access keys wait until it is the top modal of the last pass) is delivered as
        // that capture registers, so the owner reading after registering takes it in this
        // pass. Only a capture under the covering dialog, or one above it, may take it: a
        // renewal beneath it (a sampling Escape) never does. The first such capture owns it,
        // and a repeat it withholds as fresh-only is dropped, never passed on. A deliberate
        // holdover never takes a returned press: only a footer registers one, and a
        // question must not answer itself with a shortcut pressed for the dialog before
        // it -- the press waits, expires, and the user presses again for this question.
        // Every waiting press of the chord is delivered, placed among the claimed presses
        // by where it arrived, so a batch registered in sorted letter order (access keys)
        // is still read in the order the user pressed it.
        if !holdover && !crate::runtime::measure::active(ctx) && !crate::runtime::replay::replaying(ctx) {
            while let Some(at) = stage
                .returned_presses
                .iter()
                .position(|press| press.chord == chord && dialog.is_some_and(|dialog| dialog == press.covering || press.above.contains(&dialog)))
            {
                let press = stage.returned_presses.remove(at);
                if !(press.repeat && fresh_only) {
                    insert_claimed(&mut stage.claimed, (owner, chord, press.place));
                }
            }
        }
    });
}
