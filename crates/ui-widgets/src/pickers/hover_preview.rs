//! Reversible option hover, independent of the field's edit.

use crate::contract::{Bind, Component, Cx, Remember as _, Validity};
use crate::runtime::edit::PreviewWatch;
use crate::runtime::memory::StageAccess;
use craft_behavior::{Preview, Value};

#[derive(Clone)]
struct Hover<V> {
    value: Option<V>,
    watch: PreviewWatch,
}

impl<V> Default for Hover<V> {
    fn default() -> Self {
        Self { value: None, watch: PreviewWatch::default() }
    }
}

/// Reports a change only when the hovered value changes. With no option under the pointer, take the shown slot so a
/// closed or unconfigured field does not keep memory for hover. Disarm it before reporting an end explicitly.
pub(crate) fn follow<C: Component, V: Value>(cx: &mut Cx<'_, C>, hovered: Option<V>) -> Preview<V> {
    if let Some(value) = hovered {
        let (ctx, owner) = (cx.stage().ctx().clone(), cx.base());
        let hover = cx.memory::<Hover<V>>();
        if hover.value.as_ref() == Some(&value) {
            return Preview::Unchanged;
        }
        hover.value = Some(value.clone());
        hover.watch.arm(&ctx, owner);
        Preview::Shows(value)
    } else if let Some(mut hover) = cx.take::<Hover<V>>() {
        hover.watch.disarm();
        Preview::Ended
    } else {
        Preview::Unchanged
    }
}

/// A caller that stops listening cannot receive an explicit end. Dropping its armed watch tells the host instead.
pub(crate) fn remove<C: Component, V: Value>(cx: &mut Cx<'_, C>) {
    drop(cx.take::<Hover<V>>());
}

/// The value the binding would accept from a pick, without sending it through the edit pipeline.
pub(crate) fn accepted<V: Value>(binding: &mut Bind<'_, V>, value: V) -> Option<V> {
    match binding.reborrow().validity(&value) {
        Validity::Fix(value) => Some(value),
        Validity::Refuse(_) => None,
        _ => Some(value),
    }
}
