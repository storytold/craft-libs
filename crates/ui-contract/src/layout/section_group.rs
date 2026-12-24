//! `SectionGroup`: blocks share the tallest height per section key, the row counterpart of `ColumnGroup`. The strips of
//! a mixer row give each section the height of the tallest strip's, so a strip that lacks a section keeps its room and
//! the sections after it (a fader, an automation mode) start level across the row.

use crate::runtime::layout_memory;
use crate::runtime::memory::sub;
use crate::runtime::pass_state;
use egui::{Context, Id, Ui, Vec2};
use std::collections::HashMap;
use std::fmt::Debug;
use std::hash::Hash;
use std::sync::Arc;

/// A block's report of one section's height to an open group, as a measuring run hands it forward: a pass that takes
/// a body's kept transcript makes it again, so the group's heights are what the run would have found.
struct Reported {
    group: Id,
    section: Id,
    height: f32,
}

impl layout_memory::Contribution for Reported {
    fn apply(&self, ctx: &Context) {
        add(ctx, self.group, self.section, self.height);
    }

    fn report(&self) -> Option<(Id, f32)> {
        Some((self.section.with("height"), self.height))
    }

    fn is_open(&self, ctx: &Context) -> bool {
        with_frame(ctx, self.group, |_| ()).is_some()
    }

    fn undo(&self, ctx: &Context) -> layout_memory::TakeBack {
        let (group, section) = (self.group, self.section);
        let was = with_frame(ctx, group, |tallest| tallest.get(&section).copied());
        Box::new(move |ctx| {
            let Some(was) = was else { return };
            with_frame(ctx, group, |tallest| match was {
                Some(height) => drop(tallest.insert(section, height)),
                None => drop(tallest.remove(&section)),
            });
        })
    }
}

/// The groups open in this pass, innermost last.
#[derive(Default)]
pub(crate) struct Open(Vec<Frame>);

/// An open group: the tallest height per section its blocks reported this run, keyed by the section's id under the
/// group, and the measuring runs open when it opened (`layout_memory::depth`).
struct Frame {
    id: Id,
    tallest: HashMap<Id, f32>,
    depth: usize,
}

/// Runs `f` on the heights of the innermost open group `group`; `None` when it is not open.
fn with_frame<R>(ctx: &Context, group: Id, f: impl FnOnce(&mut HashMap<Id, f32>) -> R) -> Option<R> {
    pass_state::with::<Open, _>(ctx, |open| open.0.iter_mut().rev().find(|frame| frame.id == group).map(|frame| f(&mut frame.tallest)))
}

/// Adds a section's `height` to the open group `group`.
fn add(ctx: &Context, group: Id, section: Id, height: f32) {
    with_frame(ctx, group, |tallest| {
        let tallest = tallest.entry(section).or_insert(0.0);
        *tallest = tallest.max(height);
    });
}

/// The innermost open group and the measuring runs open when it opened.
fn innermost(ctx: &Context) -> Option<(Id, usize)> {
    pass_state::with::<Open, _>(ctx, |open| open.0.last().map(|frame| (frame.id, frame.depth)))
}

/// The tallest height section `section` of the group `group` has: what this pass's measuring run recorded, or in that
/// run the tallest so far.
fn tallest(ctx: &Context, group: Id, section: Id) -> f32 {
    let so_far = with_frame(ctx, group, |tallest| tallest.get(&section).copied()).flatten().unwrap_or(0.0);
    layout_memory::measured(ctx, section).map_or(so_far, |found| found.took.y.max(so_far))
}

/// The tallest height per section key of one scope, measured through the same `LayoutMemory` rule as a
/// `ColumnGroup`'s widths: a measuring run of the scope records the tallest height each section's blocks reported, and
/// the real run's blocks read it.
pub struct SectionGroup;

impl SectionGroup {
    /// Runs `blocks` with a group named `key` under `ui`. Inside, [`height`](Self::height) reads and
    /// [`report`](Self::report) adds to the group's heights, whatever containers stand between.
    pub fn scope<R>(ui: &mut Ui, key: impl Hash + Debug, blocks: impl FnOnce(&mut Ui) -> R) -> R {
        let ctx = ui.ctx().clone();
        let id = sub(ui.scope_id(), key);
        let depth = layout_memory::depth(&ctx);
        pass_state::with::<Open, _>(&ctx, |open| open.0.push(Frame { id, tallest: HashMap::new(), depth }));
        let result = blocks(ui);
        let frame = pass_state::with::<Open, _>(&ctx, |open| open.0.pop());
        if let Some(frame) = frame
            && crate::runtime::measure::active(&ctx)
        {
            for (section, height) in frame.tallest {
                // A block whose record a later sweep reused reports nothing there, so the tallest of the pass stands.
                let height = layout_memory::measured(&ctx, section).map_or(height, |found| found.took.y.max(height));
                layout_memory::emit_record(&ctx, section, layout_memory::Measured::new(Vec2::ZERO, Vec2::new(0.0, height)));
            }
        }
        result
    }

    /// The height every block of the innermost open group gives section `section`: the tallest its measuring run
    /// found, or in that run the tallest so far. `None` outside every group, where a block's section takes its own
    /// height.
    pub fn height(ui: &Ui, section: impl Hash + Debug) -> Option<f32> {
        let ctx = ui.ctx();
        let (group, depth) = innermost(ctx)?;
        let section = sub(group, section);
        // A block's measure depends on the height as well as on its room: a sweep that has seen only some blocks gives
        // a shorter one.
        Some(layout_memory::read_input(ctx, depth, section, tallest(ctx, group, section)))
    }

    /// Reports that this block's section `section` took `content` high, to the innermost open group. Nothing happens
    /// outside every group.
    pub fn report(ui: &Ui, section: impl Hash + Debug, content: f32) {
        let ctx = ui.ctx();
        let Some((group, _)) = innermost(ctx) else { return };
        layout_memory::contribute(ctx, Arc::new(Reported { group, section: sub(group, section), height: content }));
    }

    /// Reports that this block's section `section` is the container `shown` answered for, as [`report`](Self::report)
    /// does with its height. A measuring run places nothing, so there the height is the one the container's measure
    /// recorded, and a sweep that recorded none reports nothing: a shown rect would report no height, unlike the real
    /// run, and the block's kept transcript would never match a real run.
    pub fn report_shown(ui: &Ui, section: impl Hash + Debug, shown: &egui::Response) {
        let ctx = ui.ctx();
        if !crate::runtime::measure::active(ctx) {
            return Self::report(ui, section, shown.rect.height());
        }
        if let Some(measured) = layout_memory::measured(ctx, shown.id) {
            Self::report(ui, section, measured.took.y);
        }
    }
}
