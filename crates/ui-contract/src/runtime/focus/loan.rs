//! The focus lent to a component while a list it opened is open.
//!
//! A press on the arrow of a field leaves the focus where it is, and a dropdown's keys come from the focused opener
//! (`Initial::KeepAnchor`). So the press lends the field the focus, and it goes back to the stop that had it, or to
//! none, once the list is closed and the field holds no typed text.
//!
//! The focus is the lender's meanwhile: a layer does not count it as coming or going (`focus_rests_in_layer`), a layer
//! or menu bar that takes it gives it back to the lender (`State::resting`), and a text field that lent it keeps its
//! selection (`lender`). The loan goes on while the focus is inside the list.

use super::nav::focus_after;
use super::{Act, FocusOrigin, FocusTarget, State, StopKey, StopRec, focused_rec, holds_anchored_layer, request, with};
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
    /// The borrower's draft is typed text, which keeps the focus after the popup closed (`give_back`).
    typed: bool,
}

/// Gives `borrower` the focus until the popup `layer`, which opens in this pass, is closed. A component that has the
/// focus keeps it and borrows nothing; one that has it on loan keeps the loan for the popup it opens now. Another
/// borrower takes the loan over, so the focus goes back to the first lender. A text stop that keeps its focus and its
/// draft from presses in a panel (`KeyUse::holds_drafts`) lends nothing, unless it has the focus on loan itself or, as a
/// field that holds its draft for its own open list, the press closes that list.
pub(crate) fn lend(ctx: &Context, borrower: Id, layer: Id) {
    let focused = focused_rec(ctx);
    let keeps = focused.as_ref().is_some_and(|rec| {
        let (id, keys) = (rec.stop.id, &rec.stop.keys);
        let for_its_list = || !keys.is_document_editor() && holds_anchored_layer(ctx, id);
        rec.stop.text && keys.holds_drafts && !with(ctx, |state| state.loan.is_some_and(|loan| loan.borrower == id)) && !for_its_list()
    });
    if keeps || crate::runtime::measure::active(ctx) {
        return;
    }
    let focused = focused.map(|rec| rec.stop.key());
    let has_it = focused.is_some_and(|(id, _)| id == borrower);
    with(ctx, |state| {
        let asked = state.frame;
        let running = state.loan.take().filter(|loan| focused.is_some_and(|(id, _)| id == loan.borrower));
        let held = match running {
            Some(loan) => loan.held,
            None if has_it => return,
            None => focused,
        };
        state.loan = Some(Loan { borrower, layer, held, asked, shown: false, closed: false, typed: true });
    });
    if !has_it {
        request(ctx, FocusTarget::Id(borrower));
    }
}

/// Lets the focus `borrower` has on loan go back once the popup is closed, also where the borrower holds a draft: one the
/// popup's list put in, or one a pick ended.
pub(crate) fn give_back(ctx: &Context, borrower: Id) {
    if crate::runtime::measure::active(ctx) {
        return;
    }
    with(ctx, |state| {
        if let Some(loan) = state.loan.as_mut().filter(|loan| loan.borrower == borrower) {
            loan.typed = false;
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

/// Whether the focus is on loan.
pub(crate) fn on_loan(ctx: &Context) -> bool {
    with(ctx, |state| state.loan_in_use().is_some())
}

/// The stop a layer or a menu bar that takes the focus now gives it back to: the focused one, or its lender
/// (`State::resting`). Reads the focus.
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
        self.loan.filter(|loan| self.stop_of_focus().is_some_and(|rec| rec.stop.id == loan.borrower || self.within(rec.scope, loan.layer)))
    }

    /// Where the focus goes back to after what takes it from the stop `focused` now: a focus on loan goes to its lender, or
    /// to none. What opens inside the list goes back into the list, or to the borrower the list's keys come from.
    pub(super) fn resting(&self, focused: Option<StopKey>) -> Option<StopKey> {
        match self.loan_in_use() {
            Some(loan) if !self.open.iter().any(|(scope, _)| self.within(Some(*scope), loan.layer)) => loan.held,
            _ => focused,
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
            if (!loan.closed && (shows || opens)) || (loan.typed && self.drafts.contains(&loan.borrower)) {
                return acts;
            }
        }
        self.loan = None;
        match (loan.held.and_then(|held| self.lender_now(held)), now) {
            (Some(lender), _) => self.enter_stop(lender, FocusOrigin::Returned),
            (None, Some(root)) => vec![Act::Surrender(root)],
            (None, None) => acts,
        }
    }

    /// Where the focus of the lender `held` is by now: on it, or where it went with the layer around it that closed.
    fn lender_now(&self, held: StopKey) -> Option<StopRec> {
        let shown = self.stops.iter().find(|rec| rec.stop.key() == held && !self.fading(rec.scope));
        shown.cloned().or_else(|| self.restored_from(held))
    }
}
