//! The focus lent to a component while a list it opened is open.
//!
//! A press on the arrow of a field leaves the focus where it is, and a dropdown's keys come from the focused opener
//! (`Initial::KeepAnchor`). So the press lends the field the focus, and it goes back to the stop that had it, or to
//! none, once the list is closed and the field holds no typed text.
//!
//! The focus is the lender's meanwhile: a layer does not count it as coming or going (`focus_rests_in_layer`), what takes
//! it gives it back to the lender (`State::resting`), and a text field that lent it keeps its selection (`lender`). Typed
//! text makes the focus the field's own for what takes it: an Edit command picked from a menu is for that text. The loan
//! goes on while the focus is inside the list. A click into the field, or a request for it, ends the loan, and the focus
//! is the field's own (`State::keep_borrowed`).

use super::nav::focus_after;
use super::{Act, FocusOrigin, FocusTarget, State, StopKey, StopRec, focused_rec, request, with};
use egui::{Context, Id};

/// How many frames a popup that was asked to open has to show, before a loan for it ends.
const OPENS_WITHIN: u64 = 2;

/// The focus a component has on loan.
#[derive(Clone, Copy, Debug)]
pub(super) struct Loan {
    /// The component that has it.
    pub(super) borrower: Id,
    /// The layer of the popup it was lent for.
    pub(super) layer: Id,
    /// The stop that had the focus before; `None` when nothing had it.
    pub(super) held: Option<StopKey>,
    /// The frame the popup was asked to open in.
    asked: u64,
    /// The popup has shown since.
    shown: bool,
    /// The popup's owner wrote it closed, in a pass that can still show it.
    closed: bool,
    /// `lend` is moving the focus to the borrower: any other move onto it makes the focus the borrower's own.
    moving: bool,
    /// The borrower's draft, if it holds one, is typed text, which keeps the focus after the popup closed: what the
    /// borrower said in the running pass (`set_draft_typed`), and in the pass before.
    typed: bool,
    typed_before: bool,
}

impl Loan {
    /// The begin hook's turn of the pass. A draft counts as typed until the borrower says otherwise, which it does in
    /// each pass it holds such a draft, in a replayed one too (`set_draft_typed`).
    pub(super) fn rotate(&mut self) {
        self.typed_before = std::mem::replace(&mut self.typed, true);
    }
}

/// Gives `borrower` the focus until the popup `layer`, which opens in this pass, is closed. A component that has the
/// focus keeps it and borrows nothing; one that has it on loan keeps the loan for the popup it opens now. Another
/// borrower takes the loan over, so the focus goes back to the first lender. A text stop that keeps its focus and its
/// draft from presses in a panel (`KeyUse::holds_drafts`) lends nothing, unless it has the focus on loan itself or holds
/// the draft only for its own open list (`KeyUse::lends_held`), which the press closes.
pub(crate) fn lend(ctx: &Context, borrower: Id, layer: Id) {
    let focused = focused_rec(ctx);
    let keeps = focused.as_ref().is_some_and(|rec| {
        let keys = &rec.stop.keys;
        rec.stop.text && keys.holds_drafts && !keys.lends_held && with(ctx, |state| state.loan_at(rec.stop.key()).is_none())
    });
    if keeps || crate::runtime::measure::active(ctx) {
        return;
    }
    let focused = focused.map(|rec| rec.stop.key());
    let has_it = focused.is_some_and(|(id, _)| id == borrower);
    with(ctx, |state| {
        let asked = state.frame;
        let held = match focused.and_then(|at| state.loan_at(at)) {
            Some(loan) => loan.held,
            None if has_it => return,
            None => focused,
        };
        state.loan = Some(Loan { borrower, layer, held, asked, shown: false, closed: false, moving: !has_it, typed: true, typed_before: true });
    });
    if !has_it {
        request(ctx, FocusTarget::Id(borrower));
        with(ctx, |state| {
            if let Some(loan) = &mut state.loan {
                loan.moving = false;
            }
        });
    }
}

/// Says whether the draft `borrower` holds in this pass is typed text, which it is until this says otherwise. One the
/// popup's list put in is none, and neither is one a pick ended: the focus on loan then goes back once the popup is closed.
/// A replay of the run that said it says it again.
pub(crate) fn set_draft_typed(ctx: &Context, borrower: Id, typed: bool) {
    if crate::runtime::measure::active(ctx) {
        return;
    }
    crate::runtime::replay::journal(ctx, || (borrower, typed), |ctx, &(borrower, typed)| set_draft_typed(ctx, borrower, typed));
    with(ctx, |state| {
        if let Some(loan) = state.loan.as_mut().filter(|loan| loan.borrower == borrower) {
            loan.typed = typed;
        }
    });
}

/// Records that the owner of the popup `layer` wrote it `open` or closed in this pass. The loan for a closed popup ends
/// with the pass, though the pass showed the popup, so the next frame's keys go to the lender.
pub(crate) fn note_popup(ctx: &Context, layer: Id, open: bool) {
    if crate::runtime::measure::active(ctx) {
        return;
    }
    with(ctx, |state| {
        let asked = state.frame;
        if let Some(loan) = state.loan.as_mut().filter(|loan| loan.layer == layer && loan.closed == open) {
            *loan = if open { Loan { asked, shown: false, closed: false, ..*loan } } else { Loan { closed: true, ..*loan } };
        }
    });
}

/// The stop that lent the focus; `None` without a loan, or when nothing had the focus before.
pub(crate) fn lender(ctx: &Context) -> Option<StopKey> {
    with(ctx, |state| state.loan_in_use().and_then(|loan| loan.held))
}

/// Whether the focus is on loan to a field for its open list (`PartBuilder::borrows_focus`): it goes back to where it was
/// once the list is closed. False while the field holds typed text, which keeps the focus there. What follows the focus
/// for longer than the list is open, such as which panel is the current one, leaves a focus on loan out.
pub fn on_loan(ctx: &Context) -> bool {
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Focus);
    lent_in(ctx, super::viewport(ctx))
}

/// [`on_loan`] for the focus of `viewport`.
pub(crate) fn lent_in(ctx: &Context, viewport: egui::ViewportId) -> bool {
    super::with_viewport(ctx, viewport, |state| state.loan_in_use().is_some_and(|loan| !state.holds_typing(&loan)))
}

/// Where the focus goes back to from an app's own widget that takes it now and gives it back later with [`request`]
/// (a command search in a title bar): the focused stop, or for a focus on loan the stop that lent it, unless the field holds
/// typed text. `None` when nothing has the focus, or nothing lent it. Store this and not egui's focused widget, which is
/// the field that has the focus on loan.
pub fn resting(ctx: &Context) -> Option<FocusTarget> {
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Focus);
    resting_stop(ctx).map(|(id, part)| part.map_or(FocusTarget::Id(id), |part| FocusTarget::Part(id, part)))
}

/// The stop that what takes the focus now gives it back to (`State::resting`). Reads the focus.
pub(crate) fn resting_stop(ctx: &Context) -> Option<StopKey> {
    let focused = super::focused_stop(ctx);
    with(ctx, |state| state.resting(focused))
}

impl State {
    /// The loan, while the borrower has the focus.
    pub(super) fn running_loan(&self) -> Option<Loan> {
        self.loan.filter(|loan| self.stop_of_focus().is_some_and(|rec| rec.stop.id == loan.borrower))
    }

    /// The loan, while the borrower has the focus or a control inside the list it opened has it.
    pub(super) fn loan_in_use(&self) -> Option<Loan> {
        self.stop_of_focus().and_then(|rec| self.loan_at(rec.stop.key()))
    }

    /// The loan, where a focus on the stop `at` is on loan: `at` is the borrower, or a control inside the list it opened.
    pub(super) fn loan_at(&self, at: StopKey) -> Option<Loan> {
        self.loan.filter(|loan| at.0 == loan.borrower || self.find_stop(at).is_some_and(|rec| self.within(rec.scope, loan.layer)))
    }

    /// Whether a focus move onto `rec` is the loan's own (`lend`), which enters and leaves nothing of the lender's.
    pub(super) fn lends_to(&self, rec: &StopRec) -> bool {
        self.loan.is_some_and(|loan| loan.moving && loan.borrower == rec.stop.id)
    }

    /// The user or the app puts the focus on `rec`, by a click into it or a request for it. Where `rec` is the borrower,
    /// the focus is its own from now on: the loan is over, and the lender has lost the focus to it. The focus is there already,
    /// so this is no arrival. Returns whether `rec` was the borrower.
    pub(super) fn keep_borrowed(&mut self, rec: &StopRec) -> bool {
        let ended = self.loan.take_if(|loan| !loan.moving && loan.borrower == rec.stop.id).is_some();
        if ended {
            self.note_row(rec);
            self.leave_openers(Some(rec.stop.key()));
        }
        ended
    }

    /// Where the focus goes back to from what takes it while it is on the stop `at`, the one answer for whatever stores such
    /// a stop: an opener, the stop a menu bar returns to, the opener of a scope the focus enters. A focus on loan goes to
    /// its lender, or to none, except that it goes to the borrower while that holds typed text. What opens inside the list
    /// goes back into the list, or to the borrower the list's keys come from.
    pub(super) fn resting(&self, at: Option<StopKey>) -> Option<StopKey> {
        match at.and_then(|at| self.loan_at(at)) {
            Some(loan) if !self.holds_typing(&loan) && !self.open.iter().any(|(scope, _)| self.within(Some(*scope), loan.layer)) => loan.held,
            _ => at,
        }
    }

    /// Whether the borrower holds typed text: as it said in the running pass, or in the last one where it has not run yet.
    fn holds_typing(&self, loan: &Loan) -> bool {
        let ran = self.stops.iter().any(|rec| rec.stop.id == loan.borrower);
        let (typed, drafts) = if ran { (loan.typed, &self.drafts) } else { (loan.typed_before, &self.last_drafts) };
        typed && drafts.contains(&loan.borrower)
    }

    /// The keyboard is released from what has it now (`release_keyboard`): no lender gets it back.
    pub(super) fn release_lender(&mut self) {
        if let Some(loan) = &mut self.loan {
            loan.held = None;
        }
    }

    /// The end of the pass that released the keyboard from `widget`; `focused` is what has the focus now. Where `widget`
    /// has it still, its loan is over. A field that borrowed the focus from `widget` in this pass gives it back to none.
    pub(super) fn end_release(&mut self, widget: Id, focused: Option<Id>) {
        if focused == Some(widget) {
            self.loan = None;
            return;
        }
        let released = |held: StopKey| self.find_stop(held).is_some_and(|rec| rec.stop.root == widget);
        if self.loan.and_then(|loan| loan.held).is_some_and(released) {
            self.release_lender();
        }
    }

    /// Where the layer around the lender closes in this pass, the lender is from now on the stop that layer gives the focus
    /// back to, as if the focus had still been in it.
    pub(super) fn hand_on_lender(&mut self) {
        let Some(held) = self.loan.and_then(|loan| loan.held) else { return };
        if self.stops.iter().any(|rec| rec.stop.key() == held && !self.fading(rec.scope)) {
            return;
        }
        if let (Some(to), Some(loan)) = (self.restored_from(held), self.loan.as_mut()) {
            loan.held = Some(to.stop.key());
        }
    }

    /// The end hook's move for a focus the borrower has on loan: the borrower loses it where this pass did not show it, or
    /// showed it only in a layer that plays its exit.
    pub(super) fn borrower_gone(&self, focused: Option<Id>) -> Vec<Act> {
        let key = self.stop_of_focus().map(|rec| rec.stop.key());
        let shown = self.stops.iter().any(|rec| Some(rec.stop.key()) == key && !self.fading(rec.scope));
        if shown { Vec::new() } else { focused.map(Act::Surrender).into_iter().collect() }
    }

    /// The end hook's moves with the focus given back, where a loan ends in this pass: `acts` are the moves of the pass
    /// and `focused` what had the focus before them. A move onto another stop ends the loan and stands, except that the
    /// loan goes on while the focus is inside the list. `frame` is the frame that runs.
    pub(super) fn settle_loan(&mut self, acts: Vec<Act>, focused: Option<Id>, frame: u64) -> Vec<Act> {
        let Some(mut loan) = self.loan else { return acts };
        let now = focus_after(&acts, focused);
        if let Some(root) = now {
            let key = self.focused.get(&root).copied();
            let on = key.or_else(|| self.stops.iter().find(|rec| rec.stop.root == root).map(|rec| rec.stop.key()));
            if on.is_none_or(|(id, _)| id != loan.borrower) {
                let in_list = on.and_then(|key| self.find_stop(key)).is_some_and(|rec| self.within(rec.scope, loan.layer));
                self.loan = self.loan.filter(|_| in_list);
                return acts;
            }
            let shows = self.scopes.get(&loan.layer).is_some_and(|scope| !scope.closing);
            loan.shown |= shows;
            self.loan = Some(loan);
            let opens = !loan.shown && frame <= loan.asked.saturating_add(OPENS_WITHIN);
            if (!loan.closed && (shows || opens)) || self.holds_typing(&loan) {
                return acts;
            }
        }
        self.loan = None;
        let shown = |held: StopKey| self.stops.iter().find(|rec| rec.stop.key() == held && !self.fading(rec.scope)).cloned();
        match (loan.held.and_then(shown), now) {
            (Some(lender), _) => self.enter_stop(lender, FocusOrigin::Returned),
            (None, Some(root)) => vec![Act::Surrender(root)],
            (None, None) => acts,
        }
    }
}
