//! A picture that failed to load is asked for again only when its revision changes; inline renders keep to the
//! pass's budget; a store reports to its ledger and makes room when asked.

use craft_host::queue::Cancel;
use craft_host::{InlineJobs, Jobs, ManualJobs};
use craft_ui::primitives::textures::{TextureLedger, ThumbRender, ThumbRequest, ThumbSource, ThumbnailOptions, Thumbnails};
use craft_ui::primitives::{
    LoadFailure, LoadResult, LoadedPicture, LoaderOptions, Priority, Revision, TextureBudget, TextureLoader, TextureState, TextureStore,
    TextureStoreOptions,
};
use craft_ui::testing::{Fixture, Frames, hold_job_wakes, trial, wake_after_cleanup};
use egui::epaint::ClippedShape;
use egui::{Color32, ColorImage, Context, FullOutput, TextureId};
use std::any::Any;
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock, Weak, mpsc};
use std::time::Duration;

/// The frames the failed revision is asked for after its failure is stored.
const ASKED_AGAIN: usize = 4;

fn loader_with(ctx: &Context, lanes: usize, uploads: usize) -> (TextureLoader<u32>, Arc<ManualJobs>) {
    let jobs = Arc::new(ManualJobs::new());
    let budget = TextureBudget::new(usize::MAX, usize::MAX).uploads(uploads, usize::MAX);
    let options = LoaderOptions::new().store(TextureStoreOptions::thumbnails().budget(budget)).lanes(lanes).jobs(jobs.clone());
    (TextureLoader::in_context(ctx, "loader", options), jobs)
}

/// A job that counts its run in `runs` and fails, as a page that cannot render does.
fn failing(runs: &Arc<AtomicUsize>) -> impl FnOnce(&Cancel) -> LoadResult + Send + 'static {
    let runs = Arc::clone(runs);
    move |_| {
        runs.fetch_add(1, Ordering::Relaxed);
        Err(LoadFailure::Unreadable)
    }
}

/// One frame in which `run` asks the loader.
fn frame(frames: &mut Frames, run: impl FnOnce()) {
    let mut run = Some(run);
    frames.frame(Vec::new(), |_| {
        if let Some(run) = run.take() {
            run();
        }
    });
}

/// Recorded paint as a renderer gets it: whether it has the image of the font texture, and the shapes.
fn rendered(paint: Option<FullOutput>) -> (bool, Vec<ClippedShape>) {
    let mut paint = paint.expect("the frames record their paint");
    let font = paint.textures_delta.set.contains_key(&TextureId::default());
    paint.textures_delta.clear();
    (font, paint.shapes)
}

/// A frame whose shapes a test reads stays recorded with the textures it needs, as one that nobody reads.
#[trial]
fn reading_the_shapes_of_a_frame_keeps_the_recorded_paint() {
    let recorded = || {
        let mut fixture = Fixture::new(|ui| {
            ui.label("Recorded");
        });
        fixture.record_paint().frame(Vec::new());
        fixture
    };
    let wanted = rendered(recorded().frame(Vec::new()).take_paint());
    assert!(wanted.0 && !wanted.1.is_empty(), "the frames paint a text with the font texture");
    type Read = (&'static str, fn(&mut Fixture) -> usize);
    let reads: [Read; 3] = [
        ("frame_shapes", |fixture| fixture.frame_shapes().len()),
        ("frame_shapes_with", |fixture| fixture.frame_shapes_with(Vec::new()).len()),
        ("frame_clipped_shapes", |fixture| fixture.frame_clipped_shapes().len()),
    ];
    for (name, read) in reads {
        let mut fixture = recorded();
        assert!(read(&mut fixture) > 0, "{name}");
        assert!(rendered(fixture.take_paint()) == wanted, "{name} keeps the paint");
    }

    let mut frames = Frames::new();
    let dot = egui::Shape::circle_filled(egui::pos2(20.0, 20.0), 5.0, egui::Color32::RED);
    frames.record_paint();
    frames.frame(Vec::new(), |ui| {
        ui.label("Recorded");
    });
    let read = frames.frame_shapes(|ui| {
        ui.painter().add(dot.clone());
    });
    assert!(read.contains(&dot));
    let (font, shapes) = rendered(frames.take_paint());
    assert!(font, "Frames::frame_shapes keeps the textures of the frame before");
    assert!(shapes.iter().any(|clipped| clipped.shape == dot), "Frames::frame_shapes records its frame");
}

/// Reading the shapes of a frame does not start a recording.
#[trial]
fn reading_the_shapes_of_a_frame_records_nothing_for_later() {
    let mut fixture = Fixture::new(|ui| {
        ui.label("Not recorded");
    });
    assert!(!fixture.frame_clipped_shapes().is_empty());
    assert!(fixture.frame(Vec::new()).take_paint().is_none());
}

/// A page whose picture fails is not made again on every frame that shows it: the store keeps the failure for the
/// revision that failed, so asking for that revision queues no job. A new revision is missing, not failed, and is
/// made once.
#[trial]
fn a_failed_thumbnail_is_asked_again_only_after_its_revision_changes() {
    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    let (loader, jobs) = loader_with(&ctx, 1, 16);
    let runs = Arc::new(AtomicUsize::new(0));
    let ask = |revision: u64| loader.request(&ctx, &1, Revision::new(revision), Priority::VISIBLE, || failing(&runs));

    frame(&mut frames, || {
        ask(1);
    });
    jobs.run_all();
    assert_eq!(runs.load(Ordering::Relaxed), 1, "the first ask makes the picture");

    for _ in 0..ASKED_AGAIN {
        let state = Cell::new(TextureState::Missing);
        frame(&mut frames, || state.set(ask(1)));
        jobs.run_all();
        let state = state.into_inner();
        assert!(matches!(state, TextureState::Failed { .. }), "the failed revision shows its failure: {state:?}");
    }
    assert_eq!(runs.load(Ordering::Relaxed), 1, "the failed revision is not made again");
    assert_eq!(loader.cache().state(&ctx, &1, Revision::new(2)), TextureState::Missing, "a later revision is missing, not failed");

    frame(&mut frames, || {
        ask(2);
    });
    jobs.run_all();
    frame(&mut frames, || {
        ask(2);
    });
    jobs.run_all();
    assert_eq!(runs.load(Ordering::Relaxed), 2, "a new revision is made once");
}

/// Recorded frames that nobody takes keep the images the last frame can draw, and only the ids of the textures freed
/// before it.
#[trial]
fn recorded_frames_drop_the_images_of_textures_freed_before_the_last_frame() {
    const FRAMES: usize = 500;
    let load = |ui: &egui::Ui| ui.ctx().load_texture("replaced", ColorImage::filled([2, 2], Color32::WHITE), egui::TextureOptions::LINEAR);
    let mut frames = Frames::new();
    frames.record_paint();
    let mut shown = None;
    let mut ids = Vec::new();
    for _ in 0..FRAMES {
        frames.frame(Vec::new(), |ui| {
            let texture = load(ui);
            ids.push(texture.id());
            shown = Some(texture);
        });
    }
    let mut paint = frames.take_paint().expect("the frames record their paint");
    let waiting: Vec<_> = ids.iter().filter(|id| paint.textures_delta.set.contains_key(*id)).collect();
    let freed = ids.iter().filter(|id| paint.textures_delta.free.contains(*id)).count();
    paint.textures_delta.clear();
    assert_eq!(waiting, ids[ids.len() - 2..].iter().collect::<Vec<_>>(), "the last frame's texture and the one it replaced");
    assert_eq!(freed, ids.len() - 1, "the renderer is told of every freed texture");

    let mut dropped = None;
    frames.frame(Vec::new(), |ui| dropped = Some(load(ui).id()));
    let mut paint = frames.take_paint().expect("the frames record their paint");
    let kept = dropped.is_some_and(|id| paint.textures_delta.set.contains_key(&id));
    let freed = dropped.is_some_and(|id| paint.textures_delta.free.contains(&id));
    paint.textures_delta.clear();
    assert!(kept, "a texture freed in the last frame keeps its image, which that frame can draw");
    assert!(freed, "the renderer is told to free the texture created and dropped in the last frame");
}

/// A source whose every picture is a `Later` job that counts its run.
struct CountingLater(Arc<AtomicUsize>);

impl ThumbSource<u32> for CountingLater {
    fn revision(&self, _key: &u32, _request: &ThumbRequest) -> Revision {
        Revision::new(1)
    }

    fn render(&self, _key: &u32, _request: &ThumbRequest) -> ThumbRender {
        let runs = Arc::clone(&self.0);
        ThumbRender::Later(Box::new(move |_| {
            runs.fetch_add(1, Ordering::Relaxed);
            Ok(LoadedPicture::Blank)
        }))
    }
}

/// On a host whose jobs run inline (on the UI thread), a `Later` render is UI-thread work: one pass that asks for
/// many thumbnails runs no more of them than the pass's render budget, and the rest come in later passes.
#[trial]
fn inline_later_renders_keep_to_the_pass_render_budget() {
    const BUDGET: usize = 4;
    const ASKED: u32 = 40;
    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    let options = ThumbnailOptions::new().lanes(1).jobs(Arc::new(InlineJobs)).renders_per_pass(BUDGET);
    let thumbs = Thumbnails::<u32>::in_context(&ctx, "inline-budget", options);
    let runs = Arc::new(AtomicUsize::new(0));
    let source = CountingLater(Arc::clone(&runs));
    let request = ThumbRequest::for_cell(32.0, 1.0);
    let ask_all = || {
        for key in 0..ASKED {
            thumbs.state(&ctx, &source, &key, &request, Priority::VISIBLE);
        }
    };
    frame(&mut frames, ask_all);
    let first = runs.load(Ordering::Relaxed);
    assert!(first > 0 && first <= BUDGET, "one pass ran {first} inline renders against a budget of {BUDGET}");
    frame(&mut frames, ask_all);
    assert!(runs.load(Ordering::Relaxed) > first, "the next pass renders more of the rest");
}

#[derive(Clone, Copy)]
enum RenderMode {
    Ready,
    Later,
    Blank,
    Failure,
}

struct LeasedThumb {
    revision: u64,
    lease: Option<Arc<dyn Any + Send + Sync>>,
    mode: RenderMode,
    runs: Arc<AtomicUsize>,
}

impl LeasedThumb {
    fn new(revision: u64, mode: RenderMode) -> (Self, Weak<()>) {
        let lease = Arc::new(());
        let weak = Arc::downgrade(&lease);
        (Self { revision, lease: Some(lease), mode, runs: Arc::new(AtomicUsize::new(0)) }, weak)
    }

    fn unleased(&self) -> Self {
        Self { revision: self.revision, lease: None, mode: self.mode, runs: Arc::clone(&self.runs) }
    }
}

impl ThumbSource<u32> for LeasedThumb {
    fn revision_guard(&self, _key: &u32, _request: &ThumbRequest) -> Option<Arc<dyn Any + Send + Sync>> {
        self.lease.clone()
    }

    fn revision(&self, _key: &u32, _request: &ThumbRequest) -> Revision {
        Revision::new(self.revision)
    }

    fn render(&self, _key: &u32, _request: &ThumbRequest) -> ThumbRender {
        let runs = Arc::clone(&self.runs);
        let mode = self.mode;
        let image = || ColorImage::filled([4, 4], Color32::WHITE);
        match mode {
            RenderMode::Ready => {
                runs.fetch_add(1, Ordering::Relaxed);
                ThumbRender::Ready(image())
            }
            RenderMode::Blank => {
                runs.fetch_add(1, Ordering::Relaxed);
                ThumbRender::Blank
            }
            RenderMode::Later | RenderMode::Failure => ThumbRender::Later(Box::new(move |_| {
                runs.fetch_add(1, Ordering::Relaxed);
                match mode {
                    RenderMode::Failure => Err(LoadFailure::Unreadable),
                    _ => Ok(LoadedPicture::Image(ColorImage::filled([4, 4], Color32::WHITE))),
                }
            })),
        }
    }
}

fn leased_thumbnails(ctx: &Context, lanes: usize, uploads: usize, entries: usize) -> (Thumbnails<u32>, Arc<ManualJobs>) {
    let jobs = Arc::new(ManualJobs::new());
    let budget = TextureBudget::new(usize::MAX, entries).uploads(uploads, usize::MAX);
    let options = ThumbnailOptions::new().store(TextureStoreOptions::thumbnails().budget(budget)).lanes(lanes).jobs(jobs.clone());
    (Thumbnails::in_context(ctx, "leased-thumbnails", options), jobs)
}

fn thumb_frame(frames: &mut Frames, thumbnails: &Thumbnails<u32>, source: &LeasedThumb, key: u32) -> TextureState {
    let mut state = TextureState::Missing;
    frames.frame(Vec::new(), |ui| {
        state = thumbnails.state(ui.ctx(), source, &key, &ThumbRequest::for_cell(32.0, 1.0), Priority::VISIBLE);
    });
    state
}

/// A measuring run can ask at a size the real run never shows, so it neither renders nor queues: the real run does,
/// once.
#[trial]
fn a_measuring_run_renders_and_queues_nothing() {
    for mode in [RenderMode::Ready, RenderMode::Later] {
        let mut frames = Frames::new();
        let ctx = frames.ctx.clone();
        let (thumbnails, jobs) = leased_thumbnails(&ctx, 1, 16, usize::MAX);
        let (source, _lease) = LeasedThumb::new(1, mode);
        frames.frame(Vec::new(), |ui| {
            let asked = || thumbnails.state(ui.ctx(), &source, &1, &ThumbRequest::for_cell(32.0, 1.0), Priority::VISIBLE);
            let state = craft_ui::testing::measuring_run(ui.ctx(), asked);
            assert!(matches!(state, TextureState::Loading { .. }), "a measuring run gets the stand-in");
        });
        jobs.run_all();
        assert_eq!(source.runs.load(Ordering::Relaxed), 0, "nothing rendered for the measuring run");
        thumb_frame(&mut frames, &thumbnails, &source, 1);
        jobs.run_all();
        assert_eq!(source.runs.load(Ordering::Relaxed), 1, "the real run renders the picture once");
    }
}

/// A lease follows the rendered revision, including cached empty and failed answers. A new pending revision
/// must keep both its own identity and the old picture's identity until the replacement lands.
#[trial]
fn revision_leases_survive_pending_results_cache_and_stand_ins_until_replacement() {
    for mode in [RenderMode::Ready, RenderMode::Later, RenderMode::Blank, RenderMode::Failure] {
        let mut frames = Frames::new();
        let ctx = frames.ctx.clone();
        let (thumbnails, jobs) = leased_thumbnails(&ctx, 1, 16, usize::MAX);
        let (source, first_weak) = LeasedThumb::new(1, mode);
        let unleased = source.unleased();
        thumb_frame(&mut frames, &thumbnails, &source, 1);
        drop(source);
        assert!(first_weak.upgrade().is_some(), "a pending or cached revision owns its lease without its source");
        jobs.run_all();
        assert!(first_weak.upgrade().is_some(), "a completed job waiting in the queue still references its revision");
        let settled = thumb_frame(&mut frames, &thumbnails, &unleased, 1);
        assert!(!matches!(settled, TextureState::Missing | TextureState::Loading { .. }));
        let runs = unleased.runs.load(Ordering::Relaxed);
        thumb_frame(&mut frames, &thumbnails, &unleased, 1);
        assert_eq!(unleased.runs.load(Ordering::Relaxed), runs, "a cached answer is not rendered again");
        assert!(first_weak.upgrade().is_some(), "a cache hit with no new lease keeps the original lease");

        let (replacement, replacement_weak) = LeasedThumb::new(2, RenderMode::Later);
        let replacement_unleased = replacement.unleased();
        let waiting = thumb_frame(&mut frames, &thumbnails, &replacement, 1);
        if matches!(settled, TextureState::Ready(_)) {
            assert_eq!(waiting.shown(), settled.shown(), "the pending revision displays the old picture");
        }
        drop(replacement);
        assert!(first_weak.upgrade().is_some(), "the old revision stays reserved while serving as a stand-in");
        assert!(replacement_weak.upgrade().is_some(), "the replacement job reserves its own revision");
        jobs.run_all();
        assert!(matches!(thumb_frame(&mut frames, &thumbnails, &replacement_unleased, 1), TextureState::Ready(_)));
        assert!(first_weak.upgrade().is_none(), "replacement releases the old revision");
        assert!(replacement_weak.upgrade().is_some(), "the installed revision keeps the job's lease");
        thumbnails.cache().forget(&ctx, &1);
        assert!(replacement_weak.upgrade().is_none(), "removal releases the installed revision");
    }
}

/// Completing work between two passes must not drain the queue twice in a frame or upload the same revision
/// again. Both worker and inline queues carry the lease from the pending pass to the cached picture.
#[trial]
fn a_rerun_pass_keeps_pending_revision_leases_without_repeating_queue_work() {
    for lanes in [0, 1] {
        let mut frames = Frames::new();
        let ctx = frames.ctx.clone();
        let (thumbnails, jobs) = leased_thumbnails(&ctx, lanes, 1, usize::MAX);
        let (source, weak) = LeasedThumb::new(1, RenderMode::Later);
        let unleased = source.unleased();
        let rerun = Cell::new(true);
        frames.frame(Vec::new(), |ui| {
            let state = thumbnails.state(ui.ctx(), &source, &1, &ThumbRequest::for_cell(32.0, 1.0), Priority::VISIBLE);
            assert!(matches!(state, TextureState::Loading { .. }), "a frame's rerun cannot consume a newly finished result");
            if rerun.replace(false) {
                if lanes > 0 {
                    jobs.run_all();
                }
                ui.ctx().request_discard("the thumbnail stays pending across a rerun");
            }
        });
        drop(source);
        assert!(weak.upgrade().is_some(), "the rerun keeps the queued or finished revision reserved");
        assert!(matches!(thumb_frame(&mut frames, &thumbnails, &unleased, 1), TextureState::Ready(_)));
        assert!(weak.upgrade().is_some(), "the installed revision keeps the lease");
        thumbnails.cache().clear(&ctx);
        assert!(weak.upgrade().is_none());
    }
}

/// Cancellation must release jobs that have not run and results deferred by the upload budget. Evicting an
/// unseen cached picture releases its identity too, while a visible picture remains protected.
#[trial]
fn cancelled_and_evicted_thumbnail_revisions_release_their_leases() {
    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    let (thumbnails, jobs) = leased_thumbnails(&ctx, 1, 1, 1);
    let (queued, queued_weak) = LeasedThumb::new(1, RenderMode::Later);
    thumb_frame(&mut frames, &thumbnails, &queued, 0);
    drop(queued);
    frames.idle(2, |_| {});
    let (first, first_weak) = LeasedThumb::new(2, RenderMode::Later);
    let (second, second_weak) = LeasedThumb::new(3, RenderMode::Later);
    frames.frame(Vec::new(), |ui| {
        for (key, source) in [(1, &first), (2, &second)] {
            thumbnails.state(ui.ctx(), source, &key, &ThumbRequest::for_cell(32.0, 1.0), Priority::VISIBLE);
        }
    });
    assert!(queued_weak.upgrade().is_none(), "a key unasked for in two frames loses its queued lease");
    let sources = [first.unleased(), second.unleased()];
    drop((first, second));
    jobs.run_all();
    assert!(first_weak.upgrade().is_some() && second_weak.upgrade().is_some(), "finished results hold both revisions");
    let mut states = [TextureState::Missing, TextureState::Missing];
    frames.frame(Vec::new(), |ui| {
        for (index, source) in sources.iter().enumerate() {
            states[index] = thumbnails.state(ui.ctx(), source, &(index as u32 + 1), &ThumbRequest::for_cell(32.0, 1.0), Priority::VISIBLE);
        }
    });
    let cached = states.iter().position(|state| matches!(state, TextureState::Ready(_))).expect("one result fits the upload allowance");
    let deferred =
        states.iter().position(|state| matches!(state, TextureState::Loading { .. })).expect("the other result waits for upload allowance");
    let leases = [first_weak, second_weak];
    assert!(leases[deferred].upgrade().is_some(), "a deferred result retains its revision");
    frames.idle(2, |_| {});
    // Holding prevents a new render while the loader discards the unasked-for deferred result.
    thumbnails.hold(true);
    let probe = LeasedThumb { revision: 4, lease: None, mode: RenderMode::Ready, runs: Arc::new(AtomicUsize::new(0)) };
    thumb_frame(&mut frames, &thumbnails, &probe, 3);
    assert!(leases[deferred].upgrade().is_none(), "an unasked-for deferred result is cancelled");
    assert!(leases[cached].upgrade().is_some(), "cancelling another result keeps the cached picture's lease");
    thumbnails.hold(false);
    let (visible, visible_weak) = LeasedThumb::new(5, RenderMode::Ready);
    thumb_frame(&mut frames, &thumbnails, &visible, 3);
    drop(visible);
    assert!(leases[cached].upgrade().is_none(), "the entry budget evicts the old unseen picture and its lease");
    assert!(visible_weak.upgrade().is_some(), "the visible replacement stays protected");
    thumbnails.cache().retain(&ctx, |_| false);
    assert!(visible_weak.upgrade().is_none(), "retaining no entries releases the last lease");
}

/// A completed old job can still be in the queue when a new revision is requested in the same frame. Its lease
/// must leave with the discarded result rather than being attached to the newer picture.
#[trial]
fn a_superseded_pending_result_releases_its_own_revision_lease() {
    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    let (thumbnails, jobs) = leased_thumbnails(&ctx, 1, 16, usize::MAX);
    let (old, old_weak) = LeasedThumb::new(1, RenderMode::Later);
    let (new, new_weak) = LeasedThumb::new(2, RenderMode::Later);
    frames.frame(Vec::new(), |ui| {
        let request = ThumbRequest::for_cell(32.0, 1.0);
        thumbnails.state(ui.ctx(), &old, &1, &request, Priority::VISIBLE);
        jobs.run_all();
        thumbnails.state(ui.ctx(), &new, &1, &request, Priority::VISIBLE);
    });
    let unleased = new.unleased();
    drop((old, new));
    jobs.run_all();
    assert!(old_weak.upgrade().is_some(), "a result awaiting examination still references its revision");
    assert!(matches!(thumb_frame(&mut frames, &thumbnails, &unleased, 1), TextureState::Ready(_)));
    assert!(old_weak.upgrade().is_none(), "discarding a superseded result releases its identity");
    assert!(new_weak.upgrade().is_some(), "only the installed revision retains a lease");
    thumbnails.cache().clear(&ctx);
    assert!(new_weak.upgrade().is_none());
}

/// An app's count of texture memory: what the store last reported, and whether the app asks for room.
#[derive(Default)]
struct Ledger {
    held: AtomicUsize,
    evict: AtomicBool,
}

impl TextureLedger for Ledger {
    fn held(&self, bytes: usize) {
        self.held.store(bytes, Ordering::Relaxed);
    }

    fn evict_requested(&self) -> bool {
        self.evict.load(Ordering::Relaxed)
    }
}

/// The app's ledger always holds what the store holds; while it asks for room, the store keeps only what the last
/// frame showed, without making it again.
#[trial]
fn the_store_reports_held_bytes_to_its_ledger_and_drops_unseen_entries_when_asked() {
    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    let ledger = Arc::new(Ledger::default());
    let options = ThumbnailOptions::new().lanes(1).jobs(Arc::new(ManualJobs::new())).ledger(ledger.clone());
    let thumbnails = Thumbnails::in_context(&ctx, "ledger", options);
    let source = LeasedThumb { revision: 1, lease: None, mode: RenderMode::Ready, runs: Arc::new(AtomicUsize::new(0)) };
    let held = || ledger.held.load(Ordering::Relaxed);
    let stored = || thumbnails.cache().statistics(&ctx);

    let mut last = held();
    for key in 1..=3 {
        assert!(matches!(thumb_frame(&mut frames, &thumbnails, &source, key), TextureState::Ready(_)));
        assert!(held() > last, "a put grows the ledger's count");
        assert_eq!(held(), stored().bytes, "the ledger holds what the store holds");
        last = held();
    }
    assert_eq!(stored().entries, 3, "without a request, nothing within the budget leaves");

    ledger.evict.store(true, Ordering::Relaxed);
    let runs = source.runs.load(Ordering::Relaxed);
    assert!(matches!(thumb_frame(&mut frames, &thumbnails, &source, 3), TextureState::Ready(_)), "the picture the last frame showed stays");
    assert_eq!(source.runs.load(Ordering::Relaxed), runs, "the kept picture is not made again");
    assert_eq!(stored().entries, 1, "the pictures the last frame did not show leave");
    assert!(held() < last, "the eviction shrinks the ledger's count");
    assert_eq!(held(), stored().bytes, "the ledger holds what is left");

    thumbnails.cache().forget(&ctx, &3);
    assert_eq!(held(), stored().bytes, "a forget reports what is left");
    assert_eq!(stored().entries, 0, "nothing is left after the last picture goes");
}

/// Removing a document's thumbnails frees its picture and its queued, finished and upload-deferred work, tells the
/// ledger that nothing is held, and leaves the other salts alone. The same salt then starts over with new options.
#[trial]
fn removing_thumbnails_frees_the_store_and_its_jobs_and_the_salt_starts_over() {
    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    let ledger = Arc::new(Ledger::default());
    let jobs = Arc::new(ManualJobs::new());
    let options = |entries: usize, jobs: &Arc<ManualJobs>| {
        let budget = TextureBudget::new(usize::MAX, entries).uploads(1, usize::MAX);
        ThumbnailOptions::new().store(TextureStoreOptions::thumbnails().budget(budget)).lanes(1).jobs(jobs.clone())
    };
    let closed = Thumbnails::<u32>::in_context(&ctx, ("document", 1), options(100, &jobs).ledger(ledger.clone()));
    let open = Thumbnails::<u32>::in_context(&ctx, ("document", 2), options(100, &jobs));
    let (shown, _) = LeasedThumb::new(1, RenderMode::Ready);
    assert!(matches!(thumb_frame(&mut frames, &open, &shown, 0), TextureState::Ready(_)));

    let (sources, leases): (Vec<_>, Vec<_>) = [RenderMode::Ready, RenderMode::Later, RenderMode::Later, RenderMode::Later, RenderMode::Later]
        .map(|mode| LeasedThumb::new(1, mode))
        .into_iter()
        .unzip();
    let ask = |frames: &mut Frames| {
        frames.frame(Vec::new(), |ui| {
            for (key, source) in (0..).zip(&sources) {
                closed.state(ui.ctx(), source, &key, &ThumbRequest::for_cell(32.0, 1.0), Priority::VISIBLE);
            }
        });
    };
    ask(&mut frames);
    for _ in 0..2 {
        assert!(jobs.run_next(), "two jobs finish");
    }
    // One of the two results is uploaded and the other is deferred by the allowance of one upload per frame.
    ask(&mut frames);
    assert!(jobs.run_next(), "a third job finishes and its result is not taken");
    let ran = || sources.iter().map(|source| source.runs.load(Ordering::Relaxed)).sum::<usize>();
    assert_eq!(ran(), 4, "one picture was made at once, three jobs ran and one waits");
    assert!(ledger.held.load(Ordering::Relaxed) > 0, "the ledger counts the pictures");
    closed.hold(true);
    drop((closed, sources));
    assert!(leases.iter().all(|lease| lease.upgrade().is_some()), "the store and its queue hold every revision");

    Thumbnails::<u32>::remove(&ctx, ("document", 1));
    assert!(leases.iter().all(|lease| lease.upgrade().is_none()), "nothing of the removed thumbnails is left");
    assert_eq!(ledger.held.load(Ordering::Relaxed), 0, "the ledger hears that nothing is held");
    assert_eq!(open.cache().statistics(&ctx).entries, 1, "another document keeps its pictures");

    let new_jobs = Arc::new(ManualJobs::new());
    let again = Thumbnails::<u32>::in_context(&ctx, ("document", 1), options(7, &new_jobs));
    assert_eq!(again.cache().options().budget.max_entries, 7, "the salt takes the new store options");
    assert_eq!(again.cache().statistics(&ctx).entries, 0, "the salt starts empty");
    let (later, _) = LeasedThumb::new(1, RenderMode::Later);
    thumb_frame(&mut frames, &again, &later, 1);
    assert!(new_jobs.run_next(), "the hold is gone and the job goes to the new host");
    assert!(matches!(thumb_frame(&mut frames, &again, &later, 1), TextureState::Ready(_)), "the new store shows its picture");
}

/// Removing thumbnails while a job of theirs waits lets go of the context, and removing a salt that has none does
/// nothing. A handle kept from before works again on an empty store.
#[trial]
fn a_removed_salt_lets_go_of_the_context_and_a_kept_handle_still_works() {
    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    let watch = freed_watch(&ctx);
    let (thumbnails, jobs) = leased_thumbnails(&ctx, 1, 16, usize::MAX);
    let (later, _) = LeasedThumb::new(1, RenderMode::Later);
    Thumbnails::<u32>::remove(&ctx, "never made");
    thumb_frame(&mut frames, &thumbnails, &later, 1);
    Thumbnails::<u32>::remove(&ctx, "leased-thumbnails");
    Thumbnails::<u32>::remove(&ctx, "leased-thumbnails");
    jobs.run_all();
    assert_eq!(later.runs.load(Ordering::Relaxed), 0, "the removed job never runs");

    thumb_frame(&mut frames, &thumbnails, &later, 1);
    jobs.run_all();
    assert!(matches!(thumb_frame(&mut frames, &thumbnails, &later, 1), TextureState::Ready(_)), "a kept handle makes its picture again");
    thumb_frame(&mut frames, &thumbnails, &later, 2);
    Thumbnails::<u32>::remove(&ctx, "leased-thumbnails");
    drop((ctx, frames));
    assert!(watch.upgrade().is_none(), "the kept handle and its queue do not hold the context");
}

/// Asks `thumbnails` for the keys from 0, one per source, in a frame.
fn ask_all(frames: &mut Frames, thumbnails: &Thumbnails<u32>, sources: &[LeasedThumb]) {
    frames.frame(Vec::new(), |ui| {
        for (key, source) in (0..).zip(sources) {
            thumbnails.state(ui.ctx(), source, &key, &ThumbRequest::for_cell(32.0, 1.0), Priority::VISIBLE);
        }
    });
}

/// A handle that is asked again after its salt was removed puts its waiting job and its deferred result where the next
/// removal finds them, also when the salt was made again in between: the handle then uses the new jobs.
#[trial]
fn a_second_removal_frees_the_work_of_a_kept_handle() {
    for made_again in [false, true] {
        let mut frames = Frames::new();
        let ctx = frames.ctx.clone();
        let (thumbnails, first_jobs) = leased_thumbnails(&ctx, 1, 1, usize::MAX);
        Thumbnails::<u32>::remove(&ctx, "leased-thumbnails");
        let again = made_again.then(|| leased_thumbnails(&ctx, 1, 1, usize::MAX));
        let jobs = again.as_ref().map_or(&first_jobs, |(_, new_jobs)| new_jobs);
        let (sources, leases): (Vec<_>, Vec<_>) = (0..3).map(|_| LeasedThumb::new(1, RenderMode::Later)).unzip();
        ask_all(&mut frames, &thumbnails, &sources);
        for _ in 0..2 {
            assert!(jobs.run_next(), "made again {made_again}: the salt's jobs make the pictures");
        }
        ask_all(&mut frames, &thumbnails, &sources);
        let ran: usize = sources.iter().map(|source| source.runs.load(Ordering::Relaxed)).sum();
        assert_eq!(ran, 2, "made again {made_again}: two jobs ran and one waits");
        drop(sources);
        assert_eq!(thumbnails.cache().statistics(&ctx).entries, 1, "made again {made_again}: the other result is deferred");
        let held = || leases.iter().filter(|lease| lease.upgrade().is_some()).count();
        assert_eq!(held(), 3, "made again {made_again}: every revision is held");
        Thumbnails::<u32>::remove(&ctx, "leased-thumbnails");
        assert_eq!(held(), 0, "made again {made_again}: the removal frees them while the handle lives");
    }
}

/// A handle whose salt was made again with jobs that run inline keeps to the render budget: its `Later` renders are
/// UI-thread work now, although the jobs it was made with ran elsewhere.
#[trial]
fn a_kept_handle_counts_inline_renders_of_the_new_jobs() {
    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    let options = || ThumbnailOptions::new().lanes(1).renders_per_pass(1);
    let kept = Thumbnails::<u32>::in_context(&ctx, "kept-inline", options().jobs(Arc::new(ManualJobs::new())));
    Thumbnails::<u32>::remove(&ctx, "kept-inline");
    let _again = Thumbnails::<u32>::in_context(&ctx, "kept-inline", options().jobs(Arc::new(InlineJobs)));
    let (sources, _leases): (Vec<_>, Vec<_>) = (0..3).map(|_| LeasedThumb::new(1, RenderMode::Later)).unzip();
    ask_all(&mut frames, &kept, &sources);
    let ran: usize = sources.iter().map(|source| source.runs.load(Ordering::Relaxed)).sum();
    assert_eq!(ran, 1, "one render fills the pass's budget");
}

/// How an [`AsksWhenDropped`] asks.
#[derive(Clone)]
enum Asking {
    /// On the thread that drops the guard: the only one that may ask inside a frame.
    Here,
    /// On a second thread, so a lock held by the thread that drops the guard fails the test in place of hanging it.
    Elsewhere,
    /// Like `Elsewhere`, and the new job has finished before the destructor returns.
    ElsewhereAndRun(Arc<ManualJobs>),
}

/// The revision guard of an [`AsksAgain`] source: its destructor asks the same thumbnails for `key` again and reports
/// whether the answer came.
struct AsksWhenDropped {
    ctx: Context,
    thumbnails: Thumbnails<u32>,
    key: u32,
    answered: mpsc::Sender<bool>,
    asking: Asking,
}

impl Drop for AsksWhenDropped {
    fn drop(&mut self) {
        let (ctx, thumbnails, key) = (self.ctx.clone(), self.thumbnails.clone(), self.key);
        let ask = move || {
            let (source, _) = LeasedThumb::new(2, RenderMode::Later);
            let state = thumbnails.state(&ctx, &source, &key, &ThumbRequest::for_cell(32.0, 1.0), Priority::VISIBLE);
            matches!(state, TextureState::Loading { .. })
        };
        let answered = if let Asking::Here = self.asking {
            ask()
        } else {
            let (answer, answers) = mpsc::channel();
            std::thread::spawn(move || answer.send(ask()));
            answers.recv_timeout(CANCEL_TIMEOUT) == Ok(true)
        };
        if let Asking::ElsewhereAndRun(jobs) = &self.asking
            && answered
        {
            jobs.run_all();
        }
        let _ = self.answered.send(answered);
    }
}

/// A source of `Later` pictures whose guard is an [`AsksWhenDropped`].
struct AsksAgain {
    ctx: Context,
    thumbnails: Thumbnails<u32>,
    answered: mpsc::Sender<bool>,
    asking: Asking,
}

impl ThumbSource<u32> for AsksAgain {
    fn revision_guard(&self, key: &u32, _request: &ThumbRequest) -> Option<Arc<dyn Any + Send + Sync>> {
        let (ctx, thumbnails) = (self.ctx.clone(), self.thumbnails.clone());
        Some(Arc::new(AsksWhenDropped { ctx, thumbnails, key: *key, answered: self.answered.clone(), asking: self.asking.clone() }))
    }

    fn revision(&self, _key: &u32, _request: &ThumbRequest) -> Revision {
        Revision::new(1)
    }

    fn render(&self, _key: &u32, _request: &ThumbRequest) -> ThumbRender {
        ThumbRender::Later(Box::new(|_| Ok(LoadedPicture::Image(ColorImage::filled([4, 4], Color32::WHITE)))))
    }
}

/// `remove` and `retain` drop the guards of a stored picture, a deferred result and a waiting job with no lock held: a
/// guard whose destructor asks the same thumbnails again gets its answer, and the pictures it asked for arrive, also
/// when their jobs finish while the call still runs.
#[trial]
fn a_revision_guard_can_ask_the_thumbnails_again_when_it_is_dropped() {
    type DropsAll = fn(&Context, &Thumbnails<u32>);
    let ways: [(&str, DropsAll); 2] =
        [("remove", |ctx, _| Thumbnails::<u32>::remove(ctx, "leased-thumbnails")), ("retain", |ctx, thumbnails| thumbnails.retain(ctx, |_| false))];
    for ((way, drops_all), finish_at_once) in ways.into_iter().flat_map(|way| [(way, false), (way, true)]) {
        let way = format!("{way}, finished at once: {finish_at_once}");
        let mut frames = Frames::new();
        let ctx = frames.ctx.clone();
        let (thumbnails, jobs) = leased_thumbnails(&ctx, 1, 1, usize::MAX);
        let (answered, answers) = mpsc::channel();
        let asking = if finish_at_once { Asking::ElsewhereAndRun(Arc::clone(&jobs)) } else { Asking::Elsewhere };
        let source = AsksAgain { ctx: ctx.clone(), thumbnails: thumbnails.clone(), answered, asking };
        let ask = |frames: &mut Frames| {
            frame(frames, || {
                for key in 0..3 {
                    thumbnails.state(&ctx, &source, &key, &ThumbRequest::for_cell(32.0, 1.0), Priority::VISIBLE);
                }
            });
        };
        ask(&mut frames);
        for _ in 0..2 {
            assert!(jobs.run_next(), "{way}: two jobs finish");
        }
        ask(&mut frames);
        assert_eq!(answers.try_iter().count(), 0, "{way}: every guard is held");

        drops_all(&ctx, &thumbnails);
        assert_eq!(answers.try_iter().collect::<Vec<_>>(), [true; 3], "{way}: each guard asks again and is answered");
        jobs.run_all();
        let again: Vec<_> = (0..3).map(|_| LeasedThumb::new(2, RenderMode::Later).0).collect();
        // One picture is uploaded per frame, and the guards asked under the number of the first of these frames.
        for _ in 0..4 {
            ask_all(&mut frames, &thumbnails, &again);
        }
        assert_eq!(thumbnails.cache().statistics(&ctx).entries, 3, "{way}: the pictures the guards asked for arrive");
        assert_eq!(again.iter().map(|source| source.runs.load(Ordering::Relaxed)).sum::<usize>(), 0, "{way}: no job is made twice");
    }
}

/// A ledger that asks the thumbnails it counts for a picture when they hold nothing any more.
#[derive(Default)]
struct AsksWhenEmpty {
    asks: OnceLock<(Context, Thumbnails<u32>)>,
}

impl TextureLedger for AsksWhenEmpty {
    fn held(&self, bytes: usize) {
        if let Some((ctx, thumbnails)) = self.asks.get().filter(|_| bytes == 0) {
            let (source, _) = LeasedThumb::new(1, RenderMode::Later);
            thumbnails.state(ctx, &source, &7, &ThumbRequest::for_cell(32.0, 1.0), Priority::VISIBLE);
        }
    }

    fn evict_requested(&self) -> bool {
        false
    }
}

/// A picture that the ledger asks for while the thumbnails are removed arrives as one that a guard asks for does.
#[trial]
fn a_ledger_can_ask_the_thumbnails_again_when_they_are_removed() {
    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    let (jobs, ledger) = (Arc::new(ManualJobs::new()), Arc::new(AsksWhenEmpty::default()));
    let options = ThumbnailOptions::new().lanes(1).jobs(jobs.clone()).ledger(ledger.clone());
    let thumbnails = Thumbnails::<u32>::in_context(&ctx, "asking-ledger", options);
    let (shown, _) = LeasedThumb::new(1, RenderMode::Ready);
    assert!(matches!(thumb_frame(&mut frames, &thumbnails, &shown, 1), TextureState::Ready(_)));
    assert!(ledger.asks.set((ctx.clone(), thumbnails.clone())).is_ok());

    Thumbnails::<u32>::remove(&ctx, "asking-ledger");
    jobs.run_all();
    let (again, _) = LeasedThumb::new(1, RenderMode::Later);
    // The first of these frames takes the finished picture.
    thumb_frame(&mut frames, &thumbnails, &again, 7);
    let state = thumb_frame(&mut frames, &thumbnails, &again, 7);
    assert!(matches!(state, TextureState::Ready(_)), "the picture the ledger asked for arrives: {state:?}");
    assert_eq!(again.runs.load(Ordering::Relaxed), 0, "its job is not made twice");
}

/// A revision guard whose destructor makes the thumbnails of a removed salt again and stores a picture there.
struct MakesAgain {
    ctx: Context,
    ledger: Arc<Ledger>,
}

impl Drop for MakesAgain {
    fn drop(&mut self) {
        let options = ThumbnailOptions::new().lanes(1).jobs(Arc::new(ManualJobs::new())).ledger(self.ledger.clone());
        let thumbnails = Thumbnails::<u32>::in_context(&self.ctx, "made-in-drop", options);
        let (source, _) = LeasedThumb::new(2, RenderMode::Ready);
        thumbnails.state(&self.ctx, &source, &7, &ThumbRequest::for_cell(32.0, 1.0), Priority::VISIBLE);
    }
}

/// A source of one `Later` picture whose guard is a [`MakesAgain`].
struct MakesAgainThumb(Cell<Option<MakesAgain>>);

impl ThumbSource<u32> for MakesAgainThumb {
    fn revision_guard(&self, _key: &u32, _request: &ThumbRequest) -> Option<Arc<dyn Any + Send + Sync>> {
        self.0.take().map(|guard| Arc::new(guard) as Arc<dyn Any + Send + Sync>)
    }

    fn revision(&self, _key: &u32, _request: &ThumbRequest) -> Revision {
        Revision::new(1)
    }

    fn render(&self, _key: &u32, _request: &ThumbRequest) -> ThumbRender {
        ThumbRender::Later(Box::new(|_| Ok(LoadedPicture::Blank)))
    }
}

/// `remove` keeps the thumbnails that the guard of a dropped job makes under the same salt: their picture, and the
/// ledger, which hears what the new store holds after it heard that the removed one holds nothing.
#[trial]
fn thumbnails_made_again_by_a_dropped_guard_outlive_the_removal() {
    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    let ledger = Arc::new(Ledger::default());
    let jobs = Arc::new(ManualJobs::new());
    let thumbnails = Thumbnails::<u32>::in_context(&ctx, "made-in-drop", ThumbnailOptions::new().lanes(1).jobs(jobs).ledger(ledger.clone()));
    let (shown, _) = LeasedThumb::new(1, RenderMode::Ready);
    thumb_frame(&mut frames, &thumbnails, &shown, 0);
    let source = MakesAgainThumb(Cell::new(Some(MakesAgain { ctx: ctx.clone(), ledger: ledger.clone() })));
    frame(&mut frames, || {
        thumbnails.state(&ctx, &source, &1, &ThumbRequest::for_cell(32.0, 1.0), Priority::VISIBLE);
    });

    Thumbnails::<u32>::remove(&ctx, "made-in-drop");
    let held = thumbnails.cache().statistics(&ctx);
    assert_eq!(held.entries, 1, "the picture stored by the guard stays");
    assert!(held.bytes > 0, "it holds bytes");
    assert_eq!(ledger.held.load(Ordering::Relaxed), held.bytes, "the ledger hears what the new store holds");
    thumbnails.cache().clear(&ctx);
    assert_eq!(ledger.held.load(Ordering::Relaxed), 0, "the new store still reports to it");
}

/// Asks for a picture and returns what shows now.
type Ask = Arc<dyn Fn() -> TextureState + Send + Sync>;

/// A job host that runs nothing and asks for a picture when it is dropped.
struct AsksWhenHostDropped(Ask);

impl Jobs for AsksWhenHostDropped {
    fn spawn(&self, _name: &str, _job: Box<dyn FnOnce() + Send>) {}
}

impl Drop for AsksWhenHostDropped {
    fn drop(&mut self) {
        (self.0)();
    }
}

/// The thumbnails of a standalone loader's salt ignore the job host of their options, but hold it. When `remove` drops
/// that host and its destructor asks for a picture under the salt, from thumbnails made again or from the kept loader,
/// the job stays, wakes the context when it ends, and its picture arrives.
#[trial]
fn a_picture_asked_for_by_a_dropped_job_host_outlives_the_removal() {
    const SALT: &str = "asked-in-host-drop";
    for kept_loader in [false, true] {
        let way = if kept_loader { "the kept loader" } else { "thumbnails made again" };
        let mut frames = Frames::new();
        let ctx = frames.ctx.clone();
        let jobs = Arc::new(ManualJobs::new());
        let loader = TextureLoader::<u32>::in_context(&ctx, SALT, LoaderOptions::new().lanes(1).jobs(jobs.clone()));
        let (source, _) = LeasedThumb::new(1, RenderMode::Later);
        let runs = Arc::clone(&source.runs);
        let ask: Ask = if kept_loader {
            let (ctx, runs) = (ctx.clone(), Arc::clone(&runs));
            Arc::new(move || {
                let runs = Arc::clone(&runs);
                loader.request(&ctx, &7, Revision::new(1), Priority::VISIBLE, || {
                    move |_: &Cancel| {
                        runs.fetch_add(1, Ordering::Relaxed);
                        Ok(LoadedPicture::Image(ColorImage::filled([4, 4], Color32::WHITE)))
                    }
                })
            })
        } else {
            let (ctx, jobs) = (ctx.clone(), jobs.clone());
            Arc::new(move || {
                let thumbnails = Thumbnails::<u32>::in_context(&ctx, SALT, ThumbnailOptions::new().lanes(1).jobs(jobs.clone()));
                thumbnails.state(&ctx, &source, &7, &ThumbRequest::for_cell(32.0, 1.0), Priority::VISIBLE)
            })
        };
        let host = Arc::new(AsksWhenHostDropped(Arc::clone(&ask)));
        drop(Thumbnails::<u32>::in_context(&ctx, SALT, ThumbnailOptions::new().jobs(host)));
        frames.idle(3, |_| {});

        Thumbnails::<u32>::remove(&ctx, SALT);
        assert!(!frames.repaint_requested(), "{way}: the job has not ended");
        jobs.run_all();
        assert_eq!(runs.load(Ordering::Relaxed), 1, "{way}: the job asked for by the destructor runs");
        assert!(frames.repaint_requested(), "{way}: its end asks for a pass");
        // The destructor asked under the number of the first of these frames, so the second one takes the result.
        let mut state = TextureState::Missing;
        for _ in 0..2 {
            frame(&mut frames, || state = ask());
        }
        assert!(matches!(state, TextureState::Ready(_)), "{way}: its picture arrives");
        assert_eq!(runs.load(Ordering::Relaxed), 1, "{way}: no job is made twice");
    }
}

/// Without lanes, a frame that drops the jobs nobody asked for runs one job right after. When a dropped guard asked for
/// its key again, that job is the new one, and its picture arrives.
#[trial]
fn a_picture_asked_for_by_a_dropped_guard_arrives_without_lanes() {
    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    let (thumbnails, _jobs) = leased_thumbnails(&ctx, 0, 16, usize::MAX);
    let (answered, answers) = mpsc::channel();
    let source = AsksAgain { ctx: ctx.clone(), thumbnails: thumbnails.clone(), answered, asking: Asking::Here };
    let (other, _) = LeasedThumb::new(1, RenderMode::Ready);
    frame(&mut frames, || {
        thumbnails.state(&ctx, &source, &0, &ThumbRequest::for_cell(32.0, 1.0), Priority::VISIBLE);
    });
    // The next frame that asks for anything is two frames later, so the job is dropped before it could run.
    for _ in 0..2 {
        frame(&mut frames, || {});
    }
    thumb_frame(&mut frames, &thumbnails, &other, 1);
    assert_eq!(answers.try_iter().collect::<Vec<_>>(), [true], "the dropped guard asks again and is answered");
    let (again, _) = LeasedThumb::new(2, RenderMode::Later);
    let mut state = TextureState::Missing;
    for _ in 0..3 {
        state = thumb_frame(&mut frames, &thumbnails, &again, 0);
    }
    assert!(matches!(state, TextureState::Ready(_)), "the picture arrives");
    assert_eq!(again.runs.load(Ordering::Relaxed), 0, "the job the guard asked for made it");
}

/// A standalone store or loader is removed with its salt and can start over with fresh options. A ledger whose store
/// held nothing hears nothing.
#[trial]
fn removing_thumbnails_removes_a_standalone_store_or_loader_and_an_empty_store_reports_nothing() {
    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    let store = |entries: usize| {
        TextureStore::<u32>::in_context(&ctx, "own-store", TextureStoreOptions::thumbnails().budget(TextureBudget::new(usize::MAX, entries)))
    };
    store(100).put_empty(&ctx, 1, Revision::new(1));
    Thumbnails::<u32>::remove(&ctx, "own-store");
    let again = store(7);
    assert_eq!((again.options().budget.max_entries, again.statistics(&ctx).entries), (7, 0), "the store starts over");

    let loader = |entries, jobs: &Arc<ManualJobs>| {
        let store = TextureStoreOptions::thumbnails().budget(TextureBudget::new(usize::MAX, entries));
        TextureLoader::<u32>::in_context(&ctx, "own-loader", LoaderOptions::new().store(store).lanes(1).jobs(jobs.clone()))
    };
    let jobs = Arc::new(ManualJobs::new());
    let first = loader(100, &jobs);
    let runs = Arc::new(AtomicUsize::new(0));
    let request = |loader: &TextureLoader<u32>, frames: &mut Frames| {
        frame(frames, || {
            loader.request(&ctx, &1, Revision::new(1), Priority::VISIBLE, || failing(&runs));
        });
    };
    request(&first, &mut frames);
    assert_eq!(jobs.waiting(), 1, "the standalone loader queues a job");
    Thumbnails::<u32>::remove(&ctx, "own-loader");
    jobs.run_all();
    assert_eq!(runs.load(Ordering::Relaxed), 0, "the removed loader's job never runs");

    let new_jobs = Arc::new(ManualJobs::new());
    let again = loader(7, &new_jobs);
    assert_eq!(again.cache().options().budget.max_entries, 7, "the loader takes the new store options");
    request(&again, &mut frames);
    assert!(new_jobs.run_next(), "the loader uses the new job host");
    assert_eq!(runs.load(Ordering::Relaxed), 1, "the new loader's job runs");

    let ledger = Arc::new(Ledger::default());
    let options = ThumbnailOptions::new().lanes(1).jobs(Arc::new(ManualJobs::new())).ledger(ledger.clone());
    Thumbnails::<u32>::in_context(&ctx, "empty", options);
    ledger.held.store(5, Ordering::Relaxed);
    Thumbnails::<u32>::remove(&ctx, "empty");
    assert_eq!(ledger.held.load(Ordering::Relaxed), 5, "nothing changed, so nothing is reported");
}

const CANCEL_TIMEOUT: Duration = Duration::from_secs(60);

/// The job reports that it started and whether it saw cancellation, then waits for release before returning a picture.
struct WaitsForCancel {
    started: mpsc::Sender<()>,
    cancelled: mpsc::Sender<bool>,
    released: Cell<Option<mpsc::Receiver<()>>>,
    lease: Arc<()>,
}

impl ThumbSource<u32> for WaitsForCancel {
    fn revision_guard(&self, _key: &u32, _request: &ThumbRequest) -> Option<Arc<dyn Any + Send + Sync>> {
        Some(Arc::clone(&self.lease) as Arc<dyn Any + Send + Sync>)
    }

    fn revision(&self, _key: &u32, _request: &ThumbRequest) -> Revision {
        Revision::new(1)
    }

    fn render(&self, _key: &u32, _request: &ThumbRequest) -> ThumbRender {
        let (started, cancelled) = (self.started.clone(), self.cancelled.clone());
        let released = self.released.take().expect("the source renders once");
        ThumbRender::Later(Box::new(move |cancel| {
            let _ = started.send(());
            let _ = cancelled.send(cancel.wait_timeout(CANCEL_TIMEOUT));
            released.recv_timeout(CANCEL_TIMEOUT).map_err(|_| LoadFailure::Unreadable)?;
            Ok(LoadedPicture::Image(ColorImage::filled([4, 4], Color32::WHITE)))
        }))
    }
}

/// Removing thumbnails cancels the running job and discards its picture while a handle keeps the queue alive.
#[trial]
fn removing_thumbnails_cancels_the_running_job_and_discards_its_picture() {
    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    let jobs = Arc::new(ManualJobs::new());
    let thumbnails = Thumbnails::<u32>::in_context(&ctx, "running", ThumbnailOptions::new().lanes(1).jobs(jobs.clone()));
    std::thread::scope(|scope| {
        let (started, starts) = mpsc::channel();
        let (cancelled, cancels) = mpsc::channel();
        // Dropping the sender on unwind unblocks the job before the scope joins it.
        let (release, released) = mpsc::channel();
        let lease = Arc::new(());
        let weak = Arc::downgrade(&lease);
        let source = WaitsForCancel { started, cancelled, released: Cell::new(Some(released)), lease };
        frame(&mut frames, || {
            thumbnails.state(&ctx, &source, &1, &ThumbRequest::for_cell(32.0, 1.0), Priority::VISIBLE);
        });
        drop(source);
        assert!(weak.upgrade().is_some(), "the queued job holds the revision lease");

        let job = scope.spawn(|| jobs.run_next());
        starts.recv_timeout(CANCEL_TIMEOUT).expect("the job starts");
        Thumbnails::<u32>::remove(&ctx, "running");
        assert_eq!(cancels.recv_timeout(CANCEL_TIMEOUT), Ok(true), "the running job is cancelled");
        release.send(()).expect("remove returned while the job waited for release");
        job.join().expect("the job finishes");
        assert!(weak.upgrade().is_none(), "the discarded picture releases the revision lease");
    });
    drop(thumbnails);
}

/// Stopping the queue releases both unpolled and upload-deferred results, but cached pictures keep their leases.
#[trial]
fn shutting_down_thumbnails_releases_result_leases_and_preserves_cached_leases() {
    for poll in [false, true] {
        let mut frames = Frames::new();
        let ctx = frames.ctx.clone();
        let (thumbnails, jobs) = leased_thumbnails(&ctx, 1, 1, usize::MAX);
        let (first, first_weak) = LeasedThumb::new(1, RenderMode::Later);
        let (second, second_weak) = LeasedThumb::new(2, RenderMode::Later);
        let sources = [first.unleased(), second.unleased()];
        frames.frame(Vec::new(), |ui| {
            for (key, source) in [(1, &first), (2, &second)] {
                thumbnails.state(ui.ctx(), source, &key, &ThumbRequest::for_cell(32.0, 1.0), Priority::VISIBLE);
            }
        });
        drop((first, second));
        jobs.run_all();
        let mut states = [TextureState::Missing, TextureState::Missing];
        if poll {
            frames.frame(Vec::new(), |ui| {
                for (index, source) in sources.iter().enumerate() {
                    states[index] = thumbnails.state(ui.ctx(), source, &(index as u32 + 1), &ThumbRequest::for_cell(32.0, 1.0), Priority::VISIBLE);
                }
            });
        }
        thumbnails.shutdown(std::time::Duration::ZERO);
        for (weak, state) in [first_weak, second_weak].iter().zip(states) {
            assert_eq!(weak.upgrade().is_some(), matches!(state, TextureState::Ready(_)), "only installed pictures keep a lease after shutdown");
        }
    }
}

/// A job that counts its run in `made` and makes a white picture.
fn picture(made: &Arc<AtomicUsize>) -> impl FnOnce(&Cancel) -> LoadResult + Send + 'static {
    let made = Arc::clone(made);
    move |_| {
        made.fetch_add(1, Ordering::Relaxed);
        Ok(LoadedPicture::Image(ColorImage::filled([4, 4], Color32::WHITE)))
    }
}

/// A job that panics is stored as a `Panicked` failure, not a key left loading, and the queue goes on: a picture asked
/// for beside it in the same frame and a later revision of the panicked key are still made.
#[trial]
fn a_panicking_job_is_a_panicked_failure_and_later_jobs_still_run() {
    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    let (loader, jobs) = loader_with(&ctx, 1, 16);
    let made = Arc::new(AtomicUsize::new(0));
    let ask_both = |states: &Cell<(TextureState, TextureState)>| {
        let panicking = loader.request(&ctx, &1, Revision::new(1), Priority::VISIBLE, || {
            |_: &Cancel| -> LoadResult { std::panic::panic_any("a thumbnail job that panics") }
        });
        let beside = loader.request(&ctx, &2, Revision::new(1), Priority::VISIBLE, || picture(&made));
        states.set((panicking, beside));
    };

    let states = Cell::new((TextureState::Missing, TextureState::Missing));
    frame(&mut frames, || ask_both(&states));
    jobs.run_all();
    frame(&mut frames, || ask_both(&states));
    let (panicked, beside) = states.into_inner();
    assert!(
        matches!(panicked, TextureState::Failed { failure: LoadFailure::Panicked, .. }),
        "the panicking job's key shows a Panicked failure: {panicked:?}"
    );
    assert!(matches!(beside, TextureState::Ready(_)), "the picture asked for beside it is made: {beside:?}");

    let later = Cell::new(TextureState::Missing);
    frame(&mut frames, || later.set(loader.request(&ctx, &1, Revision::new(2), Priority::VISIBLE, || picture(&made))));
    jobs.run_all();
    frame(&mut frames, || later.set(loader.request(&ctx, &1, Revision::new(2), Priority::VISIBLE, || picture(&made))));
    let later = later.into_inner();
    assert!(matches!(later, TextureState::Ready(_)), "a later revision of the panicked key is made: {later:?}");
    assert_eq!(made.load(Ordering::Relaxed), 2, "each working job ran once");
}

/// A mark in `ctx`'s memory that goes when the context is freed.
fn freed_watch(ctx: &Context) -> Weak<()> {
    let mark = Arc::new(());
    let watch = Arc::downgrade(&mark);
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique("freed watch"), mark));
    watch
}

/// A job that makes no picture.
fn blank(_: &Cancel) -> LoadResult {
    Ok(LoadedPicture::Blank)
}

/// The loader's queue lives in the context's memory and holds the context only while its jobs are queued or running,
/// so a context whose jobs have ended is freed when the app drops it.
#[trial]
fn a_context_whose_loader_jobs_ended_is_freed_when_dropped() {
    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    let (loader, jobs) = loader_with(&ctx, 1, 16);
    let watch = freed_watch(&ctx);
    let ask = || loader.request(&ctx, &1, Revision::new(1), Priority::VISIBLE, || blank);
    frame(&mut frames, || {
        ask();
    });
    jobs.run_all();
    let state = Cell::new(TextureState::Missing);
    frame(&mut frames, || state.set(ask()));
    assert_eq!(state.into_inner(), TextureState::Empty, "the job's answer is stored");
    drop((loader, jobs, ctx, frames));
    assert!(watch.upgrade().is_none(), "the context is freed");
}

/// The first job to end takes the queue's hold on the context as it asks for a pass, and that pass holds the context
/// again while a job still runs, so the job that ends after it asks for a pass too.
#[trial]
fn each_loader_job_that_ends_asks_for_a_pass() {
    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    let (loader, jobs) = loader_with(&ctx, 2, 16);
    let ask = |key: u32| loader.request(&ctx, &key, Revision::new(1), Priority::VISIBLE, || blank);
    frames.idle(3, |_| {
        ask(1);
        ask(2);
    });
    assert!(!frames.repaint_requested(), "nothing asks for a pass while the jobs wait");
    assert!(jobs.run_next(), "the first job runs");
    assert!(frames.repaint_requested(), "the first job to end asks for a pass");
    frames.idle(2, |_| {
        ask(1);
        ask(2);
    });
    assert!(!frames.repaint_requested(), "after the pass that takes its answer and egui's own follow-up, nothing asks for more");
    assert!(jobs.run_next(), "the second job runs");
    assert!(frames.repaint_requested(), "the job that ends after that pass asks for one too");
}

/// A cleanup that finds an idle queue takes back its own wake only: one armed while it counts the jobs still asks for
/// a pass.
#[trial]
fn a_cleanup_keeps_the_wake_armed_while_it_counts_the_jobs() {
    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    frames.idle(3, |_| ());
    wake_after_cleanup(&ctx, |_| ());
    assert!(!frames.repaint_requested(), "the cleanup of an idle queue leaves nothing armed");
    wake_after_cleanup(&ctx, |arm| arm());
    assert!(frames.repaint_requested(), "the newer wake asks for a pass");
}

#[trial]
fn retaining_a_finished_loader_result_asks_for_a_pass() {
    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    let (loader, jobs) = loader_with(&ctx, 1, 16);
    frames.idle(3, |_| {
        loader.request(&ctx, &1, Revision::new(1), Priority::VISIBLE, || blank);
    });
    let (ran, wakes) = hold_job_wakes(|| jobs.run_next());
    assert!(ran, "the job finishes");
    assert!(!frames.repaint_requested(), "the held wake has yet to ask for a pass");
    loader.retain(&ctx, |_| true);
    assert!(frames.repaint_requested(), "retaining the finished result asks for a pass");
    wakes.release();
}

#[trial]
fn asset_inputs_survive_catalog_reload_and_retired_work_cannot_overwrite_the_new_picture() {
    use craft_ui::primitives::textures::AssetRevision;
    let rebuild = |sidecar: Option<&[u8]>| {
        let mut key = AssetRevision::new(b"preview-v1", b"asset source");
        key.dependency(b"roughness", sidecar);
        key
    };
    let old = rebuild(None);
    let reloaded = rebuild(None);
    let edited = rebuild(Some(b""));
    let request = ThumbRequest::exact(64.0, 1.0);
    assert_eq!(old.request_digest(&request), reloaded.request_digest(&request));
    assert_ne!(edited.request_digest(&request), old.request_digest(&request));
    assert_ne!(old.request_digest(&request), old.request_digest(&ThumbRequest::exact(128.0, 1.0)));
    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    let (thumbs, jobs) = leased_thumbnails(&ctx, 1, 8, 8);
    let (mut source, _) = LeasedThumb::new(old.revision().get(), RenderMode::Ready);
    thumb_frame(&mut frames, &thumbs, &source, 0);
    source.revision = reloaded.revision().get();
    thumb_frame(&mut frames, &thumbs, &source, 0);
    assert_eq!(source.runs.load(Ordering::Relaxed), 1);
    source.revision = edited.revision().get();
    source.mode = RenderMode::Later;
    thumb_frame(&mut frames, &thumbs, &source, 0);
    thumbs.retain(&ctx, |_| false);
    jobs.run_all();
    source.mode = RenderMode::Ready;
    source.revision = old.revision().get();
    thumb_frame(&mut frames, &thumbs, &source, 0);
    assert_eq!(source.runs.load(Ordering::Relaxed), 2);
}

/// A lease that calls its thumbnails when it is dropped.
struct ReentrantLease {
    ctx: Context,
    thumbnails: Thumbnails<u32>,
    released: Arc<AtomicUsize>,
}

impl Drop for ReentrantLease {
    fn drop(&mut self) {
        self.thumbnails.retain(&self.ctx, |_| true);
        self.released.fetch_add(1, Ordering::Relaxed);
    }
}

/// Retiring a finished result drops its lease with no lock held, so the lease's destructor may call the thumbnails.
/// With a lock held this test never ends. The finished result of a key that stays keeps its lease and is shown.
#[trial]
fn a_retired_lease_may_call_the_thumbnails_when_dropped() {
    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    let (thumbnails, jobs) = leased_thumbnails(&ctx, 1, 16, usize::MAX);
    let released = Arc::new(AtomicUsize::new(0));
    let (mut source, _) = LeasedThumb::new(1, RenderMode::Later);
    source.lease = Some(Arc::new(ReentrantLease { ctx: ctx.clone(), thumbnails: thumbnails.clone(), released: Arc::clone(&released) }));
    thumb_frame(&mut frames, &thumbnails, &source, 1);
    let (staying, staying_weak) = LeasedThumb::new(1, RenderMode::Later);
    let unleased = staying.unleased();
    thumb_frame(&mut frames, &thumbnails, &staying, 2);
    drop((source, staying));
    jobs.run_all();
    assert_eq!(released.load(Ordering::Relaxed), 0, "the finished result keeps the lease");
    thumbnails.retain(&ctx, |key| *key == 2);
    assert_eq!(released.load(Ordering::Relaxed), 1);
    assert!(staying_weak.upgrade().is_some(), "a kept result keeps its lease");
    assert!(matches!(thumb_frame(&mut frames, &thumbnails, &unleased, 2), TextureState::Ready(_)), "a kept result is shown");
}

/// Retiring the last waiting job lets go of the context, although the job never ran and so calls no wake.
#[trial]
fn a_context_whose_waiting_loader_job_was_retired_is_freed_when_dropped() {
    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    let (loader, jobs) = loader_with(&ctx, 1, 16);
    let watch = freed_watch(&ctx);
    frame(&mut frames, || {
        loader.request(&ctx, &1, Revision::new(1), Priority::VISIBLE, || blank);
    });
    loader.retain(&ctx, |_| false);
    // The lane finds nothing to run, and lets go of the queue.
    jobs.run_all();
    drop((loader, jobs, ctx, frames));
    assert!(watch.upgrade().is_none(), "the context is freed");
}

#[trial]
fn retiring_unread_results_allows_the_same_key_and_revision_to_be_requested_again() {
    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    let (loader, jobs) = loader_with(&ctx, 1, 8);
    let runs = Arc::new(AtomicUsize::new(0));
    let request = || loader.request(&ctx, &7, Revision::new(1), Priority::VISIBLE, || failing(&runs));
    frame(&mut frames, || {
        request();
    });
    jobs.run_all();
    loader.retain(&ctx, |_| false);
    frame(&mut frames, || {
        request();
    });
    jobs.run_all();
    assert_eq!(runs.load(Ordering::Relaxed), 2);
}

/// Rounding the cell is independent of the fit: `Fill` defaults to rounded bounds like every
/// other fit, and only `exact_bounds` keeps a fractional rect. The detail path relies on that
/// opt-out to stay on its base picture's mapping without changing any other thumbnail caller.
#[trial]
fn exact_bounds_keeps_a_fractional_fill_while_default_fits_round() {
    use craft_behavior::PixelSize;
    use craft_ui::primitives::ContentPainterCx;
    use craft_ui::primitives::textures::{CachedTexture, ThumbFit, ThumbPaint};
    use craft_ui::runtime::env::{Env, with_env};
    use egui::emath::GuiRounding as _;
    use egui::{Rect, Shape, TextureId, pos2};

    let rect = Rect::from_min_max(pos2(10.3, 20.7), pos2(110.3, 70.7));
    let ppp = 2.0;
    let drawn = |fit: ThumbFit, exact: bool| {
        let mut frames = Frames::new();
        frames.pixels_per_point(ppp);
        let shapes = frames.frame_shapes(|ui| {
            with_env(
                ui,
                |_| {},
                |ui| {
                    let env = Env::of(ui);
                    let cx = ContentPainterCx::new(ui.painter().clone(), &env, env.ink);
                    let thumbs = Thumbnails::<u32>::in_context(ui.ctx(), "exact-bounds", ThumbnailOptions::new());
                    let state = TextureState::Ready(CachedTexture::unpacked(TextureId::User(9001), PixelSize::new(100, 50)));
                    let paint = ThumbPaint::default().fit(fit).exact_bounds(exact).checker(false);
                    assert!(thumbs.paint(&cx, rect, &state, &paint));
                },
            );
        });
        shapes
            .iter()
            .find_map(|shape| match shape {
                Shape::Mesh(mesh) if mesh.texture_id == TextureId::User(9001) => {
                    Some(mesh.vertices.iter().fold(Rect::NOTHING, |bounds, v| bounds.union(Rect::from_pos(v.pos))))
                }
                _ => None,
            })
            .expect("the picture is painted")
    };
    let rounded = rect.round_to_pixels(ppp);
    let near = |a: Rect, b: Rect| a.min.distance(b.min) < 0.01 && a.max.distance(b.max) < 0.01;
    assert!(near(drawn(ThumbFit::Fill, false), rounded), "default Fill rounds its bounds");
    assert!(near(drawn(ThumbFit::Cover, false), rounded), "Cover rounds its bounds");
    assert!(near(drawn(ThumbFit::Contain, false), rounded), "Contain rounds its bounds");
    assert!(near(drawn(ThumbFit::Fill, true), rect), "exact_bounds keeps the fractional Fill rect");
    assert!(near(drawn(ThumbFit::Contain, true), rect), "exact_bounds keeps the fractional Contain rect");
}

/// `paper_overscan` grows an unpacked picture's quad and uv together, a device pixel a side, so the mapping inside the
/// rect is unchanged. A packed picture grows its quad only: its uv stays in its atlas cell, also for the cell at the
/// page's origin.
#[trial]
fn paper_overscan_grows_the_uv_of_an_unpacked_picture_only() {
    use craft_behavior::PixelSize;
    use craft_ui::primitives::ContentPainterCx;
    use craft_ui::primitives::textures::{CachedTexture, ThumbFit, ThumbPaint};
    use craft_ui::runtime::env::{Env, with_env};
    use craft_ui::style::DataColor;
    use egui::{Rect, Shape, TextureId, pos2};

    let id = TextureId::User(9002);
    // Whole device pixels at 2x, so pixel rounding moves nothing.
    let rect = Rect::from_min_max(pos2(10.0, 20.0), pos2(110.0, 70.0));
    let ppp = 2.0;
    // The painted quad and the uv it samples.
    let drawn = |texture: CachedTexture, overscan: bool| {
        let mut frames = Frames::new();
        frames.pixels_per_point(ppp);
        let shapes = frames.frame_shapes(|ui| {
            with_env(
                ui,
                |_| {},
                |ui| {
                    let env = Env::of(ui);
                    let cx = ContentPainterCx::new(ui.painter().clone(), &env, env.ink);
                    let thumbs = Thumbnails::<u32>::in_context(ui.ctx(), "overscan", ThumbnailOptions::new());
                    let paint = ThumbPaint::default().fit(ThumbFit::Fill).paper(DataColor::new(Color32::WHITE)).paper_overscan(overscan);
                    assert!(thumbs.paint(&cx, rect, &TextureState::Ready(texture), &paint));
                },
            );
        });
        shapes
            .iter()
            .find_map(|shape| match shape {
                Shape::Mesh(mesh) if mesh.texture_id == id => Some(
                    mesh.vertices
                        .iter()
                        .fold((Rect::NOTHING, Rect::NOTHING), |(quad, uv), v| (quad.union(Rect::from_pos(v.pos)), uv.union(Rect::from_pos(v.uv)))),
                ),
                _ => None,
            })
            .expect("the picture is painted")
    };
    let near = |a: Rect, b: Rect| a.min.distance(b.min) < 0.0001 && a.max.distance(b.max) < 0.0001;
    let unpacked = CachedTexture::unpacked(id, PixelSize::new(100, 50));
    let grown = rect.expand(1.0 / ppp);

    let (quad, uv) = drawn(unpacked, false);
    assert!(near(quad, rect) && near(uv, unpacked.uv()), "no overscan: {quad:?} {uv:?}");

    // Half a point of growth on a 100 x 50 point rect is 0.005 and 0.01 of the picture.
    let (quad, uv) = drawn(unpacked, true);
    assert!(near(quad, grown) && near(uv, Rect::from_min_max(pos2(-0.005, -0.01), pos2(1.005, 1.01))), "unpacked: {quad:?} {uv:?}");

    for origin in [[0, 0], [64, 32]] {
        let mut packed = unpacked;
        packed.page = PixelSize::new(256, 256);
        packed.origin = origin;
        let (quad, uv) = drawn(packed, true);
        assert!(near(quad, grown) && near(uv, packed.uv()), "packed at {origin:?}: {quad:?} {uv:?}");
    }
}
