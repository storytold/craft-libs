//! A collection whose rows a [`RowWindow`] places (`Collection::window`): what the item step does in place of measuring rows,
//! placing them from a scroll offset and following an anchor row.
//!
//! The steps around it scroll as they do for any collection, by `self.offset`. Here that is where the window put the rows this
//! pass, and what a step added to it goes to the list as one move of the person (`follow_offset`): the wheel, the keys, the
//! middle button and a drag at an edge know nothing of the list. Only the scroll bar's thumb and a reveal speak to it
//! themselves, as each has a rule of its own there.

use super::measure::RowMeasure;
use super::members::{item_hash, item_id};
use super::rows::row_group;
use super::{ItemsHooks, SCROLL, Source};
use crate::contract::cx::{CxCore, Pointer as _, THUMB};
use crate::contract::steps;
use crate::contract::{Collection, Cx, Internal, PaintUi, Resolved, Sizing};
use crate::fonts::earlier::Earlier;
use crate::fonts::on_demand;
use crate::primitives::{PaintShape, StrokeWidth};
use crate::runtime::egui::{alloc, child, repaint};
use crate::runtime::env::{Env, EnvView};
use crate::runtime::memory::{self, MemoryStage};
use crate::runtime::{focus, frame, keys, layout_memory, motion, pass_state, pointer};
use crate::style::UiTokens;
use craft_behavior::{
    Arranged, AwaitedFaces, ColumnKey, ContentHash, DisplayOrder, ExtentIndex, ExtentKey, Flow, ItemLayout, ItemSource, ListWindow, MeasuredExtent,
    MoveMods, NavMove, NavShape, PointerButton, PressPhase, Proposal, Reliance, RevealAlign, RowExtent, RowWindow, ScrollPos, ScrollSpan,
    SelectionModel as _, Showing, SizeHint,
};
use craft_theme::Contrast;
use egui::{Context, Id, Pos2, Rect, Ui, UiBuilder, Vec2};
use std::borrow::Cow;
use std::hash::{DefaultHasher, Hash, Hasher as _};
use std::sync::Arc;

/// Past both ends of every list. Where an end is, is a guess until the rows on the way are measured, so a move to it goes as
/// far as it can.
const TO_THE_END: f64 = 1e15;
/// A row is whole in view where it is cut off by no more than this.
const SLIP: f64 = 0.5;
/// The band at an edge of the view where a drag scrolls, as a share of the view, and its least and greatest height.
const EDGE_SHARE: f32 = 0.12;
const EDGE_BAND: (f32, f32) = (20.0, 72.0);
/// The seconds the light takes from one wave over the placeholders to the next, and between two of its steps.
const WAVE: f64 = 1.6;
const WAVE_TICK: f64 = 1.0 / 30.0;

/// Where a collection paints a placeholder for a row that is not measured yet ([`Collection::paint_placeholder`]).
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct PlaceholderRow {
    /// The room of the row, as high as it is guessed to be.
    pub rect: Rect,
    /// The row's position, for example to vary the drawing.
    pub at: usize,
    /// How far the wave over the placeholders is, from 0 to 1, or `None` where motion is reduced: draw them still.
    pub phase: Option<f32>,
}

/// The egui widget of the app that has the focus and turned the page.
#[derive(Clone, Copy, Default)]
struct PagedFrom(Option<Id>);

impl crate::runtime::memory::Resting for PagedFrom {
    fn at_rest(&self) -> bool {
        self.0.is_none()
    }
}

/// The collections with a window that this pass showed while an egui widget of the app had the focus, with that widget and the
/// collection's rows.
#[derive(Default)]
pub(crate) struct PageKeys(Vec<(Id, Id, Rect)>);

/// Where the collection `id` keeps its [`PagedFrom`].
fn paged_slot(id: Id) -> Id {
    memory::sub(id, "paged from")
}

/// As the pass ends: each collection whose rows are under the focused egui widget turns its pages in the next pass, by the page
/// keys that nothing took.
fn turn_pages(ctx: &Context) {
    let page = |event: &egui::Event| match event {
        egui::Event::Key { key: egui::Key::PageUp, pressed: true, modifiers: egui::Modifiers::NONE, .. } => Some(NavMove::PageUp),
        egui::Event::Key { key: egui::Key::PageDown, pressed: true, modifiers: egui::Modifiers::NONE, .. } => Some(NavMove::PageDown),
        _ => None,
    };
    let over = pass_state::with::<PageKeys, _>(ctx, |keys| std::mem::take(&mut keys.0));
    let over: Vec<_> = over.into_iter().filter(|(list, widget, rows)| focus::is_drawn_over(ctx, *widget, *list, *rows)).collect();
    if over.is_empty() {
        return;
    }
    let pages: Vec<_> = keys::unclaimed_events(ctx).iter().filter_map(page).map(|mv| (mv, MoveMods::PLAIN)).collect();
    for (list, widget, _) in over.into_iter().filter(|_| !pages.is_empty()) {
        memory::with_session::<PagedFrom, _>(ctx, paged_slot(list), |paged| paged.0 = Some(widget));
        steps::scroll_owner::queue_moves(ctx, list, pages.clone());
    }
}

/// The window of a pass: the collection's own, as the pass moves it, until the real run gives it back.
pub(super) struct Placed<K> {
    pub(super) rows: RowWindow<K>,
    pub(super) arranged: Option<Arranged<K>>,
    key: Option<ExtentKey>,
    view: f32,
    /// How far the pass goes on to an end of the list, instead of showing the row it reveals.
    to_end: Option<f64>,
    /// Whether the row it reveals was come to from below: one higher than the view then shows its end.
    goes_up: bool,
}

impl<K: Clone + Eq + Hash> Placed<K> {
    pub(super) fn new(rows: RowWindow<K>) -> Self {
        Placed { rows, arranged: None, key: None, view: 0.0, to_end: None, goes_up: false }
    }

    /// The offsets, in the coordinates the rows are placed in, that show the start and the end of the list.
    pub(super) fn range(&self, view: f32) -> (f64, f64) {
        let list = self.rows.list();
        let (base, at) = (self.base(), list.offset());
        (base - at.max(0.0), base + (list.total() - f64::from(view) - at).max(0.0))
    }

    /// Where the window put the rows.
    fn base(&self) -> f64 {
        self.arranged.as_ref().map_or(0.0, |arranged| arranged.offset)
    }

    /// What the scroll bar shows: its thumb stays under the pointer that holds it, however long the rows turn out to be.
    pub(super) fn bar(&self, view: f32) -> ScrollSpan {
        let (share, size) = self.rows.list().thumb();
        let view = f64::from(view);
        let length = if size > 0.0 { view / size } else { view };
        let start = share * (length - view).max(0.0);
        ScrollSpan::new(0.0..length, start..start + view)
    }

    /// Whether row `at` is on screen as a row. Where a placeholder stands for it, or nothing, it shows nowhere.
    pub(super) fn shows(&self, at: usize) -> bool {
        self.arranged.as_ref().is_some_and(|arranged| arranged.rows.binary_search(&at).is_ok())
    }

    fn showing(&self) -> Option<Showing> {
        self.arranged.as_ref().map(|arranged| arranged.showing)
    }
}

impl<C: Collection> ItemsHooks<'_, '_, C> {
    /// Takes the collection's window for the pass, if it has one and its layout can place rows by it.
    pub(super) fn take_window(&mut self, comp: &mut C, ctx: &Context, id: Id) {
        let places = self.scrolls && !self.in_view && C::ItemLayout::of_extents(&ExtentIndex::default(), 0.0, &[]).is_some();
        let Source::Given(given) = self.source else { return };
        if let Some(rows) = places.then(|| comp.window()).flatten() {
            self.source = Source::Listed(Box::new(Listed { given, list: rows.list().clone(), ctx: ctx.clone(), id }));
            self.window = Some(Placed::new(rows.clone()));
        }
    }

    /// The layout of the rows at the heights the list knows or guesses, `width` wide: for the size of the collection, before
    /// it is known how much of them shows.
    pub(super) fn guessed_layout(&self, comp: &C, ui: &Ui, width: f32, room: f32) -> Option<C::ItemLayout> {
        let mut rows = self.window.as_ref()?.rows.clone();
        if self.is_as_high_as_rows(comp) || !room.is_finite() {
            let view = room.min(super::hooks::unbounded_height(ui.ctx()));
            // A collection as high as its rows takes the heights of this pass. The copy goes: the pass places the rows once it
            // has a view.
            if let Some(key) = comp.extent_key(ui, width).or(rows.extent_key()) {
                rows.arrange(&*self.source, key, view, frame::clock(ui.ctx()));
            }
        }
        C::ItemLayout::of_extents(rows.list().extents(), width, &[])
    }

    /// Places the rows for the view `view`, whose bar is `bar` wide.
    pub(super) fn place_window(&mut self, comp: &C, ui: &Ui, view: Rect, bar: f32) {
        // The rows lie beside the bar whether or not it shows, where the collection lays them out so: a row that is measured
        // may bring the bar, and must not change the width of all the others.
        let beside = self.layout.as_deref().and_then(|layout| comp.layout_beside_bar(layout, bar));
        let width = beside.as_ref().or(self.layout.as_deref()).map_or(view.width(), |layout| layout.content_size().x as f32);
        if beside.is_some() {
            self.across = self.layout.take();
        }
        let key = comp.extent_key(ui, width);
        if key.is_none() {
            // The fonts come with the next pass, which nothing else may ask for.
            motion::wake_at(ui.ctx(), frame::clock(ui.ctx()) + WAVE_TICK);
        }
        if let Some(window) = &mut self.window {
            (window.key, window.view) = (key.or(window.rows.extent_key()), view.height());
        }
        self.arrange_window(ui.ctx());
        if let Some(layout) = self.layout.as_deref().filter(|_| beside.is_some()) {
            comp.layout_settled(layout);
        }
    }

    /// Asks the window for the rows to show, and takes them as the pass's layout and offset.
    fn arrange_window(&mut self, ctx: &Context) {
        let Some(window) = &mut self.window else { return };
        let Some(key) = window.key else { return };
        if window.rows.list().has_unread() {
            // The list then knows where they are, and the source is not asked for them with every pass.
            for kept in [self.lead.key.as_ref(), self.selection.anchor(), self.renaming.key.as_ref()].into_iter().flatten() {
                window.rows.find(&*self.source, kept);
            }
        }
        let arranged = window.rows.arrange(&*self.source, key, window.view, frame::clock(ctx));
        let Some(layout) = self.layout_of(&arranged.extents, arranged.width, &arranged.rows) else { return };
        let Some(window) = &mut self.window else { return };
        self.columns = layout.column_count() as u32;
        self.offset = arranged.offset;
        self.content = layout.content_size();
        self.layout = Some(Arc::new(layout));
        if let Source::Listed(listed) = &mut self.source {
            listed.list = window.rows.list().clone();
        }
        window.arranged = Some(arranged);
    }

    /// The layout of rows of these heights, with the columns of the header.
    fn layout_of(&self, extents: &ExtentIndex, width: f32, rows: &[usize]) -> Option<C::ItemLayout> {
        let mut layout = C::ItemLayout::of_extents(extents, width, rows)?;
        if self.header.has_columns() {
            layout.set_column_lead(self.header.lead());
            layout.set_columns(&self.header.columns(width));
        }
        Some(layout)
    }

    /// Measures the rows in view that the source has no heights for, by the item of each, for the collection `id` placed in
    /// `env`: then no row in view waits.
    pub(super) fn measure_window(&mut self, comp: &C, ui: &Ui, (id, env, resolved): (Id, &Env, &Resolved<'_>), at_read: bool) {
        if self.unmeasured().is_empty() {
            return;
        }
        let kept = Self::kept_env(env, resolved);
        let env = Self::rows_env(comp, kept.as_ref().unwrap_or(env), id, resolved.size, comp.props(Internal::new()).surface);
        self.measure_in_view(comp, ui, (id, env.view(), &env), at_read);
    }

    /// As `measure_window`, under the env `installed` of the rows.
    pub(super) fn measure_in_view(&mut self, comp: &C, ui: &Ui, (id, view, installed): (Id, EnvView<'_>, &Env), at_read: bool) {
        let ctx = ui.ctx().clone();
        let mut tried: Vec<usize> = Vec::new();
        loop {
            let mut todo = self.unmeasured().to_vec();
            todo.retain(|at| !tried.contains(at));
            let Some((width, extents)) = self.window.as_ref().and_then(|window| Some((window.key?.width(), window.rows.list().extents().clone())))
            else {
                return;
            };
            let Some(layout) = self.layout_of(&extents, width, &todo).filter(|_| !todo.is_empty()) else { return };
            let known = self.known_among(comp, at_read, Some(&todo));
            let (striped, tree) = (comp.items().striped, matches!(layout.nav(), NavShape::Tree));
            let mut memory = MemoryStage::open_peek(&ctx, id);
            for at in todo {
                tried.push(at);
                let odd = striped && self.stripe_run(None, at).is_multiple_of(2) && !self.source.is_section(at);
                let (state, flags) = self.known_row(at, &known, odd);
                let mut cells = Vec::new();
                layout.cells(at, ScrollPos::default(), &mut cells);
                let row = RowMeasure { at, rect: layout.rect(at, ScrollPos::default()), cells, state, flags, tree };
                let measure_row = || {
                    self.measure_row(comp, ui, (id, view, installed), &mut memory, row, |measure, detail, _| {
                        // Nothing here knows how high a detail body is: such a row waits for a height from the app.
                        (!detail).then(|| measure(Proposal::Width(width)).0.y)
                    })
                };
                // The faces its texts lack are loaded before it shows.
                let (height, lacks) = layout_memory::boundary(&ctx, true, || steps::measuring(&ctx, || on_demand::loading_ahead(measure_row)));
                on_demand::row_lacks(&ctx, row_number(id, &self.source.key(at)), lacks);
                if let (Some(height), Some(window)) = (height, &mut self.window) {
                    // The item may show any text, also one a face is missing for.
                    window.rows.set_measured(&*self.source, at, MeasuredExtent::new(height, Reliance::Open));
                }
            }
            self.arrange_window(&ctx);
            if self.is_as_high_as_rows(comp) {
                // Its size was taken before the heights were known.
                repaint::request(&ctx);
            }
        }
    }

    /// The rows in view that wait for a height that only their items give.
    fn unmeasured(&self) -> &[usize] {
        self.window.as_ref().and_then(|window| window.arranged.as_ref()).map_or(&[], |arranged| &arranged.unmeasured)
    }

    /// What the row `key`, `width` wide, is laid out by, and the look its text has where that is not the one of now.
    pub(super) fn laid_out_by(&self, key: &C::Key, width: f32) -> (Option<ExtentKey>, Option<Earlier>) {
        let Some(window) = &self.window else { return (None, None) };
        let faces = window.rows.earlier_faces(key);
        // The frame that is held is as wide as it was.
        let by = window.key.map(|by| by.faces(faces.unwrap_or(by.faces)).at_width(width));
        (by, faces.map(|faces| Earlier::new(&faces)))
    }

    /// What the rows are measured by in this pass.
    pub(super) fn measured_by(&self) -> Option<ExtentKey> {
        self.window.as_ref().and_then(|window| window.key)
    }

    /// The rows the pass builds.
    pub(super) fn built_rows(&self) -> Vec<usize> {
        let arranged = self.window.as_ref().and_then(|window| window.arranged.as_ref());
        arranged.map_or(&[][..], |arranged| &arranged.rows).iter().copied().chain(self.kept_alive()).collect()
    }

    /// Whether the collection is sized by its rows.
    fn is_as_high_as_rows(&self, comp: &C) -> bool {
        matches!(comp.props(Internal::new()).sizing, Sizing::Content | Sizing::FillWidth) || self.from_content.1 || self.capped
    }

    /// Moves the list by what the steps before added to the offset, or on to the end that the move `ended` names, and places
    /// the rows anew.
    pub(super) fn follow_offset(&mut self, ctx: &Context, ended: Option<NavMove>) {
        let offset = self.offset;
        let Some(window) = &mut self.window else { return };
        let by = ended.and_then(to_end).unwrap_or(offset - window.base());
        if by != 0.0 {
            window.rows.list_mut().scroll_by(by);
            self.arrange_window(ctx);
        }
    }

    /// The scroll bar's span over rows whose offset runs through `range`, in a view `view` high.
    pub(super) fn bar_span(&self, (least, most): (f64, f64), view: f32) -> ScrollSpan {
        let view_end = f64::from(view);
        match &self.window {
            Some(window) => window.bar(view),
            None => ScrollSpan::new(least..most + view_end, self.offset..self.offset + view_end),
        }
    }

    /// The moves of the scroll bar: a press on its track pages, and its thumb is held.
    pub(super) fn bar_window(&mut self, core: &CxCore<'_>, track: f32, min_thumb: f32) {
        let Some(window) = &mut self.window else { return };
        if core.memory.is_peek() || crate::runtime::measure::active(&core.ctx) {
            return;
        }
        let span = window.bar(window.view);
        let phase = core.part_if_declared(SCROLL.at(THUMB)).map(|part| part.press.phase);
        let held = window.rows.is_thumb_held();
        let share = |from: Pos2, to: Pos2| {
            let (_, thumb) = craft_behavior::scroll::thumb(&span, track, min_thumb);
            f64::from(to.y - from.y) / f64::from((track - thumb).max(1.0))
        };
        match phase {
            Some(PressPhase::Down { .. }) => window.rows.press_thumb(),
            Some(PressPhase::Held { .. }) => return,
            Some(PressPhase::DragStart { start, pos, .. } | PressPhase::Drag { start, pos, .. }) => {
                window.rows.drag_thumb(share(start.origin, pos));
            }
            Some(PressPhase::Cancel { .. }) => window.rows.release_thumb(true),
            Some(PressPhase::Release { start, pos, click: false, .. }) if held => {
                window.rows.drag_thumb(share(start.origin, pos));
                window.rows.release_thumb(false);
            }
            _ if held => window.rows.release_thumb(false),
            _ => {
                if let Some(range) = core.scroll_moved(SCROLL) {
                    self.offset += range.start - span.visible.start;
                }
                return;
            }
        }
        // The offset moves with it, which `scroll_rows` marks as the person's own scrolling.
        self.arrange_window(&core.ctx);
    }

    /// The offset at which the pointer finds the row the person saw under it. The offset the pass read stays for a collection
    /// without a window.
    pub(super) fn seen_offset(&self, core: &CxCore<'_>, rect: Rect) -> f64 {
        let Some((window, arranged)) = self.window.as_ref().and_then(|window| Some((window, window.arranged.as_ref()?))) else {
            return self.offset_at_read;
        };
        let at = core.press.phase.start().map(|start| start.origin).or_else(|| crate::runtime::pointer::frame(&core.ctx).pos);
        let at = at.map(|at| self.xf.map_or(at, |map| map.to_layer(at)));
        at.and_then(|at| window.rows.seen_offset(arranged, f64::from(at.y - rect.min.y))).unwrap_or(self.offset)
    }

    /// The window's row at the offset `y` and how far below its top that is. `None` without a window.
    pub(super) fn row_at(&self, y: f64) -> Option<(C::Key, f64)> {
        let extents = &self.window.as_ref()?.arranged.as_ref()?.extents;
        let (at, _) = extents.at(y)?;
        Some((self.source.key(at), y - extents.start(at)))
    }

    /// The top of the window's row `key`. `None` without a window or the row.
    pub(super) fn row_top(&self, key: &C::Key) -> Option<f64> {
        let extents = &self.window.as_ref()?.arranged.as_ref()?.extents;
        Some(extents.start(self.source.index_of(key)?))
    }

    /// How the row that the key `mv` moved the lead to comes into view. At an end that is the end of the list, also where its last
    /// rows are not measured yet.
    pub(super) fn window_goes(&mut self, mv: NavMove) {
        if let Some(window) = &mut self.window {
            (window.to_end, window.goes_up) = (to_end(mv), matches!(mv, NavMove::Up | NavMove::PageUp));
        }
    }

    /// Whether a scroll toward the end counts although the end is in view: the list then follows it again.
    pub(super) fn can_follow_again(&self) -> bool {
        self.window.as_ref().is_some_and(|window| window.rows.list().can_follow_again())
    }

    /// The key `mv` was pressed, which goes toward the end if the end is in view and was not followed: now it is.
    pub(super) fn follow_again(&mut self, mv: NavMove) -> bool {
        let is_down = matches!(mv, NavMove::End | NavMove::PageDown) && self.can_follow_again();
        if let Some(window) = self.window.as_mut().filter(|_| is_down) {
            window.rows.list_mut().scroll_by(TO_THE_END);
        }
        is_down
    }

    /// The row that the first move `mv` comes to where no row is the lead, so that it goes on from what is in view and not from an
    /// end of the list: an arrow lands on the first or last row that is whole in view, and a page key turns the page as it does
    /// on a control in a row and lands on the row at the edge it goes to. In a list that follows its end both stay there.
    /// `None` for Home and End, and without a window.
    pub(super) fn begin_in_window(&mut self, core: &CxCore<'_>, mv: NavMove, goes_to_end: bool) -> Option<usize> {
        let (is_down, is_page) = match mv {
            NavMove::Down | NavMove::Forward => (true, false),
            NavMove::Up | NavMove::Back => (false, false),
            NavMove::PageDown => (true, true),
            NavMove::PageUp => (false, true),
            _ => return None,
        };
        let window = self.window.as_mut().filter(|window| window.arranged.is_some())?;
        let (least, most) = window.range(window.view);
        let view = f64::from(window.view);
        let page = craft_behavior::scroll::jump(&ScrollSpan::new(least..most + view, self.offset..self.offset + view), mv);
        if let Some(page) = page.filter(|page| !goes_to_end && (page.start - self.offset).abs() > SLIP) {
            window.rows.list_mut().scroll_by(page.start - self.offset);
            if !core.memory.is_peek() && !crate::runtime::measure::active(&core.ctx) {
                focus::note_body_scroll(&core.ctx, core.id);
            }
        }
        self.arrange_window(&core.ctx);
        let list = self.window.as_ref()?.rows.list();
        let is_last = if is_page { is_down } else { !is_down || list.follows_end() };
        let at = whole_in_view(list, is_last)?;
        let layout = self.layout.clone()?;
        Some(self.off_section(&layout, at, !is_last))
    }

    /// An arrow or a page key at the lead row `at`, where that is higher than the view and goes on below or above it: shows more
    /// of the row, by a step or by a page that keeps a step of what shows, up to the row's end. False where the key goes on to
    /// another row: nothing more of this one is on that side, or it is out of view.
    pub(super) fn read_on(&mut self, core: &CxCore<'_>, at: usize, mv: NavMove) -> bool {
        let (is_down, is_page) = match mv {
            NavMove::Down => (true, false),
            NavMove::Up => (false, false),
            NavMove::PageDown => (true, true),
            NavMove::PageUp => (false, true),
            _ => return false,
        };
        let Some(window) = self.window.as_mut().filter(|window| window.shows(at)) else { return false };
        let (extents, offset, view) = (window.rows.list().extents(), window.rows.list().offset(), f64::from(window.view));
        let (top, extent) = (extents.start(at) - offset, f64::from(extents.extent(at)));
        let bottom = top + extent;
        let rest = if is_down { bottom - view } else { -top };
        if extent <= view + SLIP || rest <= SLIP || top >= view || bottom <= 0.0 {
            return false;
        }
        let step = f64::from(edge_step(window.view));
        let by = if is_page { (view - step).max(step) } else { step }.min(rest);
        window.rows.list_mut().scroll_by(if is_down { by } else { -by });
        if !core.memory.is_peek() && !crate::runtime::measure::active(&core.ctx) {
            focus::note_body_scroll(&core.ctx, core.id);
        }
        self.arrange_window(&core.ctx);
        true
    }

    /// Whether the rows in view may come to lie elsewhere, as some are not measured.
    pub(super) fn waits_to_show(&self) -> bool {
        self.window_waits() && self.window.as_ref().is_some_and(|window| !window.rows.list().follows_end())
    }

    /// Shows row `at` in the view, by the least move or in its middle.
    pub(super) fn reveal_in_window(&mut self, ctx: &Context, at: usize, center: bool) {
        let Some(window) = &mut self.window else { return };
        let goes_up = std::mem::take(&mut window.goes_up);
        match window.to_end.take() {
            Some(by) => window.rows.list_mut().scroll_by(by),
            None => window.rows.reveal_row(&*self.source, at, if center { RevealAlign::Center } else { RevealAlign::Nearest }),
        }
        self.arrange_window(ctx);
        let Some(window) = self.window.as_mut().filter(|window| goes_up && window.shows(at)) else { return };
        let more = f64::from(window.rows.list().extents().extent(at)) - f64::from(window.view);
        if more > SLIP {
            window.rows.list_mut().scroll_by(more);
            self.arrange_window(ctx);
        }
    }

    /// The rows a page key passes, from the row `from`: as many as make the view less the row itself, so that one row shows
    /// before and after.
    pub(super) fn window_page(&self, from: usize, forward: bool) -> Option<usize> {
        let window = self.window.as_ref()?;
        let extents = window.rows.list().extents();
        let by = (f64::from(window.view) - f64::from(extents.extent(from))).max(0.0);
        let to = extents.start(from) + if forward { by } else { -by };
        let to = extents.at(to.max(0.0)).map_or(self.source.len().saturating_sub(1), |(at, _)| at);
        Some(from.abs_diff(to).max(1))
    }

    /// The height a drag at an edge of the view goes by: the first row's, or a share of the view where rows have any height.
    pub(super) fn edge_row(&self, layout: &C::ItemLayout, view: f32) -> f32 {
        match &self.window {
            Some(_) => edge_step(view),
            None => layout.rect(0, ScrollPos::default()).height(),
        }
    }

    /// The rows to build: those the window gave, of which those in the view `size` are shown.
    pub(super) fn window_rows(&self, layout: &C::ItemLayout, offset: ScrollPos, size: Vec2) -> Option<(Vec<usize>, Vec<usize>)> {
        // Without a key there is no row yet.
        let Some(arranged) = self.window.as_ref()?.arranged.as_ref() else { return Some((Vec::new(), Vec::new())) };
        let shown = |&at: &usize| {
            let row = layout.rect(at, offset).y_range();
            row.max > 0.0 && row.min < size.y
        };
        Some((arranged.rows.iter().copied().filter(shown).collect(), arranged.rows.clone()))
    }

    /// Draws the placeholders in the rows' space, cut to `clip`, and asks for the pass that goes on without another event.
    pub(super) fn paint_placeholders(
        &self,
        comp: &mut C,
        ui: &mut Ui,
        env: &Env,
        cx: &Cx<'_, C>,
        (layout, rect, clip, rtl): (&C::ItemLayout, Rect, Rect, bool),
    ) {
        let Some(arranged) = self.window.as_ref().and_then(|window| window.arranged.as_ref()) else { return };
        let ctx = ui.ctx().clone();
        if let Some(wake) = arranged.wake {
            motion::wake_at(&ctx, wake);
        }
        if arranged.placeholders.is_empty() && arranged.opened.is_empty() {
            return;
        }
        let phase = motion::loop_phase(&ctx, env.motion, WAVE, Some(WAVE_TICK));
        let mut ui = alloc::child(ui, UiBuilder::new().max_rect(rect).layout(child::column_layout(rtl)));
        ui.set_clip_rect(clip.intersect(ui.clip_rect()));
        let mut ui = crate::contract::run::paint_ui(&mut ui, env, cx.core, cx.style, C::ROLE);
        for row in arranged.placeholders.iter().chain(&arranged.opened) {
            let place = Rect::from_min_size(Pos2::new(-(self.offset_x as f32), row.top as f32), Vec2::new(arranged.width, row.extent));
            comp.paint_placeholder(&mut ui, cx, PlaceholderRow { rect: self.to_screen(layout, rect, place, rtl), at: row.at, phase });
        }
    }

    /// What of the row `at`, which lies at `row`, shows inside `clip`.
    pub(super) fn row_clip(&self, at: usize, row: Rect, clip: Rect) -> Rect {
        match &self.window {
            // A row that is only kept alive: a placeholder stands for it, or nothing.
            Some(window) if !window.shows(at) => Rect::from_min_size(row.min, Vec2::ZERO),
            _ => clip,
        }
    }

    /// Whether what the collection shows waits for rows to be measured.
    pub(super) fn window_waits(&self) -> bool {
        self.window.as_ref().is_some_and(|window| window.showing() != Some(Showing::Rows))
    }

    /// The row that the person acts on in this pass: the one that is pressed or let go of, has the focus while a key is
    /// pressed that does not move it, or is acted on by assistive technology, each also by a control in it. `rect` is the
    /// rows' and `clear` the part of it beside the scroll bar.
    pub(super) fn row_acted_on(&self, cx: &Cx<'_, C>, rect: Rect, clear: Rect) -> Option<C::Key> {
        self.window.as_ref()?;
        let (ctx, id) = (&cx.core.ctx, cx.core.id);
        // A thumb can be let go of beside the bar.
        if cx.core.part_if_declared(SCROLL.at(THUMB)).is_some_and(|part| part.press.phase.start().is_some()) {
            return None;
        }
        let pressed = pointer::with_pass_raw(ctx, |pass| {
            let frame = pass.frame.as_ref()?;
            let released = frame.releases.iter().find(|release| release.button == PointerButton::Primary).map(|release| release.pos);
            released.or_else(|| frame.press.filter(|press| press.button == PointerButton::Primary).map(|press| press.origin))
        });
        if let Some(pos) = pressed.map(|pos| self.xf.map_or(pos, |map| map.to_layer(pos))).filter(|pos| clear.contains(*pos)) {
            return self.row_at(self.seen_offset(cx.core, rect) + f64::from(pos.y - rect.min.y)).map(|(key, _)| key);
        }
        let (is_keyed, mut on) = keys::actions(ctx);
        on.extend(focus::focused_stop(ctx).filter(|_| is_keyed));
        if on.contains(&(id, None)) && is_keyed {
            return self.lead.key.clone();
        }
        let groups: Vec<Id> = on.iter().filter_map(|stop| focus::stop_rec(ctx, *stop)?.stop.group).collect();
        let is_on = |key: &C::Key| {
            let item = item_id(ctx, id, key);
            groups.contains(&row_group(item)) || on.contains(&(id, Some(keys::ITEM_NODE.at(item_hash(ctx, id, key)))))
        };
        if on.is_empty() { None } else { self.shown.iter().map(|row| &row.key).find(|key| is_on(key)).cloned() }
    }

    /// Page Up and Page Down on an egui widget that the app drew by itself in the `rows` in view, or over them, turn the page, as
    /// they do on a component in a row: the widget keeps the focus while it is drawn, and then the collection has it. The keys
    /// are the widget's first, and those of all the app draws after the collection: what they leave is read as the pass ends
    /// (`turn_pages`).
    pub(super) fn page_for_widget(&self, core: &mut CxCore<'_>, rows: Rect) {
        if self.window.is_none() {
            return;
        }
        let (ctx, slot) = (core.ctx.clone(), paged_slot(core.id));
        let paged = core.memory.recall_session::<PagedFrom>(slot).0;
        let focused = focus::host_widget(&ctx);
        let is_here = focused.is_some_and(|widget| focus::is_drawn_over(&ctx, widget, core.id, rows));
        if paged.is_some_and(|widget| focus::is_lost(&ctx, widget)) {
            focus::request(&ctx, focus::FocusTarget::Id(core.id));
        }
        if paged.is_some() && !(is_here && paged == focused) {
            core.memory.keep_session(slot, PagedFrom(None));
        }
        if let Some(widget) = focused {
            pass_state::with::<PageKeys, _>(&ctx, |keys| keys.0.push((core.id, widget, rows)));
            frame::register_end_sweep(&ctx, std::any::TypeId::of::<PageKeys>(), turn_pages);
        }
    }

    /// Gives the window back to the collection, with what the pass painted and the row that the person acted on, which stays
    /// where it is while that changes the rows.
    pub(super) fn keep_window(&mut self, comp: &mut C, ctx: &Context, acted_on: Option<C::Key>) {
        let Some(mut placed) = self.window.take() else { return };
        if let Some(arranged) = &placed.arranged {
            placed.rows.painted(arranged);
        }
        if let Some(key) = acted_on {
            placed.rows.act_on(&key, frame::clock(ctx));
        }
        if let Some(window) = comp.window() {
            *window = placed.rows;
        }
    }
}

/// The step a list with rows of any height scrolls by, in a view `view` high.
fn edge_step(view: f32) -> f32 {
    (view * EDGE_SHARE).clamp(EDGE_BAND.0, EDGE_BAND.1)
}

/// The first or the last row of `list` that is whole in view, or that is in view at all if none is.
fn whole_in_view<K: Clone + Eq + Hash>(list: &ListWindow<K>, is_last: bool) -> Option<usize> {
    let extents = list.extents();
    let (start, end) = (list.offset().max(0.0), (list.offset() + list.view()).min(extents.total()));
    let bottom = |at: usize| extents.start(at) + f64::from(extents.extent(at));
    let is_whole = |at: &usize| extents.start(*at) >= start - SLIP && bottom(*at) <= end + SLIP;
    let at = |place: f64| extents.at(place.max(0.0)).map(|(at, _)| at);
    let edge = at(if is_last { end - SLIP } else { start + SLIP })?;
    let next = if is_last { at(extents.start(edge) - SLIP) } else { at(bottom(edge) + SLIP) };
    Some(next.filter(|next| !is_whole(&edge) && is_whole(next)).unwrap_or(edge))
}

/// The way to the end that the key `mv` names.
fn to_end(mv: NavMove) -> Option<f64> {
    match mv {
        NavMove::Start => Some(-TO_THE_END),
        NavMove::End => Some(TO_THE_END),
        _ => None,
    }
}

/// The source of a window's rows, which finds a key in the window's list.
pub(super) struct Listed<'s, K> {
    given: &'s dyn ItemSource<K>,
    list: ListWindow<K>,
    /// Loads the faces of the rows' texts.
    ctx: Context,
    id: Id,
}

/// What the row `key` of the collection `id` is known by where its missing characters are kept. Two rows with the same number
/// would wait for each other's faces, for as long as a row may.
fn row_number(id: Id, key: &impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    (id, key).hash(&mut hasher);
    hasher.finish()
}

impl<K: Clone + Eq + Hash> DisplayOrder<K> for Listed<'_, K> {
    fn len(&self) -> usize {
        self.given.len()
    }

    fn key(&self, at: usize) -> K {
        self.given.key(at)
    }

    /// The list knows the place of every key. Only where the source changed without a word, and until the list is brought in
    /// line, the source is asked.
    fn index_of(&self, key: &K) -> Option<usize> {
        let at = self.list.index_of(key);
        let knows_all = || self.list.len() == self.given.len() && !self.list.has_unread();
        let is_there = at.map_or_else(knows_all, |at| at < self.given.len() && self.given.key(at) == *key);
        if is_there { at } else { self.given.index_of(key) }
    }

    fn depth(&self, at: usize) -> usize {
        self.given.depth(at)
    }

    fn has_children(&self, at: usize) -> bool {
        self.given.has_children(at)
    }

    fn allows_center_drop(&self, at: usize) -> bool {
        self.given.allows_center_drop(at)
    }

    fn open(&self, at: usize) -> bool {
        self.given.open(at)
    }

    fn is_part(&self, at: usize) -> bool {
        self.given.is_part(at)
    }

    fn is_section(&self, at: usize) -> bool {
        self.given.is_section(at)
    }

    fn section_stop(&self, at: usize) -> bool {
        self.given.section_stop(at)
    }

    fn selectable_section(&self, at: usize) -> bool {
        self.given.selectable_section(at)
    }

    fn section_stops_before(&self, at: usize) -> usize {
        self.given.section_stops_before(at)
    }

    fn enabled(&self, at: usize) -> bool {
        self.given.enabled(at)
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        self.given.text(at)
    }

    fn revision(&self) -> Option<u64> {
        self.given.revision()
    }

    fn is_empty(&self) -> bool {
        self.given.is_empty()
    }
}

impl<K: Clone + Eq + Hash> ItemSource<K> for Listed<'_, K> {
    fn given_at(&self, at: usize) -> Option<usize> {
        self.given.given_at(at)
    }

    fn size_hint(&self, at: usize) -> SizeHint {
        self.given.size_hint(at)
    }

    fn extent(&self, at: usize, key: &ExtentKey) -> RowExtent {
        self.given.extent(at, key)
    }

    fn content(&self, at: usize) -> Option<ContentHash> {
        self.given.content(at)
    }

    fn measure_extent(&self, at: usize, key: &ExtentKey) -> Option<MeasuredExtent> {
        self.given.measure_extent(at, key)
    }

    fn awaited_faces(&self, at: usize) -> AwaitedFaces {
        let own = on_demand::awaited_by_row(&self.ctx, row_number(self.id, &self.given.key(at)));
        own.into_iter().chain(self.given.awaited_faces(at).iter()).collect()
    }

    fn has_painted(&self, at: usize, stamp: u64) -> bool {
        self.given.has_painted(at, stamp)
    }

    fn is_slow(&self, at: usize) -> bool {
        self.given.is_slow(at)
    }

    fn is_live(&self, at: usize) -> Option<bool> {
        self.given.is_live(at)
    }

    fn indexed_auto_rows(&self) -> bool {
        self.given.indexed_auto_rows()
    }

    fn toggled(&self, at: usize, column: &ColumnKey) -> bool {
        self.given.toggled(at, column)
    }

    fn toggle_enabled(&self, at: usize, column: &ColumnKey) -> bool {
        self.given.toggle_enabled(at, column)
    }

    fn sub_row(&self, at: usize) -> Option<usize> {
        self.given.sub_row(at)
    }

    fn menu_on_click(&self, at: usize) -> bool {
        self.given.menu_on_click(at)
    }
}

/// The default placeholder: a bubble at the reading start, whose light goes in a wave down the rows.
pub(in crate::contract) fn paint_bubble(ui: &PaintUi<'_>, row: &PlaceholderRow) {
    let tokens = &ui.env.tokens;
    let gap = tokens.space.gap.inline;
    let share = 0.45 + (row.at.wrapping_mul(37) % 9) as f32 * 0.05;
    let room = row.rect.shrink2(Vec2::new(gap, gap.min(row.rect.height() / 4.0)));
    let bubble = Flow::new(room, ui.env.direction.is_rtl()).take_start(room.width() * share).0;
    if !bubble.is_positive() {
        return;
    }
    let shape = PaintShape::Rect(bubble, UiTokens::corner(tokens.shape.radius.surface));
    let draw = ui.draw();
    let light = row.phase.map_or(1.0, |phase| {
        let turn = std::f32::consts::TAU * (phase - row.at as f32 * 0.12).rem_euclid(1.0);
        0.725 + 0.275 * turn.cos()
    });
    draw.faded(light, |draw| draw.fill(&shape, draw.role(|colors| colors.surface.control)));
    // Outside the fade: a faded edge would fall below the non-text contrast minimum.
    if tokens.contrast() == Contrast::High {
        draw.stroke(&shape, StrokeWidth::Thin, draw.role(|colors| colors.line.mark));
    }
}
