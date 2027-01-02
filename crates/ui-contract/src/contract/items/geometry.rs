//! Where rows sit: the rows' rect and scroll range, which rows a pass builds, and rows on the screen.

use super::hooks::bar_look;
use super::{ItemsHooks, ROW};
use crate::contract::{Collection, Cx, PartsCx};
use craft_behavior::{Flow, HitLevel, HitPriority, ItemLayout, ScrollPos, SelectionModel};
use egui::{Context, Id, Pos2, Rect};
use std::sync::Arc;

/// How far (in points) rows or columns may run past the view and still fit it: sizes are split and summed again in
/// `f32`, so content that exactly fits can total a hair more than the view, and a bar that comes and goes with that
/// error moves the content beside it as a panel is resized.
pub(super) const OVERFLOW_TOLERANCE: f64 = 0.5;

impl<'s, 'r, C: Collection> ItemsHooks<'s, 'r, C> {
    /// The rect of the rows: the content rect below the header row.
    pub(super) fn below_header(&self, area: Rect) -> Rect {
        Rect::from_min_max(Pos2::new(area.min.x, area.min.y + self.header.height), Pos2::new(area.max.x, area.max.y - self.horizontal_bar))
    }

    pub(super) fn rows_rect(&self, cx: &Cx<'_, C>) -> Rect {
        self.below_header(cx.core.content_rect)
    }

    /// Declares each item row's `ROW` part over its rect in the rows' view: hover only, above the collection's
    /// background and below its other parts and every row's own shapes.
    pub(super) fn row_parts(&self, pcx: &mut PartsCx<'_, C>) {
        for &(hash, _, rect) in &self.row_parts {
            pcx.part(ROW.at(hash), rect).exact_hit().priority(HitPriority::new(HitLevel::Background, 1));
        }
    }

    /// The item row whose `ROW` part, of the collection `id`, contains the pointer this pass, on top or not.
    pub(super) fn row_under_pointer(&self, ctx: &Context, id: Id) -> Option<usize> {
        let part = crate::runtime::pointer::parts_under(ctx, id).into_iter().find(|part| part.key == ROW)?;
        self.row_parts.iter().find(|(hash, ..)| part.index == Some(*hash)).map(|&(_, at, _)| at)
    }

    /// Whether the scroll bar shows over the rows' rect `view`: the rows scroll and run past its height, or the bar
    /// zooms them. Rows that run past the view by less than `OVERFLOW_TOLERANCE` fit it.
    pub(super) fn shows_bar(&self, view: Rect) -> bool {
        let range = self.max_offset(view.height()) - self.min_offset(view.height());
        self.scrolls && !self.in_view && (self.bar_zooms || range > OVERFLOW_TOLERANCE)
    }

    /// Places the rows beside a scroll bar `bar` wide when it shows over the rows' rect `view`, for a collection that
    /// lays them out so (`Collection::layout_beside_bar`), else across the whole width. The rows across the width decide,
    /// so rows that fit only beside the bar stay there and do not go back and forth.
    pub(super) fn settle_layout(&mut self, comp: &C, (ctx, id): (&Context, Id), view: Rect, bar: f32) {
        if self.source.is_empty() {
            return;
        }
        let beside = if let Some(across) = self.across.take() {
            let beside = self.layout.replace(Arc::clone(&across));
            self.take_extent(comp, ctx, id, &across);
            self.columns = across.column_count() as u32;
            beside
        } else {
            None
        };
        if !self.shows_bar(view) {
            if beside.is_some()
                && let Some(across) = self.layout.as_deref()
            {
                comp.layout_settled(across);
            }
            return;
        }
        let Some(beside) = beside.or_else(|| comp.layout_beside_bar(self.layout.as_deref()?, bar).map(Arc::new)) else { return };
        self.take_extent(comp, ctx, id, &beside);
        comp.layout_settled(&beside);
        self.columns = beside.column_count() as u32;
        self.across = self.layout.replace(beside);
    }

    /// The rows' rect `view` less the scroll bar's track while the bar shows or `self.across` is set.
    pub(super) fn clear_of_bar(&self, view: Rect, thickness: f32, rtl: bool) -> Rect {
        clear_of_bar(view, self.across.is_some() || self.shows_bar(view), thickness, rtl)
    }

    /// The rows' offset is in the layout's coordinates: 0 puts the first row at the view's top. The scroll range runs
    /// from `min_offset` to `max_offset`. The lead room lies before the first row, so the range starts at minus its
    /// height; aligned to the end, rows shorter than the view sit against its end, at a lesser offset still. In a
    /// view's body the rows scroll nowhere: the view pans them instead.
    pub(super) fn min_offset(&self, view: f32) -> f64 {
        if self.in_view {
            return 0.0;
        }
        let lead = -f64::from(self.lead_room);
        if self.end_align { lead.min(self.end_offset(view)) } else { lead }
    }

    pub(super) fn max_offset(&self, view: f32) -> f64 {
        if self.in_view {
            return 0.0;
        }
        let end = self.end_offset(view);
        if self.end_align { end } else { end.max(-f64::from(self.lead_room)) }
    }

    /// The offset that puts the last row's end at the view's end.
    fn end_offset(&self, view: f32) -> f64 {
        f64::from(self.content.y - view)
    }

    /// Places a bound distance from the end (`from_end`) as the offset that far from the end of a view `view` high, once
    /// the pass knows its view; the offset the read step found becomes the one the binding held.
    pub(super) fn place_from_end(&mut self, view: f32) {
        if let (Some(distance), Some(read)) = (self.from_end.take(), self.from_end_at_read) {
            let end = self.max_offset(view);
            (self.offset, self.offset_at_read) = (end - distance, end - read);
        }
    }

    /// `offset` within the scroll range of a view `view` high; the end while the offset follows it.
    pub(super) fn in_range(&self, offset: f64, view: f32) -> f64 {
        let (least, most) = (self.min_offset(view), self.max_offset(view));
        if self.follows_end { most } else { offset.clamp(least, most) }
    }

    /// The scroll range of a view `view` high as a scroll span from its start: the extent and the offset's place in it,
    /// which the wheel reads.
    pub(super) fn scroll_extent(&self, view: f32) -> (f64, f64) {
        let least = self.min_offset(view);
        (self.max_offset(view) - least + f64::from(view), self.offset - least)
    }

    /// The content extent (the rows of `layout` and the body below them, `content_extent`) and the lead room: the room
    /// is the first row's height when the props ask for it and the rows scroll.
    pub(super) fn take_extent(&mut self, comp: &C, ctx: &Context, id: Id, layout: &C::ItemLayout) {
        self.content = Self::content_extent(comp, ctx, id, layout);
        let first = (comp.items().lead_room && self.scrolls && !self.in_view && !self.source.is_empty() && layout.shown(0))
            .then(|| layout.rect(0, ScrollPos::default()).height());
        self.lead_room = first.unwrap_or(0.0).max(0.0);
        // Columns under a header share the width they are given, so their rows end at the view's end.
        self.own_columns =
            self.sheet && !self.header.has_columns() && (0..layout.column_count()).any(|column| layout.column_extent(column).is_some());
    }

    /// What the rows scroll over sideways in the rows' rect `view`: the width of their content, and the gutter of a docked
    /// scroll bar that shows, which cuts the rows. Rows that fit the view have no such room, except in a sheet, where the
    /// gutter cuts the last columns also when they end inside the view.
    pub(super) fn extent_x(&self, view: Rect) -> f32 {
        let content = self.content.x;
        if !self.docked_bar {
            return content;
        }
        let gutter = view.width() - self.clear_of_bar(view, bar_look(&self.scroll_look(), true).lane(), false).width();
        let room = if self.own_columns { view.width() - gutter } else { view.width() };
        if f64::from(content - room) > OVERFLOW_TOLERANCE { content + gutter } else { content }
    }

    /// How far the rows scroll sideways in the rows' rect `view`: nowhere in a view's body, as `max_offset`.
    pub(super) fn max_offset_x(&self, view: Rect) -> f64 {
        if self.in_view { 0.0 } else { f64::from((self.extent_x(view) - view.width()).max(0.0)) }
    }

    /// The height of the first row that shows: the unit of a page and of the bands a drag scrolls at. Zero when no row
    /// shows.
    pub(super) fn first_row_height(&self, layout: &C::ItemLayout) -> f32 {
        let len = self.source.len();
        let height = |at: usize| if layout.shown(at) { layout.rect(at, ScrollPos::default()).height() } else { 0.0 };
        if len == 0 {
            return 0.0;
        }
        let first = height(0);
        if first > 0.0 {
            return first;
        }
        if layout.content_size().y <= 0.0 {
            return 0.0;
        }
        // The layout finds the row at the top of the content without a visit to each hidden row before it. The point
        // lies just inside that row: a hidden row can hold the top edge itself.
        let top = Pos2::new(0.0, f32::MIN_POSITIVE);
        let found = layout.hit(top, ScrollPos::default()).filter(|&at| at < len).map(height).filter(|&height| height > 0.0);
        found.or_else(|| (1..len).map(height).find(|&height| height > 0.0)).unwrap_or(0.0)
    }

    /// The rows Page Up and Page Down move by in a view `view` high: one less than fit it, and at least one.
    pub(super) fn page_rows(&self, layout: &C::ItemLayout, view: f32) -> usize {
        let row = self.first_row_height(layout);
        if row > 0.0 { ((view / row) as usize).saturating_sub(1).max(1) } else { 1 }
    }

    /// `point` of the rows' coordinates on the screen.
    pub(super) fn on_screen(&self, point: Pos2) -> Pos2 {
        self.xf.map_or(point, |map| map.to_screen(point))
    }
}

impl<C: Collection> ItemsHooks<'_, '_, C> {
    /// The rows in view and the positions the pass builds: the rows in view (out-of-view content runs nowhere,
    /// `runtime::lazy`), then the rows kept alive while scrolled out (the lead, the anchor, the renaming row and the
    /// grabbed row).
    ///
    /// `xf` is the body transform the rows are shown through: the layout culls in item space, so the screen viewport
    /// is mapped into it and its moved min folded into the scroll offset.
    pub(super) fn built(
        &self,
        layout: &C::ItemLayout,
        view: Rect,
        offset: ScrollPos,
        xf: Option<crate::runtime::egui::areas::LayerMap>,
    ) -> (Vec<usize>, Vec<usize>) {
        let (offset, size) = match xf {
            Some(map) => {
                let seen = Rect::from_two_pos(map.to_layer(view.min), map.to_layer(view.max));
                let moved = seen.min - view.min;
                (ScrollPos { x: offset.x + f64::from(moved.x), y: offset.y + f64::from(moved.y) }, seen.size())
            }
            None => (offset, view.size()),
        };
        let mut shown = Vec::new();
        layout.visible(offset, size, &mut shown);
        let mut order = shown.clone();
        let keep = [self.lead.key.as_ref(), self.selection.anchor(), self.renaming.key.as_ref(), self.drags.grabbed.as_ref()];
        // An item of a closed group has no rect: it is never built.
        for at in keep.into_iter().flatten().filter_map(|key| self.index_of(key)).filter(|&at| layout.shown(at)) {
            if !order.contains(&at) {
                order.push(at);
            }
        }
        (shown, order)
    }

    /// The rows since the last section row up to and including `at` (0 for a section row), continuing from `last`, the
    /// result for an earlier row: stripes start again after a section.
    pub(super) fn stripe_run(&self, last: Option<(usize, usize)>, at: usize) -> usize {
        match last {
            Some((from, run)) if from <= at => (from + 1..=at).fold(run, |run, row| if self.source.is_section(row) { 0 } else { run + 1 }),
            _ => (0..=at).rev().take_while(|&row| !self.source.is_section(row)).count(),
        }
    }

    /// The screen rect of row `at`: logical layout coordinates mirrored under right-to-left, then moved to the view.
    pub(super) fn screen(&self, layout: &C::ItemLayout, view: Rect, at: usize, offset: ScrollPos, rtl: bool) -> Rect {
        self.to_screen(layout, view, layout.rect(at, offset), rtl)
    }

    /// A rect of the layout's logical, viewport-relative coordinates on the screen.
    pub(super) fn to_screen(&self, layout: &C::ItemLayout, view: Rect, local: Rect, rtl: bool) -> Rect {
        let local = if rtl && layout.mirrors() { Flow::new(Rect::from_min_size(Pos2::ZERO, view.size()), true).to_physical(local) } else { local };
        local.translate(view.min.to_vec2())
    }

    /// The layout's grid view on the screen: sections placed in the view and mirrored under right-to-left.
    pub(super) fn grid_screen(&self, layout: &C::ItemLayout, grid: &craft_behavior::GridView, view: Rect, rtl: bool) -> craft_behavior::GridView {
        let mirrored = rtl && layout.mirrors();
        let edge = |x: f32| if mirrored { view.max.x - x } else { view.min.x + x };
        craft_behavior::GridView::new(grid.sections.iter().map(|section| {
            let edges = section.edges.iter().map(|&x| edge(x)).collect();
            craft_behavior::GridSection::new(self.to_screen(layout, view, section.rect, rtl), section.columns.clone(), edges)
        }))
    }
}

/// The rows' rect `view` less the scroll bar's track of `thickness` while the bar `shows`.
pub(super) fn clear_of_bar(view: Rect, shows: bool, thickness: f32, rtl: bool) -> Rect {
    if !shows {
        return view;
    }
    let track = bar_track(view, thickness, rtl);
    if rtl {
        Rect::from_min_max(Pos2::new(track.max.x, view.min.y), view.max)
    } else {
        Rect::from_min_max(view.min, Pos2::new(track.min.x, view.max.y))
    }
}

/// The scroll bar's track of `thickness` along the end edge of the rows' rect `view` (its left edge under right-to-left).
pub(super) fn bar_track(view: Rect, thickness: f32, rtl: bool) -> Rect {
    if rtl {
        Rect::from_min_max(view.min, Pos2::new(view.min.x + thickness, view.max.y))
    } else {
        Rect::from_min_max(Pos2::new(view.max.x - thickness, view.min.y), view.max)
    }
}
