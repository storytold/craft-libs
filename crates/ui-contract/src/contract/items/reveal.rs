//! Bringing a row into view: a requested reveal and the scroll that does it.

use super::hooks::anchor_place;
use super::measure::{Known, RowMeasure};
use super::{ItemsHooks, Revealing, rows};
use crate::contract::steps::scroll_owner;
use crate::contract::{Collection, Cx};
use crate::runtime::env::{Env, EnvView};
use crate::runtime::memory::MemoryStage;
use crate::runtime::moment::Moment;
use crate::runtime::{focus, lazy};
use craft_behavior::{ItemLayout, PartRef, Proposal, ScrollPos};
use egui::{Id, Pos2, Rect, Ui, Vec2};
use std::sync::Arc;

impl<C: Collection> ItemsHooks<'_, '_, C> {
    /// Moves the lead to the item requested by `Collection::reveal` and scrolls it into view. The collection keeps
    /// its own lead and scroll when a key or press moves the selection after the component does in the same pass.
    pub(super) fn requested_reveal(&mut self, comp: &C, layout: &C::ItemLayout) {
        if self.own_selection.as_ref().is_some_and(|own| own != &self.selection) {
            return;
        }
        if let Some(at) = comp.reveal().and_then(|key| self.index_of(key)).filter(|&at| !self.source.section_stop(at)) {
            let key = self.source.key(at);
            if self.lead.key.as_ref() != Some(&key) {
                self.lead.rested = None;
            }
            self.lead.key = Some(key);
            self.lead.at = at;
            let queued = (self.page_reveal.take(), self.reveal_around.take());
            self.reveal_with(layout, at);
            // The app asks as it shows the collection, not with the pass's input. A row that is not shown leaves the
            // reveal the input queued as it was.
            let now = |(at, _)| (at, Moment::now());
            self.page_reveal = self.page_reveal.map(now).or(queued.0);
            self.reveal_around = self.reveal_around.map(now).or(queued.1);
        }
    }

    /// Brings row `at` into view: the collection's own scroll moves before the rows are built (`place_reveal`), and the
    /// scroll owner around the collection is then asked to show the row where it stands (`reveal_around`). Without a
    /// scroll of its own, the page's scroll owner is asked at the end of the item step (`page_reveal`). A collection in a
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
                self.reveal_around = Some((at, self.input_at));
            }
        } else {
            self.page_reveal = Some((at, self.input_at));
        }
    }

    /// The row to reveal in the surrounding scroll owner, placed through the collection's transform. Of rows that scroll
    /// in the collection it is what their view `rect` shows of the row at their offset, below the frozen rows, and
    /// `None` for a row they scrolled out: the reveal moves only what is around the collection.
    pub(super) fn page_reveal_rect(&self, layout: &C::ItemLayout, rect: Rect, at: usize, rtl: bool) -> Option<Rect> {
        if !layout.shown(at) {
            return None;
        }
        let mut row = self.screen(layout, rect, at, ScrollPos { x: self.offset_x, y: self.offset }, rtl);
        if self.scrolls && !self.in_view {
            // The rows are cut in their own space, as they are painted.
            let view = self.xf.map_or(rect, |map| Rect::from_two_pos(map.to_layer(rect.min), map.to_layer(rect.max)));
            let below_frozen = Rect::from_min_max(Pos2::new(view.min.x, view.min.y + layout.frozen_band(at)), view.max);
            row = Some(row.intersect(below_frozen)).filter(|shown| shown.is_positive())?;
        }
        Some(self.xf.map_or(row, |map| Rect::from_two_pos(map.to_screen(row.min), map.to_screen(row.max))))
    }

    /// Where the focus on the collection itself shows: on what it shows of its lead row (`page_reveal_rect`), or on the
    /// whole collection while its layout shows no lead row. `None` for a lead row its rows scrolled out.
    pub(super) fn lead_shown(&self, cx: &Cx<'_, C>, rtl: bool) -> Option<Rect> {
        let layout = self.layout.as_deref()?;
        match self.lead.key.as_ref().and_then(|key| self.index_of(key)).filter(|&at| layout.shown(at)) {
            Some(at) => self.page_reveal_rect(layout, self.rows_rect(cx), at, rtl),
            None => Some(cx.core.rect),
        }
    }

    /// What the collection shows of its part `part`: a header cell in the header's view, once the columns moved by
    /// `moved_x` on the screen, or a part of the rows' space (`PartsCx::in_body`) through the transform, in the rows'
    /// view. `None` where nothing of it shows. Any other part shows where it is.
    fn part_shown(&self, cx: &Cx<'_, C>, part: PartRef, moved_x: f32) -> Option<Rect> {
        let (rect, view) = if let Some((cell, view)) = self.header.cell_and_view(part) {
            (cell.translate(Vec2::new(moved_x, 0.0)), view)
        } else {
            let result = cx.core.results.get(&(part.key, part.index))?;
            if !result.body {
                return Some(result.rect);
            }
            let rect = result.rect;
            let shown = self.xf.map_or(rect, |map| Rect::from_two_pos(map.to_screen(rect.min), map.to_screen(rect.max)));
            (shown, self.rows_rect(cx))
        };
        Some(rect.intersect(view)).filter(|shown| shown.is_positive())
    }

    /// Where a focus that arrives on the collection starts while no lead row and no part of it shows: the collection's top
    /// down to the height of its first shown row, never the whole collection, which can be longer than any view. Rows
    /// that stand at the end of a taller view (`ContentAlign::End`) start below its top: there it is the first row alone.
    fn start_shown(&self, cx: &Cx<'_, C>) -> Rect {
        let (whole, rows) = (cx.core.rect, self.rows_rect(cx));
        let first = self.layout.as_deref().and_then(|layout| {
            let at = (0..self.source.len()).find(|&at| layout.shown(at))?;
            Some(layout.rect(at, ScrollPos { x: 0.0, y: self.offset.min(0.0) }))
        });
        let Some(first) = first else { return whole };
        let height = first.height();
        let below = |y: f32| self.xf.map_or(rows.min.y + y, |map| map.to_screen(map.to_layer(rows.min) + Vec2::new(0.0, y)).y);
        // The row's own place: a frozen row stays at the top of rows that stand at the end.
        let gap = if self.offset < 0.0 { first.min.y.max(0.0) } else { 0.0 };
        let top = if gap > 0.0 { below(gap).clamp(whole.min.y, whole.max.y) } else { whole.min.y };
        Rect::from_min_max(Pos2::new(whole.min.x, top), Pos2::new(whole.max.x, below(gap + height).min(whole.max.y)))
    }

    /// What a focus that arrived on the collection shows in the scroll owner around it: what the collection shows of its
    /// part `part`, moved by `moved_x`, or of its lead row, else its start (`start_shown`). A lead row that its own rows
    /// scrolled out stays out: the focus moves only what is around the collection. `None` for a collection in a view's
    /// body, whether it scrolls its rows or not: the view stays where the user panned it.
    fn arrival_shown(&self, cx: &Cx<'_, C>, part: Option<PartRef>, moved_x: f32, rtl: bool) -> Option<Rect> {
        if cx.core.env.in_view_body() {
            return None;
        }
        let shown = match part {
            Some(part) => self.part_shown(cx, part, moved_x),
            None => {
                let layout = self.layout.as_deref();
                let lead = self.lead.key.as_ref().and_then(|key| self.index_of(key));
                layout.zip(lead).and_then(|(layout, at)| self.page_reveal_rect(layout, self.rows_rect(cx), at, rtl))
            }
        };
        Some(shown.unwrap_or_else(|| self.start_shown(cx)))
    }

    /// Takes the reveal of the focus on the collection itself, of its lead row or of one of its parts. A header cell
    /// moves the columns sideways into view. What the collection shows of the focus also goes on to the scroll body
    /// around, for a focus that arrived (`arrival_shown`) and after a resize of that body, unless the body was reset
    /// since (`Reveal::asked`). Keeps where the focus shows for the next resize (`focus::reveal_again`).
    pub(super) fn settle_reveal(&mut self, cx: &mut Cx<'_, C>) {
        let (id, ctx, rtl) = (cx.core.id, cx.core.ctx.clone(), cx.core.flow.is_rtl());
        let (owner, offset_before) = (cx.core.env.scroll_owner(), self.offset_x);
        if let Some(focus::Revealed { part, asked, resized }) = focus::take_reveal_of(&ctx, id, owner, scroll_owner::moves_queued) {
            if let Some(by) = part.filter(|_| self.scrolls).and_then(|part| self.header.reveal_x(part, rtl)) {
                let max = self.max_offset_x(self.rows_rect(cx).width());
                self.offset_x = (self.offset_x + by).clamp(0.0, max);
                crate::runtime::egui::repaint::request(&ctx);
            }
            if cx.core.reveal.is_none() {
                let moved = (self.offset_x - offset_before) as f32;
                let moved = if rtl { moved } else { -moved };
                let shown = match part {
                    _ if !resized => self.arrival_shown(cx, part, moved, rtl),
                    Some(part) => self.part_shown(cx, part, moved),
                    None => self.lead_shown(cx, rtl),
                };
                cx.core.reveal = shown.map(|rect| scroll_owner::AskedRect { rect, asked });
            }
        }
        if focus::facts(&ctx, id).focused && !cx.core.memory.is_peek() && !crate::runtime::measure::active(&ctx) {
            let shown = self.lead_shown(cx, rtl);
            focus::registration::record_shown_lead(&ctx, id, cx.core.response.rect.min, shown);
        }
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
                    self.aim_reveal(layout, at, view.size(), center);
                    Some(at)
                }
                Revealing::Tail(span) => {
                    let start = self.tail_top(comp, &ctx, id, layout);
                    self.aim_span(start + span.top, start + span.bottom, view.height());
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
                    let read = layout.rect(at, ScrollPos { x: self.offset_x_at_read, y: self.offset_at_read });
                    let child = super::members::item_id(&ctx, id, &self.source.key(at));
                    self.anchor = Some(lazy::Anchor { child, at: anchor_place(read, self.along_row), edge: false });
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

    /// Moves the offset so that row `at` shows wholly in a view of the size `view`, below the frozen rows, centred there
    /// along y if requested, otherwise from the nearer edge. A frozen row shows at every offset, so it moves nothing. One
    /// row that the collection scrolls along (`Collection::scrolls_along_row`) scrolls along x to the item too, from the
    /// nearer edge; other rows keep their sideways offset.
    fn aim_reveal(&mut self, layout: &C::ItemLayout, at: usize, view: Vec2, center: bool) {
        if at < layout.first_navigable() {
            return;
        }
        let rect = layout.rect(at, ScrollPos { x: self.offset_x, y: self.offset });
        if self.along_row {
            if rect.min.x < 0.0 {
                self.offset_x += f64::from(rect.min.x);
            } else if rect.max.x > view.x {
                self.offset_x += f64::from(rect.max.x - view.x);
            }
            self.offset_x = self.offset_x.clamp(0.0, self.max_offset_x(view.x));
        }
        let view = view.y;
        let top = layout.frozen_band(at);
        if center && rect.height() <= view - top {
            self.offset += f64::from(rect.center().y - (top + view) * 0.5);
            self.follows_end = false;
        } else if rect.min.y < top {
            self.offset += f64::from(rect.min.y - top);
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
