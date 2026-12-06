//! The viewer's window: the shell with the options bar over the dock of the shown workspace, and the settings it keeps.

use super::card::Look;
use super::dock::GalleryDock;
use super::inspect::Inspect;
use super::options::options_bar;
use super::persist::Persisted;
use super::variants::{VariantsEvent, VariantsIn};
use crate::viewer::{Catalog, GalleryCommands, GallerySettings, PanelId, Viewer, Workspace};
use craft_behavior::dock::{PanelState, Workspace as Dock};
use craft_host::{AppInfo, Host};
use craft_settings::Settings;
use craft_theme::{AppSizes, ThemeId};
use craft_theme_editor::{Held, PanelsOutput, SessionKey, ThemeLibrary, ThemePanels, ThemeWorkspace, parse_sizes};
use craft_theme_store::{SuiteClient, SuiteDir, SuiteWatch};
use craft_ui::contract::{Bind, BodyCx, CommandSet as _, Revision, Tracked};
use craft_ui::docking::DockConfig;
use craft_ui::patterns::dock::DockArea;
use craft_ui::popover::DropVeil;
use craft_ui::runtime::commands::Commands as _;
use craft_ui::runtime::commands::{CommandInput, CommandStates};
use craft_ui::runtime::drag::OsFile;
use craft_ui::runtime::env::WindowKey;
use craft_ui::runtime::frame::{self, FrameInput, FrameOutput};
use craft_ui::runtime::toast::{self, Toast};
use craft_ui::shell::AppShell;
use craft_ui::shell::app::ShellApp;
use craft_ui::shell::embed::CloseDecision;
use egui::Ui;
use std::collections::HashSet;
use std::sync::Arc;
use web_time::Instant;

/// The app id the gallery's settings, recovery folder and host share.
const APP_ID: &str = <GallerySettings as Settings>::APP_ID;

/// The viewer as the root window's app.
pub struct Gallery {
    viewer: Viewer,
    persisted: Persisted,
    /// The services the stories and the theme workspace's background work use.
    host: Arc<Host>,
    /// The theme drafts kept across runs; none on the web and in tests.
    #[cfg(not(target_arch = "wasm32"))]
    drafts: Option<craft_theme_editor::Drafts>,
    /// The suite library behind the Theme select.
    suite: SuiteClient,
    library: ThemeLibrary,
    /// What came of the files last dropped on the theme workspace, or of opening a library theme.
    drop_note: Option<String>,
    /// The notes already shown as toasts.
    noted: HashSet<String>,
    /// A command changed the viewer since the settings were last compared.
    command_ran: bool,
    /// The app-scope command states of the front component's stories, and that component: rebuilt only when another
    /// component comes to the front, so an idle frame keeps one revision.
    command_states: (Option<&'static str>, Tracked<CommandStates>),
}

impl Gallery {
    /// The viewer of the stories linked into the binary, in the state the gallery's settings hold, with the theme
    /// drafts an earlier run left, over the suite folder. A change in the folder repaints the window through `ctx`.
    pub fn open(ctx: &egui::Context) -> Self {
        let ctx = ctx.clone();
        let suite = SuiteClient::new(SuiteWatch::start(SuiteDir::resolve(false), move || ctx.request_repaint()));
        let gallery = Gallery::new(Catalog::linked(), Persisted::open(), suite);
        #[cfg(not(target_arch = "wasm32"))]
        let gallery = gallery.with_drafts();
        gallery
    }

    /// The viewer of `catalog` over `persisted`, with the suite library behind `suite`.
    pub fn new(catalog: Catalog, persisted: Persisted, suite: SuiteClient) -> Self {
        let viewer = Viewer::new(catalog, persisted.get());
        let host = Arc::new(Host::builder(AppInfo { id: APP_ID, name: "craft-ui stories", version: env!("CARGO_PKG_VERSION") }).build());
        Gallery {
            viewer,
            persisted,
            suite,
            library: ThemeLibrary::new(),
            host,
            #[cfg(not(target_arch = "wasm32"))]
            drafts: None,
            drop_note: None,
            noted: HashSet::new(),
            command_ran: false,
            command_states: (None, Tracked::default()),
        }
    }

    /// Opens the recovery folder's theme drafts and restores the sessions they hold, without asking.
    #[cfg(not(target_arch = "wasm32"))]
    fn with_drafts(mut self) -> Self {
        use craft_platform::autosave::{SettingsMode, recovery_dir};
        let Some(dir) = recovery_dir(APP_ID, APP_ID, self.persisted.dir(), SettingsMode::Platform, |name| std::env::var_os(name)) else {
            return self;
        };
        match craft_theme_editor::Drafts::open(dir) {
            Ok(mut drafts) => {
                for session in drafts.restore(self.host.files()) {
                    self.viewer.themes.sessions.open(session);
                }
                self.drafts = Some(drafts);
            }
            Err(error) => self.drop_note = Some(format!("Theme drafts are not kept: {error}")),
        }
        self
    }

    /// The gallery's model state, read-only.
    pub fn viewer(&self) -> &Viewer {
        &self.viewer
    }

    /// Shows what the settings and a dropped file have to say, once each, as toasts.
    fn announce(&mut self, ctx: &egui::Context) {
        #[cfg(not(target_arch = "wasm32"))]
        let drafts = self.drafts.as_mut().and_then(craft_theme_editor::Drafts::take_note);
        #[cfg(target_arch = "wasm32")]
        let drafts = None;
        let notes = self.persisted.notes().into_iter().chain(self.drop_note.take()).chain(drafts);
        for note in notes {
            if self.noted.insert(note.clone()) {
                toast::post(ctx, &WindowKey::main(), Toast::new(note));
            }
        }
    }
}

/// Whether an input event can have changed what a control edits: hover, focus and pointer motion alone cannot, the
/// release or key that ends an edit can.
fn is_edit(event: &egui::Event) -> bool {
    !matches!(event, egui::Event::PointerMoved(_) | egui::Event::MouseMoved(_) | egui::Event::PointerGone | egui::Event::WindowFocused(_))
}

/// The app layer a dropped `sizes.json` holds.
fn read_dropped(file: &OsFile) -> Result<AppSizes, String> {
    let bytes = match (&file.bytes, &file.path) {
        (Some(bytes), _) => bytes.to_vec(),
        (None, Some(path)) => std::fs::read(path).map_err(|error| format!("{}: {error}", file.name))?,
        (None, None) => return Err(format!("{}: the file has no content", file.name)),
    };
    parse_sizes(&file.name, &bytes)
}

/// The registered name of the component whose tab is in front and selected in the shown workspace's dock.
fn front_component(viewer: &Viewer) -> Option<&'static str> {
    let dock = if viewer.workspace == Workspace::Theme { &viewer.theme_dock } else { &viewer.dock };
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
fn step_session(cx: &mut BodyCx<'_>, viewer: &mut Viewer, theme: &ThemeId) {
    if viewer.workspace != Workspace::Theme {
        return;
    }
    let Some(session) = viewer.themes.sessions.get_mut(theme) else { return };
    while let Some(step) = cx.take_step(session.can_undo(), session.can_redo()) {
        session.step(step);
    }
}

/// The dock of the shown workspace over the viewer's state.
fn body(ui: &mut Ui, cx: &mut BodyCx<'_>, viewer: &mut Viewer) {
    place_variants(viewer);
    let selected = front_component(viewer).map(PanelId::component);
    let theme = viewer.open_session();
    step_session(cx, viewer, &theme);
    let scope = viewer.draft_scope();
    // A removed section or another theme takes the axis back to the base layer.
    let apps = viewer.theme_apps();
    if viewer.app.as_ref().is_some_and(|app| !apps.contains(app)) {
        viewer.app = None;
    }
    let Viewer {
        env,
        workspace,
        preview,
        scene_mode,
        components,
        browser,
        dock,
        themes,
        theme_list,
        theme_dock,
        specs,
        mock,
        variants,
        variants_tab,
        inspect_layers,
        picked_theme,
        app,
        ..
    } = viewer;
    let appearance = env.appearance(ui.ctx());
    let in_theme = *workspace == Workspace::Theme;
    let dock: &mut Arc<Dock<_>> = if in_theme { theme_dock } else { dock };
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
    let mut content = GalleryDock {
        browser,
        inspect,
        layers: inspect_layers,
        variants: variants_in,
        theme: match app.as_ref() {
            Some(app) => ThemePanels::new(themes, &theme, appearance).app(app),
            None => ThemePanels::new(themes, &theme, appearance),
        },
        themes: theme_list,
        scope,
        preview: *preview,
        app: mock,
        scene_mode,
        components,
        opened: Vec::new(),
        variants_out: Vec::new(),
    };
    // Component tabs are documents: they close from their ×.
    let config = DockConfig::default().tab_close_buttons(true);
    DockArea::new(if in_theme { "Theme dock" } else { "Components dock" }, Bind::bound(&mut *dock), specs, &mut content, config).show(ui);
    let GalleryDock { mut opened, variants_out, theme: panels, .. } = content;
    let PanelsOutput { sizes, edits, appearance, .. } = panels.into_output();
    if let Some(shown) = appearance {
        env.mode = shown.mode.into();
        env.contrast = shown.contrast.into();
        env.density = shown.size;
        *app = shown.app.filter(|shown| apps.contains(shown));
    }
    // A component opened from the theme workspace's Components preview opens in the Components workspace.
    let to_components = if in_theme { std::mem::take(&mut opened) } else { Vec::new() };
    for type_name in opened {
        let _ = Arc::make_mut(dock).set_visible(PanelId::component(type_name), true, Some(PanelId::Overview), false, |panel| panel.permissions());
    }
    for event in variants_out {
        if let VariantsEvent::Use(look) = event {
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
                *picked_theme = Some(theme);
            }
        }
        *variants = None;
    }
    // A closed component tab does not come back from the layout's record of closed panels.
    let component = |panel: &PanelId| matches!(panel, PanelId::Component(_));
    if dock.hidden().iter().any(|(panel, _)| component(panel)) {
        Arc::make_mut(dock).forget_hidden(component);
    }
    if !to_components.is_empty() {
        viewer.workspace = Workspace::Components;
        for type_name in to_components {
            let _ = Arc::make_mut(&mut viewer.dock)
                .set_visible(PanelId::component(type_name), true, Some(PanelId::Overview), false, |panel| panel.permissions());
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

/// The revisions of what the dock shows of the session of `theme`: its draft, its live value and the refusal.
fn shown_models(themes: &ThemeWorkspace, theme: &ThemeId) -> Option<(Revision, Revision, Revision)> {
    let session = themes.sessions.get(theme)?;
    Some((session.draft().revision(), session.live().revision(), session.refused().revision()))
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

impl ShellApp for Gallery {
    fn frame_input(&mut self) -> FrameInput {
        // App-scope command states are one input per frame, so only the stories of the component shown reach it; the
        // Overview, the Theme dock and a frame with no such tab give none.
        let browser = &self.viewer.browser;
        let front = front_component(&self.viewer);
        if front != self.command_states.0 {
            let stories = front
                .into_iter()
                .flat_map(|type_name| browser.catalog.stories_of(type_name).iter().map(|&at| &browser.catalog.entries[at].registration.story));
            self.command_states = (front, Tracked::new(craft_ui::testing::Story::command_states(stories)));
        }
        FrameInput::new(self.viewer.env.clone()).commands(CommandInput::new().states(&self.command_states.1)).host(Arc::clone(&self.host))
    }

    fn output(&mut self, output: FrameOutput) {
        for fired in output.fired {
            if let Some(command) = GalleryCommands::from_ref(&fired.command) {
                self.command_ran = true;
                self.viewer.run(command);
            }
        }
    }

    fn logic(&mut self, ctx: &egui::Context) {
        let Viewer { env, themes, theme_list, wanted_theme, .. } = &mut self.viewer;
        let shown = SessionKey::from(env.theme_id());
        let held = Held::new(theme_list, &mut themes.sessions, wanted_theme, &shown);
        let synced = self.library.sync(&mut self.suite, held);
        if let Some(show) = synced.show {
            show.apply(env);
            self.viewer.root_replaced();
            // `frame_input` took the root's environment before this ran, so the change reaches the screen next frame.
            ctx.request_repaint();
        }
        #[cfg(not(target_arch = "wasm32"))]
        for id in &synced.discarded {
            if let Some(drafts) = self.drafts.as_mut() {
                drafts.discard(id);
            }
        }
        if let Some(note) = synced.note {
            self.drop_note = Some(note);
        }
    }

    fn tick(&mut self, now: Instant) -> Option<Instant> {
        let (deadline, merged) = self.persisted.tick(now);
        if let Some(settings) = merged {
            self.viewer.restore(&settings);
        }
        #[cfg(not(target_arch = "wasm32"))]
        let deadline = {
            let drafts = self.drafts.as_mut().and_then(|drafts| drafts.tick(now, &self.viewer.themes.sessions, self.host.jobs()));
            deadline.into_iter().chain(drafts).min()
        };
        deadline
    }

    fn close_requested(&mut self) -> CloseDecision {
        self.persisted.save();
        CloseDecision::Close
    }

    fn ui(&mut self, ui: &mut Ui) {
        let in_theme = self.viewer.workspace == Workspace::Theme;
        let shell = |ui: &mut Ui, viewer: &mut Viewer| {
            AppShell::new(WindowKey::main())
                .options_bar(true, |_| None, |ui, _, viewer: &mut Viewer| options_bar(ui, viewer))
                .body_label("Gallery")
                .body(body)
                .show(ui, viewer);
        };
        let dropped = if in_theme {
            let viewer = &mut self.viewer;
            DropVeil::new("Drop an app's sizes.json to load it").show_with_files(ui, |ui, _| shell(ui, viewer)).dropped.clone()
        } else {
            shell(ui, &mut self.viewer);
            None
        };
        if let Some(file) = dropped.as_ref().and_then(|dropped| dropped.files.first()) {
            self.drop_note = Some(match read_dropped(file) {
                Ok(sizes) => {
                    self.viewer.set_sizes(sizes);
                    // The panels and the window take the new layer in the next pass.
                    ui.ctx().request_repaint();
                    format!("Loaded {}", file.name)
                }
                Err(message) => message,
            });
        }
        if let Some(id) = self.viewer.picked_theme.take() {
            let Viewer { env, themes, theme_list, .. } = &mut self.viewer;
            if let Some(show) = self.library.open(&self.suite, &id, theme_list, &mut themes.sessions) {
                show.apply(env);
                self.viewer.root_replaced();
            }
            ui.ctx().request_repaint();
        }
        // The root holds the open draft while the toggle is on: an edit of this pass shows in the next one.
        if self.viewer.sync_root() {
            ui.ctx().request_repaint();
        }
        self.announce(ui.ctx());
        // The controls change the viewer only on input, and a command only in `output`: a pass with neither has
        // nothing new to save.
        let edited = std::mem::take(&mut self.command_ran) || ui.ctx().input(|input| input.events.iter().any(is_edit));
        if edited && self.persisted.set(GallerySettings::of(&self.viewer)) {
            // The pass after a change ticks the store, which names when the save is due.
            ui.ctx().request_repaint();
        }
    }
}
