//! An app that follows the suite shows the suite's selection and library themes, its own choice over them, and keeps
//! its accent; a frame with nothing new resolves no tokens.

use craft_theme::{AccentSeeds, AppChoice, AppDefaults, ColorToken, ComponentSet, Mode, ModeChoice, Rgba, Size, ThemeId, ThemePair};
use craft_theme_store::testing::{SAMPLE_THEME_JSON, sample_colors};
use craft_theme_store::{Op, SelectionChange, Store, StoreOptions, SuiteClient, SuiteDir, SuiteWatch};
use craft_ui::runtime::env::{Env, RootEnv};
use craft_ui::runtime::frame::FrameInput;
use craft_ui::shell::SuiteFollow;
use craft_ui::shell::embed;
use craft_ui::testing::style::root_token_resolves;
use craft_ui::testing::{Frames, trial};
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, Instant};

fn id(id: &str) -> ThemeId {
    ThemeId::parse(id).expect("a valid id")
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
    let mut follow = SuiteFollow::new(SuiteClient::new(watch), defaults());
    let mut frames = Frames::new();
    let app = RootEnv::new();
    let first = frame(&mut frames, &mut follow, &app, &[]);
    assert_eq!((first.root.theme_id().as_str(), first.root.mode), ("craft.artcraft", ModeChoice::Dark), "the app's defaults");

    let mut other = store(dir.path(), "another app");
    let base = other.accepted().clone();
    let graphite = other.theme(&id("craft.graphite")).expect("a built-in");
    let change = SelectionChange { mode: Some(ModeChoice::Light), ..SelectionChange::pick_theme(&graphite) };
    other.update(&base, change).expect("the selection written");

    let deadline = Instant::now() + Duration::from_secs(3);
    let mut shown = first;
    while shown.root.mode != ModeChoice::Light {
        wakes.recv_timeout(deadline.saturating_duration_since(Instant::now())).expect("the watcher wakes the app");
        shown = frame(&mut frames, &mut follow, &app, &[]);
    }
    assert_eq!(shown.root.theme_id(), &graphite.id, "the suite's theme");

    let resolves = root_token_resolves(&frames.ctx);
    for _ in 0..3 {
        let idle = frame(&mut frames, &mut follow, &app, &[]);
        assert!(!idle.synced, "nothing new in the suite");
    }
    assert_eq!(root_token_resolves(&frames.ctx), resolves, "an idle frame resolves no tokens");
}

/// A library theme the suite picked resolves from its file; the file saved over resolves once more, with its new
/// colours.
#[trial]
fn a_picked_library_theme_resolves_from_its_file() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut other = store(dir.path(), "another app");
    let imported = other.import(SAMPLE_THEME_JSON.as_bytes(), false).expect("the sample imported");
    let sample = imported.record.theme.id.clone();
    other.update(&imported.accepted, SelectionChange::pick_theme(&imported.record.theme)).expect("the sample picked");

    let watch = SuiteWatch::inline(Store::open(&SuiteDir::at(dir.path()), StoreOptions::new("this app")), || {});
    let mut follow = SuiteFollow::new(SuiteClient::new(watch), defaults());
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
        .replace(r##""accent.solid": "#E8C27A""##, r##""accent.solid": "#AA2200""##)
        .replace("Navy and cream", "Navy and cream, replaced");
    other.save_theme(&sample, replaced.as_bytes(), stamp).expect("the file saved over");
    follow.client().watch().request(Op::Rescan);
    let accent = tokens.iter().position(|token| *token == ColorToken::AccentSolid).expect("the sample pins accent.solid");
    let shown = frame(&mut frames, &mut follow, &app, &tokens);
    assert_eq!(shown.colors[accent], Rgba::from_hex("#aa2200").expect("a colour"), "the new file's accent");
    assert_eq!(root_token_resolves(&frames.ctx), resolves + 1, "the new definition resolves once");
    frame(&mut frames, &mut follow, &app, &tokens);
    assert_eq!(root_token_resolves(&frames.ctx), resolves + 1, "and is held");
}

/// The app's own theme and mode win over the suite's; without them the suite's show again.
#[trial]
fn the_apps_own_choice_wins_over_the_suites() {
    let mut follow = SuiteFollow::new(SuiteClient::memory(), defaults());
    follow.client().change(SelectionChange { mode: Some(ModeChoice::Dark), ..SelectionChange::themes(ThemePair::same(id("craft.graphite"))) });
    let mut frames = Frames::new();
    let app = RootEnv::new();
    let suite = frame(&mut frames, &mut follow, &app, &[]);
    assert_eq!((suite.root.theme_id().as_str(), suite.root.mode), ("craft.graphite", ModeChoice::Dark), "the suite's");

    follow.set_app_choice(Some(AppChoice::new(Some(ThemePair::same(id("craft.studio"))), Some(ModeChoice::Light), None)));
    let own = frame(&mut frames, &mut follow, &app, &[]);
    assert_eq!((own.root.theme_id().as_str(), own.root.mode), ("craft.studio", ModeChoice::Light), "the app's own");
    assert_eq!(follow.client().accepted().suite.theme_dark, Some(id("craft.graphite")), "the suite's choice stays");

    follow.set_app_choice(None);
    let back = frame(&mut frames, &mut follow, &app, &[]);
    assert_eq!(back.root.theme_id().as_str(), "craft.graphite", "the suite's again");
}

/// The follow leaves the app's accent at the root.
#[trial]
fn the_apps_accent_survives_the_follow() {
    let mut follow = SuiteFollow::new(SuiteClient::memory(), defaults());
    let accent = [ColorToken::AccentSolid];
    let seeds = AccentSeeds::same(Rgba::rgb(0xff, 0xd8, 0x00));
    let plain = frame(&mut Frames::new(), &mut follow, &RootEnv::new(), &accent);
    let accented = frame(&mut Frames::new(), &mut follow, &RootEnv::new().accents(Some(seeds)), &accent);
    let direct = {
        let mut frames = Frames::new();
        frames.root(RootEnv::new().theme(id("craft.artcraft")).mode(ModeChoice::Dark).density(Size::Compact).accents(Some(seeds)));
        let mut seen = None;
        frames.frame(Vec::new(), |ui| seen = Some(Env::of(ui).tokens.tokens().color(ColorToken::AccentSolid)));
        seen.expect("a pass ran")
    };
    assert_ne!(accented.colors, plain.colors, "the app's accent shows");
    assert_eq!(accented.colors, vec![direct], "as on a root the app set up itself");
}
