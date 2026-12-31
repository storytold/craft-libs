//! The RAW Develop preview while the settings change: steps coalesce behind the develop that runs, the newest settings
//! are always developed, and a develop cancelled while it runs publishes nothing.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use craft_behavior::PixelSize;
use craft_host::{AppInfo, Host, ManualJobs};
use craft_imaging::raw::RawDevelopSettings;
use craft_imaging::scopes::ClippingMask;
use craft_imaging::ui::raw_develop::{RawDevelopOpen, RawDevelopSource, RawDevelopWorkspace, RawPreviewRequest, RawTarget};
use craft_imaging::ui::scopes::{ScopeFrame, ScopeReadout};
use craft_imaging::ui::wide_angle::PreviewDone;
use craft_ui::canvas::{PixelRect, RasterSource};
use craft_ui::dialog::{DialogHost, HostedWorkspace};
use craft_ui::primitives::Revision;
use craft_ui::runtime::pending::Job;
use craft_ui::testing::{Fixture, trial};
use egui::{Color32, ColorImage, Vec2};

const IMAGE: [u32; 2] = [400, 200];

struct Flat;

impl RasterSource for Flat {
    fn size(&self) -> PixelSize {
        PixelSize::new(IMAGE[0], IMAGE[1])
    }

    fn revision(&self) -> Revision {
        Revision::new(1)
    }

    fn damage(&self, _: Revision) -> Option<PixelRect> {
        None
    }

    fn read(&self, _: PixelRect, _: u32, out: &mut ColorImage) {
        out.pixels.fill(Color32::GRAY);
    }
}

/// The app's side: each develop's job publishes the exposure it developed unless it was cancelled meanwhile. A develop
/// asked for after [`hold_next`](Source::hold_next) says it started and then waits to be released, as a long develop
/// runs.
#[derive(Default)]
struct Source {
    gate: Mutex<Option<(Sender<()>, Receiver<()>)>>,
    published: Arc<Mutex<Vec<f32>>>,
    cancelled: Arc<Mutex<Vec<f32>>>,
}

impl Source {
    /// Holds the next develop: the returned sender releases it, the receiver hears when it started.
    fn hold_next(&self) -> (Sender<()>, Receiver<()>) {
        let (started_tx, started_rx) = channel();
        let (release_tx, release_rx) = channel();
        *self.gate.lock().unwrap() = Some((started_tx, release_rx));
        (release_tx, started_rx)
    }

    fn published(&self) -> Vec<f32> {
        self.published.lock().unwrap().clone()
    }

    fn cancelled(&self) -> Vec<f32> {
        self.cancelled.lock().unwrap().clone()
    }
}

impl RawDevelopSource for Source {
    fn after(&self) -> &dyn RasterSource {
        &Flat
    }

    fn before(&self) -> &dyn RasterSource {
        &Flat
    }

    fn develop(&self, request: &RawPreviewRequest) -> Job<PreviewDone, String> {
        let exposure = request.settings.exposure;
        let gate = self.gate.lock().unwrap().take();
        let (published, cancelled) = (self.published.clone(), self.cancelled.clone());
        Job::new(move |_, cancel| {
            if let Some((started, release)) = gate {
                let _ = started.send(());
                let _ = release.recv();
            }
            if cancel.is_cancelled() {
                cancelled.lock().unwrap().push(exposure);
                return Err("cancelled".into());
            }
            published.lock().unwrap().push(exposure);
            Ok(PreviewDone::new(Duration::from_millis(5)))
        })
    }

    fn auto(&self, settings: &RawDevelopSettings) -> RawDevelopSettings {
        settings.clone()
    }

    fn scope(&self, _: bool, _: bool, _: Option<[f64; 2]>, show: &mut dyn FnMut(Option<ScopeFrame<'_>>)) {
        show(None);
    }

    fn clipping(&self) -> Option<(Arc<ClippingMask>, Revision)> {
        None
    }

    fn sample(&self, _: [f64; 2], _: bool, _: bool) -> Option<ScopeReadout> {
        None
    }

    fn has_selection(&self) -> bool {
        false
    }
}

type Hosted = HostedWorkspace<RawDevelopWorkspace>;

/// A fixture that runs `host` every pass, with jobs that run only when the test runs them.
fn fixture(host: &Rc<RefCell<DialogHost>>, jobs: &Arc<ManualJobs>) -> Fixture {
    let host = Rc::clone(host);
    let mut fixture = Fixture::new(move |ui| {
        host.borrow_mut().run(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0));
    fixture.host(Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).jobs(jobs.clone()).build()));
    fixture
}

fn open(host: &Rc<RefCell<DialogHost>>, source: Arc<Source>) {
    let open = RawDevelopOpen::new("IMG_0001.CR3", PixelSize::new(IMAGE[0], IMAGE[1]), RawTarget::Filter, RawDevelopSettings::default());
    host.borrow_mut().open(HostedWorkspace::new(RawDevelopWorkspace::new(open), source));
}

fn set_exposure(fixture: &mut Fixture, host: &Rc<RefCell<DialogHost>>, exposure: f32) {
    let ctx = fixture.ctx().clone();
    host.borrow_mut().get_mut::<Hosted>().expect("open").workspace_mut().load(&ctx, RawDevelopSettings { exposure, ..Default::default() });
    fixture.idle(2);
}

/// Runs the held develop on a thread of its own and waits until it runs: it holds there until released.
fn start_held_develop(jobs: &Arc<ManualJobs>, started: &Receiver<()>) -> std::thread::JoinHandle<bool> {
    let lane = jobs.clone();
    let runner = std::thread::spawn(move || lane.run_next());
    started.recv_timeout(Duration::from_secs(30)).expect("the held develop started");
    runner
}

/// Runs every waiting job and the passes that take their results, until nothing is left to run.
fn settle(fixture: &mut Fixture, jobs: &ManualJobs) {
    for _ in 0..20 {
        fixture.idle(2);
        if jobs.run_all() == 0 {
            fixture.idle(2);
            return;
        }
    }
    panic!("the develops never settled");
}

#[trial]
fn slider_steps_wait_behind_the_running_develop_and_the_newest_is_shown() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let jobs = Arc::new(ManualJobs::new());
    let mut fixture = fixture(&host, &jobs);
    let source = Arc::new(Source::default());
    open(&host, source.clone());
    settle(&mut fixture, &jobs);
    let before = source.published().len();

    // A drag: its first step's develop runs long, and the next steps arrive meanwhile.
    let (release, started) = source.hold_next();
    set_exposure(&mut fixture, &host, 0.1);
    let runner = start_held_develop(&jobs, &started);
    for exposure in [0.2, 0.3, 0.4, 0.5] {
        set_exposure(&mut fixture, &host, exposure);
    }
    release.send(()).expect("the held develop waits");
    assert!(runner.join().expect("the held develop ran"), "a job ran");
    settle(&mut fixture, &jobs);

    let published = source.published().split_off(before);
    assert_eq!(published.first(), Some(&0.1), "the running develop was not cancelled by the steps, so its frame shows: {published:?}");
    assert_eq!(published.last(), Some(&0.5), "the newest settings are developed and shown last: {published:?}");
    assert_eq!(published.len(), 2, "the steps in between start no develop: only the running and the newest ran: {published:?}");
    assert!(source.cancelled().is_empty(), "no develop ran only to be dropped: {:?}", source.cancelled());
}

#[trial]
fn a_develop_cancelled_while_it_runs_publishes_nothing() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let jobs = Arc::new(ManualJobs::new());
    let mut fixture = fixture(&host, &jobs);
    let source = Arc::new(Source::default());
    open(&host, source.clone());
    settle(&mut fixture, &jobs);
    let before = source.published().len();

    let (release, started) = source.hold_next();
    set_exposure(&mut fixture, &host, 0.1);
    let runner = start_held_develop(&jobs, &started);
    // A new source (another raw): the running develop's pixels are no longer wanted.
    let next = Arc::new(Source::default());
    host.borrow_mut().get_mut::<Hosted>().expect("open").set_source(next.clone() as Arc<dyn RawDevelopSource>);
    fixture.idle(2);
    release.send(()).expect("the held develop waits");
    assert!(runner.join().expect("the held develop ran"), "a job ran");
    settle(&mut fixture, &jobs);

    assert_eq!(source.published().len(), before, "the cancelled develop published nothing: {:?}", source.published());
    assert_eq!(source.cancelled(), vec![0.1], "it saw its cancellation");
    assert_eq!(next.published().last(), Some(&0.1), "the new source develops the settings in force");
}

thread_local!(static CHILD_PASSES: Cell<u32> = const { Cell::new(0) });

/// A renderer like eframe's: the window's pass runs nested inside the main window's.
fn render_child(ctx: &egui::Context, viewport: egui::ImmediateViewport<'_>) {
    CHILD_PASSES.set(CHILD_PASSES.get() + 1);
    let mut show = viewport.viewport_ui_cb;
    let mut input = egui::RawInput { viewport_id: viewport.ids.this, time: Some(ctx.input(|i| i.time)), ..Default::default() };
    input.screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1200.0, 900.0)));
    input.viewports.insert(viewport.ids.this, egui::ViewportInfo { parent: Some(viewport.ids.parent), ..Default::default() });
    let mut output = ctx.run_ui(input, |ui| show(ui));
    output.textures_delta.clear();
}

/// The dialog's window counts its own passes, so the main window is some passes ahead of it (storytold/photocraft#33325).
#[trial]
fn settings_that_return_are_developed_again_in_a_window_of_its_own() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let jobs = Arc::new(ManualJobs::new());
    let mut fixture = fixture(&host, &jobs);
    fixture.idle(7);
    fixture.ctx().set_embed_viewports(false);
    egui::Context::set_immediate_viewport_renderer(render_child);
    let source = Arc::new(Source::default());
    open(&host, source.clone());
    settle(&mut fixture, &jobs);
    assert!(CHILD_PASSES.get() > 0, "the dialog has a window of its own");
    let before = source.published().len();

    for exposure in [1.0, 0.0, 1.0] {
        set_exposure(&mut fixture, &host, exposure);
        settle(&mut fixture, &jobs);
    }

    assert_eq!(source.published().split_off(before), vec![1.0, 0.0, 1.0], "each change shows the picture of its settings");
}
