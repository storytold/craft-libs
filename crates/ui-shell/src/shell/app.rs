//! `app::run`, the eframe entry point, and `native_options`: the root window opens where it was and the runtime is
//! installed on eframe's context. Behind the `app` feature because eframe is a heavy, platform-specific dependency.
//!
//! Apps with their own eframe `App` call the hooks of [`embed`] instead, as `run`'s driver does.

use super::SuiteFollow;
use super::embed::{self, CloseDecision};
use crate::runtime::InstallSpec;
use crate::runtime::frame::{FrameInput, FrameOutput, request_repaint_after};
use craft_behavior::placement::Defaults;
use craft_host::target::{Backend, ShellInfo};
use craft_platform::diagnostics::RuntimeDiagnostics;
use craft_platform::open::Intake;
use craft_window::policy::Decision;
use craft_window::restore::Store;
use craft_window::system::{SystemWindows, WindowSystem};
use egui::{Context, Ui};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use web_time::Instant;
#[cfg(not(target_arch = "wasm32"))]
use {craft_host::Wake, craft_platform::open::FileIntake, std::ffi::OsString, std::path::PathBuf, std::sync::OnceLock};

/// Copies the active adapter and the CPU time of the previous frame from eframe. Call when the user sends a
/// report with system details enabled, then hand the values to the report's delivery worker.
pub fn runtime_diagnostics(frame: &eframe::Frame) -> RuntimeDiagnostics {
    let mut diagnostics = RuntimeDiagnostics::default();
    if let Some(state) = frame.wgpu_render_state() {
        let adapter = state.adapter.get_info();
        if !adapter.name.trim().is_empty() {
            diagnostics.graphics_adapter = Some(adapter.name);
        }
        diagnostics.graphics_backend = Some(adapter.backend.to_str().to_owned());
    }
    diagnostics.previous_frame_cpu_ms =
        frame.info().cpu_usage.and_then(|seconds| Duration::try_from_secs_f32(seconds).ok()).and_then(|time| u64::try_from(time.as_millis()).ok());
    diagnostics
}

/// What `run` needs of the app.
#[non_exhaustive]
pub struct AppSpec {
    /// The root window's title.
    pub title: String,
    /// The app id: the Wayland app id and the name eframe stores the app under.
    pub app_id: String,
    /// The platform the app runs on.
    pub shell_info: ShellInfo,
    /// The first window's size and the smallest window.
    pub defaults: Defaults,
    /// Where window placement is kept.
    pub placement: Arc<Mutex<Store>>,
    /// The OS services the window host reads: the system pointer, button and modifier state, and the pointer's warp.
    pub window_system: Arc<dyn WindowSystem>,
    /// Who draws the root window's frame (`craft_window::policy::decide_for`). Unset: the OS draws it.
    pub frame: Option<Decision>,
    /// Whether the stories' command sets load ([`InstallSpec::stories`]): the gallery's spec sets it.
    pub stories: bool,
    /// The window icon, decoded by [`AppSpec::icon`]. Unset: the platform's default icon.
    pub icon: Option<Arc<egui::IconData>>,
    /// Whether the window opens without taking focus ([`AppSpec::automated`]).
    pub automated: bool,
    /// Whether the window opens on X11 where it can ([`AppSpec::prefer_x11_for_drops`]).
    pub prefer_x11: bool,
    /// Whether the root is eframe's windowless root: never shown, with every window of the app a child
    /// ([`AppSpec::windowless_root`]). Native only; the web's one canvas stays the root.
    pub windowless_root: bool,
}

impl AppSpec {
    /// A spec for `app_id` titled `title`, with the running build's shell on the backend winit opens by default (the one
    /// `run` opens its windows on) and the desktop's title-bar double click, and an in-memory placement store.
    pub fn new(app_id: impl Into<String>, title: impl Into<String>, defaults: Defaults) -> Self {
        AppSpec {
            title: title.into(),
            app_id: app_id.into(),
            shell_info: ShellInfo::default().backend(Backend::from_env()).double_click(craft_window::desktop::double_click()),
            defaults,
            placement: Arc::new(Mutex::new(Store::in_memory())),
            window_system: Arc::new(SystemWindows),
            frame: None,
            stories: false,
            icon: None,
            automated: false,
            prefer_x11: false,
            windowless_root: false,
        }
    }

    /// Decodes the PNG into the window icon with `eframe::icon_data::from_png_bytes`; a bad PNG logs a warning and
    /// leaves no icon.
    pub fn icon(mut self, png: &[u8]) -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.icon = match eframe::icon_data::from_png_bytes(png) {
                Ok(icon) => Some(Arc::new(icon)),
                Err(error) => {
                    log::warn!("window icon could not be decoded: {error}");
                    None
                }
            };
        }
        // eframe exposes its PNG icon decoder only on native targets.
        #[cfg(target_arch = "wasm32")]
        {
            let _ = png;
            self.icon = None;
        }
        self
    }

    /// Opens the window without taking focus (`with_active(false)`); on macOS the app does not activate.
    pub fn automated(mut self) -> Self {
        self.automated = true;
        self
    }

    /// On Linux and the BSDs, when `DISPLAY` is set and `CRAFT_WAYLAND` is not, opens the window on X11 so file drops
    /// work. Not a default for other apps.
    pub fn prefer_x11_for_drops(mut self) -> Self {
        self.prefer_x11 = prefer_x11();
        if self.prefer_x11 {
            self.shell_info.backend = Backend::X11;
        }
        self
    }

    /// Loads the stories' command sets too, for an app that shows stories (the gallery).
    pub fn stories(mut self) -> Self {
        self.stories = true;
        self
    }

    /// Runs the app on a windowless root: the root is a logical one that is never created as a window, painted or
    /// shown, so [`ShellApp::ui`] draws nothing the user sees and the app shows every window, its first document
    /// included, as a child (`DocumentWindow`). Closing a document window closes that window and no other; the app
    /// ends with its last document window or on quit, through [`ShellApp::close_requested`]. The app must show a
    /// document window of its own at start. Native only. A Linux session that is not Wayland, and a renderer that
    /// cannot run without a window, stop the run with eframe's `UnsupportedConfiguration` error: there is no visible
    /// root to fall back to. See `docs/craft-framework.md` 2.2.
    pub fn windowless_root(mut self) -> Self {
        self.windowless_root = true;
        self
    }

    /// Sets the placement store, shared by every window of the app.
    pub fn placement(mut self, store: Arc<Mutex<Store>>) -> Self {
        self.placement = store;
        self
    }

    /// Sets the OS services the window host reads.
    pub fn window_system(mut self, window_system: Arc<dyn WindowSystem>) -> Self {
        self.window_system = window_system;
        self
    }

    /// Sets the decision on who draws the root window's frame. The native options decorate the window by it and
    /// the runtime reads the window's chrome from it.
    pub fn frame(mut self, decision: Decision) -> Self {
        self.frame = Some(decision);
        self
    }

    /// Sets the shell info.
    pub fn shell_info(mut self, shell_info: ShellInfo) -> Self {
        self.shell_info = shell_info;
        self
    }
}

/// The app `run` drives.
pub trait ShellApp {
    /// What the runtime reads before each pass.
    fn frame_input(&mut self) -> FrameInput;

    /// Shows the root window.
    fn ui(&mut self, ui: &mut Ui);

    /// Runs before each frame, also while the window is minimized or hidden and `ui` does not run.
    /// `WindowHost::visible` tells which.
    fn logic(&mut self, _ctx: &Context) {}

    /// Runs each frame with the clock's reading, which layer 8 cannot take itself. Returns when the app next needs a
    /// frame without input (a pending save, a retry), or `None`. The driver asks for a frame at that instant.
    fn tick(&mut self, _now: Instant) -> Option<Instant> {
        None
    }

    /// Decides what a close request of the root window does. Runs in `logic`, so it also runs for a hidden window.
    fn close_requested(&mut self) -> CloseDecision {
        CloseDecision::Close
    }

    /// Receives what the runtime accumulated since the last frame; `embed::before_input` has already run the open
    /// requests, and the driver has logged the ones that failed.
    fn output(&mut self, _output: FrameOutput) {}

    /// The app's follow of the suite's appearance selection, for an app that shows it: before each frame the driver
    /// hands it the `.crafttheme` files dropped on any window, before [`output`](Self::output) sees the output, and
    /// runs its frame on the input [`frame_input`](Self::frame_input) returned (`SuiteFollow::frame`). The app builds
    /// it once (`SuiteFollow::open`), lists `SuiteFollow::themes` in its Appearance menu and writes a pick through
    /// `SuiteFollow::choose`, and shows its Appearance group over `SuiteFollow::view`, with `SuiteFollow::commit`,
    /// `preview`, `run` and `take_imported`.
    fn suite_follow(&mut self) -> Option<&mut SuiteFollow> {
        None
    }

    /// Receives what the OS asked the app to open since the last frame, in arrival order: the file arguments of the
    /// launch, and on macOS the open-documents events (Finder, Open With, a drop on the Dock icon), also the one
    /// that started the app. Runs in `logic`, before [`logic`](Self::logic).
    fn opened(&mut self, _ctx: &Context, _requests: Vec<Intake>) {}
}

/// What the driver gathers of the OS's requests to open files: one [`FileIntake`] fed by the launch arguments and, on
/// macOS, the Apple events. The context is set once eframe has created it; a request that arrives earlier is taken in
/// the first frame.
#[cfg(not(target_arch = "wasm32"))]
struct OpenRequests {
    intake: FileIntake,
    ctx: Arc<OnceLock<Context>>,
    _listening: craft_platform::open::OsRequests,
}

#[cfg(not(target_arch = "wasm32"))]
impl OpenRequests {
    /// Starts the intake with the file arguments of this launch. Call on the main thread before the event loop starts,
    /// so the Apple event that launched the app is caught.
    fn start(args: impl IntoIterator<Item = OsString>) -> Self {
        let ctx: Arc<OnceLock<Context>> = Arc::new(OnceLock::new());
        let woken = Arc::clone(&ctx);
        let (intake, sender) = FileIntake::new(Wake::new(move || {
            if let Some(ctx) = woken.get() {
                ctx.request_repaint();
            }
        }));
        sender.open(launch_paths(args));
        OpenRequests { _listening: craft_platform::open::listen(sender), intake, ctx }
    }
}

/// The files a launch's arguments name: every argument that is not an option. LaunchServices passes `-psn_…` on
/// older macOS versions, and apps keep their own options.
#[cfg(not(target_arch = "wasm32"))]
pub fn launch_paths(args: impl IntoIterator<Item = OsString>) -> Vec<PathBuf> {
    args.into_iter().filter(|arg| !arg.to_string_lossy().starts_with('-')).map(PathBuf::from).collect()
}

/// What the driver gives the runtime before each frame: `app` takes `output`, what the runtime accumulated since the
/// last frame, and returns the frame's input, with the suite's appearance selection applied to its root when the app
/// follows it; the follow takes the dropped theme files before the app reads the output. `run`'s driver and the
/// testing fixture over an app (`fixture`) both give it.
fn frame_input_of<A: ShellApp>(app: &mut A, ctx: &Context, mut output: FrameOutput) -> FrameInput {
    for (request, error) in &output.open_failures {
        log::warn!("open request {request:?} failed: {error}");
    }
    if let Some(follow) = app.suite_follow() {
        follow.take_dropped(&mut output);
    }
    app.output(output);
    let mut input = app.frame_input();
    if let Some(follow) = app.suite_follow() {
        follow.frame(ctx, &mut input);
    }
    input
}

/// What the driver runs before each pass's UI: the app's logic, its tick (a frame at the instant it names) and the
/// root window's close path.
fn logic_of<A: ShellApp>(app: &mut A, ctx: &Context) {
    app.logic(ctx);
    let now = crate::runtime::motion::now();
    if let Some(due) = app.tick(now) {
        request_repaint_after(ctx, due.saturating_duration_since(now).as_secs_f64());
    }
    embed::logic(ctx, || app.close_requested());
}

/// A fixture over `app`, driven as `run` drives it: each frame takes its input from the app ([`ShellApp::output`],
/// [`ShellApp::frame_input`], the suite follow), and each pass runs the app's logic, tick and close path, then
/// [`ShellApp::ui`]. The app stays readable from the test.
#[cfg(feature = "testing")]
pub fn fixture<A: ShellApp + 'static>(app: std::rc::Rc<std::cell::RefCell<A>>) -> crate::testing::Fixture {
    let shown = std::rc::Rc::clone(&app);
    let mut fixture = crate::testing::Fixture::new(move |ui| {
        let mut app = shown.borrow_mut();
        logic_of(&mut *app, ui.ctx());
        app.ui(ui);
    });
    fixture.app_input(move |ctx, output| frame_input_of(&mut *app.borrow_mut(), ctx, output));
    fixture
}

/// eframe's `App` over a `ShellApp`: an app with its own eframe `App`, calling the hooks of [`embed`] as every such
/// app does.
struct Driver<A> {
    app: A,
    /// The root window lies over the desktop, so its frames are cleared to nothing.
    over_desktop: bool,
    #[cfg(not(target_arch = "wasm32"))]
    requests: OpenRequests,
}

impl<A: ShellApp> eframe::App for Driver<A> {
    fn raw_input_hook(&mut self, ctx: &Context, _: &mut crate::runtime::egui::input::RawInput) {
        embed::before_input(ctx, |output| frame_input_of(&mut self.app, ctx, output));
    }

    fn logic(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let requests = self.requests.intake.take();
            if !requests.is_empty() {
                self.app.opened(ctx, requests);
            }
        }
        logic_of(&mut self.app, ctx);
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        #[cfg(not(target_arch = "wasm32"))]
        embed::before_ui(ui.ctx(), frame);
        #[cfg(target_arch = "wasm32")]
        let _ = frame;
        self.app.ui(ui);
        self.over_desktop = crate::runtime::windows::WindowHost::of(ui.ctx()).over_desktop();
    }

    /// Nothing while the root lies over the desktop; else eframe's own color, which the shell paints over.
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        if self.over_desktop { [0.0; 4] } else { egui::Color32::from_rgba_unmultiplied(12, 12, 12, 180).to_normalized_gamma_f32() }
    }
}

/// The native options for the root window: its saved placement, else the defaults; for a windowless root, the logical
/// root's.
#[cfg(not(target_arch = "wasm32"))]
pub fn native_options(spec: &AppSpec) -> eframe::NativeOptions {
    use craft_window::policy::apply;
    use egui::{Pos2, ViewportBuilder};
    let placed = root_placement(spec);
    let scale = placed.scale.max(f32::EPSILON);
    // The empty icon, which eframe takes as "leave it alone": macOS keeps the bundle's icon, which the system draws in
    // its own style, and elsewhere the window shows no icon until the runtime gives it the app's own in the first
    // frame (the host that holds it is built after the window opens), so eframe's logo never shows.
    let icon = std::sync::Arc::new(egui::IconData::default());
    if spec.windowless_root {
        // No window is created for the root; the builder only names the app.
        let viewport = ViewportBuilder::default().with_title(spec.title.clone()).with_app_id(spec.app_id.clone()).with_visible(false).with_icon(icon);
        return eframe::NativeOptions { viewport, root_viewport_mode: eframe::RootViewportMode::Windowless, ..eframe::NativeOptions::default() };
    }
    let mut viewport = ViewportBuilder::default()
        .with_title(spec.title.clone())
        .with_app_id(spec.app_id.clone())
        .with_icon(icon)
        .with_inner_size(placed.normal.size)
        .with_min_inner_size(spec.defaults.min)
        .with_drag_and_drop(true)
        .with_active(!spec.automated)
        .with_maximized(placed.maximized)
        .with_fullscreen(placed.fullscreen);
    if let Some([x, y]) = placed.position_px {
        viewport = viewport.with_position(Pos2::new(x as f32 / scale, y as f32 / scale));
    }
    if let Some(decision) = &spec.frame {
        viewport = apply(viewport, &decision.frame);
    }
    if let Some(icon) = &spec.icon {
        viewport = viewport.with_icon(Arc::clone(icon));
    }
    eframe::NativeOptions { viewport, event_loop_builder: event_loop_hook(spec), ..eframe::NativeOptions::default() }
}

/// The root window's saved placement, else the defaults. The monitors are not known before the window exists, so the
/// saved geometry is kept as it is.
#[cfg(not(target_arch = "wasm32"))]
fn root_placement(spec: &AppSpec) -> craft_behavior::placement::Placement {
    use craft_behavior::placement::place;
    use craft_window::restore::MAIN;
    let saved = spec.placement.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(MAIN);
    place(saved.as_ref(), &[], None, &spec.defaults)
}

/// Moves the opened `window` to `placement`'s saved position, in the space [`Placement::outer_position`] gives for the
/// running system, then maximizes it again when it was saved maximized and gives it the saved size otherwise. macOS
/// opens a new window on the primary display whatever position it is created at, so a window saved on another display
/// moves there only now. Nothing moves where no position is saved (Wayland) or the window was saved full screen.
/// The restore fits the saved position and size, with the title bar macOS draws above it, when the display coordinates
/// can be compared.
/// Without comparable display coordinates, the window keeps its startup size.
///
/// [`Placement::outer_position`]: craft_behavior::placement::Placement::outer_position
#[cfg(not(target_arch = "wasm32"))]
pub fn restore_position(window: &winit::window::Window, placement: &craft_behavior::placement::Placement) {
    let defaults = Defaults::new(placement.normal.size, [0.0; 2]);
    restore_position_with_defaults(window, placement, &defaults);
}

/// The function restores the window's saved placement using the application's minimum size and screen room.
#[cfg(not(target_arch = "wasm32"))]
pub fn restore_position_with_defaults(window: &winit::window::Window, placement: &craft_behavior::placement::Placement, defaults: &Defaults) {
    use craft_behavior::placement::OuterPosition;
    use winit::dpi::{LogicalPosition, LogicalSize, PhysicalPosition};
    if placement.fullscreen {
        return;
    }
    let listed = embed::window_monitors(window);
    let monitors = craft_window::system::ListingWindows::new(move || listed.clone()).monitors();
    let os = craft_host::target::Os::current();
    // Only macOS adds its title bar. The outer size of a window on Windows also counts resize borders nobody sees.
    let frame = if os == craft_host::target::Os::Mac {
        let scale = window.scale_factor();
        let (outer, inner) = (window.outer_size().to_logical::<f32>(scale), window.inner_size().to_logical::<f32>(scale));
        [outer.width - inner.width, outer.height - inner.height]
    } else {
        [0.0; 2]
    };
    // On macOS the listed monitors share one scale and their positions are in pixels at it; a position saved on a
    // display of another scale is taken to that scale first, or the two pixel spaces are compared directly.
    let saved = match monitors.first() {
        Some(monitor) if os == craft_host::target::Os::Mac => placement.at_scale(monitor.scale),
        _ => placement.clone(),
    };
    let placement = craft_window::restore::place_framed(&saved, frame, &monitors, defaults);
    match placement.outer_position(os) {
        Some(OuterPosition::Points([x, y])) => window.set_outer_position(LogicalPosition::new(x, y)),
        Some(OuterPosition::Pixels([x, y])) => window.set_outer_position(PhysicalPosition::new(x, y)),
        _ => return,
    }
    // A move takes a maximized window out of that state on Windows, so it is maximized again on the display it moved to.
    if placement.maximized {
        window.set_maximized(true);
    } else if !monitors.is_empty() {
        let [width, height] = placement.normal.size;
        let _ = window.request_inner_size(LogicalSize::new(width, height));
    }
}

fn prefer_x11() -> bool {
    craft_host::target::prefer_x11()
}

#[cfg(not(target_arch = "wasm32"))]
fn event_loop_hook(spec: &AppSpec) -> Option<eframe::EventLoopBuilderHook> {
    let automated = spec.automated;
    let prefer_x11 = spec.prefer_x11;
    if !automated && !prefer_x11 {
        return None;
    }
    Some(Box::new(move |builder| craft_host::target::configure_event_loop(builder, automated, prefer_x11)))
}

/// Installs the runtime on eframe's context, then builds the app with `make`. An install error (two style
/// replacements for one style key) ends the start with it.
fn create<A: ShellApp + 'static>(
    spec: AppSpec,
    #[cfg(not(target_arch = "wasm32"))] requests: OpenRequests,
    make: impl FnOnce(&Context) -> A + 'static,
) -> impl FnOnce(&eframe::CreationContext<'_>) -> Result<Box<dyn eframe::App>, Box<dyn std::error::Error + Send + Sync>> {
    move |cc| {
        #[cfg(not(target_arch = "wasm32"))]
        if !spec.windowless_root
            && let Some(window) = cc.winit_window()
        {
            restore_position_with_defaults(window, &root_placement(&spec), &spec.defaults);
        }
        let ctx = cc.egui_ctx.clone();
        let system = crate::runtime::env::SystemReader::start(move || ctx.request_repaint());
        let mut install = InstallSpec::new(spec.shell_info, spec.window_system).placement(spec.placement).system(system).app_id(spec.app_id.clone());
        if let Some(decision) = spec.frame {
            install = install.frame(decision);
        }
        if spec.stories {
            install = install.stories();
        }
        if spec.windowless_root {
            install = install.windowless_root();
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            install = install.open_links(craft_platform::open::open_external);
        }
        // The suite's interface face; an app that installs its own fonts in `make` replaces it.
        let fonts = crate::fonts::UiFonts::new(&crate::fonts::I18nScripts);
        embed::install(&cc.egui_ctx, install, &fonts).map_err(|error| format!("the runtime could not be installed: {error}"))?;
        #[cfg(not(target_arch = "wasm32"))]
        let _ = requests.ctx.set(cc.egui_ctx.clone());
        Ok(Box::new(Driver {
            app: make(&cc.egui_ctx),
            over_desktop: false,
            #[cfg(not(target_arch = "wasm32"))]
            requests,
        }))
    }
}

/// Opens the root window and runs `make`'s app until it closes. The runtime is installed on eframe's context
/// before `make` runs; an install error ends the run with it.
#[cfg(not(target_arch = "wasm32"))]
pub fn run<A: ShellApp + 'static>(spec: AppSpec, make: impl FnOnce(&Context) -> A + 'static) -> eframe::Result {
    let options = native_options(&spec);
    let title = spec.app_id.clone();
    let requests = OpenRequests::start(std::env::args_os().skip(1));
    eframe::run_native(&title, options, Box::new(create(spec, requests, make)))
}

/// Runs `make`'s app on `canvas`. The runtime is installed on eframe's context before `make` runs. The returned
/// runner owns the running app; dropping it does not stop the app, `destroy` does.
#[cfg(target_arch = "wasm32")]
pub async fn start_web<A: ShellApp + 'static>(
    canvas: eframe::web_sys::HtmlCanvasElement,
    spec: AppSpec,
    make: impl FnOnce(&Context) -> A + 'static,
) -> Result<eframe::WebRunner, eframe::wasm_bindgen::JsValue> {
    let runner = eframe::WebRunner::new();
    runner.start(canvas, eframe::WebOptions::default(), Box::new(create(spec, make))).await?;
    Ok(runner)
}
