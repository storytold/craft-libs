//! `show_viewport_immediate`, viewport-builder conversion, viewport facts and window commands.

use crate::runtime::overlay;
use craft_host::target::{Backend, WindowChrome};
use egui::{
    Context, Pos2, Rect, Ui, UserAttentionType, Vec2, ViewportBuilder, ViewportCommand, ViewportId, ViewportInfo, WindowLevel, X11WindowType,
};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};

/// Whether the integration opens OS viewports: false where egui embeds them in the root (web, tests).
pub(crate) fn available(ctx: &Context) -> bool {
    !ctx.embed_viewports()
}

/// The viewport the running viewport was opened from; the root for the root.
pub(crate) fn parent(ctx: &Context) -> ViewportId {
    ctx.parent_viewport_id()
}

/// How a viewport opens.
pub(crate) struct Spec<'a> {
    /// The window title.
    pub title: &'a str,
    /// The inner size in points.
    pub size: Option<Vec2>,
    /// The outer position in desktop points.
    pub pos: Option<Pos2>,
    /// Who draws the frame.
    pub chrome: WindowChrome,
    /// Whether the OS draws caption buttons (the traffic lights on macOS) where it draws a title bar.
    pub os_buttons: bool,
    /// The smallest inner size.
    pub min_size: Option<Vec2>,
    /// The largest inner size; `Vec2::INFINITY` lifts an earlier one.
    pub max_size: Option<Vec2>,
    /// The window level.
    pub level: WindowLevel,
    /// Whether the user can resize the window.
    pub resizable: bool,
    /// Whether the OS offers to minimize and maximize (zoom) the window; `None` leaves the platform's default.
    pub min_max_buttons: Option<bool>,
    /// Whether the window has a taskbar or Dock entry.
    pub taskbar: bool,
    /// Whether the window has the Windows tool-window style (no taskbar or Alt-Tab entry); other platforms ignore it.
    pub tool_window: bool,
    /// Whether the window takes OS focus when it opens.
    pub active: bool,
    /// Whether pointer input passes through the window.
    pub passes_pointer: bool,
    /// Whether the window is transparent where its content draws nothing.
    pub transparent: bool,
    /// The app id the OS window carries (dock icon, Wayland compositor rules); empty carries none.
    pub app_id: &'a str,
    /// The window icon; egui sends it to the OS only when it is another `Arc` than the one the window has.
    pub icon: Option<std::sync::Arc<egui::IconData>>,
    /// The X11 window type (`_NET_WM_WINDOW_TYPE`) the window carries; other platforms ignore it.
    pub x11_type: X11WindowType,
    /// The viewport whose window owns this one on Windows: the window stays above it, minimizes with it and has no
    /// taskbar or Alt-Tab entry of its own. Other platforms ignore it.
    pub owner: Option<ViewportId>,
    /// Whether the OS refuses input to the owner while the window is open, as under a modal dialog (Windows only).
    pub modal: bool,
}

/// The viewport builder for `spec`, without the window's visibility and its maximized and fullscreen state, which the
/// caller adds before [`show_immediate`].
pub(crate) fn builder(spec: &Spec<'_>) -> ViewportBuilder {
    let mut builder = ViewportBuilder::default()
        .with_title(spec.title)
        .with_resizable(spec.resizable)
        .with_taskbar(spec.taskbar)
        .with_tool_window(spec.tool_window)
        .with_mouse_passthrough(spec.passes_pointer)
        .with_window_level(spec.level);
    if let Some(enabled) = spec.min_max_buttons {
        builder = builder.with_minimize_button(enabled).with_maximize_button(enabled);
    }
    if let Some(owner) = spec.owner {
        builder = builder.with_owner(owner).with_modal(spec.modal);
    }
    if spec.x11_type != X11WindowType::Normal {
        builder = builder.with_window_type(spec.x11_type);
    }
    if !spec.active {
        builder = builder.with_active(false);
    }

    // Always set, so a window that stops being transparent becomes opaque again.
    builder = builder.with_transparent(spec.transparent);
    if !spec.app_id.is_empty() {
        builder = builder.with_app_id(spec.app_id);
    }
    if let Some(icon) = &spec.icon {
        builder = builder.with_icon(std::sync::Arc::clone(icon));
    }
    builder = match spec.chrome {
        WindowChrome::Integrated => builder.with_decorations(false),
        WindowChrome::Inset => builder.with_decorations(true).with_fullsize_content_view(true).with_title_shown(false).with_titlebar_shown(false),
        _ => builder.with_decorations(true),
    };
    if !spec.os_buttons {
        builder = builder.with_titlebar_buttons_shown(false);
    }
    if let Some(size) = spec.size {
        builder = builder.with_inner_size(size);
    }
    if let Some(size) = spec.min_size {
        builder = builder.with_min_inner_size(size);
    }
    if let Some(size) = spec.max_size {
        builder = builder.with_max_inner_size(size);
    }
    // A window fixed at one size has nothing to maximize to: Windows and the Wayland title bar would still offer it.
    if !spec.resizable && spec.max_size.is_some() && spec.min_size == spec.max_size {
        builder = builder.with_maximize_button(false);
    }
    if let Some(pos) = spec.pos {
        builder = builder.with_position(pos);
    }
    builder
}

/// Opens (or keeps) the OS viewport `id` with `builder` and runs `body` once for each pass the viewport gets in this
/// call; `None` when the window could not be opened.
///
/// A panic of `body` goes on to the caller once egui has ended the window's pass. Unwinding through egui would leave the
/// window on its stack of running viewports, and a host that catches the panic would then end the window's pass where it
/// means its own.
pub(crate) fn show_immediate<T>(ctx: &Context, id: ViewportId, builder: ViewportBuilder, mut body: impl FnMut(&mut Ui) -> T) -> Option<T> {
    let mut panicked = None;
    // A window or surface that fails to attach never runs the body: None, not a panic.
    let shown = ctx.try_show_viewport_immediate(id, builder, |ui, _| {
        // egui may run the window again to lay it out: a body that panicked does not run twice.
        if panicked.is_some() {
            return None;
        }
        let outside = overlay::begin_window_run(ctx);
        let ran = catch_unwind(AssertUnwindSafe(|| body(ui))).map_err(|payload| panicked = Some(payload)).ok();
        overlay::end_window_run(ctx, outside);
        ran
    });
    if let Some(payload) = panicked {
        resume_unwind(payload);
    }
    shown.flatten()
}

/// Shows or hides the window of viewport `id`.
pub(crate) fn set_visible(ctx: &Context, id: ViewportId, visible: bool) {
    ctx.send_viewport_cmd_to(super::root::target(ctx, id), egui::ViewportCommand::Visible(visible));
}

/// The viewport id of the container `id`.
pub(crate) fn viewport_id(id: egui::Id) -> ViewportId {
    ViewportId::from_hash_of(id)
}

/// What a viewport reports about its window.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[doc(hidden)]
pub struct Facts {
    /// The window has OS focus; unknown counts as focused.
    pub focused: bool,
    /// The window reported that it has focus (unknown does not count).
    pub focus_reported: bool,
    pub minimized: bool,
    pub maximized: bool,
    pub fullscreen: bool,
    /// The inner rect in desktop points.
    pub inner: Option<Rect>,
    /// The outer rect in desktop points.
    pub outer: Option<Rect>,
    /// Physical pixels per point of the monitor, without interface zoom.
    pub native_scale: Option<f32>,
    /// The interface zoom `inner` and `outer` were recorded at; `None` where the current zoom applies.
    pub zoom: Option<f32>,
    /// The window is drawn: false while minimized or fully covered, when only the app's logic runs.
    pub visible: bool,
    /// The OS asked the window to close.
    pub close_requested: bool,
}

/// The facts one `ViewportInfo` holds.
pub(crate) fn facts_of(info: &ViewportInfo) -> Facts {
    Facts {
        focused: info.focused.unwrap_or(true),
        focus_reported: info.focused == Some(true),
        minimized: info.minimized.unwrap_or(false),
        maximized: info.maximized.unwrap_or(false),
        fullscreen: info.fullscreen.unwrap_or(false),
        inner: info.inner_rect,
        outer: info.outer_rect,
        native_scale: info.native_pixels_per_point,
        zoom: None,
        visible: info.visible() != Some(false),
        close_requested: info.close_requested(),
    }
}

/// The running viewport's facts.
#[doc(hidden)]
pub fn current(ctx: &Context) -> Facts {
    ctx.input(|input| facts_of(input.viewport()))
}

/// Whether the running pass's input has an event that took the focus from its window, which can have it again by now.
pub(crate) fn lost_focus_in_input(ctx: &Context) -> bool {
    ctx.input(|input| input.events.iter().any(|event| matches!(event, egui::Event::WindowFocused(false))))
}

/// Whether the last input of `viewport` says it has the keys (`RawInput::focused`): the web tells the page's focus here
/// and not in the window's facts.
pub(crate) fn input_focused(ctx: &Context, viewport: ViewportId) -> bool {
    ctx.input_for(viewport, |input| input.focused)
}

/// What a viewport's builder says of where its window stands; `None` for what it leaves unset.
#[derive(Clone, Copy, Default)]
pub(crate) struct Built {
    pub level: Option<WindowLevel>,
    pub passes_pointer: Option<bool>,
    pub visible: Option<bool>,
    /// The viewport whose window owns this one on Windows.
    pub owner: Option<ViewportId>,
}

impl Built {
    /// What `builder` says.
    pub(crate) fn of(builder: &ViewportBuilder) -> Self {
        Self { level: builder.window_level, passes_pointer: builder.mouse_passthrough, visible: builder.visible, owner: builder.owner }
    }

    /// These settings with those of a `later` builder, which leaves what it does not set as it is
    /// (`ViewportBuilder::patch`).
    pub(crate) fn patched(self, later: Self) -> Self {
        Self {
            level: later.level.or(self.level),
            passes_pointer: later.passes_pointer.or(self.passes_pointer),
            visible: later.visible.or(self.visible),
            owner: later.owner.or(self.owner),
        }
    }
}

/// What a pass's commands to a viewport say of where its window stands; `None` for what no command sets.
pub(crate) struct Commanded<'a> {
    pub viewport: ViewportId,
    /// The viewport's builder, which reaches the window before the commands do.
    pub builder: &'a ViewportBuilder,
    /// The levels the commands give the window, in order.
    pub levels: Vec<WindowLevel>,
    pub passes_pointer: Option<bool>,
    pub visible: Option<bool>,
    /// The places the commands give the top-left corner of the window's frame, and the inner sizes, in the window's points.
    pub corners: Vec<Pos2>,
    pub sizes: Vec<SentSize>,
    /// How many of `sizes` come before the last corner.
    pub sized_first: usize,
}

/// The inner size a command gives a window, in the window's points. The backend resizes a window that a limit does not
/// allow as it is.
#[derive(Clone, Copy)]
pub(crate) enum SentSize {
    Exact(Vec2),
    AtLeast(Vec2),
    AtMost(Vec2),
}

impl SentSize {
    /// The sizes a window of the sizes `now` can get: the one where the window system takes an exact size outside the
    /// window's limits, as Wayland does, and the one where it keeps the window within them, as Windows does. A limit goes
    /// into `limits`: the backend takes away the whole limit for one that is not finite on both axes. It asks for at least
    /// a point on each axis of an exact size. `scale` is how many desktop units a point of the window has now, once that is
    /// known.
    pub(crate) fn of(self, [free, held]: [Vec2; 2], limits: &mut SizeLimits, scale: Option<f32>) -> [Vec2; 2] {
        let free = match self {
            SentSize::Exact(size) => {
                let size = size.max(Vec2::splat(1.0));
                return [size, limits.hold(size, scale)];
            }
            SentSize::AtLeast(size) => {
                let size = if size.is_finite() { size } else { Vec2::ZERO };
                limits.least = SizeLimit { size, scale };
                free.max(size)
            }
            SentSize::AtMost(size) => {
                let size = if size.is_finite() { size } else { Vec2::INFINITY };
                limits.greatest = SizeLimit { size, scale };
                free.min(size)
            }
        };
        [free, limits.hold(held, scale)]
    }
}

/// A limit of a window's inner size. The backend turns it into pixels as it gets it and keeps those, so in the window's
/// points it changes with the interface zoom and with the scale of the window's display.
#[derive(Clone, Copy)]
struct SizeLimit {
    /// In the points the window had when the limit was sent.
    size: Vec2,
    /// How many desktop units such a point had, once that is known.
    scale: Option<f32>,
}

impl SizeLimit {
    /// The limit in the points of a window that has `scale` desktop units per point now.
    fn at(self, scale: Option<f32>) -> Vec2 {
        self.scale.zip(scale).map_or(self.size, |(sent, now)| self.size * (sent / now))
    }
}

/// The inner sizes a window is kept within.
#[derive(Clone, Copy)]
pub(crate) struct SizeLimits {
    least: SizeLimit,
    greatest: SizeLimit,
}

impl Default for SizeLimits {
    fn default() -> Self {
        Self { least: SizeLimit { size: Vec2::ZERO, scale: None }, greatest: SizeLimit { size: Vec2::INFINITY, scale: None } }
    }
}

impl SizeLimits {
    /// The limits of a window that opens as `builder` says.
    pub(crate) fn of(builder: &ViewportBuilder) -> Self {
        let mut limits = Self::default();
        limits.least.size = builder.min_inner_size.unwrap_or(limits.least.size);
        limits.greatest.size = builder.max_inner_size.unwrap_or(limits.greatest.size);
        limits
    }

    /// Takes `scale`, the desktop units per point of the window as it reports its place, for the limits it got before it
    /// reported any.
    pub(crate) fn note_scale(&mut self, scale: f32) {
        for limit in [&mut self.least, &mut self.greatest] {
            limit.scale.get_or_insert(scale);
        }
    }

    fn hold(self, size: Vec2, scale: Option<f32>) -> Vec2 {
        size.max(self.least.at(scale)).min(self.greatest.at(scale))
    }
}

impl<'a> Commanded<'a> {
    /// What `commands` say of the window of `viewport`, built as `builder`.
    pub(crate) fn of(viewport: ViewportId, builder: &'a ViewportBuilder, commands: &[ViewportCommand]) -> Self {
        let mut commanded = Commanded {
            viewport,
            builder,
            levels: Vec::new(),
            passes_pointer: None,
            visible: None,
            corners: Vec::new(),
            sizes: Vec::new(),
            sized_first: 0,
        };
        for command in commands {
            match command {
                ViewportCommand::WindowLevel(level) => commanded.levels.push(*level),
                ViewportCommand::MousePassthrough(on) => commanded.passes_pointer = Some(*on),
                ViewportCommand::Visible(on) => commanded.visible = Some(*on),
                ViewportCommand::OuterPosition(corner) => {
                    commanded.corners.push(*corner);
                    commanded.sized_first = commanded.sizes.len();
                }
                ViewportCommand::InnerSize(size) => commanded.sizes.push(SentSize::Exact(*size)),
                ViewportCommand::MinInnerSize(size) => commanded.sizes.push(SentSize::AtLeast(*size)),
                ViewportCommand::MaxInnerSize(size) => commanded.sizes.push(SentSize::AtMost(*size)),
                _ => {}
            }
        }
        commanded
    }

    /// Whether the commands say nothing of where the window stands. Its builder can.
    pub(crate) fn is_empty(&self) -> bool {
        let stays = self.levels.is_empty() && self.corners.is_empty() && self.sizes.is_empty();
        stays && self.passes_pointer.is_none() && self.visible.is_none()
    }
}

/// What the builders and the commands in `output` say of its viewports, in the order the output lists them: the backend
/// runs the commands in that order.
pub(crate) fn commanded(output: &egui::FullOutput) -> impl Iterator<Item = Commanded<'_>> {
    output.viewport_output.iter().map(|(viewport, output)| Commanded::of(*viewport, &output.builder, &output.commands))
}

/// The commands that wait for the open windows, each with its viewport and that viewport's builder: outside a pass, those
/// the app sent from its logic. They are in the order an output lists its viewports in, by their ids.
pub(crate) fn queued(ctx: &Context) -> Vec<(ViewportId, ViewportBuilder, Vec<ViewportCommand>)> {
    let open: std::collections::BTreeSet<ViewportId> =
        reported(ctx).into_iter().map(|(viewport, _)| viewport).chain(std::iter::once(ViewportId::ROOT)).collect();
    let waiting = |viewport| {
        ctx.viewport_for(viewport, |state| (!state.commands.is_empty()).then(|| (viewport, state.builder.clone(), state.commands.clone())))
    };
    open.into_iter().filter_map(waiting).collect()
}

/// The running viewport's builder, as its opener last gave it.
pub(crate) fn builder_of_running(ctx: &Context) -> ViewportBuilder {
    ctx.viewport(|viewport| viewport.builder.clone())
}

/// Whether the running viewport is a deferred one, whose passes run outside its opener's.
pub(crate) fn runs_deferred(ctx: &Context) -> bool {
    ctx.viewport(|viewport| viewport.viewport_ui_cb.is_some())
}

/// The facts of every viewport the last root input reported, from outside a pass.
pub(crate) fn reported(ctx: &Context) -> Vec<(ViewportId, Facts)> {
    ctx.input(|input| input.raw.viewports.iter().map(|(id, info)| (*id, facts_of(info))).collect())
}

/// The title the platform last reported for `viewport`'s window; `None` for a window with no title, and on X11 and
/// Wayland, which report an empty one.
pub(crate) fn title_of(ctx: &Context, viewport: ViewportId) -> Option<String> {
    ctx.input(|input| input.raw.viewports.get(&viewport).and_then(|info| info.title.clone())).filter(|title| !title.is_empty())
}

/// The window that has the keys: the one the running pass's input reports focused, else the root. Where it reports
/// more than one focused, the root wins.
pub(crate) fn key_window(ctx: &Context) -> ViewportId {
    ctx.input(|input| {
        input.raw.viewports.iter().filter(|(_, info)| info.focused == Some(true)).map(|(id, _)| *id).min_by_key(|id| *id != ViewportId::ROOT)
    })
    .unwrap_or(ViewportId::ROOT)
}

/// The window's facts in the raw input of `viewport`, for the input hook: where `ctx.input` addresses the parent.
pub(crate) fn inner_size_in(input: &egui::RawInput, viewport: ViewportId) -> Option<Vec2> {
    input.viewports.get(&viewport).and_then(|info| info.inner_rect).map(|rect| rect.size())
}

/// Sends a window command to `viewport`.
pub(crate) fn command(ctx: &Context, viewport: ViewportId, command: ViewportCommand) {
    if !crate::runtime::measure::effect(ctx, "viewports::command") {
        return;
    }
    // A windowless root has no window to command, except to close it: that ends the app.
    let viewport =
        if matches!(command, ViewportCommand::Close | ViewportCommand::CancelClose) { viewport } else { super::root::target(ctx, viewport) };
    ctx.send_viewport_cmd_to(viewport, command);
}

/// Raises `viewport` and gives it OS focus. A minimized window ignores `Focus`, so it is restored first. A Wayland
/// compositor lets no client focus an existing window: there the window asks for the user's attention instead.
pub(crate) fn raise(ctx: &Context, viewport: ViewportId) {
    let viewport = super::root::target(ctx, viewport);
    command(ctx, viewport, ViewportCommand::Minimized(false));
    if crate::runtime::windows::shell_of(ctx, viewport).backend == Backend::Wayland {
        command(ctx, viewport, ViewportCommand::RequestUserAttention(UserAttentionType::Informational));
    } else {
        command(ctx, viewport, ViewportCommand::Focus);
    }
    ctx.request_repaint_of(viewport);
}

/// Brings `viewport`'s window in front of the app's other windows without giving it focus, by standing it above every
/// window and then back at `level`, its own level. egui-winit ignores `Focus` for a window that has focus, and the
/// window holding a modal usually has it; on Windows the level change also puts the window in front of the ordinary
/// windows that were made ordinary before it. A window that stands above every window already stays where it is, as a window
/// system ignores a level a window has. A Wayland compositor gives clients no stacking control.
pub(crate) fn raise_above(ctx: &Context, viewport: ViewportId, level: WindowLevel) {
    let viewport = super::root::target(ctx, viewport);
    command(ctx, viewport, ViewportCommand::WindowLevel(WindowLevel::AlwaysOnTop));
    command(ctx, viewport, ViewportCommand::WindowLevel(level));
    ctx.request_repaint_of(viewport);
}

/// Brings `viewport`'s window in front of the others at `level`, its own level, without giving it focus: it leaves the
/// level and comes back to it, as a window system ignores a level a window has. On macOS a window that comes back in the
/// same frame keeps its place ([`crate::runtime::windows`] has AppKit put a layer's window in front there).
pub(crate) fn restack(ctx: &Context, viewport: ViewportId, level: WindowLevel) {
    let away = if level == WindowLevel::AlwaysOnTop { WindowLevel::Normal } else { WindowLevel::AlwaysOnTop };
    command(ctx, viewport, ViewportCommand::WindowLevel(away));
    command(ctx, viewport, ViewportCommand::WindowLevel(level));
}

/// Cancels an OS close request of the running viewport so the owner can decide.
pub(crate) fn cancel_close(ctx: &Context) {
    ctx.send_viewport_cmd(ViewportCommand::CancelClose);
}

/// Whether a command to cancel the running viewport's close is already queued this pass.
pub(crate) fn close_cancelled(ctx: &Context) -> bool {
    ctx.viewport(|viewport| viewport.commands.contains(&ViewportCommand::CancelClose))
}

/// Asks the OS to close `viewport`.
pub(crate) fn close(ctx: &Context, viewport: ViewportId) {
    command(ctx, viewport, ViewportCommand::Close);
}

/// Asks the root to close in `output`, whose pass has already handed its commands over: one sent to the context now
/// would go out with the next pass.
pub(crate) fn close_root_in(ctx: &Context, output: &mut egui::FullOutput) {
    if let Some(root) = output.viewport_output.get_mut(&ViewportId::ROOT) {
        root.commands.push(ViewportCommand::Close);
        root.repaint_delay = std::time::Duration::ZERO;
    }
    ctx.request_repaint_of(ViewportId::ROOT);
}

/// egui's resize direction for `edge`.
pub(crate) fn resize_direction(edge: crate::runtime::windows::ResizeEdge) -> egui::viewport::ResizeDirection {
    use crate::runtime::windows::ResizeEdge;
    use egui::viewport::ResizeDirection;
    match edge {
        ResizeEdge::Top => ResizeDirection::North,
        ResizeEdge::Bottom => ResizeDirection::South,
        ResizeEdge::Left => ResizeDirection::West,
        ResizeEdge::Right => ResizeDirection::East,
        ResizeEdge::TopLeft => ResizeDirection::NorthWest,
        ResizeEdge::TopRight => ResizeDirection::NorthEast,
        ResizeEdge::BottomLeft => ResizeDirection::SouthWest,
        ResizeEdge::BottomRight => ResizeDirection::SouthEast,
    }
}

/// Runs and paints the next pass of `viewport` even while its window is hidden, for a screenshot or an automation
/// client.
pub(crate) fn paint_while_hidden(ctx: &Context, viewport: ViewportId) {
    ctx.send_viewport_cmd_to(super::root::target(ctx, viewport), ViewportCommand::RequestPaintWhileHidden);
}

/// The pass number and movable flag the title bar of the running viewport last recorded.
#[doc(hidden)]
pub fn movable_record(ctx: &Context) -> Option<(u64, bool)> {
    super::memory::peek_clone::<(u64, bool)>(ctx, movable_id(ctx.viewport_id()))
}

/// The running viewport's pass number.
#[doc(hidden)]
pub fn pass_number(ctx: &Context) -> u64 {
    ctx.cumulative_pass_nr()
}

/// Records the movable flag of the running viewport's title bar for this pass.
#[doc(hidden)]
pub fn write_movable(ctx: &Context, movable: bool) {
    let (pass, id) = (ctx.cumulative_pass_nr(), movable_id(ctx.viewport_id()));
    super::memory::put(ctx, id, (pass, movable));
}

fn movable_id(viewport: ViewportId) -> egui::Id {
    super::memory::unique(("craft_ui.title_bar.movable", viewport))
}

/// Whether the OS may move the running viewport's window from where the pointer is in this pass: what the move bands
/// of the pass wrote (the body step writes it for every move band of an OS window, `true` only where a press would go
/// to the band), else what the app wrote with [`write_movable`], else true. Read between passes (by an integration or
/// a test after the frame), it answers for the viewport's last pass: egui counts a pass when it ends, so there the
/// pass number has already moved past the pass that wrote the flag.
#[doc(hidden)]
pub fn movable(ctx: &Context) -> bool {
    let number = pass_number(ctx);
    let latest = if crate::runtime::frame::running(ctx).is_some() { Some(number) } else { number.checked_sub(1) };
    match (movable_record(ctx), latest) {
        (Some((pass, movable)), Some(latest)) if pass == latest => movable,
        _ => true,
    }
}
