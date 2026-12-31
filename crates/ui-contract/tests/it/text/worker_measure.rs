//! Rows measured by the jobs of an app: in which order, for how many lists, and that they get the heights the window's own
//! measure gives them.

use super::plan::{App, Fallback, PLAIN, Setup, stack, texts};
use super::plan_faces::{BARE, Files};
use craft_behavior::{
    ContentHash, DisplayOrder, ExtentKey, ItemSource, ListWindow, Overscan, PlanBlock, PlanMemo, RevealAlign, RowExtent, RowPlan, RowWindow,
    TextMeasure as _, TextSpec,
};
use craft_host::{InlineJobs, Jobs, ManualJobs};
use craft_ui::fonts::{FontCandidates, OnDemandFaces};
use craft_ui::primitives::{ExtentBytes, ExtentStore, FontsMeasure, PlanRecipe, WorkerMeasure, set_measure_lanes};
use craft_ui::testing::{Frames, trial};
use egui::Ui;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

const VIEW: f32 = 400.0;

/// Which rows were laid out, in order.
type Made = Arc<Mutex<Vec<usize>>>;

/// A list of texts and the worker it hands its rows to.
struct Chat {
    plans: Vec<Arc<RowPlan>>,
    window: RowWindow<u64>,
    worker: WorkerMeasure<u64>,
    width: f32,
    made: Made,
    /// The row whose plan panics the next time it is made.
    fault: Arc<AtomicBool>,
}

struct Rows<'a>(&'a [Arc<RowPlan>]);

impl DisplayOrder<u64> for Rows<'_> {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn key(&self, at: usize) -> u64 {
        at as u64
    }
}

impl ItemSource<u64> for Rows<'_> {
    fn extent(&self, _: usize, _: &ExtentKey) -> RowExtent {
        RowExtent::Pending { guess: 60.0 }
    }

    fn content(&self, at: usize) -> Option<ContentHash> {
        Some(self.0[at].content_hash())
    }
}

impl Chat {
    fn new(rows: usize) -> Self {
        let texts = texts();
        let plan = |at: usize| {
            let (_, text) = &texts[at % texts.len()];
            Arc::new(RowPlan::new(vec![PlanBlock::Gap(1.0 + (at % 7) as f32), PlanBlock::Text(text.clone())]))
        };
        Chat {
            plans: (0..rows).map(plan).collect(),
            window: RowWindow::new(ListWindow::new(f64::from(VIEW), Overscan::new(200.0, 200.0))),
            worker: WorkerMeasure::new(),
            width: 300.0,
            made: Made::default(),
            fault: Arc::default(),
        }
    }

    fn pass(&mut self, ui: &Ui) {
        let mut measure = FontsMeasure::of(ui);
        let id = measure.identity().expect("the fonts have a name");
        let key = ExtentKey::new(self.width, ui.ctx().pixels_per_point(), id).faces(measure.faces());
        let rows = Rows(&self.plans);
        self.worker.collect(&mut self.window);
        let arranged = self.window.arrange(&rows, key, VIEW, 0.0);
        self.window.painted(&arranged);
        self.worker.hand_out(ui, &mut self.window, &rows, &mut measure, &|at| {
            let (made, fault, plan) = (Arc::clone(&self.made), Arc::clone(&self.fault), Arc::clone(&self.plans[at]));
            PlanRecipe::Make(Box::new(move || {
                made.lock().expect("no panic held it").push(at);
                assert!(!fault.swap(false, Ordering::Relaxed), "a fault in the app's plan");
                plan
            }))
        });
    }

    /// The heights of all rows are those the measure of `app`'s window gives.
    fn assert_exact(&self, app: &mut App) {
        let own: Vec<f32> =
            app.pass(|measure, _| self.plans.iter().map(|plan| plan.extent(self.width, measure, &mut PlanMemo::default()).extent).collect()).0;
        for (at, own) in own.iter().enumerate() {
            assert_eq!(self.window.list().extents().extent(at), *own, "row {at}");
        }
    }

    fn made(&self) -> Vec<usize> {
        std::mem::take(&mut *self.made.lock().expect("no panic held it"))
    }
}

fn app(jobs: &Arc<ManualJobs>) -> App {
    with(PLAIN, Arc::clone(jobs) as Arc<dyn Jobs>)
}

fn with(setup: Setup, jobs: Arc<dyn Jobs>) -> App {
    App::with_jobs(Frames::new(), setup, &stack(setup), jobs)
}

/// The jobs measure as the window does, at any scale and with any fallback faces, those near the view before the others.
#[trial]
fn the_rows_near_the_view_come_first_and_all_get_the_heights_of_the_window() {
    for setup in [PLAIN, Setup { fallback: Fallback::Packed, scale: 1.5, ..PLAIN }, Setup { fallback: Fallback::Found, language: "ar", ..PLAIN }] {
        let jobs = Arc::new(ManualJobs::new());
        let mut app = with(setup, Arc::clone(&jobs) as Arc<dyn Jobs>);
        set_measure_lanes(&app.frames.ctx, 1);
        let mut chat = Chat::new(400);
        app.frames.idle(1, |ui| chat.pass(ui));
        chat.window.list_mut().reveal(&200, RevealAlign::Start);
        app.frames.idle(1, |ui| chat.pass(ui));
        assert!(chat.made().is_empty(), "nothing is measured in a pass");
        jobs.run_all();
        let made = chat.made();
        assert_eq!(made.len(), 400);
        assert!(made[..6].iter().all(|at| (195..215).contains(at)), "the first are far from the view: {:?}", &made[..6]);
        let away = |at: usize| at.abs_diff(200);
        assert!(made[300..].iter().all(|at| away(*at) > away(made[20])));
        app.frames.idle(1, |ui| chat.pass(ui));
        chat.assert_exact(&mut app);
        assert!(!chat.worker.is_measuring());
    }
}

/// Two lists of a window share the jobs, so there are never more of them than lanes.
#[trial]
fn one_crew_serves_all_lists_of_a_window() {
    let jobs = Arc::new(ManualJobs::new());
    let mut app = app(&jobs);
    set_measure_lanes(&app.frames.ctx, 2);
    let mut chats = [Chat::new(120), Chat::new(70), Chat::new(90)];
    for _ in 0..3 {
        app.frames.idle(1, |ui| chats.iter_mut().for_each(|chat| chat.pass(ui)));
        assert_eq!(jobs.waiting(), 2);
    }
    // One job sees to every list, also when the other never gets a turn.
    assert!(jobs.run_next());
    app.frames.idle(1, |ui| chats.iter_mut().for_each(|chat| chat.pass(ui)));
    for chat in &chats {
        chat.assert_exact(&mut app);
    }
    // A list that is gone is no work.
    chats[0].width = 200.0;
    app.frames.idle(1, |ui| chats[0].pass(ui));
    drop(chats);
    jobs.run_all();
}

/// Rows handed out at a width that is gone are not measured, and an answer from it is not used.
#[trial]
fn a_new_width_leaves_the_rows_of_the_old_one() {
    let jobs = Arc::new(ManualJobs::new());
    let mut app = app(&jobs);
    let mut chat = Chat::new(300);
    app.frames.idle(1, |ui| chat.pass(ui));
    chat.width = 210.0;
    app.frames.idle(1, |ui| chat.pass(ui));
    jobs.run_all();
    assert_eq!(chat.made().len(), 300, "each row once");
    // These answers wait when the width is another one again.
    chat.width = 260.0;
    app.frames.idle(1, |ui| chat.pass(ui));
    jobs.run_all();
    app.frames.idle(1, |ui| chat.pass(ui));
    chat.assert_exact(&mut app);
}

/// The window is woken for rows near the view, and not for each of the rest.
#[trial]
fn only_rows_near_the_view_wake_the_window() {
    let jobs = Arc::new(ManualJobs::new());
    let mut app = app(&jobs);
    set_measure_lanes(&app.frames.ctx, 1);
    let mut chat = Chat::new(1200);
    let wakes = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&wakes);
    app.frames.ctx.set_request_repaint_callback(move |_| {
        count.fetch_add(1, Ordering::Relaxed);
    });
    for _ in 0..4 {
        app.frames.idle(1, |ui| chat.pass(ui));
    }
    wakes.store(0, Ordering::Relaxed);
    jobs.run_all();
    let count = wakes.load(Ordering::Relaxed);
    assert!(count > 0 && count < 40, "{count} wakes for 1,200 rows, of which some twenty are near the view");
}

/// A plan that panics takes no other row with it, and the row itself is measured in the window's pass.
#[trial]
fn a_plan_that_panics_loses_no_row() {
    let jobs = Arc::new(ManualJobs::new());
    let mut app = app(&jobs);
    set_measure_lanes(&app.frames.ctx, 1);
    let mut chat = Chat::new(60);
    app.frames.idle(1, |ui| chat.pass(ui));
    chat.fault.store(true, Ordering::Relaxed);
    let job = Arc::clone(&jobs);
    std::panic::catch_unwind(move || job.run_all()).ok();
    for _ in 0..200 {
        app.frames.idle(1, |ui| chat.pass(ui));
        jobs.run_all();
    }
    chat.assert_exact(&mut app);
}

/// Where jobs run inline, as on the web, and with no lane, a pass measures a few rows by itself and asks for the next one.
#[trial]
fn without_jobs_the_passes_measure_the_rows() {
    for inline in [true, false] {
        let mut app = if inline { with(PLAIN, Arc::new(InlineJobs)) } else { app(&Arc::new(ManualJobs::new())) };
        if !inline {
            set_measure_lanes(&app.frames.ctx, 0);
        }
        let mut chat = Chat::new(700);
        let mut frames = 0;
        while frames == 0 || chat.worker.is_measuring() {
            app.frames.idle(1, |ui| chat.pass(ui));
            frames += 1;
            assert!(frames < 5_000, "it does not come to an end");
            if chat.worker.is_measuring() {
                let soon = app.frames.repaint_delay().is_some_and(|delay| delay.as_millis() < 10);
                assert!(soon, "nothing asks for the next pass");
            }
        }
        app.frames.idle(1, |ui| chat.pass(ui));
        chat.assert_exact(&mut app);
    }
}

/// The bytes an app keeps.
#[derive(Default)]
struct Kept(Mutex<Option<Vec<u8>>>);

impl ExtentBytes for Kept {
    fn load(&self) -> Option<Vec<u8>> {
        self.0.lock().expect("no panic held it").clone()
    }

    fn save(&self, bytes: Vec<u8>) {
        *self.0.lock().expect("no panic held it") = Some(bytes);
    }
}

/// Shows `chat` in `app` until every row has its height and `store` has saved them. Returns how many rows were laid out.
fn run_with_store(app: &mut App, jobs: &ManualJobs, store: &ExtentStore, mut chat: Chat) -> usize {
    chat.window = chat.window.shared_memory(store.cache().clone());
    let mut waits = false;
    app.frames.idle(1, |ui| waits = store.tend(ui, false));
    assert!(waits, "the rows wait for what is loaded");
    jobs.run_all();
    app.frames.idle(1, |ui| waits = store.tend(ui, false));
    assert!(!waits);
    for frame in 0.. {
        assert!(frame < 100, "it does not come to an end");
        app.frames.idle(1, |ui| {
            chat.pass(ui);
            store.tend(ui, !chat.worker.is_measuring());
        });
        // A frame more for the fonts that the frame asked for.
        let soon = app.frames.repaint_delay().is_some_and(|delay| delay.as_millis() < 10);
        if jobs.waiting() == 0 && !soon {
            assert!(!chat.worker.is_measuring(), "nothing goes on with the rows");
            break;
        }
        jobs.run_all();
    }
    chat.assert_exact(app);
    chat.made().len()
}

/// Heights that rest on fonts the app reads when a text needs them are there in the next run too, as the fonts are read in
/// the same order.
#[trial]
fn saved_heights_of_texts_in_fonts_read_on_demand_are_there_in_the_next_run() {
    let files = Files::new();
    let run = |bytes: &Arc<Kept>, keeps_order: bool| {
        let jobs = Arc::new(ManualJobs::new());
        let faces = OnDemandFaces::new(Arc::clone(&files) as Arc<dyn FontCandidates>);
        let fonts = stack(BARE).on_demand_from(&faces);
        let mut app = App::with_jobs(Frames::new(), BARE, &fonts, Arc::clone(&jobs) as Arc<dyn Jobs>);
        let store = ExtentStore::new(100, 4, Arc::clone(bytes) as Arc<dyn ExtentBytes>);
        let store = if keeps_order { store.on_demand(&faces) } else { store };
        let mut chat = Chat::new(0);
        let texts = ["ภาษาไทย", "A name", "العربي", "漢文名称", "Both ภาษาไทย and العربي"];
        chat.plans = texts.iter().map(|text| Arc::new(RowPlan::new(vec![PlanBlock::Text(TextSpec::new(*text))]))).collect();
        let made = run_with_store(&mut app, &jobs, &store, chat);
        // The app quits before it is time to save again.
        store.save_now();
        made
    };
    let kept = Arc::new(Kept::default());
    assert!(run(&kept, true) >= 5);
    assert_eq!(run(&kept, true), 0);
    let without = Arc::new(Kept::default());
    run(&without, false);
    assert!(run(&without, false) >= 4, "only the text without such a font is known");
}

/// The heights of one run of the app are there in the next, loaded by a job; damaged bytes are as good as none.
#[trial]
fn saved_heights_are_there_in_the_next_run() {
    let bytes = Arc::new(Kept::default());
    let run = |rows: usize| {
        let jobs = Arc::new(ManualJobs::new());
        let mut app = app(&jobs);
        run_with_store(&mut app, &jobs, &ExtentStore::new(3000, 4, Arc::clone(&bytes) as Arc<dyn ExtentBytes>), Chat::new(rows))
    };
    // More rows than a pass looks up, of which some show the same.
    assert!(run(1500) >= 150);
    // Without a call to save.
    let good = bytes.load().expect("the heights were saved when all rows were measured");
    assert_eq!(run(1500), 0, "every height was saved");
    for bad in [Vec::new(), good[..good.len() / 2].to_vec(), b"another file of the app".to_vec(), good.iter().map(|byte| byte ^ 0x55).collect()] {
        bytes.save(bad);
        assert_eq!(run(80), 80);
        assert_eq!(run(80), 0, "the next save replaced it");
    }
}
