//! `RichList`: very many rows of text, cards and pictures, each as high as its [`RowPlan`] says: a conversation, a log.

use super::{PlanRow, PlanRowEvent};
use crate::contract::{
    Bind, BindMut, Collection, CollectionProps, CollectionResponse, Common, Component, ContainerProps, Cx, Props as _, Role, ShowCollection as _,
    Sizing,
};
use crate::primitives::{ExtentStore, FontsMeasure, PlacedRow, PlanRecipe, WorkerMeasure};
use crate::runtime::env::Label;
use crate::runtime::frame;
use crate::style::{ComponentStyle, FocusLook, StyleCx, SurfaceLook};
use craft_behavior::{
    ContentHash, DisplayOrder, ExtentIndex, ExtentKey, ExtentLayout, ItemSource, ListWindow, MeasuredExtent, Metrics, Overscan, PlanBlock,
    PlanExtent, PlanMemo, Reliance, RevealAlign, RowExtent, RowPlan, RowWindow, SavedPosition, Selection,
};
use egui::Ui;
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::hash::Hash;
use std::sync::Arc;

/// The rows built above and below the view, in points: two turns of a wheel, so that scrolling waits for nothing.
const OVERSCAN: f64 = 600.0;
/// The bytes of text from which a row that is not on screen yet is left to the worker, with a placeholder meanwhile: laying
/// so much out takes longer than a frame has.
const HEAVY: usize = 64 * 1024;
/// The rows whose places are kept from pass to pass.
const PLACED: usize = 1024;
/// The seconds a list that is shown for the first time waits for the fonts of the rows it opens at.
const OPENING: f64 = 0.25;
/// The rows to each side that it looks at for that.
const OPENS_WITH: usize = 64;

/// The rows of a [`RichList`]: what each of them shows, as a plan.
pub trait RichRows<K>: DisplayOrder<K> {
    /// What row `at` shows. It is asked of the rows on screen in every pass, so keep the plans.
    fn plan(&self, at: usize) -> Arc<RowPlan>;

    /// The [`content_hash`](RowPlan::content_hash) of the plan of row `at`. The default makes and hashes the plan. It is asked
    /// of the rows near the view in every pass, and of each other row once as it is measured, so keep it with the row.
    fn content(&self, at: usize) -> ContentHash {
        self.plan(at).content_hash()
    }

    /// The plan of row `at` for a worker, which can also make it: for a plan that takes long to make, as from markup.
    fn recipe(&self, at: usize) -> PlanRecipe {
        PlanRecipe::Ready(self.plan(at))
    }

    /// How high row `at` is thought to be at `width` until it is measured, without looking at much of it: the scroll bar
    /// shows the length of the list from that at first.
    fn guess(&self, _at: usize, _width: f32) -> f32 {
        72.0
    }
}

/// The places of the blocks of a row that was laid out.
struct Placed {
    content: Option<ContentHash>,
    key: ExtentKey,
    extent: Arc<PlanExtent>,
    /// The pass it was used in last.
    used: u64,
}

/// What a [`RichList`] keeps from pass to pass: where it is scrolled to, the heights of its rows and the worker that measures
/// them. The app has one for each list, for as long as it wants the list to stay where it is.
pub struct RichListState<K> {
    window: RowWindow<K>,
    rest: Rest<K>,
}

struct Rest<K> {
    worker: WorkerMeasure<K>,
    placed: HashMap<K, Placed>,
    store: Option<ExtentStore>,
    /// The row to show when the rows are at hand.
    reveal: Option<(K, RevealAlign)>,
    opening: Opening<K>,
    pass: u64,
}

/// A list that opens. Rows that were shown without their fonts would move all others as these come.
enum Opening<K> {
    /// It was not shown yet, and opens at the row of this key, or else at its start or its end.
    At(Option<K>),
    /// Bubbles stand for the rows since this time.
    Since(f64, Option<K>),
    /// It shows its rows.
    Done,
}

impl<K: Clone + Eq + Hash + Send + Sync + 'static> Rest<K> {
    fn new() -> Self {
        Rest { worker: WorkerMeasure::new(), placed: HashMap::new(), store: None, reveal: None, opening: Opening::At(None), pass: 0 }
    }

    /// The list opens at the row of `key`, if it did not open yet.
    fn open_at(&mut self, key: Option<K>) {
        match &mut self.opening {
            Opening::At(at) | Opening::Since(_, at) => *at = key,
            Opening::Done => {}
        }
    }

    /// Whether the rows the list opens at wait for a font, which is only so for a moment.
    fn waits_for_fonts(&mut self, ui: &Ui, rows: &(impl RichRows<K> + ?Sized), at_end: bool, measure: &mut FontsMeasure) -> bool {
        let now = frame::clock(ui.ctx());
        let (since, key) = match std::mem::replace(&mut self.opening, Opening::Done) {
            Opening::At(key) => (now, key),
            Opening::Since(since, key) => (since, key),
            Opening::Done => return false,
        };
        let at = key.as_ref().and_then(|key| rows.index_of(key)).unwrap_or(if at_end { rows.len() } else { 0 });
        if now < since + OPENING && lacks_fonts(rows, at, (ui.available_width(), ui.clip_rect().height()), measure) {
            frame::request_repaint_after(ui.ctx(), since + OPENING - now);
            self.opening = Opening::Since(since, key);
        }
        matches!(self.opening, Opening::Since(..))
    }
}

/// Whether a font is on its way for one of the rows around `at` that fill a view of the size `view`.
fn lacks_fonts<K>(rows: &(impl RichRows<K> + ?Sized), at: usize, view: (f32, f32), measure: &mut FontsMeasure) -> bool {
    let mut is_open = |rest: &mut f32, at: usize| {
        let plan = rows.plan(at);
        if weight(&plan.blocks, HEAVY) >= HEAVY {
            *rest = 0.0;
            return false;
        }
        let placed = plan.extent(view.0, measure, &mut PlanMemo::default());
        *rest -= placed.extent;
        placed.reliance == Reliance::Open
    };
    let (mut above, mut below) = (view.1, view.1);
    let is_open = (0..at).rev().take(OPENS_WITH).any(|at| above > 0.0 && is_open(&mut above, at))
        || (at..rows.len()).take(OPENS_WITH).any(|at| below > 0.0 && is_open(&mut below, at));
    is_open && measure.is_loading()
}

impl<K: Clone + Eq + Hash + Send + Sync + 'static> Default for RichListState<K> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K: Clone + Eq + Hash + Send + Sync + 'static> RichListState<K> {
    /// A list that shows its first rows.
    pub fn new() -> Self {
        // The view's height comes with the first pass.
        Self::of(ListWindow::new(0.0, Overscan::new(OVERSCAN, OVERSCAN)))
    }

    /// A list that shows its last rows, and new ones as they come until the person scrolls up: a conversation.
    pub fn at_end() -> Self {
        Self::of(ListWindow::new(0.0, Overscan::new(OVERSCAN, OVERSCAN)).end_anchored())
    }

    /// The rows of `list`, for the settings of [`ListWindow`] that the other two do not have. The list may be empty.
    pub fn of(list: ListWindow<K>) -> Self {
        RichListState { window: RowWindow::new(list), rest: Rest::new() }
    }

    /// Finds heights in `store` that were measured before, also by another list or in an earlier run of the app.
    #[must_use]
    pub fn store(mut self, store: ExtentStore) -> Self {
        self.window = self.window.shared_memory(store.cache().clone());
        self.rest.store = Some(store);
        self
    }

    /// Shows the row of `key` at `align` when the list is shown next. Nothing moves if there is no such row then.
    pub fn reveal(&mut self, key: K, align: RevealAlign) {
        self.rest.open_at(Some(key.clone()));
        self.rest.reveal = Some((key, align));
    }

    /// Goes to the last row and stays there while rows are added.
    pub fn follow_end(&mut self) {
        self.rest.reveal = None;
        self.rest.open_at(None);
        self.window.list_mut().follow_end();
    }

    /// Whether the list stays at its last row while rows are added.
    pub fn follows_end(&self) -> bool {
        self.window.list().follows_end()
    }

    /// Whether the last row is in view: where it is not, an app shows a way back to it.
    pub fn is_at_end(&self) -> bool {
        self.window.list().at_end()
    }

    /// Where the list is, by a row and not in points, to be saved and [`restore`](Self::restore)d; `None` before rows were
    /// shown.
    pub fn position(&self) -> Option<SavedPosition<K>> {
        self.window.list().position()
    }

    /// Shows the list where it was at `position`, also before it was ever shown. Nothing moves if the row is gone.
    pub fn restore(&mut self, position: &SavedPosition<K>) {
        self.rest.reveal = None;
        self.rest.open_at((!position.following).then(|| position.key.clone()));
        self.window.restore(position);
    }

    /// Whether what is in view waits for rows to be measured, and placeholders stand there.
    pub fn is_waiting(&self) -> bool {
        self.window.is_busy()
    }

    /// Whether some row, wherever it is, has no exact height yet.
    pub fn is_measuring(&self) -> bool {
        self.rest.worker.is_measuring() || matches!(self.rest.opening, Opening::Since(..))
    }

    /// The list of the rows with their places.
    pub fn list(&self) -> &ListWindow<K> {
        self.window.list()
    }

    /// The list of the rows. The state finds rows that were added, removed and changed in one place by itself with a few
    /// looks. Where rows changed in several places between two passes it goes through the keys of all of them, unless the list
    /// is told of the changes ([`ListWindow::splice`], [`ListWindow::rekey`]).
    pub fn list_mut(&mut self) -> &mut ListWindow<K> {
        self.window.list_mut()
    }
}

/// The rows of the app as the collection asks for them.
struct Source<'s, K, S: ?Sized> {
    rows: &'s S,
    measure: RefCell<FontsMeasure>,
    placed: RefCell<&'s mut HashMap<K, Placed>>,
    pass: u64,
    /// What the rows are laid out by.
    key: Cell<Option<ExtentKey>>,
    /// Bubbles stand for all rows.
    is_opening: bool,
}

impl<K: Clone + Eq + Hash, S: RichRows<K> + ?Sized> Source<'_, K, S> {
    /// The places of the blocks of row `at`, laid out now if they are not at hand.
    fn placed(&self, row: &K, at: usize, plan: &RowPlan, width: f32) -> Arc<PlanExtent> {
        let content = Some(self.rows.content(at));
        let key = self.key.get();
        if let Some(found) = self.placed.borrow_mut().get_mut(row).filter(|found| found.content == content && Some(found.key) == key) {
            found.used = self.pass;
            return Arc::clone(&found.extent);
        }
        // The rect of a row is not always as wide to the last bit as what it was measured in.
        let extent = Arc::new(plan.extent(key.map_or(width, |key| key.width()), &mut *self.measure.borrow_mut(), &mut PlanMemo::default()));
        if let Some(key) = key {
            self.keep(row.clone(), content, key, Arc::clone(&extent));
        }
        extent
    }

    fn keep(&self, row: K, content: Option<ContentHash>, key: ExtentKey, extent: Arc<PlanExtent>) {
        self.placed.borrow_mut().insert(row, Placed { content, key, extent, used: self.pass });
    }
}

impl<K, S: RichRows<K> + ?Sized> DisplayOrder<K> for Source<'_, K, S> {
    fn len(&self) -> usize {
        self.rows.len()
    }

    fn key(&self, at: usize) -> K {
        self.rows.key(at)
    }

    fn index_of(&self, key: &K) -> Option<usize>
    where
        K: PartialEq,
    {
        self.rows.index_of(key)
    }

    fn is_section(&self, at: usize) -> bool {
        self.rows.is_section(at)
    }

    fn section_stop(&self, at: usize) -> bool {
        self.rows.section_stop(at)
    }

    fn selectable_section(&self, at: usize) -> bool {
        self.rows.selectable_section(at)
    }

    fn section_stops_before(&self, at: usize) -> usize {
        self.rows.section_stops_before(at)
    }

    fn enabled(&self, at: usize) -> bool {
        self.rows.enabled(at)
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        self.rows.text(at)
    }

    fn revision(&self) -> Option<u64> {
        self.rows.revision()
    }
}

impl<K: Clone + Eq + Hash, S: RichRows<K> + ?Sized> ItemSource<K> for Source<'_, K, S> {
    fn extent(&self, at: usize, key: &ExtentKey) -> RowExtent {
        self.key.set(Some(*key));
        RowExtent::Pending { guess: self.rows.guess(at, key.width()) }
    }

    fn content(&self, at: usize) -> Option<ContentHash> {
        // Also a row whose height is remembered shows with its fonts only.
        (!self.is_opening).then(|| self.rows.content(at))
    }

    fn is_slow(&self, at: usize) -> bool {
        self.is_opening || weight(&self.rows.plan(at).blocks, HEAVY) >= HEAVY
    }

    fn measure_extent(&self, at: usize, key: &ExtentKey) -> Option<MeasuredExtent> {
        let extent = Arc::new(self.rows.plan(at).extent(key.width(), &mut *self.measure.borrow_mut(), &mut PlanMemo::default()));
        let measured = MeasuredExtent::new(extent.extent, extent.reliance);
        self.keep(self.rows.key(at), Some(self.rows.content(at)), *key, extent);
        Some(measured)
    }
}

/// The bytes of the texts of `blocks`, counted up to `most`.
fn weight(blocks: &[PlanBlock], most: usize) -> usize {
    let mut waiting: Vec<&[PlanBlock]> = vec![blocks];
    let mut bytes = 0;
    while let Some(blocks) = waiting.pop() {
        for block in blocks {
            match block {
                PlanBlock::Text(text) => bytes += text.spans.iter().map(|span| span.text.len()).sum::<usize>(),
                PlanBlock::Card { blocks, .. } | PlanBlock::Clamp { blocks, .. } => waiting.push(blocks),
                _ => {}
            }
            if bytes >= most {
                return bytes;
            }
        }
    }
    bytes
}

/// The style of a rich list. The look of a row is that of [`PlanRow`].
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct RichListStyle {
    /// Padding around the rows and the least size. The gap has no effect: a gap between rows is a
    /// [`PlanBlock::Gap`] of theirs.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// A surface under the whole list: a frame round it, a fill.
    #[style(surface)]
    pub surface: Option<SurfaceLook>,
}

/// A list of very many rows whose heights differ, each of which shows a [`RowPlan`]: a conversation of a hundred thousand
/// messages scrolls as one of ten.
///
/// Show it with [`show_rows`](Self::show_rows). Only the rows near the view are built, and none is shown before its height is
/// known: nothing on screen moves when a row is measured, when a font comes or when the window gets another width. The few rows
/// that come into view are measured in the pass; the rest, those near the view first, by the jobs of the app
/// ([`WorkerMeasure`]). Bubbles with a wave of light stand for rows that take longer, and for all rows in the few passes in
/// which a list that opens waits for a font of the rows it opens at.
///
/// The app keeps a [`RichListState`] for each list, and gives it an [`ExtentStore`] where the heights shall outlive the app.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(collection, probe(RichList<'static, usize>))]
pub struct RichList<'a, K: Clone + Eq + Hash + Send + Sync + 'static> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    #[collection]
    items: CollectionProps,
    /// The selection the caller owns.
    #[prop]
    selection: Option<Bind<'a, Selection<K>>>,
    window: &'a mut RowWindow<K>,
    rest: Option<&'a mut Rest<K>>,
}

impl<'a, K: Clone + Eq + Hash + Send + Sync + 'static> RichList<'a, K> {
    /// The list named `label` whose place and heights are in `state`.
    pub fn new(label: impl Into<Label>, state: &'a mut RichListState<K>) -> Self {
        RichList {
            common: Common::new(),
            props: ContainerProps::new().sizing(Sizing::Fill),
            items: CollectionProps::new(),
            selection: None,
            window: &mut state.window,
            rest: Some(&mut state.rest),
        }
        .label(label)
    }

    /// Shows `rows`. `dress` gives each row on screen its looks and fills its slots ([`PlanRow`]).
    pub fn show_rows<'r, S: RichRows<K>>(
        self,
        ui: &mut Ui,
        rows: &S,
        mut dress: impl FnMut(&K, PlanRow<'r>) -> PlanRow<'r> + 'r,
    ) -> CollectionResponse<K, PlanRowEvent> {
        let RichList { common, props, items, selection, window, rest } = self;
        let mut spare = Rest::new();
        let rest = rest.unwrap_or(&mut spare);
        rest.pass += 1;
        let pass = rest.pass;
        for PlacedRow { key, content, extent_key, extent, .. } in rest.worker.collect(window) {
            rest.placed.insert(key, Placed { content, key: extent_key, extent, used: pass });
        }
        let is_measured = !rest.worker.is_measuring();
        // The rows in view do not wait for the heights of earlier runs, but the worker does.
        let waits = rest.store.as_ref().is_some_and(|store| store.tend(ui, is_measured));
        let mut measure = FontsMeasure::of(ui);
        let is_opening = rest.waits_for_fonts(ui, rows, window.list().follows_end(), &mut measure);

        let source = Source {
            rows,
            measure: RefCell::new(measure),
            placed: RefCell::new(&mut rest.placed),
            pass,
            key: Cell::new(window.extent_key()),
            is_opening,
        };
        if let Some((key, align)) = rest.reveal.take()
            && let Some(at) = window.find(&source, &key).or_else(|| rows.index_of(&key))
        {
            window.reveal_row(&source, at, align);
        }
        let list = RichList { common, props, items, selection, window: &mut *window, rest: None };
        let out = list.show_items(ui, &source, &mut |key, cx| {
            let plan = source.rows.plan(cx.at);
            let placed = source.placed(key, cx.at, &plan, cx.rect.width());
            dress(key, PlanRow::new(plan).placed(placed))
        });
        if !waits && !is_opening {
            rest.worker.hand_out(ui, window, &source, &mut source.measure.borrow_mut(), &|at| rows.recipe(at));
        }
        drop(source);
        if rest.placed.len() > PLACED {
            rest.placed.retain(|_, placed| placed.used + 2 > pass);
        }
        out
    }
}

impl<K: Clone + Eq + Hash + Send + Sync + 'static> Component for RichList<'_, K> {
    const ROLE: Role = Role::LIST;
    const PARTS: bool = false;
    type Style = RichListStyle;
    type Output = CollectionResponse<K, PlanRowEvent>;

    fn style(cx: &StyleCx<'_>, _: RichListStyleKey<K>) -> RichListStyle {
        RichListStyle { metrics: Metrics::default(), focus: cx.focus_look(), surface: None }
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> Self::Output {
        cx.collection_response()
    }
}

impl<K: Clone + Eq + Hash + Send + Sync + 'static> Collection for RichList<'_, K> {
    type Key = K;
    type ItemLayout = ExtentLayout;
    type Selection = Selection<K>;
    type Item<'r> = PlanRow<'r>;
    type ItemEvent = PlanRowEvent;

    fn items(&self) -> &CollectionProps {
        &self.items
    }

    fn selection(&mut self) -> Option<BindMut<'_, Selection<K>>> {
        self.selection.as_mut().map(Bind::reborrow)
    }

    fn item_layout(&self, _: &dyn ItemSource<K>, width: f32, _: &StyleCx<'_>) -> ExtentLayout {
        ExtentLayout::new(ExtentIndex::default(), width)
    }

    fn window(&mut self) -> Option<&mut RowWindow<K>> {
        Some(&mut *self.window)
    }
}
