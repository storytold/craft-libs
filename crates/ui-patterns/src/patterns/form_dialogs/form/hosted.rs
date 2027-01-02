//! `FormReset`: what a dialog on a `DialogHost` keeps for its form's Reset, so that the host resets it without a press.

use super::OnResetFn;
use crate::contract::BodyCx;
use crate::patterns::form_dialogs::param::fill_defaults;
use crate::patterns::form_dialogs::{DialogFields, Param, open_fields};

use craft_behavior::Value;

use egui::{Context, Id};

use std::cell::RefCell;
use std::rc::Rc;

/// The Reset of a [`FormDialog`](super::FormDialog) that a dialog host shows.
///
/// The hosted dialog keeps it beside the value its form edits and gives it to the form each pass
/// ([`hosted_reset`](super::FormDialog::hosted_reset)). It answers `StackDialog::can_reset` with
/// [`can_reset`](FormReset::can_reset) and `StackDialog::reset` with [`reset`](FormReset::reset), which restores the value
/// that the form's own Reset button restores. The value is back at once, before the next pass.
#[derive(Clone, Debug)]
pub struct FormReset<V> {
    /// The value Reset restores.
    opening: Option<V>,
    /// The focus scope of the form's fields, from the first pass that shows them.
    scope: Option<Id>,
    /// What the body keeps in its own memory differs from the opening, as the last pass found it
    /// ([`kept_edited`](super::FormDialog::kept_edited)).
    kept_edited: bool,
    /// A Reset ran since the last pass: the next one restores what the body keeps
    /// ([`on_reset`](super::FormDialog::on_reset)).
    pending: bool,
}

impl<V> Default for FormReset<V> {
    /// A Reset to the value that the form's first pass leaves, for a dialog whose host or first pass fills its value.
    fn default() -> Self {
        FormReset { opening: None, scope: None, kept_edited: false, pending: false }
    }
}

impl<V: Value> FormReset<V> {
    /// A Reset to `opening`, the value the dialog opens with. It works before the form has shown too. Where the first pass
    /// finds this value and fills it in (a default that needs the body), Reset restores the filled one.
    pub fn new(opening: V) -> Self {
        FormReset { opening: Some(opening), ..Self::default() }
    }

    /// The value Reset restores. `None` only before the first pass of a form whose dialog did not give one.
    pub fn opening(&self) -> Option<&V> {
        self.opening.as_ref()
    }

    /// Makes `opening` the value Reset restores from now on, for a dialog that stores its settings while it stays open.
    pub(crate) fn set_opening(&mut self, opening: V) {
        self.opening = Some(opening);
    }

    /// Whether Reset changes anything while the dialog holds `value`: when it does, the form enables its own Reset too.
    pub fn can_reset(&self, value: &V) -> bool {
        self.kept_edited || self.opening.as_ref().is_some_and(|opening| opening != value)
    }

    /// Sets `value` to the opening one and drops what was typed into the form's fields and is not in the value yet. The
    /// form's next pass restores what its body keeps. Returns what `StackDialog::reset` answers: whether there is an
    /// opening value to restore, also when `value` is that one already.
    /// A dialog with `HostRequests` also calls `HostRequests::drop_answers` when it restores the value.
    pub fn reset(&mut self, ctx: &Context, value: &mut V) -> bool {
        let Some(opening) = self.opening.clone() else { return false };
        self.reset_to(ctx, value, opening);
        true
    }

    /// Does what [`reset`](FormReset::reset) does with `target` in place of the opening value, for a form whose Reset sets
    /// another one ([`reset_with`](super::FormDialog::reset_with)).
    pub fn reset_to(&mut self, ctx: &Context, value: &mut V, target: V) {
        if let Some(scope) = self.scope {
            crate::contract::retire_drafts(ctx, scope, None);
        }
        self.pending = true;
        *value = target;
        self.kept_edited = false;
    }

    /// Whether the next pass runs [`on_reset`](super::FormDialog::on_reset) for a Reset of the host, before the body. A
    /// dialog that restored its own part of what `on_reset` restores as the host reset it reads this first.
    pub(crate) fn is_pending(&self) -> bool {
        self.pending
    }

    /// Notes the scope of the form's fields as a pass begins. Returns whether that pass restores what the body keeps
    /// before the body runs: a Reset ran since the last one. The first pass has nothing to restore.
    pub(super) fn begin(&mut self, scope: Option<Id>, first: bool) -> bool {
        self.scope = scope;
        std::mem::take(&mut self.pending) && !first
    }

    /// Notes whether what the body keeps differs from the opening, once the body has run and again after the form's own
    /// Reset.
    pub(super) fn end(&mut self, kept_edited: bool) {
        self.kept_edited = kept_edited;
    }

    /// Sets the opening value a pass finds. `before` are the values the pass began with and `values` the ones its body left.
    /// `given` is the host's opening value ([`opening`](super::FormDialog::opening)) and is always taken. Without it the
    /// first pass takes the values its body left, unless the opening value kept here differs from `before`.
    fn settle(&mut self, given: Option<&V>, first: bool, before: &V, values: &V) {
        let opening = match given {
            Some(given) => given,
            None if first && self.opening.as_ref().is_none_or(|opening| opening == before) => values,
            None => return,
        };
        if self.opening.as_ref() != Some(opening) {
            self.opening = Some(opening.clone());
        }
    }
}

impl FormReset<DialogFields> {
    /// Sets the defaults of `params`, rows that the dialog adds while it is open, in `fields` and in the opening value. A
    /// row that has a value or a mixed mark there keeps it. The added rows are nothing to reset then, and a Reset leaves
    /// them at their defaults. Without an opening value this does nothing, because the form's first pass sets the
    /// defaults of every row.
    pub fn open_rows(&mut self, params: &[Param], fields: &mut DialogFields) {
        if let Some(opening) = &mut self.opening {
            open_fields(params, opening);
            fill_defaults(params, fields);
        }
    }
}

/// The opening value a form stores after a pass's body, when the pass sets one: the host's `given`, the one `hosted`
/// keeps, or in the `first` pass the values the body left. `before` are the values the pass began with.
pub(super) fn opened<V: Value>(given: Option<&V>, hosted: Option<&mut FormReset<V>>, first: bool, before: &V, values: &V) -> Option<V> {
    match hosted {
        Some(reset) => {
            reset.settle(given, first, before, values);
            reset.opening.clone()
        }
        None => given.or(first.then_some(values)).cloned(),
    }
}

/// `on_reset` for its two callers: the form's Reset button, and the pass after a Reset of the host.
pub(super) fn for_both<'a>(on_reset: Option<OnResetFn<'a>>) -> [Option<OnResetFn<'a>>; 2] {
    let Some(restore) = on_reset else { return [None, None] };
    let shared = Rc::new(RefCell::new(restore));
    let again = Rc::clone(&shared);
    [Some(Box::new(move |cx: &mut BodyCx<'_>| (*shared.borrow_mut())(cx))), Some(Box::new(move |cx: &mut BodyCx<'_>| (*again.borrow_mut())(cx)))]
}
