//! A picture that failed to load is asked for again only when its revision changes; inline renders keep to the
//! pass's budget.

use craft_host::queue::Cancel;
use craft_host::{InlineJobs, ManualJobs};
use craft_ui::primitives::textures::{ThumbRender, ThumbRequest, ThumbSource, ThumbnailOptions, Thumbnails};
use craft_ui::primitives::{
    LoadFailure, LoadResult, LoadedPicture, LoaderOptions, Priority, Revision, TextureBudget, TextureLoader, TextureState, TextureStoreOptions,
};
use craft_ui::testing::{Frames, trial};
use egui::Context;
use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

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
