//! The value a binding holds while an editor writes several edits to it in one pass.

use craft_behavior::{EditEvent, Mixed, Validity, Value};
use craft_ui::contract::{Bind, BindMut, BodyCx};

/// What a binding holds after the pass's writes so far. An edit that starts from it undoes to the edit before.
pub(crate) struct Held<V>(V);

impl<V: Value> Held<V> {
    /// The value `now` the pass starts with.
    pub(crate) fn new(now: V) -> Self {
        Held(now)
    }

    pub(crate) fn value(&self) -> &V {
        &self.0
    }

    /// Writes `event` to `bind` and keeps what `bind` holds then.
    pub(crate) fn write(&mut self, cx: &mut BodyCx<'_>, bind: &mut Bind<'_, V>, event: &EditEvent<V>) {
        let mut bind = bind.reborrow();
        let written = bind.write(cx, event);
        let after = if bind.is_given() { owner_takes(&bind, event) } else { bind.read(cx).filter(|_| written).and_then(same) };
        if let Some(after) = after {
            self.0 = after;
        }
    }
}

/// The value the owner of a given `bind` holds once it took `event` as the binding's check has it. `None` when the
/// owner's value stays.
fn owner_takes<V: Value>(bind: &BindMut<'_, V>, event: &EditEvent<V>) -> Option<V> {
    let landed = event.landed()?;
    if matches!(event, EditEvent::Cancel { .. }) {
        return Some(landed.clone());
    }
    match bind.check_of().validity(landed) {
        Validity::Fix(fixed) => Some(fixed),
        Validity::Refuse(_) if matches!(event, EditEvent::Set { .. } | EditEvent::Commit { .. }) => None,
        _ => Some(landed.clone()),
    }
}

fn same<V>(value: Mixed<V>) -> Option<V> {
    match value {
        Mixed::Same(value) => Some(value),
        Mixed::Mixed => None,
    }
}
