//! `runtime::install`: adds the runtime plugin once and sets the egui options the runtime owns.

use crate::runtime::egui::{clipboard, files, input, output, plugin};
use crate::runtime::env::{self, SystemReader, system};
use crate::runtime::pen::PenSource;
use crate::runtime::{commands, frame, pen, windows};
use crate::style::{DuplicateStyle, StyleReplacements};
use craft_behavior::placement::Placement;
use craft_host::Jobs;
use craft_host::target::{Backend, Os, Runtime, ShellInfo};
use craft_window::policy::Decision;
use craft_window::restore::Store;
use craft_window::system::WindowSystem;
use egui::Context;

use std::sync::{Arc, Mutex};

/// The longest install waits for the system reader's first answer ([`SystemReader::wait_first`]).
const FIRST_ANSWER: std::time::Duration = std::time::Duration::from_secs(1);

/// Opens one URL with the system's handler; an error says why it could not.
pub type LinkOpener = Arc<dyn Fn(&str) -> Result<(), String> + Send + Sync>;

/// What `install` takes.
#[non_exhaustive]
pub struct InstallSpec {
    /// The platform and what it offers; `runtime::windows` owns it from install on.
    pub shell_info: ShellInfo,
    /// The OS services the window host reads in `set_input`.
    pub window_system: Arc<dyn WindowSystem>,
    /// Where viewport mounts keep their window placement; none keeps placement in memory only.
    pub placement: Option<Arc<Mutex<Store>>>,
    /// The end hook's ghost-layer painter, called once per pass. The runtime names no contract type, so it
    /// holds an erased function; `craft_ui::install` fills it with the overlay host's painter.
    pub frame_layers: Option<fn(&Context)>,
    /// The app's style replacements, frozen at install.
    pub looks: StyleReplacements,
    /// The frame decided for the root window; `runtime::windows` takes its chrome and captions and keeps the
    /// caption layout current on focus gain.
    pub frame: Option<Decision>,
    /// The saved placement the root window was opened at, as `place` gave it: `shell::app::run` sets the one
    /// `native_options` opens the window at, and an app that builds its root window from the placement store itself
    /// sets the one it used. Once the window shows, the runtime finishes the restore where the platform did not: on
    /// X11, where the window manager ignores a maximize asked of the hidden window, it maximizes the window again.
    /// `None`: the root window opened at the app's defaults.
    pub restored: Option<Placement>,
    /// Where the root's `System` choices read the OS's appearance. `new` gives a reader with no desktop watcher,
    /// which answers only the colour scheme egui's integration reports; a host passes one it started. Install waits
    /// for a started reader's first answer, at most a second, so the first frame is drawn with it.
    pub system: SystemReader,
    /// The modifiers the wheel zooms and scrolls sideways with, written to egui's input options at install.
    pub wheel: WheelModifiers,
    /// The app id every OS window carries (dock icon, Wayland compositor rules); empty carries none.
    pub app_id: String,
    /// The tablet readings the pointer feed pairs with each pointer move; none reports no pen.
    pub pen: Option<PenSource>,
    /// Whether the stories' command sets (`#[command(story)]`) load: the gallery and the story fixtures show
    /// stories, an app does not, so a story's keys never reach an app's keymap.
    pub stories: bool,
    /// The clipboard the host installs (system, browser event, memory); without one the runtime uses
    /// `Clipboard::new(EguiClipboard)`.
    pub clipboard: Option<craft_platform::clipboard::Clipboard>,
    /// Where the context's background work (document faces, texture loads) runs while no host is installed; none
    /// runs it on `craft_host::default_jobs()`. A host's jobs come first.
    pub jobs: Option<Arc<dyn Jobs>>,
    /// On wasm32, carry a dropped file the page can read only asynchronously by reference (`OsFile::handle`) instead of
    /// reading its whole content. Without it every app keeps the byte read.
    pub drops_by_reference: bool,
    /// Whether the app runs eframe's windowless root (`RootViewportMode::Windowless`): the root has no OS window, and
    /// every window the app shows, its documents included, is a child. See `docs/craft-framework.md` 2.2.
    pub windowless_root: bool,
    /// Where a native build opens URLs: the `OpenUrl` commands a pass asks egui for, and the `OpenRequest::Url`s
    /// (`Cx::open_url`) that `open::run` opens. Only `http`, `https` and `mailto` URLs reach it. None leaves the
    /// `OpenUrl` commands in the output for the integration, which opens nothing when eframe is built without its
    /// `links` feature, and has `open::run` open its URLs with `craft_platform::open::open_external`. The browser
    /// build leaves them to the integration and the browser either way.
    pub links: Option<LinkOpener>,
    /// Set by the testing fixtures' spec: the shell is the machine's own, which no trial chose.
    #[cfg(feature = "testing")]
    pub(crate) machine_shell: bool,
}

/// The modifiers the mouse wheel zooms and scrolls sideways with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct WheelModifiers {
    /// Held with the wheel, the wheel zooms.
    pub zoom: egui::Modifiers,
    /// Held with the wheel, a vertical wheel scrolls sideways.
    pub sideways: egui::Modifiers,
}

impl WheelModifiers {
    /// The wheel zooms with `zoom` held and scrolls sideways with `sideways` held.
    pub const fn new(zoom: egui::Modifiers, sideways: egui::Modifiers) -> Self {
        Self { zoom, sideways }
    }
}

impl Default for WheelModifiers {
    fn default() -> Self {
        WheelModifiers { zoom: egui::Modifiers::COMMAND, sideways: egui::Modifiers::SHIFT }
    }
}

impl InstallSpec {
    /// A spec for `shell_info` and `window_system`, with no ghost-layer painter.
    pub fn new(shell_info: ShellInfo, window_system: Arc<dyn WindowSystem>) -> Self {
        InstallSpec {
            shell_info,
            window_system,
            placement: None,
            frame_layers: None,
            looks: StyleReplacements::new(),
            frame: None,
            restored: None,
            system: SystemReader::unwatched(),
            wheel: WheelModifiers::default(),
            app_id: String::new(),
            pen: None,
            stories: false,
            clipboard: None,
            jobs: None,
            drops_by_reference: false,
            windowless_root: false,
            links: None,
            #[cfg(feature = "testing")]
            machine_shell: false,
        }
    }

    /// Opens the URLs a pass asks for (egui's `OpenUrl` commands and `Cx::open_url`'s requests) with `opener` on a
    /// native build, for example `craft_platform::open::open_external`. Only `http`, `https` and `mailto` URLs reach
    /// it.
    pub fn open_links(mut self, opener: impl Fn(&str) -> Result<(), String> + Send + Sync + 'static) -> Self {
        self.links = Some(Arc::new(opener));
        self
    }

    /// Runs the context's background work on `jobs` while no host is installed.
    pub fn jobs(mut self, jobs: Arc<dyn Jobs>) -> Self {
        self.jobs = Some(jobs);
        self
    }

    /// Carries browser drops by reference instead of reading their contents immediately.
    pub fn drops_by_reference(mut self) -> Self {
        self.drops_by_reference = true;
        self
    }

    /// Installs the host's clipboard (system, browser event, memory) in place of the runtime's own.
    pub fn clipboard(mut self, clipboard: craft_platform::clipboard::Clipboard) -> Self {
        self.clipboard = Some(clipboard);
        self
    }

    /// Loads the stories' command sets too, for an install that shows stories.
    pub fn stories(mut self) -> Self {
        self.stories = true;
        self
    }

    /// Sets the store viewport mounts save their window placement in.
    pub fn placement(mut self, store: Arc<Mutex<Store>>) -> Self {
        self.placement = Some(store);
        self
    }

    /// Sets the app's style replacements.
    pub fn looks(mut self, looks: impl Into<StyleReplacements>) -> Self {
        self.looks = looks.into();
        self
    }

    /// Sets the reader of the OS's appearance; the host starts it (`SystemReader::start`) with a wake that repaints.
    pub fn system(mut self, reader: SystemReader) -> Self {
        self.system = reader;
        self
    }

    /// Sets the modifiers the wheel zooms and scrolls sideways with.
    pub fn wheel(mut self, modifiers: WheelModifiers) -> Self {
        self.wheel = modifiers;
        self
    }

    /// Sets the root window's decided frame (`craft_window::policy::decide_for`).
    pub fn frame(mut self, decision: Decision) -> Self {
        self.frame = Some(decision);
        self
    }

    /// Sets the saved placement the root window was opened at.
    pub fn restored(mut self, placement: Placement) -> Self {
        self.restored = Some(placement);
        self
    }

    /// Declares that the app runs a windowless root (`RootViewportMode::Windowless`). The runtime then sends what is
    /// asked of the root window (focus, window commands, copies, URLs) to the document window that has the focus,
    /// leaves the root out of the focus and placement it follows, and asks the root to close when the last document
    /// window goes.
    pub fn windowless_root(mut self) -> Self {
        self.windowless_root = true;
        self
    }

    /// Sets the app id every OS window carries (dock icon, Wayland compositor rules).
    pub fn app_id(mut self, id: impl Into<String>) -> Self {
        self.app_id = id.into();
        self
    }

    /// Sets the tablet source the pointer feed reads.
    pub fn pen(mut self, source: PenSource) -> Self {
        self.pen = Some(source);
        self
    }

    /// Sets the end hook's ghost-layer painter.
    pub fn frame_layers(mut self, painter: Option<fn(&Context)>) -> Self {
        self.frame_layers = painter;
        self
    }
}

/// Why `install` refused a spec.
#[derive(Debug)]
#[non_exhaustive]
pub enum InstallError {
    /// The context already has the runtime plugin.
    AlreadyInstalled,
    /// Two style replacements name one style key.
    DuplicateStyle(DuplicateStyle),
    /// A command set's definitions are unusable, or two commands share an id.
    Commands(commands::CommandDefError),
    /// `install` ran inside a pass: install the runtime before the first pass.
    DuringPass,
}

impl std::fmt::Display for InstallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            InstallError::AlreadyInstalled => f.write_str("the runtime is already installed on this context"),
            InstallError::DuplicateStyle(DuplicateStyle(key)) => write!(f, "two style replacements for the style key {key}"),
            InstallError::Commands(error) => write!(f, "command registry: {error}"),
            InstallError::DuringPass => f.write_str("install the runtime before the first pass"),
        }
    }
}

impl std::error::Error for InstallError {}

/// The shell with what the running browser offers: a browser build captures a screen colour only where the browser
/// has the EyeDropper, so `Caps::SCREEN_CAPTURE` is read here, once for every app. Native capabilities are the
/// build's own (`Caps::native`).
fn with_browser_caps(shell: ShellInfo) -> ShellInfo {
    #[cfg(target_arch = "wasm32")]
    {
        let mut shell = shell;
        if craft_platform::screen::available() {
            shell.caps.insert(craft_host::target::Caps::SCREEN_CAPTURE);
        }
        shell
    }
    #[cfg(not(target_arch = "wasm32"))]
    shell
}

/// Adds the runtime plugin to `ctx` and sets the egui options the runtime owns: the interface scale is the app's
/// (`RootEnv::scale`), quit is a command that goes through the close guard, and the wheel's modifiers are the spec's. A second call on the same context is an error,
/// checked first so an app that installs again (a language change) gets that answer; a call inside a pass is one too.
pub fn install(ctx: &Context, spec: InstallSpec) -> Result<(), InstallError> {
    if plugin::is_registered(ctx) {
        return Err(InstallError::AlreadyInstalled);
    }
    // The hooks of a pass that is running would see a runtime that was never there at its begin.
    if frame::in_pass(ctx) {
        return Err(InstallError::DuringPass);
    }
    let looks = spec.looks.freeze().map_err(InstallError::DuplicateStyle)?;
    commands::install(ctx, spec.stories).map_err(InstallError::Commands)?;
    looks.store(ctx);
    input::clear_shortcuts(ctx);
    input::set_wheel_modifiers(ctx, spec.wheel.zoom, spec.wheel.sideways);
    // The first frame shows the system's contrast, motion and text scale rather than changing a moment later; a reader
    // that stalls holds the window back no longer than this.
    spec.system.wait_first(FIRST_ANSWER);
    let shell = &spec.shell_info;
    let x11 = shell.os == Os::Linux && shell.runtime == Runtime::Native && shell.backend == Backend::X11;
    system::install(ctx, spec.system, x11);
    pen::install(ctx, spec.pen);
    env::install_jobs(ctx, spec.jobs);
    clipboard::install(ctx, spec.clipboard);
    files::install(ctx, spec.drops_by_reference);
    output::install_links(ctx, spec.links);
    if spec.windowless_root {
        crate::runtime::egui::root::declare(ctx);
    }
    #[cfg(feature = "testing")]
    let machine_shell = spec.machine_shell && spec.shell_info == ShellInfo::default();
    windows::install(ctx, with_browser_caps(spec.shell_info), spec.window_system, spec.placement, spec.frame, spec.app_id, spec.restored);
    #[cfg(feature = "testing")]
    windows::set_machine_shell(ctx, machine_shell);
    frame::set_frame_layers(ctx, spec.frame_layers);
    frame::seed_hooked_passes(ctx);
    plugin::register(ctx);
    Ok(())
}
