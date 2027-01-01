//! `Thumbnails`: the one thumbnail contract. The app supplies pixels at once or as a job, keyed by a key and a
//! revision (`ThumbSource`); the library uploads, stores, evicts, asks for a redraw and paints (`Thumbnails::paint`).

use super::limits::MAX_TEXTURE;
use super::loader::{LoadFailure, LoadedPicture, LoaderOptions, Priority, TextureLoader, keep_visible};
use super::store::{CachedTexture, Revision, TextureKey, TextureLedger, TextureState, TextureStoreOptions};
use super::words::TextureWords;
use crate::primitives::{Checker, ContentPainterCx, HAlign, IconSpec, Surface, TextRun, Wrap};
use crate::runtime::egui::{memory, pass, repaint, textures};
use crate::style::{Corners, DataColor, SurfaceKind, TypeRole, surface_style};
use craft_behavior::{IconId, PixelSize};
use craft_host::Jobs;
use craft_host::queue::{Cancel, QueueOptions};
use egui::emath::GuiRounding as _;
use egui::{Color32, ColorImage, Context, Rect, Vec2, pos2, vec2};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// What a thumbnail is asked at: the side in pixels, the screen's density and the part of the frame wanted.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct ThumbRequest {
    /// The longest side of the picture, in pixels: a multiple of 16 ([`for_cell`](Self::for_cell)), or the exact
    /// side of a picture shown texel for texel ([`exact`](Self::exact)).
    pub side: u32,
    /// Pixels per point of the screen it shows on.
    pub pixels_per_point: f32,
    /// The part of the frame to render, in fractions of the frame (0 to 1 on both axes), or the whole frame. `side`
    /// is then the longest side of that part: a page larger than the texture side on screen asks for the part in
    /// view and shows its detail. The region is part of the picture's revision, so each region has its own
    /// texture.
    pub region: Option<Rect>,
}

/// Requested sides are multiples of this many pixels.
const SIZE_STEP: u32 = 16;

/// Seconds of waiting after which a `Captioned` thumbnail says it is still rendering.
const STILL_RENDERING: f64 = 6.0;

impl ThumbRequest {
    /// The request for a cell `points` wide on a screen of `pixels_per_point`: the side in pixels rounded up to a
    /// multiple of 16, at least 16 and at most `MAX_TEXTURE`. 28 points at 2x is 64 pixels. Neighbouring cell sizes
    /// share one picture. [`Thumbnails::state`] lowers a side past its [`ThumbnailOptions::max_side`].
    pub fn for_cell(points: f32, pixels_per_point: f32) -> ThumbRequest {
        let pixels = points * pixels_per_point;
        let steps = if pixels.is_finite() { (pixels / SIZE_STEP as f32).ceil().max(1.0) as u32 } else { 1 };
        let side = steps.saturating_mul(SIZE_STEP).min(MAX_TEXTURE / SIZE_STEP * SIZE_STEP);
        ThumbRequest { side, pixels_per_point, region: None }
    }

    /// The request for a picture shown texel for texel, `points` long on its longer side on a screen of
    /// `pixels_per_point`: the side is that length in whole pixels, at least 1 and at most `MAX_TEXTURE`. A page view
    /// asks this way, since a [`for_cell`](Self::for_cell) side up to 15 pixels longer would be scaled down onto the
    /// page and blur its text; each pixel the length changes asks for a new picture.
    pub fn exact(points: f32, pixels_per_point: f32) -> ThumbRequest {
        let pixels = points * pixels_per_point;
        let side = if pixels.is_finite() { pixels.round().clamp(1.0, MAX_TEXTURE as f32) as u32 } else { 1 };
        ThumbRequest { side, pixels_per_point, region: None }
    }

    /// The request for the part `region` of the frame (fractions of the frame, 0 to 1).
    #[must_use]
    pub fn region(self, region: Rect) -> ThumbRequest {
        ThumbRequest { region: Some(region), ..self }
    }
}

/// The request's region as hashable bits.
pub(super) fn region_bits(region: Option<Rect>) -> Option<[u32; 4]> {
    region.map(|r| [r.min.x.to_bits(), r.min.y.to_bits(), r.max.x.to_bits(), r.max.y.to_bits()])
}

/// A background render: runs on a queue lane, checks the [`Cancel`] between steps, and returns the picture, the
/// answer that the key has none (`LoadedPicture::Blank`, state `Empty`), or the `LoadFailure` the tooltip words. It
/// owns what it reads (an `Arc` of the node, a path), never a borrow of the document.
pub type ThumbJob = Box<dyn FnOnce(&Cancel) -> Result<LoadedPicture, LoadFailure> + Send>;

/// What a [`ThumbSource`] renders for a key.
#[non_exhaustive]
pub enum ThumbRender {
    /// The picture, made now on the UI thread (a light layer, a fill colour).
    Ready(ColorImage),
    /// A job that makes it on a queue lane (a heavy node, a PDF page, a decoded file).
    Later(ThumbJob),
    /// No picture: state `Empty`, and the row paints its own tile (a group's folder, an adjustment's glyph).
    Blank,
}

/// The app's side of the contract: how a key's picture is versioned and made.
///
/// - `revision` is cheap: a stored fingerprint or pointer identity with a `Weak` guard, never a pixel walk. It covers
///   the pixels only, so a step that changes only the selection keeps it and every thumbnail stays. The request's
///   side is added by [`Thumbnails`]; the revision need not include it.
/// - `render` is called only when the revision has no picture yet, within the pass's render budget. The picture has
///   the frame's aspect, longest side at most `request.side`, with no letterbox bars ([`thumb_image`] builds one from
///   a sampler); [`Thumbnails::paint`] fits it to the cell.
/// - Pictures are display-space sRGBA, unmultiplied (`ColorImage::from_rgba_unmultiplied`); colour management is the
///   app's and happens before the picture is returned.
pub trait ThumbSource<K> {
    /// Leases the identity returned by `revision` for these same inputs while requests, results, cache entries
    /// or stand-ins reference it. A pointer identity can lease its allocations through `Weak` references without
    /// retaining the document. The default needs no lease.
    fn revision_guard(&self, key: &K, request: &ThumbRequest) -> Option<Arc<dyn std::any::Any + Send + Sync>> {
        let _ = (key, request);
        None
    }

    /// The version of `key`'s picture.
    fn revision(&self, key: &K, request: &ThumbRequest) -> Revision;
    /// Makes `key`'s picture, now or as a job.
    fn render(&self, key: &K, request: &ThumbRequest) -> ThumbRender;
}

/// A [`Thumbnails`]' settings, read when it is created.
#[derive(Clone)]
#[non_exhaustive]
pub struct ThumbnailOptions {
    /// The longest side any request is lowered to, rounded down to 16: 512; a page grid sets more.
    pub max_side: u32,
    /// Budgets of the texture store: `TextureStoreOptions::thumbnails`.
    pub store: TextureStoreOptions,
    /// Lanes of the queue for `Later` renders; see `LoaderOptions::lanes`.
    pub lanes: usize,
    /// Where the lanes run; see `LoaderOptions::jobs`.
    pub jobs: Option<Arc<dyn Jobs>>,
    /// Renders on the UI thread per pass: 16.
    pub renders_per_pass: usize,
    /// Where the store reports its held bytes and hears a request to evict; see `LoaderOptions::ledger`.
    pub ledger: Option<Arc<dyn TextureLedger>>,
}

impl ThumbnailOptions {
    /// Sides up to 512, thumbnail budgets, the machine's lanes, the host's jobs, 16 renders per pass.
    pub fn new() -> Self {
        Self {
            max_side: 512,
            store: TextureStoreOptions::thumbnails(),
            lanes: QueueOptions::default_lanes(),
            jobs: None,
            renders_per_pass: 16,
            ledger: None,
        }
    }

    /// Where the store reports its held bytes and hears a request to evict.
    #[must_use]
    pub fn ledger(mut self, ledger: Arc<dyn TextureLedger>) -> Self {
        self.ledger = Some(ledger);
        self
    }

    /// The longest side any request is lowered to.
    #[must_use]
    pub fn max_side(mut self, max_side: u32) -> Self {
        self.max_side = max_side;
        self
    }

    /// Budgets of the texture store.
    #[must_use]
    pub fn store(mut self, store: TextureStoreOptions) -> Self {
        self.store = store;
        self
    }

    /// Lanes of the queue for `Later` renders.
    #[must_use]
    pub fn lanes(mut self, lanes: usize) -> Self {
        self.lanes = lanes;
        self
    }

    /// Where the lanes run.
    #[must_use]
    pub fn jobs(mut self, jobs: Arc<dyn Jobs>) -> Self {
        self.jobs = Some(jobs);
        self
    }

    /// Renders on the UI thread per pass.
    #[must_use]
    pub fn renders_per_pass(mut self, renders: usize) -> Self {
        self.renders_per_pass = renders;
        self
    }
}

impl Default for ThumbnailOptions {
    fn default() -> Self {
        Self::new()
    }
}

/// How [`Thumbnails::paint`] fits a picture into its cell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ThumbFit {
    /// The whole picture, as large as fits, centred ([`fit_rect`]); the checkerboard is under the picture only, so
    /// the frame's empty sides stay the row's.
    #[default]
    Contain,
    /// The cell filled, the picture cut at its long sides around its centre (a square grid of photos).
    Cover,
    /// The whole picture stretched over the cell, aspect ignored: for a picture that must land exactly on
    /// another picture's mapping (a detail region on its base picture's transform, crop included), where
    /// contain's letterbox or cover's crop would shift it by a device pixel or so.
    Fill,
}

/// How to paint one thumbnail.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct ThumbPaint {
    /// How the picture fits its box.
    pub fit: ThumbFit,
    /// The transparency grid behind the picture (default on). Off for opaque pictures such as photos and pages.
    /// Ignored while `paper` is set.
    pub checker: bool,
    /// The transparency grid's cells and colours (default the theme's checkerboard).
    pub grid: Checker,
    /// The paper the picture sits on, when the document gives one: a fill under the picture's rect in place of the
    /// transparency grid (default none). It wins over `checker`; the two never paint together.
    pub paper: Option<DataColor>,
    /// Stretch the picture a device pixel past its rect over the paper's edge (default off): for a
    /// page picture in a view that clips to the page rect, where the filled paper rect tessellates
    /// (rounding and feathering) a pixel past the hard textured quad. An unpacked texture's UV
    /// grows with the quad, so the interior mapping is unchanged and the added pixel samples
    /// clamped edge texels; a packed texture keeps its atlas-clamped UV and stretches slightly
    /// instead, so it never samples a neighbour. Off where the caller clips to a core rect the
    /// picture exactly fills: there the added pixel is trimmed away unused.
    pub paper_overscan: bool,
    /// Paint the rect at its exact, possibly fractional, bounds instead of rounding them to whole
    /// pixels (default off). For a picture that must land on another picture's mapping (a detail
    /// region on its base picture's transform), where moving the bounds by half a device pixel
    /// would shift its content. Other callers keep the rounding that keeps thumbnails crisp.
    pub exact_bounds: bool,
    /// Fill the paper over the whole cell, not only under the fitted picture (default off): a
    /// contained picture (another aspect, or a stand-in from a differently-shaped layout)
    /// letterboxes inside the cell, and the letterbox stays on paper. Independent of
    /// `paper_overscan`: a caller can want cell paper without the stretch (a gapped page view)
    /// or the stretch is meaningless without paper. Off where the caller painted inside the
    /// cell around the picture (a tile's frame strokes), which a whole-cell fill would cover.
    pub paper_cell: bool,
    /// Multiplies the picture (default untinted): a dimmed row's faint thumbnail.
    pub tint: DataColor,
    /// What a picture that is not ready, or failed, shows: a glyph or a caption (default `Glyph`).
    pub states: StateLook,
}

/// What a thumbnail that is not ready, or failed, shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum StateLook {
    /// The placeholder and the failure glyph.
    #[default]
    Glyph,
    /// "Rendering…", then "Still rendering…" once the wait passes 6 s, then the failure text.
    Captioned,
}

impl Default for ThumbPaint {
    fn default() -> Self {
        Self {
            fit: ThumbFit::Contain,
            checker: true,
            grid: Checker::new(),
            paper: None,
            paper_overscan: false,
            paper_cell: false,
            exact_bounds: false,
            tint: DataColor::new(super::UNTINTED),
            states: StateLook::Glyph,
        }
    }
}

impl ThumbPaint {
    /// Sets how the picture fits its box.
    #[must_use]
    pub fn fit(mut self, fit: ThumbFit) -> Self {
        self.fit = fit;
        self
    }

    /// Sets whether the transparency grid shows behind the picture.
    #[must_use]
    pub fn checker(mut self, checker: bool) -> Self {
        self.checker = checker;
        self
    }

    /// Sets the transparency grid's cells and colours, where the grid shows (a Layers panel's own checkerboard).
    #[must_use]
    pub fn grid(mut self, grid: Checker) -> Self {
        self.grid = grid;
        self
    }

    /// Sets the paper under the picture: a fill in place of the transparency grid, whatever `checker` says (a page
    /// thumbnail's paper is document data).
    #[must_use]
    pub fn paper(mut self, paper: DataColor) -> Self {
        self.paper = Some(paper);
        self
    }

    /// Sets whether the picture stretches a device pixel past its rect over the paper's edge (see
    /// [`paper_overscan`](Self::paper_overscan)).
    #[must_use]
    pub fn paper_overscan(mut self, overscan: bool) -> Self {
        self.paper_overscan = overscan;
        self
    }

    /// Sets whether the paper fills the whole cell instead of only under the fitted picture (see
    /// [`paper_cell`](Self::paper_cell)).
    #[must_use]
    pub fn paper_cell(mut self, cell: bool) -> Self {
        self.paper_cell = cell;
        self
    }

    /// Sets whether painting keeps the rect's exact fractional bounds (see
    /// [`exact_bounds`](Self::exact_bounds)).
    #[must_use]
    pub fn exact_bounds(mut self, exact: bool) -> Self {
        self.exact_bounds = exact;
        self
    }

    /// Sets the tint that multiplies the picture.
    #[must_use]
    pub fn tint(mut self, tint: DataColor) -> Self {
        self.tint = tint;
        self
    }

    /// Sets what a picture that is not ready, or failed, shows.
    #[must_use]
    pub fn states(mut self, states: StateLook) -> Self {
        self.states = states;
        self
    }
}

/// The per-pass state of a [`Thumbnails`].
struct Inner {
    options: ThumbnailOptions,
    /// While held, shown pictures stay and no render starts.
    hold: bool,
    /// The frame the render counters are for, and the counters.
    frame: Option<u64>,
    renders: usize,
}

impl Inner {
    /// Whether this pass has used its count of renders on the UI thread.
    fn over_budget(&self) -> bool {
        self.renders >= self.options.renders_per_pass
    }
}

/// The shared state of the thumbnails of one context and key type, by the store's salt.
struct Hubs<K> {
    by_salt: HashMap<u64, Arc<Mutex<Inner>>>,
    key: std::marker::PhantomData<fn() -> K>,
}

impl<K> Default for Hubs<K> {
    fn default() -> Self {
        Self { by_salt: HashMap::new(), key: std::marker::PhantomData }
    }
}

/// Thumbnails of one kind (layers, channels, snapshots, a grid's files) over one store: what every list and grid
/// draws its pictures with.
///
/// - **Asking.** A widget calls [`state`](Self::state) for each row whose rect is visible at `Priority::VISIBLE`,
///   and for one row or one viewport beyond at `Priority::NEAR`, before the row's paint closure runs (the closure
///   only gets a painter and a rect). Rows asked for in neither this pass nor the previous one have their jobs
///   dropped.
/// - **Making.** A revision without a picture is rendered by the source: on the UI thread within
///   [`renders_per_pass`](ThumbnailOptions::renders_per_pass) (the rest wait with their stand-ins and the
///   pass asks for an immediate repaint), or as a `Later` job on the loader's queue. A new revision keeps the old
///   picture as the stand-in until the new one lands. A failure is remembered for its revision, so nothing retries
///   every pass.
/// - **Holding.** [`hold`](Self::hold)`(true)` while a drag or a stroke runs: shown pictures stay, no render starts.
/// - **Painting.** [`paint`](Self::paint) draws the transparency grid, the picture fitted to its aspect, the
///   placeholder while nothing has arrived, or the failure icon. No widget draws its own placeholder or failure
///   glyph. Pictures never mirror in a right-to-left interface.
/// - **AccessKit.** None: the row names the thing.
///
/// `Thumbnails<K>` is `Clone + Send + Sync`; its state lives in the context.
pub struct Thumbnails<K: TextureKey> {
    loader: TextureLoader<K>,
    inner: Arc<Mutex<Inner>>,
}

impl<K: TextureKey> Clone for Thumbnails<K> {
    fn clone(&self) -> Self {
        Self { loader: self.loader.clone(), inner: Arc::clone(&self.inner) }
    }
}

const _: () = {
    const fn send_sync<T: Send + Sync + Clone + 'static>() {}
    send_sync::<Thumbnails<u64>>();
};

impl<K: TextureKey> Thumbnails<K> {
    /// Seconds `key` has waited for its picture since its job was queued, `None` when no job of it waits
    /// (`TextureLoader::waited`).
    pub fn waited(&self, ctx: &Context, key: &K) -> Option<f64> {
        self.loader.waited(ctx, key)
    }

    /// The thumbnails stored in `ctx` under `salt`, made with `options` the first time; the loader and its store
    /// live under the same salt.
    pub fn in_context(ctx: &Context, salt: impl std::hash::Hash + std::fmt::Debug, options: ThumbnailOptions) -> Self {
        let mut loader_options = LoaderOptions::new().store(options.store).lanes(options.lanes);
        if let Some(jobs) = &options.jobs {
            loader_options = loader_options.jobs(Arc::clone(jobs));
        }
        if let Some(ledger) = &options.ledger {
            loader_options = loader_options.ledger(Arc::clone(ledger));
        }
        let loader = TextureLoader::in_context(ctx, &salt, loader_options);
        let id = loader.cache().salt();
        let inner = memory::with(ctx, |hubs: &mut Hubs<K>| {
            Arc::clone(hubs.by_salt.entry(id).or_insert_with(|| Arc::new(Mutex::new(Inner { options, hold: false, frame: None, renders: 0 }))))
        });
        Self { loader, inner }
    }

    /// Removes the thumbnails with keys of type `K` stored in `ctx` under `salt`: their pictures, their jobs, their
    /// options and the record itself. For a store of one document, when the document closes. Running jobs are
    /// cancelled, and the call does not wait for them. When the store held bytes, its ledger hears that it holds none
    /// now. Does nothing when `salt` has none. The loader and the store live under the same salt, so a
    /// `TextureLoader<K>` or `TextureStore<K>` an app made itself under `salt` is the thumbnails' own and goes too.
    ///
    /// The next [`in_context`](Self::in_context) with `salt` starts empty and takes its own options. Drop the handles
    /// kept from before the call: asking one again stores its pictures under `salt` once more, without the ledger, or
    /// with the jobs, the store and the ledger that `salt` was made again with. Call `remove` on the thread that asks
    /// for the thumbnails, and not from one of their jobs or a [`TextureLedger`]'s methods.
    pub fn remove(ctx: &Context, salt: impl std::hash::Hash) {
        let id = super::TextureStore::<K>::salt_of(&salt);
        let hub = memory::with(ctx, |hubs: &mut Hubs<K>| hubs.by_salt.remove(&id));
        TextureLoader::<K>::remove(ctx, salt);
        // The options hold the app's jobs and ledger. Their destructors run outside the service lock, and only now: one
        // can ask for a picture under this salt again, which the removal of the loader would cancel.
        drop(hub);
    }

    /// What `key` shows now; renders or queues it when its revision has no picture yet.
    ///
    /// In order: the request's side is lowered to `max_side` (rounded down to 16); the revision is
    /// `source.revision(key, request)` combined with the side and the region; the loader is asked and its answer
    /// returned when it has one. Otherwise, in a measuring run, while [held](Self::hold) or past the pass's render
    /// budget, the key's stand-in is returned as `Loading` (past the budget with a repaint request). Otherwise
    /// `source.render`:
    /// `Ready` is put in the store (counted against the budget), `Blank` is stored as `Empty`, and `Later` is
    /// submitted at `priority` (counted against the budget when the loader's jobs run inline, on this thread).
    ///
    /// A memoized view that is recorded keeps the picture it is given at [`Priority::VISIBLE`] or above; a view that
    /// draws one asked for below that keeps it with [`TextureStore::keep_for_replay`](super::TextureStore::keep_for_replay)
    /// on [`cache`](Self::cache).
    pub fn state(&self, ctx: &Context, source: &dyn ThumbSource<K>, key: &K, request: &ThumbRequest, priority: Priority) -> TextureState {
        match self.resolve(ctx, source, key, request, priority) {
            TextureState::Loading { stand_in, .. } => TextureState::Loading { stand_in, waited: self.loader.waited(ctx, key) },
            settled => settled,
        }
    }

    /// Requests, resolves and paints the thumbnail of `key` in `rect`: a [`ThumbRequest::for_cell`] at the rect's longer
    /// side and the display scale, [`state`](Self::state) at `Priority::VISIBLE`, and [`paint`](Self::paint) with the
    /// default [`ThumbPaint`], or with the checker off and `paper` under it when `paper` is set. Returns whether the
    /// store painted; the caller draws its own fallback.
    pub fn paint_cell(&self, cx: &ContentPainterCx<'_>, rect: Rect, source: &dyn ThumbSource<K>, key: &K, paper: Option<DataColor>) -> bool {
        let request = ThumbRequest::for_cell(rect.width().max(rect.height()), cx.pixels_per_point());
        let state = self.state(cx.painter.ctx(), source, key, &request, Priority::VISIBLE);
        let paint = match paper {
            Some(paper) => ThumbPaint::default().checker(false).paper(paper),
            None => ThumbPaint::default(),
        };
        self.paint(cx, rect, &state, &paint)
    }

    fn resolve(&self, ctx: &Context, source: &dyn ThumbSource<K>, key: &K, request: &ThumbRequest, priority: Priority) -> TextureState {
        let max_side = self.lock().options.max_side;
        let side = request.side.min((max_side / SIZE_STEP * SIZE_STEP).max(SIZE_STEP));
        let request = ThumbRequest { side, ..*request };
        let revision = Revision::of(&(source.revision(key, &request), side, region_bits(request.region)));
        if let Some(state) = self.loader.ask(ctx, key, revision, priority) {
            return state;
        }
        let stand_in = || {
            let (state, recorded) = self.loader.cache().peek(ctx, key, revision);
            keep_visible(ctx, recorded, priority);
            TextureState::Loading { stand_in: state.shown(), waited: None }
        };
        // A measuring run can ask at a size the real run never shows, and a `Ready` picture is rendered and uploaded
        // by the asking: the real run makes it, once per revision. A component may ask in a measuring run, so this is
        // not `measure::effect`, whose record the purity probe reports.
        if crate::runtime::measure::active(ctx) {
            return stand_in();
        }
        {
            let mut inner = self.lock();
            let frame = pass::root_frame_nr(ctx);
            if inner.frame != Some(frame) {
                inner.frame = Some(frame);
                inner.renders = 0;
            }
            if inner.hold {
                return stand_in();
            }
            if inner.over_budget() {
                repaint::request(ctx);
                return stand_in();
            }
        }
        let guard = source.revision_guard(key, &request);
        match source.render(key, &request) {
            ThumbRender::Ready(image) => {
                let (texture, recorded) = self.loader.cache().put_guarded(ctx, key.clone(), revision, image, guard);
                keep_visible(ctx, recorded, priority);
                let mut inner = self.lock();
                inner.renders += 1;
                TextureState::Ready(texture)
            }
            ThumbRender::Blank => {
                self.loader.cache().put_empty_guarded(ctx, key.clone(), revision, guard);
                TextureState::Empty
            }
            ThumbRender::Later(job) => {
                if self.loader.runs_inline_now(ctx) {
                    self.lock().renders += 1;
                }
                self.loader.submit_guarded(ctx, key.clone(), revision, priority, guard, job)
            }
        }
    }

    /// Paints `state` into `rect` and returns whether it drew anything:
    /// - `Ready`, or `Loading` with a stand-in: the picture fitted by `paint.fit`, over the transparency grid when
    ///   `paint.checker` (or over `paint.paper`, which replaces the grid), tinted by `paint.tint`.
    /// - `Missing`, or `Loading` without a stand-in: the placeholder, a sunken surface over `rect` (filled with
    ///   `paint.paper` when set).
    /// - `Failed`: the placeholder with the warning icon centred. The message is the host's tooltip
    ///   (`ListRow::tooltip`).
    /// - With `StateLook::Captioned`, the placeholder carries a caption below its centre in place of the icon:
    ///   "Rendering…", "Still rendering…" once the state's `waited` reaches 6 s, and the failure's text when it failed.
    /// - `Empty`: nothing; returns false, and the row paints its own tile.
    ///
    /// Rects are rounded to whole pixels, unless [`ThumbPaint::exact_bounds`] asks to keep their
    /// fractional bounds: a detail region inherits its base picture's mapping, which rounding the
    /// bounds would shift by up to half a device pixel.
    pub fn paint(&self, cx: &ContentPainterCx<'_>, rect: Rect, state: &TextureState, paint: &ThumbPaint) -> bool {
        let rect = if paint.exact_bounds { rect } else { rect.round_to_pixels(cx.pixels_per_point()) };
        match state {
            TextureState::Empty => false,
            TextureState::Ready(texture) | TextureState::Loading { stand_in: Some(texture), .. } => {
                paint_picture(cx, rect, texture, paint);
                true
            }
            TextureState::Missing | TextureState::Loading { stand_in: None, .. } => {
                paint_placeholder(cx, rect, paint.paper);
                if paint.states == StateLook::Captioned {
                    let waited = if let TextureState::Loading { waited, .. } = state { *waited } else { None };
                    paint_waiting(cx, rect, waited);
                }
                true
            }
            TextureState::Failed { failure } => {
                paint_placeholder(cx, rect, paint.paper);
                match paint.states {
                    StateLook::Glyph => paint_failure(cx, rect),
                    StateLook::Captioned => paint_caption(cx, rect, failure.text(&cx.words::<TextureWords>())),
                }
                true
            }
        }
    }

    /// Stops the queue of `Later` renders and waits up to `timeout` for the running ones to end
    /// (`TextureLoader::shutdown`); returns whether they have. For an app about to exit the process.
    ///
    /// A handle kept from before [`remove`](Self::remove) does not stop the jobs its salt was made again with, so call
    /// it on a handle from the latest [`in_context`](Self::in_context).
    pub fn shutdown(&self, timeout: Duration) -> bool {
        self.loader.shutdown(timeout)
    }

    /// Freezes the shown pictures while `hold`: no render starts and no job is queued; `state` returns the current
    /// picture of each key (as `Loading` when its revision moved on). Results of jobs already running still land.
    pub fn hold(&self, hold: bool) {
        self.lock().hold = hold;
    }

    /// Keeps only the pictures whose key `keep` accepts (the open documents changed).
    pub fn retain(&self, ctx: &Context, keep: impl FnMut(&K) -> bool) {
        self.loader.retain(ctx, keep);
    }

    /// The store under the thumbnails, for `forget`, `clear` and `statistics`.
    pub fn cache(&self) -> &super::TextureStore<K> {
        self.loader.cache()
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The rect inside `cell` that shows a picture of `picture`'s aspect whole, as large as fits and centred; `cell`
/// itself for a zero-sized picture.
pub fn fit_rect(cell: Rect, picture: Vec2) -> Rect {
    if !(picture.x > 0.0 && picture.y > 0.0) {
        return cell;
    }
    let scale = (cell.width() / picture.x).min(cell.height() / picture.y);
    Rect::from_center_size(cell.center(), picture * scale)
}

/// A picture of the document area `frame` (pixels) with that exact aspect, its longest side `longest_side`, each
/// side at least 1: texel `(tx, ty)` is `sample(x, y)` at the document pixel under the texel's centre, `x` and `y`
/// counted from the frame's top left (the caller adds the frame's origin). `sample` returns sRGBA, unmultiplied. A
/// frame smaller than the side is sampled nearest, larger ones point-sampled at texel centres.
pub fn thumb_image(frame: PixelSize, longest_side: u32, mut sample: impl FnMut(u32, u32) -> [u8; 4]) -> ColorImage {
    let PixelSize { width, height, .. } = thumb_size(frame, longest_side);
    let (frame_width, frame_height) = (u64::from(frame.width.max(1)), u64::from(frame.height.max(1)));
    let mut pixels = Vec::with_capacity(width as usize * height as usize);
    for ty in 0..height {
        let y = ((2 * u64::from(ty) + 1) * frame_height / (2 * u64::from(height))).min(frame_height - 1) as u32;
        for tx in 0..width {
            let x = ((2 * u64::from(tx) + 1) * frame_width / (2 * u64::from(width))).min(frame_width - 1) as u32;
            let [r, g, b, a] = sample(x, y);
            pixels.push(Color32::from_rgba_unmultiplied(r, g, b, a));
        }
    }
    ColorImage::new([width as usize, height as usize], pixels)
}

/// The pixel size of a picture of `frame`'s aspect with its longest side `longest_side`.
fn thumb_size(frame: PixelSize, longest_side: u32) -> PixelSize {
    let (frame_width, frame_height) = (f64::from(frame.width.max(1)), f64::from(frame.height.max(1)));
    let scale = f64::from(longest_side.max(1)) / frame_width.max(frame_height);
    PixelSize::new((frame_width * scale).round().max(1.0) as u32, (frame_height * scale).round().max(1.0) as u32)
}

/// Draws the transparency grid and the picture for `paint.fit`. The fit's uv is in the picture's own 0..1 square
/// and is mapped into the picture's part of its texture, so a picture on a shared page shows only itself.
fn paint_picture(cx: &ContentPainterCx<'_>, cell: Rect, texture: &CachedTexture, paint: &ThumbPaint) {
    let size = texture.size_vec2();
    let full = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    let (target, fit) = match paint.fit {
        ThumbFit::Contain => {
            let fitted = fit_rect(cell, size);
            (if paint.exact_bounds { fitted } else { fitted.round_to_pixels(cx.pixels_per_point()) }, full)
        }
        ThumbFit::Cover => (cell, cover_uv(cell, size)),
        ThumbFit::Fill => (cell, full),
    };
    if let Some(paper) = paint.paper {
        // With paper_cell, paper under the whole cell: a contained picture (another aspect, or a
        // stand-in from a differently-shaped layout) letterboxes inside the cell, and the
        // letterbox stays on paper instead of showing the canvas beneath. Without it the paper
        // stays under the fitted picture only, preserving whatever the caller painted inside
        // the cell around the picture (a tile's frame strokes, say).
        let paper_rect = if paint.paper_cell { cell } else { target };
        cx.painter.rect_filled(paper_rect, 0.0, paper.0);
    } else if paint.checker {
        cx.checker_with(&paint.grid, target, egui::CornerRadius::ZERO);
    }
    // The filled paper rect tessellates with rounding and feathering; the textured quad is hard.
    // At the bottom (and by alignment at other edges) the paper can extend a device pixel past
    // the quad, showing as a paper line along the picture's edge. Grow the quad and its UV by
    // the same device pixel: the interior mapping is unchanged (texel for texel), and the added
    // pixel samples clamped edge texels — transparent there stays transparent, so the paper
    // still shows through it. Only an unpacked texture (its own, like page pictures) may grow
    // its UV: a packed picture's UV stops at its atlas cell, and expanding past it would sample
    // the gutter or a neighbour when the expansion exceeds the padding, so packed pictures keep
    // the clamped UV and take the slight stretch instead.
    let ppp = cx.pixels_per_point();
    let (texture_rect, uv_rect) =
        if paint.paper.is_some() && paint.paper_overscan && ppp.is_finite() && ppp > 0.0 && target.width() > 0.0 && target.height() > 0.0 {
            let grow = 1.0 / ppp;
            let unpacked = texture.origin == [0, 0] && texture.page.width == texture.size.width && texture.page.height == texture.size.height;
            let uv_rect = if unpacked {
                let uv_grow = vec2(fit.width() * grow / target.width(), fit.height() * grow / target.height());
                Rect::from_min_max(fit.min - uv_grow, fit.max + uv_grow)
            } else {
                fit
            };
            (target.expand(grow), uv_rect)
        } else {
            (target, fit)
        };
    textures::paint(&cx.painter, texture.id, texture_rect, within(texture.uv(), uv_rect), paint.tint.0, egui::CornerRadius::ZERO);
}

/// The part `fit` (fractions of `outer`, 0 to 1) of the uv rect `outer`.
fn within(outer: Rect, fit: Rect) -> Rect {
    let at = |t: egui::Pos2| outer.min + vec2(t.x * outer.width(), t.y * outer.height());
    Rect::from_min_max(at(fit.min), at(fit.max))
}

/// The part of a picture a `Cover` fit shows in `cell`: centred, cut at the long sides.
fn cover_uv(cell: Rect, picture: Vec2) -> Rect {
    if !(picture.x > 0.0 && picture.y > 0.0 && cell.width() > 0.0 && cell.height() > 0.0) {
        return Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    }
    let scale = (cell.width() / picture.x).max(cell.height() / picture.y);
    let shown = vec2(cell.width() / (picture.x * scale), cell.height() / (picture.y * scale));
    Rect::from_center_size(pos2(0.5, 0.5), shown)
}

/// The cell while no picture has arrived, and behind the failure icon: a sunken surface, in the caller's `paper`
/// when it gives one.
fn paint_placeholder(cx: &ContentPainterCx<'_>, rect: Rect, paper: Option<DataColor>) {
    let mut style = surface_style(cx.tokens, SurfaceKind::Sunken);
    if let Some(paper) = paper {
        style.fill = paper.0;
    }
    cx.painter.extend(Surface::shapes(&style, None, rect, Corners::None, cx.direction, cx.pixels_per_point()));
}

/// The caption of a picture that has not arrived: "Rendering…", then "Still rendering…" once it has waited
/// [`STILL_RENDERING`] seconds, with a pass asked for at that moment so the caption changes without input.
fn paint_waiting(cx: &ContentPainterCx<'_>, rect: Rect, waited: Option<f64>) {
    let words = cx.words::<TextureWords>();
    let text = match waited {
        Some(waited) if waited >= STILL_RENDERING => &words.still_rendering,
        Some(waited) => {
            crate::runtime::frame::request_repaint_after(cx.painter.ctx(), STILL_RENDERING - waited);
            &words.rendering
        }
        None => &words.rendering,
    };
    paint_caption(cx, rect, text.as_str());
}

/// `text` in the body role, centred below `rect`'s centre and wrapped to `rect` less the roomy padding on each side.
fn paint_caption(cx: &ContentPainterCx<'_>, rect: Rect, text: &str) {
    let room = rect.shrink(cx.tokens.space.pad.roomy);
    let below = Rect::from_min_max(pos2(room.min.x, rect.center().y), room.max);
    if !below.is_positive() {
        return;
    }
    let run = TextRun::new(text).role(TypeRole::Body).wrap(Wrap::Wrap).align(HAlign::Center);
    let _ = cx.with_draw(|draw| draw.text(below, &run));
}

/// The warning icon centred in `rect`, no larger than the small icon size.
fn paint_failure(cx: &ContentPainterCx<'_>, rect: Rect) {
    let side = cx.tokens.size.icon.sm.min(rect.width().min(rect.height()));
    let icon = Rect::from_center_size(rect.center(), vec2(side, side));
    crate::primitives::icon::paint(&cx.painter, cx.tokens, cx.direction, icon, &IconSpec::svg(IconId::new("warning")), false, false);
}

/// A [`ThumbSource`] for stories and tests in every crate: pictures made from the key and a revision the test sets,
/// so every state shows without a document.
///
/// - The picture: a diagonal gradient between two colours whose hues come from the key's hash (start hue
///   `hash % 360`, end hue 120 degrees on), fully opaque except a transparent top-left quarter (so the checkerboard
///   shows), with `revision % 8` white bars of one texel along the bottom edge; [`aspect`](Self::aspect) shapes the
///   frame and [`opaque`](Self::opaque) fills the quarter, as a story's sample photos are.
/// - [`later`](Self::later)`(true)` renders as `Later` jobs, so with a `ManualJobs` in [`ThumbnailOptions::jobs`]
///   pictures arrive one per `run_next`.
/// - Keys given to [`failing`](Self::failing) fail with the message "Fake failure" (always as a `Later` job, since a
///   synchronous render cannot fail); keys given to [`blank`](Self::blank) render `Blank`.
/// - [`set_revision`](Self::set_revision) and [`bump`](Self::bump) change every key's revision, so stand-ins show.
#[cfg(feature = "testing")]
pub struct FakeThumbSource<K> {
    revision: u64,
    later: bool,
    opaque: bool,
    aspect: PixelSize,
    failing: Vec<K>,
    blank: Vec<K>,
}

#[cfg(feature = "testing")]
impl<K: std::hash::Hash + PartialEq + Clone + Send + 'static> FakeThumbSource<K> {
    /// Synchronous square pictures at revision 0.
    pub fn new() -> Self {
        Self { revision: 0, later: false, opaque: false, aspect: PixelSize::new(1, 1), failing: Vec::new(), blank: Vec::new() }
    }

    /// Renders as `Later` jobs.
    #[must_use]
    pub fn later(mut self, later: bool) -> Self {
        self.later = later;
        self
    }

    /// The picture has no transparent quarter.
    #[must_use]
    pub fn opaque(mut self, opaque: bool) -> Self {
        self.opaque = opaque;
        self
    }

    /// The frame's width to height (4:3 landscape, 3:4 portrait).
    #[must_use]
    pub fn aspect(mut self, width: u32, height: u32) -> Self {
        self.aspect = PixelSize::new(width.max(1), height.max(1));
        self
    }

    /// These keys fail.
    #[must_use]
    pub fn failing(mut self, keys: impl IntoIterator<Item = K>) -> Self {
        self.failing.extend(keys);
        self
    }

    /// These keys have no picture.
    #[must_use]
    pub fn blank(mut self, keys: impl IntoIterator<Item = K>) -> Self {
        self.blank.extend(keys);
        self
    }

    /// Every key's revision.
    pub fn set_revision(&mut self, revision: u64) {
        self.revision = revision;
    }

    /// Moves every key's revision on by one.
    pub fn bump(&mut self) {
        self.revision += 1;
    }
}

#[cfg(feature = "testing")]
impl<K: std::hash::Hash + PartialEq + Clone + Send + 'static> Default for FakeThumbSource<K> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(feature = "testing")]
impl<K: std::hash::Hash + PartialEq + Clone + Send + 'static> ThumbSource<K> for FakeThumbSource<K> {
    /// `Revision::of(&(key, revision))`.
    fn revision(&self, key: &K, _request: &ThumbRequest) -> Revision {
        Revision::of(&(key, self.revision))
    }

    /// The picture described on [`FakeThumbSource`], at `thumb_image(aspect scaled, request.side, ..)`.
    fn render(&self, key: &K, request: &ThumbRequest) -> ThumbRender {
        if self.blank.contains(key) {
            return ThumbRender::Blank;
        }
        if self.failing.contains(key) {
            return ThumbRender::Later(Box::new(|_| Err(LoadFailure::Message("Fake failure".to_owned()))));
        }
        let frame = thumb_size(self.aspect, request.side);
        let image = fake_picture(frame, fake_hue(key), self.revision, self.opaque);
        if self.later { ThumbRender::Later(Box::new(move |_| Ok(LoadedPicture::Image(image)))) } else { ThumbRender::Ready(image) }
    }
}

/// Hue in degrees from the key's hash.
#[cfg(feature = "testing")]
fn fake_hue(key: &impl std::hash::Hash) -> f32 {
    use std::hash::Hasher as _;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    key.hash(&mut hasher);
    (hasher.finish() % 360) as f32
}

/// The opaque picture of a [`FakeThumbSource`] for `key` at revision 0, `frame` pixels: a sample picture for a
/// component that takes an image rather than a source.
#[cfg(feature = "testing")]
pub(crate) fn fake_thumb_image(key: &impl std::hash::Hash, frame: PixelSize) -> ColorImage {
    fake_picture(frame, fake_hue(key), 0, true)
}

/// The fake source's picture: a gradient from `hue` to `hue + 120` degrees, a transparent top left quarter unless
/// `opaque`, and `revision % 8` white texels along the bottom row. Every test context renders its pictures anew, so
/// each picture is made once per process.
#[cfg(feature = "testing")]
fn fake_picture(frame: PixelSize, hue: f32, revision: u64, opaque: bool) -> ColorImage {
    type Key = (u32, u32, u32, u32, bool);
    static MADE: Mutex<Option<HashMap<Key, ColorImage>>> = Mutex::new(None);
    let bars = (revision % 8) as u32;
    let key = (frame.width, frame.height, hue.to_bits(), bars, opaque);
    let mut made = MADE.lock().unwrap_or_else(PoisonError::into_inner);
    made.get_or_insert_default().entry(key).or_insert_with(|| make_fake_picture(frame, hue, bars, opaque)).clone()
}

#[cfg(feature = "testing")]
fn make_fake_picture(frame: PixelSize, hue: f32, bars: u32, opaque: bool) -> ColorImage {
    let PixelSize { width, height, .. } = frame;
    let end = |degrees: f32| egui::ecolor::Hsva::new((degrees % 360.0) / 360.0, 0.6, 0.85, 1.0).to_srgba_unmultiplied();
    let (from, to) = (end(hue), end(hue + 120.0));
    thumb_image(frame, width.max(height), |x, y| {
        if y + 1 == height && x % 2 == 0 && x / 2 < bars {
            return [255, 255, 255, 255];
        }
        if !opaque && x < width / 2 && y < height / 2 {
            return [0, 0, 0, 0];
        }
        let t = ((x as f32 + 0.5) / width as f32 + (y as f32 + 0.5) / height as f32) / 2.0;
        let mix = |i: usize| (f32::from(from[i]) + (f32::from(to[i]) - f32::from(from[i])) * t).round() as u8;
        [mix(0), mix(1), mix(2), 255]
    })
}
