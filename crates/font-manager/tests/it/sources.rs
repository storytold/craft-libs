//! The font sources: a user source's address changed in place, what a slow or failed read of the indexes shows, and how
//! the rows give way to their buttons.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};

use craft_font_manager::craft_font_catalog::Os;
use craft_font_manager::index::{ProblemKind, SourceProblem};
use craft_font_manager::store::{FakeStore, Installer as _};
use craft_font_manager::{Catalog, FontEnv, FontSources, FontsPanel, Options};
use craft_host::{AppInfo, Host, InlineJobs, Jobs, ManualJobs};
use craft_ui::contract::{Bind, Role, ShowContainer as _};
use craft_ui::dialog::Dialog;
use craft_ui::runtime::windows::WindowHost;
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Key, Modifiers, Vec2, ViewportId};

const APP: AppInfo = AppInfo { id: "font-sources-test", name: "Font sources test", version: "1.0" };
const FIRST: &str = "https://example.com/first.json";
const SECOND: &str = "https://example.com/second.json";
const THIRD: &str = "https://example.com/third.json";
const NEW: &str = "https://example.com/new.json";
const LONG: &str = "https://fonts.example.org/studio/brand/2026/headline-and-text-families/published/index.json";
const LONG_NAME: &str = "Studio Headline and Text Families for Print, Signage and Screens";
const ONLY_THE_USER: &str = "Only you can make this change, with your own click or key press. An automation client can't.";
const READING: &str = "Reading the index…";

/// An index of no families named `name`, as the file at a user source's address.
fn named(id: &str, name: &str) -> Vec<u8> {
    let commit = "45e3d5269e4a17d823f6d84470bc084dc5ae46f6";
    let json = format!(
        r#"{{"schema":1,"version":"1.3","source":"{id}","commit":"{commit}",
        "source_info":{{"id":"{id}","name":"{name}","file_urls":["https://cdn.jsdelivr.net/gh/{id}@{commit}/{{path}}"]}},
        "languages":[],"scripts":[],"families":[]}}"#
    );
    json.into_bytes()
}

/// The accessible name of the address of a source that shows no name.
fn link_name(url: &str) -> String {
    format!("{url}, edit address")
}

/// The accessible name of the address of the source named `source`.
fn link_name_of(url: &str, source: &str) -> String {
    format!("{url}, edit address of {source}")
}

struct Rig {
    fx: Fixture,
    panel: Rc<RefCell<FontsPanel>>,
    store: Arc<FakeStore>,
}

/// A store whose user added `urls`, which can download [`FIRST`] as "Studio Fonts" and [`LONG`] as [`LONG_NAME`].
fn store(urls: &[&str]) -> Arc<FakeStore> {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("sources");
    let store = FakeStore::new(folder, HashMap::new())
        .serving_index(FIRST, named("studio/fonts", "Studio Fonts"))
        .serving_index(LONG, named("studio/long", LONG_NAME));
    for url in urls {
        store.add_user_source(url).unwrap();
    }
    Arc::new(store)
}

fn panel(store: &Arc<FakeStore>) -> FontsPanel {
    let catalog = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    catalog.rescan();
    FontsPanel::new(Options::new(catalog, store.clone(), store.indexes().map_err(|e| e.0)))
}

fn host(jobs: Arc<dyn Jobs>) -> Arc<Host> {
    Arc::new(Host::builder(APP).jobs(jobs).build())
}

/// The font sources over `store`, their work done by `jobs`.
fn setup(store: Arc<FakeStore>, jobs: Arc<dyn Jobs>) -> Rig {
    let panel = Rc::new(RefCell::new(panel(&store)));
    let shown = Rc::clone(&panel);
    let mut fx = Fixture::new(move |ui| {
        FontSources::new(&mut shown.borrow_mut()).show(ui);
    });
    fx.room(Vec2::new(760.0, 900.0)).host(host(jobs)).settle();
    Rig { fx, panel, store }
}

impl Rig {
    fn texts(&self) -> Vec<&str> {
        self.fx.texts().iter().map(|painted| painted.text.as_str()).collect()
    }

    fn says(&self, text: &str) -> bool {
        self.texts().iter().any(|shown| shown.contains(text))
    }

    fn urls(&self) -> Vec<String> {
        self.store.user_sources().into_iter().map(|source| source.url).collect()
    }

    #[track_caller]
    fn control(&self, name: &str) -> Target {
        self.fx.by_label(name).unwrap_or_else(|| panic!("no control `{name}` on screen: {:?}", self.texts()))
    }

    fn shows(&self, name: &str) -> bool {
        self.fx.by_label(name).is_some()
    }

    #[track_caller]
    fn click(&mut self, name: &str) {
        let target = self.control(name);
        self.fx.click(&target).settle();
    }

    fn key(&mut self, key: Key) {
        self.fx.key(key, Modifiers::NONE).settle();
    }

    /// The Remove buttons, from the top.
    fn removes(&self) -> Vec<Target> {
        let tree = self.fx.tree();
        let mut buttons = self.fx.by_role(Role::BUTTON);
        buttons.retain(|button| tree.name_of(button.node) == Some("Remove"));
        buttons.sort_by(|a, b| a.rect.top().total_cmp(&b.rect.top()));
        buttons
    }

    /// Opens the address `url` of a source that shows no name, and types `text` in its place.
    #[track_caller]
    fn change(&mut self, url: &str, text: &str) {
        self.click(&link_name(url));
        self.retype(text);
    }

    /// Types `text` over all of the field that has the focus.
    fn retype(&mut self, text: &str) {
        self.fx.key(Key::A, Modifiers::COMMAND).type_text(text).settle();
    }

    /// Whether the control named `name` has the focus.
    fn focused(&self, name: &str) -> bool {
        self.fx.tree().focused_key() == self.control(name).node
    }
}

/// A click on an address opens it whole in a field that has the focus. Enter saves it, and the source keeps its place.
#[trial]
fn a_click_on_an_address_edits_it_in_place() {
    let mut rig = setup(store(&[FIRST, SECOND, THIRD]), Arc::new(InlineJobs));
    rig.click(&link_name(SECOND));
    let field = format!("Address of {SECOND}");
    assert!(rig.focused(&field), "the field takes the keyboard");
    assert_eq!(rig.fx.tree().value_of(rig.control(&field).node), Some(SECOND));

    rig.retype(NEW);
    rig.key(Key::Enter);
    assert_eq!(rig.urls(), [FIRST, NEW, THIRD]);
    assert!(!rig.shows(&field));
    assert!(rig.focused(&link_name(NEW)), "Enter keeps the keyboard in the row");

    rig.key(Key::Enter);
    assert!(rig.focused(&format!("Address of {NEW}")));
    rig.key(Key::Escape);
    assert!(rig.focused(&link_name(NEW)));

    rig.key(Key::Space);
    assert!(rig.focused(&format!("Address of {NEW}")));
    rig.retype(SECOND);
    let elsewhere = rig.control("Index address");
    rig.fx.click(&elsewhere).settle();
    assert_eq!(rig.urls(), [FIRST, SECOND, THIRD], "leaving the field saves it");
}

/// Escape puts the address back and leaves the dialog around the sources open; so does an address left as it was, which
/// starts no read of the indexes.
#[trial]
fn escape_and_an_unchanged_address_change_nothing() {
    let jobs = Arc::new(ManualJobs::new());
    let mut rig = setup(store(&[FIRST]), jobs.clone());
    let open = Rc::new(Cell::new(true));
    let (panel, stays) = (Rc::clone(&rig.panel), Rc::clone(&open));
    rig.fx = Fixture::new(move |ui| {
        let mut opened = stays.get();
        Dialog::new("Settings").opened(Bind::bound(&mut opened)).show(ui, |ui, _| {
            FontSources::new(&mut panel.borrow_mut()).show(ui);
        });
        stays.set(opened);
    });
    rig.fx.room(Vec2::new(760.0, 900.0)).host(host(jobs.clone())).settle();

    rig.change(FIRST, NEW);
    rig.key(Key::Escape);
    assert!(open.get(), "Escape in the field is the field's");
    assert!(rig.shows(&link_name(FIRST)) && !rig.shows(&format!("Address of {FIRST}")));
    rig.click(&link_name(FIRST));
    rig.key(Key::Enter);
    assert!(!rig.shows(&format!("Address of {FIRST}")));
    assert_eq!(rig.urls(), [FIRST]);
    assert_eq!(jobs.waiting(), 0, "nothing is read for an address that stayed");
    rig.key(Key::Escape);
    assert!(!open.get(), "without a field to leave, Escape closes the dialog");
}

/// An address that is not https, or that another source has, stays in its field with the reason, and can be corrected.
#[trial]
fn a_refused_address_stays_in_its_field_with_the_reason() {
    let mut rig = setup(store(&[FIRST, SECOND]), Arc::new(InlineJobs));
    let field = format!("Address of {FIRST}");
    rig.click(&link_name(FIRST));
    for (typed, reason) in [
        ("a", "an index address starts with https://"),
        ("http://example.com/new.json", "an index address starts with https://"),
        (SECOND, "already in the list"),
        ("", "https://"),
    ] {
        rig.retype(typed);
        if typed.is_empty() {
            rig.key(Key::Backspace);
        }
        rig.key(Key::Enter);
        assert!(rig.says("The address couldn't be changed: ") && rig.says(reason), "{typed}: {:?}", rig.texts());
        assert_eq!(rig.fx.tree().value_of(rig.control(&field).node).unwrap_or_default(), typed);
        assert_eq!(rig.urls(), [FIRST, SECOND]);
        // The refused field may have given up the keyboard.
        rig.click(&field);
    }
    rig.retype(NEW);
    rig.key(Key::Enter);
    assert_eq!(rig.urls(), [NEW, SECOND]);
    assert!(!rig.says("The address couldn't be changed"));
}

/// A press on Remove while an address is open acts on that source, whose address the press saves first.
#[trial]
fn remove_works_while_an_address_is_open() {
    let mut rig = setup(store(&[FIRST, SECOND]), Arc::new(InlineJobs));
    rig.change(FIRST, NEW);
    let remove = rig.removes().remove(0);
    rig.fx.click(&remove).settle();
    assert_eq!(rig.urls(), [SECOND]);
}

#[trial]
fn adding_a_listed_address_keeps_the_draft_and_shows_the_reason() {
    let jobs = Arc::new(ManualJobs::new());
    let mut rig = setup(store(&[FIRST]), jobs.clone());
    rig.click("Index address");
    rig.fx.type_text(FIRST).settle();
    rig.click("Add");
    assert_eq!(rig.fx.tree().value_of(rig.control("Index address").node), Some(FIRST));
    assert!(rig.says("The source couldn't be added") && rig.says("already in the list"), "{:?}", rig.texts());
    assert_eq!(rig.urls(), [FIRST]);
    assert_eq!(jobs.waiting(), 0);
    assert!(!rig.panel.borrow().is_busy());
}

#[trial]
fn fake_sources_trim_addresses_and_keep_an_unchanged_download() {
    let store = store(&[]);
    store.add_user_source(&format!(" {FIRST} ")).unwrap();
    store.allow_downloads(true).unwrap();
    store.fetch_indexes().unwrap();
    assert!(store.add_user_source("https:///index.json").is_err());
    for bad in ["https://:443/index.json", "https://example.com:99999/x.json", "https://example.com/%zz"] {
        assert!(store.add_user_source(bad).is_err() && store.replace_user_source(FIRST, bad).is_err(), "{bad}");
    }
    assert!(store.add_user_source(&format!("{FIRST}#top")).is_err(), "the request is the same");
    store.replace_user_source(FIRST, &format!(" {FIRST} ")).unwrap();
    assert!(store.indexes().unwrap().sources().iter().any(|source| source.user_url.as_deref() == Some(FIRST)));

    let own_variant = format!("{FIRST}#top");
    store.remove_user_source(&own_variant).unwrap();
    let downloaded = store.indexes().unwrap().sources().iter().any(|source| source.user_url.as_deref() == Some(FIRST));
    assert!(downloaded, "an address that is not in the list removes nothing of one that is");
    store.replace_user_source(FIRST, &own_variant).unwrap();
    assert!(!store.indexes().unwrap().sources().iter().any(|source| source.user_url.as_deref() == Some(own_variant.as_str())));
    assert!(store.fetch_indexes().unwrap().sources().iter().any(|source| source.user_url.as_deref() == Some(own_variant.as_str())));

    for n in 1..64 {
        store.add_user_source(&format!("https://example.com/{n}.json")).unwrap();
    }
    assert!(store.add_user_source(SECOND).is_err());
    store.replace_user_source(&own_variant, &format!(" {SECOND} ")).unwrap();
    let sources = store.user_sources();
    assert_eq!(sources.len(), 64);
    assert_eq!(sources[0].url, SECOND);

    let listed_variant = format!("{}#top", sources[1].url);
    assert!(store.replace_user_source(SECOND, &listed_variant).is_err());
    assert_eq!(store.user_sources(), sources);
}

#[trial]
fn a_refused_removal_keeps_the_row_and_shows_the_reason() {
    let jobs = Arc::new(ManualJobs::new());
    let mut rig = setup(store(&[FIRST]), jobs.clone());
    rig.store.fail_next_source_removal("the settings are read-only");
    rig.click("Remove");
    assert!(rig.shows(&link_name(FIRST)));
    assert_eq!(rig.urls(), [FIRST]);
    assert!(rig.says("The source couldn't be removed") && rig.says("the settings are read-only"), "{:?}", rig.texts());
    assert_eq!(jobs.waiting(), 0);
    assert!(!rig.panel.borrow().is_busy());
    rig.panel.borrow_mut().reload_index();
    rig.fx.settle();
    assert!(rig.says("the settings are read-only"));
    rig.panel.borrow_mut().set_index(rig.store.indexes().map_err(|e| e.0));
    rig.fx.settle();
    assert!(rig.says("the settings are read-only"));
}

/// Injected input neither opens an address nor has its text saved by the user leaving the field.
#[trial]
fn injected_input_changes_no_address() {
    let mut rig = setup(store(&[FIRST]), Arc::new(InlineJobs));
    let link = link_name(FIRST);
    let at = rig.control(&link).rect.center();
    let windows = WindowHost::of(rig.fx.ctx());
    windows.inject_click(ViewportId::ROOT, at, craft_behavior::PointerButton::Primary, 1, Default::default(), false);
    rig.fx.run_injected().settle();
    assert!(rig.says(ONLY_THE_USER));
    assert!(rig.shows(&link));

    rig.click(&link);
    assert!(!rig.says(ONLY_THE_USER));
    windows.inject_text(ViewportId::ROOT, NEW);
    rig.fx.run_injected().settle();
    assert!(rig.says(ONLY_THE_USER));
    rig.click("Index address");
    assert_eq!(rig.urls(), [FIRST]);
}

#[trial]
fn an_injected_update_checks_permission_when_its_job_runs() {
    let store = store(&[FIRST]);
    store.allow_downloads(true).unwrap();
    let jobs = Arc::new(ManualJobs::new());
    let mut rig = setup(store, jobs.clone());
    let fetched = Arc::new(AtomicBool::new(false));
    let called = Arc::clone(&fetched);
    rig.store.after_next_fetch(move || called.store(true, Ordering::SeqCst));
    let at = rig.control("Update sources").rect.center();
    let windows = WindowHost::of(rig.fx.ctx());
    windows.inject_click(ViewportId::ROOT, at, craft_behavior::PointerButton::Primary, 1, Default::default(), false);
    rig.fx.run_injected().settle();
    assert_eq!(jobs.waiting(), 1);
    assert!(rig.panel.borrow().is_busy());

    rig.panel.borrow_mut().allow_injected_installs(false);
    assert!(jobs.run_next());
    rig.fx.settle();
    assert!(!fetched.load(Ordering::SeqCst));
    assert!(rig.says(ONLY_THE_USER), "{:?}", rig.texts());
    assert!(!rig.panel.borrow().is_busy());
}

/// Adding, changing and removing a source read the indexes in a job of the host.
#[trial]
fn a_change_of_the_sources_reads_the_indexes_in_a_job() {
    let jobs = Arc::new(ManualJobs::new());
    let mut rig = setup(store(&[]), jobs.clone());
    rig.click("Index address");
    rig.fx.type_text(SECOND).settle();
    rig.click("Add");
    assert_eq!(jobs.waiting(), 1);
    assert!(rig.panel.borrow().is_busy());
    assert!(rig.says(READING), "{:?}", rig.texts());
    jobs.run_all();
    rig.fx.settle();
    assert!(!rig.says(READING) && rig.says("not downloaded yet"));

    rig.panel.borrow_mut().set_downloads_allowed(true).unwrap();
    rig.change(SECOND, FIRST);
    rig.key(Key::Enter);
    assert!(rig.panel.borrow().fetching_sources(), "the new address is downloaded at once");
    assert!(rig.says(READING));
    jobs.run_all();
    rig.fx.settle();
    assert!(rig.says("Studio Fonts"));

    rig.click("Remove");
    assert_eq!(jobs.waiting(), 1);
    assert!(!rig.panel.borrow().fetching_sources(), "a removal downloads nothing");
}

/// An address whose index can't be downloaded says why in its row, and can still be edited.
#[trial]
fn an_address_without_an_index_says_so_and_stays_editable() {
    let store = store(&[FIRST]);
    store.allow_downloads(true).unwrap();
    store.fetch_indexes().unwrap();
    let mut rig = setup(store, Arc::new(InlineJobs));
    rig.click(&link_name_of(FIRST, "Studio Fonts"));
    rig.retype(NEW);
    rig.key(Key::Enter);
    assert!(rig.says("nothing at this address"), "{:?}", rig.texts());
    rig.change(NEW, FIRST);
    rig.key(Key::Enter);
    assert!(rig.says("Studio Fonts") && !rig.says("nothing at this address"));
}

/// A source removed while the sources are downloaded does not come back with the download's older list.
#[trial]
fn a_source_removed_during_an_update_stays_removed() {
    /// Tells the test that the update's thread ended, also after a panic.
    struct Ended(mpsc::Sender<bool>);
    impl Drop for Ended {
        fn drop(&mut self) {
            let _ = self.0.send(false);
        }
    }

    let store = store(&[FIRST]);
    store.allow_downloads(true).unwrap();
    let jobs = Arc::new(ManualJobs::new());
    let mut rig = setup(store, jobs.clone());
    let users = |rig: &Rig| rig.panel.borrow().source_counts().iter().filter(|source| source.id.starts_with("user:")).count();
    rig.click("Update sources");

    let (reached, at_the_end) = mpsc::channel();
    let (go_on, released) = mpsc::channel::<()>();
    let ended = Ended(reached.clone());
    rig.store.after_next_fetch(move || {
        let _ = reached.send(true);
        let _ = released.recv();
    });
    let queue = Arc::clone(&jobs);
    let update = std::thread::spawn(move || {
        let _ended = ended;
        queue.run_next()
    });
    assert!(at_the_end.recv().unwrap(), "the update ended before it reached the fetch hook");
    rig.click("Remove");
    go_on.send(()).unwrap();
    assert!(update.join().unwrap());
    rig.fx.settle();
    assert_eq!(users(&rig), 0, "the list from before the removal is dropped");
    assert!(rig.panel.borrow().fetching_sources(), "the update starts over");
    jobs.run_all();
    rig.fx.settle();
    assert_eq!(users(&rig), 0);
    assert!(!rig.panel.borrow().is_busy());
}

#[trial]
fn a_download_waiting_for_a_read_survives_another_read_request() {
    let store = store(&[FIRST]);
    store.allow_downloads(true).unwrap();
    let jobs = Arc::new(ManualJobs::new());
    let mut rig = setup(store, jobs.clone());
    rig.panel.borrow_mut().set_index(Err("the file is damaged".to_owned()));
    rig.fx.settle();
    rig.click("Try Again");
    rig.click("Update sources");
    assert!(rig.panel.borrow().fetching_sources());
    assert_eq!(jobs.waiting(), 1, "the download waits for the local read");
    rig.click("Try Again");

    assert!(jobs.run_next());
    rig.fx.settle();
    assert!(rig.panel.borrow().fetching_sources(), "the waiting download starts after the read");
    assert!(jobs.run_next());
    rig.fx.settle();
    assert!(rig.says("Studio Fonts"));
    assert!(!rig.panel.borrow().is_busy());
}

/// The font list follows a changed address also when the download that the change started fails, and the failure stays told.
#[trial]
fn a_failed_download_after_a_change_leaves_no_older_list() {
    let store = store(&[FIRST]);
    store.allow_downloads(true).unwrap();
    store.fetch_indexes().unwrap();
    let jobs = Arc::new(ManualJobs::new());
    let mut rig = setup(store, jobs.clone());
    let users = |rig: &Rig| rig.panel.borrow().source_counts().iter().filter(|source| source.id.starts_with("user:")).count();
    assert_eq!(users(&rig), 1);
    rig.click(&link_name_of(FIRST, "Studio Fonts"));
    rig.retype(NEW);
    rig.key(Key::Enter);
    // Another app turns downloads off before the job runs.
    rig.store.allow_downloads(false).unwrap();
    jobs.run_all();
    rig.fx.settle();
    jobs.run_all();
    rig.fx.settle();
    assert_eq!(users(&rig), 0, "the list has no families of the old address");
    assert!(rig.says("turned off") && !rig.panel.borrow().is_busy(), "{:?}", rig.texts());
}

/// The keyboard stays with an address whose source gets a name while it is typed in, and after it was saved.
#[trial]
fn the_focus_stays_when_the_source_gets_a_name() {
    let store = store(&[FIRST]);
    store.allow_downloads(true).unwrap();
    let jobs = Arc::new(ManualJobs::new());
    let mut rig = setup(store, jobs.clone());
    rig.click("Update sources");
    rig.click(&link_name(FIRST));
    jobs.run_all();
    rig.fx.settle();
    assert!(rig.panel.borrow().source_counts().iter().any(|source| source.name == "Studio Fonts"));
    assert!(rig.focused(&format!("Address of {FIRST}")), "the field stays where the user types");
    rig.fx.key(Key::End, Modifiers::NONE).type_text("x").settle();
    let typed = rig.fx.tree().value_of(rig.control(&format!("Address of {FIRST}")).node).unwrap_or_default().to_owned();
    assert_eq!(typed, format!("{FIRST}x"));
    rig.key(Key::Escape);

    rig.click(&link_name_of(FIRST, "Studio Fonts"));
    rig.retype(LONG);
    rig.key(Key::Enter);
    assert!(rig.focused(&link_name(LONG)));
    jobs.run_all();
    rig.fx.settle();
    assert!(rig.focused(&link_name_of(LONG, LONG_NAME)), "the address keeps the focus under the name");
}

/// The host's list stays when an older update ends, and the update starts over.
#[trial]
fn an_index_from_the_host_drops_an_older_update() {
    let replace: [fn(&Rig); 2] =
        [|rig| rig.panel.borrow_mut().reload_index(), |rig| rig.panel.borrow_mut().set_index(rig.store.indexes().map_err(|e| e.0))];
    for replace in replace {
        let store = store(&[FIRST]);
        store.allow_downloads(true).unwrap();
        let jobs = Arc::new(ManualJobs::new());
        let mut rig = setup(store, jobs.clone());
        let users = |rig: &Rig| rig.panel.borrow().source_counts().iter().filter(|source| source.id.starts_with("user:")).count();
        rig.click("Update sources");
        assert!(jobs.run_next());
        rig.store.remove_user_source(FIRST).unwrap();
        replace(&rig);
        rig.fx.settle();
        assert_eq!(users(&rig), 0, "the update's list is of the older sources");
        assert!(rig.panel.borrow().fetching_sources());
        jobs.run_all();
        rig.fx.settle();
        assert!(users(&rig) == 0 && !rig.panel.borrow().is_busy());
    }
}

#[trial]
fn an_index_from_the_host_drops_a_waiting_read() {
    let jobs = Arc::new(ManualJobs::new());
    let mut rig = setup(store(&[]), jobs.clone());
    rig.panel.borrow_mut().set_index(Err("the file is damaged".into()));
    rig.fx.settle();
    rig.click("Try Again");
    // A second read waits for the first.
    rig.click("Try Again");
    assert_eq!(jobs.waiting(), 1);

    rig.panel.borrow_mut().set_index(Err("the host could not read the list".into()));
    assert!(jobs.run_next());
    rig.fx.settle();
    assert!(rig.says("the host could not read the list"));
    assert!(!rig.panel.borrow().is_busy() && jobs.waiting() == 0);
}

/// Drops the jobs it is given while `off` is set, as a host whose thread can't start does.
#[derive(Default)]
struct Unreliable {
    off: AtomicBool,
    dropped: AtomicUsize,
}

impl Jobs for Unreliable {
    fn spawn(&self, name: &str, job: Box<dyn FnOnce() + Send>) {
        if self.off.load(Ordering::SeqCst) {
            self.dropped.fetch_add(1, Ordering::SeqCst);
        } else {
            InlineJobs.spawn(name, job);
        }
    }
}

/// A read that failed after a removal leaves the older list with the reason and Try Again, also while downloads are off.
#[trial]
fn a_failed_read_after_a_removal_can_be_repeated() {
    let recover: [fn(&mut Rig); 3] = [
        |rig| rig.click("Try Again"),
        |rig| rig.panel.borrow_mut().reload_index(),
        |rig| rig.panel.borrow_mut().set_index(rig.store.indexes().map_err(|e| e.0)),
    ];
    for recover in recover {
        let store = store(&[FIRST]);
        store.allow_downloads(true).unwrap();
        store.fetch_indexes().unwrap();
        store.allow_downloads(false).unwrap();
        let jobs = Arc::new(Unreliable::default());
        let mut rig = setup(store, jobs.clone());
        let users = |rig: &Rig| rig.panel.borrow().source_counts().iter().filter(|source| source.id.starts_with("user:")).count();
        jobs.off.store(true, Ordering::SeqCst);
        rig.click("Remove");
        assert!(rig.urls().is_empty() && users(&rig) == 1);
        assert!(rig.says("the background job couldn't start") && rig.shows("Try Again"), "{:?}", rig.texts());
        rig.click("Index address");
        rig.fx.type_text("a").settle();
        rig.click("Add");
        assert!(rig.says("The source couldn't be added") && rig.shows("Try Again"), "a refused address leaves Try Again");
        jobs.off.store(false, Ordering::SeqCst);
        recover(&mut rig);
        rig.fx.settle();
        assert_eq!(users(&rig), 0);
        assert!(!rig.says("the background job couldn't start") && !rig.shows("Try Again"), "{:?}", rig.texts());
    }
}

/// A changed address whose download fails is followed by a read; when that fails too, Try Again reads the list.
#[trial]
fn a_failed_download_and_read_after_a_change_can_be_repeated() {
    let store = store(&[FIRST]);
    store.allow_downloads(true).unwrap();
    store.fetch_indexes().unwrap();
    let jobs = Arc::new(Unreliable::default());
    let mut rig = setup(store, jobs.clone());
    let users = |rig: &Rig| rig.panel.borrow().source_counts().iter().filter(|source| source.id.starts_with("user:")).count();
    rig.click(&link_name_of(FIRST, "Studio Fonts"));
    rig.retype(NEW);
    jobs.off.store(true, Ordering::SeqCst);
    rig.key(Key::Enter);
    assert_eq!(rig.urls(), [NEW]);
    assert_eq!(jobs.dropped.load(Ordering::SeqCst), 2, "the download, then the read");
    assert_eq!(users(&rig), 1, "the list from before the change stays");
    assert!(rig.says("the background job couldn't start") && rig.shows("Try Again"), "{:?}", rig.texts());
    assert!(!rig.panel.borrow().is_busy());

    jobs.off.store(false, Ordering::SeqCst);
    rig.click("Try Again");
    assert_eq!(users(&rig), 0);
    assert!(rig.says("not downloaded yet") && !rig.shows("Try Again"), "{:?}", rig.texts());
}

/// A view can consume a reread before another host poll sees it.
#[trial]
fn index_revision_exposes_a_reread_consumed_by_font_sources() {
    let jobs = Arc::new(ManualJobs::new());
    let mut rig = setup(store(&[]), jobs.clone());
    let initial = rig.panel.borrow().index_revision();
    rig.panel.borrow_mut().set_index(Err("the file is damaged".into()));
    let damaged = rig.panel.borrow().index_revision();
    assert_ne!(damaged, initial);
    rig.fx.settle();
    rig.click("Try Again");
    assert!(!rig.panel.borrow_mut().poll_sources());
    assert_eq!(rig.panel.borrow().index_revision(), damaged, "the read has not ended");

    assert!(jobs.run_next());
    rig.fx.settle();
    assert!(!rig.panel.borrow_mut().poll_sources(), "the view already applied the read");
    assert_ne!(rig.panel.borrow().index_revision(), damaged, "the host can still detect the new list");
    assert!(!rig.says("the file is damaged"));
}

/// A host that closed both views takes the end of an update with `poll_sources`.
#[trial]
fn an_update_ends_without_a_view() {
    let store = store(&[FIRST]);
    store.allow_downloads(true).unwrap();
    let jobs = Arc::new(ManualJobs::new());
    let mut rig = setup(store, jobs.clone());
    rig.click("Update sources");
    let panel = Rc::clone(&rig.panel);
    drop(rig);
    assert!(!panel.borrow_mut().poll_sources() && panel.borrow().is_busy());
    jobs.run_all();
    assert!(panel.borrow_mut().poll_sources(), "the panel has the new list");
    assert!(!panel.borrow().is_busy());
    assert!(panel.borrow().source_counts().iter().any(|source| source.name == "Studio Fonts"));
}

/// A check of the built-in list that failed is told under the sources; a user source's failure stays in its row.
#[trial]
fn a_failed_update_of_the_built_in_list_is_told() {
    let mut rig = setup(store(&[SECOND]), Arc::new(InlineJobs));
    assert!(!rig.says("failed its check"));
    let failure = |source: &str, kind| SourceProblem { source: source.into(), name: source.into(), error: "it failed".into(), kind };
    let index = rig.store.indexes().unwrap();
    let orphan = SourceProblem { name: "Another font source".into(), ..failure(THIRD, ProblemKind::Source) };
    let index = index.with_problems([failure("list", ProblemKind::NotVerified), failure("noto", ProblemKind::Source), orphan]);
    rig.panel.borrow_mut().set_index(Ok(index));
    rig.fx.settle();
    assert!(rig.says("A newer font list failed its check"), "{:?}", rig.texts());
    assert!(rig.says("noto") && rig.says("it failed"), "{:?}", rig.texts());
    assert!(rig.says("Another font source"), "{:?}", rig.texts());
    let told = rig.texts().iter().filter(|text| text.contains("not downloaded yet")).count();
    assert_eq!(told, 1, "the user source's row alone says it: {:?}", rig.texts());
}

/// A font list that could not be read is told with the reason, and Try Again reads it.
#[trial]
fn an_unreadable_font_list_is_told_and_read_again() {
    let jobs = Arc::new(Unreliable::default());
    let mut rig = setup(store(&[]), jobs.clone());
    rig.panel.borrow_mut().set_index(Err("the file is damaged".to_owned()));
    rig.fx.settle();
    assert!(rig.says("the file is damaged"), "{:?}", rig.texts());
    jobs.off.store(true, Ordering::SeqCst);
    rig.click("Try Again");
    assert!(rig.says("the background job couldn't start"), "{:?}", rig.texts());
    assert!(!rig.says("the file is damaged"));
    assert!(rig.panel.borrow().source_counts().is_empty());
    jobs.off.store(false, Ordering::SeqCst);
    rig.click("Try Again");
    assert!(!rig.says("the background job couldn't start") && !rig.shows("Try Again"));
    assert!(!rig.panel.borrow().source_counts().is_empty());
}

/// At every width the buttons keep their whole labels, the Remove buttons end at one edge, and the names and addresses
/// give way to them.
#[trial]
fn names_and_addresses_give_way_to_the_buttons() {
    const NAMELESS: &str = "https://fonts.example.org/studio/another-long-folder-name/for-a-source-without-a-name/index.json";
    let store = store(&[LONG, FIRST, NAMELESS]);
    store.allow_downloads(true).unwrap();
    store.fetch_indexes().unwrap();
    let mut rig = setup(store, Arc::new(InlineJobs));
    rig.fx.pixels_per_point(2.0).room(Vec2::new(2000.0, 1200.0)).settle();
    let whole = rig.removes()[0].rect.width();
    for width in [280.0, 360.0, 760.0] {
        rig.fx.room(Vec2::new(width, 1200.0)).settle();
        for editing in [None, Some(link_name_of(LONG, LONG_NAME)), Some(link_name(NAMELESS))] {
            if let Some(link) = &editing {
                rig.click(link);
            }
            let room = rig.fx.shown();
            let removes = rig.removes();
            assert_eq!(removes.len(), 3);
            let edge = removes[0].rect.right();
            for button in &removes {
                assert!((button.rect.width() - whole).abs() < 0.5, "at {width} a Remove button is {} wide, not {whole}", button.rect.width());
                assert!((button.rect.right() - edge).abs() < 0.5, "at {width} the Remove buttons end at one edge");
                assert!(room.contains_rect(button.rect), "at {width} {:?} lies in {room:?}", button.rect);
            }
            for painted in rig.fx.texts() {
                let label = ["Remove", "Add", "Update sources"].contains(&painted.text.as_str());
                assert!(!(label && painted.elided), "at {width} the button `{}` is cut", painted.text);
                assert!(painted.rect.right() <= room.right() + 0.5, "at {width} `{}` passes the edge", painted.text);
            }
            if editing.is_some() {
                rig.key(Key::Escape);
            }
        }
        let cut = |text: &str| rig.fx.texts().iter().any(|painted| painted.text == text && painted.elided);
        assert_eq!(cut(LONG), width < 400.0, "the address at {width}");
        assert_eq!(cut(LONG_NAME), width < 400.0, "the name at {width}");
    }
}

/// A source without a name shows its address once, and the address's description has all of it.
#[trial]
fn a_source_without_a_name_shows_its_address_once() {
    let rig = setup(store(&[SECOND]), Arc::new(InlineJobs));
    assert_eq!(rig.texts().iter().filter(|text| **text == SECOND).count(), 1);
    let link = rig.control(&link_name(SECOND));
    let said = rig.fx.tree().description_of(link.node).unwrap_or_default();
    assert!(said.contains(SECOND) && said.contains("edit"), "{said:?}");
    assert_eq!(rig.fx.tree().role_of(link.node), Some(Role::LINK));
}

#[trial]
fn remove_descriptions_distinguish_sources_with_the_same_name() {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("sources");
    let store = Arc::new(
        FakeStore::new(folder, HashMap::new())
            .serving_index(FIRST, named("studio/first", "Studio Fonts"))
            .serving_index(SECOND, named("studio/second", "Studio Fonts")),
    );
    for url in [FIRST, SECOND] {
        store.add_user_source(url).unwrap();
    }
    store.allow_downloads(true).unwrap();
    store.fetch_indexes().unwrap();
    let rig = setup(store, Arc::new(InlineJobs));
    let removes = rig.removes();
    assert_eq!(removes.len(), 2);
    let tree = rig.fx.tree();
    for (button, url) in removes.iter().zip([FIRST, SECOND]) {
        let said = tree.description_of(button.node).unwrap_or_default();
        assert!(said.starts_with("Remove") && said.contains("Studio Fonts") && said.contains(url), "{said:?}");
    }
}

/// The store follows a source by what its address asks for: a change and a removal reach it under another fragment.
#[trial]
fn the_test_store_marks_and_forgets_a_change_by_the_requested_address() {
    let other = format!("{FIRST}#top");
    let store = store(&[]);
    store.allow_downloads(true).unwrap();
    let changed = |url: &str| {
        store.add_user_source(url).unwrap();
        store.fetch_indexes().unwrap();
        let index = store.indexes().unwrap();
        index.sources().iter().find(|source| source.user_url.as_deref() == Some(url)).expect("the source is listed").changed
    };
    store.change_index(FIRST);
    assert!(changed(&other), "the change shows under the other address");
    store.remove_user_source(&other).unwrap();
    assert!(!changed(FIRST), "a source added again starts unchanged");
}
