//! `RichList`: very many rows of text, cards and pictures, each as high as its [`RowPlan`] says: a conversation, a log.

use super::{CardKind, CardPaint, ListWords, PlanRow, PlanRowEvent};
use crate::contract::{
    Bind, BindMut, Collection, CollectionProps, CollectionResponse, Common, Component, ContainerProps, Cx, ItemCx, Props as _, Role,
    ShowCollection as _, Sizing,
};
use crate::primitives::{ExtentStore, FontsMeasure, PlacedRow, PlanRecipe, WorkerMeasure};
use crate::runtime::env::{Env, Label};
use crate::runtime::{focus, frame, measure};
use crate::style::{ComponentStyle, FocusLook, StyleCx, SurfaceLook};
use craft_behavior::{
    AwaitedFaces, ContentHash, DisplayOrder, ExtentIndex, ExtentKey, ExtentLayout, FlowItem, Insets, ItemSource, ListWindow, MeasuredExtent, Metrics,
    Overscan, PlanBlock, PlanExtent, PlanMemo, RevealAlign, RowExtent, RowPlan, RowWindow, SavedPosition, Selection, TextSpec,
};
use egui::Ui;
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;

/// The rows built above and below the view, in points: two turns of a wheel, so that scrolling waits for nothing.
const OVERSCAN: f64 = 600.0;
/// The bytes of text from which a row that is not on screen yet is left to the worker, with a placeholder meanwhile: laying
/// so much out takes longer than a frame has.
const HEAVY: usize = 64 * 1024;
/// The rows whose places are kept from pass to pass.
const PLACED: usize = 1024;
/// The seconds in which a new row has to come into view to fade in: longer than it may wait for its fonts.
const NEW: f64 = 2.0;
/// The most rows that fade in at a time: more than any view shows.
const MOST_NEW: usize = 256;
/// The room around the words in place of a row that cannot be shown, and under it.
const BROKEN_INSET: f32 = 8.0;

/// The rows of a [`RichList`]: what each of them shows, as a plan.
///
/// A list of a million rows asks this of a few dozen in a pass, so every method must answer at once, whatever `at` is.
pub trait RichRows<K>: DisplayOrder<K> {
    /// What row `at` shows. It is asked of the rows on screen in every pass, so keep the plans.
    ///
    /// Where it panics, or the plan does when it is laid out, a line that says so stands in place of the row
    /// ([`RichListState::take_broken`]). No other method may panic.
    fn plan(&self, at: usize) -> Arc<RowPlan>;

    /// The [`content_hash`](RowPlan::content_hash) of the plan of row `at`. Hashing goes through the whole text, and this is
    /// asked of the rows near the view in every pass, and of each other row as it is measured: hash a plan when it is made,
    /// and keep the hash with the row.
    fn content(&self, at: usize) -> ContentHash;

    /// Where the row of `key` is, `None` if there is none. The list asks here and not
    /// [`index_of`](DisplayOrder::index_of), which goes through all rows unless the app wrote another one: keep a map.
    fn position(&self, key: &K) -> Option<usize>;

    /// The plan of row `at` for a worker, which can also make it: for a plan that takes long to make, as from markup.
    fn recipe(&self, at: usize) -> PlanRecipe {
        PlanRecipe::Ready(self.plan(at))
    }

    /// How high row `at` is thought to be at `width` until it is measured, without looking at much of it: the scroll bar
    /// shows the length of the list from that at first.
    fn guess(&self, _at: usize, _width: f32) -> f32 {
        72.0
    }

    /// Whether row `at` is being written, or goes on by itself: an answer until its last word, also while it pauses, a line that
    /// says what runs, a tool that works. A list that follows its end goes on with what changes in such a row and comes beside
    /// it, wherever the person presses meanwhile. What a press on it does change, as "Show more" in an answer, the app marks as
    /// the person's with [`RichListState::hold`], before the change. Say `Some` for all rows, `Some(false)` for those that are
    /// done: a conversation should. `None`, the default, has the list guess, and take a pause of two seconds for the end of an
    /// answer.
    fn is_live(&self, _at: usize) -> Option<bool> {
        None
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

/// A row that fades in.
#[derive(Clone, Copy, Default)]
struct Appearing {
    /// When the list was first shown since the app said so.
    since: Option<f64>,
    /// The pass it was shown in last.
    shown: Option<u64>,
}

/// A row as it was painted last, for when it is written again and its new text waits for a font.
struct PaintedRow {
    content: ContentHash,
    plan: Arc<RowPlan>,
    extent: Arc<PlanExtent>,
    pass: u64,
}

/// The characters of a row that may have no font yet, which are looked up in every pass while it waits.
struct Letters {
    content: ContentHash,
    chars: Vec<char>,
    /// The pass they were looked up in last.
    pass: u64,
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
    /// The rows that the last pass built.
    painted: HashMap<K, PaintedRow>,
    /// What the rows that wait for fonts are written with.
    letters: HashMap<K, Letters>,
    store: Option<ExtentStore>,
    /// The row to show when the rows are at hand.
    reveal: Option<(K, RevealAlign)>,
    /// The row that gets the focus once it shows.
    focus: Option<K>,
    /// The rows that fade in.
    appear: HashMap<K, Appearing>,
    broken: Broken<K>,
    pass: u64,
}

impl<K: Clone + Eq + Hash + Send + Sync + 'static> Rest<K> {
    fn new() -> Self {
        Rest {
            worker: WorkerMeasure::new(),
            placed: HashMap::new(),
            painted: HashMap::new(),
            letters: HashMap::new(),
            store: None,
            reveal: None,
            focus: None,
            appear: HashMap::new(),
            broken: Broken::default(),
            pass: 0,
        }
    }
}

/// The rows whose plans panicked.
struct Broken<K> {
    /// Each with what it showed: once it shows something else it is tried again.
    rows: HashMap<K, ContentHash>,
    /// Those the app was not told of.
    new: Vec<K>,
}

impl<K> Default for Broken<K> {
    fn default() -> Self {
        Broken { rows: HashMap::new(), new: Vec::new() }
    }
}

impl<K: Clone + Eq + Hash> Broken<K> {
    fn has(&self, key: &K, content: ContentHash) -> bool {
        self.rows.get(key) == Some(&content)
    }

    fn add(&mut self, key: K, content: ContentHash) {
        if self.rows.insert(key.clone(), content) != Some(content) {
            log::error!("a row of a rich list cannot be shown: its plan panicked");
            self.new.push(key);
        }
    }
}

/// What `made` gives, or `None` if it panics. What it works on is not used after that, but for what may be left half done.
fn unless_it_panics<R>(made: impl FnOnce() -> R) -> Option<R> {
    std::panic::catch_unwind(AssertUnwindSafe(made)).ok()
}

impl<K: Clone + Eq + Hash + Send + Sync + 'static> Default for RichListState<K> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K: Clone + Eq + Hash + Send + Sync + 'static> RichListState<K> {
    /// A list that starts at its first row. It stays there until the person scrolls away: rows that are put before the first
    /// one show, and push the others down. From then on what is in view stays where it is, wherever rows come.
    ///
    /// So this is for lists that are read from their start, as a feed or a log with the newest entry first. A conversation
    /// that loads older messages before the first one is [`at_end`](Self::at_end), also where it opens elsewhere
    /// ([`reveal`](Self::reveal), [`restore`](Self::restore)).
    pub fn new() -> Self {
        // The view's height comes with the first pass.
        Self::of(ListWindow::new(0.0, Overscan::new(OVERSCAN, OVERSCAN)))
    }

    /// A list that shows its last rows, and new ones as they come until the person scrolls up or opens a row: presses in it, so
    /// that it changes or rows come directly after it within a second. It does so again once the person scrolls toward the end
    /// and comes to it or is at it. A row that is being written goes on and others come after the last one, whatever the
    /// person presses: a conversation ([`RowWindow::act_on`]). Rows that are put before the first one move nothing in view.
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
        self.rest.focus = None;
        self.rest.reveal = Some((key, align));
    }

    /// [`reveal`](Self::reveal)s the row of `key` and gives it the keyboard focus as soon as it shows, so assistive technology
    /// says its name and the arrow keys go on from there: for a jump to a hit of a search or to an entry of an outline. The
    /// list has to be one whose rows the keyboard can reach. Nothing happens if there is no such row then.
    pub fn reveal_and_focus(&mut self, key: K, align: RevealAlign) {
        self.reveal(key.clone(), align);
        self.rest.focus = Some(key);
    }

    /// Keeps the top of the row of `key` where it is on screen while the person opens or closes it, or a group of rows after it
    /// ([`ListWindow::hold`]); false if there is no such row. The list does this by itself for the row that is pressed, or has
    /// the focus while a key is pressed, also where a control in it is, if it changes or rows come directly after it within
    /// a second ([`RowWindow::act_on`]), the last row ("Show more" on the newest message) too. So this is for a change that
    /// comes from elsewhere, as from a menu or a command, and for rows that come later, as from a server. It is also how the app
    /// says that a change is the person's in a row that is [live](RichRows::is_live), or directly beside one, which is otherwise
    /// taken to come by itself: as the press on "Show more" in an answer arrives, or on the header of a group right before it,
    /// call this and then change the rows. What was pressed then stays in place, while the answer goes on too. Call it before the
    /// change.
    ///
    /// A list that follows its end stops that with it, if the row is in view, until the person scrolls to the end, closes what was
    /// opened so that nothing is left below the view, or the app calls [`follow_end`](Self::follow_end).
    pub fn hold(&mut self, key: &K) -> bool {
        self.window.list_mut().hold(key)
    }

    /// Lets the row of `key` fade in when it is next shown: one that the app is adding. It has its place and its whole height
    /// from the start, and so do the rows around it. Where motion is turned off it is there at once, and so is one that does not
    /// come into view within two seconds of the list being shown.
    pub fn fade_in(&mut self, key: K) {
        if self.rest.appear.len() < MOST_NEW {
            self.rest.appear.insert(key, Appearing::default());
        }
    }

    /// Goes to the last row and stays there while rows are added.
    pub fn follow_end(&mut self) {
        (self.rest.reveal, self.rest.focus) = (None, None);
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

    /// Where the list is, by a row and not in points, to be [`restore`](Self::restore)d later, or saved to disk for the next run
    /// of the app: it serializes where the key does ([`SavedPosition`]). `None` before rows were shown.
    pub fn position(&self) -> Option<SavedPosition<K>> {
        self.window.list().position()
    }

    /// Shows the list where it was at `position`, also before it was ever shown. Nothing moves if the row is gone.
    pub fn restore(&mut self, position: &SavedPosition<K>) {
        (self.rest.reveal, self.rest.focus) = (None, None);
        self.window.restore(position);
    }

    /// Whether what is in view waits for rows to be measured, and placeholders stand there.
    pub fn is_waiting(&self) -> bool {
        self.window.is_busy()
    }

    /// Whether the row of `key` is on screen as it was before it was written again, as its new text waits for a font.
    pub fn shows_earlier(&self, key: &K) -> bool {
        self.window.shows_earlier(key)
    }

    /// Whether some row, wherever it is, has no exact height yet.
    pub fn is_measuring(&self) -> bool {
        self.rest.worker.is_measuring() || self.window.is_busy()
    }

    /// The rows that cannot be shown, as their plans panicked when they were made or laid out, but for those that an earlier
    /// call gave. In place of each stands a line that says so, until the row has another [`content`](RichRows::content).
    pub fn take_broken(&mut self) -> Vec<K> {
        std::mem::take(&mut self.rest.broken.new)
    }

    /// The list of the rows with their places.
    pub fn list(&self) -> &ListWindow<K> {
        self.window.list()
    }

    /// The list of the rows. The state finds by itself which rows were added, removed and changed, with a few looks however
    /// long the list is ([`RowWindow`]). An app that knows what changed can tell the list instead
    /// ([`ListWindow::splice`], [`ListWindow::rekey`]): then no height that is known is looked up again.
    pub fn list_mut(&mut self) -> &mut ListWindow<K> {
        self.window.list_mut()
    }
}

/// The rows of the app as the collection asks for them.
struct Source<'s, K, S: ?Sized> {
    rows: &'s S,
    measure: RefCell<FontsMeasure>,
    placed: RefCell<&'s mut HashMap<K, Placed>>,
    painted: RefCell<&'s mut HashMap<K, PaintedRow>>,
    letters: RefCell<&'s mut HashMap<K, Letters>>,
    pass: u64,
    broken: RefCell<&'s mut Broken<K>>,
    /// What stands in place of a row that panics.
    stand_in: (Arc<RowPlan>, ContentHash),
}

impl<K: Clone + Eq + Hash, S: RichRows<K> + ?Sized> Source<'_, K, S> {
    fn is_broken(&self, at: usize) -> bool {
        let broken = self.broken.borrow();
        !broken.rows.is_empty() && broken.has(&self.rows.key(at), self.rows.content(at))
    }

    /// What `made` gives, or `None` where row `at` panics in it: from then on another one stands there.
    fn guarded<R>(&self, at: usize, made: impl FnOnce() -> R) -> Option<R> {
        let made = unless_it_panics(made);
        if made.is_none() {
            self.broken.borrow_mut().add(self.rows.key(at), self.rows.content(at));
        }
        made
    }

    /// What row `at` shows, also where its own plan panics.
    fn plan(&self, at: usize) -> Arc<RowPlan> {
        let own = if self.is_broken(at) { None } else { self.guarded(at, || self.rows.plan(at)) };
        own.unwrap_or_else(|| Arc::clone(&self.stand_in.0))
    }

    /// What stands for what row `at` shows.
    fn shows(&self, at: usize) -> ContentHash {
        if self.is_broken(at) { self.stand_in.1 } else { self.rows.content(at) }
    }

    /// The places of the blocks of row `at`, `width` wide.
    fn lay_out(&self, at: usize, width: f32) -> Arc<PlanExtent> {
        let extent = |plan: &RowPlan| Arc::new(plan.extent(width, &mut *self.measure.borrow_mut(), &mut PlanMemo::default()));
        let plan = self.plan(at);
        if self.is_broken(at) {
            return extent(&plan);
        }
        self.guarded(at, || extent(&plan)).unwrap_or_else(|| extent(&self.stand_in.0))
    }

    /// The places of the blocks of row `at`, laid out by `key`, now if they are not at hand.
    fn placed(&self, row: &K, at: usize, key: Option<ExtentKey>, width: f32) -> Arc<PlanExtent> {
        let content = Some(self.shows(at));
        if let Some(found) = self.placed.borrow_mut().get_mut(row).filter(|found| found.content == content && Some(found.key) == key) {
            found.used = self.pass;
            return Arc::clone(&found.extent);
        }
        // The rect of a row is not always as wide to the last bit as what it was measured in.
        let extent = self.lay_out(at, key.map_or(width, |key| key.width()));
        if let Some(key) = key {
            self.keep(row.clone(), Some(self.shows(at)), key, Arc::clone(&extent));
        }
        extent
    }

    /// What to paint of the row `row`, with the places of its blocks: what it shows, or what was painted last of it where that
    /// stays until a font is there.
    fn to_paint(&self, row: &K, cx: &ItemCx<'_, '_, K>) -> (Arc<RowPlan>, Arc<PlanExtent>) {
        if cx.shows_earlier
            && let Some(painted) = self.painted.borrow_mut().get_mut(row)
        {
            painted.pass = self.pass;
            return (Arc::clone(&painted.plan), Arc::clone(&painted.extent));
        }
        let (plan, extent) = (self.plan(cx.at), self.placed(row, cx.at, cx.extent_key, cx.rect.width()));
        let painted = PaintedRow { content: self.shows(cx.at), plan: Arc::clone(&plan), extent: Arc::clone(&extent), pass: self.pass };
        self.painted.borrow_mut().insert(row.clone(), painted);
        (plan, extent)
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
        self.rows.position(key)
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
        RowExtent::Pending { guess: self.rows.guess(at, key.width()) }
    }

    fn content(&self, at: usize) -> Option<ContentHash> {
        Some(self.shows(at))
    }

    fn has_painted(&self, at: usize, stamp: u64) -> bool {
        self.painted.borrow().get(&self.rows.key(at)).is_some_and(|painted| painted.content.stamp() == stamp)
    }

    fn awaited_faces(&self, at: usize) -> AwaitedFaces {
        let (key, content, mut kept) = (self.rows.key(at), self.shows(at), self.letters.borrow_mut());
        if kept.get(&key).is_none_or(|letters| letters.content != content) {
            kept.insert(key.clone(), Letters { content, chars: letters(&self.plan(at)), pass: 0 });
        }
        let Some(letters) = kept.get_mut(&key) else { return AwaitedFaces::default() };
        letters.pass = self.pass;
        self.measure.borrow().awaited_faces(letters.chars.iter().copied())
    }

    fn is_slow(&self, at: usize) -> bool {
        weight(&self.plan(at).blocks, HEAVY) >= HEAVY
    }

    fn is_live(&self, at: usize) -> Option<bool> {
        self.rows.is_live(at)
    }

    fn measure_extent(&self, at: usize, key: &ExtentKey) -> Option<MeasuredExtent> {
        let extent = self.lay_out(at, key.width());
        let measured = MeasuredExtent::new(extent.extent, extent.reliance);
        self.keep(self.rows.key(at), Some(self.shows(at)), *key, extent);
        Some(measured)
    }
}

/// The row that says `text` in place of one that cannot be shown, with its content.
fn stand_in(text: &str) -> (Arc<RowPlan>, ContentHash) {
    let blocks = vec![PlanBlock::Text(TextSpec::new(text))];
    let card = PlanBlock::Card { inset: Insets::uniform(BROKEN_INSET), max_width: None, paint: 0, blocks: blocks.into() };
    let plan = RowPlan::new(vec![card, PlanBlock::Gap(BROKEN_INSET)]);
    let content = plan.content_hash();
    (Arc::new(plan), content)
}

/// The bytes of the texts of `blocks`, counted up to `most`.
fn weight(blocks: &[PlanBlock], most: usize) -> usize {
    let mut bytes = 0;
    for text in texts(blocks) {
        bytes += text.spans.iter().map(|span| span.text.len()).sum::<usize>();
        if bytes >= most {
            return bytes;
        }
    }
    bytes
}

/// The texts of `blocks`, in any order.
fn texts(blocks: &[PlanBlock]) -> impl Iterator<Item = &TextSpec> {
    let mut waiting: Vec<&[PlanBlock]> = vec![blocks];
    std::iter::from_fn(move || {
        let (block, rest) = loop {
            if let Some(found) = waiting.pop()?.split_first() {
                break found;
            }
        };
        waiting.push(rest);
        let (own, labels): (_, &[FlowItem]) = match block {
            PlanBlock::Text(text) | PlanBlock::Code { text, .. } => (Some(text), &[]),
            PlanBlock::Flow { items, .. } => (None, items),
            PlanBlock::Card { blocks, .. } | PlanBlock::Lead { blocks, .. } | PlanBlock::Clamp { blocks, .. } => {
                waiting.push(blocks);
                (None, &[])
            }
            _ => (None, &[]),
        };
        Some(own.into_iter().chain(labels.iter().filter_map(|item| item.label.as_ref())))
    })
    .flatten()
}

/// The characters of the texts of `plan` that an app's own fonts can lack.
fn letters(plan: &RowPlan) -> Vec<char> {
    let texts = texts(&plan.blocks).flat_map(|text| &text.spans).filter(|span| !span.text.is_ascii());
    let letters: HashSet<char> = texts.flat_map(|span| span.text.chars()).filter(|c| !c.is_ascii()).collect();
    letters.into_iter().collect()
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
/// known. The few rows that come into view are measured in the pass; the rest, those near the view first, by the jobs of the
/// app ([`WorkerMeasure`]). Bubbles with a wave of light stand for rows that take longer.
///
/// # What moves
///
/// Nothing in view moves when a row is measured, or when rows change outside of the view. A row in view grows or shrinks only
/// when what it shows changes; where the list gets another width all are laid out anew, around the first one in view.
///
/// Fonts that are read when a text needs them ([`OnDemandFaces`](crate::fonts::OnDemandFaces)) are waited for by the rows that
/// need them, each for up to a second: one that is scrolled to is a bubble until they are there, and a new message at the end
/// comes that much later, while all others go on. What a row that the person opens shows anew has its room at once, with a
/// bubble in it until then. A font that was waited for in vain is not waited for again until it is there. A font that comes later changes no row that is in view. Such a row keeps the look it has, with
/// other fonts or boxes for the characters that had none, until it is out of view; its height in [`RichListState::list`] is
/// that of this look, and not the one its plan has with the fonts of now. [`RowWindow`] has the rules in full.
///
/// The app keeps a [`RichListState`] for each list, and gives it an [`ExtentStore`] where the heights shall outlive the app.
///
/// # Dialogs over it
///
/// The wheel and fingers scroll the list under a raw `egui::Modal`, which this library does not know of. Its own modal
/// overlays ([`Overlay::modal`](crate::contract::Overlay::modal)) keep them from it.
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
    /// The row that becomes the current one in this pass.
    lead: Option<K>,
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
            lead: None,
        }
        .label(label)
    }

    /// Shows `rows`. `dress` gives each row on screen its looks and fills its slots ([`PlanRow`]).
    ///
    /// A row that is written again in a script whose font has to be read first shows its plan of before until that is there, for
    /// a second at most. `dress` is called for it as ever, so a slot, a mark or a tip can be one of the earlier plan.
    pub fn show_rows<'r, S: RichRows<K>>(
        self,
        ui: &mut Ui,
        rows: &S,
        mut dress: impl FnMut(&K, PlanRow<'r>) -> PlanRow<'r> + 'r,
    ) -> CollectionResponse<K, PlanRowEvent> {
        let RichList { common, props, items, selection, window, rest, .. } = self;
        let mut spare = Rest::new();
        let rest = rest.unwrap_or(&mut spare);
        rest.pass += 1;
        let pass = rest.pass;
        for PlacedRow { key, content, extent_key, extent, .. } in rest.worker.collect(window) {
            rest.placed.insert(key, Placed { content, key: extent_key, extent, used: pass });
        }
        for row in rest.worker.take_broken() {
            window.list_mut().mark_pending([&row.key]);
            if let Some(content) = row.content {
                rest.broken.add(row.key, content);
            }
        }
        let is_measured = !rest.worker.is_measuring();
        // The rows in view do not wait for the heights of earlier runs, but the worker does.
        let waits = rest.store.as_ref().is_some_and(|store| store.tend(ui, is_measured));
        let source = Source {
            rows,
            measure: RefCell::new(FontsMeasure::of(ui)),
            placed: RefCell::new(&mut rest.placed),
            painted: RefCell::new(&mut rest.painted),
            letters: RefCell::new(&mut rest.letters),
            pass,
            broken: RefCell::new(&mut rest.broken),
            stand_in: stand_in(Env::of(ui).words::<ListWords>().broken_row.as_str()),
        };
        let mut is_revealing = false;
        if let Some((key, align)) = rest.reveal.take()
            && let Some(at) = window.find(&source, &key).or_else(|| rows.position(&key))
        {
            window.reveal_row(&source, at, align);
            is_revealing = true;
        }
        // The row is where it goes to only once the list was laid out with it.
        let lead = if is_revealing || window.is_busy() { None } else { rest.focus.take_if(|_| !measure::active(ui.ctx())) };
        let is_known = lead.as_ref().is_some_and(|key| window.find(&source, key).or_else(|| rows.position(key)).is_some());
        let list = RichList { common, props, items, selection, window: &mut *window, rest: None, lead };
        let appear = RefCell::new(&mut rest.appear);
        let out = list.show_items(ui, &source, &mut |key, cx| {
            let (plan, placed) = source.to_paint(key, cx);
            let row = PlanRow::new(plan).placed(placed);
            let appears = appear.borrow_mut().get_mut(key).map(|row| row.shown = Some(pass)).is_some();
            let row = if appears { row.appears(true) } else { row };
            if source.is_broken(cx.at) { row.cards(|_| CardPaint::new(CardKind::Outline)) } else { dress(key, row) }
        });
        // One that has left the view was there, and is when it comes back. One that comes late is new to nobody.
        let now = frame::clock(ui.ctx());
        rest.appear.retain(|_, row| row.shown.map_or(now - *row.since.get_or_insert(now) < NEW, |shown| shown == pass));
        if is_known {
            focus::request(ui.ctx(), focus::FocusTarget::Id(out.response.id));
        }
        if rest.focus.is_some() {
            frame::request_repaint(ui.ctx());
        }
        if !waits {
            let recipe = |at: usize| {
                let own = if source.is_broken(at) { None } else { source.guarded(at, || rows.recipe(at)) };
                own.unwrap_or_else(|| PlanRecipe::Ready(source.plan(at)))
            };
            // A measure of its own, as a row that panics is found out about by the source.
            let mut measure = FontsMeasure::of(ui);
            rest.worker.hand_out(ui, window, &source, &mut measure, &recipe);
        }
        drop(source);
        rest.painted.retain(|_, painted| painted.pass == pass);
        rest.letters.retain(|_, letters| letters.pass == pass);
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

    fn reveal(&self) -> Option<&K> {
        self.lead.as_ref()
    }

    fn window(&mut self) -> Option<&mut RowWindow<K>> {
        Some(&mut *self.window)
    }
}
