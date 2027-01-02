//! Chord claims and captures, and the held Escape of an edit run.

use super::current;
use craft_keymap::{Chord, Key};

crate::stays!(Chord);
use egui::{Context, Id};

/// Reads the claimed chord: whether it arrived this pass for `id`, consuming it. Also true for a chord
/// withheld from the component's text or editor part.
#[doc(hidden)]
pub fn take_claimed(ctx: &Context, id: Id, chord: Chord) -> bool {
    if crate::runtime::measure::active(ctx) {
        return false;
    }
    current(ctx, |stage| match stage.claimed.iter().position(|(owner, claimed, _)| *owner == id && *claimed == chord) {
        Some(at) => {
            stage.claimed.remove(at);
            true
        }
        None => false,
    })
}

/// Like [`take_claimed`], for a chord that toggles something: consumes the first press and every auto-repeat of the held
/// chord, and is true only for a press.
#[doc(hidden)]
pub fn take_claimed_press(ctx: &Context, id: Id, chord: Chord) -> bool {
    if crate::runtime::measure::active(ctx) {
        return false;
    }
    let of = |owner: Id, claimed: Chord| owner == id && claimed == chord;
    let places: Vec<_> =
        current(ctx, |stage| stage.claimed.iter().filter(|(owner, claimed, _)| of(*owner, *claimed)).map(|(_, _, place)| *place).collect());
    let repeats: Vec<_> = places.into_iter().filter(|place| super::is_repeat(ctx, *place)).collect();
    if !repeats.is_empty() {
        current(ctx, |stage| stage.claimed.retain(|(owner, claimed, place)| !(of(*owner, *claimed) && repeats.contains(place))));
    }
    take_claimed(ctx, id, chord)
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
        let at = stage.claimed.iter().position(|(owner, claimed, _)| *owner == id && chords.contains(claimed))?;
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

/// Like [`capture`], but a press of `chord` that follows a Tab press in the same input batch, or that arrives while a
/// focus request made between passes waits to move focus to another component, is not held: the Tab or the request
/// moves focus after the input hook has read the batch, so the press is the focused control's and reaches the control
/// the focus lands on, as it would with no capture. A request for the component that already has the focus moves
/// nothing, so the press is held. A press with no Tab before it in its batch and no request waiting is held as with
/// `capture`.
#[doc(hidden)]
pub fn capture_unless_tabbed(ctx: &Context, owner: Id, chord: Chord) {
    crate::runtime::replay::journal(ctx, || (owner, chord), |ctx, &(owner, chord)| capture_unless_tabbed(ctx, owner, chord));
    capture(ctx, owner, chord);
    current(ctx, |stage| {
        if !stage.tab_captures.contains(&(owner, chord)) {
            stage.tab_captures.push((owner, chord));
        }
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
#[doc(hidden)]
pub fn capture(ctx: &Context, owner: Id, chord: Chord) {
    crate::runtime::replay::journal(ctx, || (owner, chord), |ctx, &(owner, chord)| capture(ctx, owner, chord));
    // The captured chord reaches `owner` wherever the focus is: a run that captures reads what is sent.
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Sent);
    current(ctx, |stage| {
        if !stage.captures.contains(&(owner, chord)) {
            stage.captures.push((owner, chord));
        }
    });
}
