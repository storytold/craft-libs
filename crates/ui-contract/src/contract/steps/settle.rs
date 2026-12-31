//! Step 15, settle.

use super::apply::ValueEdit;
use super::erased::ValueSteps;
use super::scroll_owner::{Reveal, moves_queued, push_reveal, reset_since};
use crate::contract::cx::CxCore;
use crate::contract::{Component, Cx};
use crate::runtime::egui::repaint;
use crate::runtime::focus::{self};
use crate::runtime::moment::Moment;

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
    // A reset of the owner made after a request drops it, however the request was made.
    let stands = |core: &CxCore<'_>, asked: Moment| core.env.scroll_owner().is_none_or(|owner| !reset_since(&core.ctx, owner, asked));
    let mut focus_target = None;
    if let Some(focus::Revealed { part, asked, .. }) = focus::take_reveal_of(&core.ctx, id, core.env.scroll_owner(), moves_queued)
        && stands(core, asked)
    {
        // If a part took focus, keep its bounds on axes where the strip row cannot fit.
        let rect = part.and_then(|part| core.results.get(&(part.key, part.index))).map_or(core.rect, |result| result.rect);
        focus_target = Some((super::scroll_owner::strip_reveal_target(core, rect), asked));
    }
    // The owner is the innermost scrolling body or collection the component is shown in, as its scope names it: a
    // region beside it on screen holds none of it, and with no owner around it nothing scrolls. A component on its own
    // layer or window starts a scope with no owner, so its reveals end at it.
    // An explicit reveal keeps its priority and the component's layer. A forwarded reveal uses the enclosing row.
    let forwarded = core.forwarded_reveal.take().filter(|reveal| stands(core, reveal.asked));
    let explicit = core.reveal.take().filter(|reveal| stands(core, reveal.asked));
    let reveals_row = core.strip_row.is_some() && (focus_target.is_some() || (explicit.is_none() && forwarded.is_some()));
    let reveal = explicit
        .map(|reveal| ((reveal.rect, core.response.layer_id), reveal.asked))
        .or_else(|| forwarded.map(|reveal| (super::scroll_owner::strip_reveal_target(core, reveal.rect), reveal.asked)))
        .or(focus_target)
        .filter(|_| in_flow || reveals_row);
    if let Some(((rect, layer), asked)) = reveal
        && let Some(owner) = core.env.scroll_owner()
    {
        push_reveal(&core.ctx, Reveal::rect(&core.ctx, owner, rect, Some(layer), asked).below(core.env.scroll_covered()));
        repaint::request(&core.ctx);
    }
    edit
}
