//! The viewer's state: the root values the stories are shown under, the component tree, the story each component
//! shows, the dock layout of each workspace and the theme workspace.

use super::appearance::VariantAxis;
use super::appearance::{CONTRASTS, DENSITIES, TEXT_SIZES};
use super::catalog::Catalog;
use super::commands::{GalleryCommands, PanelCommands, RecentCommands, ViewCommands};
use super::layout::{self, PanelId};
use super::picks::Cells;
use super::preview::{Against, PreviewFacts, PreviewState, Row};
use super::settings::GallerySettings;
use super::tree::{self, TreeKey};
use crate::chrome::GallerySpecs;
use crate::mock::MockState;
use craft_behavior::Selection;
use craft_behavior::dock::{PanelState, Workspace as Dock};
use craft_theme::{AccentSeeds, AppIconSetId, AppId, AppSizes, Appearance, IconPackId, ModeChoice, Rgba, ThemeDef, ThemeId, Variants};
use craft_theme_editor::{
    DraftLibrary, Outlined, RootTheme, SessionKey, ShowUses, Specimens, ThemeList, ThemeOrigin, ThemeSession, ThemeWorkspace, draft_library,
};
use craft_theme_store::ShownSets;
use craft_ui::contract::{CommandSet as _, Level, MemoProps, ThemeScope, Tracked};
use craft_ui::display::InspectLayers;
use craft_ui::list::OpenSet;
use craft_ui::runtime::commands::{CommandRef, CommandState, CommandStates, FireSource, Fired};
use craft_ui::runtime::env::RootEnv;
use craft_ui::shell::ScreenMode;
use craft_ui::style::{AppIconSets, IconPacks};
use craft_ui::tabs::DocumentTab;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

/// What the panels browse: the catalog, the tree's state and the shown cells. The values a panel reads or edits are
/// `Tracked`, so a panel's memoized view keys on their revisions.
#[non_exhaustive]
pub struct Browser {
    /// What is listed.
    pub catalog: Catalog,
    /// The text that narrows the tree.
    pub filter: Tracked<String>,
    /// The selected row of the tree.
    pub selection: Tracked<Selection<TreeKey>>,
    /// The open level groups.
    pub open: Tracked<OpenSet<TreeKey>>,
    /// The story each component's card shows, by the component's registered name and the story's name. A component
    /// without an entry shows its first story.
    pub story_of: Tracked<HashMap<&'static str, &'static str>>,
    /// The level the Overview shows, as its slug; empty until one is chosen.
    pub level: Tracked<String>,
    /// Counts the resets of the stories; a card's id scope names it, so a reset mounts the card anew.
    pub generation: u32,
    /// The shown stories' values.
    pub cells: Cells,
    /// The selection the Overview's cards last followed: its level shown and its card brought into view; the outer `None`
    /// before they first ran.
    pub followed: Tracked<Option<Option<&'static str>>>,
    /// The selected component the tree last opened the level of; the outer `None` before the first pass. Applying settings
    /// sets it to the restored selection, so a level closed before a restart stays closed.
    pub tree_seen: Tracked<Option<Option<&'static str>>>,
}

/// What the dock shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Workspace {
    /// The component tree, the overview and component tabs, the stories and the target story's panels.
    Components,
    /// The theme workspace: the preview and the panels that edit and review the chosen theme.
    #[default]
    Theme,
    /// The developer workspace: the preview, the roles and the inspector with the app sizes editor and the options bar.
    Developer,
}

impl Workspace {
    /// Whether the workspace shows the chosen theme's panels and preview.
    pub fn is_theme(self) -> bool {
        self != Workspace::Components
    }

    /// What the drop veil says in the workspace: a theme file opens everywhere the veil shows, an app's `sizes.json`
    /// only in the Developer workspace.
    pub fn drop_prompt(self) -> &'static str {
        match self {
            Workspace::Developer => "Drop a theme file to open it, or an app's sizes.json to load it",
            _ => "Drop a theme file to open it",
        }
    }
}

/// What the theme workspace's preview shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Preview {
    /// Scene A, the canvas application: a mock editor with title bar, menus, rails, rulers, docked and floating panels.
    #[default]
    CanvasApp,
    /// A curated sampler of representative controls, so each colour role and shape field shows somewhere.
    Components,
    /// The sampler's controls in every state: rest, hover, pressed, selected, focused, disabled, window inactive.
    States,
    /// Scene B, full-frame panels with a timeline (FilmCraft, EffectCraft, SoundCraft): viewer, project browser, tracks, effect controls.
    Timeline,
    /// Scene C, the ribbon document (WordCraft, GridCraft, DeckCraft): ribbon tabs and groups, a page, a sheet, a slide strip.
    Ribbon,
    /// Scene D, module and browse (LightCraft): module switcher, thumbnail grid, filmstrip, adjustment panels.
    Browse,
    /// Scene E, the node graph (MaterialCraft): nodes, ports, wires, a minimap, property and preview panels.
    NodeGraph,
    /// Scene F, the reader (PdfCraft): page thumbnails, page view, find bar, comments, a form field.
    Reader,
    /// Scene G, the launcher and start page: app tiles, recent list, sign-in area, search.
    Launcher,
    /// The icon sheet: every catalog and app icon at the sizes apps draw them, in each ink, as the draft draws them.
    Icons,
    /// The app icon sheet: each app's icon at the sizes an OS shows it and in its places, as the draft draws it.
    AppIcons,
}

impl Preview {
    /// Sets the app scope `scope` to `app` and shows the app's scene in `self`; an app without one keeps the scene
    /// shown. Every change of the scope goes through here.
    pub fn scope_to(&mut self, scope: &mut Tracked<Option<AppId>>, app: Option<AppId>) {
        if **scope == app {
            return;
        }
        if let Some(scene) = app.as_ref().and_then(Preview::of_app) {
            *self = scene;
        }
        **scope = app;
    }

    /// The scene that shows `app`; `None` for an app with no scene of its own, which keeps the scene shown.
    pub fn of_app(app: &AppId) -> Option<Preview> {
        Some(match app.as_str() {
            "photocraft" | "designcraft" | "vectorcraft" => Preview::CanvasApp,
            "filmcraft" | "effectcraft" | "soundcraft" => Preview::Timeline,
            "wordcraft" | "gridcraft" | "deckcraft" => Preview::Ribbon,
            "lightcraft" => Preview::Browse,
            "materialcraft" => Preview::NodeGraph,
            "pdfcraft" => Preview::Reader,
            _ => return None,
        })
    }
}

/// Which accent the theme workspace's preview resolves its tokens under.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum AccentAxis {
    /// The theme's own accent, whatever accent the root holds.
    #[default]
    Own,
    /// [`SAMPLE_ACCENT`], as a user's accent over the theme.
    Sample,
}

/// The sample user accent of [`AccentAxis::Sample`]: copper, deeper on light and brighter on dark.
pub const SAMPLE_ACCENT: AccentSeeds = AccentSeeds { light: Rgba::rgb(0xae, 0x54, 0x19), dark: Rgba::rgb(0xe5, 0x8a, 0x4e) };

/// How long Highlight Changes outlines the changed places after an edit.
pub const CHANGES_FLASH: f64 = 1.5;

/// The time the flash of Highlight Changes after the latest edit ends.
#[derive(Clone, Debug, Default)]
pub struct ChangesFlash {
    until: f64,
}

impl ChangesFlash {
    /// Starts a flash at the time `now` (seconds), for an edit the session reported.
    pub fn start(&mut self, now: f64) {
        self.until = now + CHANGES_FLASH;
    }

    /// The seconds left at `now` of the flash, if one runs.
    pub fn left(&self, now: f64) -> Option<f64> {
        (now < self.until).then(|| self.until - now)
    }
}

/// The viewer: the options bar's values and the browser.
#[non_exhaustive]
pub struct Viewer {
    /// The root values the window and every story run under, with the chosen theme.
    pub env: RootEnv,
    /// What the dock shows.
    pub workspace: Workspace,
    /// The pair an Issues row asked the preview to show, while it stays the selection.
    pub issue_shown: Option<craft_theme_editor::ContrastPair>,
    /// The flash of Highlight Changes after an edit.
    pub changes_flash: ChangesFlash,
    /// What the theme workspace's preview shows.
    pub preview: Preview,
    /// The look of the theme workspaces' preview and what it compares.
    pub preview_state: PreviewState,
    /// The thumbnails of the Compare with Theme picker, kept while their themes are the same.
    pub specimens: Specimens,
    /// The screen mode the scene previews show.
    pub scene_mode: ScreenMode,
    /// The Variants view of the target story, over the front centre tab, while one is open.
    pub variants: Option<VariantAxis>,
    /// The centre tab the Variants view is open in.
    pub variants_tab: Option<PanelId>,
    /// Whether the More popover of the options bar is open.
    pub more_open: bool,
    /// What the panels browse.
    pub browser: Browser,
    /// What the theme panels share: the sessions of the themes shown, the pick and the app layer.
    pub themes: ThemeWorkspace,
    /// The themes the Theme select offers; rebuilt only when the suite library changed.
    pub theme_list: Tracked<ThemeList>,
    /// The document to show next, which the Theme select, a Preview tab or Open Recent picked, until the window opens
    /// it.
    pub picked_theme: Option<SessionKey>,
    /// The accent the theme workspace's preview resolves under.
    pub accent: AccentAxis,
    /// The saved library theme that waits for the library's first listing; the settings keep saving it meanwhile.
    pub wanted_theme: Option<ThemeId>,
    /// The theme file the settings name, until the window opens it.
    pub wanted_file: Option<PathBuf>,
    /// A page a command asked to open; the window's body opens it once, through its context.
    pub open_url: Option<String>,
    /// The document the theme workspace edits; the root shows its saved theme.
    shown: SessionKey,
    /// Whether the theme workspace shows the open draft in the editor's own chrome too, by putting it at the root.
    pub show_edits: bool,
    /// The library icon packs and app-icon sets the shown theme names, in its saved version and its draft, as the body
    /// last derived them.
    shown_sets: Arc<ShownSets>,
    /// `shown_sets` changed since the host last asked the suite for them.
    shown_sets_moved: bool,
    /// The icon packs the shown draft draws from, as the body last derived them: the library packs with the session's
    /// pack draft in place.
    draft_packs: Arc<IconPacks>,
    /// The app-icon sets the shown draft draws from: the library sets with the session's set draft in place.
    draft_app_icon_sets: Arc<AppIconSets>,
    /// The draft the root holds while the editor's chrome shows it; `None` while the root holds the saved theme.
    root_draft: Option<Arc<ThemeDef>>,
    /// The components workspace's dock layout.
    pub dock: Arc<Dock<PanelId>>,
    /// The theme workspace's dock layout.
    pub theme_dock: Arc<Dock<PanelId>>,
    /// The developer workspace's dock layout.
    pub developer_dock: Arc<Dock<PanelId>>,
    /// The panel specs both docks show.
    pub specs: Tracked<GallerySpecs>,
    /// The mock application the theme workspace's App preview shows.
    pub mock: MockState,
    /// The drawings the inspector shows over the selected card's stories.
    pub inspect_layers: Tracked<InspectLayers>,
    /// The documents shown last, most recent first: File › Open Recent.
    pub recent: Tracked<Vec<SessionKey>>,
    /// The documents the Preview's tabs list, in their order; the shown one is among them once it has opened.
    open: Tracked<Vec<SessionKey>>,
    /// The agent settings, as saved: no page edits them yet, so they go back to the settings as they came.
    pub agents: craft_control::agents::AgentSettings,
}

/// How many documents File › Open Recent lists.
const MOST_RECENT: usize = 10;

impl Viewer {
    /// The viewer of `catalog`, in the state `settings` saved.
    pub fn new(catalog: Catalog, settings: &GallerySettings) -> Self {
        let browser = Browser {
            catalog,
            filter: Tracked::default(),
            selection: Tracked::default(),
            open: Tracked::new(OpenSet::new()),
            story_of: Tracked::default(),
            level: Tracked::default(),
            generation: 0,
            cells: Cells::default(),
            followed: Tracked::default(),
            tree_seen: Tracked::default(),
        };
        let mut viewer = Viewer {
            env: RootEnv::default(),
            workspace: Workspace::default(),
            preview: Preview::default(),
            issue_shown: None,
            changes_flash: ChangesFlash::default(),
            preview_state: PreviewState::default(),
            specimens: Specimens::default(),
            scene_mode: ScreenMode::default(),
            variants: None,
            variants_tab: None,
            more_open: false,
            browser,
            themes: ThemeWorkspace::new(),
            theme_list: Tracked::default(),
            picked_theme: None,
            accent: AccentAxis::default(),
            wanted_theme: None,
            wanted_file: None,
            open_url: None,
            shown: SessionKey::Theme(ThemeId::suite_default()),
            show_edits: false,
            shown_sets: Arc::default(),
            shown_sets_moved: false,
            draft_packs: Arc::default(),
            draft_app_icon_sets: Arc::default(),
            root_draft: None,
            dock: Arc::new(layout::default_components()),
            theme_dock: Arc::new(layout::default_theme()),
            developer_dock: Arc::new(layout::default_developer()),
            specs: Tracked::new(GallerySpecs),
            mock: MockState::default(),
            inspect_layers: Tracked::new(InspectLayers::default()),
            agents: settings.agents.clone(),
            recent: Tracked::default(),
            open: Tracked::default(),
        };
        viewer.restore(settings);
        viewer
    }

    /// Takes the state `settings` saved at the start, keeping the catalog, the cells and the theme workspace.
    fn restore(&mut self, settings: &GallerySettings) {
        settings.restore_env(&mut self.env);
        self.wanted_theme = settings.library_theme();
        self.restore_shown(settings);
        self.show_edits = settings.show_edits;
        self.workspace = settings.workspace();
        self.preview = settings.preview();
        settings.restore_preview(&mut self.preview_state);
        self.scene_mode = settings.scene_mode();
        self.take_shared(settings);
        // A theme file or library theme the settings name joins the tabs when the window has opened it.
        let mut open = settings.open();
        if self.wanted_file.is_none() && self.wanted_theme.is_none() && !open.contains(&self.shown) {
            open.push(self.shown.clone());
        }
        *self.open = open;
        let browser = &mut self.browser;
        browser.filter.edit(|filter| filter.clone_from(&settings.filter));
        let mut open = OpenSet::new();
        for level in settings.open_levels.iter().filter_map(|saved| tree::level_named(saved)) {
            open.set(&TreeKey::Level(level), true);
        }
        *browser.open = open;
        *browser.selection = browser
            .catalog
            .component(&settings.selected)
            .map_or_else(Selection::default, |component| Selection::single(TreeKey::Component(component.type_name)));
        *browser.tree_seen = Some(browser.selected_type());
        browser.level.edit(|level| level.clone_from(&settings.level));
        *browser.story_of = settings.story_of(&browser.catalog);
        Arc::make_mut(&mut self.dock).replace(layout::load(&settings.dock, Workspace::Components, &browser.catalog));
        Arc::make_mut(&mut self.theme_dock).replace(layout::load(&settings.theme_dock, Workspace::Theme, &browser.catalog));
        Arc::make_mut(&mut self.developer_dock).replace(layout::load(&settings.developer_dock, Workspace::Developer, &browser.catalog));
    }

    /// Takes what every ThemeCraft window shares from `settings`, which another process's save merged in: the recent
    /// documents. The rest is this window's own (its workspace, dock layouts, shown document, document tabs, selection,
    /// preview and look), and the window's next save writes it back.
    pub fn take_shared(&mut self, settings: &GallerySettings) {
        let recent = settings.recent();
        if *self.recent != recent {
            *self.recent = recent;
        }
        self.agents.clone_from(&settings.agents);
    }

    /// Makes `sizes` the theme workspace's app layer and the sizes the window resolves with, in one step.
    pub fn set_sizes(&mut self, sizes: AppSizes) {
        if *self.themes.sizes != sizes {
            self.env.sizes = Arc::new(sizes.clone());
            *self.themes.sizes = sizes;
        }
    }

    /// The apps a scope or Use in can name: the suite's, then any other app the open theme has a section for. An app
    /// without a section gets one with its first edit.
    pub fn theme_apps(&self) -> Vec<AppId> {
        let mut apps: Vec<AppId> = craft_theme::suite_apps().into_iter().map(|(id, _)| id).collect();
        let own = self.themes.sessions.get(&self.shown).into_iter().flat_map(|session| session.draft().apps.keys().cloned());
        for app in own {
            if !apps.contains(&app) {
                apps.push(app);
            }
        }
        apps
    }

    /// The shown document, with its session opened: a built-in theme's on first show; a library theme's session is
    /// opened by the library and a theme file's by the documents.
    pub fn open_session(&mut self) -> SessionKey {
        if let SessionKey::Theme(id) = &self.shown
            && self.themes.sessions.get(id).is_none()
            && let Some(listed) = self.theme_list.get(id)
        {
            let theme = Arc::clone(&listed.theme);
            self.themes.sessions.open(if matches!(listed.origin, ThemeOrigin::Builtin) {
                ThemeSession::builtin(theme)
            } else {
                ThemeSession::read_only(theme)
            });
        }
        self.shown.clone()
    }

    /// The document the theme workspace edits.
    pub fn shown(&self) -> &SessionKey {
        &self.shown
    }

    /// Shows the document `key` with `root` at the root: it becomes the document the theme workspace edits and `root`,
    /// its saved theme, the root's, in one step.
    pub fn show(&mut self, key: SessionKey, root: RootTheme) {
        root.apply(&mut self.env);
        self.add_tab(&key);
        // A picked part is a place in the preview of the document shown before.
        if key != self.shown && matches!(self.themes.selection.get(), craft_theme_editor::Selection::Part(_)) {
            self.themes.selection.edit(|selected| selected.select(craft_theme_editor::Selection::None));
        }
        if self.recent.first() != Some(&key) {
            self.recent.edit(|recent| {
                recent.retain(|listed| *listed != key);
                recent.insert(0, key.clone());
                recent.truncate(MOST_RECENT);
            });
        }
        self.shown = key;
        self.root_draft = None;
        // A document just shown has no edit for Highlight Changes to flash.
        if let Some(session) = self.themes.sessions.get_mut(&self.shown) {
            let _ = session.take_edited();
        }
        // A theme file from outside the library opens on its changes against the base theme it names, any other
        // document on its changes against the saved one.
        let session = self.themes.sessions.get(&self.shown);
        let received = session.is_some_and(|session| matches!(session.source(), craft_theme_editor::ThemeSource::File { .. }));
        let based = session.is_some_and(|session| self.theme_list.base(session.draft()).is_some());
        let since = if received && based { craft_theme_editor::Since::Base } else { craft_theme_editor::Since::Saved };
        if *self.themes.changes_against != since {
            *self.themes.changes_against = since;
        }
    }

    /// The documents the Preview's tabs list, in their order.
    pub fn open_documents(&self) -> &[SessionKey] {
        &self.open
    }

    /// Gives the document `key` a tab, after the others, unless it has one.
    pub fn add_tab(&mut self, key: &SessionKey) {
        if !self.open.contains(key) {
            self.open.edit(|open| open.push(key.clone()));
        }
    }

    /// Takes the closed document `key` off the tabs. Returns the document to show in its place when it was the shown
    /// one: the tab after it, else the one before, else the suite's default theme.
    pub fn close_tab(&mut self, key: &SessionKey) -> Option<SessionKey> {
        let at = self.open.iter().position(|open| open == key);
        if let Some(at) = at {
            self.open.edit(|open| {
                open.remove(at);
            });
        }
        if *key != self.shown {
            return None;
        }
        let next = at.and_then(|at| self.open.get(at)).or(self.open.last());
        Some(next.cloned().unwrap_or_else(|| SessionKey::Theme(ThemeId::suite_default())))
    }

    /// Moves the tabs of `documents` before the tab of `before`, or to the end.
    pub fn move_tabs(&mut self, documents: &[SessionKey], before: Option<&SessionKey>) {
        self.open.edit(|open| {
            open.retain(|document| !documents.contains(document));
            let at = before.and_then(|before| open.iter().position(|document| document == before)).unwrap_or(open.len());
            for (n, document) in documents.iter().enumerate() {
                open.insert(at + n, document.clone());
            }
        });
    }

    /// Takes off the tabs of library themes the library no longer lists, but the shown document's: the library shows
    /// the default theme in place of a shown one that went. Call it once the library is listed.
    pub fn drop_unlisted_tabs(&mut self) {
        let gone = |document: &SessionKey| match document {
            SessionKey::Theme(id) => self.theme_list.get(id).is_none() && *document != self.shown,
            _ => false,
        };
        if self.open.iter().any(|document| gone(document)) {
            let kept: Vec<SessionKey> = self.open.iter().filter(|document| !gone(*document)).cloned().collect();
            *self.open = kept;
        }
    }

    /// The name a document goes by in its tab and in Open Recent: its open draft's, else the library's name for it, else
    /// the file's name.
    pub fn document_name(&self, document: &SessionKey) -> String {
        if let Some(session) = self.themes.sessions.get(document) {
            return session.draft().name.clone();
        }
        match document {
            SessionKey::Theme(id) => self.theme_list.get(id).map_or_else(|| id.as_str().to_owned(), |listed| listed.name.clone()),
            SessionKey::File(path) => path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned()),
        }
    }

    /// The Preview's tabs: each open document by name, marked while it has unsaved changes; a theme file's tooltip is
    /// its path.
    pub fn document_tabs(&self) -> Vec<DocumentTab<SessionKey>> {
        self.open
            .iter()
            .map(|document| {
                let dirty = self.themes.sessions.get(document).is_some_and(ThemeSession::is_dirty);
                let tab = DocumentTab::new(document.clone(), self.document_name(document)).modified(dirty);
                match document {
                    SessionKey::File(path) => tab.tooltip(path.display().to_string()),
                    _ => tab,
                }
            })
            .collect()
    }

    /// Takes the document `settings` name after `restore_env` set the root: the theme they name, or the theme file,
    /// which waits for the window to open it unless it is the file shown already.
    fn restore_shown(&mut self, settings: &GallerySettings) {
        self.root_draft = None;
        let file = settings.theme_file();
        let shown_file = match (&file, &self.shown) {
            (Some(file), SessionKey::File(path)) if **path == **file => self.themes.sessions.get(&self.shown),
            _ => None,
        };
        if let Some(session) = shown_file {
            RootTheme::Library(Arc::clone(&*session.saved())).apply(&mut self.env);
            return;
        }
        self.wanted_file = file;
        self.shown = SessionKey::Theme(self.env.theme_id().clone());
    }

    /// Derives the library icon packs and app-icon sets the shown theme names, its saved version and its draft (or the
    /// listed theme while no session is open), from those tracked values: the value is built again only when one of
    /// them changes, and [`take_shown_sets`](Self::take_shown_sets) hands it on only when it differs.
    pub(crate) fn derive_shown_sets(&mut self, ctx: &egui::Context) {
        let session = self.themes.sessions.get(&self.shown);
        let key = ShownThemes {
            shown: &self.shown,
            saved: session.map(ThemeSession::saved),
            draft: session.map(ThemeSession::draft),
            list: &self.theme_list,
            other: self.preview_state.other.as_ref(),
            against_base: self.preview_state.against() == Some(Against::Base),
        };
        let sets = craft_ui::runtime::derived::derived(ctx, egui::Id::NULL.with("craft-ui-gallery.shown-sets"), &key, || {
            let themes: Vec<&ThemeDef> = match session {
                Some(session) => vec![&**session.saved(), &**session.draft()],
                None => match &self.shown {
                    SessionKey::Theme(id) => self.theme_list.get(id).map(|listed| &*listed.theme).into_iter().collect(),
                    _ => Vec::new(),
                },
            };
            // The compared theme and the base shown in place of the document draw their own packs and sets.
            let compared = self.preview_state.other.as_ref().and_then(|id| self.theme_list.get(id)).map(|listed| &*listed.theme);
            let base = session
                .filter(|_| self.preview_state.against() == Some(Against::Base))
                .and_then(|session| self.theme_list.base(session.draft()))
                .map(|base| &*base.theme);
            let themes: Vec<&ThemeDef> = themes.into_iter().chain(compared).chain(base).collect();
            let mut packs: Vec<&IconPackId> = themes.iter().filter_map(|theme| theme.icon_pack.as_ref()).collect();
            unique(&mut packs);
            let mut app_icons: Vec<&AppIconSetId> = themes.iter().filter_map(|theme| theme.app_icons.as_ref()).collect();
            unique(&mut app_icons);
            ShownSets::new(packs, app_icons)
        });
        if !Arc::ptr_eq(&sets, &self.shown_sets) {
            self.shown_sets_moved |= *sets != *self.shown_sets;
            self.shown_sets = sets;
        }
    }

    /// Derives the icon packs and app-icon sets the shown draft draws from ([`draft_library`]): each built again only
    /// when its library or the session's draft of it changes.
    pub(crate) fn derive_draft_libraries(&mut self, ctx: &egui::Context) {
        let session = self.themes.sessions.get(&self.shown);
        derive_draft(ctx, session, &self.themes.icon_packs, &mut self.draft_packs);
        derive_draft(ctx, session, &self.themes.app_icon_sets, &mut self.draft_app_icon_sets);
    }

    /// The library icon packs and app-icon sets the shown theme names, once each time they change.
    pub(crate) fn take_shown_sets(&mut self) -> Option<ShownSets> {
        std::mem::take(&mut self.shown_sets_moved).then(|| (*self.shown_sets).clone())
    }

    /// The scope the components centre resolves its tokens under: the open draft, while the session is editable and the
    /// root does not hold it. A read-only session shows the saved theme, which the root resolves.
    pub fn draft_scope(&self) -> Option<ThemeScope> {
        self.themes.sessions.get(&self.shown).filter(|session| self.root_draft.is_none() && !session.is_read_only()).map(|session| {
            let scope = ThemeScope::new().theme(Arc::clone(session.shown()));
            // The draft's pack and set, where they differ from the library's, draw from the draft.
            let scope = scoped(scope, &self.draft_packs, &self.themes.icon_packs);
            scoped(scope, &self.draft_app_icon_sets, &self.themes.app_icon_sets)
        })
    }

    /// `scope` drawing from the library's icon packs and app-icon sets, not the open draft's: a theme shown beside or in
    /// place of the document names its own.
    fn library_scope(&self, scope: ThemeScope) -> ThemeScope {
        let scope = IconPacks::in_scope(scope, Arc::clone(&*self.themes.icon_packs));
        AppIconSets::in_scope(scope, Arc::clone(&*self.themes.app_icon_sets))
    }

    /// The appearance the theme panels and the status bar show: in the theme workspaces the preview's mode (the first
    /// one shown), contrast and density over the window's other values; elsewhere the window's.
    pub fn shown_appearance(&self, ctx: &egui::Context) -> Appearance {
        let mut appearance = self.env.appearance(ctx);
        if self.workspace.is_theme() {
            let variants = self.themes.sessions.get(&self.shown).map_or(Variants::Both, |session| session.draft().variants);
            appearance.mode = self.preview_state.shown_mode(variants);
            appearance.contrast = self.preview_state.contrast;
            appearance.size = self.preview_state.density;
        }
        appearance
    }

    /// The themes the preview shows, each as the row of its sides: the document (the saved theme or the base in its
    /// place while the preview compares), then the compared theme.
    pub fn preview_rows(&self) -> (Row, Option<Row>) {
        let app = (*self.themes.app).clone();
        let accent = |scope: ThemeScope| {
            let scope = match &app {
                Some(app) => scope.app(app.clone()),
                None => scope,
            };
            match self.accent {
                AccentAxis::Own => scope.without_accent(),
                AccentAxis::Sample => scope.accent(SAMPLE_ACCENT),
            }
        };
        // Without a document the preview shows the root's theme.
        let Some(session) = self.themes.sessions.get(&self.shown) else {
            return (Row { scope: accent(ThemeScope::new()), variants: Variants::Both }, None);
        };
        let draft = session.draft();
        let base = self.theme_list.base(draft).map(|base| &base.theme);
        let document = match self.preview_state.in_place(session.saved(), base) {
            Some(theme) => Row::new(accent(self.library_scope(ThemeScope::new().theme(Arc::clone(&theme)))), &theme),
            None => {
                let theme = Arc::clone(session.shown());
                // The draft's pack and set, where they differ from the library's, draw from the draft.
                let scope = scoped(ThemeScope::new().theme(Arc::clone(&theme)), &self.draft_packs, &self.themes.icon_packs);
                Row::new(accent(scoped(scope, &self.draft_app_icon_sets, &self.themes.app_icon_sets)), &theme)
            }
        };
        let other = self.preview_state.other.as_ref().and_then(|id| self.theme_list.get(id)).map(|listed| {
            let theme = Arc::clone(&listed.theme);
            Row::new(accent(self.library_scope(ThemeScope::new().theme(Arc::clone(&theme)))), &theme)
        });
        (document, other)
    }

    /// Puts at the root what the theme and the toggle say: the open draft while the theme workspace shows edits in the
    /// editor too, else the saved theme. The root keeps its value when it already holds the draft, so a repeat costs
    /// nothing. Returns whether the root changed, so the host runs another pass.
    pub fn sync_root(&mut self) -> bool {
        let draft = (self.show_edits && self.workspace.is_theme())
            .then(|| self.themes.sessions.get(&self.shown).filter(|session| !session.is_read_only()).map(|session| Arc::clone(session.shown())))
            .flatten();
        match draft {
            Some(shown) => {
                let changed = !self.root_draft.as_ref().is_some_and(|held| Arc::ptr_eq(held, &shown))
                    || !Arc::ptr_eq(&self.draft_packs, IconPacks::in_root(&self.env))
                    || !Arc::ptr_eq(&self.draft_app_icon_sets, AppIconSets::in_root(&self.env));
                self.env.set_library_theme(Arc::clone(&shown));
                IconPacks::put_in_root(&mut self.env, &self.draft_packs);
                AppIconSets::put_in_root(&mut self.env, &self.draft_app_icon_sets);
                self.root_draft = Some(shown);
                changed
            }
            None => {
                if self.root_draft.take().is_none() {
                    return false;
                }
                IconPacks::put_in_root(&mut self.env, &self.themes.icon_packs);
                AppIconSets::put_in_root(&mut self.env, &self.themes.app_icon_sets);
                let saved = match &self.shown {
                    SessionKey::Theme(id) => self.theme_list.get(id).map(|listed| match listed.origin {
                        ThemeOrigin::Builtin => RootTheme::Builtin(id.clone()),
                        _ => RootTheme::Library(Arc::clone(&listed.theme)),
                    }),
                    file => self.themes.sessions.get(file).map(|session| RootTheme::Library(Arc::clone(&*session.saved()))),
                };
                if let Some(saved) = saved {
                    saved.apply(&mut self.env);
                }
                true
            }
        }
    }

    /// The registered name of the selected component.
    pub fn selected_type(&self) -> Option<&'static str> {
        self.browser.selected_type()
    }

    /// The slugs of the levels of the tree that are open, in level order.
    pub fn open_levels(&self) -> Vec<String> {
        let browser = &self.browser;
        Level::ALL.into_iter().filter(|level| browser.open.is_open(&TreeKey::Level(*level))).map(tree::slug).collect()
    }

    /// The dock layout of the shown workspace.
    pub fn dock_mut(&mut self) -> &mut Dock<PanelId> {
        match self.workspace {
            Workspace::Components => Arc::make_mut(&mut self.dock),
            Workspace::Theme => Arc::make_mut(&mut self.theme_dock),
            Workspace::Developer => Arc::make_mut(&mut self.developer_dock),
        }
    }

    /// The dock layout of the shown workspace.
    pub fn shown_dock(&self) -> &Dock<PanelId> {
        match self.workspace {
            Workspace::Components => &self.dock,
            Workspace::Theme => &self.theme_dock,
            Workspace::Developer => &self.developer_dock,
        }
    }

    /// Opens the tab of the component registered as `type_name` beside the Overview and shows it.
    pub fn open_component(&mut self, type_name: &str) {
        let _ = Arc::make_mut(&mut self.dock)
            .set_visible(PanelId::component(type_name), true, Some(PanelId::Overview), false, |panel| panel.permissions());
    }

    /// Shows `panel` in the shown workspace and makes it the front tab of its group: where it was, else beside the
    /// workspace's preview.
    pub fn show_panel(&mut self, panel: PanelId) {
        let _ = self.dock_mut().set_visible(panel, true, Some(PanelId::Preview), false, PanelId::permissions);
    }

    /// Runs what a Show Uses row, the Inspector's toggle or a Used by row asked: selects the role it names, outlines
    /// its places (of one Used by row, or of the whole role), and shows the Inspector's Used by; or stops. A seed has
    /// no one role to outline.
    pub fn show_uses(&mut self, asked: ShowUses) {
        let selection = &mut self.themes.selection;
        let outlined = match asked {
            ShowUses::Off => {
                selection.edit(|selected| selected.outline(None));
                return;
            }
            ShowUses::Selection => match selection.get() {
                craft_theme_editor::Selection::Seed(_) => return,
                selected => match selected.role() {
                    Some(token) => Outlined::role(token),
                    None => return,
                },
            },
            ShowUses::Role(token) => {
                selection.edit(|selected| selected.select(craft_theme_editor::Selection::Role(token)));
                Outlined::role(token)
            }
            ShowUses::Group(group) => Outlined::group(group),
            _ => return,
        };
        selection.edit(|selected| selected.outline(Some(outlined)));
        self.show_panel(PanelId::Inspector);
    }

    /// Closes `panel` in the shown workspace; Window > `panel` brings it back.
    pub fn hide_panel(&mut self, panel: PanelId) {
        let _ = self.dock_mut().set_visible(panel, false, None, false, PanelId::permissions);
    }

    /// Runs a Window menu item: shows the panel, or closes it while it is the front tab.
    pub fn toggle_panel(&mut self, panel: PanelId) {
        if self.dock_mut().layout().panel_state(&panel) == PanelState::Front {
            self.hide_panel(panel);
        } else {
            self.show_panel(panel);
        }
    }

    /// Puts the shown workspace's panels back at their default places. The open component tabs are documents and stay.
    pub fn reset_layout(&mut self) {
        let workspace = self.workspace;
        let tabs = layout::open_tabs(&self.dock);
        self.dock_mut().replace(layout::default_for(workspace));
        if workspace == Workspace::Components {
            for tab in tabs {
                self.open_component(&tab);
            }
            let _ = Arc::make_mut(&mut self.dock).set_visible(PanelId::Overview, true, None, false, |panel| panel.permissions());
        }
    }

    /// Runs `command`.
    pub fn run(&mut self, command: GalleryCommands) {
        match command {
            GalleryCommands::ResetLayout => self.reset_layout(),
            GalleryCommands::ResetStories => self.browser.reset_stories(),
        }
    }

    /// Runs a View or Open Recent command; false for any other command.
    pub fn run_menu(&mut self, command: &CommandRef) -> bool {
        if let Some(recent) = RecentCommands::from_ref(command) {
            match recent {
                RecentCommands::Open => self.open_recent(command),
                RecentCommands::Clear => self.recent.edit(Vec::clear),
            }
            return true;
        }
        if PanelCommands::from_ref(command) == Some(PanelCommands::CheckContrast) {
            self.show_panel(PanelId::Problems);
            return true;
        }
        if let Some((_, panel)) = PanelCommands::PANELS.into_iter().find(|(item, _)| PanelCommands::from_ref(command) == Some(*item)) {
            self.toggle_panel(panel);
            return true;
        }
        let Some(view) = ViewCommands::from_ref(command) else { return false };
        if view == ViewCommands::PreviewInEditor {
            self.show_edits = !self.show_edits;
            return true;
        }
        if view == ViewCommands::ShowUses {
            let on = self.themes.selection.outlined().is_some();
            self.show_uses(if on { ShowUses::Off } else { ShowUses::Selection });
            return true;
        }
        let value = command.params.get("value").and_then(|value| value.as_str()).unwrap_or_default();
        // The theme workspaces' preview has its own mode, contrast and density; the window keeps the user's.
        let window_look = matches!(view, ViewCommands::Light | ViewCommands::Dark | ViewCommands::Contrast | ViewCommands::Density);
        if (self.workspace.is_theme() || !window_look) && self.preview_state.run(view, value, None) {
            return true;
        }
        match view {
            ViewCommands::Light => self.env.mode = ModeChoice::Light,
            ViewCommands::Dark => self.env.mode = ModeChoice::Dark,
            ViewCommands::Contrast => self.env.contrast = CONTRASTS.parse(value).unwrap_or(self.env.contrast),
            ViewCommands::Density => self.env.density = DENSITIES.parse(value).unwrap_or(self.env.density),
            ViewCommands::TextSize => self.env.text_size = TEXT_SIZES.parse(value).unwrap_or(self.env.text_size),
            _ => {
                if let Some((_, preview)) = ViewCommands::SCENES.into_iter().find(|(scene, _)| *scene == view) {
                    self.preview = preview;
                }
                if let Some((_, workspace)) = ViewCommands::WORKSPACES.into_iter().find(|(item, _)| *item == view) {
                    self.workspace = workspace;
                }
            }
        }
        true
    }

    /// Runs a key's press or release of Before and After or Compare with Base: the comparison shows while the key is
    /// held. False for every other fired command, which runs as any command does.
    pub fn hold_preview(&mut self, fired: &Fired) -> bool {
        let held = matches!(ViewCommands::from_ref(&fired.command), Some(ViewCommands::BeforeAfter | ViewCommands::CompareBase));
        if !held || fired.source != FireSource::Key {
            return false;
        }
        let command = ViewCommands::from_ref(&fired.command).expect("a View command");
        self.preview_state.run(command, "", Some(fired.phase))
    }

    /// Opens the recent document an Open Recent item names, as the Theme select opens one.
    fn open_recent(&mut self, command: &CommandRef) {
        if let Some(document) = RecentCommands::document(command) {
            self.picked_theme = Some(document);
        }
    }

    /// The states of the View and Open Recent commands: the value each radio item stands for is checked, and a mode
    /// the shown theme lacks is off.
    pub fn menu_states(&self, states: &mut CommandStates) {
        let session = self.themes.sessions.get(&self.shown);
        let variants = session.map(|session| session.draft().variants);
        let wear = CommandState::new().checked(self.show_edits);
        states.set(
            ViewCommands::PreviewInEditor,
            if session.is_some_and(ThemeSession::is_read_only) {
                wear.hint("Preview the current theme in ThemeCraft itself. Built-in themes show unchanged; save a copy to edit")
            } else {
                wear.hint("Preview the current theme in ThemeCraft itself")
            },
        );
        if self.workspace.is_theme() {
            let facts = PreviewFacts {
                variants,
                changed: session.is_some_and(|session| session.status().dirty),
                has_base: session.is_some_and(|session| self.theme_list.base(session.draft()).is_some()),
                outlined: self.themes.selection.outlined().is_some(),
                seed: matches!(self.themes.selection.get(), craft_theme_editor::Selection::Seed(_)),
            };
            self.preview_state.states(states, facts);
        } else {
            let has = |mode: Variants| variants.is_none_or(|variants| variants == Variants::Both || variants == mode);
            states.set(ViewCommands::Light, CommandState::new().enabled(has(Variants::LightOnly)).checked(self.env.mode == ModeChoice::Light));
            states.set(ViewCommands::Dark, CommandState::new().enabled(has(Variants::DarkOnly)).checked(self.env.mode == ModeChoice::Dark));
            for (command, shown) in
                [(ViewCommands::Contrast, CONTRASTS.name(self.env.contrast)), (ViewCommands::Density, DENSITIES.name(self.env.density))]
            {
                for (name, _) in ViewCommands::choices(command) {
                    states.set(ViewCommands::choice(command, name), CommandState::new().checked(name == shown));
                }
            }
            for command in ViewCommands::PREVIEW {
                states.set(command, CommandState::new().enabled(false));
            }
        }
        for (name, _) in ViewCommands::choices(ViewCommands::TextSize) {
            let shown = TEXT_SIZES.name(self.env.text_size);
            states.set(ViewCommands::choice(ViewCommands::TextSize, name), CommandState::new().checked(name == shown));
        }
        for (command, preview) in ViewCommands::SCENES {
            states.set(command, CommandState::new().enabled(self.workspace.is_theme()).checked(self.preview == preview));
        }
        for (command, workspace) in ViewCommands::WORKSPACES {
            states.set(command, CommandState::new().checked(self.workspace == workspace));
        }
        let layout = self.shown_dock().layout();
        for (command, panel) in PanelCommands::PANELS {
            let here = self.workspace.is_theme() && panel.in_workspace(self.workspace);
            states.set(command, CommandState::new().enabled(here).checked(layout.panel_state(&panel) == PanelState::Front));
        }
        states.set(RecentCommands::Clear, CommandState::new().enabled(!self.recent.is_empty()));
    }
}

impl Browser {
    /// The registered name of the selected component.
    pub fn selected_type(&self) -> Option<&'static str> {
        self.selection.items.iter().rev().find_map(|key| match key {
            TreeKey::Component(type_name) => Some(*type_name),
            _ => None,
        })
    }

    /// The index in the catalog of the story the selected component shows: the one picked for it, else its first.
    pub fn target_story(&self) -> Option<usize> {
        let type_name = self.selected_type()?;
        self.catalog.pick(type_name, self.story_of.get(type_name).copied())
    }

    /// The indices of the stories of the selected component, in listing order.
    pub fn selected_stories(&self) -> &[usize] {
        self.selected_type().map_or(&[], |type_name| self.catalog.stories_of(type_name))
    }

    /// Gives every shown cell fresh state.
    pub fn reset_stories(&mut self) {
        self.generation += 1;
        self.cells.clear();
    }
}

/// What the shown theme's library sets are derived from: the shown document, its session's saved theme and draft, and the
/// library listing.
#[derive(Clone, Copy, MemoProps)]
struct ShownThemes<'a> {
    #[memo_props(hash = "a session key: a theme id or a file path")]
    shown: &'a SessionKey,
    saved: Option<&'a Tracked<Arc<ThemeDef>>>,
    draft: Option<&'a Tracked<Arc<ThemeDef>>>,
    list: &'a Tracked<ThemeList>,
    #[memo_props(hash = "a theme id")]
    other: Option<&'a ThemeId>,
    #[memo_props(hash = "a plain flag")]
    against_base: bool,
}

/// Keeps in `held` the collection `session`'s draft draws from ([`draft_library`]), or the `library` itself without a
/// session.
fn derive_draft<L: DraftLibrary>(ctx: &egui::Context, session: Option<&ThemeSession>, library: &Tracked<Arc<L>>, held: &mut Arc<L>) {
    let built = match session {
        Some(session) => draft_library(ctx, session, library),
        None => Arc::clone(&**library),
    };
    if !Arc::ptr_eq(&built, held) {
        *held = built;
    }
}

/// `scope` drawing from the draft collection `held`, where it differs from the `library`'s.
fn scoped<L: DraftLibrary>(scope: ThemeScope, held: &Arc<L>, library: &Tracked<Arc<L>>) -> ThemeScope {
    if Arc::ptr_eq(held, &**library) { scope } else { L::in_scope(scope, Arc::clone(held)) }
}

/// `items` without repeats, keeping the first of each in order.
fn unique<T: PartialEq>(items: &mut Vec<T>) {
    let mut kept: Vec<T> = Vec::with_capacity(items.len());
    for item in items.drain(..) {
        if !kept.contains(&item) {
            kept.push(item);
        }
    }
    *items = kept;
}
