//! Stories of the font sources.

use std::collections::HashMap;
use std::sync::Arc;

use craft_host::{AppInfo, Host, ManualJobs};
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

use super::FontSources;
use crate::panel::fixtures::{SharedPanel, story_catalog, story_index, story_panel};
use crate::store::FakeStore;
use crate::{FontsPanel, Options};

const APP: AppInfo = AppInfo { id: "font-sources-story", name: "Font sources story", version: "1.0" };

/// The user's index the second story adds.
const USER_INDEX: &str = "https://example.org/fonts/index.json";
/// An index whose address and name are longer than a narrow settings page.
const LONG_INDEX: &str = "https://fonts.example.org/studio/brand/2026/headline-and-text-families/published/index.json";
const LONG_NAME: &str = "Studio Headline and Text Families for Print, Signage and Screens";

fn sources(ui: &mut Ui, data: &mut StoryData, make: fn() -> SharedPanel) -> StoryOutput {
    let shared = data.value::<Option<SharedPanel>>("panel", None).get_or_insert_with(make).clone();
    let mut panel = shared.lock();
    FontSources::new(&mut panel).show(ui).into()
}

fn built_in_panel() -> SharedPanel {
    SharedPanel::new(story_panel())
}

fn user_panel() -> SharedPanel {
    let mut panel = story_panel();
    if panel.installer.add_user_source(USER_INDEX).is_ok() {
        panel.reload_index();
    }
    SharedPanel::new(panel)
}

/// An index named `name`, as JSON.
fn named_index(name: &str) -> String {
    let commit = "45e3d5269e4a17d823f6d84470bc084dc5ae46f6";
    format!(
        r#"{{"schema":1,"version":"1.3","source":"studio/fonts","commit":"{commit}",
        "source_info":{{"id":"studio/fonts","name":"{name}","file_urls":["https://cdn.jsdelivr.net/gh/studio/fonts@{commit}/{{path}}"]}},
        "languages":[],"scripts":[],"families":[]}}"#
    )
}

fn panel_over(store: FakeStore, index: Result<crate::index::Index, String>) -> FontsPanel {
    FontsPanel::new(Options { catalog: story_catalog(), installer: Arc::new(store), index })
}

fn store() -> FakeStore {
    FakeStore::new(std::env::temp_dir().join("craft-fonts-sources-story"), HashMap::new())
}

/// The sources with one that has a long name and a long address, and one whose index can't be read.
fn long_panel() -> FontsPanel {
    let mut panel = panel_over(store().serving_index(LONG_INDEX, named_index(LONG_NAME).into_bytes()), story_index());
    let installer = Arc::clone(&panel.installer);
    let ready = installer.allow_downloads(true).and_then(|()| installer.add_user_source(LONG_INDEX));
    if ready.and_then(|()| installer.add_user_source(USER_INDEX)).is_ok() {
        panel.set_index(installer.fetch_indexes().map_err(|e| e.0));
    }
    panel
}

fn long_names_panel() -> SharedPanel {
    SharedPanel::new(long_panel())
}

/// The first user source's address in its field, with `draft` typed and the `error` of a refused save.
fn editing_panel(draft: &str, error: Option<&str>) -> SharedPanel {
    let mut panel = long_panel();
    let user = panel.installer.user_sources();
    panel.source_rows.follow(&user);
    if let Some(key) = panel.source_rows.rows.first().map(|row| row.key) {
        panel.source_rows.open(key);
    }
    if let Some(edit) = panel.source_rows.rows.first_mut().and_then(|row| row.edit.as_mut()) {
        edit.draft = draft.to_owned();
        edit.error = error.map(str::to_owned);
        // The gallery shows several stories at once: none of them takes the keyboard.
        edit.focus = false;
    }
    SharedPanel::new(panel)
}

fn address_field_panel() -> SharedPanel {
    editing_panel(LONG_INDEX, None)
}

fn refused_address_panel() -> SharedPanel {
    editing_panel(USER_INDEX, Some("The address couldn't be changed: this address is already in the list"))
}

/// A panel whose font list could not be read.
fn unreadable_panel() -> SharedPanel {
    SharedPanel::new(panel_over(store(), Err("the file is damaged".to_owned())))
}

/// A panel whose source download waits on a job that never runs.
fn fetching_panel() -> SharedPanel {
    let mut panel = story_panel();
    let host = Arc::new(Host::builder(APP).jobs(Arc::new(ManualJobs::new())).build());
    panel.fetch_sources(Some(&host));
    SharedPanel::new(panel)
}

#[story(FontSources<'static>, covers = [], drive = Drive::Never)]
fn built_in_sources(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    sources(ui, data, built_in_panel)
}

#[story(FontSources<'static>, covers = [], drive = Drive::Never)]
fn a_user_source(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    sources(ui, data, user_panel)
}

#[story(FontSources<'static>, covers = [], drive = Drive::Never)]
fn a_long_name_and_address(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    sources(ui, data, long_names_panel)
}

#[story(FontSources<'static>, covers = [], drive = Drive::Never)]
fn changing_an_address(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    sources(ui, data, address_field_panel)
}

#[story(FontSources<'static>, covers = [], drive = Drive::Never)]
fn a_refused_address(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    sources(ui, data, refused_address_panel)
}

#[story(FontSources<'static>, covers = [], drive = Drive::Never)]
fn an_unreadable_font_list(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    sources(ui, data, unreadable_panel)
}

#[story(FontSources<'static>, covers = [], drive = Drive::Never)]
fn fetching(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    sources(ui, data, fetching_panel)
}
