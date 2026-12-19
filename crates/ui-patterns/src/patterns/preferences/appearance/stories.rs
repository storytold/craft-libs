//! Stories of the Appearance group.

use super::AppearanceGroup;
use crate::contract::{Bind, Entry, ShowContainer as _};
use crate::form::FieldGroup;
use crate::patterns::preferences::{
    DEFAULT_SIZE, GroupSpec, MIN_SIZE, PageSpec, PrefValue, PreferencesDraft, PreferencesModel, PreferencesState, PreferencesWindow, RowKind, RowSpec,
};
use crate::testing::{Drive, StoryData, StoryOutput, story};
use craft_theme::{AppId, ModeChoice, Rgba, Size, ThemeId, ThemePair, Variants, builtins};
use craft_theme_store::testing::{SAMPLE_THEME_ID, SAMPLE_THEME_JSON};
use craft_theme_store::{AppearanceDraft, Op, Scope, SelectionChange, Snapshot, SuiteClient, SuiteView, Target};
use egui::Ui;
use std::sync::Arc;

/// PhotoCraft's id; `None` only if app ids stopped accepting it, when the stories show nothing.
fn photocraft() -> Option<AppId> {
    AppId::parse("photocraft").ok()
}

/// PhotoCraft's view of a memory suite after `setup` ran on its client.
fn view(setup: impl FnOnce(&mut SuiteClient)) -> Option<SuiteView> {
    let app = photocraft()?;
    let mut client = SuiteClient::memory();
    setup(&mut client);
    client.sync();
    Some(client.app_view(&app))
}

/// PhotoCraft keeps its own dark theme and mode.
fn own_dark(client: &mut SuiteClient) {
    let (Some(dark), Some(app)) = (builtins().iter().find(|theme| theme.variants == Variants::DarkOnly), photocraft()) else { return };
    client.change(Scope::App(app), SelectionChange::theme_dark(dark.id.clone()).then(SelectionChange::mode(ModeChoice::Dark)));
}

/// PhotoCraft keeps its own Light mode.
fn own_light(client: &mut SuiteClient) {
    if let Some(app) = photocraft() {
        client.change(Scope::App(app), SelectionChange::mode(ModeChoice::Light));
    }
}

/// The sample theme installed, used by all apps and FilmCraft, a favourite.
fn installed_in_use(client: &mut SuiteClient) {
    client.watch().request(Op::Import { bytes: Arc::from(SAMPLE_THEME_JSON.as_bytes()), as_copy: false, show_in_apps: true });
    let (Ok(sample), Ok(filmcraft)) = (ThemeId::parse(SAMPLE_THEME_ID), AppId::parse("filmcraft")) else { return };
    client.change(Scope::Suite, SelectionChange::themes(ThemePair::same(sample.clone())));
    client.change(Scope::App(filmcraft), SelectionChange::theme_light(sample.clone()));
    client.favorite(sample, true);
}

/// The group over `suite` with the draft kept under `key`, starting from `start`, in the label column a Preferences
/// page gives it.
fn group(ui: &mut Ui, data: &mut StoryData, key: &'static str, suite: &SuiteView, start: AppearanceDraft) -> StoryOutput {
    let mut draft = data.bind(key, start);
    let mut shown = None;
    FieldGroup::new("Interface").show(ui, |ui, _| shown = Some(AppearanceGroup::new(suite, draft.reborrowed()).show(ui)));
    shown.map(Into::into).unwrap_or_default()
}

/// An app with no choice of its own: it follows the suite in every field.
#[story(AppearanceGroup<'static>, covers = [Default], drive = Drive::Never)]
fn appearance_group(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let Some(suite) = view(|_| {}) else { return StoryOutput::default() };
    group(ui, data, "follows", &suite, AppearanceDraft::default())
}

/// PhotoCraft keeps its own dark theme and mode: the status line names them, Mode ends with "PhotoCraft only".
#[story(AppearanceGroup<'static>, covers = [], drive = Drive::Never)]
fn appearance_group_own_choice(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let Some(suite) = view(own_dark) else { return StoryOutput::default() };
    group(ui, data, "own", &suite, AppearanceDraft::default())
}

/// Apply to All Apps with a size picked: the change goes to every app; PhotoCraft keeps its own mode.
#[story(AppearanceGroup<'static>, covers = [], drive = Drive::Never)]
fn appearance_group_all_apps(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let Some(suite) = view(own_light) else { return StoryOutput::default() };
    let start = AppearanceDraft { target: Target::AllApps, change: SelectionChange::size(Size::Comfortable), ..AppearanceDraft::default() };
    group(ui, data, "all", &suite, start)
}

/// Use the Same as All Apps pressed: the rows show the suite's values and the button offers Keep PhotoCraft's Own.
#[story(AppearanceGroup<'static>, covers = [], drive = Drive::Never)]
fn appearance_group_same_as_all_apps(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let Some(suite) = view(own_light) else { return StoryOutput::default() };
    group(ui, data, "same", &suite, AppearanceDraft { same_as_all_apps: true, ..AppearanceDraft::default() })
}

/// An installed theme all apps and FilmCraft use, a favourite: its row shows who uses it and the filled star, and its
/// row menu's Remove… is disabled with the reason.
#[story(AppearanceGroup<'static>, covers = [], drive = Drive::Never)]
fn appearance_group_installed_in_use(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let Some(suite) = view(installed_in_use) else { return StoryOutput::default() };
    group(ui, data, "installed", &suite, AppearanceDraft::default())
}

/// The library not listed yet: the built-ins, then "Loading installed themes…".
#[story(AppearanceGroup<'static>, covers = [], drive = Drive::Never)]
fn appearance_group_loading(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let Some(mut suite) = view(|_| {}) else { return StoryOutput::default() };
    suite.snapshot = Arc::new(Snapshot { listed: false, ..(*suite.snapshot).clone() });
    group(ui, data, "loading", &suite, AppearanceDraft::default())
}

/// A listed library with nothing installed: the list ends with the Installed heading and "None installed.".
#[story(AppearanceGroup<'static>, covers = [], drive = Drive::Never)]
fn appearance_group_none_installed(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let Some(suite) = view(|_| {}) else { return StoryOutput::default() };
    group(ui, data, "empty", &suite, AppearanceDraft::default())
}

/// Preferences › Interface of an app: the Appearance group, then the app's own Canvas group, in one label column.
struct Interface<'a> {
    suite: &'a SuiteView,
    draft: AppearanceDraft,
    canvas: String,
}

const CANVAS_KEY: &str = "canvas.color";
const APPEARANCE_KEY: &str = "appearance";

impl PreferencesModel for Interface<'_> {
    fn pages(&self) -> Vec<PageSpec<'_>> {
        let colors = vec![Entry::new("theme", "Match theme"), Entry::new("custom", "Custom")];
        vec![
            PageSpec::custom("interface", "Interface")
                .group(GroupSpec::new(Some("Appearance"), vec![RowSpec::new(APPEARANCE_KEY, "Appearance", RowKind::CustomRows)]))
                .group(GroupSpec::new(
                    Some("Canvas"),
                    vec![
                        RowSpec::new(CANVAS_KEY, "Canvas Color", RowKind::choice(&self.canvas, colors)),
                        RowSpec::new("canvas.custom", "Custom", RowKind::Color(Rgba([0x3a, 0x3a, 0x3a, 0xff]))),
                    ],
                )),
        ]
    }

    fn set(&mut self, key: &str, value: PrefValue) {
        if let (CANVAS_KEY, PrefValue::Choice(id)) = (key, value) {
            self.canvas = id;
        }
    }

    fn custom_row(&mut self, ui: &mut Ui, key: &str) -> bool {
        key == APPEARANCE_KEY && AppearanceGroup::new(self.suite, Bind::bound(&mut self.draft)).show(ui).changed
    }

    fn custom_page(&mut self, _: &mut Ui, _: &str) -> bool {
        false
    }

    fn reset_page(&mut self, _: &str) {}
}

impl PreferencesDraft for Interface<'_> {
    fn differs(&self) -> bool {
        self.draft != AppearanceDraft::default()
    }

    fn apply(&mut self) -> Result<(), String> {
        Ok(())
    }

    fn cancel(&mut self) {
        self.draft = AppearanceDraft::default();
    }
}

/// The group on Preferences' Interface page in a window opened at `size` (the layout's own without one), over
/// PhotoCraft's own dark choice and an installed theme in use.
fn in_preferences(ui: &mut Ui, data: &mut StoryData, size: Option<egui::Vec2>) -> StoryOutput {
    let Some(suite) = view(|client| {
        installed_in_use(client);
        own_dark(client);
    }) else {
        return StoryOutput::default();
    };
    let draft = data.value("draft", AppearanceDraft::default()).clone();
    let canvas = data.value("canvas", "theme".to_owned()).clone();
    let mut host = Interface { suite: &suite, draft, canvas };
    let (state, state_at) = data.value_at("state", PreferencesState { selected: "interface".to_owned(), ..PreferencesState::default() });
    let mut window = PreferencesWindow::new(state_at.bind(state)).embedded();
    if let Some(size) = size {
        window = window.size(size);
    }
    let shown = window.show(ui, &mut host).into();
    *data.value("draft", AppearanceDraft::default()) = host.draft;
    *data.value("canvas", String::new()) = host.canvas;
    shown
}

/// The group on a Preferences page at the window's default size: every control starts in the page's one label column,
/// the Canvas group's included.
#[story(AppearanceGroup<'static>, covers = [], drive = Drive::Never)]
fn appearance_group_in_preferences(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    in_preferences(ui, data, None)
}

/// The group on a Preferences page in a window of the least width, at the default height: the narrowest page.
#[story(AppearanceGroup<'static>, covers = [], drive = Drive::Never)]
fn appearance_group_in_preferences_narrowest(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    in_preferences(ui, data, Some(egui::vec2(MIN_SIZE.x, DEFAULT_SIZE.y)))
}
