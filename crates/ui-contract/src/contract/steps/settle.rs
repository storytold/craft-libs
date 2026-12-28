//! Step 15, settle.

use super::apply::ValueEdit;
use super::erased::ValueSteps;
use super::scroll_owner::{Reveal, RevealTo, Reveals, moves_queued, reset_in_pass};
use crate::contract::{Component, Cx};
use crate::runtime::egui::repaint;
use crate::runtime::focus::{self};
use crate::runtime::pass_state;

/// Step 15, settle: child edits adopted with `cx.adopt` join the pass's events and are applied, and the open state of the
/// component's popups is written. A reveal request goes to the scroll owner around the component, from a component
/// `in_flow` (one that takes room in its parent's flow); anything queued for the next pass requests a repaint.
/// Focus on a descendant placed at a rect can also reveal the enclosing strip row in that row's layer.
pub(crate) fn settle<C: Component>(comp: &mut C, cx: &mut Cx<'_, C>, in_flow: bool) -> ValueEdit {
    settle_in(&mut cx.steps(comp), in_flow, C::OVERLAYS)
}

/// [`settle`] apart from the component type. `overlays` is the component's `OVERLAYS`.
fn settle_in(v: &mut dyn ValueSteps<'_>, in_flow: bool, overlays: bool) -> ValueEdit {
    v.adopt_children();
    let edit = v.apply_values();
    let core = v.core();
    let id = core.id;
    if overlays {
        crate::contract::overlay::write_open(&mut *core.memory, id);
    }
    let mut focus_target = None;
    if let Some((part, _)) = focus::take_reveal_of(&core.ctx, id, core.env.scroll_owner(), moves_queued)
        && core.env.scroll_owner().is_none_or(|owner| !reset_in_pass(&core.ctx, owner))
    {
        // If a part took focus, keep its bounds on axes where the strip row cannot fit.
        let rect = part.and_then(|part| core.results.get(&(part.key, part.index))).map_or(core.rect, |result| result.rect);
        focus_target = Some(super::scroll_owner::strip_reveal_target(core, rect));
    }
    // The owner is the innermost scrolling body or collection the component is shown in, as its scope names it: a
    // region beside it on screen holds none of it, and with no owner around it nothing scrolls. A component on its own
    // layer or window starts a scope with no owner, so its reveals end at it.
    // An explicit reveal keeps its priority and the component's layer. A forwarded reveal uses the enclosing row.
    let forwarded = core.forwarded_reveal.take().filter(|_| core.env.scroll_owner().is_none_or(|owner| !reset_in_pass(&core.ctx, owner)));
    let reveals_row = core.strip_row.is_some() && (focus_target.is_some() || (core.reveal.is_none() && forwarded.is_some()));
    let reveal = core
        .reveal
        .take()
        .map(|rect| (rect, core.response.layer_id))
        .or_else(|| forwarded.map(|rect| super::scroll_owner::strip_reveal_target(core, rect)))
        .or(focus_target)
        .filter(|_| in_flow || reveals_row);
    if let Some((rect, layer)) = reveal
        && let Some(owner) = core.env.scroll_owner()
    {
        pass_state::with::<Reveals, _>(&core.ctx, |reveals| reveals.0.push(Reveal { owner, to: RevealTo::Rect(rect), from: Some(layer) }));
        repaint::request(&core.ctx);
    }
    edit
}
