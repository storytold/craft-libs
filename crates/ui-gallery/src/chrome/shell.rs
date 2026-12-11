//! The viewer's window: the shell with the options bar over the dock of the shown workspace, and the settings it keeps.

use super::card::Look;
use super::context_bar::Legend;
use super::dock::GalleryDock;
use super::inspect::Inspect;
use super::menus::{MenuLists, Menus, about_info, help_url};
use super::options::options_bar;
use super::persist::Persisted;
use super::status;
use super::variants::{VariantsEvent, VariantsIn};
use crate::viewer::{Catalog, GalleryCommands, GallerySettings, PanelId, RecentCommands, Viewer, Workspace};
use craft_behavior::dock::{PanelState, Workspace as Dock};
use craft_host::{AppInfo, Host};
use craft_menu::HelpCommand;
#[cfg(not(target_arch = "wasm32"))]
use craft_platform::open::Intake;
use craft_settings::Settings;
use craft_theme::{AppDefaults, AppId, AppSizes, ColorToken, ComponentSet, ModeChoice, Size, ThemeId, ThemePair};
use craft_theme_editor::{
    AppIconsHost, DialogOutcome, DocumentCx, DocumentsOutput, Held, IconsHost, LibraryHost, PanelsOutput, RoleUses, SavesInFlight, Selection,
    SessionKey, SessionStatus, SuiteApp, ThemeCommands, ThemeDocuments, ThemeLibrary, ThemePanels, ThemeSession, ThemeStatus, ThemeWorkspace,
    Unsaved, UseGroup, WorkspaceCommands, parse_sizes,
};
use craft_theme_store::{SuiteClient, SuiteDir, SuiteWatch};
use craft_ui::choice::Segmented;
use craft_ui::contract::{Bind, BodyCx, CommandSet as _, Entry, MemoProps, Revision, Show as _, Tracked};
use craft_ui::docking::DockConfig;
use craft_ui::patterns::dock::DockArea;
use craft_ui::patterns::form_dialogs::{Credits, HostedAbout};
use craft_ui::popover::DropVeil;
use craft_ui::runtime::commands::Commands as _;
use craft_ui::runtime::commands::{ClipItem, ClipboardHandle, CommandInput, CommandRef, CommandState, CommandStates, EditCommands, QuitCommand};
use craft_ui::runtime::derived::derived;
use craft_ui::runtime::drag::OsFile;
use craft_ui::runtime::env::{RootEnv, WindowKey};
use craft_ui::runtime::frame::{self, FrameInput, FrameOutput};
use craft_ui::runtime::inspect;
use craft_ui::runtime::toast::{self, Toast};
use craft_ui::shell::app::ShellApp;
use craft_ui::shell::embed::CloseDecision;
use craft_ui::shell::{AppShell, Follows, SuiteFollow, TitleBar, WindowDialogs};
use craft_ui::style::{AppIconArt, AppIconSets, IconPacks};
use craft_ui::tabs::DocumentTabsEvent;
use egui::Ui;
use std::collections::HashSet;
use std::sync::Arc;
use web_time::Instant;

/// The app id the gallery's settings, recovery folder and host share.
const APP_ID: &str = <GallerySettings as Settings>::APP_ID;

/// ThemeCraft's defaults for the suite's choice: the suite's default theme in both modes.
fn app_defaults() -> AppDefaults {
    AppDefaults {
        theme: ThemePair::same(ThemeId::suite_default()),
        mode: ModeChoice::System,
        size: Size::default(),
        sizes: AppSizes::default(),
        set: ComponentSet::default(),
    }
}

/// The viewer as the root window's app.
pub struct Gallery {
    viewer: Viewer,
    persisted: Persisted,
    /// The services the stories and the theme workspace's background work use.
    host: Arc<Host>,
    /// The theme drafts kept across runs; none in tests.
    drafts: Option<craft_theme_editor::Drafts>,
    /// The suite's theme choice for ThemeCraft and the library client behind the Theme select.
    follow: SuiteFollow,
    library: ThemeLibrary,
    /// What the Library panel asked for, run on the suite client.
    library_host: LibraryHost,
    /// What the Icons panel asked for, run on the host's file service.
    icons_host: IconsHost,
    /// What the App icons panel asked for, run on the host's file service.
    app_icons_host: AppIconsHost,
    /// The theme document commands and the picks, store operations and dialogs they wait for.
    documents: ThemeDocuments,
    /// The native file panels behind the host's file service, pumped each frame; `None` where the host has no pickers.
    #[cfg(all(not(target_arch = "wasm32"), feature = "dialogs"))]
    panels: Option<craft_dialogs::service::FilePanels>,
    /// What to tell the user next: what came of dropped files, of opening a library theme and of the document steps.
    notes: Vec<String>,
    /// What the document commands fired in `output` gave; `logic` acts on it later in the same frame.
    ran_documents: Vec<DocumentsOutput>,
    /// The Library panel's state is to be refreshed at the next pass (first pass, or a delete was sent).
    library_refresh: bool,
    /// The notes already shown as toasts.
    noted: HashSet<String>,
    /// A command changed the viewer since the settings were last compared.
    command_ran: bool,
    /// The app-scope command states the runtime reads, and the derived build they were last written from.
    command_states: (Arc<CommandStates>, Tracked<CommandStates>),
    /// The contrast the shown preview is in, as of the last frame: what Copy Report reports.
    shown_contrast: craft_theme::Contrast,
    /// The menu bar, native on macOS.
    menus: Menus,
    /// Text a command copied, put on the clipboard in `logic`.
    copied: Option<String>,
    /// Edit › Copy ran with no text part taking it: `logic` copies the selected value.
    copy_value: bool,
    /// Help › About ran; `logic` opens the dialog on the window's dialog host.
    show_about: bool,
    /// Agents in the open window; none in tests.
    #[cfg(not(target_arch = "wasm32"))]
    agents: Option<super::agents::Agents>,
}

/// What the window's shell slots work on: the viewer and the menu bar.
struct Window<'a> {
    viewer: &'a mut Viewer,
    menus: &'a mut Menus,
}

impl Gallery {
    /// The viewer of the stories linked into the binary, in the state the gallery's settings hold, with the theme
    /// drafts an earlier run left, over the suite folder. A change in the folder repaints the window through `ctx`.
    pub fn open(ctx: &egui::Context) -> Self {
        let wake = ctx.clone();
        let suite = SuiteClient::new(SuiteWatch::start(SuiteDir::resolve(false), move || wake.request_repaint()));
        #[cfg(all(not(target_arch = "wasm32"), feature = "dialogs"))]
        let (host, panels) = {
            let wake = ctx.clone();
            let (files, panels) = craft_dialogs::service::FileService::new(craft_host::Wake::new(move || wake.request_repaint()));
            (host_builder().files(Arc::new(files)).build(), Some(panels))
        };
        #[cfg(target_arch = "wasm32")]
        let host = {
            let wake = ctx.clone();
            host_builder().files(Arc::new(craft_platform::browser_files::BrowserFiles::new(move || wake.request_repaint()))).build()
        };
        #[cfg(all(not(target_arch = "wasm32"), not(feature = "dialogs")))]
        let host = host_builder().build();
        let gallery = Gallery { menus: Menus::install(ctx), ..Gallery::with_host(Catalog::linked(), Persisted::open(), suite, Arc::new(host)) };
        #[cfg(all(not(target_arch = "wasm32"), feature = "dialogs"))]
        let gallery = Gallery { panels, ..gallery };
        #[cfg(not(target_arch = "wasm32"))]
        let gallery = {
            let dir = gallery.persisted.dir().map(std::path::Path::to_path_buf);
            Gallery { agents: Some(super::agents::Agents::start(ctx, dir)), ..gallery }
        };
        gallery.with_drafts()
    }

    /// The viewer of `catalog` over `persisted`, with the suite library behind `suite`; its host has no file pickers.
    pub fn new(catalog: Catalog, persisted: Persisted, suite: SuiteClient) -> Self {
        Gallery::with_host(catalog, persisted, suite, Arc::new(host_builder().build()))
    }

    /// The viewer of `catalog` over `persisted`, with the suite library behind `suite` and the services of `host`: its
    /// file service answers the theme workspace's picks.
    pub fn with_host(catalog: Catalog, persisted: Persisted, suite: SuiteClient, host: Arc<Host>) -> Self {
        let mut viewer = Viewer::new(catalog, persisted.get());
        viewer.themes.apps = Tracked::new(running_app(&host));
        Gallery {
            viewer,
            persisted,
            follow: SuiteFollow::new(suite, AppId::parse(APP_ID).expect("the app id"), app_defaults()).follows(Follows::Theme),
            library: ThemeLibrary::new(),
            library_host: LibraryHost::new(),
            icons_host: IconsHost::new(),
            app_icons_host: AppIconsHost::new(),
            documents: ThemeDocuments::new(),
            #[cfg(all(not(target_arch = "wasm32"), feature = "dialogs"))]
            panels: None,
            host,
            drafts: None,
            notes: Vec::new(),
            ran_documents: Vec::new(),
            library_refresh: true,
            noted: HashSet::new(),
            command_ran: false,
            command_states: (Arc::default(), Tracked::default()),
            shown_contrast: craft_theme::Contrast::default(),
            menus: Menus::new(),
            copied: None,
            copy_value: false,
            show_about: false,
            #[cfg(not(target_arch = "wasm32"))]
            agents: None,
        }
    }

    /// Opens the theme drafts, in the recovery folder or, on the web, in the browser's storage, and restores the
    /// sessions they hold, without asking.
    fn with_drafts(mut self) -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        let opened = {
            use craft_platform::autosave::{SettingsMode, recovery_dir};
            let Some(dir) = recovery_dir(APP_ID, APP_ID, self.persisted.dir(), SettingsMode::Platform, |name| std::env::var_os(name)) else {
                return self;
            };
            craft_theme_editor::Drafts::open(dir)
        };
        #[cfg(target_arch = "wasm32")]
        let opened = craft_theme_editor::Drafts::open_browser();
        match opened {
            Ok(mut drafts) => {
                for session in drafts.restore(self.host.files()) {
                    // A document with unsaved changes keeps its tab.
                    self.viewer.add_tab(&session.key());
                    self.viewer.themes.sessions.open(session);
                }
                self.drafts = Some(drafts);
            }
            Err(error) => self.notes.push(format!("Theme drafts are not kept: {error}")),
        }
        self
    }

    /// The gallery's model state, read-only.
    pub fn viewer(&self) -> &Viewer {
        &self.viewer
    }

    /// Runs `step` of the theme documents on the gallery's suite, file service, library and sessions, for the shown
    /// document.
    fn documents_step(&mut self, step: impl FnOnce(&mut ThemeDocuments, DocumentCx<'_>) -> DocumentsOutput) -> DocumentsOutput {
        let shown = self.viewer.shown().clone();
        let Viewer { themes, theme_list, .. } = &mut self.viewer;
        let cx = DocumentCx::new(self.follow.client_mut(), self.host.files(), &mut self.library, theme_list, &mut themes.sessions, &shown);
        step(&mut self.documents, cx)
    }

    /// Opens the theme file at `path` as Open does and shows it; whether it is shown. A file that cannot be read gives
    /// a note and no document.
    fn open_theme_file(&mut self, path: &std::path::Path, ctx: &egui::Context) -> bool {
        let opened = self.documents_step(|documents, cx| documents.open_file(path, cx));
        let shown = opened.show.is_some();
        self.take_documents(opened, ctx);
        shown
    }

    /// What a file dropped on the window does: a theme file opens like Open; an app's `sizes.json` loads in the
    /// Developer workspace and is refused elsewhere.
    fn take_dropped(&mut self, file: &OsFile, ctx: &egui::Context) {
        match read_dropped(file, self.viewer.workspace) {
            Dropped::Theme => match &file.path {
                Some(path) => {
                    self.open_theme_file(path, ctx);
                }
                None => self.notes.push(format!("{} has no path here; Open Theme opens files", file.name)),
            },
            Dropped::Sizes(sizes) => {
                self.viewer.set_sizes(sizes);
                // The panels and the window take the new layer in the next pass.
                ctx.request_repaint();
                self.notes.push(format!("Loaded {}", file.name));
            }
            Dropped::Refused(message) => self.notes.push(message),
        }
    }

    /// Shows the document `key`: a theme through the library, a theme file from its session, or, when it is not open,
    /// through the file service. A document that does not open loses its tab; when it was to take a closed document's
    /// place, the suite's default theme shows.
    fn show_document(&mut self, key: SessionKey, ctx: &egui::Context) {
        let Viewer { themes, theme_list, .. } = &mut self.viewer;
        let opened = match &key {
            SessionKey::Theme(id) => self.library.open(self.follow.client(), id, theme_list, &mut themes.sessions),
            file => themes.sessions.get(file).is_some(),
        };
        let shown = match (opened, &key) {
            (true, _) => {
                self.viewer.show(key.clone());
                true
            }
            (false, SessionKey::File(path)) => {
                let opened = self.documents_step(|documents, cx| documents.open_file(path, cx));
                let shown = opened.show.is_some();
                self.take_documents(opened, ctx);
                shown
            }
            (false, _) => false,
        };
        if !shown {
            let _ = self.viewer.close_tab(&key);
            let default = SessionKey::Theme(ThemeId::suite_default());
            if key != default && !self.viewer.open_documents().contains(self.viewer.shown()) {
                self.show_document(default, ctx);
            }
        }
        self.command_ran = true;
        ctx.request_repaint();
    }

    /// Acts on what a document step gave: shows the document it opened or made, keeps its notes for the toasts and
    /// removes the draft records of the documents it saved or dropped.
    fn take_documents(&mut self, out: DocumentsOutput, ctx: &egui::Context) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(control) = self.agents.as_mut().and_then(|agents| agents.control.as_mut()) {
            control.take_landed(&out);
        }
        let DocumentsOutput { show, notes, discarded, closed, .. } = out;
        if let Some(key) = show {
            self.viewer.show(key);
            self.command_ran = true;
            // `frame_input` took the root's environment before this ran, so the change reaches the screen next frame.
            ctx.request_repaint();
        }
        for key in &closed {
            self.command_ran = true;
            if let Some(next) = self.viewer.close_tab(key) {
                self.show_document(next, ctx);
            }
        }
        if !notes.is_empty() {
            self.notes.extend(notes);
            ctx.request_repaint();
        }
        if let Some(drafts) = self.drafts.as_mut() {
            for key in &discarded {
                drafts.discard(key);
            }
        }
    }

    /// Keeps the app-scope command states current: the stories' of the component whose tab is in front, and the theme
    /// document commands' and Undo and Redo's for the shown document. They are built again only when what they read
    /// changed (that component, the shown document, its session's status, the saves in flight), and reach the runtime
    /// as the next frame's input. App-scope command states are one input per frame, so only the stories of the
    /// component shown reach it; the Overview, the Theme dock and a frame with no such tab give none.
    fn follow_command_states(&mut self, ctx: &egui::Context) {
        let Gallery { viewer, documents, host, shown_contrast, .. } = self;
        let (front, shown, sessions) = (front_component(viewer), viewer.shown(), &viewer.themes.sessions);
        let apps = viewer.theme_apps();
        let env = &viewer.env;
        let appearance = viewer.shown_appearance(ctx);
        *shown_contrast = appearance.contrast;
        let key = CommandsKey {
            front,
            shown,
            status: sessions.get(shown).map(ThemeSession::status),
            theme: viewer.themes.status(shown.clone(), appearance),
            base: &viewer.themes.base,
            saves: documents.saves(),
            selection: &viewer.themes.selection,
            app: &viewer.themes.app,
            list: &viewer.theme_list,
            recent: &viewer.recent,
            apps: &apps,
            view: [
                crate::viewer::MODES.name(env.mode),
                crate::viewer::CONTRASTS.name(env.contrast),
                crate::viewer::DENSITIES.name(env.density),
                crate::viewer::TEXT_SIZES.name(env.text_size),
                crate::viewer::preview_name(viewer.preview),
                crate::viewer::workspace_name(viewer.workspace),
            ],
            wear: viewer.show_edits,
            preview: viewer.preview_state.command_key(),
            dock: viewer.shown_dock().revision(),
        };
        let states = derived(ctx, egui::Id::NULL.with("craft-ui-gallery.command-states"), &key, || {
            let browser = &viewer.browser;
            let stories = front
                .into_iter()
                .flat_map(|type_name| browser.catalog.stories_of(type_name).iter().map(|&at| &browser.catalog.entries[at].registration.story));
            let mut states = craft_ui::testing::Story::command_states(stories);
            for command in ThemeCommands::ALL {
                states.set(command, CommandState::new().enabled(documents.is_enabled(command, sessions, shown, host.files())));
            }
            let session = sessions.get(shown);
            states.set(EditCommands::Undo, CommandState::new().enabled(session.is_some_and(ThemeSession::can_undo)));
            states.set(EditCommands::Redo, CommandState::new().enabled(session.is_some_and(ThemeSession::can_redo)));
            let issues = key.theme.map_or(0, |status| status.summary(ctx).issues);
            viewer.themes.command_states(&mut states, shown, &apps, &viewer.theme_list, issues);
            viewer.menu_states(&mut states);
            states
        });
        if !Arc::ptr_eq(&states, &self.command_states.0) {
            *self.command_states.1 = (*states).clone();
            self.command_states.0 = states;
            // `frame_input` takes the new states, in the next frame.
            ctx.request_repaint();
        }
    }

    /// Runs the agents' requests and the host calls of their commands on the window's parts, and acts on what the
    /// document steps they ran gave, as on the window's own.
    #[cfg(not(target_arch = "wasm32"))]
    fn drain_agents(&mut self, ctx: &egui::Context) {
        let Some(mut control) = self.agents.as_mut().and_then(|agents| agents.control.take()) else { return };
        let shown = self.viewer.shown().clone();
        let revision = self.viewer.themes.sessions.get(&shown).map_or(0, ThemeSession::revision);
        let (workspace, preview, env) = (self.viewer.workspace, self.viewer.preview, &self.viewer.env);
        let (mode, contrast) = (crate::viewer::MODES.name(env.mode), crate::viewer::CONTRASTS.name(env.contrast));
        let inspect = move || {
            serde_json::json!({
                "workspace": crate::viewer::workspace_name(workspace),
                "preview": crate::viewer::preview_name(preview),
                "mode": mode,
                "contrast": contrast,
            })
        };
        let Viewer { themes, theme_list, .. } = &mut self.viewer;
        let mut cx = craft_theme_editor::WindowCx::new(
            self.follow.client_mut(),
            self.host.files(),
            &mut self.library,
            theme_list,
            &mut themes.sessions,
            &mut self.documents,
            &mut self.library_host,
            &shown,
        );
        let out = control.drain(ctx, &mut cx, revision, &inspect);
        if let Some(agents) = self.agents.as_mut() {
            agents.control = Some(control);
        }
        self.take_documents(out, ctx);
    }

    /// Shows what the settings and a dropped file have to say, once each, as toasts.
    fn announce(&mut self, ctx: &egui::Context) {
        let drafts = self.drafts.as_mut().and_then(craft_theme_editor::Drafts::take_note);
        let notes = self.persisted.notes().into_iter().chain(std::mem::take(&mut self.notes)).chain(drafts);
        for note in notes {
            if self.noted.insert(note.clone()) {
                toast::post(ctx, &WindowKey::main(), Toast::new(note));
            }
        }
    }
}

/// What the app-scope command states are built from.
#[derive(MemoProps)]
struct CommandsKey<'a> {
    front: Option<&'static str>,
    #[memo_props(hash = "a theme id or a path")]
    shown: &'a SessionKey,
    status: Option<&'a Tracked<SessionStatus>>,
    /// The values the issue count and the base comparison read: the draft, the scope, the sizes and the base.
    theme: Option<ThemeStatus<'a>>,
    base: &'a Tracked<Option<Arc<craft_theme::ThemeDef>>>,
    saves: &'a Tracked<SavesInFlight>,
    selection: &'a Tracked<craft_theme_editor::Selected>,
    app: &'a Tracked<Option<AppId>>,
    list: &'a Tracked<craft_theme_editor::ThemeList>,
    recent: &'a Tracked<Vec<SessionKey>>,
    #[memo_props(hash = "app ids are plain strings")]
    apps: &'a Vec<AppId>,
    /// The saved names of the view values the View menu checks.
    view: [&'static str; 6],
    /// ThemeCraft wears the open draft.
    wear: bool,
    /// The preview's values its View commands check and enable.
    preview: [u8; 9],
    /// The dock the Window menu's items read.
    #[memo_props(hash = "a revision")]
    dock: Revision,
}

/// The app the gallery runs as, which the App icons panel lists with the icon the app ships.
fn running_app(host: &Host) -> Vec<SuiteApp> {
    let shipped = host.app_icon().and_then(AppIconArt::of_source).map(Arc::new);
    let mut apps = SuiteApp::suite();
    if let Ok(id) = AppId::parse(host.app().id) {
        match apps.iter_mut().find(|app| app.id == id) {
            Some(app) => app.shipped = shipped,
            None => apps.push(SuiteApp::new(id, host.app().name, shipped)),
        }
    }
    apps
}

/// The host the gallery's stories and theme workspace use, before its file service is chosen.
fn host_builder() -> craft_host::HostBuilder {
    Host::builder(AppInfo { id: APP_ID, name: "ThemeCraft", version: env!("CARGO_PKG_VERSION") })
        .app_icon(craft_host::AppIconSource::new(include_bytes!("../../assets/app-icon/themecraft.svg")))
}

/// Whether an input event can have changed what a control edits: hover, focus and pointer motion alone cannot, the
/// release or key that ends an edit can.
fn is_edit(event: &egui::Event) -> bool {
    !matches!(event, egui::Event::PointerMoved(_) | egui::Event::MouseMoved(_) | egui::Event::PointerGone | egui::Event::WindowFocused(_))
}

/// What a dropped file holds.
enum Dropped {
    /// A theme file.
    Theme,
    /// An app's `sizes.json`.
    Sizes(AppSizes),
    /// Neither, with what to tell the user.
    Refused(String),
}

/// The content of a dropped file: by its bytes, never its name.
fn read_dropped(file: &OsFile, workspace: Workspace) -> Dropped {
    let bytes = match (&file.bytes, &file.path) {
        (Some(bytes), _) => bytes.to_vec(),
        (None, Some(path)) => match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) => return Dropped::Refused(format!("{}: {error}", file.name)),
        },
        (None, None) => return Dropped::Refused(format!("{}: the file has no content", file.name)),
    };
    if craft_theme::format::parse_shared(&bytes).is_ok() {
        return Dropped::Theme;
    }
    match (parse_sizes(&file.name, &bytes), workspace) {
        (Ok(sizes), Workspace::Developer) => Dropped::Sizes(sizes),
        (Ok(_), _) => Dropped::Refused(format!("{} is an app's sizes file; it loads in the Developer workspace", file.name)),
        (Err(error), Workspace::Developer) => Dropped::Refused(error),
        (Err(_), _) => Dropped::Refused(format!("{} is not a theme file", file.name)),
    }
}

/// The registered name of the component whose tab is in front and selected in the shown workspace's dock.
fn front_component(viewer: &Viewer) -> Option<&'static str> {
    let dock = if viewer.workspace.is_theme() { &viewer.theme_dock } else { &viewer.dock };
    viewer.browser.selected_type().filter(|type_name| dock.layout().panel_state(&PanelId::component(type_name)) == PanelState::Front)
}

/// Gives an open Variants view its centre tab: the front centre tab of the components workspace when the view opens,
/// and the view closes when its tab is no longer in front. The dock layout says which tab is in front, before any body
/// runs.
fn place_variants(viewer: &mut Viewer) {
    let front =
        |panel: &PanelId| matches!(panel, PanelId::Overview | PanelId::Component(_)) && viewer.dock.layout().panel_state(panel) == PanelState::Front;
    let owner = match (&viewer.variants, &viewer.variants_tab) {
        (None, _) => None,
        (Some(_), Some(tab)) if front(tab) => Some(tab.clone()),
        (Some(_), Some(_)) => None,
        (Some(_), None) => viewer.dock.layout().panels().into_iter().find(|panel| front(panel)).cloned(),
    };
    if owner.is_none() {
        viewer.variants = None;
    }
    viewer.variants_tab = owner;
}

/// Undo and Redo of the shown theme's session, while the theme workspace is shown.
fn step_session(cx: &mut BodyCx<'_>, viewer: &mut Viewer, theme: &SessionKey) {
    if !viewer.workspace.is_theme() {
        return;
    }
    let Some(session) = viewer.themes.sessions.get_mut(theme) else { return };
    while let Some(step) = cx.take_step(session.can_undo(), session.can_redo()) {
        session.step(step);
    }
}

/// The roles whose places Highlight Changes outlines in this pass (while it is on, and for a moment after each edit), and
/// the foreground of the pair an Issues row showed, while that pair stays selected. A flash that runs schedules the
/// repaint that ends it.
fn preview_marks(ui: &Ui, viewer: &mut Viewer, appearance: craft_theme::Appearance) -> (Vec<ColorToken>, Option<ColorToken>) {
    if !viewer.workspace.is_theme() {
        return (Vec::new(), None);
    }
    let ctx = ui.ctx();
    let issue = match viewer.themes.selection.get() {
        Selection::Issue(pair) if viewer.issue_shown.as_ref() == Some(pair) => Some(pair.fg),
        _ => {
            viewer.issue_shown = None;
            None
        }
    };
    let key = viewer.shown().clone();
    let now = ui.input(|input| input.time);
    if viewer.themes.sessions.get_mut(&key).is_some_and(ThemeSession::take_edited) {
        viewer.changes_flash.start(now);
    }
    let left = viewer.changes_flash.left(now);
    // A base theme the draft names is the one the Changes panel compares with.
    let base = viewer.themes.sessions.get(&key).and_then(|session| viewer.theme_list.base(session.draft()).map(|base| Arc::clone(&base.theme)));
    let same = match (&*viewer.themes.base, &base) {
        (Some(held), Some(next)) => Arc::ptr_eq(held, next),
        (None, None) => true,
        _ => false,
    };
    if !same {
        *viewer.themes.base = base;
    }
    let changed = if viewer.preview_state.changes || left.is_some() {
        viewer.themes.status(&key, appearance).map(|status| status.changed_roles(ctx).to_vec()).unwrap_or_default()
    } else {
        Vec::new()
    };
    // The flash ends by a repaint of its own, only while it outlines something and nothing else keeps the outlines.
    if let Some(left) = left.filter(|_| !changed.is_empty() && !viewer.preview_state.changes) {
        frame::request_repaint_after(ctx, left);
    }
    (changed, issue)
}

/// What the context bar's legend names while Show Uses outlines something: the role's code and colour, the
/// chosen Used by row, and the places, counted as `RoleUses` counts them. A shown issue's role has its own mark.
fn legend(
    ctx: &egui::Context,
    panels: &ThemePanels<'_>,
    asked: Option<&craft_theme_editor::Outlined>,
    uses: &RoleUses,
    issue: Option<ColorToken>,
) -> Option<Legend> {
    let asked = asked?;
    let outlined: Vec<ColorToken> = [asked.token].into_iter().filter(|role| Some(*role) != issue).collect();
    let token = *outlined.first()?;
    let (code, color) = (token.path().to_owned(), panels.role_value(ctx, token));
    let group = asked.group.as_ref();
    let places = group.map_or_else(|| uses.summary(&outlined).places, |group| uses.group_places(group));
    let mut legend = Legend::new(code, color, places as usize);
    legend.group = group.map(UseGroup::label);
    Some(legend)
}

/// How many roles the section of `app` in the shown theme pins itself, in either mode.
fn pinned_roles(viewer: &Viewer, app: &AppId) -> Option<usize> {
    let overrides = viewer.themes.sessions.get(viewer.shown())?.draft().apps.get(app)?.clone();
    let mut roles = std::collections::BTreeSet::new();
    for pins in [&overrides.pins.light, &overrides.pins.dark] {
        roles.extend(pins.colors.keys().chain(pins.refs.keys()).copied());
    }
    Some(roles.len())
}

/// Applies the look a variants card was used for to the window: each part the look names, and its theme as the next
/// document to show.
fn use_look(look: Look, env: &mut RootEnv, picked_theme: &mut Option<SessionKey>) {
    if let Some(mode) = look.mode {
        env.mode = mode.into();
    }
    if let Some(direction) = look.direction {
        env.direction = direction;
    }
    if let Some(set) = look.set {
        env.values.set(set);
    }
    if let Some(contrast) = look.contrast {
        env.contrast = contrast.into();
    }
    if let Some(density) = look.density {
        env.density = density;
    }
    if let Some(theme) = look.theme {
        *picked_theme = Some(SessionKey::Theme(theme));
    }
}

/// The dock of the shown workspace over the viewer's state.
fn body(ui: &mut Ui, cx: &mut BodyCx<'_>, viewer: &mut Viewer) {
    place_variants(viewer);
    let selected = front_component(viewer).map(PanelId::component);
    let theme = viewer.open_session();
    step_session(cx, viewer, &theme);
    if let Some(url) = viewer.open_url.take() {
        cx.open_url(&url, true);
    }
    viewer.derive_shown_sets(ui.ctx());
    viewer.derive_draft_libraries(ui.ctx());
    let scope = viewer.draft_scope();
    // A removed section or another theme takes the axis back to the base layer.
    let apps = viewer.theme_apps();
    if viewer.themes.app.as_ref().is_some_and(|app| !apps.contains(app)) {
        *viewer.themes.app = None;
    }
    let appearance = viewer.shown_appearance(ui.ctx());
    let rows = viewer.preview_rows();
    let (changed, issue) = preview_marks(ui, viewer, appearance);
    let outlined = viewer.themes.selection.outlined().cloned();
    let traced =
        super::scenes::traces(&viewer.preview_state, viewer.themes.selection.get(), outlined.is_some(), !changed.is_empty() || issue.is_some());
    let picked = viewer.themes.selection.get().part().copied();
    let document = viewer.themes.sessions.get(viewer.shown()).map(|session| session.draft().id.clone());
    let (state_before, preview_before) = (viewer.preview_state.clone(), viewer.preview);
    let scope_app = (*viewer.themes.app).clone();
    let (documents, shown_document) = (viewer.document_tabs(), viewer.shown().clone());
    let suite = (*viewer.themes.apps).clone();
    let app_roles = scope_app.as_ref().and_then(|app| pinned_roles(viewer, app));
    let Viewer {
        env,
        workspace,
        preview,
        preview_state,
        specimens,
        scene_mode,
        browser,
        dock,
        themes,
        theme_list,
        theme_dock,
        developer_dock,
        specs,
        mock,
        variants,
        variants_tab,
        inspect_layers,
        picked_theme,
        ..
    } = viewer;
    let in_theme = workspace.is_theme();
    let dock: &mut Arc<Dock<_>> = match workspace {
        Workspace::Components => dock,
        Workspace::Theme => theme_dock,
        Workspace::Developer => developer_dock,
    };
    let front = |panel: &PanelId| dock.layout().panel_state(panel) == PanelState::Front;
    let inspect = Inspect {
        on: !in_theme && variants.is_none() && front(&PanelId::Inspect),
        front: [Some(PanelId::Overview), selected].into_iter().flatten().filter(|panel| front(panel)).collect(),
    };
    let window = Look {
        mode: Some(appearance.mode),
        direction: Some(env.direction),
        set: Some(env.component_set()),
        theme: Some(env.theme_id().clone()),
        contrast: Some(appearance.contrast),
        density: Some(env.density),
        ..Look::default()
    };
    let variants_in = (*variants).zip(variants_tab.clone()).map(|(axis, tab)| (tab, VariantsIn::new(axis, window)));
    let sides = preview_state.sides(rows.0.clone(), rows.1.clone());
    // The traces, not the records: a value edit or a new layout leaves them, so reading them before the sides show
    // reruns no pass.
    let traces: Vec<_> = sides.iter().filter_map(|side| inspect::traces(ui.ctx(), side.region())).collect();
    let uses = RoleUses::derive(ui.ctx(), &traces);
    let panels = ThemePanels::new(themes, &theme, appearance);
    let roles = panels.highlighted_roles(ui.ctx());
    let legend = legend(ui.ctx(), &panels, outlined.as_ref(), &uses, issue);
    let panels = panels.uses(uses.used_by(&roles)).places(uses.place_counts().clone());
    let mut content = GalleryDock {
        browser,
        inspect,
        layers: inspect_layers,
        variants: variants_in,
        theme: panels,
        themes: theme_list,
        scope,
        preview,
        preview_state,
        rows,
        outlined,
        outlines_cleared: false,
        legend,
        traced,
        picked,
        pick_out: None,
        role_out: None,
        changed,
        issue,
        scope_app,
        apps: apps.clone(),
        suite,
        app_roles,
        specimens,
        document,
        documents,
        shown_document,
        document_out: Vec::new(),
        app: mock,
        scene_mode,
        opened: Vec::new(),
        variants_out: Vec::new(),
    };
    // Component tabs are documents: they close from their ×.
    let config = DockConfig::default().tab_close_buttons(true);
    DockArea::new(
        match workspace {
            Workspace::Components => "Components dock",
            Workspace::Theme => "Theme dock",
            Workspace::Developer => "Developer dock",
        },
        Bind::bound(&mut *dock),
        specs,
        &mut content,
        config,
    )
    .show(ui);
    let GalleryDock { mut opened, variants_out, theme: panels, scope_app, pick_out, role_out, document_out, outlines_cleared, .. } = content;
    let PanelsOutput { sizes, edits, issue, library, icons, app_icons, show_uses, .. } = panels.into_output();
    // Run once the dock is no longer borrowed: Show Uses brings the Inspector to the front.
    let mut show_uses = show_uses;
    if issue.is_some() {
        viewer.issue_shown = issue;
    }
    viewer.themes.library_actions.extend(library);
    viewer.themes.icon_actions.extend(icons);
    viewer.themes.app_icon_actions.extend(app_icons);
    if let Some((token, shows)) = role_out {
        if shows {
            show_uses = Some(craft_theme_editor::ShowUses::Role(token));
        } else {
            viewer.themes.selection.edit(|selected| selected.select(Selection::Role(token)));
            rerun_for_output(ui.ctx(), "the preview's menu selected a role the panels showed");
        }
    }
    if outlines_cleared && viewer.themes.selection.outlined().is_some() {
        viewer.themes.selection.edit(|selected| selected.outline(None));
    }
    if let Some(part) = pick_out {
        viewer.themes.selection.edit(|selected| selected.select(Selection::Part(part)));
        rerun_for_output(ui.ctx(), "the preview picked a part the panels showed");
    }
    // The context bar binds copies of the scope and plain values the panels read earlier in the pass.
    if scope_app != *viewer.themes.app {
        viewer.preview.scope_to(&mut viewer.themes.app, scope_app);
        rerun_for_output(ui.ctx(), "the context bar changed the app scope the panels showed");
    }
    if viewer.preview_state != state_before || viewer.preview != preview_before {
        rerun_for_output(ui.ctx(), "the context bar changed the preview the panels showed");
    }
    // A component opened from the theme workspace's Components preview opens in the Components workspace.
    let to_components = if in_theme { std::mem::take(&mut opened) } else { Vec::new() };
    for type_name in opened {
        let _ = Arc::make_mut(dock).set_visible(PanelId::component(type_name), true, Some(PanelId::Overview), false, |panel| panel.permissions());
    }
    for event in variants_out {
        if let VariantsEvent::Use(look) = event {
            use_look(look, env, picked_theme);
        }
        *variants = None;
    }
    // A closed component tab does not come back from the layout's record of closed panels.
    let component = |panel: &PanelId| matches!(panel, PanelId::Component(_));
    if dock.hidden().iter().any(|(panel, _)| component(panel)) {
        Arc::make_mut(dock).forget_hidden(component);
    }
    if let Some(asked) = show_uses {
        viewer.show_uses(asked);
        rerun_for_output(ui.ctx(), "a Show Uses request changed the selection, the outlines or the Inspector the panels showed");
    }
    if !to_components.is_empty() {
        viewer.workspace = Workspace::Components;
        for type_name in to_components {
            let _ = Arc::make_mut(&mut viewer.dock)
                .set_visible(PanelId::component(type_name), true, Some(PanelId::Overview), false, |panel| panel.permissions());
        }
    }
    for event in document_out {
        match event {
            DocumentTabsEvent::Selected(document) | DocumentTabsEvent::Picked(document) if document != *viewer.shown() => {
                viewer.picked_theme = Some(document);
            }
            DocumentTabsEvent::Reordered { documents, before, .. } => {
                viewer.move_tabs(&documents, before.as_ref());
                rerun_for_output(ui.ctx(), "the Preview's tabs moved");
            }
            _ => {}
        }
    }
    if let Some(sizes) = sizes {
        let before = viewer.themes.sizes.revision();
        viewer.set_sizes(sizes);
        if viewer.themes.sizes.revision() != before {
            rerun_for_output(ui.ctx(), "the App sizes panel changed the layer the dock showed");
        }
    }
    if !edits.is_empty() {
        let before = shown_models(&viewer.themes, &theme);
        viewer.themes.apply(&theme, edits);
        if shown_models(&viewer.themes, &theme) != before {
            rerun_for_output(ui.ctx(), "the theme panels' edits changed the draft the dock showed");
        }
    }
}

/// The revisions of what the dock shows of the session of `theme`: its draft, its live value, its companions' drafts
/// and the refusal.
fn shown_models(themes: &ThemeWorkspace, theme: &SessionKey) -> Option<[Revision; 5]> {
    let session = themes.sessions.get(theme)?;
    Some([
        session.draft().revision(),
        session.live().revision(),
        session.pack().revision(),
        session.app_icons().revision(),
        session.refused().revision(),
    ])
}

/// The theme panels' output changed a model the dock read earlier in this pass (the draft and live value the preview
/// and the panels show, the refusal, the app layer): the pass runs again, so the frame shows the change. The runtime
/// reruns a pass only for a write through a binding something read earlier; the host writes these models by
/// `DerefMut` after the dock, from the panels' outboxes, so it asks itself. The frame's last pass cannot be
/// discarded, and the next frame shows it. The window's root takes the change in the next frame either way: its
/// environment is the frame's input.
fn rerun_for_output(ctx: &egui::Context, reason: &'static str) {
    if frame::discardable(ctx) {
        frame::discard_pass(ctx, reason);
    } else {
        ctx.request_repaint();
    }
}

impl Gallery {
    /// Runs an app command, fired in the window or clicked in the native menu bar. Undo, Redo and Quit, which the
    /// runtime runs when they fire in the window, are run by the native bar's caller.
    fn run_command(&mut self, command: &CommandRef) {
        if let Some(command) = GalleryCommands::from_ref(command) {
            self.command_ran = true;
            self.viewer.run(command);
        } else if let Some(theme_command) = ThemeCommands::from_ref(command) {
            // `logic`, later in the same frame, acts on what it gave and opens the dialogs it asks for.
            let out = match ThemeCommands::document(command).filter(|_| theme_command == ThemeCommands::Close) {
                Some(key) => self.documents_step(|documents, cx| documents.close(key, cx)),
                None => self.documents_step(|documents, cx| documents.run(theme_command, cx)),
            };
            self.ran_documents.push(out);
        } else if let Some(scope @ (WorkspaceCommands::Scope | WorkspaceCommands::ScopeAll)) = WorkspaceCommands::from_ref(command) {
            // The scope and the scene it shows change together.
            let app = if scope == WorkspaceCommands::Scope { WorkspaceCommands::app_of(command) } else { None };
            self.viewer.preview.scope_to(&mut self.viewer.themes.app, app);
        } else if WorkspaceCommands::from_ref(command).is_some() {
            let shown = self.viewer.shown().clone();
            self.copied = self.viewer.themes.run(command, &shown, self.shown_contrast).or(self.copied.take());
            if WorkspaceCommands::from_ref(command) == Some(WorkspaceCommands::Find) {
                self.viewer.show_panel(PanelId::Roles);
            }
        } else if EditCommands::from_ref(command) == Some(EditCommands::Copy) {
            // No text part took the copy: `logic` copies the selected value's hex, in the mode shown.
            self.copy_value = true;
        } else if HelpCommand::from_command(command) == Some(HelpCommand::About) {
            self.show_about = true;
        } else if let Some(url) = help_url(command) {
            self.viewer.open_url = Some(url);
        } else if self.viewer.run_menu(command) {
            self.command_ran = true;
        }
    }

    /// The native menu bar's frame: its clicks run as window-bar clicks; Undo, Redo and Quit, which the runtime runs
    /// only for fired commands, are run here.
    fn native_menus(&mut self, ctx: &egui::Context) {
        let modal = WindowDialogs::of(ctx, &WindowKey::main()).with(|host| host.shows_modal());
        let clicks = self.menus.native_frame(ctx, modal, &self.command_states.1);
        for command in clicks {
            if QuitCommand::from_ref(&command).is_some() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                continue;
            }
            let step = match EditCommands::from_ref(&command) {
                Some(EditCommands::Undo) => Some(craft_behavior::edit_history::Step::Undo),
                Some(EditCommands::Redo) => Some(craft_behavior::edit_history::Step::Redo),
                _ => None,
            };
            match step {
                Some(step) => {
                    let shown = self.viewer.shown().clone();
                    if let Some(session) = self.viewer.themes.sessions.get_mut(&shown) {
                        session.step(step);
                    }
                }
                None => self.run_command(&command),
            }
            ctx.request_repaint();
        }
    }

    /// The lists the menus show: the shown theme's apps and the recent documents, named as the Theme select names them.
    fn menu_lists(&self) -> MenuLists {
        let viewer = &self.viewer;
        let recent = viewer.recent.iter().map(|document| (RecentCommands::open(document), viewer.document_name(document))).collect();
        MenuLists { apps: viewer.theme_apps(), recent }
    }
}

impl ShellApp for Gallery {
    fn frame_input(&mut self) -> FrameInput {
        FrameInput::new(self.viewer.env.clone()).commands(CommandInput::new().states(&self.command_states.1)).host(Arc::clone(&self.host))
    }

    fn output(&mut self, output: FrameOutput) {
        for fired in output.fired {
            if self.viewer.hold_preview(&fired) {
                self.command_ran = true;
                continue;
            }
            self.run_command(&fired.command);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn opened(&mut self, ctx: &egui::Context, requests: Vec<Intake>) {
        for request in requests {
            if let Intake::Open(paths) = request {
                self.viewer.workspace = Workspace::Theme;
                for path in paths {
                    self.open_theme_file(&path, ctx);
                }
            }
        }
    }

    fn logic(&mut self, ctx: &egui::Context) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(agents) = self.agents.as_mut() {
            agents.sync(&self.viewer.agents, ctx);
        }
        let asked = match self.viewer.take_shown_sets() {
            Some(sets) => {
                self.follow.client_mut().set_shown(sets);
                true
            }
            None => false,
        };
        // The root shows the followed theme, and the open draft over it while the preview wears it: the follow
        // applies first, and `sync_root` puts the draft after it at the end of the pass. The gallery applies the
        // follow itself because the driver applies to the frame's copy of the root, which the draft must override.
        self.follow.sync();
        if !self.viewer.wears_draft() {
            self.follow.apply(ctx, &mut self.viewer.env);
        }
        let shown = self.viewer.shown().clone();
        let Viewer { themes, theme_list, wanted_theme, .. } = &mut self.viewer;
        let held = Held::new(theme_list, &mut themes.sessions, wanted_theme, &shown);
        let synced = self.library.sync(self.follow.client_mut(), held);
        if synced.synced {
            let Viewer { themes, .. } = &mut self.viewer;
            let packs = IconPacks::follow(&themes.icon_packs, self.follow.client().snapshot().active_packs.iter().map(|record| &record.pack));
            if !Arc::ptr_eq(&packs, &*themes.icon_packs) {
                *themes.icon_packs = Arc::clone(&packs);
            }
            let sets = AppIconSets::follow(&themes.app_icon_sets, self.follow.client().snapshot().active_app_icons.iter().map(|record| &record.set));
            if !Arc::ptr_eq(&sets, &*themes.app_icon_sets) {
                *themes.app_icon_sets = Arc::clone(&sets);
            }
        }
        // The shown session takes the library pack and app-icon set its draft names once the suite has loaded them: when
        // a snapshot arrives, and when the draft names other sets (the snapshot may hold them already).
        if (synced.synced || asked)
            && let Some(session) = self.viewer.themes.sessions.get_mut(&shown)
            && session.take_library_sets(self.follow.client().snapshot())
        {
            ctx.request_repaint();
        }
        if synced.synced && self.follow.client().snapshot().listed {
            self.viewer.drop_unlisted_tabs();
        }
        if let Some(root) = synced.show {
            self.viewer.show(SessionKey::Theme(root));
            // `frame_input` took the root's environment before this ran, so the change reaches the screen next frame.
            ctx.request_repaint();
        }
        for id in &synced.discarded {
            if let Some(drafts) = self.drafts.as_mut() {
                drafts.discard(id);
            }
        }
        self.notes.extend(synced.note);
        let mut library_changed = synced.synced || std::mem::take(&mut self.library_refresh);
        for action in std::mem::take(&mut self.viewer.themes.library_actions) {
            library_changed = true;
            let sessions = &self.viewer.themes.sessions;
            let unsaved = |id: &ThemeId| match sessions.get(id) {
                Some(session) if session.is_dirty() && SessionKey::Theme(id.clone()) == shown => Unsaved::Shown,
                Some(session) if session.is_dirty() => Unsaved::Hidden,
                _ => Unsaved::No,
            };
            if let Some(id) = self.library_host.run(action, self.follow.client_mut(), &unsaved) {
                self.viewer.picked_theme = Some(SessionKey::Theme(id));
                ctx.request_repaint();
            }
        }
        let deleted = self.library_host.poll(self.follow.client());
        library_changed |= !deleted.is_empty();
        if library_changed {
            let Viewer { themes, theme_list, .. } = &mut self.viewer;
            self.library_host.refresh(&mut themes.library, self.follow.client(), theme_list);
        }
        let files = self.host.files();
        for action in std::mem::take(&mut self.viewer.themes.icon_actions) {
            self.icons_host.run(action, files, &mut self.viewer.themes, &shown);
        }
        self.icons_host.poll(files, &mut self.viewer.themes);
        for action in std::mem::take(&mut self.viewer.themes.app_icon_actions) {
            self.app_icons_host.run(action, files, &mut self.viewer.themes, &shown);
        }
        self.app_icons_host.poll(files, &mut self.viewer.themes);
        for out in std::mem::take(&mut self.ran_documents) {
            self.take_documents(out, ctx);
        }
        let polled = self.documents_step(|documents, cx| documents.poll(cx));
        self.take_documents(polled, ctx);
        // The documents' dialogs and the file service's own (replace questions, the fallback chooser) run on the
        // window's dialog host, which the shell runs after the body.
        let dialogs = WindowDialogs::of(ctx, &WindowKey::main());
        let mut outcome = DialogOutcome::default();
        let answered = dialogs.with(|host| {
            #[cfg(all(not(target_arch = "wasm32"), feature = "dialogs"))]
            if let Some(panels) = self.panels.as_mut() {
                panels.pump_with(host, None::<&eframe::Frame>);
            }
            if std::mem::take(&mut self.show_about) {
                host.open(HostedAbout::new(about_info(), Credits::default()));
            }
            if let Some(url) = host.get_mut::<HostedAbout>().and_then(HostedAbout::take_link) {
                self.viewer.open_url = Some(url);
            }
            outcome = self.library_host.on_dialog_host(host, self.follow.client());
            self.documents_step(|documents, cx| documents.on_dialog_host(host, ctx, cx))
        });
        self.take_documents(answered, ctx);
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(control) = self.agents.as_mut().and_then(|agents| agents.control.as_mut()) {
            control.take_deletes(&deleted, outcome.declined.as_ref());
        }
        #[cfg(target_arch = "wasm32")]
        let _ = deleted;
        if outcome.sent {
            self.library_refresh = true;
            ctx.request_repaint();
        }
        if outcome.save_as {
            self.run_command(&ThemeCommands::SaveAs.into());
        }
        if std::mem::take(&mut self.copy_value) {
            let (shown, mode) = (self.viewer.shown().clone(), self.viewer.env.appearance(ctx).mode);
            self.copied = self.viewer.themes.copy(&shown, mode).or(self.copied.take());
        }
        if let Some(text) = self.copied.take()
            && let Err(error) = ClipboardHandle::of(ctx).offer(&[ClipItem::Text(text.into())])
        {
            self.notes.push(format!("Nothing was copied: {error}"));
        }
        if let Some(path) = self.viewer.wanted_file.take()
            && !self.open_theme_file(&path, ctx)
        {
            self.notes.push(format!("The theme file {} is not open; showing the default theme", path.display()));
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.drain_agents(ctx);
    }

    fn tick(&mut self, now: Instant) -> Option<Instant> {
        let (mut deadline, merged) = self.persisted.tick(now);
        if let Some(settings) = merged {
            self.viewer.take_shared(&settings);
            // The merge took the other writer's values for this window's own state too; the window's go back to the
            // store, so the next save and the save at quit write them.
            if self.persisted.set(GallerySettings::of(&self.viewer)) {
                deadline = self.persisted.tick(now).0;
            }
        }
        let drafts = self.drafts.as_mut().and_then(|drafts| drafts.tick(now, &self.viewer.themes.sessions, self.host.jobs()));
        deadline.into_iter().chain(drafts).min()
    }

    fn close_requested(&mut self) -> CloseDecision {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(control) = self.agents.as_mut().and_then(|agents| agents.control.as_mut()) {
            control.close();
        }
        self.persisted.save();
        if let Some(drafts) = self.drafts.as_mut() {
            drafts.flush(&self.viewer.themes.sessions);
        }
        CloseDecision::Close
    }

    fn ui(&mut self, ui: &mut Ui) {
        self.native_menus(ui.ctx());
        let lists = self.menu_lists();
        self.menus.follow(lists);
        let in_theme = self.viewer.workspace.is_theme();
        let shell = |ui: &mut Ui, window: &mut Window<'_>| {
            // The OS window shows the string the title bar shows.
            let window_title = status::title(window.viewer).text().to_owned();
            let shell = AppShell::new(WindowKey::main()).window_title(window_title).title_bar(
                |_| None,
                |ui, _, window: &mut Window<'_>| {
                    let title = status::title(window.viewer);
                    let viewer = &mut *window.viewer;
                    TitleBar::new().show_titled(ui, title, |ui, _| window.menus.show(ui), |ui, _| workspace_switch(ui, viewer));
                },
            );
            // The theme workspace has no options bar; the developer workspace's has two rows, so its slot is as tall as them.
            let shell = match window.viewer.workspace {
                Workspace::Theme => shell,
                Workspace::Developer => shell.options_bar_by_content(true, |_| None, |ui, _, window: &mut Window<'_>| options_bar(ui, window.viewer)),
                Workspace::Components => shell.options_bar(true, |_| None, |ui, _, window: &mut Window<'_>| options_bar(ui, window.viewer)),
            };
            let shell = if window.viewer.workspace.is_theme() {
                shell.status(true, |_| None, |ui, _, window: &mut Window<'_>| status::bar(ui, window.viewer))
            } else {
                shell
            };
            shell.body_label("Gallery").body(|ui, cx, window: &mut Window<'_>| body(ui, cx, window.viewer)).show(ui, window);
        };
        let prompt = self.viewer.workspace.drop_prompt();
        let mut window = Window { viewer: &mut self.viewer, menus: &mut self.menus };
        let dropped = if in_theme {
            // Positional, so a drop target under the pointer (the Icons panel's) takes its files first.
            DropVeil::new(prompt).positional().show_with_files(ui, |ui, _| shell(ui, &mut window)).dropped.clone()
        } else {
            shell(ui, &mut window);
            None
        };
        if let Some(file) = dropped.as_ref().and_then(|dropped| dropped.files.first()) {
            self.take_dropped(file, ui.ctx());
        }
        if let Some(key) = self.viewer.picked_theme.take() {
            self.show_document(key, ui.ctx());
        }
        // The root holds the open draft while the toggle is on: an edit of this pass shows in the next one.
        if self.viewer.sync_root() {
            ui.ctx().request_repaint();
        }
        self.follow_command_states(ui.ctx());
        self.announce(ui.ctx());
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(control) = self.agents.as_mut().and_then(|agents| agents.control.as_mut()) {
            let shown = self.viewer.shown();
            let revision = self.viewer.themes.sessions.get(shown).map_or(0, ThemeSession::revision);
            control.after_pass(ui.ctx(), shown, revision);
        }
        // The controls change the viewer only on input, and a command only in `output`: a pass with neither has
        // nothing new to save.
        let edited = std::mem::take(&mut self.command_ran) || ui.ctx().input(|input| input.events.iter().any(is_edit));
        if edited && self.persisted.set(GallerySettings::of(&self.viewer)) {
            // The pass after a change ticks the store, which names when the save is due.
            ui.ctx().request_repaint();
        }
    }
}

/// The Theme | Gallery switch at the end of the title bar: the same choice as View › Workspace. The Developer workspace
/// is a Theme workspace, so Theme stays chosen in it.
pub fn workspace_switch(ui: &mut Ui, viewer: &mut Viewer) {
    let entries = [Entry::new(Workspace::Theme, "Theme"), Entry::new(Workspace::Components, "Gallery")];
    let mut chosen = if viewer.workspace.is_theme() { Workspace::Theme } else { Workspace::Components };
    Segmented::new("Workspace", Bind::bound(&mut chosen), &entries).show(ui);
    if chosen.is_theme() != viewer.workspace.is_theme() {
        viewer.workspace = chosen;
    }
}
