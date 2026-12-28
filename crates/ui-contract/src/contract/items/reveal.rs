//! Bringing a row into view: a requested reveal and the scroll that does it.

use super::measure::{Known, RowMeasure};
use super::{ItemsHooks, Revealing, rows};
use crate::contract::Collection;
use crate::runtime::env::{Env, EnvView};
use crate::runtime::lazy;
use crate::runtime::memory::MemoryStage;
use craft_behavior::{ItemLayout, Proposal, ScrollPos};
use egui::{Id, Rect, Ui, Vec2};
use std::sync::Arc;

impl<C: Collection> ItemsHooks<'_, '_, C> {
    /// The item the collection was asked to reveal (`Collection::reveal`, a one-shot request of the pass): the lead
    /// moves to it and it scrolls into view.
    pub(super) fn requested_reveal(&mut self, comp: &C, layout: &C::ItemLayout) {
        if let Some(at) = comp.reveal().and_then(|key| self.index_of(key)).filter(|&at| !self.source.section_stop(at)) {
            let key = self.source.key(at);
            if self.lead.key.as_ref() != Some(&key) {
                self.lead.rested = None;
            }
            self.lead.key = Some(key);
            self.lead.at = at;
            self.reveal_with(layout, at);
        }
    }

    /// Brings row `at` into view: the collection's own scroll moves before the rows are built (`place_reveal`), or,
    /// without one, the page's scroll owner is asked at the end of the item step (`page_reveal`). A collection in a
    /// view's body scrolls nothing, so the view pans to the row, wires and all.
    pub(super) fn reveal_with(&mut self, layout: &C::ItemLayout, at: usize) {
        if !layout.shown(at) {
            return;
        }
        if self.scrolls && !self.in_view {
            // A span of the body below the rows that a control asked to show in the last pass was taken once this
            // pass: it stays, so the row does not drop it. A row asked for earlier in the pass gives way to this one.
            if !matches!(self.revealing, Some(Revealing::Tail(..))) {
                self.revealing = Some(Revealing::Row(at));
            }
        } else {
            self.page_reveal = Some(at);
        }
    }

    /// The row to reveal in the surrounding scroll owner, placed through the collection's transform. Of rows that scroll
    /// in the collection it is what their view `rect` shows of the row at their offset, and `None` for a row they
    /// scrolled out: the reveal moves only what is around the collection.
    pub(super) fn page_reveal_rect(&self, layout: &C::ItemLayout, rect: Rect, at: usize, rtl: bool) -> Option<Rect> {
        if !layout.shown(at) {
            return None;
        }
        let row = self.screen(layout, rect, at, ScrollPos { x: self.offset_x, y: self.offset }, rtl);
        let row = self.xf.map_or(row, |map| Rect::from_two_pos(map.to_screen(row.min), map.to_screen(row.max)));
        if !self.scrolls || self.in_view {
            return Some(row);
        }
        Some(row.intersect(rect)).filter(|shown| shown.is_positive())
    }

    /// Scrolls what this pass reveals (a row, or a span of the body below the rows) into the rows' view `view`, before
    /// the rows are built. A row the pass builds for the first time takes its measured height when built and moves the
    /// rows after it, the body below them included, so the auto rows that share the view with the revealed row, up to
    /// it, or with the revealed span, and have no kept height are built and measured first, under the rows' env
    /// `installed`, until the scroll that shows the row or the span places it by measured heights only. The build
    /// takes those heights (they are this pass's measure) and does not measure the rows again. The rows are measured
    /// with the state `known` the pass leaves them in; returns them.
    pub(super) fn place_reveal(
        &mut self,
        comp: &C,
        ui: &Ui,
        (id, view_env, installed): (Id, EnvView<'_>, &Env),
        (layout, known): (&mut Arc<C::ItemLayout>, &Known<C::Key>),
        view: Rect,
    ) -> Vec<usize> {
        let mut measured = Vec::new();
        let Some(target) = self.revealing.take() else { return measured };
        if let Revealing::Row(at) = target
            && !layout.shown(at)
        {
            return measured;
        }
        let ctx = ui.ctx().clone();
        let (striped, tree) = (comp.items().striped, matches!(layout.nav(), craft_behavior::NavShape::Tree));
        let height_key = layout.height_cache_key();
        loop {
            // The rows measured ahead: those up to the revealed row, or every row in view above the body.
            let last = match target {
                Revealing::Row(at) => {
                    let center = comp.center_reveal() && comp.reveal().is_some_and(|key| *key == self.source.key(at));
                    self.aim_reveal(layout, at, view.height(), center);
                    Some(at)
                }
                Revealing::Tail(top, bottom) => {
                    let start = self.tail_top(comp, &ctx, id, layout);
                    self.aim_span(start + top, start + bottom, view.height());
                    None
                }
            };
            let mut in_view = Vec::new();
            layout.visible(ScrollPos { x: self.offset_x, y: self.offset }, view.size(), &mut in_view);
            let source = &*self.source;
            let candidates: Vec<(usize, u64)> = super::members::with_item_hashes(&ctx, id, |hash| {
                in_view
                    .into_iter()
                    .chain(last)
                    .filter(|&row| last.is_none_or(|at| row <= at) && layout.is_auto(row) && !source.section_stop(row) && !measured.contains(&row))
                    .map(|row| (row, hash(&source.key(row))))
                    .collect()
            });
            let unmeasured: Vec<usize> = rows::measured_heights(&ctx, id, |height| {
                candidates.into_iter().filter(|&(_, hash)| height(rows::measured_id(id, hash, height_key)).is_none()).map(|(row, _)| row).collect()
            });
            if unmeasured.is_empty() {
                // The revealed row is the anchor: rows that came or went before it this pass (an undo that put a row
                // back above the view) do not move it out of view again. The anchor's place is at the offset the pass
                // read, as the anchor rule takes the reveal's own move off it. The body below the rows names no row:
                // the anchor rule names the first row in view.
                if let Some(at) = last {
                    let read = layout.rect(at, ScrollPos { x: self.offset_x, y: self.offset_at_read });
                    let child = super::members::item_id(&ctx, id, &self.source.key(at));
                    self.anchor = Some(lazy::Anchor { child, at: Vec2::new(0.0, read.min.y), edge: false });
                }
                return measured;
            }
            let mut memory = MemoryStage::open_peek(&ctx, id);
            for row in unmeasured {
                if measured.contains(&row) {
                    continue;
                }
                let rect = layout.rect(row, ScrollPos::default());
                let mut cells = Vec::new();
                layout.cells(row, ScrollPos::default(), &mut cells);
                let odd = striped && self.stripe_run(None, row).is_multiple_of(2) && !self.source.is_section(row);
                let (state, flags) = self.known_row(row, known, odd);
                let measure = RowMeasure { at: row, rect, cells, state, flags, tree };
                let (size, fits) = crate::contract::steps::measuring(&ctx, || {
                    self.measure_row(comp, ui, (id, view_env, installed), &mut memory, measure, |measure, _, fits| {
                        (measure(Proposal::Width(rect.width())).0, fits)
                    })
                });
                // After the measure, which took the row's place among the keys of its hash.
                let item_hash = super::members::item_hash(&ctx, id, &self.source.key(row));
                let height_id = rows::measured_id(id, item_hash, height_key);
                #[cfg(feature = "testing")]
                crate::runtime::measure::count_row_measure(&ctx, height_id);
                rows::record_measure(&ctx, id, height_id, Vec2::new(rect.width(), size.y));
                Arc::make_mut(layout).set_height(row, size.y);
                let fit = fits.then_some(size.x);
                if rows::keep_fit(&ctx, id, item_hash, fit) {
                    Arc::make_mut(layout).set_fit(row, fit);
                }
                measured.push(row);
            }
            self.take_extent(comp, &ctx, id, &**layout);
        }
    }

    /// Moves the offset so that row `at` shows wholly in a view `view` high, centred if requested, otherwise from the nearer edge.
    fn aim_reveal(&mut self, layout: &C::ItemLayout, at: usize, view: f32, center: bool) {
        let rect = layout.rect(at, ScrollPos { x: 0.0, y: self.offset });
        if center && rect.height() <= view {
            self.offset += f64::from(rect.center().y - view * 0.5);
            self.follows_end = false;
        } else if rect.min.y < 0.0 {
            self.offset += f64::from(rect.min.y);
            self.follows_end = false;
        } else if rect.max.y > view {
            self.offset += f64::from(rect.max.y - view);
        }
        self.offset = self.in_range(self.offset, view);
    }

    /// Moves the offset so that the span `top..bottom` of the rows' content shows wholly in a view `view` high, from
    /// the nearer edge.
    fn aim_span(&mut self, top: f32, bottom: f32, view: f32) {
        let (top, bottom) = (f64::from(top) - self.offset, f64::from(bottom) - self.offset);
        if top < 0.0 {
            self.offset += top;
            self.follows_end = false;
        } else if bottom > f64::from(view) {
            self.offset += bottom - f64::from(view);
        }
        self.offset = self.in_range(self.offset, view);
    }

    /// Where the body below the rows starts in the rows' content, by `layout`: under the last row, or, in an empty
    /// collection, under the empty state, as the content step places it.
    pub(super) fn tail_top(&self, comp: &C, ctx: &egui::Context, id: Id, layout: &C::ItemLayout) -> f32 {
        let empty = if self.source.is_empty() { (self.content.y - Self::tail_height(comp, ctx, id)).max(0.0) } else { 0.0 };
        (layout.content_size().y as f32).max(empty)
    }
}
