//! Stories of the Appearance group.

use super::AppearanceGroup;
use crate::testing::{Drive, StoryData, StoryOutput, story};
use craft_theme::ThemeId;
use craft_theme::{AppId, ModeChoice, Size, Variants, builtins};
use craft_theme_store::testing::{SAMPLE_THEME_ID, SAMPLE_THEME_JSON};
use craft_theme_store::{AppearanceDraft, Op, Scope, SelectionChange, Snapshot, SuiteClient, SuiteView, Target};
use egui::Ui;
use std::sync::Arc;

/// The width of Preferences' page at its narrowest window (`PreferencesWindow::MIN_SIZE` less the page list).
const NARROWEST: f32 = 360.0;

fn photocraft() -> AppId {
    AppId::parse("photocraft").unwrap()
}

/// PhotoCraft's view of a memory suite after `setup` ran on its client.
fn view(setup: impl FnOnce(&mut SuiteClient)) -> SuiteView {
    let mut client = SuiteClient::memory();
    setup(&mut client);
    // The memory suite answers each change at once; the next sync sends the one queued behind it.
    for _ in 0..8 {
        client.sync();
        if !client.is_pending() {
            break;
        }
    }
    client.app_view(&photocraft())
}

/// The group over `suite` with the draft kept under `key`, starting from `start`.
fn group(ui: &mut Ui, data: &mut StoryData, key: &'static str, suite: &SuiteView, start: AppearanceDraft) -> StoryOutput {
    let draft = data.bind(key, start);
    AppearanceGroup::new(suite, draft).show(ui).into()
}

/// An app with no choice of its own: it follows the suite in every field.
#[story(AppearanceGroup<'static>, covers = [Default], drive = Drive::Never)]
fn appearance_group(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let suite = view(|_| {});
    group(ui, data, "follows", &suite, AppearanceDraft::default())
}

/// PhotoCraft keeps its own dark theme and mode: the status line names them, Mode ends with "PhotoCraft only".
#[story(AppearanceGroup<'static>, covers = [], drive = Drive::Never)]
fn appearance_group_own_choice(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let suite = view(|client| {
        let dark = builtins().iter().find(|theme| theme.variants == Variants::DarkOnly).expect("a dark-only built-in");
        client.change(Scope::App(photocraft()), SelectionChange::theme_dark(dark.id.clone()).then(SelectionChange::mode(ModeChoice::Dark)));
    });
    group(ui, data, "own", &suite, AppearanceDraft::default())
}

/// Apply to All Apps with a size picked: the change goes to every app; PhotoCraft keeps its own mode.
#[story(AppearanceGroup<'static>, covers = [], drive = Drive::Never)]
fn appearance_group_all_apps(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let suite = view(|client| client.change(Scope::App(photocraft()), SelectionChange::mode(ModeChoice::Light)));
    let start = AppearanceDraft { target: Target::AllApps, change: SelectionChange::size(Size::Comfortable), ..AppearanceDraft::default() };
    group(ui, data, "all", &suite, start)
}

/// Use the Same as All Apps pressed: the rows show the suite's values and the button offers Keep PhotoCraft's Own.
#[story(AppearanceGroup<'static>, covers = [], drive = Drive::Never)]
fn appearance_group_same_as_all_apps(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let suite = view(|client| client.change(Scope::App(photocraft()), SelectionChange::mode(ModeChoice::Light)));
    group(ui, data, "same", &suite, AppearanceDraft { same_as_all_apps: true, ..AppearanceDraft::default() })
}

/// An installed theme all apps and FilmCraft use, a favourite: its row shows who uses it and the filled star, and its
/// row menu's Remove… is disabled with the reason.
#[story(AppearanceGroup<'static>, covers = [], drive = Drive::Never)]
fn appearance_group_installed_in_use(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let suite = view(|client| {
        client.watch().request(Op::Import { bytes: Arc::from(SAMPLE_THEME_JSON.as_bytes()), as_copy: false, show_in_apps: true });
        let sample = ThemeId::parse(SAMPLE_THEME_ID).unwrap();
        client.change(Scope::Suite, SelectionChange::themes(craft_theme::ThemePair::same(sample.clone())));
        client.change(Scope::App(AppId::parse("filmcraft").unwrap()), SelectionChange::theme_light(sample.clone()));
        client.favorite(sample, true);
    });
    group(ui, data, "installed", &suite, AppearanceDraft::default())
}

/// The library not listed yet: the built-ins, then "Loading installed themes…".
#[story(AppearanceGroup<'static>, covers = [], drive = Drive::Never)]
fn appearance_group_loading(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let mut suite = view(|_| {});
    suite.snapshot = Arc::new(Snapshot { listed: false, ..(*suite.snapshot).clone() });
    group(ui, data, "loading", &suite, AppearanceDraft::default())
}

/// A listed library with nothing installed: the Installed heading and its empty text.
#[story(AppearanceGroup<'static>, covers = [], drive = Drive::Never)]
fn appearance_group_none_installed(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let suite = view(|_| {});
    group(ui, data, "empty", &suite, AppearanceDraft::default())
}

/// The group at the narrowest Preferences page: labels over their controls, ☀/☾ for the mode tags.
#[story(AppearanceGroup<'static>, covers = [], drive = Drive::Never)]
fn appearance_group_narrowest(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    ui.set_max_width(ui.available_width().min(NARROWEST));
    let suite = view(|client| client.change(Scope::App(photocraft()), SelectionChange::mode(ModeChoice::Dark)));
    group(ui, data, "narrow", &suite, AppearanceDraft::default())
}
