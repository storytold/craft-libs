//! The focus lent to a component while a list it opened is open.
//!
//! A press on the arrow of a field leaves the focus where it is, and a dropdown's keys come from the focused opener
//! (`Initial::KeepAnchor`). So the press lends the field the focus, and it goes back to the stop that had it, or to
//! none, once the list is closed and the field holds no typed text.

use super::nav::focus_after;
use super::{Act, FocusOrigin, FocusTarget, State, StopKey, focused_stop, held_draft, request, with};
use egui::{Context, Id};

/// How many frames a popup that was asked to open has to show, before a loan for it ends.
const OPENS_WITHIN: u64 = 2;

/// The focus a component has on loan.
#[derive(Clone, Copy, Debug)]
pub(super) struct Loan {
    /// The component that has it.
    borrower: Id,
    /// The layer of the popup it was lent for.
    layer: Id,
    /// The stop that had the focus before; `None` when nothing had it.
    held: Option<StopKey>,
    /// The frame the popup was asked to open in.
    asked: u64,
    /// The popup has shown since.
    shown: bool,
    /// The borrower's draft is typed text, which keeps the focus after the popup closed (`give_back`).
    typed: bool,
}

/// Gives `borrower` the focus until the popup `layer`, which opens in this pass, is closed. A component that has the
/// focus keeps it and borrows nothing; one that has it on loan keeps the loan for the popup it opens now. Another
/// borrower takes the loan over, so the focus goes back to the first lender. A text stop that keeps its focus and its
/// draft from the press (`held_draft`) lends nothing.
pub(crate) fn lend(ctx: &Context, borrower: Id, layer: Id) {
    if crate::runtime::measure::active(ctx) || held_draft(ctx).is_some() {
        return;
    }
    let focused = focused_stop(ctx);
    let has_it = focused.is_some_and(|(id, _)| id == borrower);
    with(ctx, |state| {
        let asked = state.frame;
        let running = state.loan.take().filter(|loan| focused.is_some_and(|(id, _)| id == loan.borrower));
        let held = match running {
            Some(loan) => loan.held,
            None if has_it => return,
            None => focused,
        };
        state.loan = Some(Loan { borrower, layer, held, asked, shown: false, typed: true });
    });
    if !has_it {
        request(ctx, FocusTarget::Id(borrower));
    }
}

/// Lets the focus `borrower` has on loan go back once the popup is closed, also where the borrower holds a draft: one the
/// popup's list put in, or one a pick ended.
pub(crate) fn give_back(ctx: &Context, borrower: Id) {
    with(ctx, |state| {
        if let Some(loan) = state.loan.as_mut().filter(|loan| loan.borrower == borrower) {
            loan.typed = false;
        }
    });
}

/// Whether the focus went back from a loan in the pass before, of this frame or the last one: a layer around the
/// borrower that closes when the focus leaves it stays open, as it would had the focus never come.
pub(crate) fn loan_ended(ctx: &Context) -> bool {
    let frame = crate::runtime::egui::pass::frame_nr(ctx, crate::runtime::egui::pass::current_viewport(ctx));
    with(ctx, |state| state.loan_ended.is_some_and(|ended| ended == frame || ended + 1 == frame))
}

impl State {
    /// Whether the focused stop has the focus on loan.
    pub(super) fn on_loan(&self) -> bool {
        self.loan.is_some_and(|loan| self.stop_of_focus().is_some_and(|rec| rec.stop.id == loan.borrower))
    }

    /// The end hook's moves with the focus given back, where a loan ends in this pass: `acts` are the moves of the pass
    /// and `focused` what had the focus before them. A move onto another stop ends the loan and stands. `frame` is the
    /// frame that runs.
    pub(super) fn settle_loan(&mut self, acts: Vec<Act>, focused: Option<Id>, frame: u64) -> Vec<Act> {
        let Some(mut loan) = self.loan else { return acts };
        let now = focus_after(&acts, focused);
        if let Some(root) = now {
            let key = self.focused.get(&root).copied();
            let on = key.or_else(|| self.stops.iter().find(|rec| rec.stop.root == root).map(|rec| rec.stop.key()));
            if on.is_none_or(|(id, _)| id != loan.borrower) {
                self.loan = None;
                return acts;
            }
            let open = self.scopes.get(&loan.layer).is_some_and(|scope| !scope.closing);
            loan.shown |= open;
            self.loan = Some(loan);
            let opens = !loan.shown && frame <= loan.asked.saturating_add(OPENS_WITHIN);
            if open || opens || (loan.typed && self.drafts.contains(&loan.borrower)) {
                return acts;
            }
        }
        self.loan = None;
        self.loan_ended = Some(frame);
        let lender = loan.held.and_then(|held| self.stops.iter().find(|rec| rec.stop.key() == held && !self.fading(rec.scope)).cloned());
        match (lender, now) {
            (Some(lender), _) => self.focus_stop_back(lender),
            (None, Some(root)) => vec![Act::Surrender(root)],
            (None, None) => acts,
        }
    }

    /// Focus on `rec` as a stop that gets it back, with no reveal: the user chose nothing there.
    fn focus_stop_back(&mut self, rec: super::StopRec) -> Vec<Act> {
        self.enter_stop(rec, FocusOrigin::Returned)
    }
}
