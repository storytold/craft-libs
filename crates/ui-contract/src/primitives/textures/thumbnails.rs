//! `Thumbnails`: the one thumbnail contract. The app supplies pixels at once or as a job, keyed by a key and a
//! revision (`ThumbSource`); the library uploads, stores, evicts, asks for a redraw and paints (`Thumbnails::paint`).

use super::limits::MAX_TEXTURE;
use super::loader::{LoadFailure, LoadedPicture, LoaderOptions, Priority, TextureLoader};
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
use std::collections::{HashMap, HashSet, VecDeque};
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
    /// Whether an unpacked GPU texture for the key is resident at the requested geometry and can accept an
    /// in-place region patch ([`ThumbRender::Region`]): the resident revision's geometry matches this request
    /// and no patch on it has been rejected. Only `true` makes `resident_revision` meaningful.
    pub patchable: bool,
    /// The revision of the resident texture a region patch would baseline against, when `patchable`.
    pub resident_revision: Option<Revision>,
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
        ThumbRequest { side, pixels_per_point, region: None, patchable: false, resident_revision: None }
    }

    /// The request for a picture shown texel for texel, `points` long on its longer side on a screen of
    /// `pixels_per_point`: the side is that length in whole pixels, at least 1 and at most `MAX_TEXTURE`. A page view
    /// asks this way, since a [`for_cell`](Self::for_cell) side up to 15 pixels longer would be scaled down onto the
    /// page and blur its text; each pixel the length changes asks for a new picture.
    pub fn exact(points: f32, pixels_per_point: f32) -> ThumbRequest {
        let pixels = points * pixels_per_point;
        let side = if pixels.is_finite() { pixels.round().clamp(1.0, MAX_TEXTURE as f32) as u32 } else { 1 };
        ThumbRequest { side, pixels_per_point, region: None, patchable: false, resident_revision: None }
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
    /// A region of the picture to patch into the resident texture in place, made now on the UI thread. Honoured
    /// only when the request is [`patchable`](ThumbRequest::patchable); a rejected patch falls back to rendering
    /// the whole picture (see `Thumbnails::state`). Construct with [`ThumbRender::region`].
    #[non_exhaustive]
    Region {
        /// Top-left texel [x, y] of the region to replace in the stored image.
        origin: [u32; 2],
        /// The new pixels for the region.
        image: ColorImage,
    },
    /// A job that makes it on a queue lane (a heavy node, a PDF page, a decoded file).
    Later(ThumbJob),
    /// No picture: state `Empty`, and the row paints its own tile (a group's folder, an adjustment's glyph).
    Blank,
}

impl ThumbRender {
    /// A region patch at top-left texel `origin` (see the `Region` variant).
    #[must_use]
    pub fn region(origin: [u32; 2], image: ColorImage) -> Self {
        Self::Region { origin, image }
    }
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

/// The requested geometry of a picture (its side and region), remembered per key so a region patch is offered
/// only when the resident texture was made at exactly this geometry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ThumbGeometry {
    side: u32,
    region: Option<[u32; 4]>,
}

/// Per-key patch bookkeeping: the geometry of the resident texture and of a render still in flight, and the keys
/// whose next render must be a full picture because a patch was rejected or could not be paid for this pass.
struct KeyState<K> {
    /// `(resident revision, geometry)` for keys with a resident texture.
    geometry: HashMap<K, (Revision, ThumbGeometry)>,
    /// `(pending revision, geometry)` for renders queued or running as background jobs.
    pending_geometry: HashMap<K, (Revision, ThumbGeometry)>,
    force_full: HashSet<K>,
    /// Worklists for `prune_stale_geometry`, one entry per record insertion. A sweep pops a bounded number of
    /// entries from the front — so entries *visited* per call are bounded, not only entries selected — and
    /// requeues survivors at the back, rotating through the whole backlog (including the wrap past the tail).
    /// Entries whose record was removed or replaced meanwhile are skipped when popped.
    geometry_queue: VecDeque<(K, Revision)>,
    pending_queue: VecDeque<(K, Revision)>,
    full_queue: VecDeque<K>,
    /// Live worklist membership, mirroring the queues above: an entry is queued at most once while live, so
    /// repeated marks/updates of an active key cannot accumulate duplicate entries that sweeps keep requeueing.
    /// Membership is dropped when a sweep pops the entry; survivors re-enter through the queue helpers.
    geometry_queued: HashSet<(K, Revision)>,
    pending_queued: HashSet<(K, Revision)>,
    full_queued: HashSet<K>,
}

impl<K: Clone + Eq + std::hash::Hash> KeyState<K> {
    fn queue_geometry(&mut self, key: K, revision: Revision) {
        if self.geometry_queued.insert((key.clone(), revision)) {
            self.geometry_queue.push_back((key, revision));
        }
    }

    fn queue_pending(&mut self, key: K, revision: Revision) {
        if self.pending_queued.insert((key.clone(), revision)) {
            self.pending_queue.push_back((key, revision));
        }
    }

    fn queue_full(&mut self, key: K) {
        if self.full_queued.insert(key.clone()) {
            self.full_queue.push_back(key);
        }
    }
}

impl<K> Default for KeyState<K> {
    fn default() -> Self {
        Self {
            geometry: HashMap::new(),
            pending_geometry: HashMap::new(),
            force_full: HashSet::new(),
            geometry_queue: VecDeque::new(),
            pending_queue: VecDeque::new(),
            full_queue: VecDeque::new(),
            geometry_queued: HashSet::new(),
            pending_queued: HashSet::new(),
            full_queued: HashSet::new(),
        }
    }
}

struct Hub<K> {
    inner: Arc<Mutex<Inner>>,
    keys: Arc<Mutex<KeyState<K>>>,
}

/// The shared state of the thumbnails of one context and key type, by the store's salt.
struct Hubs<K> {
    by_salt: HashMap<u64, Hub<K>>,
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
    keys: Arc<Mutex<KeyState<K>>>,
}

impl<K: TextureKey> Clone for Thumbnails<K> {
    fn clone(&self) -> Self {
        Self { loader: self.loader.clone(), inner: Arc::clone(&self.inner), keys: Arc::clone(&self.keys) }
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
        let (inner, keys) = memory::with(ctx, |hubs: &mut Hubs<K>| {
            let entry = hubs.by_salt.entry(id).or_insert_with(|| Hub {
                inner: Arc::new(Mutex::new(Inner { options, hold: false, frame: None, renders: 0 })),
                keys: Arc::new(Mutex::new(KeyState::default())),
            });
            (Arc::clone(&entry.inner), Arc::clone(&entry.keys))
        });
        Self { loader, inner, keys }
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

    fn record_resident_geometry(&self, key: &K, revision: Revision, geom: ThumbGeometry) {
        let mut keys = self.keys.lock().unwrap_or_else(PoisonError::into_inner);
        keys.geometry.insert(key.clone(), (revision, geom));
        keys.queue_geometry(key.clone(), revision);
        keys.pending_geometry.remove(key);
        keys.force_full.remove(key);
    }

    fn clear_resident_geometry(&self, key: &K) {
        let mut keys = self.keys.lock().unwrap_or_else(PoisonError::into_inner);
        keys.geometry.remove(key);
        keys.pending_geometry.remove(key);
        keys.force_full.remove(key);
    }

    fn mark_force_full(&self, key: &K) {
        let mut keys = self.keys.lock().unwrap_or_else(PoisonError::into_inner);
        keys.force_full.insert(key.clone());
        keys.queue_full(key.clone());
    }

    fn record_pending_geometry(&self, key: &K, revision: Revision, geom: ThumbGeometry) {
        let mut keys = self.keys.lock().unwrap_or_else(PoisonError::into_inner);
        keys.pending_geometry.insert(key.clone(), (revision, geom));
        keys.queue_pending(key.clone(), revision);
        keys.force_full.remove(key);
    }

    /// Bounds the geometry bookkeeping when it outgrows the store. Each call pops at most `SWEEP_LIMIT` entries
    /// from each worklist — so entries *visited* per call are bounded, not only entries selected, and no map
    /// iterator is ever walked past the window (no `skip` under the lock) — examines them (its store/loader
    /// lookups take their own locks), and requeues survivors at the back. The windows therefore rotate through
    /// the whole backlog, including wrapping past the tail, instead of rechecking the same head forever. A
    /// geometry record is retired when the resident texture is gone or is at a different revision; a settled
    /// pending record is promoted when its revision is the resident one and dropped when it never landed (its
    /// job settled at another revision), while a pending record whose job is still running is always kept.
    fn prune_stale_geometry(&self, ctx: &Context) {
        const SWEEP_LIMIT: usize = 16;
        let threshold = self.loader.cache().statistics(ctx).entries.max(64);
        // Pop bounded windows, keeping only entries whose record is still current at the queued revision.
        let (geom_candidates, pending_candidates, full_candidates) = {
            let mut keys = self.keys.lock().unwrap_or_else(PoisonError::into_inner);
            // A sweep also runs when a worklist has outgrown its map by a bounded slack: entries for records
            // removed by other paths are only skipped when popped, so without this the queues could grow
            // without bound while the maps stay under the threshold.
            let geom: Vec<(K, Revision)> = if keys.geometry.len() > threshold || keys.geometry_queue.len() > keys.geometry.len() + 64 {
                let n = keys.geometry_queue.len().min(SWEEP_LIMIT);
                let drained: Vec<(K, Revision)> = keys.geometry_queue.drain(..n).collect();
                for entry in &drained {
                    keys.geometry_queued.remove(entry);
                }
                drained.into_iter().filter(|(key, rev)| keys.geometry.get(key).is_some_and(|(current, _)| current == rev)).collect()
            } else {
                Vec::new()
            };
            let pending: Vec<(K, Revision, ThumbGeometry)> =
                if keys.pending_geometry.len() > threshold || keys.pending_queue.len() > keys.pending_geometry.len() + 64 {
                    let n = keys.pending_queue.len().min(SWEEP_LIMIT);
                    let drained: Vec<(K, Revision)> = keys.pending_queue.drain(..n).collect();
                    for entry in &drained {
                        keys.pending_queued.remove(entry);
                    }
                    drained
                        .into_iter()
                        .filter_map(|(key, rev)| {
                            keys.pending_geometry.get(&key).and_then(|(current, geom)| (*current == rev).then_some((key, rev, *geom)))
                        })
                        .collect()
                } else {
                    Vec::new()
                };
            let full: Vec<K> = if keys.force_full.len() > threshold || keys.full_queue.len() > keys.force_full.len() + 64 {
                let n = keys.full_queue.len().min(SWEEP_LIMIT);
                let drained: Vec<K> = keys.full_queue.drain(..n).collect();
                for key in &drained {
                    keys.full_queued.remove(key);
                }
                drained.into_iter().filter(|key| keys.force_full.contains(key)).collect()
            } else {
                Vec::new()
            };
            (geom, pending, full)
        };
        let mut gone_geom: Vec<K> = Vec::new();
        let mut kept_geom: Vec<(K, Revision)> = Vec::new();
        for (key, rev) in geom_candidates {
            if self.loader.cache().texture_revision(ctx, &key) == Some(rev) {
                kept_geom.push((key, rev));
            } else {
                gone_geom.push(key);
            }
        }
        let mut gone_pending: Vec<K> = Vec::new();
        let mut promoted: Vec<(K, Revision, ThumbGeometry)> = Vec::new();
        let mut kept_pending: Vec<(K, Revision)> = Vec::new();
        for (key, rev, geom) in pending_candidates {
            if self.loader.waited(ctx, &key).is_some() {
                kept_pending.push((key, rev));
            } else if self.loader.cache().texture_revision(ctx, &key) == Some(rev) {
                promoted.push((key, rev, geom));
            } else {
                gone_pending.push(key);
            }
        }
        let mut gone_full: Vec<K> = Vec::new();
        let mut kept_full: Vec<K> = Vec::new();
        for key in full_candidates {
            if self.loader.waited(ctx, &key).is_none() && self.loader.cache().texture_revision(ctx, &key).is_none() {
                gone_full.push(key);
            } else {
                kept_full.push(key);
            }
        }
        if !gone_geom.is_empty()
            || !gone_pending.is_empty()
            || !promoted.is_empty()
            || !gone_full.is_empty()
            || !kept_geom.is_empty()
            || !kept_pending.is_empty()
            || !kept_full.is_empty()
        {
            let mut keys = self.keys.lock().unwrap_or_else(PoisonError::into_inner);
            for k in &gone_geom {
                keys.geometry.remove(k);
            }
            for (key, rev, geom) in &promoted {
                keys.geometry.insert(key.clone(), (*rev, *geom));
                keys.queue_geometry(key.clone(), *rev);
                keys.pending_geometry.remove(key);
            }
            for k in &gone_pending {
                keys.pending_geometry.remove(k);
            }
            for k in &gone_full {
                keys.force_full.remove(k);
            }
            // Survivors go to the back: the next windows reach entries queued behind them first.
            for (key, rev) in kept_geom {
                keys.queue_geometry(key, rev);
            }
            for (key, rev) in kept_pending {
                keys.queue_pending(key, rev);
            }
            for key in kept_full {
                keys.queue_full(key);
            }
        }
    }

    fn resolve(&self, ctx: &Context, source: &dyn ThumbSource<K>, key: &K, request: &ThumbRequest, priority: Priority) -> TextureState {
        self.loader.poll(ctx);
        let max_side = self.lock().options.max_side;
        let side = request.side.min((max_side / SIZE_STEP * SIZE_STEP).max(SIZE_STEP));
        let geom = ThumbGeometry { side, region: region_bits(request.region) };
        let resident_revision = self.loader.cache().texture_revision(ctx, key);
        self.prune_stale_geometry(ctx);
        // Geometry is advertised as the resident texture's only when it was recorded for that same revision: a
        // pending render that has since landed promotes its geometry, and a texture that is gone drops its record.
        let (matches_geom, force_full) = {
            let mut keys = self.keys.lock().unwrap_or_else(PoisonError::into_inner);
            match resident_revision {
                Some(res_rev) => {
                    if let Some((pending_rev, pending_geom)) = keys.pending_geometry.get(key).copied()
                        && pending_rev == res_rev
                    {
                        keys.geometry.insert(key.clone(), (res_rev, pending_geom));
                        keys.queue_geometry(key.clone(), res_rev);
                        keys.pending_geometry.remove(key);
                    }
                }
                None => {
                    keys.geometry.remove(key);
                }
            }
            let matches = resident_revision.is_some_and(|res_rev| keys.geometry.get(key) == Some(&(res_rev, geom)));
            (matches, keys.force_full.contains(key))
        };
        let patchable = !force_full && matches_geom && self.loader.cache().is_patchable(ctx, key);
        let request = ThumbRequest { side, patchable, resident_revision: if patchable { resident_revision } else { None }, ..*request };
        let revision = Revision::of(&(source.revision(key, &request), side, geom.region));
        if let Some(state) = self.loader.ask(ctx, key, revision, priority) {
            match &state {
                TextureState::Ready(_) => {
                    let mut keys = self.keys.lock().unwrap_or_else(PoisonError::into_inner);
                    if let Some((pending_rev, pending_geom)) = keys.pending_geometry.get(key).copied()
                        && pending_rev == revision
                    {
                        keys.geometry.insert(key.clone(), (revision, pending_geom));
                        keys.queue_geometry(key.clone(), revision);
                        keys.pending_geometry.remove(key);
                    }
                    keys.force_full.remove(key);
                }
                TextureState::Empty | TextureState::Failed { .. } => {
                    let mut keys = self.keys.lock().unwrap_or_else(PoisonError::into_inner);
                    if keys.pending_geometry.get(key).is_some_and(|(pending_rev, _)| *pending_rev == revision) {
                        keys.pending_geometry.remove(key);
                    }
                }
                TextureState::Loading { .. } | TextureState::Missing => {}
            }
            return state;
        }
        let stand_in = || TextureState::Loading { stand_in: self.loader.cache().state(ctx, key, revision).shown(), waited: None };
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
                self.loader.cancel(ctx, key);
                let texture = self.loader.cache().put_guarded(ctx, key.clone(), revision, image, guard);
                self.record_resident_geometry(key, revision, geom);
                let mut inner = self.lock();
                inner.renders += 1;
                TextureState::Ready(texture)
            }
            ThumbRender::Region { origin, image } => self.render_region(ctx, source, key, &request, revision, geom, priority, guard, origin, image),
            ThumbRender::Blank => {
                self.loader.cancel(ctx, key);
                self.loader.cache().put_empty_guarded(ctx, key.clone(), revision, guard);
                self.clear_resident_geometry(key);
                TextureState::Empty
            }
            ThumbRender::Later(job) => {
                if self.loader.runs_inline() {
                    self.lock().renders += 1;
                }
                self.record_pending_geometry(key, revision, geom);
                self.loader.submit_guarded(ctx, key.clone(), revision, priority, guard, job)
            }
        }
    }

    /// Patches `origin`/`image` into the resident texture when the request carries a baseline. A rejected patch
    /// (the resident revision moved, or the texture no longer accepts patches) falls back to rendering the whole
    /// picture within this pass's budget; with no budget left the key is marked `force_full` so its next render
    /// is a full picture instead of a patch that would be rejected again.
    #[allow(clippy::too_many_arguments)]
    fn render_region(
        &self,
        ctx: &Context,
        source: &dyn ThumbSource<K>,
        key: &K,
        request: &ThumbRequest,
        revision: Revision,
        geom: ThumbGeometry,
        priority: Priority,
        guard: super::store::RevisionGuard,
        origin: [u32; 2],
        image: ColorImage,
    ) -> TextureState {
        let patched = request.resident_revision.and_then(|base| {
            self.loader.cancel(ctx, key);
            self.loader.cache().put_region_checked(ctx, key, Some(base), revision, origin, image)
        });
        if let Some(texture) = patched {
            self.record_resident_geometry(key, revision, geom);
            let mut inner = self.lock();
            inner.renders += 1;
            return TextureState::Ready(texture);
        }
        let can_fallback = {
            let mut inner = self.lock();
            inner.renders += 1;
            if inner.over_budget() {
                false
            } else {
                inner.renders += 1;
                true
            }
        };
        if !can_fallback {
            self.mark_force_full(key);
            repaint::request(ctx);
            return TextureState::Loading { stand_in: self.loader.cache().state(ctx, key, revision).shown(), waited: None };
        }
        let full_request = ThumbRequest { patchable: false, resident_revision: None, ..*request };
        match source.render(key, &full_request) {
            ThumbRender::Ready(image) => {
                self.loader.cancel(ctx, key);
                let texture = self.loader.cache().put_guarded(ctx, key.clone(), revision, image, guard);
                self.record_resident_geometry(key, revision, geom);
                TextureState::Ready(texture)
            }
            ThumbRender::Blank => {
                self.loader.cancel(ctx, key);
                self.loader.cache().put_empty_guarded(ctx, key.clone(), revision, guard);
                self.clear_resident_geometry(key);
                TextureState::Empty
            }
            ThumbRender::Later(job) => {
                self.record_pending_geometry(key, revision, geom);
                self.loader.submit_guarded(ctx, key.clone(), revision, priority, guard, job)
            }
            ThumbRender::Region { .. } => {
                self.mark_force_full(key);
                repaint::request(ctx);
                TextureState::Loading { stand_in: self.loader.cache().state(ctx, key, revision).shown(), waited: None }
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
    /// Rects are rounded to whole pixels.
    pub fn paint(&self, cx: &ContentPainterCx<'_>, rect: Rect, state: &TextureState, paint: &ThumbPaint) -> bool {
        let rect = rect.round_to_pixels(cx.pixels_per_point());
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
    pub fn shutdown(&self, timeout: Duration) -> bool {
        self.loader.shutdown(timeout)
    }

    /// Freezes the shown pictures while `hold`: no render starts and no job is queued; `state` returns the current
    /// picture of each key (as `Loading` when its revision moved on). Results of jobs already running still land.
    pub fn hold(&self, hold: bool) {
        self.lock().hold = hold;
    }

    /// Keeps only the pictures whose key `keep` accepts (the open documents changed). `keep` runs once per
    /// unique key, outside every lock, and the one decision is reused for the loader, the store and the geometry
    /// bookkeeping, so a stateful callback cannot leave them disagreeing. Keys inserted concurrently after the
    /// snapshot are left untouched.
    pub fn retain(&self, ctx: &Context, mut keep: impl FnMut(&K) -> bool) {
        let mut decisions: HashMap<K, bool> = HashMap::new();
        let mut decide = |k: &K| *decisions.entry(k.clone()).or_insert_with(|| keep(k));
        self.loader.retain(ctx, &mut decide);
        let snapshot: Vec<K> = {
            let keys = self.keys.lock().unwrap_or_else(PoisonError::into_inner);
            keys.geometry.keys().chain(keys.pending_geometry.keys()).chain(keys.force_full.iter()).cloned().collect()
        };
        let dropped: Vec<K> = snapshot.into_iter().filter(|k| !decide(k)).collect();
        if !dropped.is_empty() {
            let mut keys = self.keys.lock().unwrap_or_else(PoisonError::into_inner);
            for k in &dropped {
                keys.geometry.remove(k);
                keys.pending_geometry.remove(k);
                keys.force_full.remove(k);
            }
        }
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
        ThumbFit::Contain => (fit_rect(cell, size).round_to_pixels(cx.pixels_per_point()), full),
        ThumbFit::Cover => (cell, cover_uv(cell, size)),
    };
    if let Some(paper) = paint.paper {
        cx.painter.rect_filled(target, 0.0, paper.0);
    } else if paint.checker {
        cx.checker_with(&paint.grid, target, egui::CornerRadius::ZERO);
    }
    textures::paint(&cx.painter, texture.id, target, within(texture.uv(), fit), paint.tint.0, egui::CornerRadius::ZERO);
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The prune sweep must rotate through the whole backlog: with the first candidates kept resident, stale
    /// records deeper in the maps are still reached and retired, settled pending records that never landed are
    /// dropped even while an older resident texture remains, and matching resident/pending revisions survive.
    #[test]
    fn prune_sweep_rotates_and_retires_obsolete_geometry() {
        let ctx = Context::default();
        let thumbs = Thumbnails::<u32>::in_context(&ctx, "prune-sweep-test", ThumbnailOptions::new());
        let geom = ThumbGeometry { side: 16, region: None };
        let rev = Revision::new(1);
        let never_landed = Revision::new(555);
        let image = ColorImage::filled([4, 4], Color32::GRAY);

        // Sixteen keepers stay resident at `rev` for the whole test.
        for key in 0..16u32 {
            thumbs.cache().put(&ctx, key, rev, image.clone());
        }
        {
            let mut keys = thumbs.keys.lock().unwrap_or_else(PoisonError::into_inner);
            for key in 0..16u32 {
                keys.geometry.insert(key, (rev, geom));
                keys.queue_geometry(key, rev);
            }
            // Stale geometry: textures long gone.
            for key in 100..300u32 {
                keys.geometry.insert(key, (rev, geom));
                keys.queue_geometry(key, rev);
            }
            // Settled pending that never landed (no texture, no job): obsolete.
            for key in 600..850u32 {
                keys.pending_geometry.insert(key, (never_landed, geom));
                keys.queue_pending(key, never_landed);
                keys.force_full.insert(key);
                keys.queue_full(key);
            }
            // A pending record at the resident revision promotes; one at another revision never landed, even
            // though key 8's older texture is still resident.
            keys.pending_geometry.insert(7, (rev, geom));
            keys.queue_pending(7, rev);
            keys.pending_geometry.insert(8, (never_landed, geom));
            keys.queue_pending(8, never_landed);
            // A force-full intent backed by a resident texture is kept.
            keys.force_full.insert(0);
            keys.queue_full(0);
        }

        // Churn: keep the maps over the sweep threshold so sweeps keep running while new stale keys arrive in
        // every map. Retirement is asserted on the original keys below; the bounded tail the threshold retains
        // (at most the threshold plus one window) is checked separately.
        for round in 0..300u32 {
            thumbs.prune_stale_geometry(&ctx);
            let mut keys = thumbs.keys.lock().unwrap_or_else(PoisonError::into_inner);
            for key in 1000 + round * 15..1000 + round * 15 + 15 {
                keys.geometry.insert(key, (rev, geom));
                keys.queue_geometry(key, rev);
            }
            for key in 2000 + round * 15..2000 + round * 15 + 15 {
                keys.pending_geometry.insert(key, (never_landed, geom));
                keys.queue_pending(key, never_landed);
                keys.force_full.insert(key);
                keys.queue_full(key);
            }
        }
        for _ in 0..300 {
            thumbs.prune_stale_geometry(&ctx);
        }

        let keys = thumbs.keys.lock().unwrap_or_else(PoisonError::into_inner);
        for key in 0..16u32 {
            assert_eq!(keys.geometry.get(&key), Some(&(rev, geom)), "keeper {key} keeps its matching geometry");
        }
        for key in 100..300u32 {
            assert!(!keys.geometry.contains_key(&key), "stale geometry {key} was retired");
        }
        assert!(!keys.pending_geometry.contains_key(&7), "promoted pending left the pending map");
        assert!(!keys.pending_geometry.contains_key(&8), "never-landed pending was retired despite the resident texture");
        assert_eq!(keys.geometry.get(&8), Some(&(rev, geom)), "key 8's resident geometry is untouched");
        for key in 600..850u32 {
            assert!(!keys.pending_geometry.contains_key(&key), "obsolete pending {key} was retired");
            assert!(!keys.force_full.contains(&key), "settled force-full {key} was retired");
        }
        assert!(keys.force_full.contains(&0), "resident-backed force-full is kept");
        assert!(keys.pending_geometry.len() <= 80, "pending bookkeeping stays bounded near the threshold");
        assert!(keys.force_full.len() <= 80, "force-full bookkeeping stays bounded near the threshold");
    }

    /// Visited-per-call is bounded by the popped window, and rotation wraps: a stale record queued behind 70
    /// matching keepers survives exactly four sweeps (4 × 16 visited entries, all keepers requeued behind it)
    /// and is retired by the fifth, when the window reaches it. Deterministic in visits, never wall-clock.
    #[test]
    fn prune_sweep_visits_are_bounded_and_wrap() {
        let ctx = Context::default();
        let thumbs = Thumbnails::<u32>::in_context(&ctx, "prune-bound-test", ThumbnailOptions::new());
        let geom = ThumbGeometry { side: 16, region: None };
        let rev = Revision::new(1);
        let image = ColorImage::filled([4, 4], Color32::GRAY);
        for key in 0..70u32 {
            thumbs.cache().put(&ctx, key, rev, image.clone());
            thumbs.record_resident_geometry(&key, rev, geom);
        }
        // The stale-tailed record: queued last, with no resident texture.
        {
            let mut keys = thumbs.keys.lock().unwrap_or_else(PoisonError::into_inner);
            keys.geometry.insert(999, (rev, geom));
            keys.queue_geometry(999, rev);
        }

        for _ in 0..4 {
            thumbs.prune_stale_geometry(&ctx);
        }
        {
            let keys = thumbs.keys.lock().unwrap_or_else(PoisonError::into_inner);
            assert!(keys.geometry.contains_key(&999), "64 visited entries cannot have reached the queued tail");
        }
        thumbs.prune_stale_geometry(&ctx);
        let keys = thumbs.keys.lock().unwrap_or_else(PoisonError::into_inner);
        assert!(!keys.geometry.contains_key(&999), "the fifth window reaches and retires the tail");
        for key in 0..70u32 {
            assert_eq!(keys.geometry.get(&key), Some(&(rev, geom)), "keeper {key} survives every rotation");
        }
    }

    /// Worklist entries for records removed by other paths are drained even while the map itself is under the
    /// sweep threshold, so the queues cannot grow without bound in a long session.
    #[test]
    fn prune_drains_stale_worklist_backlog_under_threshold() {
        let ctx = Context::default();
        let thumbs = Thumbnails::<u32>::in_context(&ctx, "prune-backlog-test", ThumbnailOptions::new());
        let rev = Revision::new(1);
        {
            let mut keys = thumbs.keys.lock().unwrap_or_else(PoisonError::into_inner);
            for key in 0..200u32 {
                keys.queue_geometry(key, rev);
            }
        }
        for _ in 0..20 {
            thumbs.prune_stale_geometry(&ctx);
        }
        let keys = thumbs.keys.lock().unwrap_or_else(PoisonError::into_inner);
        assert!(keys.geometry_queue.len() <= 64, "stale queue entries drained to the bounded slack");
    }

    /// Repeated marks/updates of an active key must not accumulate duplicate live worklist entries: sweeps
    /// requeue survivors whole, so duplicates would be requeued forever and the queue could never return to
    /// its slack bound. Membership is deduplicated on insert, including remove/reinsert at the same revision.
    #[test]
    fn prune_worklists_dedupe_repeated_marks_of_an_active_key() {
        let ctx = Context::default();
        let thumbs = Thumbnails::<u32>::in_context(&ctx, "prune-dedupe-test", ThumbnailOptions::new());
        let geom = ThumbGeometry { side: 16, region: None };
        let rev = Revision::new(1);
        let image = ColorImage::filled([4, 4], Color32::GRAY);
        for key in [42u32, 43, 44] {
            thumbs.cache().put(&ctx, key, rev, image.clone());
        }

        for _ in 0..500 {
            thumbs.record_resident_geometry(&42, rev, geom);
            thumbs.mark_force_full(&43);
            thumbs.record_pending_geometry(&44, rev, geom);
        }
        {
            let keys = thumbs.keys.lock().unwrap_or_else(PoisonError::into_inner);
            assert_eq!(keys.geometry_queue.len(), 1, "repeated geometry records queue once");
            assert_eq!(keys.full_queue.len(), 1, "repeated force-full marks queue once");
            assert_eq!(keys.pending_queue.len(), 1, "repeated pending records queue once");
        }

        // Remove/reinsert at the same revision still queues once.
        thumbs.clear_resident_geometry(&42);
        thumbs.record_resident_geometry(&42, rev, geom);
        thumbs.record_resident_geometry(&42, rev, geom);
        {
            let keys = thumbs.keys.lock().unwrap_or_else(PoisonError::into_inner);
            assert_eq!(keys.geometry_queue.len(), 1, "remove/reinsert at one revision queues once");
        }

        // Filler records put every map over the sweep threshold so the sweeps below actually run: resident
        // keepers plus texture-less stale geometry (records beyond the entry count), and settled pending.
        for key in 100..170u32 {
            thumbs.cache().put(&ctx, key, rev, image.clone());
            thumbs.record_resident_geometry(&key, rev, geom);
        }
        for key in 900..940u32 {
            thumbs.record_resident_geometry(&key, rev, geom);
        }
        for key in 500..650u32 {
            thumbs.record_pending_geometry(&key, Revision::new(999), geom);
        }
        for _ in 0..20 {
            thumbs.prune_stale_geometry(&ctx);
        }
        let keys = thumbs.keys.lock().unwrap_or_else(PoisonError::into_inner);
        assert_eq!(keys.geometry_queue.len(), keys.geometry.len(), "no duplicate geometry entries survive repeated sweeps of active keys");
        assert_eq!(keys.pending_queue.len(), keys.pending_geometry.len(), "no duplicate pending entries survive");
        assert!(keys.full_queue.len() <= 1, "force-full queue stays bounded under repeated sweeps");
        assert_eq!(keys.geometry.get(&42), Some(&(rev, geom)), "active geometry survives the sweeps");
        assert!(keys.force_full.contains(&43), "resident-backed force-full survives the sweeps");
        assert_eq!(keys.geometry.get(&44), Some(&(rev, geom)), "settled pending promoted to geometry");
        assert!(!keys.pending_geometry.contains_key(&44), "promoted pending record is gone");
    }
}
