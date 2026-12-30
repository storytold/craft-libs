//! An app that follows the suite shows the suite's selection and library themes, its own choice over them, and keeps
//! its accent; a frame with nothing new resolves no tokens.

use craft_host::{AppIconSource, AppInfo, Host, InlineJobs};
use craft_theme::{AccentSeeds, AppDefaults, AppId, ColorToken, ComponentSet, Mode, ModeChoice, Rgba, Size, SuiteChoice, ThemeId, ThemePair};
use craft_theme_store::testing::{SAMPLE_THEME_JSON, sample_colors};
use craft_theme_store::{AppearanceAction, AppearanceDraft, Target};
use craft_theme_store::{Op, Scope, SelectionChange, ShownBefore, Store, StoreOptions, SuiteClient, SuiteDir, SuiteWatch};
use craft_ui::contract::Show as _;
use craft_ui::display::{AppIcon, AppIconSize};
use craft_ui::popover::DropVeil;
use craft_ui::runtime::env::WindowKey;
use craft_ui::runtime::env::{Env, RootEnv};
use craft_ui::runtime::frame::FrameInput;
use craft_ui::shell::AppShell;
use craft_ui::shell::SuiteFollow;
use craft_ui::shell::app::ShellApp;
use craft_ui::shell::embed;
use craft_ui::style::AppIconArt;
use craft_ui::testing::app_fixture;
use craft_ui::testing::style::root_token_resolves;
use craft_ui::testing::{Frames, trial};
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::sync::mpsc;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

fn id(id: &str) -> ThemeId {
    ThemeId::parse(id).expect("a valid id")
}

/// The app these follows run as.
fn this_app() -> AppId {
    AppId::parse("zz-follow-app").expect("a valid id")
}

/// A creative app's defaults: ArtCraft, dark, compact.
fn defaults() -> AppDefaults {
    AppDefaults {
        theme: ThemePair::same(id("craft.artcraft")),
        mode: ModeChoice::Dark,
        size: Size::Compact,
        sizes: Default::default(),
        set: ComponentSet::Creative,
    }
}

/// What one frame showed: the root the follow made, whether `sync` saw something new, and the window's colours of
/// `tokens`.
struct Shown {
    root: RootEnv,
    synced: bool,
    colors: Vec<Rgba>,
}

/// One frame as `app::run`'s driver runs it: the app's root, then the follow synced and applied to it.
fn frame(frames: &mut Frames, follow: &mut SuiteFollow, app_root: &RootEnv, tokens: &[ColorToken]) -> Shown {
    let ctx = frames.ctx.clone();
    let (mut root, mut synced) = (None, false);
    embed::before_input(&frames.ctx, |_| {
        let mut input = FrameInput::new(app_root.clone());
        synced = follow.sync();
        follow.apply(&ctx, &mut input.root);
        root = Some(input.root.clone());
        input
    });
    let mut colors = Vec::new();
    frames.frame_without_input(Vec::new(), |ui| {
        let env = Env::of(ui);
        colors = tokens.iter().map(|token| env.tokens.tokens().color(*token)).collect();
    });
    Shown { root: root.expect("the input ran"), synced, colors }
}

fn store(dir: &Path, name: &str) -> Store {
    let mut store = Store::open(&SuiteDir::at(dir), StoreOptions::new(name));
    store.load_selection().expect("a readable selection");
    store
}

/// Another app picks a theme and a mode: after the watcher's wake the root has both, and frames with nothing new
/// resolve nothing.
#[trial]
fn the_root_takes_the_suite_selection_after_the_wake() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let (woke, wakes) = mpsc::channel();
    let watch = SuiteWatch::start(SuiteDir::at(dir.path()), move || {
        let _ = woke.send(());
    });
    let mut follow = SuiteFollow::new(SuiteClient::new(watch), this_app(), defaults());
    let mut frames = Frames::new();
    let app = RootEnv::new();
    let first = frame(&mut frames, &mut follow, &app, &[]);
    assert_eq!((first.root.theme_id().as_str(), first.root.mode), ("craft.artcraft", ModeChoice::Dark), "the app's defaults");

    let mut other = store(dir.path(), "another app");
    let base = other.accepted().clone();
    let graphite = other.theme(&id("craft.graphite")).expect("a built-in");
    let change = SelectionChange { mode: Some(ModeChoice::Light), ..SelectionChange::pick_theme(&graphite) };
    other.update(&base, Scope::Suite, change).expect("the selection written");

    let deadline = Instant::now() + Duration::from_secs(3);
    let mut shown = first;
    while shown.root.mode != ModeChoice::Light {
        wakes.recv_timeout(deadline.saturating_duration_since(Instant::now())).expect("the watcher wakes the app");
        shown = frame(&mut frames, &mut follow, &app, &[]);
    }
    assert_eq!(shown.root.theme_id(), &graphite.id, "the suite's theme");

    // An open Appearance page reads the client every frame; reading it is no change.
    let resolves = root_token_resolves(&frames.ctx);
    for _ in 0..3 {
        let _ = follow.view();
        let idle = frame(&mut frames, &mut follow, &app, &[]);
        assert!(!idle.synced, "nothing new in the suite");
        assert!(Arc::ptr_eq(idle.root.loaded_icon_packs(), shown.root.loaded_icon_packs()), "no pack follow");
        assert!(Arc::ptr_eq(idle.root.loaded_app_icon_sets(), shown.root.loaded_app_icon_sets()), "no set follow");
    }
    assert_eq!(root_token_resolves(&frames.ctx), resolves, "an idle frame resolves no tokens");

    // A pick on the page shows from the next frame, before the watcher has answered it.
    follow.choose(SelectionChange::mode(ModeChoice::Dark));
    let picked = frame(&mut frames, &mut follow, &app, &[]);
    assert!(picked.synced && picked.root.mode == ModeChoice::Dark, "the page's pick shows at once");
}

/// A library theme the suite picked resolves from its file; the file saved over resolves once more, with its new
/// colours.
#[trial]
fn a_picked_library_theme_resolves_from_its_file() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut other = store(dir.path(), "another app");
    let imported = other.import(SAMPLE_THEME_JSON.as_bytes(), false).expect("the sample imported");
    let sample = imported.record.theme.id.clone();
    other.update(&imported.accepted, Scope::Suite, SelectionChange::pick_theme(&imported.record.theme)).expect("the sample picked");

    let watch = SuiteWatch::inline(Store::open(&SuiteDir::at(dir.path()), StoreOptions::new("this app")), || {});
    let mut follow = SuiteFollow::new(SuiteClient::new(watch), this_app(), defaults());
    let mut frames = Frames::new();
    let app = RootEnv::new();
    let (tokens, colors): (Vec<ColorToken>, Vec<Rgba>) = sample_colors(Mode::Dark).into_iter().unzip();
    let shown = frame(&mut frames, &mut follow, &app, &tokens);
    assert_eq!(shown.root.theme_id(), &sample);
    assert_eq!(shown.colors, colors, "the sample's dark pins");
    let resolves = root_token_resolves(&frames.ctx);
    frame(&mut frames, &mut follow, &app, &tokens);
    assert_eq!(root_token_resolves(&frames.ctx), resolves, "the held definition resolves once");

    let stamp = other.theme_stamp(&sample).expect("a readable file").expect("the sample's file");
    let replaced = SAMPLE_THEME_JSON
        .replace(r##""accent.indicator": "#E8C27A""##, r##""accent.indicator": "#AA2200""##)
        .replace("Navy and cream", "Navy and cream, replaced");
    other.save_theme(&sample, replaced.as_bytes(), stamp).expect("the file saved over");
    follow.client().watch().request(Op::Rescan);
    let accent = tokens.iter().position(|token| *token == ColorToken::AccentIndicator).expect("the sample pins accent.indicator");
    let shown = frame(&mut frames, &mut follow, &app, &tokens);
    assert_eq!(shown.colors[accent], Rgba::from_hex("#aa2200").expect("a colour"), "the new file's accent");
    assert_eq!(root_token_resolves(&frames.ctx), resolves + 1, "the new definition resolves once");
    frame(&mut frames, &mut follow, &app, &tokens);
    assert_eq!(root_token_resolves(&frames.ctx), resolves + 1, "and is held");
}

/// The app's own theme and mode win over the suite's; a later choice for all apps reaches it again.
#[trial]
fn the_apps_own_choice_wins_over_the_suites() {
    let mut follow = SuiteFollow::new(SuiteClient::memory(), this_app(), defaults());
    follow
        .client_mut()
        .change(Scope::Suite, SelectionChange { mode: Some(ModeChoice::Dark), ..SelectionChange::themes(ThemePair::same(id("craft.graphite"))) });
    let mut frames = Frames::new();
    let app = RootEnv::new();
    let suite = frame(&mut frames, &mut follow, &app, &[]);
    assert_eq!((suite.root.theme_id().as_str(), suite.root.mode), ("craft.graphite", ModeChoice::Dark), "the suite's");

    follow.choose(SelectionChange { mode: Some(ModeChoice::Light), ..SelectionChange::themes(ThemePair::same(id("craft.studio"))) });
    let own = frame(&mut frames, &mut follow, &app, &[]);
    assert_eq!((own.root.theme_id().as_str(), own.root.mode), ("craft.studio", ModeChoice::Light), "the app's own");
    assert_eq!(follow.client().accepted().suite.theme_dark, Some(id("craft.graphite")), "the suite's choice stays");

    follow.client_mut().change(Scope::Suite, SelectionChange::themes(ThemePair::same(id("craft.graphite"))));
    let back = frame(&mut frames, &mut follow, &app, &[]);
    assert_eq!((back.root.theme_id().as_str(), back.root.mode), ("craft.graphite", ModeChoice::Light), "all apps' theme again, the app's mode");
}

/// The follow leaves the app's accent at the root.
#[trial]
fn the_apps_accent_survives_the_follow() {
    let mut follow = SuiteFollow::new(SuiteClient::memory(), this_app(), defaults());
    let accent = [ColorToken::AccentIndicator];
    let seeds = AccentSeeds::same(Rgba::rgb(0xff, 0xd8, 0x00));
    let plain = frame(&mut Frames::new(), &mut follow, &RootEnv::new(), &accent);
    let accented = frame(&mut Frames::new(), &mut follow, &RootEnv::new().accents(Some(seeds)), &accent);
    let direct = {
        let mut frames = Frames::new();
        frames.root(RootEnv::new().theme(id("craft.artcraft")).mode(ModeChoice::Dark).density(Size::Compact).accents(Some(seeds)));
        let mut seen = None;
        frames.frame(Vec::new(), |ui| seen = Some(Env::of(ui).tokens.tokens().color(ColorToken::AccentIndicator)));
        seen.expect("a pass ran")
    };
    assert_ne!(accented.colors, plain.colors, "the app's accent shows");
    assert_eq!(accented.colors, vec![direct], "as on a root the app set up itself");
}

const ICON_APP: &str = "zz-shell-icon-app";

/// An app-icon set file `zz-shell-icons` whose apps each get a square of one colour.
fn app_icons_json(apps: &[&str]) -> String {
    let entries: Vec<String> = apps
        .iter()
        .map(|app| {
            format!(
                r#""{app}":{{"master":{{"svg":"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 8 8'><rect width='8' height='8' fill='#f0f'/></svg>"}}}}"#
            )
        })
        .collect();
    format!(r#"{{"schema":"craft-app-icons","schema_version":1,"id":"zz-shell-icons","version":1,"apps":{{{}}}}}"#, entries.join(","))
}

/// One frame of an app with the root `app` whose host ships `host`'s icon: the icon the root shows, the root's loaded sets, and how many
/// textures the frame uploaded (it shows the app's icon at 32 points).
fn icon_frame(frames: &mut Frames, follow: &mut SuiteFollow, app: &RootEnv, host: &Arc<Host>) -> (Option<Arc<AppIconArt>>, RootEnv, usize) {
    let ctx = frames.ctx.clone();
    let mut root = None;
    embed::before_input(&frames.ctx, |_| {
        let mut input = FrameInput::new(app.clone()).host(Arc::clone(host));
        follow.sync();
        follow.apply(&ctx, &mut input.root);
        root = Some(input.root.clone());
        input
    });
    let mut shown = None;
    frames.frame_without_input(Vec::new(), |ui| {
        shown = Env::of(ui).view().app_icon();
        AppIcon::app("Icon app").extent(AppIconSize::Real(32)).show(ui);
    });
    let uploads = frames.take_paint().map_or(0, |mut paint| {
        let uploads = paint.textures_delta.set.len();
        paint.textures_delta.clear();
        uploads
    });
    (shown, root.expect("the input ran"), uploads)
}

/// The suite picks a theme naming an app-icon set with this app's id: the set's icon replaces the shipped one; the set
/// saved over without the app's id brings the shipped icon back; idle frames do no icon work.
#[trial]
fn a_followed_theme_naming_an_app_icon_set_wins_over_the_shipped_icon() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut other = store(dir.path(), "another app");
    let set = other.import_app_icons(app_icons_json(&[ICON_APP, "zz-other-app"]).as_bytes(), false).expect("the set imported");
    let set_id = set.record.set.id.clone();
    let theme = SAMPLE_THEME_JSON.replacen("\"version\": 3,", "\"version\": 3,\n  \"app_icons\": \"zz-shell-icons\",", 1);
    let imported = other.import(theme.as_bytes(), false).expect("the theme imported");
    other.update(&imported.accepted, Scope::Suite, SelectionChange::pick_theme(&imported.record.theme)).expect("the theme picked");

    let watch = SuiteWatch::inline(Store::open(&SuiteDir::at(dir.path()), StoreOptions::new("this app")), || {});
    let mut follow = SuiteFollow::new(SuiteClient::new(watch), this_app(), defaults());
    const MASTER: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><rect width="8" height="8" fill="blue"/></svg>"#;
    // Inline jobs: a raster's job runs when it is queued, so it lands in the next frame.
    let host = Arc::new(
        Host::builder(AppInfo { id: ICON_APP, name: "Icon app", version: "1.0" })
            .app_icon(AppIconSource::new(MASTER))
            .jobs(Arc::new(InlineJobs))
            .build(),
    );
    let shipped = AppIconArt::of_source(&AppIconSource::new(MASTER)).map(|art| art.key());
    let mut frames = Frames::new();
    frames.record_paint();
    let app = RootEnv::new();

    let (shown, root, _) = icon_frame(&mut frames, &mut follow, &app, &host);
    let entry = root.loaded_app_icon_sets().get(&set_id).and_then(|set| set.get(ICON_APP)).map(|art| art.key());
    assert!(entry.is_some() && entry != shipped, "the set is loaded with an entry for the app");
    assert_eq!(shown.as_ref().map(|art| art.key()), entry, "the set's icon wins over the shipped one");
    let (_, _, uploads) = icon_frame(&mut frames, &mut follow, &app, &host);
    assert!(uploads > 0, "the raster made by its job lands in the next frame");

    let resolves = root_token_resolves(&frames.ctx);
    for _ in 0..3 {
        let (idle, _, uploads) = icon_frame(&mut frames, &mut follow, &app, &host);
        assert!(matches!((&idle, &shown), (Some(a), Some(b)) if Arc::ptr_eq(a, b)), "an idle frame builds no icon");
        assert_eq!(uploads, 0, "an idle frame rasterises nothing");
    }
    assert_eq!(root_token_resolves(&frames.ctx), resolves, "and resolves no tokens");

    let stamp = other.app_icons_stamp(&set_id).expect("a readable file").expect("the set's file");
    other.save_app_icons(&set_id, app_icons_json(&["zz-other-app"]).as_bytes(), stamp).expect("the set saved over");
    follow.client().watch().request(Op::Rescan);
    let (shown, _, _) = icon_frame(&mut frames, &mut follow, &app, &host);
    assert_eq!(shown.map(|art| art.key()), shipped, "a set without the app's id leaves the shipped icon");
}

/// One frame as `app::run`'s driver runs it with the follow's frame: the root it made.
fn follow_frame(frames: &mut Frames, follow: &mut SuiteFollow) -> RootEnv {
    let ctx = frames.ctx.clone();
    let mut root = None;
    embed::before_input(&frames.ctx, |mut output| {
        follow.take_dropped(&mut output);
        let mut input = FrameInput::new(RootEnv::new());
        follow.frame(&ctx, &mut input);
        root = Some(input.root.clone());
        input
    });
    frames.frame_without_input(Vec::new(), |_| {});
    root.expect("the input ran")
}

/// The sample theme installed in the library at `dir`, shown in the apps and used by nobody.
fn installed_sample(dir: &Path) -> craft_theme::ThemeDef {
    let mut other = store(dir, "another app");
    other.import_with(SAMPLE_THEME_JSON.as_bytes(), false, true).expect("the sample imported").record.theme
}

/// A preview shows the draft's theme at the root, in this app only, and writes nothing; without it the root shows the
/// selection again.
#[trial]
fn a_preview_shows_the_draft_and_writes_nothing() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let sample = installed_sample(dir.path());
    let watch = SuiteWatch::inline(Store::open(&SuiteDir::at(dir.path()), StoreOptions::new("this app")), || {});
    let mut follow = SuiteFollow::new(SuiteClient::new(watch), this_app(), defaults());
    let mut frames = Frames::new();
    assert_eq!(follow_frame(&mut frames, &mut follow).theme_id().as_str(), "craft.artcraft");
    let before = store(dir.path(), "a reader").accepted().clone();

    let draft = AppearanceDraft { target: Target::AllApps, change: SelectionChange::pick_theme(&sample), ..AppearanceDraft::default() };
    follow.preview(Some(&draft));
    assert_eq!(follow_frame(&mut frames, &mut follow).theme_id(), &sample.id, "an installed theme nobody uses previews");
    assert_eq!(store(dir.path(), "a reader").accepted(), &before, "nothing written");
    assert!(!follow.client().is_pending());

    follow.preview(None);
    assert_eq!(follow_frame(&mut frames, &mut follow).theme_id().as_str(), "craft.artcraft", "the shown choice again");
}

/// A commit to All Apps from one app changes what another app shows; Same as All Apps empties this app's entry.
#[trial]
fn a_commit_to_all_apps_reaches_another_app() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let watch = SuiteWatch::inline(Store::open(&SuiteDir::at(dir.path()), StoreOptions::new("this app")), || {});
    let mut this = SuiteFollow::new(SuiteClient::new(watch), this_app(), defaults());
    let (woke, wakes) = mpsc::channel();
    let watch = SuiteWatch::start(SuiteDir::at(dir.path()), move || {
        let _ = woke.send(());
    });
    let mut other = SuiteFollow::new(SuiteClient::new(watch), AppId::parse("zz-other-app").expect("a valid id"), defaults());
    other.sync();
    assert_eq!(other.selection().mode, ModeChoice::Dark);

    this.commit(AppearanceDraft { target: Target::AllApps, change: SelectionChange::mode(ModeChoice::Light), ..AppearanceDraft::default() });
    this.sync();
    let deadline = Instant::now() + Duration::from_secs(3);
    while other.selection().mode != ModeChoice::Light {
        wakes.recv_timeout(deadline.saturating_duration_since(Instant::now())).expect("the watcher wakes the other app");
        other.sync();
    }

    this.commit(AppearanceDraft { change: SelectionChange::contrast(craft_theme::ContrastChoice::High), ..AppearanceDraft::default() });
    this.sync();
    assert!(!this.view().own.is_empty());
    this.commit(AppearanceDraft { same_as_all_apps: true, ..AppearanceDraft::default() });
    this.sync();
    assert!(this.view().own.is_empty(), "the entry is empty");
    assert!(this.client().accepted().apps.is_empty());
}

/// An app on the driver: its follow, a window-wide drop target of its own, and the window's dialogs.
struct DropApp {
    follow: SuiteFollow,
    host: Arc<Host>,
    /// Whether the app's own drop target took a drop.
    took: Rc<Cell<bool>>,
}

impl ShellApp for DropApp {
    fn frame_input(&mut self) -> FrameInput {
        FrameInput::new(RootEnv::new()).host(Arc::clone(&self.host))
    }

    fn ui(&mut self, ui: &mut egui::Ui) {
        let took = Rc::clone(&self.took);
        AppShell::embedded(WindowKey::main())
            .body(move |ui, _, _| {
                if DropVeil::new("Drop to open").show_with_files(ui, |_, _| ()).output.dropped.is_some() {
                    took.set(true);
                }
            })
            .show(ui, &mut ());
    }

    fn suite_follow(&mut self) -> Option<&mut SuiteFollow> {
        Some(&mut self.follow)
    }
}

fn drop_app(dir: &Path) -> (Rc<RefCell<DropApp>>, craft_ui::testing::Fixture) {
    // The store answers on the caller's thread and wakes the app as the watcher's thread would.
    let ctx: Arc<OnceLock<egui::Context>> = Arc::default();
    let woken = Arc::clone(&ctx);
    let wake = move || {
        if let Some(ctx) = woken.get() {
            ctx.request_repaint();
        }
    };
    let watch = SuiteWatch::inline(Store::open(&SuiteDir::at(dir), StoreOptions::new("this app")), wake);
    let host = Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).build());
    let follow = SuiteFollow::new(SuiteClient::new(watch), this_app(), defaults());
    let app = Rc::new(RefCell::new(DropApp { follow, host, took: Rc::default() }));
    let mut fixture = app_fixture(Rc::clone(&app));
    let _ = ctx.set(fixture.ctx().clone());
    fixture.room(egui::vec2(900.0, 600.0)).settle();
    (app, fixture)
}

/// A `.crafttheme` file dropped on the window installs before the app's own drop target sees it, is listed in the
/// apps, and the question's "Use in {app}" writes this app's own choice.
#[trial]
fn a_dropped_theme_installs_and_use_in_app_writes_the_entry() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let (app, mut fixture) = drop_app(dir.path());
    fixture.drop_with_bytes("navy.crafttheme", SAMPLE_THEME_JSON.as_bytes()).settle();
    let sample = id("sample.navy-cream");
    assert!(app.borrow().follow.themes().iter().any(|theme| theme.id == sample), "listed in the apps");
    assert!(!app.borrow().took.get(), "the app's own drop target saw nothing");

    let use_here = fixture.by_label("Use in zz-follow-app").expect("the installed question");
    fixture.click(&use_here).settle();
    let entry = app.borrow_mut().follow.client().accepted().entry(&Scope::App(this_app()));
    assert_eq!((entry.theme_light.as_ref(), entry.theme_dark.as_ref()), (Some(&sample), Some(&sample)), "this app's own choice");
    assert!(app.borrow_mut().follow.client().accepted().suite.is_empty(), "the suite's choice is untouched");
}

/// Remove of a theme in use is refused, naming its users, and deletes nothing.
#[trial]
fn removing_a_theme_in_use_is_refused_with_its_users() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let sample = installed_sample(dir.path());
    let mut other = store(dir.path(), "another app");
    let base = other.accepted().clone();
    let next = other.update(&base, Scope::Suite, SelectionChange::pick_theme(&sample)).expect("the suite uses it");
    other.update(&next, Scope::App(AppId::parse("zz-other-app").expect("a valid id")), SelectionChange::pick_theme(&sample)).expect("an app uses it");

    let (app, mut fixture) = drop_app(dir.path());
    app.borrow_mut().follow.run(AppearanceAction::Remove(sample.id.clone()));
    fixture.settle();
    let refusal = "In use by All Apps and zz-other-app. Choose another theme there first.";
    assert!(fixture.texts().iter().any(|text| text.text == refusal), "the refusal names the users");
    assert!(fixture.by_label("Remove").is_none(), "no confirmation");
    assert!(store(dir.path(), "a reader").theme(&sample.id).is_some(), "nothing deleted");
}

/// One start of `app` on the suite in `dir`, as an app opens it: the follow, then its adoption with `before`.
fn start(dir: &Path, app: AppId, before: ShownBefore) -> SuiteFollow {
    let watch = SuiteWatch::inline(Store::open(&SuiteDir::at(dir), StoreOptions::new("this app")), || {});
    let mut follow = SuiteFollow::new(SuiteClient::new(watch), app, defaults());
    follow.adopt(before);
    follow.sync();
    follow
}

/// What this app showed before it followed the suite: dark mode, Graphite in the dark slot.
fn shown_before() -> ShownBefore {
    ShownBefore::Own(SuiteChoice { mode: Some(ModeChoice::Dark), theme_dark: Some(id("craft.graphite")), ..SuiteChoice::default() })
}

/// Another app's picks in the suite's choice don't change what an app showed before it followed the suite: the app
/// keeps that look, its defaults for the rest, as its own choice with every field set.
#[trial]
fn adopting_keeps_the_look_the_app_showed() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut other = store(dir.path(), "another app");
    let base = other.accepted().clone();
    let change = SelectionChange { mode: Some(ModeChoice::Light), size: Some(Size::Comfortable), ..SelectionChange::default() };
    other.update(&base, Scope::Suite, change).expect("the selection written");

    let follow = start(dir.path(), this_app(), shown_before());
    let shown = follow.selection();
    assert_eq!((shown.mode, shown.size), (ModeChoice::Dark, Size::Compact), "what it showed, and its default size");
    assert_eq!((shown.theme.light.as_str(), shown.theme.dark.as_str()), ("craft.artcraft", "craft.graphite"));
    assert!(follow.adopted());
    assert_eq!(follow.view().own, SuiteChoice::from(shown.clone()), "every field is the app's own");
}

/// The adoption happens once: a later pick in the app, and the app's choice cleared with Use the Same as All Apps,
/// both outlast the next starts.
#[trial]
fn adopting_runs_once() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut first = start(dir.path(), this_app(), shown_before());
    first.choose(SelectionChange::mode(ModeChoice::Light));
    first.sync();

    let mut second = start(dir.path(), this_app(), shown_before());
    assert_eq!(second.selection().mode, ModeChoice::Light, "the user's later pick stays");
    second.commit(AppearanceDraft { same_as_all_apps: true, ..AppearanceDraft::default() });
    second.sync();

    let third = start(dir.path(), this_app(), shown_before());
    assert!(third.view().own.is_empty(), "a cleared choice is not pinned again");
}

/// An All Apps pick in another app reaches an app that kept its earlier look, in the fields the pick sets.
#[trial]
fn an_all_apps_pick_reaches_a_pinned_app() {
    let dir = tempfile::tempdir().expect("a temp dir");
    drop(start(dir.path(), this_app(), shown_before()));
    let mut other = start(dir.path(), AppId::parse("zz-other-app").expect("a valid id"), ShownBefore::Own(SuiteChoice::default()));
    other.commit(AppearanceDraft { target: Target::AllApps, change: SelectionChange::mode(ModeChoice::Light), ..AppearanceDraft::default() });
    other.sync();

    let pinned = start(dir.path(), this_app(), shown_before());
    assert_eq!(pinned.selection().mode, ModeChoice::Light, "the All Apps pick");
    assert_eq!(pinned.selection().theme.dark.as_str(), "craft.graphite", "the fields the pick leaves alone stay the app's");
}

/// A fresh install shows the app's shipped defaults and holds no choice of its own; the suite only marks it adopted.
#[trial]
fn a_fresh_install_shows_the_shipped_defaults() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let follow = start(dir.path(), this_app(), ShownBefore::Nothing);
    assert_eq!(*follow.selection(), SuiteChoice::default().with_defaults(&defaults()));
    assert!(follow.client().accepted().apps.is_empty());
    assert!(follow.adopted(), "the next start pins nothing");
}
