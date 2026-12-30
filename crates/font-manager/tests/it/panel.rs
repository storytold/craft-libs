//! The panel's flows through `FontsPanelView`, against a small index, a font folder made per test and a fake font store.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use craft_behavior::PointerButton;
use craft_font_manager::craft_font_catalog::Os;
use craft_font_manager::index::{Index, ProblemKind, SourceProblem};
#[cfg(not(target_arch = "wasm32"))]
use craft_font_manager::store::SuiteStore;
use craft_font_manager::store::{Call, Conflict, FakeStore, Installer as _, RemoveRequest};
use craft_font_manager::{
    CATALOGS, Catalog, ConsentAnswersStyle, FontEnv, FontSources, FontStyleRowStyle, FontsCommand, FontsPanel, FontsPanelSettings, FontsPanelView,
    Options, ShowFilter, Tab,
};
use craft_font_store::preview::{Fetch, Previews};
use craft_font_store::{Cancel, FetchError};
use craft_host::{AppInfo, Host, InlineJobs, Jobs, MemorySections};
use craft_i18n::I18n;
use craft_theme::{Contrast, Mode};
use craft_ui::buttons::{ButtonStyle, IconButtonStyle};
use craft_ui::contract::Role;
use craft_ui::runtime::commands::{FireSource, fire};
use craft_ui::runtime::env::{Overrides, with_env};
use craft_ui::runtime::windows::WindowHost;
use craft_ui::style::{Adjust, TypeRole};
use craft_ui::testing::focus::{AccessActionKind, access_request_on};
use craft_ui::testing::pointer::{moved, secondary};
use craft_ui::testing::{Fixture, Room, Target, trial};
use egui::{Event, Key, Modifiers, Pos2, Rect, Vec2, ViewportId};

use super::reports::{Reports, WatchedStore};

const HACK: &str = "ofl/hack/Hack-Regular.ttf";
const UBUNTU: &str = "ufl/ubuntu/Ubuntu-Light.ttf";
const APP: AppInfo = AppInfo { id: "fonts-test", name: "Fonts test", version: "1.0" };

fn index() -> Index {
    let file = |path: &str, size: usize| {
        format!(r#"{{"path":"{path}","size":{size},"sha256":"{}","style":"normal","weight":400,"axes":[],"postscript":[]}}"#, "0a".repeat(32))
    };
    let family = |name: &str, category: &str, languages: &str, scripts: &str, files: String| {
        format!(
            r#"{{"family":"{name}","designer":"","categories":["{category}"],"languages":[{languages}],"scripts":[{scripts}],"license":"OFL","license_path":null,"files":[{files}]}}"#
        )
    };
    let json = format!(
        r#"{{"schema":1,"version":"1.0","source":"google/fonts","commit":"45e3d5269e4a17d823f6d84470bc084dc5ae46f6","base_url":"https://cdn.jsdelivr.net/gh/google/fonts@45e3d5269e4a17d823f6d84470bc084dc5ae46f6/","fallback_base_url":"https://raw.githubusercontent.com/google/fonts/45e3d5269e4a17d823f6d84470bc084dc5ae46f6/",
        "languages":[
          {{"id":"ar_Arab","name":"Arabic","autonym":"العربية","script":"Arab","population":1,"historical":false}},
          {{"id":"en_Latn","name":"English","autonym":"English","script":"Latn","population":1,"historical":false}},
          {{"id":"ja_Jpan","name":"Japanese","autonym":"日本語","script":"Jpan","population":1,"historical":false}}],
        "scripts":[{{"id":"Arab","name":"Arabic"}},{{"id":"Jpan","name":"Japanese"}},{{"id":"Latn","name":"Latin"}}],
        "families":[{},{},{},{}]}}"#,
        family("Amiri", "SERIF", "0,1", r#""Arab","Latn""#, file("ofl/amiri/Amiri-Regular.ttf", 1000)),
        family("Hack", "MONOSPACE", "1", r#""Latn""#, file(HACK, epaint_default_fonts::HACK_REGULAR.len())),
        family("Noto Sans JP", "SANS_SERIF", "1,2", r#""Jpan","Latn""#, file("ofl/notosansjp/NotoSansJP[wght].ttf", 1000)),
        family("Ubuntu", "SANS_SERIF", "1", r#""Latn""#, file(UBUNTU, epaint_default_fonts::UBUNTU_LIGHT.len())),
    );
    Index::from_json(json.as_bytes()).unwrap()
}

fn host_with(sections: Arc<MemorySections>, jobs: Arc<dyn Jobs>) -> Arc<Host> {
    Arc::new(Host::builder(APP).settings(sections).jobs(jobs).build())
}

type Task = Box<dyn FnOnce() + Send>;

// The job name of the framework's document-face loads (`craft_ui::fonts`), which the panel's specimens start.
const FACE_JOBS: &str = "craft-document-faces";

/// Keeps the spawned jobs until the test runs them.
#[derive(Default)]
struct Deferred(Mutex<Vec<(String, Task)>>);

impl Jobs for Deferred {
    fn spawn(&self, name: &str, job: Task) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).push((name.to_owned(), job));
    }
}

impl Deferred {
    /// Takes the runner of the panel's install queue, the one other job than the specimens' face loads.
    fn runner(&self) -> Task {
        let mut jobs = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let at = jobs.iter().position(|(name, _)| name != FACE_JOBS).expect("an install runner");
        let (_, runner) = jobs.remove(at);
        assert!(jobs.iter().all(|(name, _)| name == FACE_JOBS), "one runner drains the queue");
        runner
    }
}

struct Rig {
    fx: Fixture,
    panel: Rc<RefCell<FontsPanel>>,
    store: Arc<FakeStore>,
    /// Gets a report for each repaint asked for from threads other than the test's, as the preview workers ask for one
    /// after each result, and for each [`Stop`] a [`Running`] job reaches and its end.
    reports: Arc<Reports>,
    /// The family and style of each face the panel reported for the host to apply.
    applied: Rc<RefCell<Vec<(String, String)>>>,
}

/// A job on a thread of its own. Its end is a report, so a wait for what it does ends with the job.
struct Running {
    thread: JoinHandle<()>,
    ended: Arc<AtomicBool>,
}

impl Running {
    fn start(job: Task, reports: &Arc<Reports>) -> Running {
        /// Reports the end of the job, also when it panics.
        struct End(Arc<AtomicBool>, Arc<Reports>);

        impl Drop for End {
            fn drop(&mut self) {
                self.0.store(true, Ordering::SeqCst);
                self.1.report();
            }
        }

        let ended = Arc::new(AtomicBool::new(false));
        let end = End(Arc::clone(&ended), Arc::clone(reports));
        let thread = std::thread::spawn(move || {
            let _end = end;
            job();
        });
        Running { thread, ended }
    }

    #[track_caller]
    fn join(self) {
        self.thread.join().unwrap();
    }
}

/// A place where a [`Running`] job waits for the trial. The job goes on when the trial releases the stop, and also when
/// the trial panics, which drops it.
struct Stop {
    reached: Arc<AtomicBool>,
    reports: Arc<Reports>,
    /// Never sends. The job waits until it is dropped.
    held: mpsc::Sender<()>,
}

impl Stop {
    /// A stop, and what the job calls at it.
    fn new(reports: &Arc<Reports>) -> (Stop, impl FnOnce() + Send + use<>) {
        let (held, released) = mpsc::channel();
        let stop = Stop { reached: Arc::new(AtomicBool::new(false)), reports: Arc::clone(reports), held };
        let (reached, reports) = (Arc::clone(&stop.reached), Arc::clone(reports));
        let hook = move || {
            reached.store(true, Ordering::SeqCst);
            reports.report();
            let _ = released.recv();
        };
        (stop, hook)
    }

    /// Waits until `job` is at the stop, and fails when it ends without getting there.
    #[track_caller]
    fn wait(&self, job: &Running) {
        let reached = || self.reached.load(Ordering::SeqCst);
        self.reports.wait_until(|| reached() || job.ended.load(Ordering::SeqCst));
        assert!(reached(), "the job ended before it reached the stop");
    }

    /// Lets the job go on.
    fn release(self) {
        drop(self.held);
    }
}

#[trial]
fn a_job_at_a_stop_goes_on_when_its_trial_panics() {
    let reports = Arc::new(Reports::default());
    let (stop, hook) = Stop::new(&reports);
    let job = Running::start(Box::new(hook), &reports);
    stop.wait(&job);
    let panicked = catch_unwind(AssertUnwindSafe(move || {
        let _stop = stop;
        panic!("the trial fails while the job waits");
    }));
    assert!(panicked.is_err());
    job.join();
}

#[trial]
fn a_wait_for_a_stop_fails_when_the_job_ends_or_panics_before_it() {
    let jobs: [Task; 2] = [Box::new(|| {}), Box::new(|| panic!("the job fails before the stop"))];
    for job in jobs {
        let reports = Arc::new(Reports::default());
        // The hook outlives the job, as one that the fake store still holds.
        let (stop, _hook) = Stop::new(&reports);
        let job = Running::start(job, &reports);
        let waited = catch_unwind(AssertUnwindSafe(|| stop.wait(&job)));
        assert!(waited.is_err(), "the wait ended with the job");
    }
}

fn root(name: &str) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("panel").join(name);
    let _ = std::fs::remove_dir_all(&root);
    root
}

/// A system with Ubuntu Light installed, an empty font store, and a fake store that can "download" Hack and Ubuntu
/// Light.
fn setup(name: &str) -> Rig {
    setup_with(name, Arc::new(MemorySections::default()))
}

fn setup_with(name: &str, sections: Arc<MemorySections>) -> Rig {
    setup_jobs(name, sections, Arc::new(InlineJobs))
}

fn setup_jobs(name: &str, sections: Arc<MemorySections>, jobs: Arc<dyn Jobs>) -> Rig {
    setup_seeded(name, sections, jobs, |_| {})
}

/// [`setup_jobs`] after `seed` filled the store folder, as families installed by an earlier run.
fn setup_seeded(name: &str, sections: Arc<MemorySections>, jobs: Arc<dyn Jobs>, seed: impl Fn(&Path)) -> Rig {
    let root = root(name);
    let system = root.join("usr/share/fonts");
    std::fs::create_dir_all(&system).unwrap();
    std::fs::write(system.join("Ubuntu-Light.ttf"), epaint_default_fonts::UBUNTU_LIGHT).unwrap();
    let store_dir = root.join("store");
    std::fs::create_dir_all(&store_dir).unwrap();
    seed(&store_dir);
    let files = HashMap::from([
        (HACK.to_owned(), epaint_default_fonts::HACK_REGULAR.to_vec()),
        (UBUNTU.to_owned(), epaint_default_fonts::UBUNTU_LIGHT.to_vec()),
    ]);
    start(&root, Arc::new(FakeStore::new(store_dir, files)), sections, jobs)
}

/// The panel over the system under `root` and `store`, as at a start of the app.
fn start(root: &Path, store: Arc<FakeStore>, sections: Arc<MemorySections>, jobs: Arc<dyn Jobs>) -> Rig {
    let panel = FontsPanel::new(Options::new(catalog(root), store.clone(), Ok(index())));
    show(panel, store, host_with(sections, jobs))
}

/// The fonts installed under `root`, its store folder included.
fn catalog(root: &Path) -> Arc<Catalog> {
    let env = FontEnv { os: Os::Unix, root: root.to_owned(), font_store: Some(root.join("store")), ..FontEnv::default() };
    let catalog = Arc::new(Catalog::new(env).with_font_service(false));
    catalog.rescan();
    catalog
}

/// `panel` over `store`, shown to a window of `host`.
fn show(panel: FontsPanel, store: Arc<FakeStore>, host: Arc<Host>) -> Rig {
    show_with(panel, store, host, Arc::default(), |_| {})
}

/// [`show`] in a scope with `change`.
fn show_in(panel: FontsPanel, store: Arc<FakeStore>, host: Arc<Host>, change: fn(&mut Overrides)) -> Rig {
    show_with(panel, store, host, Arc::default(), change)
}

/// [`show`] with the repaints of other threads reported to `reports`.
fn show_reporting(panel: FontsPanel, store: Arc<FakeStore>, host: Arc<Host>, reports: Arc<Reports>) -> Rig {
    show_with(panel, store, host, reports, |_| {})
}

/// [`show`] in a scope with `change` and with the repaints of other threads reported to `reports`.
fn show_with(panel: FontsPanel, store: Arc<FakeStore>, host: Arc<Host>, reports: Arc<Reports>, change: fn(&mut Overrides)) -> Rig {
    let panel = Rc::new(RefCell::new(panel));
    let shown = Rc::clone(&panel);
    let applied = Rc::new(RefCell::new(Vec::new()));
    let reported = Rc::clone(&applied);
    let mut fx = Fixture::new(move |ui| {
        with_env(ui, change, |ui| {
            let out = FontsPanelView::new(&mut shown.borrow_mut()).show(ui);
            reported.borrow_mut().extend(out.apply.map(|face| (face.family, face.style)));
        });
    });
    let (repaints, test) = (Arc::clone(&reports), std::thread::current().id());
    fx.ctx().set_repaint_observer(move |_| {
        if std::thread::current().id() != test {
            repaints.report();
        }
    });
    fx.room(DIALOG_ROOM).host(host);
    fx.settle();
    Rig { fx, panel, store, reports, applied }
}

/// Room for the filters beside the list, and too narrow for the details pane: details open in a dialog.
const DIALOG_ROOM: Vec2 = Vec2::new(840.0, 720.0);
/// Room for the details pane too.
const PANE_ROOM: Vec2 = Vec2::new(1120.0, 720.0);
/// A dock column: the filters and the sample text are in popovers.
const COLUMN_ROOM: Vec2 = Vec2::new(360.0, 720.0);

impl Rig {
    /// Runs `job` on a thread of its own.
    fn run(&self, job: Task) -> Running {
        Running::start(job, &self.reports)
    }

    /// A stop for a job of this panel, and what the fake store calls at it.
    fn stop(&self) -> (Stop, impl FnOnce() + Send + use<>) {
        Stop::new(&self.reports)
    }

    fn named(&self, role: Role, name: &str) -> Target {
        self.fx
            .by_role(role)
            .into_iter()
            .find(|target| {
                craft_ui::testing::access::name(self.fx.tree(), target.node)
                    .is_some_and(|found| found == name || found.starts_with(&format!("{name},")))
            })
            .unwrap_or_else(|| panic!("no {role:?} named `{name}` on screen: {:?}", self.shown_texts()))
    }

    /// The texts on screen, for the message of a failed lookup.
    fn shown_texts(&self) -> Vec<String> {
        self.fx.texts().iter().map(|painted| painted.text.to_string()).collect()
    }

    /// Presses the notice action named `name`: a link beside the message, a button when the actions stack.
    fn click_notice_action(&mut self, name: &str) {
        let target = [Role::LINK, Role::BUTTON]
            .into_iter()
            .find_map(|role| {
                (self.fx.by_role(role).into_iter()).find(|target| craft_ui::testing::access::name(self.fx.tree(), target.node) == Some(name))
            })
            .unwrap_or_else(|| panic!("no notice action `{name}` on screen"));
        self.fx.click(&target);
        self.fx.settle();
    }

    /// Presses the control named `name`.
    #[track_caller]
    fn click(&mut self, name: &str) {
        let Some(target) = self.fx.by_label(name) else { panic!("no control `{name}` on screen: {:?}", self.shown_texts()) };
        self.fx.click(&target);
        self.fx.settle();
    }

    /// Presses the control named `name` as an automation client's injected click.
    fn click_injected(&mut self, name: &str) {
        let target = self.fx.by_label(name).unwrap_or_else(|| panic!("no control `{name}` on screen"));
        self.click_injected_target(&target);
    }

    fn click_injected_target(&mut self, target: &Target) {
        let host = WindowHost::of(self.fx.ctx());
        host.inject_click(ViewportId::ROOT, target.rect.center(), PointerButton::Primary, 1, Default::default(), false);
        self.fx.run_injected().settle();
    }

    fn type_into(&mut self, name: &str, text: &str) {
        let target = self.fx.by_label(name).unwrap_or_else(|| panic!("no field `{name}` on screen"));
        self.fx.click(&target);
        self.fx.type_text(text);
        self.fx.settle();
    }

    /// Empties the field named `name`.
    fn clear(&mut self, name: &str) {
        let target = self.fx.by_label(name).unwrap_or_else(|| panic!("no field `{name}` on screen"));
        self.fx.click(&target);
        self.fx.key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE).settle();
    }

    fn key(&mut self, key: Key) {
        self.fx.key(key, Modifiers::NONE);
        self.fx.settle();
    }

    fn present(&self, text: &str) -> bool {
        self.fx.by_label(text).is_some() || self.fx.texts().iter().any(|painted| painted.text == text)
    }

    fn allow(&mut self) {
        self.panel.borrow_mut().set_downloads_allowed(true).unwrap();
        self.fx.settle();
    }

    fn has_installed(&self, family: &str) -> bool {
        self.panel.borrow().installed().iter().any(|f| f.name == family)
    }

    /// Whether a text on screen, or what a screen reader says of one, starts with `text`: a card shows why a job failed,
    /// and its description says what failed, too.
    fn says(&self, text: &str) -> bool {
        let tree = self.fx.tree();
        self.fx.texts().iter().any(|painted| painted.text.starts_with(text))
            || tree.keys().into_iter().any(|key| tree.description_of(key).is_some_and(|said| said.starts_with(text)))
    }

    /// A point of the card named `family` with no control at it.
    fn on_card(&self, family: &str) -> Pos2 {
        let card = self.named(Role::LIST_ITEM, family).rect;
        Pos2::new(card.left() + 4.0, card.top() + 4.0)
    }

    /// Selects the card named `family` with a click.
    fn select(&mut self, family: &str) {
        let at = self.on_card(family);
        self.fx.click_at(at).settle();
    }

    /// Moves the pointer over the card named `family`, which shows its controls.
    fn point_at(&mut self, family: &str) {
        let at = self.on_card(family);
        self.fx.frame(vec![moved(at)]).settle();
    }

    /// Opens the details of the card named `family` with a double click.
    #[track_caller]
    fn open(&mut self, family: &str) {
        let at = self.on_card(family);
        // Past the double-click time of an earlier click.
        self.fx.advance(1.0);
        self.fx.click_at(at).click_at(at).settle();
        assert_eq!(self.panel.borrow().details_family().as_deref(), Some(family));
    }

    /// Opens the menu of the card named `family`.
    #[track_caller]
    fn open_menu(&mut self, family: &str) {
        let at = self.on_card(family);
        self.fx.frame(vec![moved(at)]).frame(vec![secondary(at, true)]).frame(vec![secondary(at, false)]).settle();
        assert!(self.present("Show Details"), "the card's menu is open: {:?}", self.shown_texts());
    }

    /// Picks `item` in the menu of the card named `family`.
    #[track_caller]
    fn choose(&mut self, family: &str, item: &str) {
        self.open_menu(family);
        self.click(item);
    }

    /// Whether the menu of the card named `family` has `item`.
    #[track_caller]
    fn offers(&mut self, family: &str, item: &str) -> bool {
        self.open_menu(family);
        let offered = self.present(item);
        self.key(Key::Escape);
        offered
    }

    /// Removes the family of the card named `family` from the card's menu, and confirms it.
    #[track_caller]
    fn remove(&mut self, family: &str) {
        self.choose(family, "Remove…");
        assert!(self.present(&format!("Remove {family}?")));
        self.click_in_sheet("Remove");
    }

    /// The answer `name` of the question about downloads, which is the lowest button of the name: the note over the list
    /// has an Allow Downloads too.
    #[track_caller]
    fn answer(&self, name: &str) -> Target {
        assert!(self.present("Allow font downloads?"), "{:?}", self.shown_texts());
        let mut buttons = self.fx.by_role(Role::BUTTON);
        buttons.retain(|target| craft_ui::testing::access::name(self.fx.tree(), target.node) == Some(name));
        let lowest = buttons.into_iter().max_by(|a, b| a.rect.top().total_cmp(&b.rect.top()));
        lowest.unwrap_or_else(|| panic!("no answer `{name}`"))
    }

    /// Answers the question about downloads with Allow Downloads.
    fn allow_and_go_on(&mut self) {
        let allow = self.answer("Allow Downloads");
        self.fx.click(&allow).settle();
    }

    /// Whether a control on screen cancels a download:a card's or the sheet's Cancel, or a style's.
    fn can_cancel(&self) -> bool {
        let named = |target: &Target| craft_ui::testing::access::name(self.fx.tree(), target.node).is_some_and(|found| is_button("Cancel", found));
        self.fx.by_role(Role::BUTTON).iter().any(named)
    }
}

/// Whether the button named `found` is the button `name` or that of one style, as "Install Bold" is for "Install".
fn is_button(name: &str, found: &str) -> bool {
    let style = found.strip_prefix(name).is_some_and(|rest| rest.starts_with(' ') && rest != " All");
    found == name || (style && matches!(name, "Install" | "Remove" | "Cancel"))
}

#[trial]
fn nothing_downloads_without_consent() {
    let mut rig = setup("consent");
    assert!(rig.present("Downloads are off"), "{:?}", rig.shown_texts());
    rig.open("Hack");

    rig.click("Install All");
    assert!(rig.present("Download from Google Fonts?"));
    rig.click("Cancel");
    assert!(rig.store.calls().is_empty());
    assert!(!rig.panel.borrow().downloads_allowed());
    assert!(!rig.present("Download from Google Fonts?"));
    rig.key(Key::Escape);

    // Allowed from the note, a preview downloads without asking and installs nothing.
    rig.type_into("Search", "Hack");
    rig.click_notice_action("Allow Downloads");
    assert!(rig.panel.borrow().downloads_allowed());
    assert!(!rig.present("Downloads are off"));
    rig.store.fail_next("Download failed");
    rig.choose("Hack", "Preview");
    rig.store.fail_next("Download failed again");
    rig.click_injected("Retry");
    assert!(rig.present("Retry"));
    rig.panel.borrow_mut().allow_injected_installs(false);
    rig.click_injected("Retry");
    assert!(rig.present(ONLY_THE_USER));
    assert_eq!(rig.store.calls().len(), 2);
    rig.click("Retry");
    assert!(!rig.present("Retry"));
    assert!(!rig.present(ONLY_THE_USER));
    assert_eq!(rig.store.calls(), [Call::Download("Hack".into()), Call::Download("Hack".into()), Call::Download("Hack".into())]);
    assert!(!rig.has_installed("Hack"));
}

#[trial]
fn a_worker_refusal_restores_the_download_retry() {
    let deferred = Arc::new(Deferred::default());
    let mut rig = setup_jobs("refused-download-retry", Arc::new(MemorySections::default()), deferred.clone());
    rig.allow();
    rig.type_into("Search", "Hack");
    rig.store.fail_next("Download failed");
    rig.choose("Hack", "Preview");
    deferred.runner()();
    rig.fx.settle();
    assert!(rig.present("Retry"));
    let before = rig.store.calls();

    rig.click_injected("Retry");
    assert!(rig.panel.borrow().is_busy());
    assert!(!rig.present("Retry"));
    rig.panel.borrow_mut().allow_injected_installs(false);
    deferred.runner()();
    rig.fx.settle();
    assert!(rig.present(ONLY_THE_USER));
    assert!(rig.present("Retry"));
    assert_eq!(rig.store.calls(), before);

    rig.click("Retry");
    rig.click("Cancel");
    deferred.runner()();
    rig.fx.settle();
    assert!(!rig.present("Retry"));
    assert_eq!(rig.store.calls(), before);
}

/// What the panel says when it refuses a change an injected click asked for.
const ONLY_THE_USER: &str = "Only you can make this change, with your own click or key press. An automation client can't.";

/// Only a person's click allows downloads. The host controls whether an injected click can install.
#[trial]
fn injected_clicks_install_only_what_the_user_and_the_host_allow() {
    let mut rig = setup("injected");
    rig.type_into("Search", "Hack");
    rig.click_injected("Allow font downloads");
    assert!(!rig.panel.borrow().downloads_allowed(), "the switch");
    assert!(rig.present(ONLY_THE_USER));
    rig.click_injected("Install");
    let allow = rig.answer("Allow Downloads");
    rig.click_injected_target(&allow);
    assert!(!rig.panel.borrow().downloads_allowed(), "the question under the list");
    assert!(rig.store.calls().is_empty());
    assert!(rig.present(ONLY_THE_USER));

    rig.click_injected("Install");
    rig.panel.borrow_mut().allow_injected_installs(false);
    rig.allow_and_go_on();
    assert!(!rig.panel.borrow().downloads_allowed());
    assert!(rig.store.calls().is_empty());
    assert!(rig.present(ONLY_THE_USER));

    rig.click("Allow font downloads");
    assert!(rig.panel.borrow().downloads_allowed(), "the person's click turns downloads on");
    assert!(!rig.present(ONLY_THE_USER), "the user's change takes the notice away");

    rig.panel.borrow_mut().allow_injected_installs(false);
    rig.click_injected("Install");
    assert!(rig.store.calls().is_empty(), "the host confines automation");
    assert!(rig.present(ONLY_THE_USER));

    rig.panel.borrow_mut().allow_injected_installs(true);
    rig.panel.borrow_mut().set_downloads_allowed(false).unwrap();
    rig.fx.settle();
    assert!(!rig.store.craft_apps_only(), "the default shares fonts");
    rig.click_injected("Install");
    rig.allow_and_go_on();
    assert!(rig.panel.borrow().downloads_allowed(), "the person's click turns downloads on");
    assert!(rig.has_installed("Hack"));
    assert_eq!(rig.store.calls(), [Call::Install("Hack".into())]);
    assert_eq!(rig.store.available_to_all_choice("Hack", &[]), Some(false));
    assert!(!rig.present(ONLY_THE_USER));

    rig.open("Hack");
    rig.click("Remove All");
    let before = rig.store.calls().len();
    rig.store.fail_next("Download failed");
    let install = rig.sheet_button("Install");
    rig.click_injected_target(&install);
    assert!(rig.present("Retry"));
    rig.key(Key::Escape);
    rig.panel.borrow_mut().allow_injected_installs(false);
    rig.click_injected("Retry");
    assert!(rig.present(ONLY_THE_USER));
    assert_eq!(rig.store.calls().len(), before + 1);
    rig.click("Retry");
    assert!(rig.has_installed("Hack"));
    assert!(!rig.present("Retry"));
    assert!(!rig.present(ONLY_THE_USER));
    assert_eq!(
        rig.store.calls()[before..],
        [Call::InstallFile("Hack".into(), HACK.into()), Call::InstallFile("Hack".into(), HACK.into()), Call::MakeAvailable("Hack".into())]
    );
    assert_eq!(rig.store.available_to_all_choice("Hack", &[]), Some(true));
    rig.open("Hack");
    assert!(rig.present("Available to all apps"));
}

#[trial]
fn an_injected_install_requires_an_automation_installer_when_sharing_is_supported() {
    let deferred = Arc::new(Deferred::default());
    let mut rig = setup_jobs("missing-automation-installer", Arc::new(MemorySections::default()), deferred.clone());
    rig.allow();
    rig.open("Hack");
    rig.store.set_automation_installer(false);
    rig.click_injected("Install All");
    assert!(rig.present(ONLY_THE_USER));
    assert!(!rig.panel.borrow().is_busy());

    rig.store.set_automation_installer(true);
    rig.click_injected("Install All");
    assert!(rig.panel.borrow().is_busy());
    rig.store.set_automation_installer(false);
    deferred.runner()();
    rig.fx.settle();
    assert!(rig.present(ONLY_THE_USER));
    assert!(!rig.panel.borrow().is_busy());
    assert!(rig.store.calls().is_empty());

    rig.click("Install All");
    deferred.runner()();
    rig.fx.settle();
    assert!(rig.has_installed("Hack"));
}

#[trial]
fn the_open_details_sheet_reports_a_refused_install_choice() {
    let mut rig = setup("injected-details");
    rig.allow();
    rig.open("Hack");
    rig.click("More Install All options");
    rig.click_injected("Install for All Apps");

    let sheet = rig.named(Role::DIALOG, "Font Details");
    let notice = rig.named(Role::ALERT, ONLY_THE_USER);
    let tree = rig.fx.tree();
    let mut ancestors = std::iter::successors(tree.parent_of_key(notice.node), |node| tree.parent_of_key(*node));
    assert!(ancestors.any(|node| node == sheet.node), "the menu choice was refused inside the sheet");
    assert!(rig.store.calls().is_empty());

    rig.click("Install All");
    assert!(rig.has_installed("Hack"));
    assert!(!rig.present(ONLY_THE_USER));
}

/// A panel in a dock column says that a change an injected click made in the filters popover was refused.
#[trial]
fn a_refused_change_is_told_in_a_narrow_panel() {
    let mut rig = setup("injected-narrow");
    rig.fx.room(COLUMN_ROOM);
    rig.fx.settle();
    rig.click("Filters");
    rig.click_injected("Allow font downloads");
    assert!(!rig.panel.borrow().downloads_allowed());
    assert!(rig.present(ONLY_THE_USER));
}

#[trial]
fn injected_source_changes_and_restricted_updates_are_refused() {
    let mut rig = setup("injected-sources");
    let host = host_with(Arc::new(MemorySections::default()), Arc::new(InlineJobs));
    let panel = Rc::clone(&rig.panel);
    rig.fx = Fixture::new(move |ui| {
        FontSources::new(&mut panel.borrow_mut()).show(ui);
    });
    rig.fx.in_room(Room::Window).host(Arc::clone(&host)).settle();
    rig.type_into("Index address", "https://example.com/fonts.json");
    rig.click_injected("Add");
    assert!(rig.store.user_sources().is_empty());
    assert!(rig.present(ONLY_THE_USER));

    rig.click("Add");
    assert!(rig.present("Remove"));
    assert!(!rig.present(ONLY_THE_USER));
    rig.click_injected("Remove");
    assert!(!rig.store.user_sources().is_empty());
    assert!(rig.present(ONLY_THE_USER));
    rig.click("Remove");
    assert!(rig.store.user_sources().is_empty());
    assert!(!rig.present(ONLY_THE_USER));

    rig.allow();
    rig.panel.borrow_mut().allow_injected_installs(false);
    rig.click_injected("Update sources");
    assert!(rig.present(ONLY_THE_USER));
    assert!(!rig.panel.borrow().fetching_sources());

    rig.panel.borrow_mut().allow_injected_installs(true);
    rig.type_into("Index address", "https://example.com/fonts.json");
    rig.click("Add");
    rig.click_injected("Update sources");
    assert!(!rig.present(ONLY_THE_USER));

    let panel = Rc::clone(&rig.panel);
    rig.fx = Fixture::new(move |ui| {
        FontsPanelView::new(&mut panel.borrow_mut()).show(ui);
    });
    rig.fx.in_room(Room::Window).host(host).settle();
    rig.panel.borrow_mut().allow_injected_installs(false);
    rig.click("Try Again");
    assert!(!rig.present(ONLY_THE_USER));
    rig.click_injected("Try Again");
    assert!(rig.present(ONLY_THE_USER));
}

/// An update of the sources whose job the host drops unrun, as when its thread can't start, says why until one succeeds.
#[trial]
fn a_source_update_the_host_drops_says_so_and_can_be_repeated() {
    let deferred = Arc::new(Deferred::default());
    let mut rig = setup_jobs("dropped-source-update", Arc::new(MemorySections::default()), deferred.clone());
    // The start-up copy's runner.
    deferred.runner()();
    rig.allow();
    let panel = Rc::clone(&rig.panel);
    rig.fx = Fixture::new(move |ui| {
        FontSources::new(&mut panel.borrow_mut()).show(ui);
    });
    rig.fx.in_room(Room::Window).host(host_with(Arc::new(MemorySections::default()), deferred.clone())).settle();

    rig.click("Update sources");
    drop(deferred.runner());
    rig.fx.settle();
    assert!(rig.present(NOT_STARTED), "{:?}", rig.shown_texts());
    assert!(!rig.panel.borrow().fetching_sources());

    rig.click("Update sources");
    deferred.runner()();
    rig.fx.settle();
    assert!(!rig.present(NOT_STARTED));
    assert!(!rig.panel.borrow().fetching_sources());
}

const NOT_STARTED: &str = "the background job couldn't start";

/// The font sources show the UTC day the font list was issued, whatever this computer's time zone: both seconds at a
/// midnight, a leap day, both sides of the year 9999, and nothing for a day past the last one written.
#[trial]
fn the_font_list_is_dated_by_its_utc_day() {
    let mut rig = setup("issued-date");
    let panel = Rc::clone(&rig.panel);
    rig.fx = Fixture::new(move |ui| {
        FontSources::new(&mut panel.borrow_mut()).show(ui);
    });
    rig.fx.in_room(Room::Window).host(host_with(Arc::new(MemorySections::default()), Arc::new(InlineJobs))).settle();
    for (issued, date) in [
        (0, "1970-01-01"),
        (1_709_164_800, "2024-02-29"),
        (1_767_225_599, "2025-12-31"),
        (1_767_225_600, "2026-01-01"),
        (253_402_300_799, "9999-12-31"),
        (253_402_300_800, "+10000-01-01"),
        (8_210_266_876_799, "+262142-12-31"),
        (8_210_266_876_800, ""),
        (i64::MAX.cast_unsigned(), ""),
        (u64::MAX, ""),
    ] {
        rig.panel.borrow_mut().set_index(Ok(index().with_issued(Some(issued))));
        rig.fx.settle();
        let expected = format!("Font list from {date}");
        let shown = rig.shown_texts().into_iter().find(|text| text.starts_with("Font list from"));
        assert_eq!(shown.as_deref().map(str::trim_end), Some(expected.trim_end()), "issued at {issued}");
    }
}

#[trial]
fn host_settings_update_preserves_panel_state_and_persists() {
    let sections = Arc::new(MemorySections::default());
    let host = host_with(sections.clone(), Arc::new(InlineJobs));
    let mut rig = setup_with("host-settings-update", sections);
    rig.type_into("Search", "Hack");
    rig.open("Hack");
    let results = rig.panel.borrow().results();
    let mut settings = rig.panel.borrow().settings().clone();
    settings.size = 72.0;
    rig.panel.borrow_mut().set_settings(settings.clone());
    rig.fx.settle();
    {
        let panel = rig.panel.borrow();
        assert_eq!(panel.settings(), &settings);
        assert_eq!(panel.details_family().as_deref(), Some("Hack"));
        assert_eq!(panel.results(), results);
    }
    assert_eq!(host.setting::<FontsPanelSettings>(), settings);

    // The host can change the persisted section while the panel is hidden.
    let mut other = settings.clone();
    other.size = 48.0;
    host.set_setting(&other);
    rig.panel.borrow_mut().set_settings(settings.clone());
    rig.fx.settle();
    assert_eq!(host.setting::<FontsPanelSettings>(), settings);
}

#[trial]
fn queued_installs_run_one_runner_in_request_order() {
    let deferred = Arc::new(Deferred::default());
    let mut rig = setup_jobs("queue", Arc::new(MemorySections::default()), deferred.clone());
    rig.allow();
    // Each card offers its own Install; a card whose job is queued shows progress instead, so the second press lands on
    // the next family.
    rig.click("Install");
    rig.click("Install");

    // A host-side settings update must preserve queued installs.
    let mut settings = rig.panel.borrow().settings().clone();
    settings.size = 48.0;
    rig.panel.borrow_mut().set_settings(settings);
    rig.fx.settle();

    // The cards' specimens load their faces through the same jobs; only the install runners count here.
    let mut spawned: Vec<Task> = std::mem::take(&mut *deferred.0.lock().unwrap_or_else(PoisonError::into_inner))
        .into_iter()
        .filter(|(name, _)| name != FACE_JOBS)
        .map(|(_, job)| job)
        .collect();
    assert_eq!(spawned.len(), 1, "one runner drains the queue");
    assert!(rig.store.calls().is_empty(), "nothing runs before the runner does");
    spawned.remove(0)();
    assert_eq!(rig.store.calls(), [Call::Install("Amiri".into()), Call::Install("Hack".into()), Call::MakeAvailable("Hack".into())]);
}

/// A host that drops the panel's runner while `refuse` is set, as when a thread can't start, and else keeps it for the
/// test.
#[derive(Default)]
struct Refusing {
    refuse: AtomicBool,
    jobs: Deferred,
}

impl Jobs for Refusing {
    fn spawn(&self, name: &str, job: Task) {
        if name == FACE_JOBS || !self.refuse.load(Ordering::SeqCst) {
            self.jobs.spawn(name, job);
        }
    }
}

/// An install whose runner the host can't start fails with a Retry, and the retry runs.
#[trial]
fn an_install_the_host_cannot_start_fails_and_can_be_retried() {
    let jobs = Arc::new(Refusing::default());
    let mut rig = setup_jobs("refused-runner", Arc::new(MemorySections::default()), jobs.clone());
    // The start-up copy's runner.
    jobs.jobs.runner()();
    rig.allow();
    rig.type_into("Search", "Hack");

    jobs.refuse.store(true, Ordering::SeqCst);
    rig.click("Install");
    assert!(rig.present("Retry"), "the refused install failed: {:?}", rig.shown_texts());
    assert!(!rig.panel.borrow().is_busy(), "nothing is left queued");
    assert!(rig.store.calls().is_empty());

    jobs.refuse.store(false, Ordering::SeqCst);
    rig.click("Retry");
    assert!(rig.panel.borrow().is_busy(), "the retry is queued");
    jobs.jobs.runner()();
    rig.fx.settle();
    assert!(rig.has_installed("Hack"));
    assert!(!rig.present("Retry"));
}

/// A runner dropped after it was accepted ends every install that waited for it, and a later request starts another.
#[trial]
fn dropping_the_runner_fails_every_waiting_install() {
    let deferred = Arc::new(Deferred::default());
    let mut rig = setup_jobs("dropped-runner", Arc::new(MemorySections::default()), deferred.clone());
    rig.allow();
    // Amiri's, then Hack's.
    rig.click("Install");
    rig.click("Install");
    drop(deferred.runner());
    rig.fx.settle();
    assert!(!rig.panel.borrow().is_busy(), "neither install is left queued");
    assert!(rig.store.calls().is_empty());

    rig.type_into("Search", "Hack");
    rig.click("Retry");
    deferred.runner()();
    rig.fx.settle();
    assert!(rig.has_installed("Hack"));
    assert_eq!(rig.store.calls(), [Call::Install("Hack".into()), Call::MakeAvailable("Hack".into())]);
}

/// An install that panics fails with a Retry, and the installs after it still run.
#[trial]
fn an_install_that_panics_leaves_the_queue_running() {
    let deferred = Arc::new(Deferred::default());
    let mut rig = setup_jobs("panicking-install", Arc::new(MemorySections::default()), deferred.clone());
    rig.allow();
    rig.store.fail_next_with(|| panic!("the install panics"));
    // Amiri's, which panics, then Hack's.
    rig.click("Install");
    rig.click("Install");
    deferred.runner()();
    rig.fx.settle();
    assert!(rig.has_installed("Hack"), "the install after it ran");
    assert!(!rig.panel.borrow().is_busy(), "the install that panicked has ended");
    rig.type_into("Search", "Amiri");
    assert!(rig.present("Retry"), "Amiri's install failed: {:?}", rig.shown_texts());
}

/// A panic after the store wrote the family's files still lists the family.
#[trial]
fn an_install_that_panics_after_writing_its_files_lists_the_family() {
    let mut rig = setup("panic-after-write");
    rig.allow();
    rig.type_into("Search", "Hack");
    rig.store.after_next_install(|| panic!("the install panics"));
    rig.click("Install");
    assert!(rig.has_installed("Hack"));
    assert!(!rig.panel.borrow().is_busy());
}

/// A panic while the installed family is copied to the system fonts leaves it installed, with the copy to try again.
#[trial]
fn a_copy_that_panics_leaves_the_family_installed() {
    let mut rig = setup("panic-in-copy");
    rig.allow();
    rig.type_into("Search", "Hack");
    rig.store.before_next_copy(|| panic!("the copy panics"));
    rig.click("Install");
    assert!(rig.has_installed("Hack"));
    assert!(!rig.present("Retry"), "the install itself did not fail");
    rig.open("Hack");
    assert!(rig.present(COPY_STOPPED), "{:?}", rig.shown_texts());
    rig.click("Make available to all apps");
    assert!(rig.present("Available to all apps"));
    assert!(!rig.present(COPY_STOPPED));
}

const COPY_STOPPED: &str = "Couldn't copy to your system's fonts folder: the background job stopped unexpectedly";

/// A family's switch whose runner the host can't start reports it with the family until the switch succeeds.
#[trial]
fn a_switch_the_host_cannot_start_reports_it_with_the_family() {
    let jobs = Arc::new(Refusing::default());
    let mut rig = setup_jobs("refused-switch", Arc::new(MemorySections::default()), jobs.clone());
    rig.allow();
    rig.type_into("Search", "Hack");
    rig.click("Install");
    jobs.jobs.runner()();
    rig.fx.settle();
    rig.open("Hack");

    jobs.refuse.store(true, Ordering::SeqCst);
    rig.click("Keep in Craft apps only");
    let failure = "Couldn't save where this family should be available: the background job couldn't start";
    assert!(rig.present(failure), "{:?}", rig.shown_texts());
    assert!(!rig.panel.borrow().is_busy());

    jobs.refuse.store(false, Ordering::SeqCst);
    rig.click("Keep in Craft apps only");
    jobs.jobs.runner()();
    rig.fx.settle();
    assert!(rig.present("Kept in Craft apps only"));
    assert!(!rig.present(failure));
}

/// A download that panics after its Cancel ends as canceled, with no failure to retry.
#[trial]
fn a_canceled_install_that_panics_offers_install_again() {
    let deferred = Arc::new(Deferred::default());
    let mut rig = setup_jobs("panic-after-cancel", Arc::new(MemorySections::default()), deferred.clone());
    rig.allow();
    rig.type_into("Search", "Hack");
    let (download, hold) = rig.stop();
    rig.store.fail_next_with(move || {
        hold();
        panic!("the download panics");
    });
    rig.click("Install");
    let runner = rig.run(deferred.runner());
    download.wait(&runner);
    rig.click("Cancel");
    download.release();
    runner.join();
    rig.fx.settle();
    assert_eq!(canceled_announcements(&rig.fx), 1);
    assert!(rig.present("Install"));
    assert!(!rig.present("Retry"));
}

impl Rig {
    /// The names of the family cards on screen.
    fn cards(&self) -> Vec<String> {
        (self.fx.by_role(Role::LIST_ITEM).into_iter())
            .filter_map(|target| craft_ui::testing::access::name(self.fx.tree(), target.node).map(str::to_owned))
            .collect()
    }
}

/// With the keyboard on a card, Cmd/Ctrl+F puts it in the search field: typed text searches.
#[trial]
fn find_puts_the_keyboard_in_the_search_field() {
    let mut rig = setup("find");
    let card = rig.named(Role::LIST_ITEM, "Hack");
    rig.fx.click_at(Pos2::new(card.rect.left() + 4.0, card.rect.top() + 4.0));
    rig.fx.settle();
    rig.fx.key(Key::F, Modifiers::COMMAND);
    rig.fx.settle();
    rig.fx.type_text("Ubuntu");
    rig.fx.settle();
    let cards = rig.cards();
    assert!(!cards.is_empty() && cards.iter().all(|name| !name.starts_with("Hack")), "the search keeps only Ubuntu: {cards:?}");
}

/// A press outside the details sheet closes it and reaches nothing below: the card under it does not open.
#[trial]
fn a_press_outside_the_details_sheet_closes_it() {
    let mut rig = setup("outside");
    let other = rig.fx.by_role(Role::LIST_ITEM).into_iter().last().expect("a second card");
    rig.open("Hack");
    let beside = other.rect.right_bottom() - Vec2::splat(4.0);
    let sheet = rig.named(Role::DIALOG, "Font Details").rect;
    assert!(!sheet.contains(beside));
    rig.fx.click_at(beside);
    rig.fx.settle();
    assert_eq!(rig.panel.borrow().details_family(), None, "the sheet closed and no other family opened");
}

#[trial]
fn installs_are_copied_to_the_system_fonts_folder_unless_kept_in_craft_apps() {
    let mut rig = setup("os-copy");
    rig.allow();
    let conflict = Conflict { postscript: Some("Hack-Regular".into()), path: PathBuf::from("/fonts/Hack-Regular.ttf") };
    rig.store.refuse_next(vec![conflict.clone()]);
    rig.type_into("Search", "Hack");
    rig.click("Install");
    assert_eq!(rig.store.calls(), [Call::Install("Hack".into()), Call::MakeAvailable("Hack".into())]);
    assert!(rig.has_installed("Hack"));
    let refusal = "Not copied to your system's fonts folder: /fonts/Hack-Regular.ttf already has the font name Hack-Regular";
    rig.named(Role::ALERT, refusal);
    rig.panel.borrow_mut().set_tab(Tab::Installed);
    rig.fx.settle();
    rig.open("Ubuntu");
    rig.named(Role::ALERT, refusal);
    rig.key(Key::Escape);
    rig.panel.borrow_mut().set_tab(Tab::Catalogue);
    rig.fx.settle();
    rig.open("Hack");
    let sheet = rig.named(Role::DIALOG, "Font Details");
    let alert = rig.named(Role::ALERT, refusal);
    let tree = rig.fx.tree();
    assert!(std::iter::successors(tree.parent_of_key(alert.node), |node| tree.parent_of_key(*node)).any(|node| node == sheet.node));
    assert_eq!(rig.fx.texts().iter().filter(|painted| painted.text == refusal).count(), 1);

    // The setting decides what Install does from now on; Hack stays as it is.
    rig.key(Key::Escape);
    rig.click("Keep fonts in Craft apps only");
    assert!(rig.store.craft_apps_only());
    rig.named(Role::ALERT, refusal);
    assert_eq!(rig.store.calls().len(), 2);
    rig.open("Hack");
    rig.click("Remove All");
    assert!(!rig.present(refusal));
    rig.click("Install All");
    assert_eq!(rig.store.calls()[2..], [Call::Remove("Hack".into()), Call::Install("Hack".into())]);
    assert!(rig.present("Kept in Craft apps only"));

    rig.store.fail_next_sharing_choice("Settings are busy");
    rig.click("Make available to all apps");
    assert!(rig.present("Couldn't save where this family should be available: Settings are busy"));
    assert_eq!(rig.store.available_to_all_choice("Hack", &[]), Some(false));

    rig.click("Make available to all apps");
    assert_eq!(rig.store.calls().last(), Some(&Call::MakeAvailable("Hack".into())));
    assert!(rig.present("Available to all apps"));

    rig.store.fail_next_sharing_choice("Settings are busy");
    rig.click("Keep in Craft apps only");
    assert!(rig.present("Couldn't save where this family should be available: Settings are busy"));
    rig.store.refuse_next(vec![conflict.clone()]);
    rig.click("Make available to all apps");
    assert!(rig.store.is_available_to_all("Hack", &[]));
    assert!(rig.present(refusal));
    assert!(!rig.present("Available to all apps"));
    rig.click("Make available to all apps");
    assert!(rig.present("Available to all apps"));

    rig.store.fail_next_withdrawal("Folder is busy");
    rig.click("Keep in Craft apps only");
    assert!(rig.present("Couldn't remove copies from your system's fonts folder: Folder is busy"));
    assert_eq!(rig.store.available_to_all_choice("Hack", &[]), Some(false));
}

/// Copies that stay in the system's fonts folder are named until they are gone.
#[trial]
fn copies_left_in_the_system_fonts_folder_stay_reported() {
    let mut rig = setup("os-copy-left");
    rig.allow();
    let conflict = Conflict { postscript: Some("Hack-Regular".into()), path: PathBuf::from("/fonts/Hack-Regular.ttf") };
    let refusal = "Not copied to your system's fonts folder: /fonts/Hack-Regular.ttf already has the font name Hack-Regular";
    rig.type_into("Search", "Hack");
    rig.click("Install");
    rig.open("Hack");
    rig.store.fail_next_withdrawal("Folder is busy");
    rig.click("Keep in Craft apps only");
    let withdrawal = "Couldn't remove copies from your system's fonts folder: Folder is busy";
    rig.key(Key::Escape);
    rig.named(Role::ALERT, withdrawal);
    rig.open("Hack");
    assert!(rig.present(withdrawal));
    let copies = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("panel/os-copy-left");
    let first = copies.join("first.ttf");
    let second = copies.join("second.ttf");
    std::fs::write(&first, b"changed").unwrap();
    std::fs::write(&second, b"changed").unwrap();
    rig.store.leave_on_next_withdrawal(vec![first.clone(), second.clone()]);
    rig.click("Keep in Craft apps only");
    assert!(!rig.store.is_available_to_all("Hack", &[]));
    let prefix = "Left in your system's fonts folder because the copies changed";
    let leftovers = format!("{prefix}: {}, {}", first.display(), second.display());
    assert!(rig.present(&leftovers));
    assert!(!rig.present("Keep in Craft apps only"));

    rig.store.refuse_next(vec![conflict]);
    rig.click("Make available to all apps");
    rig.named(Role::ALERT, refusal);
    assert!(rig.present(&leftovers));
    rig.click("Keep in Craft apps only");
    assert!(!rig.present(refusal));
    assert!(rig.present(&leftovers));

    rig.fx.frame(vec![Event::WindowFocused(false)]);
    std::fs::remove_file(first).unwrap();
    rig.fx.frame(vec![Event::WindowFocused(true)]).settle();
    assert!(rig.present(&format!("{prefix}: {}", second.display())));
    assert!(!rig.present("Keep in Craft apps only"));

    std::fs::remove_file(&second).unwrap();
    let copied = second.clone();
    rig.store.before_next_copy(move || std::fs::write(copied, b"new copy").unwrap());
    rig.click("Make available to all apps");
    assert!(second.is_file());
    assert!(!rig.present(&format!("{prefix}: {}", second.display())));
    assert!(rig.present("Available to all apps"));
    rig.click("Keep in Craft apps only");
    assert!(rig.present("Kept in Craft apps only"));
    rig.key(Key::Escape);
    assert!(!rig.present(withdrawal));
}

#[trial]
fn each_family_keeps_its_system_fonts_choice_across_starts() {
    // Ubuntu, installed by an earlier run with no choice recorded, follows the default.
    let seed = |dir: &Path| {
        std::fs::create_dir_all(dir.join("Ubuntu")).unwrap();
        std::fs::write(dir.join("Ubuntu/Ubuntu-Light.ttf"), epaint_default_fonts::UBUNTU_LIGHT).unwrap();
    };
    let mut rig = setup_seeded("os-choice", Arc::new(MemorySections::default()), Arc::new(InlineJobs), seed);
    assert_eq!(rig.store.calls(), [Call::MakeAvailable("Ubuntu".into())]);

    rig.allow();
    rig.open("Hack");
    rig.click("More Install All options");
    rig.click("Install for Craft Apps Only");
    assert_eq!(rig.store.calls()[1..], [Call::Install("Hack".into()), Call::Withdraw("Hack".into())]);
    assert!(rig.present("Kept in Craft apps only"));

    // The next start copies neither: Hack is kept in Craft apps, Ubuntu is there already.
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("panel").join("os-choice");
    let again = start(&root, rig.store.clone(), Arc::new(MemorySections::default()), Arc::new(InlineJobs));
    assert_eq!(again.store.calls().len(), 3);

    rig.store.withdraw("Ubuntu", &[]).unwrap();
    std::fs::remove_file(root.join("usr/share/fonts/Ubuntu-Light.ttf")).unwrap();
    rig.store.refuse_next(vec![Conflict { postscript: None, path: PathBuf::from("/fonts/Ubuntu-Light.ttf") }]);
    let mut again = start(&root, rig.store.clone(), Arc::new(MemorySections::default()), Arc::new(InlineJobs));
    let refusal = "Not copied to your system's fonts folder: /fonts/Ubuntu-Light.ttf is in the way";
    again.named(Role::ALERT, refusal);
    let hack_refusal = "Not copied to your system's fonts folder: /fonts/Hack-Regular.ttf is in the way";
    again.store.refuse_next(vec![Conflict { postscript: None, path: PathBuf::from("/fonts/Hack-Regular.ttf") }]);
    again.open("Hack");
    again.click("Make available to all apps");
    let summary = "The fonts for Hack, Ubuntu couldn't be updated in your system's fonts folder. Open a family to see why.";
    again.named(Role::ALERT, summary);
    again.named(Role::ALERT, hack_refusal);
    again.key(Key::Escape);
    again.named(Role::ALERT, summary);
    assert!(!again.present(hack_refusal));
    again.panel.borrow_mut().set_tab(Tab::Installed);
    again.fx.settle();
    again.open("Ubuntu");
    assert_eq!(again.fx.texts().iter().filter(|painted| painted.text == refusal).count(), 1);
    again.click("Make available to all apps");
    assert!(!again.present(refusal));
    again.key(Key::Escape);
    assert!(!again.present(refusal));
    again.named(Role::ALERT, hack_refusal);

    for (name, keep_by_default) in [("injected-share-default", false), ("injected-keep-default", true)] {
        let mut rig = setup(name);
        rig.allow();
        rig.store.set_craft_apps_only(keep_by_default).unwrap();
        rig.open("Hack");
        rig.click_injected("Install All");
        let store = rig.store.clone();
        assert_eq!(store.available_to_all_choice("Hack", &[]), Some(false));
        assert_eq!(store.calls(), [Call::Install("Hack".into())]);
        drop(rig);

        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("panel").join(name);
        let mut rig = start(&root, store.clone(), Arc::new(MemorySections::default()), Arc::new(InlineJobs));
        assert!(rig.has_installed("Hack"));
        assert!(!store.is_available_to_all("Hack", &[]));
        assert_eq!(store.calls(), [Call::Install("Hack".into())]);
        rig.open("Hack");
        rig.click("Make available to all apps");
        assert!(store.is_available_to_all("Hack", &[]));
        assert_eq!(store.available_to_all_choice("Hack", &[]), Some(true));
        let before = store.calls();
        rig.click_injected("Remove All");
        assert!(rig.present(ONLY_THE_USER));
        assert!(!rig.panel.borrow().is_busy());
        assert!(rig.has_installed("Hack"));
        assert_eq!(store.calls(), before);
        rig.click("Keep in Craft apps only");
        assert!(!store.is_available_to_all("Hack", &[]));
        assert_eq!(store.available_to_all_choice("Hack", &[]), Some(false));
        rig.click_injected("Remove All");
        assert!(!rig.has_installed("Hack"));
        assert_eq!(store.available_to_all_choice("Hack", &[]), None);
    }
}

#[trial]
fn an_injected_install_is_kept_private_by_a_store_without_os_fonts() {
    let root = root("automation-store-without-os-fonts");
    let dir = root.join("store");
    let files = HashMap::from([(HACK.to_owned(), epaint_default_fonts::HACK_REGULAR.to_vec())]);
    let automation = Arc::new(FakeStore::new(&dir, files).without_os_fonts());
    automation.allow_downloads(true).unwrap();
    let store = Arc::new(FakeStore::new(dir, HashMap::new()).without_os_fonts().with_automation_store(automation.clone()));
    let mut rig = start(&root, store, Arc::new(MemorySections::default()), Arc::new(InlineJobs));
    rig.allow();
    rig.open("Hack");
    rig.click_injected("Install All");
    assert_eq!(automation.calls(), [Call::Install("Hack".into())]);
    assert_eq!(automation.available_to_all_choice("Hack", &[]), Some(false));
}

#[trial]
fn an_injected_install_overrides_the_automation_stores_initial_sharing_choice() {
    let root = root("automation-store-initial-sharing-choice");
    let dir = root.join("store");
    let files = HashMap::from([(HACK.to_owned(), epaint_default_fonts::HACK_REGULAR.to_vec())]);
    let automation = Arc::new(FakeStore::new(&dir, files));
    automation.allow_downloads(true).unwrap();
    let installed_store = automation.clone();
    automation.after_next_install(move || installed_store.set_available_to_all_choice("Hack", &[], true).unwrap());
    let store = Arc::new(FakeStore::new(dir, HashMap::new()).with_automation_store(automation.clone()));
    let mut rig = start(&root, store, Arc::new(MemorySections::default()), Arc::new(InlineJobs));
    rig.allow();
    rig.open("Hack");
    rig.click_injected("Install All");
    assert!(rig.has_installed("Hack"));
    assert_eq!(automation.available_to_all_choice("Hack", &[]), Some(false));
    assert_eq!(automation.calls(), [Call::Install("Hack".into())]);
}

#[trial]
fn injected_removal_is_refused_when_only_the_user_store_reports_os_copies() {
    let root = root("automation-removal-with-user-os-copies");
    let dir = root.join("store");
    let automation = Arc::new(FakeStore::new(&dir, HashMap::new()));
    let files = HashMap::from([(HACK.to_owned(), epaint_default_fonts::HACK_REGULAR.to_vec())]);
    let store = Arc::new(FakeStore::new(dir, files).with_automation_store(automation.clone()));
    let mut rig = start(&root, store.clone(), Arc::new(MemorySections::default()), Arc::new(InlineJobs));
    rig.allow();
    rig.open("Hack");
    rig.click("Install All");
    let file = store.installed_families()[0].dir.join("Hack-Regular.ttf");
    assert!(file.is_file());
    let removal = RemoveRequest::new("Hack", vec![file.clone()], true);
    assert!(store.removal_affects_os_fonts(&removal).unwrap());
    assert!(!automation.removal_affects_os_fonts(&removal).unwrap());
    let before = store.calls();

    rig.click_injected("Remove All");

    assert!(rig.present(ONLY_THE_USER));
    assert!(rig.has_installed("Hack"));
    assert!(file.is_file());
    assert!(store.is_available_to_all("Hack", &[]));
    assert_eq!(store.calls(), before);
    assert!(automation.calls().is_empty());

    // The user's answer to a question that injected input opened does not make the removal the user's.
    rig.key(Key::Escape);
    rig.fx.advance(1.0).settle();
    rig.open_menu("Hack");
    rig.click_injected("Remove…");
    rig.click_in_sheet("Remove");
    assert!(!rig.present("Remove Hack?") && rig.present(ONLY_THE_USER));
    assert!(rig.has_installed("Hack") && file.is_file());
    assert_eq!(store.calls(), before);

    rig.remove("Hack");
    assert!(!rig.has_installed("Hack"), "the user's own removal runs");
}

#[trial]
fn startup_copy_failures_share_one_notice_in_a_narrow_panel() {
    let root = root("copy-failures-in-dock");
    let store_dir = root.join("store");
    for family in ["Hack", "Ubuntu", "Amiri", "Zeta", "Old Serif", "Old Sans"] {
        let dir = store_dir.join(family);
        std::fs::create_dir_all(&dir).unwrap();
        let postscript = format!("{family}-Regular");
        std::fs::write(dir.join(format!("{postscript}.ttf")), super::picker::named_face(family, "Regular", &postscript, 400, [0; 10])).unwrap();
    }
    let store = Arc::new(FakeStore::new(store_dir, HashMap::new()));
    store.refuse_next_copies((1..=6).map(|n| vec![Conflict { postscript: None, path: PathBuf::from(format!("/fonts/{n}.ttf")) }]));
    let mut rig = start(&root, store, Arc::new(MemorySections::default()), Arc::new(InlineJobs));
    rig.panel.borrow_mut().set_tab(Tab::Installed);
    rig.fx.settle();
    let mut leftovers = Vec::new();
    for (family, file, remove) in [("Old Serif", "first.ttf", false), ("Old Sans", "second.ttf", true)] {
        let path = root.join(file);
        std::fs::write(&path, b"changed").unwrap();
        rig.open(family);
        rig.store.leave_on_next_withdrawal(vec![path.clone()]);
        rig.click("Keep in Craft apps only");
        if remove {
            rig.click("Remove All");
        }
        assert_eq!(rig.has_installed(family), !remove);
        rig.key(Key::Escape);
        leftovers.push(path);
    }
    rig.fx.room(Vec2::new(260.0, 560.0)).settle();

    let summary = "The fonts for Amiri, Hack, Ubuntu and 1 more couldn't be updated in your system's fonts folder. Open a family to see why.";
    let warning = format!("Left in your system's fonts folder because the copies changed: {}, {}", leftovers[0].display(), leftovers[1].display());
    rig.named(Role::ALERT, &format!("{summary} {warning}"));
    assert_eq!(rig.fx.by_role(Role::ALERT).len(), 1);
    assert!(!rig.cards().is_empty(), "the notice leaves space for family cards");
}

#[trial]
fn an_install_that_loses_its_family_reports_an_explicit_sharing_choice_failure() {
    let root = root("sharing-choice-after-family-disappears");
    let files = HashMap::from([
        ("ofl/varia/Varia-Italic.ttf".to_owned(), super::picker::named_face("Hack", "Italic", "Hack-Italic", 400, [0; 10])),
        ("ofl/varia/Varia[wght].ttf".to_owned(), epaint_default_fonts::HACK_REGULAR.to_vec()),
    ]);
    let store = Arc::new(FakeStore::new(root.join("store"), files));
    let panel = FontsPanel::new(Options::new(catalog(&root), store.clone(), Ok(variable_index("Hack"))));
    let mut rig = show(panel, store.clone(), host_with(Arc::new(MemorySections::default()), Arc::new(InlineJobs)));
    rig.allow();
    rig.open("Hack");
    store.fail_next_sharing_choice("Settings are busy");
    rig.click_in_sheet("Install");
    let previous = "Couldn't save where this family should be available: Settings are busy";
    assert!(rig.present(previous));

    let remove_after_install = || {
        let installed_store = store.clone();
        store.after_next_install(move || {
            let installed = &installed_store.installed_families()[0];
            installed_store.remove(&RemoveRequest::new(&installed.family, vec![installed.dir.clone()], true)).unwrap();
        });
    };
    remove_after_install();
    rig.click_in_sheet("Install");
    assert!(!rig.has_installed("Hack"));
    assert!(rig.present(previous));

    remove_after_install();
    rig.click("More Install All options");
    rig.click("Install for Craft Apps Only");
    assert!(!rig.has_installed("Hack"));
    assert!(rig.present("Couldn't save where this family should be available: Hack is no longer installed"));
    assert!(!rig.says("Couldn't install"));

    remove_after_install();
    let install = rig.sheet_button("Install");
    rig.click_injected_target(&install);
    assert!(!rig.has_installed("Hack"));
    assert!(rig.says("Couldn't install"));
    assert!(rig.present("Hack is no longer installed"));
}

/// A panel whose index has Hack with an upright and an italic file, with downloads allowed.
fn two_style_rig(name: &str) -> Rig {
    let root = root(name);
    let files = HashMap::from([
        ("ofl/varia/Varia-Italic.ttf".to_owned(), super::picker::named_face("Hack", "Italic", "Hack-Italic", 400, [0; 10])),
        ("ofl/varia/Varia[wght].ttf".to_owned(), epaint_default_fonts::HACK_REGULAR.to_vec()),
    ]);
    let store = Arc::new(FakeStore::new(root.join("store"), files));
    let panel = FontsPanel::new(Options::new(catalog(&root), store.clone(), Ok(variable_index("Hack"))));
    let mut rig = show(panel, store, host_with(Arc::new(MemorySections::default()), Arc::new(InlineJobs)));
    rig.allow();
    rig
}

#[trial]
fn an_injected_style_install_preserves_a_copy_failure_and_the_sharing_choice() {
    let mut rig = two_style_rig("copy-failure-after-injected-style");
    let store = rig.store.clone();
    let conflict = "Not copied to your system's fonts folder: /fonts/Hack.ttf is in the way";
    store.refuse_next(vec![Conflict { postscript: None, path: PathBuf::from("/fonts/Hack.ttf") }]);
    rig.open("Hack");
    rig.click_in_sheet("Install");
    assert!(rig.present(conflict));
    let install = rig.sheet_button("Install");
    rig.click_injected_target(&install);
    assert!(rig.present(conflict));
    assert_eq!(store.available_to_all_choice("Hack", &[]), Some(true));
    assert!(!store.is_available_to_all("Hack", &[]));
    rig.click("Keep in Craft apps only");
    assert!(!rig.present(conflict));
    assert_eq!(store.available_to_all_choice("Hack", &[]), Some(false));

    rig.click("Remove All");
    rig.click_in_sheet("Install");
    assert!(rig.present("Available to all apps"));
    store.fail_next_withdrawal("Folder is busy");
    rig.click("More Install All options");
    rig.click("Install for Craft Apps Only");
    let withdrawal = "Couldn't remove copies from your system's fonts folder: Folder is busy";
    assert!(rig.present(withdrawal));
    assert!(!rig.says("Couldn't install"));
    assert!(!rig.present("Install All"));
    assert!(store.is_available_to_all("Hack", &[]));
    rig.key(Key::Escape);
    rig.named(Role::ALERT, withdrawal);
    rig.open("Hack");
    rig.click("Keep in Craft apps only");
    assert!(!store.is_available_to_all("Hack", &[]));
}

#[trial]
fn a_craft_only_install_names_the_copies_that_changed() {
    let name = "changed-copies-after-craft-only-install";
    let mut rig = two_style_rig(name);
    let store = rig.store.clone();
    rig.open("Hack");
    rig.click_in_sheet("Install");
    let changed = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("panel").join(name).join("changed.ttf");
    std::fs::write(&changed, b"changed").unwrap();
    let warning = &format!("Left in your system's fonts folder because the copies changed: {}", changed.display());
    store.leave_on_next_withdrawal(vec![changed.clone()]);
    rig.click("More Install All options");
    rig.click("Install for Craft Apps Only");
    assert!(rig.present(warning));
    assert!(!rig.present("Kept in Craft apps only"));
    rig.key(Key::Escape);
    rig.open("Hack");
    assert!(rig.present(warning));

    rig.click("Make available to all apps");
    assert!(rig.present(warning));
    store.leave_on_next_withdrawal(vec![changed.clone()]);
    rig.click("Keep in Craft apps only");
    assert!(rig.present(warning));
    assert!(!rig.present("Kept in Craft apps only"));
    rig.click("Remove All");
    assert!(!rig.has_installed("Hack"));
    assert!(rig.present(warning));
    rig.click_injected("Install All");
    assert!(rig.present(warning));

    rig.click("Remove All");
    std::fs::remove_file(changed).unwrap();
    rig.click_injected("Install All");
    assert!(rig.present("Kept in Craft apps only"));
    assert!(!rig.present(warning));
}

#[trial]
fn a_sharing_choice_that_was_not_saved_is_reported_until_the_next_change() {
    let mut rig = two_style_rig("unsaved-sharing-choice");
    let store = rig.store.clone();
    let conflict = "Not copied to your system's fonts folder: /fonts/Hack.ttf is in the way";
    let choice = "Couldn't save where this family should be available: Settings are busy";
    rig.open("Hack");
    store.fail_next_sharing_choice("Settings are busy");
    rig.click("Install All");
    assert!(rig.present(choice));
    assert!(!rig.says("Couldn't install"));
    assert!(rig.present("Remove All"));
    assert!(!store.is_available_to_all("Hack", &[]));
    rig.key(Key::Escape);
    rig.named(Role::ALERT, choice);
    rig.open("Hack");
    rig.click("Keep in Craft apps only");
    assert_eq!(store.available_to_all_choice("Hack", &[]), Some(false));
    rig.key(Key::Escape);
    assert!(!rig.present(choice));
    rig.open("Hack");

    store.refuse_next(vec![Conflict { postscript: None, path: PathBuf::from("/fonts/Hack.ttf") }]);
    rig.click("Make available to all apps");
    assert!(rig.present(conflict));
    rig.click_in_sheet("Remove");
    assert!(rig.present(conflict), "the other style is still installed");
    rig.click_in_sheet("Remove");
    assert!(!rig.has_installed("Hack"));
    let install = rig.sheet_button("Install");
    rig.click_injected_target(&install);
    assert!(!rig.present(conflict), "removing the last style cleared the conflict");

    store.fail_next_sharing_choice("Settings are busy");
    rig.click("Make available to all apps");
    assert!(rig.present(choice));
    rig.key(Key::Escape);
    rig.named(Role::ALERT, choice);
    rig.open("Hack");
    rig.click_in_sheet("Install");
    assert!(rig.present("Available to all apps"), "{:?}", rig.shown_texts());
    assert_eq!(store.available_to_all_choice("Hack", &[]), Some(true));
    assert!(!rig.present(choice));
    rig.key(Key::Escape);
    assert!(!rig.present(choice));
}

#[trial]
fn an_injected_install_rolls_back_when_saving_the_private_choice_fails() {
    let mut rig = two_source_rig("private-choice-rollback");
    rig.only(CRAFT_SOURCE);
    rig.open("Hack");
    let calls = rig.store.calls().len();
    rig.store.set_available_to_all_choice("Hack", &[], false).unwrap();
    rig.store.fail_next_sharing_choice("Settings are busy");
    rig.click_injected("Install All");
    assert_eq!(rig.store.calls()[calls..], [Call::Install("Hack".into()), Call::Remove("Hack".into())]);
    assert!(rig.store.installed_families().is_empty());
    assert!(!rig.has_installed("Hack"));
    assert!(rig.says("Couldn't install"));
    assert!(rig.present("Settings are busy"));

    rig.store.fail_next_sharing_choice("Settings are busy");
    rig.store.fail_next_removal_with(|| "Removal failed".into());
    rig.click_injected("Install All");
    assert!(rig.has_installed("Hack"));
    assert!(rig.says("Couldn't install"));
    assert!(rig.present("Settings are busy. Couldn't remove Hack after installing it: Removal failed"));
}

/// Without the details pane, a click selects a card and opens no dialog; Enter, a double click and Show Details open it.
/// A click on its Install control does only its own thing.
#[trial]
fn a_card_opens_its_details_only_when_asked() {
    let mut rig = setup("card-click");
    rig.allow();
    rig.type_into("Search", "Hack");
    rig.click("Install");
    assert_eq!(rig.panel.borrow().details_family(), None, "a press on a card's control opens no details");
    rig.select("Hack");
    assert_eq!(rig.panel.borrow().details_family(), None, "a click selects");
    rig.key(Key::Enter);
    assert_eq!(rig.panel.borrow().details_family().as_deref(), Some("Hack"), "Enter on the selected card");
    rig.key(Key::Escape);
    rig.choose("Hack", "Show Details");
    assert_eq!(rig.panel.borrow().details_family().as_deref(), Some("Hack"), "the card's menu");
    rig.key(Key::Escape);
    rig.open("Hack");
}

/// Beside the list the details follow the selected card, in the panel itself, and the selected card leaves Install to
/// them. A narrower panel closes them, and has no room for the pane.
#[trial]
fn a_wide_panel_shows_the_selected_cards_details_beside_the_list() {
    let mut rig = setup("details-pane");
    rig.allow();
    rig.fx.room(PANE_ROOM).settle();
    assert!(rig.present("Select a font to see its styles."));
    let install = |rig: &Rig, family: &str| {
        let card = rig.named(Role::LIST_ITEM, family).rect;
        let mut buttons = rig.fx.by_role(Role::BUTTON).into_iter();
        buttons.any(|b| craft_ui::testing::access::name(rig.fx.tree(), b.node) == Some("Install") && card.contains(b.rect.center()))
    };
    assert!(install(&rig, "Hack"));

    rig.select("Hack");
    assert_eq!(rig.panel.borrow().details_family().as_deref(), Some("Hack"));
    assert!(rig.fx.by_role(Role::DIALOG).is_empty(), "no dialog covers the list");
    assert!(!rig.present("Select a font to see its styles."));
    let install_all = rig.fx.by_label("Install All").expect("the pane installs the family").rect;
    assert!(install_all.left() > rig.named(Role::LIST_ITEM, "Hack").rect.right(), "the details are beside the list");
    assert!(!install(&rig, "Hack") && install(&rig, "Amiri"));

    rig.key(Key::ArrowUp);
    assert_eq!(rig.panel.borrow().details_family().as_deref(), Some("Amiri"), "the details follow the selection");
    rig.click("Install All");
    assert_eq!(rig.store.calls(), [Call::Install("Amiri".into())]);

    rig.fx.room(DIALOG_ROOM).settle();
    assert_eq!(rig.panel.borrow().details_family(), None);
    assert!(rig.fx.by_role(Role::DIALOG).is_empty() && !rig.present("Select a font to see its styles."));
}

/// A new font list drops the selection, as its cards are others.
#[trial]
fn a_new_font_list_clears_the_selection_and_the_details() {
    let mut rig = setup("new-index-selection");
    rig.fx.room(PANE_ROOM).settle();
    rig.select("Hack");
    assert_eq!(rig.panel.borrow().details_family().as_deref(), Some("Hack"));
    rig.panel.borrow_mut().set_index(Ok(two_source_index(index())));
    rig.fx.settle();
    assert_eq!(rig.panel.borrow().details_family(), None);
    assert!(rig.present("Select a font to see its styles."));
}

/// Down in the search field goes to the list: the next Down moves along the cards.
#[trial]
fn down_in_the_search_field_goes_to_the_cards() {
    let mut rig = setup("search-down");
    rig.fx.room(PANE_ROOM).settle();
    rig.type_into("Search", "a");
    let first = rig.panel.borrow().results()[0].clone();
    rig.key(Key::ArrowDown);
    assert_ne!(rig.fx.tree().focused_key(), rig.named(Role::TEXT_INPUT, "Search").node);
    rig.key(Key::Home);
    assert_eq!(rig.panel.borrow().details_family(), Some(first));
}

/// A card's menu installs for the choice picked, and opens no details.
#[trial]
fn a_cards_install_menu_chooses_where_the_fonts_go() {
    let mut rig = setup("card-menu");
    rig.allow();
    rig.type_into("Search", "Hack");
    rig.open_menu("Hack");
    rig.click_injected("Install for All Apps");
    assert!(rig.present(ONLY_THE_USER), "the injected menu choice reached the install guard");
    assert!(rig.store.calls().is_empty());

    assert!(!rig.store.is_available_to_all("Hack", &[]));
    rig.store.fail_next_withdrawal("Could not read the font ledger");
    rig.choose("Hack", "Install for Craft Apps Only");
    assert_eq!(rig.store.calls(), [Call::Install("Hack".into()), Call::Withdraw("Hack".into())]);
    assert_eq!(rig.store.available_to_all_choice("Hack", &[]), Some(false));
    assert_eq!(rig.panel.borrow().details_family(), None);
    rig.open("Hack");
    rig.named(Role::ALERT, "Couldn't remove copies from your system's fonts folder: Could not read the font ledger");
}

/// A preview service that answers every subset with the same small font, and logs what it answered. While held it
/// answers nothing, and a request cancelled meanwhile is logged as cancelled instead.
#[derive(Default)]
struct FakeService {
    answered: Mutex<Vec<String>>,
    cancelled: Mutex<Vec<String>>,
    /// Requests that reached the service, each one reported to `reports`.
    started: AtomicUsize,
    /// The reports of the rig that draws from the service.
    reports: Arc<Reports>,
    held: AtomicBool,
    /// Answers sample subsets with HTTP 404, as for a sample text the service doesn't have.
    no_samples: AtomicBool,
    /// Answers ASCII subsets with HTTP 500.
    no_ascii: AtomicBool,
    /// Answers every subset with HTTP 500.
    failing: AtomicBool,
    /// Panics for every subset.
    panics: AtomicBool,
    /// After a failure, fails every request until the user asks again, as the client's pause does.
    pauses: AtomicBool,
    paused: AtomicBool,
}

impl Fetch for FakeService {
    fn get(&self, url: &str, _: u64, cancel: &Cancel) -> Result<Vec<u8>, FetchError> {
        self.started.fetch_add(1, Ordering::SeqCst);
        self.reports.report();
        while self.held.load(Ordering::SeqCst) && !cancel.is_cancelled() {
            std::thread::sleep(Duration::from_millis(2));
        }
        if cancel.is_cancelled() {
            self.cancelled.lock().unwrap_or_else(PoisonError::into_inner).push(url.to_owned());
            return Err(FetchError::Cancelled);
        }
        self.answered.lock().unwrap_or_else(PoisonError::into_inner).push(url.to_owned());
        assert!(!self.panics.load(Ordering::SeqCst), "the fetch fails");
        if self.no_samples.load(Ordering::SeqCst) && url.contains("/sample-") {
            return Err(FetchError::Failed("HTTP 404".into()));
        }
        if self.failing.load(Ordering::SeqCst) || (self.no_ascii.load(Ordering::SeqCst) && url.ends_with("/ascii.woff2")) {
            self.paused.store(self.pauses.load(Ordering::SeqCst), Ordering::SeqCst);
            return Err(FetchError::Failed("HTTP 500".into()));
        }
        if self.paused.load(Ordering::SeqCst) {
            return Err(FetchError::Failed(craft_font_store::SERVICE_PAUSED.into()));
        }
        Ok(include_bytes!("../data/Tiny-glyf.woff2").to_vec())
    }

    fn retry_service(&self, _: &str) {
        self.paused.store(false, Ordering::SeqCst);
    }
}

impl FakeService {
    /// The URLs answered since the last call.
    fn urls(&self) -> Vec<String> {
        std::mem::take(&mut *self.answered.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// The requests that reached the service.
    fn started(&self) -> usize {
        self.started.load(Ordering::SeqCst)
    }

    /// The preview pool over `store` that asks this service, with its workers watched for [`Reports`].
    fn previews(self: &Arc<Self>, store: &Arc<FakeStore>) -> Previews {
        Previews::new(Arc::new(WatchedStore::new(store.clone(), &self.reports))).with_fetcher(self.clone())
    }

    /// The numbers of the families whose `subset` the URLs of `answered` name: `sample`, `ascii`, or `u/` for typed
    /// characters.
    fn numbers(answered: &[String], subset: &str) -> Vec<usize> {
        let mut numbers: Vec<usize> = answered
            .iter()
            .filter_map(|url| url.split_once("/v1/faces/"))
            .filter(|(_, path)| path[64..].starts_with(&format!("/list/{subset}")))
            .map(|(_, path)| usize::from_str_radix(&path[..2], 16).unwrap())
            .collect();
        numbers.sort_unstable();
        numbers
    }
}

const SERVICE: &str = "http://127.0.0.1:9";
const SAMPLE: &str = "Sphinx of black quartz, judge my vow";

/// An index of `families` with `SAMPLE` as the sample text of Latin.
fn service_index(families: &str) -> Index {
    Index::from_json(service_json(families).as_bytes()).unwrap()
}

fn service_json(families: &str) -> String {
    format!(
        r#"{{"schema":1,"version":"1.2","source":"google/fonts","commit":"45e3d5269e4a17d823f6d84470bc084dc5ae46f6","base_url":"https://cdn.jsdelivr.net/gh/google/fonts@45e3d5269e4a17d823f6d84470bc084dc5ae46f6/",
        "languages":[{{"id":"en_Latn","name":"English","script":"Latn","population":1}}],
        "scripts":[{{"id":"Latn","name":"Latin"}}],
        "samples":{{"Latn":{{"text":"{SAMPLE}","method":"udhr","language":"en_Latn"}}}},
        "families":[{families}]}}"#
    )
}

/// Sixty Latin families, `Family 01` to `Family 60`, whose one file's sha256 starts with the family's number in hex.
fn latin_index() -> Index {
    let families: Vec<String> = (1..=60)
        .map(|n| {
            format!(
                r#"{{"family":"Family {n:02}","categories":["SANS_SERIF"],"languages":[0],"scripts":["Latn"],"license":"OFL","sample_script":"Latn",
                "files":[{{"path":"ofl/family{n}/Family-Regular.ttf","size":1000,"sha256":"{}","style":"normal","weight":400,"axes":[],"postscript":[]}}]}}"#,
                format!("{n:02x}").repeat(32)
            )
        })
        .collect();
    service_index(&families.join(","))
}

/// The panel over `index` with no installed fonts and previews from `service`, whose address is not set yet.
fn service_rig(name: &str, service: &Arc<FakeService>, index: Index) -> Rig {
    let root = root(name);
    std::fs::create_dir_all(root.join("store")).unwrap();
    let store = Arc::new(FakeStore::new(root.join("store"), HashMap::new()));
    let previews = service.previews(&store).with_cache(None);
    let panel = FontsPanel::new(Options::new(catalog(&root), store.clone(), Ok(index))).with_previews(previews);
    show_reporting(panel, store, host_with(Arc::new(MemorySections::default()), Arc::new(InlineJobs)), service.reports.clone())
}

impl Rig {
    /// Sets the preview service and the previews setting, as a host's settings page does.
    fn set_previews(&mut self, on: bool) {
        self.store.set_preview_service(Some(SERVICE)).unwrap();
        self.store.set_previews_enabled(on).unwrap();
        self.panel.borrow_mut().reload_preview_settings();
        self.fx.settle();
    }

    /// Runs passes until the panel has fetched what it asks for and asks for nothing more. While a preview is on its
    /// way, the next pass waits for the repaint its worker asks for once the result is ready.
    fn load(&mut self) {
        let mut quiet = 0;
        for _ in 0..500 {
            let seen = self.reports.count();
            self.fx.frame(Vec::new());
            if self.panel.borrow().loading_previews() {
                quiet = 0;
                self.reports.wait_past(seen);
                continue;
            }
            quiet += 1;
            if quiet == 3 {
                return;
            }
        }
        panic!("previews kept loading");
    }

    /// Runs passes until a request has reached `service`, and fails when the previews came without one.
    fn wait_for_request(&mut self, service: &FakeService) {
        loop {
            let seen = self.reports.count();
            self.fx.frame(Vec::new());
            if service.started() > 0 {
                return;
            }
            assert!(self.panel.borrow().loading_previews(), "the service was asked");
            self.reports.wait_past(seen);
        }
    }

    /// Types `text` as the sample, waits for the pause and loads what it asks for.
    fn sample(&mut self, text: &str) {
        self.type_into("Sample Text", text);
        self.fx.advance(1.0);
        self.load();
    }

    /// The numbers of the family cards on screen.
    fn numbers(&self) -> Vec<usize> {
        // The card with the focus stays in the tree while it is scrolled away.
        let list = self.named(Role::LIST, "Families").rect;
        let cards = self.fx.by_role(Role::LIST_ITEM).into_iter().filter(|card| card.rect.intersects(list));
        let names = cards.filter_map(|card| craft_ui::testing::access::name(self.fx.tree(), card.node).map(str::to_owned));
        sorted(names.filter_map(|name| name.strip_prefix("Family ")?.get(..2)?.parse().ok()).collect())
    }

    /// Scrolls the cards by `points`.
    fn scroll(&mut self, points: f32) {
        let cards = self.named(Role::LIST, "Families").center();
        self.fx.frame(vec![Event::PointerMoved(cards)]).frame(vec![craft_ui::testing::pointer::wheel(-points)]);
        for _ in 0..4 {
            self.fx.advance(0.5);
            self.fx.frame(Vec::new());
        }
        self.fx.settle();
    }
}

fn sorted(mut numbers: Vec<usize>) -> Vec<usize> {
    numbers.sort_unstable();
    numbers
}

/// The cards on screen and round them draw from the preview service without a click, and the typed text too; a card that
/// scrolls away is not asked for any more.
#[trial]
fn previews_follow_the_screen_and_the_typed_text() {
    let service = Arc::new(FakeService::default());
    let mut rig = service_rig("previews", &service, latin_index());
    assert!(service.urls().is_empty(), "no service, no request");
    assert!(rig.offers("Family 01", "Preview"), "the whole-family preview is offered");
    rig.set_previews(false);
    assert!(!rig.panel.borrow().loading_previews() && service.urls().is_empty(), "previews are off");

    rig.set_previews(true);
    rig.load();
    assert!(!rig.panel.borrow().downloads_allowed(), "installs are still not allowed");
    assert!(rig.present("Nothing is installed until you allow downloads."));
    assert!(!rig.offers("Family 01", "Preview"), "no session download while the service previews");
    let shown = rig.numbers();
    let answered = service.urls();
    let samples = FakeService::numbers(&answered, "sample-");
    assert!(shown.len() > 1 && shown.len() < 20, "{shown:?}");
    assert!(shown.iter().all(|n| samples.contains(n)) && samples.len() > shown.len(), "the screen, then the rows below it: {samples:?}");
    assert!(samples.len() < 60, "not the whole catalogue: {samples:?}");
    assert_eq!(FakeService::numbers(&answered, "ascii"), shown, "ASCII for the screen");

    rig.sample("Hello, world");
    assert!(service.urls().is_empty(), "the ASCII subsets have typed ASCII");
    rig.sample("สวัสดี");
    assert_eq!(FakeService::numbers(&service.urls(), "u/"), shown, "one subset of the typed characters per row on screen");

    service.held.store(true, Ordering::SeqCst);
    rig.scroll(6.0 * 400.0);
    assert!(rig.panel.borrow().loading_previews());
    let passed = rig.numbers();
    // The first wheel goes to the end of the list as its unshown cards are estimated, the second to its end.
    rig.scroll(100_000.0);
    rig.scroll(100_000.0);
    service.held.store(false, Ordering::SeqCst);
    rig.load();
    let last = rig.numbers();
    assert!(passed[0] > shown[shown.len() - 1] && last[0] > passed[passed.len() - 1] && last.contains(&60), "{shown:?} {passed:?} {last:?}");
    let answered = FakeService::numbers(&service.urls(), "u/");
    assert!(!answered.is_empty() && answered.iter().all(|n| last.contains(n)), "rows that left were asked for: {answered:?} {last:?}");
}

#[trial]
fn a_typed_narrow_no_break_space_requests_its_codepoint() {
    let service = Arc::new(FakeService::default());
    let mut rig = service_rig("previews-typed-narrow-space", &service, variable_index("Varia"));
    rig.set_previews(true);
    rig.load();
    service.urls();

    rig.sample("a\u{202f}a");
    let urls = service.urls();
    assert!(urls.iter().any(|url| url.ends_with("/list/u/61,202f.woff2")), "the typed space is included in the request: {urls:?}");
}

/// A resize and a search that keep the cards on screen cancel nothing that is being fetched.
#[trial]
fn a_resize_and_a_search_cancel_no_preview() {
    let service = Arc::new(FakeService::default());
    service.held.store(true, Ordering::SeqCst);
    let mut rig = service_rig("previews-kept", &service, latin_index());
    rig.set_previews(true);
    rig.wait_for_request(&service);
    let shown = rig.numbers();
    rig.fx.room(Room::Window.size() + Vec2::new(40.0, 120.0)).settle();
    rig.type_into("Search", "Family");
    service.held.store(false, Ordering::SeqCst);
    rig.load();
    assert!(shown.iter().all(|n| rig.numbers().contains(n)), "the cards stayed on screen: {shown:?} {:?}", rig.numbers());
    let cancelled = std::mem::take(&mut *service.cancelled.lock().unwrap_or_else(PoisonError::into_inner));
    assert!(cancelled.is_empty(), "{cancelled:?}");
    let samples = FakeService::numbers(&service.urls(), "sample-");
    assert!(shown.iter().all(|n| samples.contains(n)), "{shown:?} {samples:?}");
}

/// The service is not asked for the files of a source the user added, which offer the whole-family preview.
#[trial]
fn a_family_of_an_added_source_is_not_asked_of_the_service() {
    let service = Arc::new(FakeService::default());
    let file = format!(
        r#"{{"path":"ofl/added/Added-Regular.ttf","size":1000,"sha256":"{}","style":"normal","weight":400,"axes":[],"postscript":[]}}"#,
        "ef".repeat(32)
    );
    let family = format!(
        r#"{{"family":"Added","categories":["SANS_SERIF"],"languages":[0],"scripts":["Latn"],"license":"OFL","sample_script":"Latn","files":[{file}]}}"#
    );
    let index = Index::from_user_bytes(service_json(&family).as_bytes(), "https://fonts.example.org/index.json").unwrap();
    let mut rig = service_rig("previews-added", &service, index);
    rig.set_previews(true);
    rig.load();
    rig.sample("Hello, world");
    assert!(rig.offers("Added", "Preview"), "the card offers the whole-family preview");
    rig.open("Added");
    rig.load();
    rig.named(Role::BUTTON, "Preview");
    assert_eq!(service.started(), 0, "{:?}", service.urls());
}

/// A sample the service has not (another text) is asked for as the sample's characters, once.
#[trial]
fn a_sample_the_service_lacks_falls_back_to_its_characters_once() {
    let service = Arc::new(FakeService::default());
    service.no_samples.store(true, Ordering::SeqCst);
    let mut rig = service_rig("previews-404", &service, latin_index());
    rig.set_previews(true);
    rig.load();
    let shown = rig.numbers();
    assert_eq!(FakeService::numbers(&service.urls(), "u/"), shown, "one subset of the sample's characters per row on screen");
    rig.fx.advance(60.0);
    rig.load();
    assert!(FakeService::numbers(&service.urls(), "sample-").is_empty(), "the sample is not asked for again");
}

/// A family the service can't draw offers the whole-family preview, and the panel names the server that failed.
#[trial]
fn a_failing_preview_service_is_named_and_previews_are_offered() {
    let service = Arc::new(FakeService::default());
    service.failing.store(true, Ordering::SeqCst);
    let mut rig = service_rig("previews-failing", &service, latin_index());
    rig.set_previews(true);
    rig.load();
    assert!(!service.urls().is_empty());
    assert!(rig.present("Font previews are unavailable"));
    assert!(rig.fx.texts().iter().any(|painted| painted.text.contains(SERVICE)), "the notice names the server");
    assert!(rig.offers("Family 01", "Preview"), "the card offers the whole-family preview");
    rig.open("Family 01");
    rig.named(Role::BUTTON, "Preview");
}

/// A preview whose load panicked offers the whole-family preview and is not asked for again with time, which would add
/// to the app's crash log each time. It is asked for again once the previews setting changes.
#[trial]
fn a_preview_whose_load_panicked_is_not_asked_for_again_with_time() {
    let service = Arc::new(FakeService::default());
    service.panics.store(true, Ordering::SeqCst);
    let mut rig = service_rig("previews-panic", &service, latin_index());
    rig.set_previews(true);
    rig.load();
    assert!(!service.urls().is_empty());
    assert!(rig.offers("Family 01", "Preview"), "the card offers the whole-family preview");

    service.panics.store(false, Ordering::SeqCst);
    rig.fx.advance(60.0);
    rig.load();
    assert!(service.urls().is_empty(), "time alone asks for nothing");

    rig.set_previews(false);
    rig.set_previews(true);
    rig.load();
    // The rows around the screen are asked for too.
    let (shown, samples) = (rig.numbers(), FakeService::numbers(&service.urls(), "sample-"));
    assert!(!shown.is_empty() && shown.iter().all(|n| samples.contains(n)), "{shown:?} {samples:?}");
}

/// A failure that waits for the panel while the user sets another preview service says nothing about the new one.
#[trial]
fn a_failure_from_before_a_change_of_the_service_is_ignored() {
    const OTHER: &str = "http://127.0.0.1:8";
    let service = Arc::new(FakeService::default());
    service.panics.store(true, Ordering::SeqCst);
    service.held.store(true, Ordering::SeqCst);
    let root = root("previews-service-change");
    std::fs::create_dir_all(root.join("store")).unwrap();
    let store = Arc::new(FakeStore::new(root.join("store"), HashMap::new()));
    let previews = service.previews(&store).with_cache(None).with_workers(1);
    let panel = FontsPanel::new(Options::new(catalog(&root), store.clone(), Ok(latin_index()))).with_previews(previews);
    let mut rig = show_reporting(panel, store, host_with(Arc::new(MemorySections::default()), Arc::new(InlineJobs)), service.reports.clone());
    rig.set_previews(true);

    // No pass runs meanwhile. The one worker starts a request once the result of the one before it waits in the pool.
    service.held.store(false, Ordering::SeqCst);
    rig.reports.wait_until(|| service.started() >= 2);
    let urls = service.urls();
    let failed = urls.first().and_then(|url| url.strip_prefix(SERVICE)).unwrap();

    service.panics.store(false, Ordering::SeqCst);
    rig.store.set_preview_service(Some(OTHER)).unwrap();
    rig.panel.borrow_mut().reload_preview_settings();
    rig.load();
    let urls = service.urls();
    assert!(urls.contains(&format!("{OTHER}{failed}")), "the new service is asked for it: {urls:?}");
}

/// A variable upright file with three named instances and a static italic.
fn variable_index(family: &str) -> Index {
    variable_index_with_extra_style(family, None)
}

fn variable_index_with_extra_style(family: &str, extra_style: Option<&str>) -> Index {
    let file = |path: &str, sha: &str, style: &str, more: &str| {
        format!(r#"{{"path":"ofl/varia/{path}","size":1000,"sha256":"{}","style":"{style}","weight":400,"postscript":[],{more}}}"#, sha.repeat(32))
    };
    let instance = |name: &str, weight: u32| format!(r#"{{"name":"{name}","coordinates":{{"wght":{weight}}}}}"#);
    let instances = [instance("Thin", 100), instance("Regular", 400), instance("Bold", 700)].join(",");
    let axes = format!(r#""axes":[{{"tag":"wght","min":100,"max":900}}],"instances":[{instances}],"list_instance":1"#);
    let mut files = vec![file("Varia[wght].ttf", "ab", "normal", &axes), file("Varia-Italic.ttf", "cd", "italic", r#""axes":[]"#)];
    if let Some(path) = extra_style {
        files.push(file(path, "ef", "normal", r#""axes":[]"#));
    }
    let files = files.join(",");
    service_index(&format!(
        r#"{{"family":"{family}","categories":["SANS_SERIF"],"languages":[0],"scripts":["Latn"],"license":"OFL","sample_script":"Latn","files":[{files}]}}"#
    ))
}

#[cfg(not(target_arch = "wasm32"))]
#[trial]
fn selected_subsets_survive_trimming_without_becoming_ordinary_fallbacks() {
    let index = service_index(
        r#"{"family":"Example","categories":["SANS_SERIF"],"languages":[0],"scripts":["Latn"],"license":"OFL",
            "files":[{"path":"ofl/example/Example-Regular.ttf","size":1000,
                "sha256":"abababababababababababababababababababababababababababababababab",
                "style":"normal","weight":400,"axes":[],"postscript":[]}]}"#,
    );
    for in_detail in [false, true] {
        let (kept_selection, trimmed_to_limit, recorded_fallback) =
            craft_font_manager::testing::selected_subset_after_trim(&index, in_detail).unwrap();
        assert!(kept_selection, "the selected subset survived");
        assert!(trimmed_to_limit, "the cache evicted a stale subset");
        assert!(!recorded_fallback, "the selected subset cannot draw as an ordinary fallback");
    }
}

/// A stock subset draws a selection only when it contains all of its glyphs.
#[trial]
fn selected_text_uses_stock_subsets_or_the_preset() {
    let service = Arc::new(FakeService::default());
    service.no_ascii.store(true, Ordering::SeqCst);
    let root = root("previews-selection");
    let system = root.join("usr/share/fonts");
    std::fs::create_dir_all(&system).unwrap();
    std::fs::write(system.join("Ubuntu-Light.ttf"), epaint_default_fonts::UBUNTU_LIGHT).unwrap();
    std::fs::create_dir_all(root.join("store")).unwrap();
    let store = Arc::new(FakeStore::new(root.join("store"), HashMap::new()));
    let previews = service.previews(&store).with_cache(None);
    let panel = FontsPanel::new(Options::new(catalog(&root), store.clone(), Ok(variable_index("Varia")))).with_previews(previews);
    let mut rig = show_reporting(panel, store, host_with(Arc::new(MemorySections::default()), Arc::new(InlineJobs)), service.reports.clone());
    let selection = "é";
    rig.panel.borrow_mut().set_selected_text(Some(selection));
    rig.set_previews(true);
    rig.fx.advance(1.0);
    rig.load();

    let card = rig.named(Role::LIST_ITEM, "Varia").rect;
    assert!(rig.fx.texts().iter().any(|run| run.text == SAMPLE && card.contains(run.rect.left_center())), "the card draws its preset");

    rig.open("Varia");
    rig.load();
    let style = rig.named(Role::LIST_ITEM, "Italic").rect;
    assert!(rig.fx.texts().iter().any(|run| run.text == SAMPLE && style.contains(run.rect.left_center())), "the style draws its preset");
    let urls = service.urls();
    assert!(urls.iter().any(|url| url.contains("/var/sample-")), "the sheet requested its sample: {urls:?}");
    assert!(urls.iter().all(|url| !url.contains("/u/")), "all requests use named stock subsets: {urls:?}");

    rig.key(Key::Escape);
    service.held.store(true, Ordering::SeqCst);
    rig.fx.advance(31.0);
    rig.panel.borrow_mut().set_selected_text(Some("A"));
    rig.fx.frame(Vec::new());
    service.held.store(false, Ordering::SeqCst);
    let card = rig.named(Role::LIST_ITEM, "Varia").rect;
    assert!(
        rig.fx.texts().iter().any(|run| run.text == SAMPLE && card.contains(run.rect.left_center())),
        "the card draws its preset while ASCII loads"
    );

    rig.load();
    let card = rig.named(Role::LIST_ITEM, "Varia").rect;
    assert!(
        rig.fx.texts().iter().any(|run| run.text == SAMPLE && card.contains(run.rect.left_center())),
        "the card draws its preset after ASCII fails"
    );
    let urls = service.urls();
    assert!(urls.iter().any(|url| url.ends_with("/ascii.woff2")), "the card requested the ASCII subset: {urls:?}");
    assert!(urls.iter().all(|url| !url.contains("/u/")));

    service.no_ascii.store(false, Ordering::SeqCst);
    rig.fx.advance(31.0);
    rig.load();
    let card = rig.named(Role::LIST_ITEM, "Varia").rect;
    assert!(rig.fx.texts().iter().any(|run| run.text == "A" && card.contains(run.rect.left_center())), "the ASCII subset draws the selection");
    let urls = service.urls();
    assert!(urls.iter().any(|url| url.ends_with("/list/ascii.woff2")), "the card retried the ASCII subset: {urls:?}");

    let missing_glyph = "A1";
    rig.panel.borrow_mut().set_selected_text(Some(missing_glyph));
    rig.fx.settle();
    let card = rig.named(Role::LIST_ITEM, "Varia").rect;
    assert!(rig.fx.texts().iter().any(|run| run.text == SAMPLE && card.contains(run.rect.left_center())), "a missing glyph falls back to the preset");
    assert!(service.urls().iter().all(|url| !url.contains("/u/")));

    service.failing.store(true, Ordering::SeqCst);
    rig.panel.borrow_mut().set_selected_text(None);
    rig.fx.settle();
    rig.sample(selection);
    rig.panel.borrow_mut().set_selected_text(Some(missing_glyph));
    rig.load();
    let urls = service.urls();
    assert!(urls.iter().any(|url| url.ends_with("/list/u/e9.woff2")), "the card requested the ordinary sample: {urls:?}");
    assert!(urls.iter().all(|url| !url.ends_with("/ascii.woff2")), "the card kept the loaded ASCII subset: {urls:?}");
    assert!(rig.offers("Varia", "Preview"), "the card offers the whole-font preview when neither subset can draw");

    rig.panel.borrow_mut().set_selected_text(Some(selection));
    rig.panel.borrow_mut().set_tab(Tab::Installed);
    rig.fx.settle();
    let card = rig.named(Role::LIST_ITEM, "Ubuntu").rect;
    assert!(
        rig.fx.texts().iter().any(|run| run.text == selection && card.contains(run.rect.left_center())),
        "the installed card draws the selection"
    );
}

#[trial]
fn a_space_in_the_selection_does_not_require_a_glyph_in_the_sample() {
    draws_from_the_sample_of_a("previews-selection-space", "A A");
}

#[trial]
fn a_hidden_character_in_the_selection_does_not_require_a_glyph_in_the_sample() {
    draws_from_the_sample_of_a("previews-selection-hidden", "A\u{200B}A");
}

/// The rules of a variation selector are not in a subset whose text has none.
#[trial]
fn a_variation_selector_in_the_selection_is_not_drawn_from_the_sample_without_it() {
    assert!(!sample_of_a_draws("previews-selection-selector", "A\u{FE00}"), "the sample subset would show the letter's own form");
}

/// The card of a family whose sample is "A" draws `selection` from the sample's subset, with no ASCII subset to load.
fn draws_from_the_sample_of_a(name: &str, selection: &str) {
    assert!(sample_of_a_draws(name, selection), "the sample subset draws the selection");
}

/// Whether the card of a family whose sample is "A" draws `selection`, with no ASCII subset to load.
fn sample_of_a_draws(name: &str, selection: &str) -> bool {
    let service = Arc::new(FakeService::default());
    service.no_ascii.store(true, Ordering::SeqCst);
    let family = format!(
        r#"{{"family":"Varia","categories":["SANS_SERIF"],"languages":[0],"scripts":["Latn"],"license":"OFL","sample_script":"Latn",
        "files":[{{"path":"ofl/varia/Varia-Regular.ttf","size":1000,"sha256":"{}","style":"normal","weight":400,"axes":[],"postscript":[]}}]}}"#,
        "ab".repeat(32)
    );
    let index = Index::from_json(service_json(&family).replace(SAMPLE, "A").as_bytes()).unwrap();
    let mut rig = service_rig(name, &service, index);
    rig.panel.borrow_mut().set_selected_text(Some(selection));
    rig.set_previews(true);
    rig.load();
    let card = rig.named(Role::LIST_ITEM, "Varia").rect;
    rig.fx.texts().iter().any(|run| run.text == selection && card.contains(run.rect.left_center()))
}

#[cfg(not(target_arch = "wasm32"))]
#[trial]
fn a_cached_ascii_subset_draws_when_the_sample_is_unavailable() {
    use craft_font_store::preview::{DiskCache, Instance, PreviewKey, Subset};

    let root = root("previews-cached-selection");
    std::fs::create_dir_all(root.join("store")).unwrap();
    let store = Arc::new(FakeStore::new(root.join("store"), HashMap::new()));
    let service = Arc::new(FakeService::default());
    let cache = DiskCache::new(root.join("cache"), 1024 * 1024);
    let ascii = PreviewKey::new(&"ab".repeat(32), Instance::List, Subset::Ascii).unwrap();
    cache.put(&ascii.path(), include_bytes!("../data/Tiny-glyf.woff2"));
    store.set_preview_service(Some(SERVICE)).unwrap();
    store.set_previews_enabled(false).unwrap();
    let previews = service.previews(&store).with_cache(Some(cache));
    let mut panel = FontsPanel::new(Options::new(catalog(&root), store.clone(), Ok(variable_index("Varia A")))).with_previews(previews);
    panel.set_selected_text(Some("A"));
    let mut rig = show_reporting(panel, store, host_with(Arc::new(MemorySections::default()), Arc::new(InlineJobs)), service.reports.clone());
    rig.load();
    let card = rig.named(Role::LIST_ITEM, "Varia A").rect;
    assert!(rig.fx.texts().iter().any(|run| run.text == "A" && card.contains(run.rect.left_center())), "the cached ASCII subset draws the selection");
    assert_eq!(service.started(), 0, "the panel made no network requests");
}

/// A retried sample that lacks glyphs in the selection falls through to ASCII.
#[trial]
fn the_details_sheet_requests_ascii_when_the_retried_sample_lacks_a_glyph() {
    let service = Arc::new(FakeService::default());
    let mut rig = service_rig("previews-selection-retry", &service, variable_index("Varia"));
    rig.set_previews(true);
    rig.load();
    service.urls();

    service.failing.store(true, Ordering::SeqCst);
    rig.open("Varia");
    rig.load();
    assert!(service.urls().iter().any(|url| url.contains("/var/sample-")), "the sheet requested the sample subset");

    service.failing.store(false, Ordering::SeqCst);
    rig.load();
    assert!(!service.urls().iter().any(|url| url.contains("/var/")), "the failed request backs off");

    service.held.store(true, Ordering::SeqCst);
    rig.fx.advance(31.0);
    rig.panel.borrow_mut().set_selected_text(Some("Sphinx"));
    rig.fx.settle();
    // The sheet still offers a whole-font preview while the failed sample is being retried.
    rig.named(Role::BUTTON, "Preview");
    service.held.store(false, Ordering::SeqCst);
    rig.load();
    let urls = service.urls();
    assert!(urls.iter().any(|url| url.contains("/var/sample-")), "the sheet retried the sample subset");
    assert!(urls.iter().any(|url| url.ends_with("/var/ascii.woff2")), "the loaded sample lacks glyphs in the selection: {urls:?}");
}

/// Every style of a variable file draws from one subset, whatever its axis sliders say.
#[trial]
fn a_variable_family_draws_one_subset_at_every_axis_value() {
    let service = Arc::new(FakeService::default());
    let mut rig = service_rig("previews-variable", &service, variable_index("Varia"));
    rig.set_previews(true);
    rig.load();
    service.urls();
    rig.open("Varia");
    rig.load();
    let urls = service.urls();
    let var: Vec<&String> = urls.iter().filter(|url| url.contains("/var/")).collect();
    assert!(var.len() == 1 && var[0].contains(&"ab".repeat(32)) && var[0].contains("/var/sample-"), "one subset for the variable file: {urls:?}");
    assert!(urls.iter().any(|url| url.contains(&"cd".repeat(32)) && url.contains("/list/sample-")), "the static italic's own: {urls:?}");
    for style in ["Thin", "Regular", "Bold", "Italic"] {
        assert!(rig.present(style), "no {style} row");
    }

    // The section of the axes has the name of the file's row in the list of styles.
    let axes = rig.named(Role::BUTTON, "Variable 100–900");
    rig.fx.access(AccessActionKind::Click, &axes).settle();
    let weight = rig.named(Role::SLIDER, "Weight");
    assert!(rig.present("400") && !rig.present("401"));
    rig.fx.access(AccessActionKind::Increment, &weight);
    rig.load();
    assert!(rig.present("401"), "the slider moved");
    assert!(service.urls().is_empty(), "the slider asked for another subset");
}

/// The rows the crate exports read without a problem, and a Host with them shows the panel in its language.
#[trial]
fn the_exported_rows_show_the_panel_in_japanese() {
    let (i18n, problems) = I18n::new(CATALOGS, &["ja", "ar"]);
    assert!(problems.is_empty() && i18n.check_all().is_empty(), "{problems:?} {:?}", i18n.check_all());
    let lang = i18n.from_code("ja").unwrap();
    let root = root("japanese");
    let store = Arc::new(FakeStore::new(root.join("store"), HashMap::new()));
    let panel = FontsPanel::new(Options::new(catalog(&root), store.clone(), Ok(index())));
    let rig = show(panel, store, Arc::new(Host::builder(APP).i18n(Arc::new(i18n)).lang(lang).jobs(Arc::new(InlineJobs)).build()));
    assert!(rig.present("すべてのカテゴリ") && !rig.present("All categories"));
}

/// The panel over one family, `Noticed`, that comes with a NOTICE.
fn notice_rig(name: &str, jobs: Arc<dyn Jobs>) -> Rig {
    let file = format!(
        r#"{{"path":"apache/a/A-Regular.ttf","size":1000,"sha256":"{}","style":"normal","weight":400,"axes":[],"postscript":[]}}"#,
        "aa".repeat(32)
    );
    let notice = format!(r#"{{"path":"apache/a/NOTICE","size":10,"sha256":"{}"}}"#, "bb".repeat(32));
    let family = format!(
        r#"{{"family":"Noticed","categories":["SANS_SERIF"],"languages":[0],"scripts":["Latn"],"license":"APACHE2","notice_file":{notice},"files":[{file}]}}"#
    );
    let root = root(name);
    let files = HashMap::from([("apache/a/NOTICE".to_owned(), b"Copyright Noticed".to_vec())]);
    let store = Arc::new(FakeStore::new(root.join("store"), files));
    let panel = FontsPanel::new(Options::new(catalog(&root), store.clone(), Ok(service_index(&family))));
    show(panel, store, host_with(Arc::new(MemorySections::default()), jobs))
}

/// The details pane reads a NOTICE once it has shown the family for a moment, and not at all for a family that an
/// automation client brought back by switching tabs, when automation may not download.
#[trial]
fn the_details_pane_reads_the_notice_of_a_family_it_rests_on() {
    let reads = |rig: &Rig| rig.fx.texts().iter().any(|painted| painted.text.contains("Copyright Noticed"));
    let mut rig = notice_rig("pane-notice", Arc::new(InlineJobs));
    rig.fx.room(PANE_ROOM).settle();
    rig.allow();
    let at = rig.on_card("Noticed");
    rig.fx.click_at(at).frame(Vec::new());
    assert_eq!(rig.panel.borrow().details_family().as_deref(), Some("Noticed"));
    assert!(!reads(&rig), "the family was only passed so far");
    rig.fx.advance(1.0).settle();
    assert!(reads(&rig));

    let mut rig = notice_rig("pane-notice-injected", Arc::new(InlineJobs));
    rig.panel.borrow_mut().allow_injected_installs(false);
    rig.fx.room(PANE_ROOM).settle();
    rig.select("Noticed");
    let tab = |rig: &Rig, name: &str| {
        let found = |tab: &Target| craft_ui::testing::access::name(rig.fx.tree(), tab.node).is_some_and(|label| label.starts_with(name));
        rig.fx.by_role(Role::TAB).into_iter().find(found).unwrap_or_else(|| panic!("no tab `{name}`"))
    };
    let installed = tab(&rig, "Installed");
    rig.click_injected_target(&installed);
    assert_eq!(rig.panel.borrow().tab(), Tab::Installed);
    rig.allow();
    let browse = tab(&rig, "Browse");
    rig.click_injected_target(&browse);
    assert_eq!(rig.panel.borrow().details_family().as_deref(), Some("Noticed"));
    rig.fx.advance(1.0).settle();
    assert!(!reads(&rig), "automation may not start the download");
}

/// With downloads off, a family's NOTICE is offered in its sheet and not read until the user asks.
#[trial]
fn a_notice_is_read_only_when_asked_while_downloads_are_off() {
    let mut rig = notice_rig("notice", Arc::new(InlineJobs));
    rig.open("Noticed");
    assert!(!rig.panel.borrow().downloads_allowed());
    rig.named(Role::BUTTON, "Show Notice");
    assert!(!rig.present("Copyright Noticed"), "the text is not read");
    assert!(!rig.present("Retry"), "nor was a read refused");

    rig.panel.borrow_mut().allow_injected_installs(false);
    rig.click_injected("Show Notice");
    assert!(rig.present(ONLY_THE_USER));
    assert!(!rig.present("Retry"));
    rig.allow();
    assert!(rig.fx.texts().iter().any(|painted| painted.text.contains("Copyright Noticed")), "read once downloads are allowed");

    let deferred = Arc::new(Deferred::default());
    let mut rig = notice_rig("notice-retry", deferred.clone());
    deferred.runner()();
    rig.open("Noticed");
    rig.click_injected("Show Notice");
    rig.panel.borrow_mut().allow_injected_installs(false);
    deferred.runner()();
    rig.fx.settle();
    assert!(rig.present(ONLY_THE_USER));

    rig.click("Show Notice");
    deferred.runner()();
    rig.fx.settle();
    assert!(rig.present("Retry"));
    assert!(!rig.present(ONLY_THE_USER));

    rig.panel.borrow_mut().allow_injected_installs(true);
    rig.click_injected("Retry");
    assert!(!rig.present("Retry"));
    rig.panel.borrow_mut().allow_injected_installs(false);
    deferred.runner()();
    rig.fx.settle();
    assert!(rig.present(ONLY_THE_USER));
    assert!(rig.present("Retry"));

    rig.allow();
    rig.click("Retry");
    deferred.runner()();
    rig.fx.settle();
    assert!(rig.fx.texts().iter().any(|painted| painted.text.contains("Copyright Noticed")));

    let deferred = Arc::new(Deferred::default());
    let mut rig = notice_rig("notice-reopen", deferred.clone());
    deferred.runner()();
    rig.allow();
    let card = rig.named(Role::LIST_ITEM, "Noticed");
    let at = Pos2::new(card.rect.left() + 4.0, card.rect.top() + 4.0);
    WindowHost::of(rig.fx.ctx()).inject_click(ViewportId::ROOT, at, PointerButton::Primary, 2, Default::default(), false);
    rig.fx.run_injected().settle();
    assert_eq!(rig.panel.borrow().details_family().as_deref(), Some("Noticed"));
    rig.panel.borrow_mut().allow_injected_installs(false);
    deferred.runner()();
    rig.fx.settle();
    assert!(rig.present(ONLY_THE_USER));
    assert!(deferred.0.lock().unwrap().iter().all(|(name, _)| name == FACE_JOBS), "the refused sheet did not retry");

    rig.key(Key::Escape);
    rig.open("Noticed");
    deferred.runner()();
    rig.fx.settle();
    assert!(rig.fx.texts().iter().any(|painted| painted.text.contains("Copyright Noticed")), "reopening reads the notice automatically");
    assert!(!rig.present(ONLY_THE_USER));
}

/// A read of a NOTICE that the host drops unrun, as when its thread can't start, fails with a Retry.
#[trial]
fn a_notice_read_the_host_drops_can_be_retried() {
    let deferred = Arc::new(Deferred::default());
    let mut rig = notice_rig("notice-dropped", deferred.clone());
    // The start-up copy's runner.
    deferred.runner()();
    rig.allow();
    rig.open("Noticed");
    drop(deferred.runner());
    rig.fx.settle();
    assert!(rig.present(NOT_STARTED), "{:?}", rig.shown_texts());

    rig.click("Retry");
    deferred.runner()();
    rig.fx.settle();
    assert!(rig.fx.texts().iter().any(|painted| painted.text.contains("Copyright Noticed")));
    assert!(!rig.present(NOT_STARTED));
}

#[trial]
fn default_filters_are_sans_serif_and_the_system_language() {
    let mut rig = setup("default-filters");
    rig.panel.borrow_mut().use_default_filters("ja-JP");
    rig.fx.settle();
    assert_eq!(rig.panel.borrow().results(), ["Noto Sans JP"]);
    rig.panel.borrow_mut().use_default_filters("fr");
    rig.fx.settle();
    assert_eq!(rig.panel.borrow().results(), ["Noto Sans JP", "Ubuntu"], "no French in the index: English");
}

/// A language picked in the Language dropdown narrows the families to those that support it.
#[trial]
fn the_language_dropdown_narrows_the_families() {
    let mut rig = setup("language-filter");
    assert_eq!(rig.panel.borrow().results().len(), 4);
    let field = rig.named(Role::COMBO_BOX, "Language");
    rig.fx.click(&field);
    rig.fx.settle();
    rig.click("Japanese · 日本語");
    assert_eq!(rig.panel.borrow().results(), ["Noto Sans JP"]);
}

#[trial]
fn the_language_filter_survives_an_index_load_failure() {
    let mut rig = setup("language-filter-after-index-error");
    let field = rig.named(Role::COMBO_BOX, "Language");
    rig.fx.click(&field);
    rig.fx.settle();
    rig.click("Japanese · 日本語");
    assert_eq!(rig.panel.borrow().results(), ["Noto Sans JP"]);

    rig.panel.borrow_mut().set_index(Err("Index unavailable".into()));
    rig.fx.settle();
    rig.panel.borrow_mut().set_index(Ok(index()));
    rig.fx.settle();
    assert_eq!(rig.panel.borrow().results(), ["Noto Sans JP"]);

    rig.panel.borrow_mut().set_index(Err("Index unavailable".into()));
    rig.panel.borrow_mut().set_index(Ok(variable_index("Varia")));
    rig.panel.borrow_mut().set_index(Ok(index()));
    rig.fx.settle();
    assert_eq!(rig.panel.borrow().results().len(), 4);
}

/// A host reads each source's families and sets the Source and Show filters, which the panel's controls show.
#[trial]
fn a_host_sets_the_source_and_show_filters() {
    let mut rig = setup("host-filters");
    let counts = rig.panel.borrow().source_counts();
    let counted: Vec<_> = counts.iter().map(|c| (c.id.as_str(), c.name.as_str(), c.families, c.installed)).collect();
    assert_eq!(counted, [("google/fonts", "Google Fonts", 4, 1)]);

    rig.panel.borrow_mut().set_show_filter(ShowFilter::NotInstalled);
    rig.fx.settle();
    assert_eq!(rig.panel.borrow().results(), ["Amiri", "Hack", "Noto Sans JP"]);
    rig.panel.borrow_mut().set_source(Some("notofonts"));
    rig.fx.settle();
    assert!(rig.panel.borrow().results().is_empty());
    rig.click("Clear Filters");
    assert_eq!((rig.panel.borrow().source(), rig.panel.borrow().show_filter()), (None, ShowFilter::All));
    assert_eq!(rig.panel.borrow().results().len(), 4);
    assert_eq!(rig.panel.borrow().source_counts(), counts, "the counts don't follow the filters");
}

const CRAFT_HACK: &str = "fonts/hack/Hack-Regular.ttf";
const CRAFT_SOURCE: &str = "storytold/craft-fonts";

/// The test index with a second source, Craft Fonts, that has a Hack of its own and Ubuntu Glow, whose one file has the
/// PostScript name of the system's Ubuntu Light.
fn two_source_index(base: Index) -> Index {
    replacement_index(base, "")
}

fn replacement_index(base: Index, hack_postscript: &str) -> Index {
    let commit = "45e3d5269e4a17d823f6d84470bc084dc5ae46f6";
    let file = |path: &str, size: usize, postscript: &str| {
        format!(
            r#"{{"path":"{path}","size":{size},"sha256":"{}","style":"normal","weight":400,"axes":[],"postscript":[{postscript}]}}"#,
            "0b".repeat(32)
        )
    };
    let family = |name: &str, file: String| {
        format!(r#"{{"family":"{name}","categories":["MONOSPACE"],"languages":[0],"scripts":["Latn"],"license":"OFL","files":[{file}]}}"#)
    };
    let craft = format!(
        r#"{{"schema":1,"version":"1.3","source":"{CRAFT_SOURCE}","commit":"{commit}",
        "source_info":{{"id":"{CRAFT_SOURCE}","name":"Craft Fonts","curated":true,"file_urls":["https://cdn.jsdelivr.net/gh/{CRAFT_SOURCE}@{commit}/{{path}}"]}},
        "languages":[{{"id":"en_Latn","name":"English","script":"Latn","population":1}}],
        "scripts":[{{"id":"Latn","name":"Latin"}}],
        "families":[{},{}]}}"#,
        family("Hack", file(CRAFT_HACK, epaint_default_fonts::HACK_REGULAR.len(), hack_postscript)),
        family("Ubuntu Glow", file("fonts/ubuntuglow/UbuntuGlow-Light.ttf", 1000, r#""Ubuntu-Light""#)),
    );
    Index::merge([base, Index::from_json(craft.as_bytes()).unwrap()])
}

/// The panel over [`two_source_index`], with Ubuntu Light on the system and an empty store, downloads allowed.
fn two_source_rig(name: &str) -> Rig {
    two_source_jobs(name, Arc::new(InlineJobs))
}

/// [`two_source_rig`] with the installs run by `jobs`.
fn two_source_jobs(name: &str, jobs: Arc<dyn Jobs>) -> Rig {
    let root = root(name);
    let system = root.join("usr/share/fonts");
    std::fs::create_dir_all(&system).unwrap();
    std::fs::write(system.join("Ubuntu-Light.ttf"), epaint_default_fonts::UBUNTU_LIGHT).unwrap();
    let store_dir = root.join("store");
    std::fs::create_dir_all(&store_dir).unwrap();
    let hack = epaint_default_fonts::HACK_REGULAR.to_vec();
    let files = HashMap::from([(HACK.to_owned(), hack.clone()), (CRAFT_HACK.to_owned(), hack)]);
    let store = Arc::new(FakeStore::new(store_dir, files));
    let panel = FontsPanel::new(Options::new(catalog(&root), store.clone(), Ok(two_source_index(index()))));
    let mut rig = show(panel, store, host_with(Arc::new(MemorySections::default()), jobs));
    rig.allow();
    rig
}

impl Rig {
    /// Shows the catalogue families of the source `id` only.
    fn only(&mut self, id: &str) {
        self.panel.borrow_mut().set_source(Some(id));
        self.fx.settle();
    }

    /// How many of the source `id`'s families are installed.
    fn installed_of(&self, id: &str) -> usize {
        self.panel.borrow().source_counts().into_iter().find(|c| c.id == id).map_or(0, |c| c.installed)
    }
}

/// Google Fonts' Hack installed leaves Craft Fonts' Hack not installed: its card says where the name is installed from
/// and still offers Install.
#[trial]
fn another_sources_install_does_not_mark_this_family_installed() {
    let mut rig = two_source_rig("same-name-card");
    rig.type_into("Search", "Hack");
    rig.only("google/fonts");
    let before = rig.installed_of("google/fonts");
    rig.click("Install");
    assert_eq!(rig.installed_of("google/fonts"), before + 1);

    rig.only(CRAFT_SOURCE);
    assert_eq!(rig.installed_of(CRAFT_SOURCE), 0);
    assert!(rig.present("Installed from Google Fonts"));
    assert!(rig.fx.by_label("Install").is_some(), "Craft Fonts' Hack still offers Install");
    rig.panel.borrow_mut().set_show_filter(ShowFilter::Installed);
    rig.fx.settle();
    assert!(rig.panel.borrow().results().is_empty(), "the Installed filter leaves Craft Fonts' Hack out");
}

/// Installing a family whose name another source's family has installed asks first; Cancel and Escape install nothing,
/// Replace leaves only the new one installed.
#[trial]
fn a_same_name_install_asks_and_replace_leaves_one() {
    let mut rig = two_source_rig("same-name-replace");
    rig.store.set_craft_apps_only(true).unwrap();
    rig.type_into("Search", "Hack");
    rig.only("google/fonts");
    let google = rig.installed_of("google/fonts");
    rig.click("Install");
    rig.only(CRAFT_SOURCE);
    let before = rig.store.calls().len();

    rig.click("Install");
    assert!(rig.present("Hack is already installed from Google Fonts. Replace it with the Craft Fonts version?"));
    rig.click("Cancel");
    rig.click("Install");
    assert!(rig.present("Replace Hack?"));
    rig.key(Key::Escape);
    assert!(!rig.present("Replace Hack?"));
    assert_eq!(rig.store.calls().len(), before, "neither answer changed anything");

    rig.panel.borrow_mut().set_downloads_allowed(false).unwrap();
    rig.fx.settle();
    rig.click_injected("Install");
    rig.panel.borrow_mut().allow_injected_installs(false);
    rig.click("Replace");
    assert!(rig.present(ONLY_THE_USER));
    assert_eq!(rig.store.calls().len(), before);
    rig.panel.borrow_mut().allow_injected_installs(true);
    rig.click_injected("Install");
    rig.click("Replace");
    rig.allow_and_go_on();
    assert_eq!(rig.store.calls()[before..], [Call::Remove("Hack".into()), Call::Install("Hack".into())]);
    let families = rig.store.installed_families();
    assert_eq!(families.len(), 1, "one Hack is installed: {families:?}");
    assert_eq!(families[0].source, CRAFT_SOURCE);
    assert_eq!((rig.installed_of(CRAFT_SOURCE), rig.installed_of("google/fonts")), (1, google), "Google Fonts' Hack is gone");

    rig.only("google/fonts");
    let before = rig.store.calls().len();
    rig.panel.borrow_mut().set_downloads_allowed(false).unwrap();
    rig.fx.settle();
    rig.click("Install");
    rig.click_injected("Replace");
    rig.allow_and_go_on();
    assert_eq!(rig.store.calls()[before..], [Call::Remove("Hack".into()), Call::Install("Hack".into())]);
    assert_eq!(rig.store.available_to_all_choice("Hack", &[]), Some(false));
    assert_eq!((rig.installed_of(CRAFT_SOURCE), rig.installed_of("google/fonts")), (0, google + 1));
}

#[trial]
fn an_injected_replacement_keeps_both_families_when_the_second_has_os_copies() {
    let root = root("replace-with-os-copies");
    let index = replacement_index(index(), r#""Ubuntu-Light""#);
    let files = HashMap::from([
        (HACK.to_owned(), epaint_default_fonts::HACK_REGULAR.to_vec()),
        (UBUNTU.to_owned(), epaint_default_fonts::UBUNTU_LIGHT.to_vec()),
    ]);
    let store = Arc::new(FakeStore::new(root.join("store"), files));
    store.allow_downloads(true).unwrap();
    for (family, shared) in [("Hack", false), ("Ubuntu", true)] {
        let entry = index.family_from("google/fonts", family).unwrap();
        store.install(&index, entry, &mut |_| {}).unwrap();
        store.set_available_to_all_choice(family, &[], shared).unwrap();
    }
    store.make_available("Ubuntu", &[]).unwrap();

    let panel = FontsPanel::new(Options::new(catalog(&root), store.clone(), Ok(index)));
    let mut rig = show(panel, store.clone(), host_with(Arc::new(MemorySections::default()), Arc::new(InlineJobs)));
    rig.only(CRAFT_SOURCE);
    rig.open("Hack");
    rig.click("Install All");
    assert!(rig.present("Replace Hack?"));
    assert!(rig.fx.texts().iter().any(|painted| painted.text.contains("Ubuntu (Google Fonts)")));
    let before = store.calls();
    let installed = store.installed_families();
    rig.click_injected("Replace");
    assert!(rig.present(ONLY_THE_USER));
    assert!(!rig.panel.borrow().is_busy());
    assert_eq!(store.calls(), before);
    assert_eq!(store.installed_families(), installed);
    assert!(installed.iter().all(|family| family.dir.is_dir()));
    assert!(store.is_available_to_all("Ubuntu", &[]));
}

#[cfg(not(target_arch = "wasm32"))]
#[trial]
fn a_stale_store_folder_keeps_another_sources_choice_and_copies() {
    use craft_font_store::{FontStore, sha256_hex};
    use serde_json::json;

    let root = root("stale-sharing-target");
    let env =
        FontEnv { os: Os::MacOs, root: root.clone(), home: Some(root.join("home")), font_store: Some(root.join("store")), ..FontEnv::default() };
    let catalog = Arc::new(Catalog::new(env).with_font_service(false));
    let user = FontStore::for_user(catalog.env()).unwrap();
    let suite = SuiteStore::for_user(catalog).unwrap();
    let index = replacement_index(index(), r#""Hack-Regular""#);
    let family = index.family_from("google/fonts", "Hack").unwrap();
    let stale = index.family_from(CRAFT_SOURCE, "Hack").unwrap();
    let file = &family.files[0];
    let bytes = epaint_default_fonts::HACK_REGULAR;
    let dir = user.dir().join(family.dir());
    let stale_dir = user.dir().join(stale.dir());
    assert_ne!(dir, stale_dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(file.file_name()), bytes).unwrap();
    let manifest = json!({"version": 1, "families": [{
        "family": family.family, "source": family.source, "dir": family.dir(), "license": "OFL",
        "license_file": null, "files": [{
            "name": file.file_name(), "path": file.path, "size": bytes.len(), "sha256": sha256_hex(bytes), "commit": ""
        }]
    }]});
    std::fs::write(user.dir().join("manifest.json"), manifest.to_string()).unwrap();
    let copies = user.make_available(&family.source, &family.family).unwrap();
    suite.set_available_to_all_choice(&family.family, &[], true).unwrap();

    let stale_files = [stale_dir];
    assert!(suite.set_available_to_all_choice(&stale.family, &stale_files, false).is_err());
    assert!(suite.withdraw(&stale.family, &stale_files).is_err());
    assert_eq!(suite.available_to_all_choice(&family.family, &[dir]), Some(true));
    assert_eq!(suite.available_to_all_choice(&family.family, &[root.join("outside.ttf")]), Some(true));
    assert!(!copies.is_empty());
    assert!(copies.iter().all(|copy| copy.is_file()));
}

#[trial]
fn a_same_name_install_waits_for_a_queued_whole_family_removal() {
    let deferred = Arc::new(Deferred::default());
    let mut rig = two_source_jobs("same-name-queued-removal", deferred.clone());
    rig.type_into("Search", "Hack");
    rig.only("google/fonts");
    let google = rig.installed_of("google/fonts");
    rig.click("Install");
    deferred.runner()();
    rig.panel.borrow_mut().set_tab(Tab::Installed);
    rig.fx.settle();

    let before = rig.store.calls().len();
    rig.remove("Hack");
    rig.panel.borrow_mut().set_tab(Tab::Catalogue);
    rig.only(CRAFT_SOURCE);
    rig.click("Install");
    assert!(rig.present("A font from Google Fonts is being removed. Try again when that finishes."));
    rig.click("OK");

    deferred.runner()();
    rig.fx.settle();
    assert_eq!(rig.store.calls()[before..], [Call::Remove("Hack".into())]);

    rig.click("Install");
    assert!(!rig.present("Hack can't be installed"));
    assert!(!rig.present("Replace Hack?"));
    deferred.runner()();
    rig.fx.settle();
    assert_eq!(rig.store.calls()[before + 1..], [Call::Install("Hack".into()), Call::MakeAvailable("Hack".into())]);
    assert_eq!((rig.installed_of(CRAFT_SOURCE), rig.installed_of("google/fonts")), (1, google));
}

#[trial]
fn a_same_name_install_reports_a_queued_style_removal_as_busy() {
    let deferred = Arc::new(Deferred::default());
    let mut rig = two_source_jobs("same-name-queued-style-removal", deferred.clone());
    rig.type_into("Search", "Hack");
    rig.only("google/fonts");
    rig.click("Install");
    deferred.runner()();
    rig.fx.settle();

    rig.open("Hack");
    rig.click_in_sheet("Remove");
    rig.key(Key::Escape);
    rig.only(CRAFT_SOURCE);
    rig.click("Install");
    assert!(rig.present("Hack can't be installed"));
    assert!(!rig.present("Replace Hack?"));

    let before = rig.store.calls().len();
    deferred.runner()();
    rig.fx.settle();
    assert_eq!(rig.store.calls()[before..], [Call::Remove("Hack".into())]);
}

#[trial]
fn a_replacement_retires_a_removal_failure_even_if_its_download_fails() {
    let deferred = Arc::new(Deferred::default());
    let mut rig = two_source_jobs("replace-after-failed-removal", deferred.clone());
    rig.type_into("Search", "Hack");
    rig.only("google/fonts");
    let conflict = "Not copied to your system's fonts folder: /fonts/Hack.ttf is in the way";
    rig.store.refuse_next(vec![Conflict { postscript: None, path: PathBuf::from("/fonts/Hack.ttf") }]);
    rig.click("Install");
    deferred.runner()();
    rig.fx.settle();
    rig.open("Hack");
    assert!(rig.present(conflict));
    rig.key(Key::Escape);
    rig.panel.borrow_mut().set_tab(Tab::Installed);
    rig.fx.settle();

    rig.remove("Hack");
    let dir = rig.store.installed_families()[0].dir.clone();
    rig.store.fail_next_removal_with(|| "Removal failed".into());
    deferred.runner()();
    rig.fx.settle();
    assert!(rig.says("Couldn't remove"));

    rig.panel.borrow_mut().set_tab(Tab::Catalogue);
    rig.only(CRAFT_SOURCE);
    rig.click("Install");
    rig.store.fail_next("Download failed");
    rig.click("Replace");
    deferred.runner()();
    rig.fx.settle();
    assert!(!dir.exists(), "the replacement removed the old files");
    assert!(rig.says("Couldn't install"));
    assert!(!rig.present(conflict), "the replacement cleared the removed family's notice");

    rig.only("google/fonts");
    rig.store.set_craft_apps_only(true).unwrap();
    rig.click("Install");
    deferred.runner()();
    rig.fx.settle();
    assert_eq!(rig.store.installed_families()[0].dir, dir);
    assert!(!rig.says("Couldn't remove"));
    rig.open("Hack");
    assert!(!rig.present(conflict), "the failed replacement still removed the family");
    rig.key(Key::Escape);
    rig.panel.borrow_mut().set_tab(Tab::Installed);
    rig.fx.settle();
    assert!(rig.offers("Hack", "Remove…"));
}

/// A family that shares a name with a font outside the font store is refused with the reason, and nothing is installed.
#[trial]
fn a_system_font_of_the_same_name_refuses_the_install() {
    let mut rig = two_source_rig("same-name-system");
    // Ubuntu has the system font's family name: it counts as installed, under its own label.
    rig.type_into("Search", "Ubuntu");
    rig.only("google/fonts");
    assert!(rig.present("Same name installed"));
    assert_eq!(rig.installed_of("google/fonts"), 1);

    // Ubuntu Glow has its PostScript name.
    rig.only(CRAFT_SOURCE);
    rig.click("Install");
    assert!(rig.present("Ubuntu Glow can't be installed"));
    assert!(rig.present(
        "A font installed outside the font store already has the name of Ubuntu Glow or of one of its styles, and the font store can't replace it. To install the Craft Fonts version, first remove that font with your system's font tools."
    ));
    rig.click("OK");
    assert!(!rig.present("Ubuntu Glow can't be installed"));
    assert!(rig.store.calls().is_empty(), "nothing was installed");
}

impl Rig {
    /// Finds the button `name` in the open details sheet, after the buttons on the cards behind it: the last style's
    /// where styles have one.
    fn sheet_button(&self, name: &str) -> Target {
        let mut buttons = self.fx.by_role(Role::BUTTON).into_iter();
        buttons
            .rfind(|target| craft_ui::testing::access::name(self.fx.tree(), target.node).is_some_and(|found| is_button(name, found)))
            .unwrap_or_else(|| panic!("no button `{name}` in the sheet"))
    }

    fn click_in_sheet(&mut self, name: &str) {
        let button = self.sheet_button(name);
        self.fx.click(&button);
        self.fx.settle();
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[trial]
fn only_a_canceled_download_ends_without_an_error() {
    let store = SuiteStore::for_user(catalog(&root("suite-download-cancel"))).unwrap();
    let index = index();
    let family = index.families().iter().find(|family| family.family == "Hack").unwrap();
    let mut progress = |_| panic!("the download should stop before reporting progress");

    store.allow_downloads(false).unwrap();
    assert!(store.download_cancelable(&index, family, &Cancel::new(), &mut progress).is_err());

    store.allow_downloads(true).unwrap();
    let cancel = Cancel::new();
    cancel.cancel();
    assert!(matches!(store.download_cancelable(&index, family, &cancel, &mut progress), Ok(None)));
}

#[cfg(not(target_arch = "wasm32"))]
#[trial]
fn an_automation_install_leaves_the_pending_system_copy_alone() {
    use craft_font_store::{FontStore, Network, sha256_hex};
    use serde_json::json;

    let root = root("shared-suite-install");
    let env =
        FontEnv { os: Os::MacOs, root: root.clone(), home: Some(root.join("home")), font_store: Some(root.join("store")), ..FontEnv::default() };
    let catalog = Arc::new(Catalog::new(env).with_font_service(false));
    let user = FontStore::for_user(catalog.env()).unwrap().with_catalog(Arc::clone(&catalog));
    let suite = Arc::new(SuiteStore::for_user(Arc::clone(&catalog)).unwrap().with_default_network(Network::On));
    let index = index();
    user.set_previews_enabled(false).unwrap();
    let deferred = Arc::new(Deferred::default());
    let panel = FontsPanel::new(Options::new(Arc::clone(&catalog), suite.clone(), Ok(index.clone())));
    let store = Arc::new(FakeStore::new(root.join("unused"), HashMap::new()));
    let mut rig = show(panel, store, host_with(Arc::new(MemorySections::default()), deferred.clone()));
    deferred.runner()();
    let panel = Rc::clone(&rig.panel);
    let mut sources = Fixture::new(move |ui| {
        FontSources::new(&mut panel.borrow_mut()).show(ui);
    });
    sources.in_room(Room::Window).settle();
    let update = sources.by_label("Update sources").unwrap();
    let host = WindowHost::of(sources.ctx());
    host.inject_click(ViewportId::ROOT, update.rect.center(), PointerButton::Primary, 1, Default::default(), false);
    sources.run_injected().settle();
    assert!(sources.by_label(ONLY_THE_USER).is_some() || sources.texts().iter().any(|painted| painted.text == ONLY_THE_USER));
    assert!(!rig.panel.borrow().fetching_sources());

    rig.type_into("Search", "Hack");
    rig.open_menu("Hack");
    rig.click_injected("Preview");
    let allow = rig.answer("Allow Downloads");
    rig.click_injected_target(&allow);
    assert!(rig.present(ONLY_THE_USER));
    assert!(!rig.panel.borrow().is_busy());

    let mut family = index.family("Hack").unwrap().clone();
    let dir = family.dir().to_owned();
    let file = &mut family.files[0];
    let bytes = epaint_default_fonts::HACK_REGULAR;
    file.sha256 = sha256_hex(bytes);
    let name = file.file_name().to_owned();
    std::fs::create_dir_all(user.dir().join(&dir)).unwrap();
    std::fs::write(user.dir().join(&dir).join(&name), bytes).unwrap();
    let mut manifest = json!({"version": 1, "families": [{
        "family": family.family, "source": family.source, "dir": dir, "license": "OFL",
        "license_file": null, "files": [{
            "name": name, "path": file.path, "size": file.size, "sha256": file.sha256, "commit": ""
        }]
    }]});
    std::fs::write(user.dir().join("manifest.json"), manifest.to_string()).unwrap();
    let (source, family_name) = (&family.source, &family.family);
    let copies = user.make_available(source, family_name).unwrap();
    std::fs::remove_file(&copies[0]).unwrap();
    assert_eq!(user.pending_files(source, family_name), [name.as_str()]);

    let agent = suite.for_automation().unwrap();
    assert!(suite.downloads_allowed());
    assert!(!agent.downloads_allowed());
    assert!(agent.allow_downloads(true).is_err());
    suite.allow_downloads(true).unwrap();
    assert!(agent.downloads_allowed());
    agent.install(&index, &family, &mut |_| {}).unwrap();
    assert!(!copies[0].exists());
    assert_eq!(user.pending_files(source, family_name), [name.as_str()]);

    suite.install(&index, &family, &mut |_| {}).unwrap();
    assert!(copies[0].is_file());
    assert!(user.pending_files(source, family_name).is_empty());

    catalog.rescan();
    rig.fx.settle();
    rig.open("Hack");
    for action in ["Remove", "Remove All"] {
        let button = rig.sheet_button(action);
        rig.click_injected_target(&button);
        assert!(rig.panel.borrow().is_busy());
        deferred.runner()();
        rig.fx.settle();
        assert!(rig.present(ONLY_THE_USER));
        assert!(!rig.says("Couldn't remove"));
        assert!(!rig.panel.borrow().is_busy());
        assert!(copies[0].is_file(), "{action} leaves the system copy in place");
        assert!(user.dir().join(&dir).join(&name).is_file(), "{action} leaves the store file in place");
    }
    let remove_all = rig.sheet_button("Remove All");
    rig.click_injected_target(&remove_all);
    rig.panel.borrow_mut().allow_injected_installs(false);
    deferred.runner()();
    rig.fx.settle();
    assert!(rig.present(ONLY_THE_USER));
    rig.key(Key::Escape);

    let extra_name = "Hack-Light.ttf";
    let extra_bytes = epaint_default_fonts::UBUNTU_LIGHT;
    std::fs::write(user.dir().join(&dir).join(extra_name), extra_bytes).unwrap();
    manifest["families"][0]["files"].as_array_mut().unwrap().push(json!({
        "name": extra_name, "path": "ofl/hack/Hack-Light.ttf", "size": extra_bytes.len(), "sha256": sha256_hex(extra_bytes), "commit": ""
    }));
    std::fs::write(user.dir().join("manifest.json"), manifest.to_string()).unwrap();
    assert_eq!(user.pending_files(source, family_name), [extra_name]);
    catalog.rescan();
    rig.fx.settle();
    rig.open("Hack");
    assert!(rig.present("Some styles haven't been copied to your system's fonts folder yet"));
    assert!(rig.present("Make available to all apps"));
    rig.click("Keep in Craft apps only");
    deferred.runner()();
    rig.fx.settle();
    assert!(!copies[0].exists());
    assert!(rig.present("Kept in Craft apps only"));
    rig.click("Make available to all apps");
    deferred.runner()();
    rig.fx.settle();
    assert!(rig.present("Available to all apps"));
    assert!(user.pending_files(source, family_name).is_empty());
}

fn canceled_announcements(fx: &Fixture) -> usize {
    craft_ui::runtime::frame::take_output(fx.ctx())
        .announcements
        .iter()
        .filter(|said| said.trim_end_matches('\u{200b}') == "Download canceled.")
        .count()
}

/// Cancel stops the running download, leaves the family uninstalled, and offers Install again.
#[trial]
fn canceling_a_running_install_installs_nothing() {
    let deferred = Arc::new(Deferred::default());
    let mut rig = setup_jobs("cancel-running", Arc::new(MemorySections::default()), deferred.clone());
    rig.allow();
    rig.type_into("Search", "Hack");
    rig.store.hold();
    rig.click("Install");
    let seen = rig.reports.count();
    let runner = rig.run(deferred.runner());
    // The progress report asks for a repaint, and then the download is held.
    rig.reports.wait_past(seen);
    rig.fx.settle();
    rig.click("Cancel");
    // Nothing releases the store, so the job ends only when Cancel stops the held download.
    runner.join();
    rig.fx.settle();
    assert_eq!(canceled_announcements(&rig.fx), 1);
    assert_eq!(rig.store.calls(), [Call::Install("Hack".into())], "the canceled family is not copied to the system fonts");
    assert!(!rig.has_installed("Hack"));
    assert!(rig.fx.by_label("Install").is_some() && rig.fx.by_label("Retry").is_none(), "the card offers the family again, with no error");
}

#[trial]
fn an_error_after_canceling_a_retry_leaves_no_download_failure() {
    let deferred = Arc::new(Deferred::default());
    let mut rig = setup_jobs("cancel-failed-download", Arc::new(MemorySections::default()), deferred.clone());
    rig.allow();
    rig.type_into("Search", "Hack");
    rig.store.fail_next("First download failed");
    rig.click("Install");
    deferred.runner()();
    rig.fx.settle();
    let (error, hold) = rig.stop();
    rig.store.fail_next_with(move || {
        hold();
        "Download failed".into()
    });

    rig.click("Retry");
    let runner = rig.run(deferred.runner());
    error.wait(&runner);
    rig.click("Cancel");
    error.release();
    runner.join();
    rig.fx.settle();

    assert!(!rig.has_installed("Hack"));
    assert!(rig.present("Install"));
    assert!(!rig.present("Retry"));
}

#[trial]
fn the_panel_stays_busy_until_it_shows_the_install_result() {
    let deferred = Arc::new(Deferred::default());
    let mut rig = setup_jobs("busy-install", Arc::new(MemorySections::default()), deferred.clone());
    rig.allow();
    rig.type_into("Search", "Hack");
    let (write, hold) = rig.stop();
    rig.store.before_next_write(hold);

    assert!(!rig.panel.borrow().is_busy());
    rig.click("Install");
    assert!(rig.panel.borrow().is_busy(), "the install is queued");
    let runner = rig.run(deferred.runner());
    write.wait(&runner);
    assert!(rig.panel.borrow().is_busy(), "the install is running");
    write.release();
    runner.join();
    assert!(rig.panel.borrow().is_busy(), "the result awaits the next pass");

    rig.fx.settle();
    assert!(rig.has_installed("Hack"));
    assert!(!rig.panel.borrow().is_busy(), "the panel has shown the result");
}

#[trial]
fn an_install_cannot_be_canceled_while_writing_store_files() {
    let deferred = Arc::new(Deferred::default());
    let mut rig = setup_jobs("cancel-during-write", Arc::new(MemorySections::default()), deferred.clone());
    rig.allow();
    rig.type_into("Search", "Hack");
    let (write, hold) = rig.stop();
    rig.store.before_next_write(hold);
    rig.click("Install");
    rig.named(Role::BUTTON, "Cancel");
    let runner = rig.run(deferred.runner());
    write.wait(&runner);
    rig.fx.settle();
    let can_cancel = rig.fx.by_label("Cancel").is_some();
    let installed_before_write = rig.has_installed("Hack");
    write.release();
    runner.join();
    rig.fx.settle();
    assert!(!can_cancel, "the install has stopped accepting cancellation");
    assert!(!installed_before_write && rig.has_installed("Hack"), "the files are installed after the write resumes");
}

#[trial]
fn the_sheet_moves_focus_from_cancel_when_installation_starts_writing() {
    check_cancel_focus("cancel-focus-during-write", "Install All");
    check_cancel_focus("row-cancel-focus-during-write", "Install");
}

fn check_cancel_focus(name: &str, install: &str) {
    let deferred = Arc::new(Deferred::default());
    let mut rig = setup_jobs(name, Arc::new(MemorySections::default()), deferred.clone());
    rig.allow();
    rig.open("Hack");
    rig.click_in_sheet(install);
    let cancel = rig.sheet_button("Cancel");
    rig.fx.access(AccessActionKind::Focus, &cancel).settle();
    assert_eq!(rig.fx.tree().focused_key(), cancel.node);
    let _ = craft_ui::runtime::frame::take_output(rig.fx.ctx());

    rig.fx.access(AccessActionKind::Click, &cancel).settle();
    let sheet = rig.named(Role::DIALOG, "Font Details");
    let tree = rig.fx.tree();
    let focused = tree.focused_key();
    assert_ne!(focused, cancel.node);
    assert!(std::iter::successors(tree.parent_of_key(focused), |node| tree.parent_of_key(*node)).any(|node| node == sheet.node));
    let announcements = craft_ui::runtime::frame::take_output(rig.fx.ctx()).announcements;
    assert!(announcements.iter().any(|text| text.trim_end_matches('\u{200b}') == "Download canceled."));
    assert!(announcements.iter().all(|text| !text.starts_with("Installing")));
    assert!(!rig.can_cancel());

    let (write, hold) = rig.stop();
    rig.store.before_next_write(hold);

    rig.click_in_sheet(install);
    let cancel = rig.sheet_button("Cancel");
    rig.fx.access(AccessActionKind::Focus, &cancel).settle();
    assert_eq!(rig.fx.tree().focused_key(), cancel.node);
    let controls = rig.fx.tree().keys();
    let _ = craft_ui::runtime::frame::take_output(rig.fx.ctx());

    let runner = rig.run(deferred.runner());
    write.wait(&runner);
    rig.fx.settle();
    write.release();
    runner.join();

    let sheet = rig.named(Role::DIALOG, "Font Details");
    let tree = rig.fx.tree();
    let focused = tree.focused_key();
    assert_ne!(focused, cancel.node);
    assert!(controls.contains(&focused), "focus moves to a control that was already shown");
    assert!(std::iter::successors(tree.parent_of_key(focused), |node| tree.parent_of_key(*node)).any(|node| node == sheet.node));
    let announcements = craft_ui::runtime::frame::take_output(rig.fx.ctx()).announcements;
    assert_eq!(announcements.iter().filter(|text| text.starts_with("Installing")).count(), 1);
    if install == "Install All" {
        let status = rig
            .fx
            .texts()
            .iter()
            .find(|text| sheet.rect.contains(text.rect.center()) && text.text.starts_with("Installing"))
            .expect("the sheet shows install progress");
        assert!(announcements.iter().any(|text| text.trim_end_matches('\u{200b}') == status.text.as_str()));
    }

    rig.fx.settle();
    let announcements = craft_ui::runtime::frame::take_output(rig.fx.ctx()).announcements;
    assert!(announcements.iter().any(|text| text.trim_end_matches('\u{200b}') == "Hack is installed."));
}

#[trial]
fn an_install_cannot_be_canceled_while_copying_to_the_os_font_folder() {
    let deferred = Arc::new(Deferred::default());
    let mut rig = setup_jobs("cancel-after-install", Arc::new(MemorySections::default()), deferred.clone());
    rig.allow();
    rig.type_into("Search", "Hack");
    let (copy, hold) = rig.stop();
    rig.store.before_next_copy(hold);
    rig.click("Install");
    rig.named(Role::BUTTON, "Cancel");
    let runner = rig.run(deferred.runner());
    copy.wait(&runner);
    rig.fx.settle();
    let can_cancel = rig.fx.by_label("Cancel").is_some();
    let installing = rig.fx.texts().iter().any(|run| run.text.starts_with("Installing"));
    copy.release();
    runner.join();
    assert!(installing, "the install is still in progress during the copy");
    assert!(!can_cancel, "the install cannot be canceled during the copy");
    rig.fx.settle();
    assert!(rig.has_installed("Hack"));
}

#[trial]
fn the_focus_follows_a_pending_style_when_another_one_is_installed() {
    let deferred = Arc::new(Deferred::default());
    let root = root("cancel-focus-follows-row");
    std::fs::create_dir_all(root.join("store")).unwrap();
    let files = HashMap::from([
        ("ofl/varia/Varia-Italic.ttf".to_owned(), super::picker::named_face("Hack", "Italic", "Hack-Italic", 400, [0; 10])),
        ("ofl/varia/Varia[wght].ttf".to_owned(), epaint_default_fonts::HACK_REGULAR.to_vec()),
    ]);
    let store = Arc::new(FakeStore::new(root.join("store"), files));
    let panel = FontsPanel::new(Options::new(catalog(&root), store.clone(), Ok(variable_index("Varia"))));
    let mut rig = show(panel, store, host_with(Arc::new(MemorySections::default()), deferred.clone()));
    rig.allow();
    rig.open("Varia");
    // The italic's file, then the upright one's.
    rig.click_in_sheet("Install");
    rig.click_in_sheet("Install");

    let (italic_write, hold) = rig.stop();
    rig.store.before_next_write(hold);
    let runner = rig.run(deferred.runner());
    italic_write.wait(&runner);
    rig.fx.settle();
    let upright = "Variable 100–900";
    let before = rig.named(Role::LIST_ITEM, upright).rect;
    let cancel = rig.sheet_button("Cancel");
    rig.fx.access(AccessActionKind::Focus, &cancel).settle();
    assert_eq!(rig.fx.tree().focused_key(), cancel.node);

    let (upright_download, hold) = rig.stop();
    rig.store.fail_next_with(move || {
        hold();
        "Download failed".into()
    });
    italic_write.release();
    upright_download.wait(&runner);
    rig.fx.settle();
    let moved = rig.sheet_button("Cancel");
    assert!(rig.named(Role::LIST_ITEM, upright).rect.top() > before.top(), "the pending style moved down");
    assert_eq!(moved.node, cancel.node);
    assert_eq!(rig.fx.tree().focused_key(), cancel.node);
    let _ = craft_ui::runtime::frame::take_output(rig.fx.ctx());
    rig.key(Key::Enter);
    upright_download.release();
    runner.join();
    rig.fx.settle();
    assert_eq!(canceled_announcements(&rig.fx), 1);
    assert_eq!(rig.store.calls().last(), Some(&Call::InstallFile("Varia".into(), "ofl/varia/Varia[wght].ttf".into())));
    assert!(!rig.can_cancel() && rig.fx.by_label("Retry").is_none());
}

/// Browse and Installed cards and style rows cancel style downloads. The sheet header cancels the whole family.
#[trial]
fn the_card_and_details_sheet_cancel_the_displayed_download() {
    let deferred = Arc::new(Deferred::default());
    let root = root("cancel-details");
    std::fs::create_dir_all(root.join("store")).unwrap();
    let italic = "ofl/varia/Varia-Italic.ttf";
    let store = Arc::new(FakeStore::new(root.join("store"), HashMap::from([(italic.to_owned(), epaint_default_fonts::HACK_REGULAR.to_vec())])));
    let index_name = "Varia";
    let panel = FontsPanel::new(Options::new(catalog(&root), store.clone(), Ok(variable_index(index_name))));
    let mut rig = show(panel, store, host_with(Arc::new(MemorySections::default()), deferred.clone()));
    rig.allow();
    rig.open(index_name);
    // The italic's file, then the upright one's.
    rig.click_in_sheet("Install");
    rig.click_in_sheet("Install");
    rig.key(Key::Escape);
    assert_eq!(rig.panel.borrow().details_family(), None);
    rig.click("Cancel");
    assert!(rig.can_cancel(), "the other style is still queued after canceling on the card");

    rig.open(index_name);
    rig.click_in_sheet("Install");
    rig.click_in_sheet("Cancel");
    assert!(rig.can_cancel(), "the other style is still queued after canceling on the row");
    rig.click_in_sheet("Cancel");
    assert!(!rig.can_cancel(), "no style is queued");

    rig.click_in_sheet("Install All");
    rig.click_in_sheet("Cancel");
    assert!(!rig.can_cancel(), "the family is not queued");
    deferred.runner()();
    assert!(rig.store.calls().is_empty(), "no download started");

    rig.click_in_sheet("Install");
    deferred.runner()();
    rig.fx.settle();
    assert!(rig.has_installed("Hack"), "one style is installed");
    let calls = rig.store.calls();
    assert_eq!(calls.first(), Some(&Call::InstallFile(index_name.into(), italic.into())));
    rig.click_in_sheet("Install");
    rig.key(Key::Escape);
    rig.panel.borrow_mut().set_tab(Tab::Installed);
    rig.panel.borrow_mut().offer_apply(true);
    rig.fx.room(Vec2::new(220.0, 700.0));
    rig.fx.settle();
    rig.point_at("Hack");
    let card = rig.named(Role::LIST_ITEM, "Hack").rect;
    let apply = rig.fx.by_label("Apply").expect("the installed style can still be applied").rect;
    let cancel = rig.fx.by_label("Cancel").expect("the queued style can still be canceled").rect;
    let progress = rig.fx.texts().iter().find(|run| run.text.starts_with("Installing")).expect("the card shows progress").rect;
    let bar = rig.fx.by_role(Role::PROGRESS_INDICATOR).into_iter().find(|target| card.contains(target.rect.center())).expect("the progress bar").rect;
    assert!(card.expand(0.5).contains_rect(apply), "Apply {apply:?} fits inside the narrow card {card:?}");
    for part in [cancel, progress, bar] {
        assert!(card.expand(0.5).contains_rect(part), "the progress and Cancel fit inside the narrow card");
        assert!(!apply.shrink(0.5).intersects(part.shrink(0.5)), "Apply does not overlap progress or Cancel");
    }
    rig.click("Apply");
    assert_eq!(*rig.applied.borrow(), [("Hack".to_owned(), "Regular".to_owned())]);
    rig.click("Cancel");
    assert!(rig.fx.by_label("Cancel").is_none(), "the Installed card canceled the queued style");
    deferred.runner()();
    assert_eq!(rig.store.calls(), calls, "no second style was downloaded");

    rig.remove("Hack");
    assert!(rig.fx.texts().iter().any(|run| run.text.starts_with("Removing")), "the Installed card shows the queued removal");
    rig.panel.borrow_mut().set_tab(Tab::Catalogue);
    rig.fx.room(DIALOG_ROOM);
    rig.fx.settle();
    rig.open(index_name);
    assert!(rig.fx.texts().iter().any(|run| run.text.starts_with("Removing")), "the index sheet shows the same removal");
    deferred.runner()();
    rig.fx.settle();
    assert!(!rig.has_installed("Hack"));
}

/// A host that keeps injected installs out does not copy earlier installs to the OS folder when the panel opens.
#[trial]
fn a_host_that_refuses_injected_installs_starts_no_copy_on_opening() {
    let root = root("confined-start");
    let store_dir = root.join("store");
    let dir = store_dir.join("Ubuntu");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("Ubuntu-Regular.ttf"), super::picker::named_face("Ubuntu", "Regular", "Ubuntu-Regular", 400, [0; 10])).unwrap();
    let store = Arc::new(FakeStore::new(store_dir, HashMap::new()));
    let mut panel = FontsPanel::new(Options::new(catalog(&root), store.clone(), Ok(variable_index("Varia"))));
    panel.allow_injected_installs(false);
    let mut rig = show(panel, store, host_with(Arc::new(MemorySections::default()), Arc::new(InlineJobs)));
    rig.fx.settle();
    assert!(rig.store.calls().is_empty(), "{:?}", rig.store.calls());

    rig.panel.borrow_mut().allow_injected_installs(true);
    rig.fx.settle();
    assert_eq!(rig.store.calls(), [Call::MakeAvailable("Ubuntu".into())]);
}

#[trial]
fn startup_sharing_rechecks_the_host_policy_and_can_run_later() {
    let deferred = Arc::new(Deferred::default());
    let mut rig = setup_seeded("deferred-startup-sharing", Arc::new(MemorySections::default()), deferred.clone(), |store| {
        let dir = store.join("Hack");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Hack-Regular.ttf"), epaint_default_fonts::HACK_REGULAR).unwrap();
    });

    rig.panel.borrow_mut().allow_injected_installs(false);
    deferred.runner()();
    rig.fx.settle();
    assert!(rig.store.calls().is_empty());

    rig.store.refuse_next(vec![Conflict { postscript: None, path: PathBuf::from("/fonts/Hack.ttf") }]);
    rig.open("Hack");
    rig.click("Make available to all apps");
    deferred.runner()();
    rig.fx.settle();
    rig.key(Key::Escape);
    assert_eq!(rig.fx.by_role(Role::ALERT).len(), 1, "the refused copy is reported");

    rig.panel.borrow_mut().allow_injected_installs(true);
    rig.fx.settle();
    deferred.runner()();
    rig.fx.settle();
    assert_eq!(rig.store.calls(), [Call::MakeAvailable("Hack".into()), Call::MakeAvailable("Hack".into())]);
    assert!(rig.fx.by_role(Role::ALERT).is_empty(), "the copy that succeeds takes the report away");
}

#[trial]
fn system_font_copy_status_follows_the_store_family_without_its_index() {
    let deferred = Arc::new(Deferred::default());
    let root = root("copy-status-without-index");
    let path = "ofl/varia/Varia-Italic.ttf";
    let store = Arc::new(FakeStore::new(root.join("store"), HashMap::from([(path.to_owned(), epaint_default_fonts::HACK_REGULAR.to_vec())])));
    let panel = FontsPanel::new(Options::new(catalog(&root), store.clone(), Ok(variable_index("Varia"))));
    let mut rig = show(panel, store, host_with(Arc::new(MemorySections::default()), deferred.clone()));
    assert!(!rig.panel.borrow().is_busy(), "startup sharing is queued in the background");
    rig.allow();
    rig.store.refuse_next(vec![Conflict { postscript: Some("Hack-Regular".into()), path: PathBuf::from("/fonts/Hack-Regular.ttf") }]);
    rig.open("Varia");
    rig.click_in_sheet("Install");
    deferred.runner()();
    rig.fx.settle();
    rig.panel.borrow_mut().set_index(Err("Index unavailable".to_owned()));
    rig.panel.borrow_mut().set_tab(Tab::Installed);
    rig.fx.settle();
    rig.open("Hack");
    assert!(rig.fx.texts().iter().any(|run| run.text.contains("Hack-Regular")), "the Installed sheet reports the copy conflict");

    rig.click("Make available to all apps");
    assert!(rig.fx.by_label("Make available to all apps").is_none(), "the switch waits for its job");
    assert!(rig.panel.borrow().is_busy(), "the switch is queued");
    deferred.runner()();
    assert!(rig.panel.borrow().is_busy(), "the switch result awaits the next pass");
    rig.fx.settle();
    assert!(rig.present("Available to all apps"), "the switch updated the store family");
    assert!(!rig.panel.borrow().is_busy(), "the panel has shown the switch result");
}

/// Cancel on a card whose install waits takes it out of the queue; the installs after it still run.
#[trial]
fn canceling_a_waiting_install_leaves_the_others_queued() {
    let deferred = Arc::new(Deferred::default());
    let mut rig = setup_jobs("cancel-waiting", Arc::new(MemorySections::default()), deferred.clone());
    rig.allow();
    // Amiri's, then Hack's; the first Cancel is Amiri's.
    rig.click("Install");
    rig.click("Install");
    rig.click("Cancel");
    deferred.runner()();
    rig.fx.settle();
    assert_eq!(rig.store.calls(), [Call::Install("Hack".into()), Call::MakeAvailable("Hack".into())]);
    assert!(rig.has_installed("Hack"));
    assert_eq!(canceled_announcements(&rig.fx), 1);
}

/// Without a style left to show it, a failed removal is reported above the list.
#[trial]
fn a_failed_removal_that_leaves_no_files_is_reported_above_the_list() {
    let deferred = Arc::new(Deferred::default());
    let mut rig = setup_jobs("failed-removal-without-files", Arc::new(MemorySections::default()), deferred.clone());
    rig.allow();
    rig.type_into("Search", "Hack");
    rig.click("Install");
    deferred.runner()();
    rig.fx.settle();
    let dir = rig.store.installed_families()[0].dir.clone();
    rig.panel.borrow_mut().set_tab(Tab::Installed);
    rig.fx.settle();

    rig.remove("Hack");
    rig.store.fail_next_removal_with(move || {
        std::fs::remove_dir_all(dir).unwrap();
        "The files are in a backup folder".into()
    });
    deferred.runner()();
    rig.fx.settle();
    assert!(!rig.has_installed("Hack"));
    let report = "Hack couldn't be removed: The files are in a backup folder";
    assert!(rig.present(report));

    rig.panel.borrow_mut().set_tab(Tab::Catalogue);
    rig.fx.settle();
    rig.click("Install");
    deferred.runner()();
    rig.fx.settle();
    assert!(rig.has_installed("Hack"));
    assert!(!rig.present(report), "installing the family again retires the report");
    assert!(!rig.says("Couldn't remove"));

    rig.panel.borrow_mut().set_tab(Tab::Installed);
    rig.fx.settle();
    rig.remove("Hack");
    rig.store.fail_next_removal_with(|| "The folder is locked".into());
    deferred.runner()();
    rig.fx.settle();
    assert!(rig.says("Couldn't remove"));

    rig.fx.frame(vec![Event::WindowFocused(false)]);
    std::fs::remove_dir_all(&rig.store.installed_families()[0].dir).unwrap();
    rig.fx.frame(vec![Event::WindowFocused(true)]).settle();
    assert!(rig.present("Hack couldn't be removed: The folder is locked"));
}

/// Canceling one of two waiting installs keeps an earlier removal failure hidden until the other one ends too.
#[trial]
fn a_removal_failure_stays_hidden_while_another_style_install_waits() {
    for cancel_the_first in [true, false] {
        let root = root(if cancel_the_first { "two-installs-first-canceled" } else { "two-installs-second-canceled" });
        let extra = "Varia-Bold.ttf";
        let files = HashMap::from([
            ("ofl/varia/Varia-Italic.ttf".to_owned(), super::picker::named_face("Hack", "Italic", "Hack-Italic", 400, [0; 10])),
            ("ofl/varia/Varia[wght].ttf".to_owned(), epaint_default_fonts::HACK_REGULAR.to_vec()),
            (format!("ofl/varia/{extra}"), super::picker::named_face("Hack", "Bold", "Hack-Bold", 700, [0; 10])),
        ]);
        let store = Arc::new(FakeStore::new(root.join("store"), files));
        let deferred = Arc::new(Deferred::default());
        let index = variable_index_with_extra_style("Varia", Some(extra));
        let panel = FontsPanel::new(Options::new(catalog(&root), store.clone(), Ok(index)));
        let mut rig = show(panel, store, host_with(Arc::new(MemorySections::default()), deferred.clone()));
        rig.allow();
        rig.open("Varia");
        rig.click_in_sheet("Install");
        deferred.runner()();
        rig.fx.settle();
        rig.click_in_sheet("Remove");
        rig.store.fail_next_removal_with(|| "Removal failed".into());
        deferred.runner()();
        rig.fx.settle();
        assert!(rig.says("Couldn't remove"));

        rig.click_in_sheet("Install");
        let first = rig.sheet_button("Cancel");
        rig.click_in_sheet("Install");
        let cancels = rig.fx.by_role(Role::BUTTON).into_iter();
        let named = |target: &Target| craft_ui::testing::access::name(rig.fx.tree(), target.node).is_some_and(|found| is_button("Cancel", found));
        let mut cancels = cancels.filter(named);
        let cancel = cancels.rfind(|target| (target.node == first.node) == cancel_the_first).unwrap();
        rig.fx.click(&cancel);
        rig.fx.settle();
        assert!(!rig.says("Couldn't remove"), "the other install still waits");
        rig.click_in_sheet("Cancel");
        assert!(rig.says("Couldn't remove"));
    }
}

/// A whole-family preview appears only on the Browse card for that source.
#[trial]
fn a_same_name_preview_stays_on_its_browse_card() {
    let deferred = Arc::new(Deferred::default());
    let mut rig = two_source_jobs("preview-same-name", deferred.clone());
    rig.type_into("Search", "Hack");
    rig.only("google/fonts");
    rig.click("Install");
    deferred.runner()();
    rig.only(CRAFT_SOURCE);
    rig.choose("Hack", "Preview");
    assert!(rig.fx.by_label("Cancel").is_some(), "the Browse card can cancel the preview");

    rig.panel.borrow_mut().set_tab(Tab::Installed);
    rig.fx.settle();
    assert!(rig.offers("Hack", "Remove…"), "the installed card still offers Remove");
    assert!(rig.fx.by_label("Cancel").is_none(), "the installed card cannot cancel the other source's preview");
}

#[trial]
fn canceling_after_the_preview_download_discards_the_files() {
    let deferred = Arc::new(Deferred::default());
    let mut rig = setup_jobs("cancel-preview-after-download", Arc::new(MemorySections::default()), deferred.clone());
    rig.allow();
    rig.type_into("Search", "Hack");
    let (downloaded, hold) = rig.stop();
    rig.store.after_next_download(hold);

    rig.choose("Hack", "Preview");
    let runner = rig.run(deferred.runner());
    downloaded.wait(&runner);
    rig.click("Cancel");
    downloaded.release();
    runner.join();
    rig.fx.settle();

    assert!(rig.offers("Hack", "Preview"), "the canceled preview can be started again");
}

#[trial]
fn a_canceled_style_install_restores_a_removal_failure_until_an_install_finishes() {
    let root = root("style-install-after-failed-removal");
    let extra = "Varia-Bold.ttf";
    let regular = "ofl/varia/Varia[wght].ttf";
    let files = HashMap::from([
        ("ofl/varia/Varia-Italic.ttf".to_owned(), super::picker::named_face("Hack", "Italic", "Hack-Italic", 400, [0; 10])),
        (regular.to_owned(), epaint_default_fonts::HACK_REGULAR.to_vec()),
        (format!("ofl/varia/{extra}"), super::picker::named_face("Hack", "Bold", "Hack-Bold", 700, [0; 10])),
    ]);
    let store = Arc::new(FakeStore::new(root.join("store"), files));
    let deferred = Arc::new(Deferred::default());
    let panel = FontsPanel::new(Options::new(catalog(&root), store.clone(), Ok(variable_index("Varia"))));
    let mut rig = show(panel, store, host_with(Arc::new(MemorySections::default()), deferred.clone()));
    rig.allow();
    rig.open("Varia");
    rig.click_in_sheet("Install");
    deferred.runner()();
    rig.fx.settle();

    rig.click_in_sheet("Remove");
    rig.store.fail_next_removal_with(|| "Removal failed".into());
    deferred.runner()();
    rig.fx.settle();
    assert!(rig.says("Couldn't remove"));

    rig.click_in_sheet("Install");
    assert!(!rig.says("Couldn't remove"));
    rig.click_in_sheet("Cancel");
    assert!(rig.says("Couldn't remove"));
    assert!(!rig.present("Retry"), "the canceled download leaves no retry");

    rig.store.fail_next("Download failed");
    rig.click_in_sheet("Install");
    assert!(!rig.says("Couldn't remove"));
    deferred.runner()();
    rig.fx.settle();
    assert!(rig.says("Couldn't install"));
    assert!(rig.present("Retry"));
    assert!(!rig.says("Couldn't remove"));

    rig.click("Remove All");
    rig.store.fail_next_removal_with(|| "Removal failed".into());
    deferred.runner()();
    rig.fx.settle();
    assert!(rig.says("Couldn't remove"));

    rig.click_in_sheet("Remove");
    deferred.runner()();
    rig.fx.settle();
    assert!(rig.present("Retry"), "a failed whole-family removal leaves the failed style available to retry");

    rig.key(Key::Escape);
    let before = rig.store.calls().len();
    rig.click("Retry");
    deferred.runner()();
    rig.fx.settle();
    assert_eq!(rig.store.calls().get(before), Some(&Call::InstallFile("Varia".into(), regular.into())));
    assert!(!rig.present("Retry"));

    rig.panel.borrow_mut().set_index(Ok(variable_index_with_extra_style("Varia", Some(extra))));
    rig.fx.settle();
    rig.open("Varia");
    rig.store.fail_next_removal_with(|| "Removal failed".into());
    rig.click_in_sheet("Remove");
    rig.click_in_sheet("Install");

    let (first_write, hold) = rig.stop();
    rig.store.before_next_write(hold);
    let runner = rig.run(deferred.runner());
    first_write.wait(&runner);
    rig.fx.settle();
    assert!(rig.says("Couldn't remove"), "the removal failed after the first style was queued");

    rig.click_in_sheet("Install");
    assert!(!rig.says("Couldn't remove"), "the second style hides the failure");
    let (second_download, hold) = rig.stop();
    rig.store.fail_next_with(move || {
        hold();
        "Download interrupted".into()
    });
    first_write.release();
    second_download.wait(&runner);
    rig.fx.settle();
    rig.click_in_sheet("Cancel");
    second_download.release();
    runner.join();
    rig.fx.settle();
    assert!(!rig.says("Couldn't remove"), "canceling the second style leaves the retired failure gone");
    assert!(!rig.present("Retry"));
}

/// A retry on the Browse card survives another style's removal and a change in the family's position and capitalization.
#[trial]
fn browse_retry_finds_the_style_in_the_refreshed_index() {
    let root = root("browse-retry");
    let regular = "ofl/varia/Varia[wght].ttf";
    let files = HashMap::from([
        ("ofl/varia/Varia-Italic.ttf".to_owned(), super::picker::named_face("Hack", "Italic", "Hack-Italic", 400, [0; 10])),
        (regular.to_owned(), epaint_default_fonts::HACK_REGULAR.to_vec()),
    ]);
    let store = Arc::new(FakeStore::new(root.join("store"), files));
    let base = variable_index("Väria");
    let refreshed = two_source_index(variable_index("väria"));
    assert_ne!(base.families()[0].family.to_lowercase(), refreshed.families()[0].family.to_lowercase());
    let panel = FontsPanel::new(Options::new(catalog(&root), store.clone(), Ok(base)));
    let mut rig = show(panel, store, host_with(Arc::new(MemorySections::default()), Arc::new(InlineJobs)));
    rig.allow();
    rig.open("Väria");
    rig.click_in_sheet("Install");
    assert!(rig.has_installed("Hack"));
    rig.store.fail_next("Download failed");
    rig.click_in_sheet("Install");
    assert_eq!(rig.store.calls().last(), Some(&Call::InstallFile("Väria".into(), regular.into())));

    rig.key(Key::Escape);
    rig.panel.borrow_mut().set_tab(Tab::Installed);
    rig.fx.settle();
    assert!(rig.offers("Hack", "Remove…"), "the installed style can still be removed");
    assert!(!rig.present("Retry"));
    rig.choose("Hack", "Show Details");
    assert_eq!(rig.panel.borrow().details_family().as_deref(), Some("Väria"), "the sheet of the family the style came from");
    rig.click_in_sheet("Remove");
    rig.key(Key::Escape);
    rig.panel.borrow_mut().set_tab(Tab::Catalogue);
    rig.fx.settle();
    rig.type_into("Search", "Väria");
    assert!(rig.present("Retry"), "removing the installed style leaves the failed style available to retry");
    rig.panel.borrow_mut().set_index(Ok(refreshed));
    rig.fx.settle();
    let before = rig.store.calls().len();
    rig.click("Retry");
    assert_eq!(rig.store.calls().get(before), Some(&Call::InstallFile("väria".into(), regular.into())));
    assert!(!rig.present("Retry"), "the retry succeeded");
}

/// A queued replacement cannot be canceled, and its outgoing family cannot be removed again.
#[trial]
fn a_replacing_install_cannot_be_canceled() {
    let deferred = Arc::new(Deferred::default());
    let mut rig = two_source_jobs("cancel-replace", deferred.clone());
    rig.type_into("Search", "Hack");
    rig.only("google/fonts");
    rig.click("Install");
    assert!(rig.fx.by_label("Cancel").is_some(), "a plain install offers Cancel");
    deferred.runner()();
    rig.panel.borrow_mut().offer_apply(true);
    rig.fx.settle();
    rig.point_at("Hack");
    assert!(rig.fx.by_label("Apply").is_some(), "the installed family can be applied");

    rig.only(CRAFT_SOURCE);
    rig.click("Install");
    rig.click("Replace");
    assert!(rig.fx.by_label("Install").is_none(), "the replacement waits");
    assert!(rig.fx.by_label("Cancel").is_none());
    rig.only("google/fonts");
    rig.point_at("Hack");
    assert!(rig.fx.by_label("Apply").is_none(), "the family about to be removed can't be applied");
    rig.panel.borrow_mut().set_tab(Tab::Installed);
    rig.fx.settle();
    assert!(!rig.offers("Hack", "Remove…"), "the replacement already removes the installed family");
    rig.open("Hack");
    assert!(!rig.present("Remove All"));
    assert!(!rig.present("Remove Regular"));
    deferred.runner()();
    rig.fx.settle();
    assert_eq!(rig.store.calls().iter().filter(|call| matches!(call, Call::Remove(_))).count(), 1);
}

/// A host that offers Apply gets the face of the installed family or style whose Apply was pressed. Without the offer
/// there is no Apply, nor is there one on a family that isn't installed.
#[trial]
fn apply_reports_the_installed_face_to_the_host() {
    let mut rig = setup("apply");
    rig.allow();
    rig.type_into("Search", "Hack");
    rig.click("Install");
    rig.point_at("Hack");
    assert!(rig.fx.by_label("Apply").is_none(), "the host did not offer it");

    rig.panel.borrow_mut().offer_apply(true);
    rig.fx.settle();
    rig.click("Apply");
    let hack = ("Hack".to_owned(), "Regular".to_owned());
    assert_eq!(*rig.applied.borrow(), std::slice::from_ref(&hack));
    assert_eq!(rig.panel.borrow().details_family(), None, "a press on Apply opens no details");

    rig.open("Hack");
    rig.click_in_sheet("Apply");
    assert_eq!(*rig.applied.borrow(), [hack.clone(), hack]);
    rig.key(Key::Escape);

    rig.panel.borrow_mut().set_show_filter(ShowFilter::NotInstalled);
    rig.fx.settle();
    assert!(rig.fx.by_label("Apply").is_none());
}

/// A background removal can move the focused Apply button up the Installed list.
#[trial]
fn installed_apply_keeps_focus_when_the_previous_family_is_removed() {
    let deferred = Arc::new(Deferred::default());
    let mut rig = setup_jobs("installed-apply-focus", Arc::new(MemorySections::default()), deferred.clone());
    rig.allow();
    rig.type_into("Search", "Hack");
    rig.click("Install");
    deferred.runner()();
    {
        let mut panel = rig.panel.borrow_mut();
        panel.set_tab(Tab::Installed);
        panel.offer_apply(true);
    }
    rig.fx.settle();
    rig.remove("Hack");

    rig.select("Ubuntu");
    let before = rig.named(Role::LIST_ITEM, "Ubuntu").rect;
    let apply = rig.named(Role::BUTTON, "Apply");
    assert!(before.contains(apply.rect.center()));
    rig.fx.access(AccessActionKind::Focus, &apply).settle();
    assert_eq!(rig.fx.tree().focused_key(), apply.node);

    deferred.runner()();
    rig.fx.settle();
    assert!(!rig.has_installed("Hack"));
    assert!(rig.named(Role::LIST_ITEM, "Ubuntu").rect.top() < before.top());
    let moved = rig.named(Role::BUTTON, "Apply");
    assert_eq!(rig.fx.tree().focused_key(), moved.node);
    rig.key(Key::Enter);
    assert_eq!(rig.applied.borrow().len(), 1);
    assert_eq!(rig.applied.borrow()[0].0, "Ubuntu");
}

/// A font whose removal is queued can't be applied, on its card or in its sheet: its file is about to go.
#[trial]
fn a_font_being_removed_cannot_be_applied() {
    for (remove, fails) in [("Remove", false), ("Remove All", false), ("Remove", true)] {
        let deferred = Arc::new(Deferred::default());
        let mut rig = setup_jobs("apply-removed", Arc::new(MemorySections::default()), deferred.clone());
        rig.allow();
        rig.panel.borrow_mut().offer_apply(true);
        rig.type_into("Search", "Hack");
        rig.click("Install");
        deferred.runner()();
        rig.fx.settle();
        rig.open("Hack");
        assert!(rig.fx.by_label("Apply").is_some());

        rig.click_in_sheet(remove);
        assert!(rig.fx.by_label("Apply").is_none(), "after {remove}");
        rig.named(Role::PROGRESS_INDICATOR, "Removing…");
        if fails {
            let path = rig.store.installed_families()[0].dir.join("Hack-Regular.ttf");
            rig.store.fail_next_removal_with(move || {
                std::fs::remove_file(path).unwrap();
                "Removal failed".into()
            });
        }
        deferred.runner()();
        rig.fx.settle();
        assert!(rig.fx.by_label("Apply").is_none(), "after {remove} (failed: {fails})");
        assert!(!rig.has_installed("Hack"), "after {remove}");
    }
}

#[trial]
fn a_grouped_card_removal_tracks_only_the_target_store_folder() {
    let root = root("apply-during-grouped-removal");
    let italic = "ofl/varia/Varia-Italic.ttf";
    let files = HashMap::from([
        (italic.to_owned(), super::picker::named_face("Hack", "Italic", "Hack-Italic", 400, [0; 10])),
        (CRAFT_HACK.to_owned(), epaint_default_fonts::HACK_REGULAR.to_vec()),
    ]);
    let store = Arc::new(FakeStore::new(root.join("store"), files));
    let index = two_source_index(variable_index("Varia"));
    let first = index.families().iter().find(|family| family.family == "Varia").unwrap();
    let second = index.families().iter().find(|family| family.family == "Hack").unwrap();
    store.allow_downloads(true).unwrap();
    store.set_craft_apps_only(true).unwrap();
    store.install_file(&index, first, italic, &mut |_| {}).unwrap();
    store.install(&index, second, &mut |_| {}).unwrap();
    let deferred = Arc::new(Deferred::default());
    let mut panel = FontsPanel::new(Options::new(catalog(&root), store.clone(), Ok(index)));
    panel.set_tab(Tab::Installed);
    panel.offer_apply(true);
    let mut rig = show(panel, store, host_with(Arc::new(MemorySections::default()), deferred.clone()));
    assert_eq!(rig.panel.borrow().installed().iter().find(|family| family.name == "Hack").unwrap().faces.len(), 2);
    rig.remove("Hack");

    rig.panel.borrow_mut().set_tab(Tab::Catalogue);
    rig.only(CRAFT_SOURCE);
    rig.point_at("Hack");
    assert!(rig.present("Apply"), "the face in the other store folder can still be applied");
    rig.store.fail_next_removal_with(|| "Removal failed".into());
    deferred.runner()();
    rig.fx.settle();
    assert!(rig.present("Apply"));
    assert!(!rig.says("Couldn't remove"));
    rig.only("google/fonts");
    assert!(rig.says("Couldn't remove"), "the removal failure belongs to the target folder");
}

#[trial]
fn removing_a_font_without_a_store_file_shows_a_notice() {
    use craft_font_manager::Source;
    use craft_font_manager::craft_font_catalog::Limits;

    let root = root("remove-without-file");
    let catalog = catalog(&root);
    catalog.add_bytes(epaint_default_fonts::HACK_REGULAR.to_vec(), Source::Store, &Limits::default()).unwrap();
    let store = Arc::new(FakeStore::new(root.join("store"), HashMap::new()));
    let mut panel = FontsPanel::new(Options::new(catalog, store.clone(), Err("No index".into())));
    panel.set_tab(Tab::Installed);
    let mut rig = show(panel, store, host_with(Arc::new(MemorySections::default()), Arc::new(InlineJobs)));
    rig.open("Hack");
    rig.click_in_sheet("Remove All");
    assert!(rig.present("There are no font files to remove."));
    assert!(rig.has_installed("Hack"));
    assert!(rig.store.calls().is_empty());
}

#[trial]
fn removal_suppresses_apply_in_the_same_pass() {
    for (name, in_sheet, remove) in
        [("apply-and-remove-all", true, "Remove All"), ("apply-and-remove-style", true, "Remove"), ("apply-and-remove-pane", false, "Remove All")]
    {
        let deferred = Arc::new(Deferred::default());
        let mut rig = setup_jobs(name, Arc::new(MemorySections::default()), deferred.clone());
        rig.allow();
        rig.panel.borrow_mut().offer_apply(true);
        rig.type_into("Search", "Hack");
        rig.click("Install");
        deferred.runner()();
        rig.fx.settle();
        if in_sheet {
            rig.open("Hack");
        } else {
            // The card's Apply, with Remove All in the pane beside it.
            rig.fx.room(PANE_ROOM);
            rig.panel.borrow_mut().set_tab(Tab::Installed);
            rig.fx.settle();
            rig.select("Hack");
        }

        let apply = if in_sheet { rig.sheet_button("Apply") } else { rig.fx.by_label("Apply").unwrap() };
        let remove = rig.sheet_button(remove);
        rig.fx.frame(vec![access_request_on(AccessActionKind::Click, &apply), access_request_on(AccessActionKind::Click, &remove)]);
        assert!(rig.applied.borrow().is_empty(), "{name}: the host did not receive the face being removed");
        deferred.runner()();
        rig.fx.settle();
        assert!(!rig.has_installed("Hack"), "{name}: the removal ran");
    }
}

#[trial]
fn a_style_installed_before_its_queued_family_removal_cannot_be_applied() {
    late_style_cannot_be_applied("apply-new-style-before-removal", false, true);
}

#[trial]
fn a_style_installed_before_a_family_removal_without_a_target_cannot_be_applied() {
    late_style_cannot_be_applied("apply-new-style-before-removal-without-target", false, false);
}

#[trial]
fn a_style_installed_before_its_queued_replacement_cannot_be_applied() {
    late_style_cannot_be_applied("apply-new-style-before-replacement", true, true);
}

fn late_style_cannot_be_applied(name: &str, replace: bool, resolve_target: bool) {
    let deferred = Arc::new(Deferred::default());
    let root = root(name);
    let catalog = catalog(&root);
    let upright = "Varia[wght].ttf";
    let files = HashMap::from([
        ("ofl/varia/Varia-Italic.ttf".to_owned(), super::picker::named_face("Hack", "Italic", "Hack-Italic", 400, [0; 10])),
        ("ofl/varia/Varia[wght].ttf".to_owned(), epaint_default_fonts::HACK_REGULAR.to_vec()),
        (CRAFT_HACK.to_owned(), epaint_default_fonts::HACK_REGULAR.to_vec()),
    ]);
    let store = FakeStore::new(root.join("store"), files);
    let store = Arc::new(if resolve_target { store } else { store.without_removal_target() });
    // Without a recorded folder, the panel matches the installed faces by family name.
    let index_name = if resolve_target { "Varia" } else { "Hack" };
    let base = variable_index(index_name);
    let index = if replace { two_source_index(base) } else { base };
    let panel = FontsPanel::new(Options::new(Arc::clone(&catalog), store.clone(), Ok(index)));
    let mut rig = show(panel, store, host_with(Arc::new(MemorySections::default()), deferred.clone()));
    rig.allow();
    rig.panel.borrow_mut().offer_apply(true);
    rig.only("google/fonts");
    rig.open(index_name);
    rig.click_in_sheet("Install");
    deferred.runner()();
    rig.fx.settle();
    assert!(rig.fx.by_label("Apply").is_some(), "the first installed style has Apply");
    let dir = root.join("store").join(index_name);
    let path = dir.join(upright);
    assert!(!path.exists(), "the second file has yet to be installed");

    let pending_install = if replace {
        rig.click_in_sheet("Install");
        rig.key(Key::Escape);
        rig.only(CRAFT_SOURCE);
        rig.click("Install");
        assert!(rig.present("Hack can't be installed"), "the indexed family still has a style waiting to install");
        rig.click("OK");
        rig.only("google/fonts");
        rig.click("Cancel");
        rig.only(CRAFT_SOURCE);
        rig.click("Install");
        rig.click("Replace");
        rig.only("google/fonts");
        rig.open(index_name);
        std::fs::write(&path, epaint_default_fonts::HACK_REGULAR).unwrap();
        None
    } else {
        rig.click_in_sheet("Install");
        rig.click_in_sheet("Remove All");
        let (copy, hold) = rig.stop();
        rig.store.before_next_copy(hold);
        let runner = rig.run(deferred.runner());
        copy.wait(&runner);
        Some((copy, runner))
    };
    if !resolve_target {
        std::fs::remove_file(dir.join("Varia-Italic.ttf")).unwrap();
        rig.key(Key::Escape);
        rig.panel.borrow_mut().set_tab(Tab::Installed);
    }
    catalog.rescan();
    rig.fx.settle();
    let new_face = rig.panel.borrow().installed().iter().flat_map(|family| &family.faces).any(|face| face.path.as_ref() == Some(&path));
    if !resolve_target {
        rig.point_at("Hack");
    }
    let apply_offered = rig.fx.by_label("Apply").is_some();
    let remove_offered = !resolve_target && rig.offers("Hack", "Remove…");
    if let Some((copy, runner)) = pending_install {
        copy.release();
        runner.join();
    } else {
        deferred.runner()();
    }
    rig.fx.settle();

    assert!(new_face, "the panel sees the new file while removal is still queued");
    assert!(!apply_offered, "the new file belongs to the family being removed");
    assert!(!remove_offered, "the Installed card hides Remove while the whole family is being removed");
    assert!(!path.exists() && !dir.exists(), "the whole-family removal deleted the folder");
    assert_eq!(rig.has_installed("Hack"), replace, "only a replacement leaves the family installed");
}

/// The buttons of a style stay on its one line in a narrow panel, all of them inside the row.
#[trial]
fn a_narrow_style_row_keeps_its_buttons_on_its_line() {
    let mut rig = setup("narrow-style");
    rig.allow();
    rig.panel.borrow_mut().offer_apply(true);
    rig.type_into("Search", "Hack");
    rig.click("Install");
    rig.open("Hack");
    let in_row = |rig: &Rig, name: &str| {
        let row = rig.named(Role::LIST_ITEM, "Regular").rect;
        let button = rig.fx.by_role(Role::BUTTON).into_iter().rfind(|b| craft_ui::testing::access::name(rig.fx.tree(), b.node) == Some(name));
        let button = button.unwrap_or_else(|| panic!("no button `{name}` in the row")).rect;
        assert!(row.expand(0.5).contains_rect(button), "{name} is inside the row");
        button
    };
    for width in [DIALOG_ROOM.x, 260.0] {
        rig.fx.window(Vec2::new(width, 700.0));
        rig.fx.settle();
        let (apply, remove) = (in_row(&rig, "Apply"), in_row(&rig, "Remove Regular"));
        assert!(apply.y_range().contains(remove.center().y), "{width}: one line: {apply:?}, {remove:?}");
        assert!(!apply.shrink(0.5).intersects(remove.shrink(0.5)), "{width}: the buttons don't overlap");
    }
}

/// The samples draw the text the host has selected, with its line breaks as spaces and cut to its first 200
/// characters, and the user's own text comes back without one.
#[trial]
fn the_hosts_selected_text_is_the_sample() {
    let mut rig = setup("selected-text");
    let select = |rig: &mut Rig, text: Option<&str>| {
        rig.panel.borrow_mut().set_selected_text(text);
        rig.fx.settle();
    };
    rig.type_into("Sample Text", "Own words");
    select(&mut rig, Some("  Two\n lines "));
    assert!(rig.present("Two lines"));
    assert!(rig.fx.by_label("Selected text").is_some() && rig.fx.by_label("Sample Text").is_none());

    select(&mut rig, Some(&"é".repeat(300)));
    assert!(rig.present(&"é".repeat(200)));

    let beyond_scan_limit = format!("{}Selected words", " ".repeat(4_096));
    for none in [Some(" \n "), Some(beyond_scan_limit.as_str()), None] {
        select(&mut rig, none);
        assert!(rig.present("Own words"), "{none:?} shows the user's text");
        assert!(rig.fx.by_label("Selected text").is_none());
    }
    assert_eq!(rig.panel.borrow().settings().sample, "Own words");
}

/// The note about downloads asks for more width than the list's column has, and the filters stay beside the list.
#[trial]
fn the_filters_stay_beside_the_list_under_the_downloads_note() {
    let mut rig = setup("filters-beside");
    rig.fx.room(DIALOG_ROOM).settle();
    assert!(rig.present("Downloads are off"));
    let filter = rig.named(Role::CHECK_BOX, "Keep fonts in Craft apps only").rect;
    let list = rig.named(Role::LIST, "Families").rect;
    assert!(filter.right() <= list.left() && list.top() < filter.bottom(), "the filters at {filter:?}, the list at {list:?}");
}

/// A panel in a dock column has its filters in a popover over the list, and its cards' buttons stay inside it.
#[trial]
fn a_narrow_panel_has_its_filters_in_a_popover() {
    let filter = "Keep fonts in Craft apps only";
    let mut rig = setup("narrow");
    rig.allow();
    rig.panel.borrow_mut().offer_apply(true);
    rig.type_into("Search", "Ha");
    rig.click("Install");
    assert!(!rig.cards().is_empty() && rig.present(filter), "a wide panel shows both");
    assert!(rig.fx.by_label("Filters").is_none_or(|filters| rig.fx.by_role(Role::BUTTON).iter().all(|button| button.node != filters.node)));

    let width = 260.0;
    rig.fx.room(Vec2::new(width, 900.0));
    rig.fx.settle();
    assert!(!rig.cards().is_empty() && !rig.present(filter));
    rig.click("Filters");
    assert!(!rig.cards().is_empty() && rig.present(filter), "the list stays under the popover");
    rig.key(Key::Escape);
    // The popover fades out.
    rig.fx.advance(1.0).settle();
    assert!(!rig.present(filter));

    rig.panel.borrow_mut().set_tab(Tab::Installed);
    rig.fx.settle();
    rig.point_at("Hack");
    for name in ["Apply", "More options for Hack"] {
        let button = rig.named(Role::BUTTON, name).rect;
        assert!(button.left() >= 0.0 && button.right() <= width, "{name} is cut off at {button:?}");
    }
}

/// The filters popover says how many families are left and clears its filters; the Filters button says how many are on
/// while it is closed.
#[trial]
fn the_filters_popover_counts_and_clears_the_filters() {
    let mut rig = setup("filters-popover");
    rig.fx.room(COLUMN_ROOM).settle();
    let description = |rig: &Rig| {
        let filters = rig.named(Role::BUTTON, "Filters");
        rig.fx.tree().description_of(filters.node).map(str::to_owned)
    };
    assert_eq!(description(&rig), None);
    rig.click("Filters");
    assert!(rig.present("4 families"));
    rig.click("Hide installed fonts");
    assert_eq!(rig.panel.borrow().show_filter(), ShowFilter::NotInstalled);
    assert!(rig.present("3 families"));
    rig.key(Key::Escape);
    assert!(rig.present("3 of 4 families"), "the line over the list");
    assert_eq!(description(&rig).as_deref(), Some("Filters: 1 on"));

    rig.click("Filters");
    rig.click_in_sheet("Clear Filters");
    assert_eq!(rig.panel.borrow().show_filter(), ShowFilter::All);
    assert_eq!(rig.panel.borrow().results().len(), 4);
}

/// A dock column shows smaller samples than a wide panel, until the user picks a size; the size and the text are in the
/// Sample Text popover.
#[trial]
fn the_sample_popover_sets_the_text_and_the_size() {
    let mut rig = setup("sample-popover");
    let drawn = |rig: &Rig, text: &str| {
        let card = rig.named(Role::LIST_ITEM, "Ubuntu").rect;
        let texts = rig.fx.texts();
        let sample = texts.iter().find(|painted| painted.text == text && card.contains(painted.rect.center()));
        sample.unwrap_or_else(|| panic!("no sample `{text}`: {:?}", rig.shown_texts())).rect.height()
    };
    rig.panel.borrow_mut().set_tab(Tab::Installed);
    rig.type_into("Sample Text", "Ab");
    let wide = drawn(&rig, "Ab");
    rig.fx.room(COLUMN_ROOM).settle();
    let column = drawn(&rig, "Ab");
    assert!(column < wide, "{column} in a column, {wide} in a wide panel");

    rig.click("Sample Text");
    rig.type_into("Text", "c");
    assert!(rig.panel.borrow().settings().sample.contains('c'));
    let size = rig.named(Role::SLIDER, "Size");
    rig.fx.access(AccessActionKind::Increment, &size).settle();
    let settings = rig.panel.borrow().settings().clone();
    assert!(!settings.auto_size, "a picked size stays, whatever the width");
    rig.click("Numerals");
    assert!(rig.panel.borrow().settings().sample.is_empty());
    rig.key(Key::Escape);
    assert!(rig.says("0123456789"), "{:?}", rig.shown_texts());
}

/// The question about the first download shows under the list: the list stays, the keyboard goes to Allow Downloads, and
/// no other install starts until it is answered. Not Now and Escape download nothing and go back to the button that asked.
#[trial]
fn the_first_download_is_asked_about_under_the_list() {
    let mut rig = setup("consent-card");
    for not_now in ["Not Now", "Escape"] {
        rig.type_into("Search", "Hack");
        let install = rig.named(Role::BUTTON, "Install");
        rig.fx.access(AccessActionKind::Focus, &install).settle();
        rig.key(Key::Enter);
        let allow = rig.answer("Allow Downloads");
        assert!(rig.fx.by_role(Role::DIALOG).is_empty(), "nothing covers the list");
        assert!(allow.rect.top() > rig.named(Role::LIST_ITEM, "Hack").rect.bottom(), "the question is under the list");
        assert_eq!(rig.fx.tree().focused_key(), allow.node);
        let install = rig.named(Role::BUTTON, "Install");
        assert!(rig.fx.tree().is_disabled_key(install.node), "Install waits for the answer");

        if not_now == "Escape" {
            rig.key(Key::Escape);
        } else {
            rig.click(not_now);
        }
        assert!(!rig.present("Allow font downloads?"));
        assert!(rig.store.calls().is_empty() && !rig.panel.borrow().downloads_allowed());
        let install = rig.named(Role::BUTTON, "Install");
        assert_eq!(rig.fx.tree().focused_key(), install.node, "after {not_now}");
        rig.panel.borrow_mut().set_tab(Tab::Catalogue);
        rig.clear("Search");
    }

    rig.type_into("Search", "Hack");
    rig.click("Install");
    rig.key(Key::Enter);
    assert!(rig.panel.borrow().downloads_allowed(), "Enter allows downloads");
    assert_eq!(rig.store.calls().first(), Some(&Call::Install("Hack".into())), "and starts the one that asked");
}

/// An install asked for in a prompt or in a card's menu gives the keyboard back to the list, as the button that asked
/// is gone.
#[trial]
fn not_now_goes_back_to_the_list_when_the_asking_button_is_gone() {
    let mut rig = two_source_rig("consent-back");
    rig.type_into("Search", "Hack");
    rig.only("google/fonts");
    rig.click("Install");
    rig.panel.borrow_mut().set_downloads_allowed(false).unwrap();
    rig.only(CRAFT_SOURCE);
    let in_list = |rig: &Rig| {
        let focused = rig.fx.tree().focused_key();
        rig.fx.by_role(Role::LIST).into_iter().chain(rig.fx.by_role(Role::LIST_ITEM)).any(|target| target.node == focused)
    };
    rig.click("Install");
    rig.click("Replace");
    rig.answer("Allow Downloads");
    rig.key(Key::Escape);
    assert!(!rig.present("Allow font downloads?") && in_list(&rig), "after the prompt");

    rig.clear("Search");
    rig.panel.borrow_mut().set_source(None);
    rig.fx.settle();
    rig.choose("Noto Sans JP", "Preview");
    rig.answer("Allow Downloads");
    rig.key(Key::Escape);
    assert!(!rig.present("Allow font downloads?") && in_list(&rig), "after the menu");
}

/// Escape in a prompt over the panel closes the prompt, and the question about downloads still waits for its answer. A
/// click on the text of the panel takes the keyboard off the answer, and Escape is the panel's still.
#[trial]
fn escape_in_a_prompt_leaves_the_question_about_downloads() {
    let mut rig = setup("consent-under-prompt");
    rig.allow();
    rig.type_into("Search", "Hack");
    rig.click("Install");
    rig.clear("Search");
    rig.panel.borrow_mut().set_downloads_allowed(false).unwrap();
    rig.fx.settle();
    rig.choose("Noto Sans JP", "Preview");
    rig.answer("Allow Downloads");

    rig.choose("Hack", "Remove…");
    assert!(rig.present("Remove Hack?"));
    rig.key(Key::Escape);
    rig.fx.advance(1.0).settle();
    assert!(!rig.present("Remove Hack?") && rig.has_installed("Hack"));
    let answer = rig.answer("Allow Downloads");

    let question = rig.fx.texts().iter().find(|run| run.text == "Allow font downloads?").unwrap().rect.center();
    rig.fx.click_at(question).settle();
    assert_ne!(rig.fx.tree().focused_key(), answer.node);
    rig.key(Key::Escape);
    assert!(!rig.present("Allow font downloads?") && !rig.panel.borrow().downloads_allowed());
}

/// Another app allows downloads and installs a family of the same name while the question about downloads waits. The
/// install that asked now asks about that family, and does not leave two families of one name.
#[trial]
fn a_waiting_install_asks_about_a_family_installed_meanwhile() {
    let mut rig = two_source_rig("consent-clash");
    rig.panel.borrow_mut().set_downloads_allowed(false).unwrap();
    rig.type_into("Search", "Hack");
    rig.only(CRAFT_SOURCE);
    rig.click("Install");
    rig.answer("Allow Downloads");
    let before = rig.installed_of("google/fonts");

    rig.fx.frame(vec![Event::WindowFocused(false)]);
    let index = two_source_index(index());
    let other = index.families().iter().find(|family| family.source == "google/fonts" && family.family == "Hack").unwrap();
    rig.store.allow_downloads(true).unwrap();
    rig.store.install(&index, other, &mut |_| {}).unwrap();
    rig.fx.frame(vec![Event::WindowFocused(true)]).settle();
    assert!(!rig.present("Allow font downloads?"));
    assert_eq!((rig.installed_of("google/fonts"), rig.installed_of(CRAFT_SOURCE)), (before + 1, 0));
    rig.click("Replace");
    assert_eq!((rig.installed_of("google/fonts"), rig.installed_of(CRAFT_SOURCE)), (before, 1));
}

/// Replace was picked for one family, and another app installs a third source's family of the name while the question
/// about downloads waits: the replacement asks again, then leaves one family of the name.
#[trial]
fn a_waiting_replacement_asks_again_about_another_family() {
    let mut rig = two_source_rig("consent-third");
    rig.type_into("Search", "Hack");
    rig.only("google/fonts");
    rig.click("Install");
    rig.panel.borrow_mut().set_downloads_allowed(false).unwrap();
    rig.only(CRAFT_SOURCE);
    rig.click("Install");
    rig.click("Replace");
    rig.answer("Allow Downloads");

    let third = Index::from_json(
        format!(
            r#"{{"schema":1,"version":"1.3","source":"team/fonts","commit":"45e3d5269e4a17d823f6d84470bc084dc5ae46f6","languages":[],"scripts":[],
            "source_info":{{"id":"team/fonts","name":"Team Fonts","curated":true,"file_urls":["https://fonts.example/{{path}}"]}},
            "families":[{{"family":"Hack","categories":["MONOSPACE"],"languages":[],"scripts":[],"license":"OFL","files":[
            {{"path":"{CRAFT_HACK}","size":{},"sha256":"{}","style":"normal","weight":400,"axes":[],"postscript":[]}}]}}]}}"#,
            epaint_default_fonts::HACK_REGULAR.len(),
            "0b".repeat(32)
        )
        .as_bytes(),
    )
    .unwrap();
    rig.fx.frame(vec![Event::WindowFocused(false)]);
    rig.store.allow_downloads(true).unwrap();
    rig.store.install(&third, &third.families()[0], &mut |_| {}).unwrap();
    rig.fx.frame(vec![Event::WindowFocused(true)]).settle();
    let sources = |rig: &Rig| {
        let hacks = rig.store.installed_families().into_iter().filter(|family| family.family == "Hack");
        hacks.map(|family| family.source).collect::<BTreeSet<_>>()
    };
    assert_eq!(sources(&rig), BTreeSet::from(["google/fonts".to_owned(), "team/fonts".to_owned()]));
    rig.click("Replace");
    assert_eq!(sources(&rig), BTreeSet::from([CRAFT_SOURCE.to_owned()]));
}

/// While the question about downloads waits, every other Install does too, on the cards and in the details pane.
/// Allowing downloads with the panel's own switch answers it: the download that asked runs.
#[trial]
fn allowing_downloads_elsewhere_runs_the_download_that_asked() {
    let mut rig = setup("consent-elsewhere");
    rig.fx.room(PANE_ROOM).settle();
    rig.allow();
    rig.store.fail_next("Download failed");
    rig.select("Noto Sans JP");
    rig.click_in_sheet("Install All");
    rig.panel.borrow_mut().set_downloads_allowed(false).unwrap();
    rig.fx.settle();
    rig.select("Amiri");
    let before = rig.store.calls().len();
    let hack = rig.on_card("Hack");
    let install = |rig: &Rig| {
        let card = rig.named(Role::LIST_ITEM, "Hack").rect;
        let named = |b: &Target| craft_ui::testing::access::name(rig.fx.tree(), b.node) == Some("Install") && card.contains(b.rect.center());
        rig.fx.by_role(Role::BUTTON).into_iter().find(named).expect("Hack's card has Install")
    };
    rig.fx.frame(vec![moved(hack)]).settle();
    let pressed = install(&rig);
    rig.fx.click(&pressed);
    rig.fx.settle();
    rig.answer("Allow Downloads");
    let disabled = |rig: &Rig, target: &Target| rig.fx.tree().is_disabled_key(target.node);
    for target in [install(&rig), rig.sheet_button("Install All"), rig.sheet_button("Install"), rig.named(Role::BUTTON, "Retry")] {
        assert!(disabled(&rig, &target), "{target:?}");
    }

    rig.click("Allow font downloads");
    assert!(!rig.present("Allow font downloads?"));
    assert_eq!(rig.store.calls().get(before), Some(&Call::Install("Hack".into())));
    assert!(rig.has_installed("Hack"));
}

/// Remove… in a card's menu asks first, and Cancel keeps the family.
#[trial]
fn a_cards_remove_asks_first() {
    let mut rig = setup("remove-asks");
    rig.allow();
    rig.type_into("Search", "Hack");
    rig.click("Install");
    let before = rig.store.calls().len();
    rig.choose("Hack", "Remove…");
    assert!(rig.present("Remove Hack?"));
    rig.click_in_sheet("Cancel");
    assert!(!rig.present("Remove Hack?"));
    assert!(rig.has_installed("Hack") && rig.store.calls().len() == before);
    rig.remove("Hack");
    assert!(!rig.has_installed("Hack"));
}

/// A damaged font list says so in the list's place. Show Installed goes to the installed fonts, and Try Again reads the
/// list on this computer again.
#[trial]
fn a_damaged_font_list_can_be_read_again() {
    let root = root("damaged-list");
    let store = Arc::new(FakeStore::new(root.join("store"), HashMap::new()).with_index(index()));
    let panel = FontsPanel::new(Options::new(catalog(&root), store.clone(), Err("bad checksum".into())));
    let mut rig = show(panel, store, host_with(Arc::new(MemorySections::default()), Arc::new(InlineJobs)));
    assert!(rig.present("Can't open the font list") && rig.cards().iter().all(|name| !name.starts_with("Hack")));
    rig.click_notice_action("Show Installed");
    assert_eq!(rig.panel.borrow().tab(), Tab::Installed);

    rig.panel.borrow_mut().set_tab(Tab::Catalogue);
    rig.fx.settle();
    rig.click_notice_action("Try Again");
    assert!(!rig.present("Can't open the font list"));
    assert_eq!(rig.panel.borrow().results().len(), 4);
    rig.named(Role::LIST_ITEM, "Hack");
}

/// A search with no match names what was typed, and offers to clear it; with filters on, to clear them too.
#[trial]
fn a_search_without_a_match_offers_the_way_back() {
    let mut rig = setup("no-match");
    rig.type_into("Search", "Zzyzx");
    assert!(rig.present("No fonts match “Zzyzx”"));
    let clear_filters =
        |rig: &Rig| rig.fx.by_role(Role::BUTTON).iter().any(|b| craft_ui::testing::access::name(rig.fx.tree(), b.node) == Some("Clear Filters"));
    assert!(!clear_filters(&rig), "no filter is on");
    rig.click("Clear Search");
    assert_eq!(rig.panel.borrow().results().len(), 4);

    rig.panel.borrow_mut().set_source(Some("notofonts"));
    rig.fx.settle();
    assert!(rig.present("Filters are narrowing the list. Clear them to search every font."));
    rig.click_in_sheet("Clear Filters");
    assert_eq!(rig.panel.borrow().results().len(), 4);
}

/// Without a connection, one line says so, the cards show no empty samples, and Install waits. Try Again asks for the
/// samples again.
#[trial]
fn an_offline_panel_lists_the_fonts_without_samples() {
    let service = Arc::new(FakeService::default());
    let unreachable = SourceProblem {
        source: "google/fonts".into(),
        name: "Google Fonts".into(),
        error: "no route to host".into(),
        kind: ProblemKind::Unreachable,
    };
    let mut rig = service_rig("offline", &service, latin_index().with_problems([unreachable]));
    rig.allow();
    rig.set_previews(true);
    rig.load();
    let with_sample = rig.named(Role::LIST_ITEM, "Family 01").rect.height();
    assert!(!rig.present("You're offline"));

    service.failing.store(true, Ordering::SeqCst);
    service.pauses.store(true, Ordering::SeqCst);
    rig.sample("สวัสดี");
    assert!(rig.present("You're offline") && rig.present("Samples load when you reconnect."));
    assert!(!rig.present("Font previews are unavailable"));
    assert!(rig.named(Role::LIST_ITEM, "Family 01").rect.height() < with_sample, "a card without its sample is lower");
    let install = rig.named(Role::BUTTON, "Install");
    assert!(rig.fx.tree().is_disabled_key(install.node));

    service.failing.store(false, Ordering::SeqCst);
    service.urls();
    rig.click_notice_action("Try Again");
    rig.load();
    assert!(!service.urls().is_empty(), "the samples are asked for again at once");
    assert!(!rig.present("You're offline") && !rig.present("Font previews are unavailable"));
}

/// A download that goes through ends the offline state: every Install works again without Try Again.
#[trial]
fn a_finished_download_ends_the_offline_state() {
    let service = Arc::new(FakeService::default());
    service.failing.store(true, Ordering::SeqCst);
    let unreachable = SourceProblem {
        source: "google/fonts".into(),
        name: "Google Fonts".into(),
        error: "no route to host".into(),
        kind: ProblemKind::Unreachable,
    };
    let root = root("offline-ends");
    std::fs::create_dir_all(root.join("store")).unwrap();
    let files = HashMap::from([(HACK.to_owned(), epaint_default_fonts::HACK_REGULAR.to_vec())]);
    let store = Arc::new(FakeStore::new(root.join("store"), files));
    let previews = service.previews(&store).with_cache(None);
    let panel = FontsPanel::new(Options::new(catalog(&root), store.clone(), Ok(index().with_problems([unreachable])))).with_previews(previews);
    let host = host_with(Arc::new(MemorySections::default()), Arc::new(InlineJobs));
    let mut rig = show_reporting(panel, store, host, service.reports.clone());
    rig.allow();
    rig.set_previews(true);
    rig.load();
    assert!(rig.present("You're offline"));

    service.failing.store(false, Ordering::SeqCst);
    rig.open("Hack");
    rig.click_in_sheet("Install All");
    rig.key(Key::Escape);
    assert!(rig.has_installed("Hack") && !rig.present("You're offline"));
}

/// A preview server that doesn't answer hides no problem with the font sources: one notice tells both, and its Try
/// Again asks for the samples too.
#[trial]
fn a_source_problem_shows_beside_an_unreachable_preview_server() {
    let broken =
        SourceProblem { source: "https://fonts.example".into(), name: "Team Fonts".into(), error: "bad index".into(), kind: ProblemKind::Source };
    let unreachable = SourceProblem {
        source: "google/fonts".into(),
        name: "Google Fonts".into(),
        error: "no route to host".into(),
        kind: ProblemKind::Unreachable,
    };
    for (name, problems) in [("two-problems", vec![broken.clone()]), ("three-problems", vec![unreachable, broken])] {
        let service = Arc::new(FakeService::default());
        // An install found the service down: its requests are paused before the first sample.
        service.pauses.store(true, Ordering::SeqCst);
        service.paused.store(true, Ordering::SeqCst);
        let mut rig = service_rig(name, &service, latin_index().with_problems(problems));
        rig.set_previews(true);
        rig.load();
        let says = |rig: &Rig, text: &str| rig.fx.texts().iter().any(|painted| painted.text.contains(text));
        assert!(says(&rig, craft_font_store::SERVICE_PAUSED), "{name}");
        service.failing.store(true, Ordering::SeqCst);
        rig.sample("ไทย");
        assert!(says(&rig, "HTTP 500") && !says(&rig, craft_font_store::SERVICE_PAUSED), "{name}: the reason is known now");
        assert!(rig.fx.texts().iter().any(|painted| painted.text.contains("bad index")), "{name}");
        assert!(rig.fx.texts().iter().any(|painted| painted.text.contains(SERVICE)), "{name}");
        assert_eq!(rig.present("You're offline"), name == "three-problems", "{name}");

        // The requests are paused now: the notice, a live region, keeps the reason it gave.
        let before = service.urls().len();
        service.failing.store(false, Ordering::SeqCst);
        rig.sample("สวัสดี");
        assert!(before > 0 && !service.urls().is_empty(), "{name}: more samples were asked for");
        assert!(says(&rig, "HTTP 500"), "{name}");

        rig.click_notice_action("Try Again");
        rig.load();
        assert!(!service.urls().is_empty(), "{name}: the samples are asked for again at once");
    }
}

/// Try Again stops the requests from before it and asks for their subsets again: a request that waits for a connection
/// that is gone doesn't bring the notice back.
#[trial]
fn try_again_replaces_the_requests_still_running() {
    let service = Arc::new(FakeService::default());
    service.failing.store(true, Ordering::SeqCst);
    let mut rig = service_rig("retry-running", &service, latin_index());
    rig.set_previews(true);
    rig.load();
    assert!(rig.present("Font previews are unavailable"));

    service.failing.store(false, Ordering::SeqCst);
    service.held.store(true, Ordering::SeqCst);
    let started = service.started();
    rig.type_into("Sample Text", "สวัสดี");
    rig.fx.advance(1.0);
    loop {
        let seen = rig.reports.count();
        rig.fx.frame(Vec::new());
        if service.started() > started {
            break;
        }
        assert!(rig.panel.borrow().loading_previews(), "the service was asked");
        rig.reports.wait_past(seen);
    }
    rig.click_notice_action("Try Again");
    service.held.store(false, Ordering::SeqCst);
    rig.load();
    let cancelled = std::mem::take(&mut *service.cancelled.lock().unwrap_or_else(PoisonError::into_inner));
    let answered = service.urls();
    // The notice took a row's place, so not every card is still on screen.
    assert!(cancelled.iter().any(|url| answered.contains(url)), "{cancelled:?} {answered:?}");
    assert!(!rig.present("Font previews are unavailable"));
}

/// Two families of one name tell where each is from. A card of an installed family says that it is installed, also
/// while its menu button stands in place of the mark.
#[trial]
fn cards_tell_families_of_one_name_apart_and_installed_ones() {
    let mut rig = two_source_rig("namesakes");
    rig.type_into("Search", "Hack");
    let cards = rig.cards();
    assert!(cards.iter().any(|name| name.starts_with("Hack, Google Fonts")), "{cards:?}");
    assert!(cards.iter().any(|name| name.starts_with("Hack, Craft Fonts")), "{cards:?}");

    rig.only("google/fonts");
    rig.click("Install");
    for in_use in [false, true] {
        if in_use {
            rig.point_at("Hack");
        }
        let card = rig.named(Role::LIST_ITEM, "Hack");
        assert_eq!(rig.fx.tree().description_of(card.node), Some("Installed"), "in use: {in_use}");
    }
}

/// A host with the two settings in a menu of its own takes them out of the filters and changes them with the panel's
/// commands, which only the user can run.
#[trial]
fn a_host_can_have_the_settings_in_its_menu() {
    let mut rig = setup("settings-in-menu");
    assert!(rig.present("Allow font downloads") && rig.present("Keep fonts in Craft apps only"));
    rig.panel.borrow_mut().settings_in_menu(true);
    rig.fx.settle();
    assert!(!rig.present("Allow font downloads") && !rig.present("Keep fonts in Craft apps only"));

    for command in [FontsCommand::AllowDownloads, FontsCommand::CraftAppsOnly] {
        fire(rig.fx.ctx(), command, FireSource::Automation);
        rig.fx.settle();
        assert!(!rig.panel.borrow().downloads_allowed() && !rig.store.craft_apps_only());
        assert!(rig.present(ONLY_THE_USER));
    }
    assert!(fire(rig.fx.ctx(), FontsCommand::AllowDownloads, FireSource::Menu));
    rig.fx.settle();
    assert!(rig.panel.borrow().downloads_allowed());
    assert!(fire(rig.fx.ctx(), FontsCommand::CraftAppsOnly, FireSource::Menu));
    rig.fx.settle();
    assert!(rig.store.craft_apps_only());
    assert!(fire(rig.fx.ctx(), FontsCommand::AllowDownloads, FireSource::Menu));
    rig.fx.settle();
    assert!(!rig.panel.borrow().downloads_allowed(), "the command turns the setting off again");
}

/// A host that is still reading the font index shows the panel's place, with what it waits for: the tabs and the search
/// field stand where they do once the fonts are there, read as they do then, and take no input.
#[trial]
fn the_panel_shows_that_its_fonts_load() {
    for room in [COLUMN_ROOM, DIALOG_ROOM, PANE_ROOM] {
        let mut loading = Fixture::new(FontsPanelView::show_loading);
        loading.room(room).settle();
        assert!(loading.texts().iter().any(|painted| painted.text == "Loading fonts…"));
        let mut rig = setup("loading");
        rig.fx.room(room).settle();
        let tab = |fx: &Fixture| fx.by_role(Role::TAB).first().expect("the tabs show").rect;
        let (while_loading, loaded) = (tab(&loading), tab(&rig.fx));
        assert_eq!((while_loading.min, while_loading.bottom()), (loaded.min, loaded.bottom()), "{room:?}");
        let field = loading.by_role(Role::TEXT_INPUT).into_iter().next().expect("the search field shows");
        let search = rig.named(Role::TEXT_INPUT, "Search").rect;
        assert!((field.rect.min - search.min).length() <= 1.0 && (field.rect.max - search.max).length() <= 1.0, "{:?}, {search:?}", field.rect);
        for control in [Role::TAB, Role::TEXT_INPUT, Role::COMBO_BOX, Role::CHECK_BOX].into_iter().flat_map(|role| loading.by_role(role)) {
            let nodes = &loading.tree().update().nodes;
            let node = &nodes.iter().find(|(id, _)| id.0 == control.node.raw()).expect("the control reports its node").1;
            assert!(!node.is_disabled(), "{:?} is not dimmed in {room:?}", node.label());
            assert!(node.role() != egui::accesskit::Role::TextInput || node.is_read_only(), "{:?} takes no text in {room:?}", node.label());
        }
    }
}

/// The rects painted in `shapes`.
fn painted_rects(shapes: &[egui::Shape]) -> Vec<Rect> {
    let rects = shapes.iter().flat_map(|shape| match shape {
        egui::Shape::Rect(rect) => vec![rect.rect],
        egui::Shape::Vec(inner) => painted_rects(inner),
        _ => Vec::new(),
    });
    rects.collect()
}

/// The list's placeholders stand as far apart as the cards that take their place, in a column and beside the filters, and
/// the filters are there while the fonts load.
#[trial]
fn the_placeholders_are_as_high_as_the_cards() {
    for room in [COLUMN_ROOM, PANE_ROOM] {
        let mut loading = Fixture::new(FontsPanelView::show_loading);
        loading.room(room).settle();
        // An installed family's card shows its sample.
        let mut rig = setup("placeholders");
        rig.allow();
        rig.type_into("Search", "Hack");
        rig.click("Install");
        rig.fx.room(room).settle();
        let card = rig.named(Role::LIST_ITEM, "Hack").rect;
        let blocks = painted_rects(&loading.frame_shapes());
        let above = |a: &Rect, b: &Rect| (a.x_range(), a.height()) == (b.x_range(), b.height()) && a.top() < b.top();
        // The names of two placeholders after each other are as wide as each other, as are their captions.
        let step = |block: &Rect| blocks.iter().filter(|other| above(block, other)).map(|other| other.top() - block.top()).min_by(f32::total_cmp);
        let list = |block: &&Rect| block.left() > card.left() && block.top() >= card.top();
        let steps: Vec<f32> = blocks.iter().filter(list).filter_map(step).collect();
        assert!(!steps.is_empty() && steps.iter().all(|step| (step - card.height()).abs() <= 1.0), "{steps:?} for {card:?} in {room:?}");

        let filters = |fx: &Fixture| fx.by_role(Role::COMBO_BOX).iter().map(|field| field.rect).collect::<Vec<_>>();
        assert_eq!(filters(&loading), filters(&rig.fx), "{room:?}");
    }
}

/// A low panel shows only the placeholders it has room for.
#[trial]
fn the_placeholders_stay_inside_a_low_panel() {
    let room = Vec2::new(COLUMN_ROOM.x, 400.0);
    let mut loading = Fixture::new(FontsPanelView::show_loading);
    loading.room(room).settle();
    let bottom = painted_rects(&loading.frame_shapes()).iter().map(|block| block.bottom()).fold(0.0, f32::max);
    assert!(bottom <= room.y + 1.0, "{bottom} in {room:?}");
}

/// In a column the tabs, the search field and the cards' text start on one line, and the toolbar fills its row: its last
/// button ends as far from the panel's edge as the search field starts.
#[trial]
fn the_tabs_and_the_toolbar_keep_the_panels_padding() {
    let mut rig = setup("toolbar-column");
    rig.fx.room(COLUMN_ROOM).settle();
    let search = rig.named(Role::TEXT_INPUT, "Search").rect;
    let last = rig.named(Role::BUTTON, "Sample Text").rect;
    let label = |text: &str| rig.fx.texts().iter().find(|painted| painted.text == text).expect("the text shows").rect;
    let same = |a: f32, b: f32| (a - b).abs() <= 1.0;
    assert!(search.left() > 0.0 && same(label("Browse").left(), search.left()), "{:?} over {search:?}", label("Browse"));
    assert!(same(label("Hack").left(), search.left()), "{:?} under {search:?}", label("Hack"));
    assert!(same(COLUMN_ROOM.x - last.right(), search.left()), "{search:?} to {last:?}");
}

/// In a wide panel the search field has more room than the sample's, and that more than the size slider after them. The
/// preset of the sample is in the filter pane.
#[trial]
fn a_wide_toolbar_gives_its_room_to_the_fields() {
    let mut rig = setup("toolbar-wide");
    // The first room with the details pane, and a usual one.
    for room in [Vec2::new(860.0, 720.0), PANE_ROOM] {
        rig.fx.room(room).settle();
        let [search, sample] = ["Search", "Sample Text"].map(|name| rig.named(Role::TEXT_INPUT, name).rect);
        let slider = rig.named(Role::SLIDER, "Size").rect;
        assert!(search.right() < sample.left() && sample.right() < slider.left(), "{search:?} {sample:?} {slider:?}");
        assert!(search.width() > sample.width() && sample.width() > slider.width(), "{search:?} {sample:?} {slider:?}");
    }

    let preset = rig.named(Role::COMBO_BOX, "Sample");
    assert!(preset.rect.right() < rig.named(Role::TEXT_INPUT, "Search").rect.left(), "in the filter pane");
    rig.fx.click(&preset);
    rig.fx.advance(1.0).settle();
    rig.click("Numerals");
    assert!(rig.says("0123456789"), "{:?}", rig.shown_texts());
}

/// The empty fields of a wide toolbar show their hints whole on both tabs. In a column the installed search field has the
/// row nearly to itself and names its list.
#[trial]
fn the_toolbars_hints_are_whole() {
    let mut rig = setup("toolbar-hints");
    for room in [Vec2::new(860.0, 720.0), Vec2::new(900.0, 720.0), COLUMN_ROOM] {
        rig.fx.room(room);
        let wide = room != COLUMN_ROOM;
        for tab in [Tab::Catalogue, Tab::Installed] {
            rig.panel.borrow_mut().set_tab(tab);
            rig.fx.settle();
            let search = if !wide && tab == Tab::Installed { "Search installed fonts" } else { "Search fonts" };
            let hints = [("Search", Some(search)), ("Sample Text", wide.then_some("Sample Text"))];
            for (field, hint) in hints.into_iter().filter_map(|(field, hint)| Some((field, hint?))) {
                let rect = rig.named(Role::TEXT_INPUT, field).rect;
                let shown: Vec<_> = rig.fx.texts().iter().filter(|painted| rect.contains(painted.rect.center())).collect();
                assert!(shown.iter().any(|run| run.text == hint && !run.elided), "{field} on {tab:?} in {room:?}: {shown:?}");
            }
        }
    }
}

/// A popover of the toolbar ends where the toolbar's row ends, whichever button opened it, stands clear of the row's
/// fields, and stays inside a panel narrower than itself.
#[trial]
fn the_toolbars_popovers_stay_inside_the_panel() {
    let mut rig = setup("popover-place");
    for width in [COLUMN_ROOM.x, 220.0] {
        rig.fx.room(Vec2::new(width, 700.0)).settle();
        let (search, end) = (rig.named(Role::TEXT_INPUT, "Search").rect, rig.named(Role::BUTTON, "Sample Text").rect.right());
        let start = search.left();
        for opener in ["Filters", "Sample Text"] {
            rig.click(opener);
            let popover = rig.named(Role::DIALOG, opener).rect;
            assert!(popover.top() - search.bottom() >= 2.0, "{opener} at {width}: {popover:?} under {search:?}");
            assert!((popover.right() - end).abs() <= 1.0, "{opener} at {width}: {popover:?} ends at {end}");
            assert!(popover.left() >= start - 1.0, "{opener} at {width}: {popover:?} starts after {start}");
            rig.key(Key::Escape);
            // The popover fades out.
            rig.fx.advance(1.0).settle();
        }
    }
}

/// In a narrow dock column the size slider stands beside its label in the sample popover.
#[trial]
fn the_sample_popover_keeps_the_size_on_one_line() {
    let mut rig = setup("popover-size");
    rig.fx.room(Vec2::new(260.0, 700.0)).settle();
    rig.click("Sample Text");
    let label = rig.fx.texts().iter().find(|run| run.text.starts_with("Size")).expect("the label shows").rect;
    let slider = rig.named(Role::SLIDER, "Size").rect;
    assert!(slider.left() >= label.right() && slider.y_range().contains(label.center().y), "{label:?} {slider:?}");
}

/// The sample presets take a second line where one is too short for them, with their names whole.
#[trial]
fn the_sample_presets_keep_their_names_whole() {
    let mut rig = setup("popover-presets");
    let mut presets = |width: f32| {
        rig.fx.room(Vec2::new(width, 700.0)).settle();
        rig.click("Sample Text");
        let rects = ["Sentence", "Alphabet", "Numerals"].map(|name| rig.named(Role::BUTTON, name).rect);
        rig.key(Key::Escape);
        // The popover fades out.
        rig.fx.advance(1.0).settle();
        rects
    };
    let (wide, narrow) = (presets(COLUMN_ROOM.x), presets(200.0));
    assert!(wide.iter().all(|rect| rect.top() == wide[0].top()), "{wide:?}");
    assert!(narrow[2].top() >= narrow[0].bottom(), "{narrow:?}");
    assert!(wide.iter().zip(&narrow).all(|(wide, narrow)| (wide.width() - narrow.width()).abs() <= 1.0), "{wide:?} {narrow:?}");
}

/// The labels of the filters end in one column, and their fields start in one.
#[trial]
fn the_filters_fields_line_up() {
    let mut rig = setup("filter-columns");
    rig.fx.room(COLUMN_ROOM).settle();
    rig.click("Filters");
    let starts = ["Category", "Script", "Language"].map(|name| rig.named(Role::COMBO_BOX, name).rect.left());
    assert!(starts.iter().all(|start| (start - starts[0]).abs() <= 1.0), "{starts:?}");
}

/// The message in the place of an empty list stands in the middle of the list's room, and alone offers to clear the
/// filters.
#[trial]
fn the_message_of_an_empty_list_stands_in_its_middle() {
    let mut rig = setup("empty-middle");
    rig.fx.room(COLUMN_ROOM).settle();
    rig.type_into("Search", "Zzyzx");
    rig.panel.borrow_mut().set_show_filter(ShowFilter::NotInstalled);
    rig.fx.settle();
    let middle = |rig: &Rig, over: &str, title: &str, button: &str| {
        let line = |text: &str| rig.fx.texts().iter().find(|painted| painted.text == text).expect("the text shows").rect;
        let (over, title, button) = (line(over), line(title), rig.named(Role::BUTTON, button).rect);
        let (above, below) = (title.top() - over.bottom(), COLUMN_ROOM.y - button.bottom());
        // The notice's icon is above its title.
        assert!(above > 0.0 && (above - below).abs() < COLUMN_ROOM.y / 6.0, "{above} above and {below} below");
    };
    middle(&rig, "0 of 4 families", "No fonts match “Zzyzx”", "Clear Filters");
    let clears = rig.fx.by_role(Role::BUTTON).into_iter().chain(rig.fx.by_role(Role::LINK));
    assert_eq!(clears.filter(|target| craft_ui::testing::access::name(rig.fx.tree(), target.node) == Some("Clear Filters")).count(), 1);

    rig.panel.borrow_mut().set_index(Err("bad checksum".into()));
    rig.fx.settle();
    middle(&rig, "Browse", "Can't open the font list", "Try Again");
}

/// Under a failed install the card has room for the reason alone; what failed is in its description. Beside the list the
/// card leaves Retry to the details.
#[trial]
fn a_card_shows_why_its_install_failed() {
    let mut rig = setup("failed-reason");
    rig.allow();
    rig.fx.room(PANE_ROOM).settle();
    rig.store.fail_next("The download stopped");
    let install = |rig: &Rig| {
        let card = rig.named(Role::LIST_ITEM, "Hack").rect;
        let mut buttons = rig.fx.by_role(Role::BUTTON).into_iter();
        buttons.find(|b| craft_ui::testing::access::name(rig.fx.tree(), b.node) == Some("Install") && card.contains(b.rect.center()))
    };
    let pressed = install(&rig).expect("the card's Install");
    rig.fx.click(&pressed);
    rig.fx.settle();
    let card = |rig: &Rig| rig.named(Role::LIST_ITEM, "Hack").rect;
    let in_card = |rig: &Rig, text: &str| rig.fx.texts().iter().any(|painted| painted.text == text && card(rig).contains(painted.rect.center()));
    assert!(in_card(&rig, "The download stopped"), "{:?}", rig.shown_texts());
    assert!(rig.says("Couldn't install: The download stopped"));
    let retries = |rig: &Rig| {
        rig.fx
            .by_role(Role::BUTTON)
            .into_iter()
            .any(|b| craft_ui::testing::access::name(rig.fx.tree(), b.node) == Some("Retry") && card(rig).contains(b.rect.center()))
    };
    assert!(retries(&rig), "an unselected card offers Retry");

    rig.select("Hack");
    assert!(in_card(&rig, "The download stopped") && !retries(&rig) && install(&rig).is_none());
    assert!(rig.present("Retry"), "the details offer it");
}

/// In high contrast an outline round the selected card, and round the picked category beside the list, shows the
/// selection as well as its fill.
#[trial]
fn high_contrast_outlines_the_selected_card() {
    fn outlines(shapes: &[egui::Shape], card: egui::Rect) -> usize {
        let of = |shape: &egui::Shape| match shape {
            egui::Shape::Vec(inner) => outlines(inner, card),
            egui::Shape::Rect(rect) => {
                let round = card.expand(1.0).contains_rect(rect.rect) && rect.rect.expand(3.0).contains_rect(card);
                usize::from(rect.stroke.width > 0.0 && rect.stroke.color.a() > 0 && round)
            }
            _ => 0,
        };
        shapes.iter().map(of).sum()
    }
    let mut rig = setup("high-contrast");
    for mode in [Mode::Dark, Mode::Light] {
        for (contrast, outlined) in [(Contrast::Standard, false), (Contrast::High, true)] {
            rig.fx.theme(mode, contrast).settle();
            rig.fx.advance(1.0);
            rig.select("Hack");
            let shapes = rig.fx.frame_shapes();
            let [selected, other] = ["Hack", "Amiri"].map(|name| outlines(&shapes, rig.named(Role::LIST_ITEM, name).rect));
            assert_eq!((selected > 0, other), (outlined, 0), "{mode:?} {contrast:?}");
        }
        rig.fx.room(PANE_ROOM).settle();
        let shapes = rig.fx.frame_shapes();
        let row = |text: &str| {
            let name = rig.fx.texts().iter().find(|painted| painted.text == text).expect("the category shows").rect;
            let rows = rig.fx.by_role(Role::LIST_ITEM).into_iter();
            rows.map(|row| row.rect).find(|row| row.contains(name.center())).expect("the category's row")
        };
        let [picked, other] = ["All categories", "Serif"].map(|name| outlines(&shapes, row(name)));
        assert!(picked > 0 && other == 0, "{mode:?}: {picked}, {other}");
        rig.fx.room(DIALOG_ROOM).settle();
    }
}

/// The question about a download is as wide as the list above it.
#[trial]
fn the_question_about_downloads_fills_the_list() {
    let mut rig = setup("consent-width");
    rig.type_into("Search", "Hack");
    rig.click("Install");
    let card = rig.named(Role::LIST_ITEM, "Hack").rect;
    let title = rig.fx.texts().iter().find(|painted| painted.text == "Allow font downloads?").expect("the question shows").rect;
    let button = rig.answer("Allow Downloads").rect;
    let (before, after) = (title.left() - card.left(), card.right() - button.right());
    assert!(after > 0.0 && after <= before, "{before} before the title and {after} after the button");
}

/// The details' dialog keeps one width however wide the window is, and fits a narrow one.
#[trial]
fn the_details_dialog_keeps_its_width_in_a_wide_window() {
    let mut rig = setup("dialog-width");
    rig.fx.room(DIALOG_ROOM).settle();
    rig.open("Hack");
    let mut width = |window: f32| {
        rig.fx.window(Vec2::new(window, 720.0));
        rig.fx.settle();
        rig.fx.by_role(Role::DIALOG).first().expect("the dialog shows").rect.width()
    };
    let (narrow, usual, wide) = (width(280.0), width(600.0), width(DIALOG_ROOM.x));
    assert!(narrow < 280.0 && narrow < usual, "{narrow} in a narrow window, {usual} in a usual one");
    assert!((wide - usual).abs() <= 1.0, "{wide} in a wide window, {usual} in a usual one");
    drop(rig);
    // With a sample of one letter the dialog is as wide.
    let mut rig = setup("dialog-width-letter");
    rig.fx.room(PANE_ROOM).settle();
    rig.type_into("Sample Text", "i");
    rig.fx.room(DIALOG_ROOM).settle();
    rig.open("Ubuntu");
    let letter = rig.fx.by_role(Role::DIALOG).first().expect("the dialog shows").rect.width();
    assert!((letter - usual).abs() <= 1.0, "{letter} for a letter, {usual} for a sentence");
}

/// Beside the list with nothing selected, the details' pane says in its middle what it is for; without a font list there
/// is nothing to select, and the filters take no input.
#[trial]
fn the_details_pane_without_a_font_says_what_it_is_for() {
    const HINT: &str = "Select a font to see its styles.";
    let mut rig = setup("details-empty");
    rig.fx.room(PANE_ROOM).settle();
    let hint = rig.fx.texts().iter().find(|run| run.text == HINT).expect("the hint shows").rect;
    let list = rig.named(Role::LIST_ITEM, "Hack").rect;
    let middle = Pos2::new((list.right() + PANE_ROOM.x) / 2.0, PANE_ROOM.y / 2.0);
    assert!((hint.center() - middle).length() <= 4.0, "{hint:?} about {middle:?}");
    assert!(!rig.fx.tree().is_disabled_key(rig.named(Role::COMBO_BOX, "Script").node));

    let root = root("details-damaged");
    let store = Arc::new(FakeStore::new(root.join("store"), HashMap::new()));
    let panel = FontsPanel::new(Options::new(catalog(&root), store.clone(), Err("bad checksum".into())));
    let mut rig = show(panel, store, host_with(Arc::new(MemorySections::default()), Arc::new(InlineJobs)));
    rig.fx.room(PANE_ROOM).settle();
    assert!(!rig.says(HINT) && rig.fx.tree().is_disabled_key(rig.named(Role::COMBO_BOX, "Script").node));
}

/// The number of styles under the dialog's Install All ends where the button does.
#[trial]
fn the_details_dialog_ends_its_summary_under_the_button() {
    let mut rig = setup("dialog-summary");
    rig.fx.room(DIALOG_ROOM).settle();
    rig.open("Hack");
    let button = rig.named(Role::BUTTON, "Install All").rect;
    let under = |rect: Rect| rect.top() >= button.bottom() && rect.right() > button.left();
    let summary = rig.fx.texts().iter().find(|run| under(run.rect) && run.text.contains(" style")).expect("the summary shows").rect;
    let beside = |b: &&Target| b.rect.y_range().contains(button.center().y);
    let end = rig.fx.by_role(Role::BUTTON).iter().filter(beside).map(|b| b.rect.right()).fold(0.0, f32::max);
    assert!((summary.right() - end).abs() <= 1.0, "{summary:?} ends at {end}");
}

/// Beside the list only the style in use offers Apply; the dialog offers it on each.
#[trial]
fn the_pane_offers_apply_on_the_style_in_use() {
    let mut rig = setup("apply-in-pane");
    rig.allow();
    rig.panel.borrow_mut().offer_apply(true);
    rig.type_into("Search", "Hack");
    rig.click("Install");
    rig.fx.room(PANE_ROOM).settle();
    rig.select("Hack");
    let row = |rig: &Rig| rig.named(Role::LIST_ITEM, "Regular").rect;
    let applies = |rig: &Rig| {
        let mut buttons = rig.fx.by_role(Role::BUTTON).into_iter();
        buttons.any(|b| craft_ui::testing::access::name(rig.fx.tree(), b.node) == Some("Apply") && row(rig).contains(b.rect.center()))
    };
    rig.fx.frame(vec![moved(Pos2::ZERO)]).settle();
    assert!(!applies(&rig));
    let at = row(&rig).center();
    rig.fx.frame(vec![moved(at)]).settle();
    assert!(applies(&rig), "the row under the pointer");

    rig.fx.room(DIALOG_ROOM).settle();
    rig.open("Hack");
    rig.fx.frame(vec![moved(Pos2::ZERO)]).settle();
    assert!(applies(&rig), "the dialog has room for it");
}

/// The toolbar of a very narrow panel keeps the search field and its buttons inside it.
#[trial]
fn the_filters_button_stays_inside_a_narrow_panel_and_can_be_pressed() {
    let mut rig = setup("filters-narrow");
    let search = |rig: &Rig| rig.named(Role::TEXT_INPUT, "Search").rect;
    let toggle = |rig: &Rig| rig.named(Role::BUTTON, "Filters");

    rig.fx.room(Vec2::new(540.0, 700.0));
    rig.fx.settle();
    let field = search(&rig);
    let button = toggle(&rig).rect;
    assert!(field.y_range().contains(button.center().y));
    assert!(field.width() > button.width());

    let width = 135.0;
    rig.fx.room(Vec2::new(width, 900.0));
    rig.fx.settle();
    let button = toggle(&rig);
    assert!(button.rect.left() >= search(&rig).right() && search(&rig).width() > 0.0);
    assert!(button.rect.right() <= width);
    rig.fx.click(&button);
    rig.fx.settle();
    assert!(rig.present("Keep fonts in Craft apps only"));
}

/// A card is as high in a narrow column as in a wider one: its button stays beside the name, inside the card, and the
/// name gives way.
#[trial]
fn a_narrow_card_keeps_its_button_beside_the_name() {
    let mut rig = setup("narrow-card");
    rig.type_into("Search", "Noto Sans JP");
    rig.fx.room(COLUMN_ROOM).settle();
    rig.point_at("Noto Sans JP");
    let height = rig.named(Role::LIST_ITEM, "Noto Sans JP").rect.height();
    rig.fx.room(Vec2::new(220.0, 700.0)).settle();
    rig.point_at("Noto Sans JP");
    let card = rig.named(Role::LIST_ITEM, "Noto Sans JP").rect;
    let button = rig.named(Role::BUTTON, "Install").rect;
    assert_eq!(card.height(), height);
    assert!(card.contains_rect(button), "{button:?} in {card:?}");
}

/// The Install button, the row and the name of Hack's one style in the details, in a scope with `change`.
fn style_row(name: &str, change: fn(&mut Overrides)) -> [Rect; 3] {
    let root = root(name);
    let store = root.join("store");
    std::fs::create_dir_all(&store).unwrap();
    let store = Arc::new(FakeStore::new(store, HashMap::from([(HACK.to_owned(), epaint_default_fonts::HACK_REGULAR.to_vec())])));
    let panel = FontsPanel::new(Options::new(catalog(&root), store.clone(), Ok(index())));
    let mut rig = show_in(panel, store, host_with(Arc::new(MemorySections::default()), Arc::new(InlineJobs)), change);
    rig.open("Hack");
    let button = rig.named(Role::BUTTON, "Install Regular").rect;
    let rows = rig.fx.by_role(Role::LIST_ITEM).into_iter().map(|row| row.rect);
    let row = rows.filter(|row| row.contains(button.center())).min_by(|a, b| a.area().total_cmp(&b.area())).expect("the style's row");
    let texts = rig.fx.texts();
    let name = texts.iter().find(|painted| painted.text == "Regular" && row.contains(painted.rect.center())).expect("the style's name").rect;
    [button, row, name]
}

static BIG_BUTTONS: Adjust<IconButtonStyle> = Adjust::new("test.big-buttons", |style, _| style.metrics.min_size = Vec2::splat(60.0));

/// A style's row in the details is as high as the button an app made larger, which lies in the row whole.
#[trial]
fn a_styles_row_holds_a_larger_button() {
    let [button, row, _] = style_row("big-buttons", |scope| _ = scope.adjust(&BIG_BUTTONS));
    assert!(button.height() > 59.0 && row.expand(0.5).contains_rect(button), "{button:?} in {row:?}");
}

static LARGE_WORDS: Adjust<ButtonStyle> = Adjust::new("test.large-words", |style, _| style.text.scale = 2.5);

/// A style's row in the details is as high as a button whose text an app made larger.
#[trial]
fn a_styles_row_holds_a_button_with_a_larger_text() {
    let [button, row, _] = style_row("large-words", |scope| _ = scope.adjust(&LARGE_WORDS));
    assert!(button.height() > 39.0 && row.expand(0.5).contains_rect(button), "{button:?} in {row:?}");
}

static LARGE_NAME: Adjust<FontStyleRowStyle> = Adjust::new("test.large-name", |style, _| {
    style.name.role = TypeRole::Display;
    (style.height, style.pad) = (10.0, 0.0);
});

/// The name of a style in a larger type lies in the row whole.
#[trial]
fn a_styles_row_holds_a_larger_name() {
    let [_, _, name] = style_row("own-name", |_| {});
    let [_, row, large] = style_row("large-name", |scope| _ = scope.adjust(&LARGE_NAME));
    assert!(large.height() > name.height(), "{large:?} against {name:?}");
    let within = row.y_range().expand(0.5);
    assert!(within.contains(large.top()) && within.contains(large.bottom()), "{large:?} in {row:?}");
}

static WIDE_SIDES: Adjust<ConsentAnswersStyle> = Adjust::new("test.wide-sides", |style, _| {
    (style.metrics.padding.start, style.metrics.padding.end) = (20.0, 20.0);
});

/// The answers to the question about downloads lie in the room their card gives them, side by side or one over the other,
/// also with a padding an app made wider.
#[trial]
fn the_answers_lie_in_their_room_with_a_wider_padding() {
    let root = root("wide-answers");
    let store = root.join("store");
    std::fs::create_dir_all(&store).unwrap();
    let store = Arc::new(FakeStore::new(store, HashMap::from([(HACK.to_owned(), epaint_default_fonts::HACK_REGULAR.to_vec())])));
    let panel = FontsPanel::new(Options::new(catalog(&root), store.clone(), Ok(index())));
    let host = host_with(Arc::new(MemorySections::default()), Arc::new(InlineJobs));
    let mut rig = show_in(panel, store, host, |scope| _ = scope.adjust(&WIDE_SIDES));
    rig.type_into("Search", "Hack");
    rig.click("Install");
    let mut lines = BTreeSet::new();
    for width in (240..=440).step_by(20) {
        rig.fx.room(Vec2::new(width as f32, DIALOG_ROOM.y)).settle();
        let room = rig.named(Role::GROUP, "Allow font downloads?").rect.expand(0.5);
        let [not_now, allow] = ["Not Now", "Allow Downloads"].map(|name| rig.answer(name).rect);
        assert!(room.contains_rect(not_now) && room.contains_rect(allow), "{width}: {not_now:?} and {allow:?} in {room:?}");
        lines.insert(if allow.top() < not_now.bottom() { 1 } else { 2 });
    }
    assert_eq!(lines, BTreeSet::from([1, 2]), "the widths show both forms");
}
