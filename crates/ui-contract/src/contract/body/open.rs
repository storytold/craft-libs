//! A container's open state: its session slot, the binding it reads and the write-back when it changed.

use super::BodyHooks;
use super::placement::opener_of;
use super::view::{ContainerPass, ContainerView};
use crate::contract::{BindMut, Container, ContainerProps, Mount};
use crate::runtime::memory::{MemoryStage, SaveKey, open_slot as session_open_slot, sub};
use craft_behavior::{EditEvent, Mixed};
use egui::{Context, Id};
use serde::{Deserialize, Serialize};

/// The open state a container with no `Container::open` binding keeps: for the session, or saved under `save`.
#[derive(Clone, Default, Serialize, Deserialize)]
struct OpenState(Option<bool>);

fn open_slot<'s>(stage: &'s mut MemoryStage, id: Id, save: Option<&SaveKey>) -> &'s mut OpenState {
    match save {
        Some(key) => stage.saved::<OpenState>(key),
        None => stage.session::<OpenState>(session_open_slot(id)),
    }
}

/// The open binding that holds a caller's value. A kept binding holds none: the container keeps its open state where
/// a container with no binding does, in its opener's slot (where the opener's trigger applies) or its own.
fn caller_open(comp: &mut dyn ContainerView) -> Option<BindMut<'_, bool>> {
    comp.open_binding().filter(|bind| !bind.is_kept())
}

/// Whether the container is open this pass: its caller's binding, else its opener's state, else its slot.
pub(super) fn open_now(comp: &mut dyn ContainerView, stage: &mut MemoryStage, id: Id, props: &ContainerProps) -> bool {
    // A popup's layer (`OverlayUi::show_container`) is open while the popup is: the popup's slot is the one owner.
    if let Some(open) = crate::contract::overlay::popup_layer_open(stage.ctx(), id) {
        return open;
    }
    let initially_open = props.collapse.is_none_or(|collapse| collapse.initially_open);
    match caller_open(comp) {
        Some(bind) => {
            let open = matches!(bind.get(), Some(Mixed::Same(true)));
            // A bound close never reaches write_open. The unshown check can see the layer before
            // the dialog has adapted it to the app's viewport preference.
            if !open
                && matches!(props.mount, Mount::Layer(_) | Mount::Viewport { .. })
                && !stage.is_peek()
                && !crate::runtime::measure::active(stage.ctx())
            {
                crate::runtime::windows::clear_fallback(stage.ctx(), id);
            }
            open
        }
        None => match opener_of(props) {
            Some(opener) => crate::contract::overlay::opener_open(stage, id, opener),
            None => kept_open(stage, id, props, initially_open),
        },
    }
}

/// The open state the container `id` keeps itself, `initially_open` until something stored one. One that does not
/// collapse is open until something closes it, so before that it notes the state only while it is shown: a session slot
/// would stay after it is gone. When it starts to collapse while it is shown, it stays open.
fn kept_open(stage: &mut MemoryStage, id: Id, props: &ContainerProps, initially_open: bool) -> bool {
    let slot = session_open_slot(id);
    if props.save.is_some() {
        return *open_slot(stage, id, props.save.as_ref()).0.get_or_insert(initially_open);
    }
    if let Some(open) = stage.recall_session::<OpenState>(slot).0 {
        return open;
    }
    if props.collapse.is_none() {
        return *stage.shown::<OpenState>(slot).0.get_or_insert(initially_open);
    }
    let open = stage.recall::<OpenState>(slot).0.unwrap_or(initially_open);
    *open_slot(stage, id, None).0.get_or_insert(open)
}

/// Whether the layer-like container `id` shows nothing this pass: closed, past its exit fade, with no close waiting
/// for it. The read step and the mount host would decide the same; a peek stage decides it, so a container found open
/// runs with nothing applied twice. A closed one writes what deciding changed (a hold's dwell, its slot's first value)
/// as its read step would have, outside a sizing pass, and stamps no `Seen`: it is not shown.
pub(crate) fn unshown<C: Container>(comp: &mut C, ctx: &Context, id: Id, props: &ContainerProps, sizing: bool) -> bool {
    unshown_in(comp, ctx, id, props, sizing)
}

fn unshown_in(comp: &mut dyn ContainerView, ctx: &Context, id: Id, props: &ContainerProps, sizing: bool) -> bool {
    if !matches!(props.mount, Mount::Layer(_) | Mount::FullWindow | Mount::Viewport { .. }) {
        return false;
    }

    if crate::runtime::overlay::peek_close(ctx, id).is_some() || crate::runtime::motion::layer_fading(ctx, sub(id, "presence")) {
        return false;
    }

    if open_now(comp, &mut MemoryStage::open_peek(ctx, id), id, props) {
        return false;
    }

    if !sizing {
        let mut stage = MemoryStage::open_after(ctx, id, props.owner.unwrap_or(id));
        let open = open_now(comp, &mut stage, id, props);
        debug_assert!(!open, "a peek and a real stage decide the same open state");
        if !open && let Some(opener) = opener_of(props) {
            crate::contract::overlay::retire_closed_opener(&mut stage, opener);
        }
        stage.write_back();
    }

    true
}

impl BodyHooks<'_> {
    /// Writes the open state when it changed since it was read: to the caller's binding, else to the session slot.
    pub(super) fn write_open(&mut self, pass: &mut dyn ContainerPass<'_>) {
        if self.open == self.open_at_read {
            return;
        }
        let (comp, core) = pass.split();
        let id = core.id;
        if !self.open && comp.container_props().implicit_viewport.is_some() {
            crate::runtime::windows::clear_fallback(&core.ctx, id);
        }
        // A popup's layer leaves its open state to the popup's slot, which its close (`note_layer_closed`) writes.
        if crate::contract::overlay::popup_layer_open(&core.ctx, id).is_some() {
            self.open_at_read = self.open;
            return;
        }
        let opener = opener_of(comp.container_props()).cloned();
        match caller_open(comp) {
            Some(mut bind) => {
                let (label, doc_key) = (core.label_arc(), core.resolved.doc_key);
                bind.apply(&EditEvent::set(Mixed::Same(self.open_at_read), self.open, label, doc_key));
            }
            None => match &opener {
                Some(opener) => crate::contract::overlay::set_opener_open(&mut *core.memory, opener, self.open),
                None => open_slot(&mut *core.memory, id, self.save.as_ref()).0 = Some(self.open),
            },
        }
        self.open_at_read = self.open;
    }
}
