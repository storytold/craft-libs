//! What the viewer keeps between runs, in the gallery's own `config.toml`.

use super::appearance::{CONTRASTS, DENSITIES, DIRECTIONS, MODES, MOTIONS, SCALES, SETS, TEXT_SIZES, theme_named};
use super::catalog::Catalog;
use super::commands::ViewCommands;
use super::layout;
use super::preview::{PreviewModes, PreviewState};
use super::state::{Preview, Viewer, Workspace};
use craft_settings::Settings;
use craft_theme::{Contrast, ThemeId};
use craft_theme_editor::SessionKey;
use craft_ui::runtime::env::RootEnv;
use craft_ui::shell::ScreenMode;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

/// The viewer's saved state. Choices are saved by name; a name this build does not know falls back to the default
/// of its field, and a layout it cannot read to the default layout, without costing the other fields.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct GallerySettings {
    /// The id of the theme the stories are shown in; empty while `theme_file` names the shown document.
    pub theme: String,
    /// The path of the theme file the theme workspace edits, when the shown document is a file outside the library;
    /// empty otherwise.
    pub theme_file: String,
    /// The documents the Preview's tabs list, in their order: a theme's id, or a theme file's absolute path.
    pub open: Vec<String>,
    /// Light or dark.
    pub mode: String,
    /// Standard or high contrast.
    pub contrast: String,
    /// The text-size step.
    pub text_size: String,
    /// The density preset.
    pub density: String,
    /// The component set.
    pub set: String,
    /// The motion mode.
    pub motion: String,
    /// The interface scale in percent.
    pub scale: String,
    /// The layout direction.
    pub direction: String,
    /// The workspace the dock shows: `components` or `theme`.
    pub workspace: String,
    /// What the theme workspace's preview shows: `app` or `components`.
    pub preview: String,
    /// The screen mode the scene previews show: `standard`, `focus` or `immersive`.
    pub scene_mode: String,
    /// The modes the theme workspaces' preview shows: `light`, `dark` or `both`.
    pub preview_modes: String,
    /// The preview's contrast: `standard` or `high`.
    pub preview_contrast: String,
    /// The preview's density: `compact` or `comfortable`.
    pub preview_density: String,
    /// Whether the theme workspace shows the open draft in the editor's chrome too.
    pub show_edits: bool,
    /// The slug of the level the Overview shows; empty when none is chosen.
    pub level: String,
    /// The name of the story each component's card shows, by the component's registered type name.
    pub stories: BTreeMap<String, String>,
    /// The text that narrows the component tree.
    pub filter: String,
    /// The registered type name of the selected component; empty when none is.
    pub selected: String,
    /// The slugs of the levels that are open in the tree.
    pub open_levels: Vec<String>,
    /// The components workspace's dock layout, as `layout::save` writes it. Its own field and its own text, so a layout
    /// this build cannot read costs only the layout.
    pub dock: String,
    /// The theme workspace's dock layout, as `layout::save` writes it.
    pub theme_dock: String,
    /// The developer workspace's dock layout, as `layout::save` writes it.
    pub developer_dock: String,
    /// The documents File › Open Recent lists, most recent first: a theme's id, or a theme file's absolute path.
    pub recent: Vec<String>,
    /// Agents in the open window: whether they may connect, the port, their folders and what `themecraft-cli mcp`
    /// does while ThemeCraft is closed. The `[agents]` table, in craft-control's own form, which the CLI reads too.
    pub agents: craft_control::agents::AgentSettings,
}

impl Settings for GallerySettings {
    const APP_ID: &'static str = "themecraft";
    const SCHEMA_VERSION: u32 = 2;
}

impl GallerySettings {
    /// The saved state of `viewer`.
    pub fn of(viewer: &Viewer) -> GallerySettings {
        let env = &viewer.env;
        let browser = &viewer.browser;
        let (shown_theme, shown_file) = match viewer.shown() {
            SessionKey::Theme(id) => (id, None),
            SessionKey::File(path) => (env.theme_id(), Some(&**path)),
        };
        let (theme, theme_file) = match viewer.wanted_file.as_deref().or(shown_file) {
            Some(path) => (String::new(), path.to_string_lossy().into_owned()),
            None => (viewer.wanted_theme.as_ref().unwrap_or(shown_theme).as_str().to_owned(), String::new()),
        };
        GallerySettings {
            theme,
            theme_file,
            mode: MODES.name(env.mode).to_owned(),
            contrast: CONTRASTS.name(env.contrast).to_owned(),
            text_size: TEXT_SIZES.name(env.text_size).to_owned(),
            density: DENSITIES.name(env.density).to_owned(),
            set: SETS.name(env.component_set()).to_owned(),
            motion: MOTIONS.name(env.motion).to_owned(),
            scale: SCALES.name(env.scale).to_owned(),
            direction: DIRECTIONS.name(env.direction).to_owned(),
            workspace: workspace_name(viewer.workspace).to_owned(),
            preview: preview_name(viewer.preview).to_owned(),
            scene_mode: scene_mode_name(viewer.scene_mode).to_owned(),
            preview_modes: PREVIEW_MODES.iter().find(|(modes, _)| *modes == viewer.preview_state.modes).map_or("", |(_, name)| name).to_owned(),
            preview_contrast: if viewer.preview_state.contrast == Contrast::High { "high" } else { "standard" }.to_owned(),
            preview_density: DENSITIES.name(viewer.preview_state.density).to_owned(),
            show_edits: viewer.show_edits,
            level: (*browser.level).clone(),
            stories: browser.story_of.iter().map(|(component, story)| ((*component).to_owned(), (*story).to_owned())).collect(),
            filter: (*browser.filter).clone(),
            selected: viewer.selected_type().unwrap_or_default().to_owned(),
            open_levels: viewer.open_levels(),
            dock: layout::save(&viewer.dock),
            theme_dock: layout::save(&viewer.theme_dock),
            developer_dock: layout::save(&viewer.developer_dock),
            recent: written(&viewer.recent),
            open: written(viewer.open_documents()),
            agents: viewer.agents.clone(),
        }
    }

    /// Sets the root values these settings name on `env`; a field with an unknown name takes its default.
    pub fn restore_env(&self, env: &mut RootEnv) {
        let default = RootEnv::default();
        env.mode = MODES.parse(&self.mode).unwrap_or(default.mode);
        env.contrast = CONTRASTS.parse(&self.contrast).unwrap_or(default.contrast);
        env.text_size = TEXT_SIZES.parse(&self.text_size).unwrap_or(default.text_size);
        env.density = DENSITIES.parse(&self.density).unwrap_or(default.density);
        env.values.set(SETS.parse(&self.set).unwrap_or(default.component_set()));
        env.motion = MOTIONS.parse(&self.motion).unwrap_or(default.motion);
        env.scale = SCALES.parse(&self.scale).unwrap_or(default.scale);
        env.direction = DIRECTIONS.parse(&self.direction).unwrap_or(default.direction);
    }

    /// The built-in theme these settings name as the shown document, else the default theme; a library theme waits
    /// for the library ([`library_theme`](Self::library_theme)).
    pub fn builtin_theme(&self) -> ThemeId {
        theme_named(&self.theme).unwrap_or_else(|| RootEnv::default().theme_id().clone())
    }

    /// The library theme these settings name, which only the suite library can resolve; `None` for a built-in or an
    /// unreadable id.
    pub fn library_theme(&self) -> Option<ThemeId> {
        ThemeId::parse_user(&self.theme).ok().filter(|id| theme_named(&self.theme).is_none() && !id.is_builtin())
    }

    /// The documents Open Recent lists.
    pub fn recent(&self) -> Vec<SessionKey> {
        read(&self.recent)
    }

    /// The documents the Preview's tabs list.
    pub fn open(&self) -> Vec<SessionKey> {
        read(&self.open)
    }

    /// The theme file these settings name as the shown document.
    pub fn theme_file(&self) -> Option<PathBuf> {
        (!self.theme_file.is_empty()).then(|| PathBuf::from(&self.theme_file))
    }

    /// The workspace these settings show; the theme workspace when the name is unknown.
    pub fn workspace(&self) -> Workspace {
        [Workspace::Components, Workspace::Developer]
            .into_iter()
            .find(|workspace| self.workspace == workspace_name(*workspace))
            .unwrap_or(Workspace::Theme)
    }

    /// The preview these settings show; the app when the name is unknown.
    pub fn preview(&self) -> Preview {
        ViewCommands::SCENES.into_iter().map(|(_, preview)| preview).find(|preview| self.preview == preview_name(*preview)).unwrap_or_default()
    }

    /// Sets the preview's look these settings name on `state`; a field with an unknown name keeps its value.
    pub fn restore_preview(&self, state: &mut PreviewState) {
        if let Some((modes, _)) = PREVIEW_MODES.iter().find(|(_, name)| *name == self.preview_modes) {
            state.modes = *modes;
        }
        match self.preview_contrast.as_str() {
            "high" => state.contrast = Contrast::High,
            "standard" => state.contrast = Contrast::Standard,
            _ => {}
        }
        state.density = DENSITIES.parse(&self.preview_density).unwrap_or(state.density);
    }

    /// The scene mode these settings show; Standard when the name is unknown.
    pub fn scene_mode(&self) -> ScreenMode {
        SCENE_MODES.into_iter().find(|mode| scene_mode_name(*mode) == self.scene_mode).unwrap_or_default()
    }

    /// The story each component shows, for the components and stories `catalog` has.
    pub fn story_of(&self, catalog: &Catalog) -> HashMap<&'static str, &'static str> {
        let mut shown = HashMap::new();
        for (component, story) in &self.stories {
            let Some(info) = catalog.component(component) else { continue };
            if let Some(name) = info.stories.iter().find(|name| **name == story.as_str()) {
                shown.insert(info.type_name, *name);
            }
        }
        shown
    }
}

pub(crate) fn workspace_name(workspace: Workspace) -> &'static str {
    match workspace {
        Workspace::Components => "components",
        Workspace::Theme => "theme",
        Workspace::Developer => "developer",
    }
}

/// The preview's modes with the names they are saved under.
const PREVIEW_MODES: [(PreviewModes, &str); 3] = [(PreviewModes::Light, "light"), (PreviewModes::Dark, "dark"), (PreviewModes::Both, "both")];

/// The screen modes the scene previews switch between.
pub const SCENE_MODES: [ScreenMode; 3] = [ScreenMode::Standard, ScreenMode::Focus, ScreenMode::Immersive];

fn scene_mode_name(mode: ScreenMode) -> &'static str {
    match mode {
        ScreenMode::Focus => "focus",
        ScreenMode::Immersive => "immersive",
        _ => "standard",
    }
}

pub(crate) fn preview_name(preview: Preview) -> &'static str {
    match preview {
        Preview::CanvasApp => "app",
        Preview::Components => "components",
        Preview::States => "states",
        Preview::Timeline => "timeline",
        Preview::Ribbon => "ribbon",
        Preview::Browse => "browse",
        Preview::NodeGraph => "node-graph",
        Preview::Reader => "reader",
        Preview::Launcher => "launcher",
        Preview::Icons => "icons",
        Preview::AppIcons => "app-icons",
    }
}

/// Documents as a list of them is saved: a theme's id, or a theme file's absolute path.
fn written(documents: &[SessionKey]) -> Vec<String> {
    documents
        .iter()
        .map(|document| match document {
            SessionKey::Theme(id) => id.as_str().to_owned(),
            SessionKey::File(path) => path.to_string_lossy().into_owned(),
        })
        .collect()
}

/// The documents a saved list names: an absolute path is a theme file, anything else a theme id; an entry that is
/// neither is dropped.
fn read(entries: &[String]) -> Vec<SessionKey> {
    entries
        .iter()
        .filter_map(|entry| {
            let path = std::path::Path::new(entry);
            if path.is_absolute() {
                return Some(SessionKey::File(std::sync::Arc::from(path)));
            }
            ThemeId::parse(entry).ok().map(SessionKey::Theme)
        })
        .collect()
}
