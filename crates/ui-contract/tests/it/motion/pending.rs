//! `Remember::pending`: one submission per key, a result that lands on the next pass, one repaint.

use craft_behavior::Sense;
use craft_host::{AppInfo, Host, Jobs, ManualJobs};
use craft_ui::contract::{Common, Component, Cx, Job, Pending, Remember as _, Role, Show as _};
use craft_ui::style::StyleCx;
use craft_ui::testing::memory::{Stage, global};
use craft_ui::testing::{Frames, hold_job_wakes, measuring_run, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::Response;
use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Shows the pending result of a job that reports half done, then returns 7.
#[derive(Component)]
struct Thumbnail<'a> {
    #[common]
    common: Common,
    seen: &'a RefCell<Vec<Pending<u32, String>>>,
}

impl Component for Thumbnail<'_> {
    const ROLE: Role = Role::None;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: ThumbnailStyleKey) -> PlainStyle {
        PlainStyle::min(egui::vec2(40.0, 20.0))
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let result = cx.pending("thumb", || {
            Job::new(|progress, _| {
                progress.report(0.5);
                Ok::<u32, String>(7)
            })
        });
        self.seen.borrow_mut().push(result.clone());
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

#[trial]
fn a_pending_result_arrives_on_the_next_pass_and_repaints_once() {
    let jobs = Arc::new(ManualJobs::new());
    let host = Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).jobs(jobs.clone()).build());
    let seen = RefCell::new(Vec::new());
    let mut frames = Frames::new();
    frames.host(host);
    let mut show = |ui: &mut egui::Ui| {
        Thumbnail { common: Common::new(), seen: &seen }.show(ui);
    };
    frames.idle(3, &mut show);
    assert_eq!(jobs.waiting(), 1, "submitted once across frames");
    assert!(seen.borrow().iter().all(|p| matches!(p, Pending::Loading { progress: None, .. })), "loading until the job runs");
    assert!(!frames.repaint_requested(), "a loading result asks for nothing");
    jobs.run_next();
    assert!(frames.repaint_requested(), "the landed result asks for a pass");
    seen.borrow_mut().clear();
    frames.frame(Vec::new(), &mut show);
    assert_eq!(seen.borrow().last(), Some(&Pending::Ready(7)), "the next pass shows the result");
    frames.frame(Vec::new(), &mut show);
    assert!(!frames.repaint_requested(), "after egui's own follow-up pass nothing asks for more");
    frames.idle(2, &mut show);
    assert_eq!(jobs.waiting(), 0, "a landed result is not submitted again");
    assert_eq!(seen.borrow().last(), Some(&Pending::Ready(7)), "it stays");
}

fn host_over(jobs: Arc<dyn Jobs>) -> Arc<Host> {
    Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).jobs(jobs).build())
}

/// The pending result of `"k"` under a stage of `id`, opened as a real pass or as the peek stage of a measuring run.
fn poll_stage(ui: &egui::Ui, sizing: bool, attempts: &Arc<AtomicUsize>, panic_first: bool) -> Pending<u32, String> {
    let id = global("pending.trial", "owner");
    let poll = || {
        let mut stage = if sizing { Stage::open_peek(ui.ctx(), id) } else { Stage::open(ui.ctx(), id) };
        let attempts = attempts.clone();
        let result = stage
            .pending("k", move || {
                let attempt = attempts.fetch_add(1, Ordering::Relaxed);
                Job::new(move |_, _| {
                    assert!(!(panic_first && attempt == 0), "the first attempt panics");
                    Ok::<u32, String>(7)
                })
            })
            .clone();
        stage.finish();
        result
    };
    if sizing { measuring_run(ui.ctx(), poll) } else { poll() }
}

fn polled(frames: &mut Frames, sizing: bool, attempts: &Arc<AtomicUsize>, panic_first: bool) -> Pending<u32, String> {
    let out = RefCell::new(Pending::default());
    frames.frame(Vec::new(), |ui| *out.borrow_mut() = poll_stage(ui, sizing, attempts, panic_first));
    out.into_inner()
}

// A measuring run between a result landing and the next real pass reads the result without taking it, and touches no
// service outside layout memory (the fixture's guard).
#[trial]
fn a_measuring_run_leaves_a_landed_result_for_the_next_real_pass() {
    let jobs = Arc::new(ManualJobs::new());
    let mut frames = Frames::new();
    frames.host(host_over(jobs.clone()));
    let attempts = Arc::new(AtomicUsize::new(0));
    polled(&mut frames, false, &attempts, false);
    jobs.run_all();
    polled(&mut frames, true, &attempts, false);
    assert_eq!(polled(&mut frames, false, &attempts, false), Pending::Ready(7));
    assert_eq!(attempts.load(Ordering::Relaxed), 1, "submitted once");
}

/// The result of `"k"` under a stage the memoized view below owns, once it is ready.
fn memo_poll(_: &mut (), ui: &mut egui::Ui) -> Option<u32> {
    let mut stage = Stage::open(ui.ctx(), global("pending.trial", "memo"));
    let ready = match stage.pending("k", || Job::new(|_, _| Ok::<u32, String>(7))) {
        Pending::Ready(value) => Some(*value),
        _ => None,
    };
    stage.finish();
    ready
}

// A memoized view that read a loading result runs in the pass after the job lands, takes the result, and replays from
// then on: the landing reaches it although none of its props changed.
#[trial]
fn a_memoized_view_runs_when_its_pending_result_lands() {
    use craft_ui::contract::MemoView;
    use craft_ui::testing::{Fixture, MemoRun, last_frame_memo_runs};
    use std::rc::Rc;
    let jobs = Arc::new(ManualJobs::new());
    let seen: Rc<RefCell<Option<u32>>> = Rc::default();
    let shown = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        if let Some(result) = MemoView::new("pending view", (), memo_poll).show(ui) {
            *shown.borrow_mut() = result;
        }
    });
    fixture.host(host_over(jobs.clone()));
    fixture.room(egui::Vec2::new(200.0, 100.0)).settle().idle(2);
    assert_eq!(*seen.borrow(), None, "loading until the job runs");
    assert_eq!(jobs.waiting(), 1, "submitted once");
    let runs = |fixture: &Fixture, wanted: MemoRun| last_frame_memo_runs(fixture.ctx()).iter().filter(|(_, _, run)| *run == wanted).count();
    jobs.run_all();
    fixture.frame(Vec::new());
    assert!(runs(&fixture, MemoRun::Ran) > 0, "the landing runs the view");
    assert_eq!(*seen.borrow(), Some(7), "and it shows the result");
    fixture.idle(2);
    assert_eq!(runs(&fixture, MemoRun::Ran), 0, "a view showing a landed result replays");
    assert_eq!(*seen.borrow(), Some(7));
}

// A job without progress reports that ends after the pass read its slot, and calls its wake only after the end hook
// disarmed it (a lane thread that is late), still gets the pass that shows its result: the end hook took its marker.
#[trial]
fn a_job_that_ends_after_its_slot_was_read_asks_for_a_pass() {
    let jobs = Arc::new(ManualJobs::new());
    let mut frames = Frames::new();
    frames.host(host_over(jobs.clone()));
    let attempts = Arc::new(AtomicUsize::new(0));
    frames.idle(3, |ui| {
        poll_stage(ui, false, &attempts, false);
    });
    assert!(!frames.repaint_requested(), "a loading result asks for nothing");
    let held = RefCell::new(None);
    frames.frame(Vec::new(), |ui| {
        assert_eq!(poll_stage(ui, false, &attempts, false), Pending::Loading { progress: None }, "the pass reads it loading");
        let (ran, wakes) = hold_job_wakes(|| jobs.run_next());
        assert!(ran, "the job ends in the same pass");
        *held.borrow_mut() = Some(wakes);
    });
    if let Some(wakes) = held.into_inner() {
        wakes.release();
    }
    assert!(frames.repaint_requested(), "the finished job asks for the pass that takes its result");
    assert_eq!(polled(&mut frames, false, &attempts, false), Pending::Ready(7), "that pass shows it");
}

/// The queue of pending jobs and a job's progress live in the context's memory and hold the context only while jobs
/// are queued or running, so a context whose job landed is freed when the app drops it.
#[trial]
fn a_context_whose_pending_job_landed_is_freed_when_dropped() {
    let jobs = Arc::new(ManualJobs::new());
    let seen = RefCell::new(Vec::new());
    let mut frames = Frames::new();
    frames.host(host_over(jobs.clone()));
    let mark = Arc::new(());
    let watch = Arc::downgrade(&mark);
    frames.ctx.data_mut(|data| data.insert_temp(egui::Id::unique("freed watch"), mark));
    let mut show = |ui: &mut egui::Ui| {
        Thumbnail { common: Common::new(), seen: &seen }.show(ui);
    };
    frames.idle(2, &mut show);
    jobs.run_all();
    frames.idle(2, &mut show);
    assert_eq!(seen.borrow().last(), Some(&Pending::Ready(7)), "the result landed");
    drop((frames, jobs));
    assert!(watch.upgrade().is_none(), "the context is freed");
}

/// A mark in `frames`' context memory that goes when the context is freed.
fn freed_watch(frames: &Frames) -> std::sync::Weak<()> {
    let mark = Arc::new(());
    let watch = Arc::downgrade(&mark);
    frames.ctx.data_mut(|data| data.insert_temp(egui::Id::unique("freed watch"), mark));
    watch
}

/// A context whose only job was dropped before it ran, because its owner stopped asking for it, is freed when the app
/// drops it after that pass: the queue ends the job without a result and without a wake.
#[trial]
fn a_context_whose_queued_job_was_dropped_is_freed_when_dropped() {
    let jobs = Arc::new(ManualJobs::new());
    let mut frames = Frames::new();
    frames.host(host_over(jobs.clone()));
    let watch = freed_watch(&frames);
    let attempts = Arc::new(AtomicUsize::new(0));
    polled(&mut frames, false, &attempts, false);
    assert_eq!(attempts.load(Ordering::Relaxed), 1, "the job is submitted");
    frames.frame(Vec::new(), |ui| {
        Stage::open(ui.ctx(), global("pending.trial", "owner")).finish();
    });
    drop((frames, jobs));
    assert!(watch.upgrade().is_none(), "the context is freed");
}

/// A context whose only job panicked is freed when the app drops it, with no pass after the panic: the queue ends the
/// job without a result and without a wake.
#[trial]
fn a_context_whose_pending_job_panicked_is_freed_when_dropped() {
    let jobs = Arc::new(ManualJobs::new());
    let mut frames = Frames::new();
    frames.host(host_over(jobs.clone()));
    let watch = freed_watch(&frames);
    let attempts = Arc::new(AtomicUsize::new(0));
    polled(&mut frames, false, &attempts, true);
    jobs.run_all();
    drop((frames, jobs));
    assert!(watch.upgrade().is_none(), "the context is freed");
}
