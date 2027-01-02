//! The layout services the trials check: bodies, measured blocks, the label column, `measure_slot` and
//! `arrange`, with placeholder children that take a given size.

use crate::contract::{Common, Component, Cx, MeasureCx, Role};
use crate::layout::{BodyLayout, place_in_flow, run_body};
use crate::runtime::egui::fixture;
use crate::runtime::layout_memory;
use crate::runtime::memory::sub;
use crate::style::{ComponentStyle, StyleCx};
use craft_behavior::{Metrics, Sense};
use egui::{Id, Rect, Response, Ui, Vec2};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Runs a body laid out by `layout` under `key` and places one child per entry of `sizes` in flow, as step 6
/// does. Returns each child's rect.
pub fn body(ui: &mut Ui, key: &'static str, layout: &BodyLayout, sizes: &[Vec2]) -> Vec<Rect> {
    let id = sub(ui.scope_id(), key);
    let place = |ui: &mut Ui| sizes.iter().map(|size| place_in_flow(ui, *size)).collect::<Vec<_>>();
    let builder = egui::UiBuilder::new().max_rect(ui.available_rect_before_wrap()).sizing_pass().invisible();
    let env = crate::runtime::env::Env::of(ui);
    crate::runtime::measure::measuring(&ui.ctx().clone(), || ui.scope_builder(builder, |ui| run_body(ui, &env, id, layout, Vec2::ZERO, place)));
    run_body(ui, &env, id, layout, Vec2::ZERO, place)
}

/// A block that placed itself from `key`'s entry of last pass and measured `real` this pass. Returns the size
/// it was placed with, `None` on its first appearance.
pub fn measured_block(ui: &Ui, key: &'static str, real: Vec2) -> Option<Vec2> {
    let id = sub(ui.scope_id(), key);
    let placed = layout_memory::read(ui.ctx(), id);
    layout_memory::record(ui.ctx(), id, real);
    placed
}

/// Starts a size tween under `key`.
pub fn start_tween(ui: &Ui, key: &'static str, from: Vec2, to: Vec2, duration: f64) {
    layout_memory::tween(ui.ctx(), sub(ui.scope_id(), key), from, to, duration);
}

/// The size under `key` as a placement reads it.
pub fn read_size(ui: &Ui, key: &'static str) -> Option<Vec2> {
    layout_memory::read(ui.ctx(), sub(ui.scope_id(), key))
}

/// The size under `key` without a placement using it.
pub fn peek_size(ui: &Ui, key: &'static str) -> Option<Vec2> {
    layout_memory::peek(ui.ctx(), sub(ui.scope_id(), key))
}

/// Whether the tween under `key` is still running.
pub fn is_animating(ui: &Ui, key: &'static str) -> bool {
    layout_memory::is_animating(ui.ctx(), sub(ui.scope_id(), key))
}

/// The id a keyed entry of this `Ui` lives under.
pub fn entry_id(ui: &Ui, key: &'static str) -> Id {
    sub(ui.scope_id(), key)
}

/// How many fill counts of sharing bodies the measuring sweeps of `ctx`'s passes left open.
pub fn open_fill_counts(ctx: &egui::Context) -> usize {
    crate::layout::body::open_fill_counts(ctx)
}

/// Shows `text` wrapped to the available width of a sizing slot, for `measure_slot` trials.
pub fn wrapped_text(ui: &mut Ui, text: &str) {
    fixture::wrapped_text(ui, text);
}

/// The test font definitions in another order.
pub fn reordered_fonts() -> egui::FontDefinitions {
    fixture::reordered_fonts()
}

/// A placeholder child of a fixed size: a leaf that measures `size`, senses nothing and paints nothing.
#[derive(Component)]
pub struct Block {
    #[common]
    common: Common,
    size: Vec2,
    measures: Option<Arc<AtomicUsize>>,
}

impl Block {
    /// A child that takes `size`.
    pub const fn new(size: Vec2) -> Self {
        Block { common: Common::new(), size, measures: None }
    }

    /// Counts each call of its measure in `measures`.
    pub fn counted(mut self, measures: &Arc<AtomicUsize>) -> Self {
        self.measures = Some(measures.clone());
        self
    }
}

/// The style of a `Block`: no padding.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
pub struct BlockStyle {
    #[style(metrics)]
    metrics: Metrics,
}

impl Component for Block {
    const ROLE: Role = Role::None;
    const PARTS: bool = false;
    const STOPS: bool = false;
    type Style = BlockStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: BlockStyleKey) -> BlockStyle {
        BlockStyle { metrics: Metrics::new() }
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        if let Some(measures) = &self.measures {
            measures.fetch_add(1, Ordering::Relaxed);
        }
        self.size
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// Runs `body` in a child `Ui` whose region is `rect`.
pub fn in_region<R>(ui: &mut Ui, rect: egui::Rect, body: impl FnOnce(&mut Ui) -> R) -> R {
    crate::runtime::egui::child::block(ui, Some(rect), egui::Layout::top_down(egui::Align::Min), body).0
}

/// Runs `body` in a child `Ui` whose region is `rect`, laid out as a row with its items centred across.
pub fn in_row_region<R>(ui: &mut Ui, rect: egui::Rect, body: impl FnOnce(&mut Ui) -> R) -> R {
    crate::runtime::egui::child::block(ui, Some(rect), egui::Layout::left_to_right(egui::Align::Center), body).0
}

/// Takes `size` in the layout of `ui` and returns its rect.
pub fn allocate(ui: &mut Ui, size: Vec2) -> egui::Rect {
    crate::runtime::egui::alloc::space(ui, size)
}

/// The owner of scrolling and document focus inherited by a component from its containing body.
pub fn scroll_owner(env: &crate::runtime::env::EnvView<'_>) -> Option<Id> {
    env.scroll_owner()
}

/// The innermost scroll area `ui` lays content out for, as the area keys its scroll state.
pub fn scroll_area(ui: &Ui) -> Option<Id> {
    crate::runtime::env::Env::of(ui).view().lazy_view().map(|view| view.owner)
}

/// The visible content rect of the innermost scroll area, excluding scrollbar lanes and scroll strips.
pub fn scroll_view(ui: &Ui) -> Option<egui::Rect> {
    crate::runtime::env::Env::of(ui).view().lazy_view().map(|view| view.rect)
}

/// The child the scroll position of the scroll area `area` ([`scroll_area`]) is named by: the first child at or after
/// the view's start in the last real run that laid the content out, which keeps what is in view in place while
/// extents before it change.
pub fn scroll_anchor(ctx: &egui::Context, area: Id) -> Option<Id> {
    crate::contract::body::scroll::anchor_of(ctx, area)
}
