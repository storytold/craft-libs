//! Step 3, id: the `Auto` ordinals and the ids a pass registers.

use crate::contract::IdSource;
use crate::runtime::egui::pass;
use crate::runtime::frame::{PerViewport, Stamped};
use crate::runtime::inspect;
use egui::{Context, Id, IdMap, IdSet, Ui};
use std::any::TypeId;

/// The `Auto` ordinals and the ids registered in one pass of one viewport.
#[derive(Default)]
pub(crate) struct IdPass {
    /// Under the scope's id joined with the component type's.
    next: IdMap<u32>,
    /// While a measurement can be taken back, each advance remembers the count it replaced.
    advances: Vec<(Id, u32)>,
    tracking: bool,
    seen: IdSet,
}

/// Runs `f` as a measuring run that leaves the `Auto` ordinals as it found them, so the run that follows in the same
/// pass gives every component the id the measuring run gave it.
pub(in crate::contract) fn measuring<R>(ctx: &Context, f: impl FnOnce() -> R) -> R {
    keeping_ids(ctx, || (crate::runtime::measure::measuring(ctx, f), true))
}

/// Runs the measuring run `run` as a draft (`layout_memory::draft`) whose `Auto` ordinals go with it: taken back, it leaves
/// the pass's records, transcripts, contributions and ordinals as it found them, so a run that replaces it gives every
/// component the id it gave. `keep` decides from the result; returns it and whether it was kept.
pub(crate) fn draft<R>(ctx: &Context, run: impl FnOnce() -> R, keep: impl FnOnce(&R) -> bool) -> (R, bool) {
    keeping_ids(ctx, || {
        let (out, kept) = crate::runtime::layout_memory::draft(ctx, run, keep);
        ((out, kept), !kept)
    })
}

/// Runs `f` and, when it returns `true` beside its result, leaves the `Auto` ordinals as it found them, so what runs
/// next in the same pass gives every component the id `f`'s run gave it.
pub(crate) fn keeping_ids<R>(ctx: &Context, f: impl FnOnce() -> (R, bool)) -> R {
    let viewport = pass::current_viewport(ctx);
    let pass_nr = pass::pass_nr(ctx, viewport);
    let (start, outer) = PerViewport::<Stamped<IdPass>>::with_pass(
        ctx,
        viewport,
        pass_nr,
        |pass, _| *pass = IdPass::default(),
        |pass| (pass.advances.len(), std::mem::replace(&mut pass.tracking, true)),
    );

    let (out, restore) = f();

    PerViewport::<Stamped<IdPass>>::with_pass(ctx, viewport, pass_nr, |pass, _| *pass = IdPass::default(), |pass| pass.finish(start, outer, restore));
    out
}

impl IdPass {
    fn ordinal(&mut self, counter: Id, advance: bool) -> u32 {
        if !advance {
            return self.next.get(&counter).copied().unwrap_or_default();
        }

        let slot = self.next.entry(counter).or_default();
        let ordinal = *slot;
        if self.tracking {
            self.advances.push((counter, ordinal));
        }
        *slot += 1;
        ordinal
    }

    fn finish(&mut self, start: usize, outer: bool, restore: bool) {
        if restore {
            // Undo siblings in reverse order when they share a counter
            while self.advances.len() > start {
                let Some((id, previous)) = self.advances.pop() else { break };
                if previous == 0 {
                    self.next.remove(&id);
                } else {
                    self.next.insert(id, previous);
                }
            }
        }

        // An enclosing measurement can still undo a kept inner run
        self.tracking = outer;
        if !outer {
            self.advances.clear();
        }
    }
}

/// Step 3, id.
///
/// `register` is false for `measure_in`, which peeks, in a sizing pass, and for a container that shows nothing, which
/// claims its id with `claim_id`. `advance` is false only for
/// `measure_in`: a sizing pass advances the ordinals, so its ids equal those of the pass that follows it.
/// `ty` is the component's style key type and `name` its type name.
pub(crate) fn id(ui: &Ui, source: &IdSource, register: bool, advance: bool, ty: TypeId, name: &'static str) -> Id {
    let ctx = ui.ctx();
    let viewport = pass::current_viewport(ctx);
    let pass_nr = pass::pass_nr(ctx, viewport);
    let scope = ui.scope_id();
    let id = match *source {
        IdSource::Id(id) => id,
        IdSource::Salt(salt) => scope.with(salt),
        IdSource::Auto | IdSource::AutoFor(_) => {
            let pattern = match *source {
                IdSource::AutoFor(pattern) => Some(pattern),
                _ => None,
            };
            let counter = pattern.map_or_else(|| scope.with(ty), |pattern| scope.with((ty, pattern)));
            let ordinal = PerViewport::<Stamped<IdPass>>::with_pass(
                ctx,
                viewport,
                pass_nr,
                |pass, _| *pass = IdPass::default(),
                |pass| pass.ordinal(counter, advance),
            );
            pattern.map_or_else(|| scope.with((ty, ordinal)), |pattern| scope.with((ty, pattern, ordinal)))
        }
    };

    if register {
        crate::runtime::memory::register_owner(ctx, id);
        claim_id(ui, id, name);
    }

    id
}

/// Records `id` as taken in this pass and reports a second taker as a duplicate. Step 3 claims every id it registers;
/// a container that shows nothing claims its id without registering it.
pub(crate) fn claim_id(ui: &Ui, id: Id, name: &'static str) {
    let ctx = ui.ctx();
    let viewport = pass::current_viewport(ctx);
    let pass_nr = pass::pass_nr(ctx, viewport);
    let repeated =
        PerViewport::<Stamped<IdPass>>::with_pass(ctx, viewport, pass_nr, |pass, _| *pass = IdPass::default(), |pass| !pass.seen.insert(id));
    if repeated {
        log::warn!("{name} was shown twice with the id {id:?} in one pass");
        inspect::finding(ctx, inspect::Finding { rule: "duplicate-id", component: name, subject: format!("{id:?}") });
    }
}

/// A measuring pass can keep one draft and retry another before the real pass repeats the sequence.
#[cfg(feature = "suite")]
#[crate::testing::trial]
fn automatic_ids_follow_nested_measurement_decisions() {
    let mut frames = crate::testing::Frames::new();
    frames.frame(vec![], |ui| {
        let next = |source, advance| id(ui, &source, false, advance, TypeId::of::<()>(), "test");
        let sibling = || next(IdSource::Auto, true);
        let other = || next(IdSource::AutoFor(TypeId::of::<u8>()), true);
        let first = sibling();
        let peek = next(IdSource::Auto, false);
        assert_ne!(first, peek);
        let sequence = || [sibling(), other(), sibling()];

        let measured = keeping_ids(ui.ctx(), || {
            let kept = keeping_ids(ui.ctx(), || (sequence(), false));
            assert_eq!(kept[0], peek);
            let rejected = keeping_ids(ui.ctx(), || (sequence(), true));
            assert_ne!(rejected, kept);
            assert_eq!(sequence(), rejected, "a retry reuses only the rejected siblings");
            ((kept, rejected), true)
        });

        assert_eq!(next(IdSource::Auto, false), peek);
        let shown = keeping_ids(ui.ctx(), || (sequence(), false));
        assert_eq!((shown, sequence()), measured, "the outer rollback includes kept inner runs");
    });
}
