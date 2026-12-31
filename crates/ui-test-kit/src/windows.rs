//! A frame driver for trials with child viewports: the context opens OS viewports (not embedded), and a renderer
//! like eframe's runs each child's pass nested inside its parent's UI closure, with events and window facts the trial
//! gives it. As an integration does, the window gets what changed in its builder as commands before the pass. The
//! windows share one texture store, as eframe's renderer: each pass's texture changes reach it when the window paints
//! (a child as soon as its pass ends, the root after its run), and a change to a texture the store has not allocated
//! panics, as egui-wgpu's renderer does.

use craft_host::target::{Os, ShellInfo};
use craft_ui::runtime::InstallSpec;
use craft_ui::runtime::commands::CommandInput;
use craft_ui::runtime::env::RootEnv;
use craft_ui::runtime::frame::{FrameInput, WindowInput, input_pending, set_input};
use craft_ui::runtime::windows::os_of;
use craft_ui::testing::Frames;
use craft_ui::testing::access::{AccessTree, tree_of};
use craft_ui::testing::windows::FakeSystem;
use craft_ui::testing::windows::{FullOutput, RawInput, fronted_windows, is_lifted};
use egui::{
    Context, Event, HoveredFile, Modifiers, Pos2, Rect, TextureId, TexturesDelta, Ui, Vec2, ViewportBuilder, ViewportCommand, ViewportId,
    ViewportInfo,
};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::sync::Arc;

const ROOT_SIZE: Vec2 = Vec2::new(800.0, 600.0);
const CHILD_SIZE: Vec2 = Vec2::new(400.0, 300.0);

thread_local! {
    /// The events of the running frame's child passes (the renderer runs on the trial's thread), each for the child it
    /// is addressed to, or else for the first child pass.
    static CHILD_EVENTS: RefCell<Vec<(Option<ViewportId>, Event)>> = const { RefCell::new(Vec::new()) };
    /// The modifiers held in the child's window, which every child pass reports.
    static CHILD_MODIFIERS: Cell<Modifiers> = const { Cell::new(Modifiers::NONE) };
    /// The child viewport that receives the files, or the next child pass when none is named.
    static FILES_VIEWPORT: Cell<Option<ViewportId>> = const { Cell::new(None) };
    /// The files hovering over and dropped on the child's window in the next child pass.
    static CHILD_FILES: RefCell<(Vec<HoveredFile>, Vec<String>)> = const { RefCell::new((Vec::new(), Vec::new())) };
    /// The window facts every child opened from the root reports.
    static CHILD_INFO: RefCell<ViewportInfo> = RefCell::new(ViewportInfo::default());
    /// The window facts of each child that has its own ([`has_own_facts`], or given by [`Windows::own_info`]): it opens
    /// where its builder puts it and follows its own commands.
    static OWN_INFO: RefCell<Vec<(ViewportId, ViewportInfo)>> = const { RefCell::new(Vec::new()) };
    /// The windows AppKit put in front of the others in this frame.
    static FRONTED: RefCell<Vec<ViewportId>> = const { RefCell::new(Vec::new()) };
    /// The actual visibility and level of the open windows, with the last step that raised each one.
    static STACK: RefCell<WindowStack> = const { RefCell::new(WindowStack { mac: false, step: 0, windows: Vec::new() }) };
    /// The child [`Windows::focus`] focused, whose window alone of the children reports focus; `None` until it is called.
    static FOCUSED: Cell<Option<ViewportId>> = const { Cell::new(None) };
    /// The window system refuses these children and counts each attempt to open them.
    static REFUSED: RefCell<Vec<(ViewportId, usize)>> = const { RefCell::new(Vec::new()) };
    /// The children whose next pass reports a close request, as the window system sends one once.
    static CLOSES: RefCell<Vec<ViewportId>> = const { RefCell::new(Vec::new()) };
    /// The window facts the root's input lists for every child, whatever the child's own passes see
    /// ([`Windows::child_listed`]); `None` lists what they see.
    static LISTED: RefCell<Option<ViewportInfo>> = const { RefCell::new(None) };
    /// The window facts the root reports.
    static ROOT_INFO: RefCell<ViewportInfo> = RefCell::new(ViewportInfo::default());
    /// The children whose windows are open: those that ran a pass and are still shown. Like an integration, every pass's
    /// input lists all the windows.
    static CHILDREN: RefCell<Vec<ViewportId>> = const { RefCell::new(Vec::new()) };
    /// The window commands every pass's output carried since the last frame.
    static COMMANDS: RefCell<Vec<(ViewportId, ViewportCommand)>> = const { RefCell::new(Vec::new()) };
    /// The AccessKit tree each viewport's last pass produced, in pass order.
    static TREES: RefCell<Vec<(ViewportId, AccessTree)>> = const { RefCell::new(Vec::new()) };
    /// The shapes each pass of the frame painted, nested shapes flattened.
    static SHAPES: RefCell<Vec<(ViewportId, Vec<egui::Shape>)>> = const { RefCell::new(Vec::new()) };
    /// The texts each pass painted, with the clip rectangles of their nested shapes applied.
    static TEXTS: RefCell<Vec<(ViewportId, Vec<PaintedText>)>> = const { RefCell::new(Vec::new()) };
    /// The system cursor each pass of the frame asked for.
    static CURSORS: RefCell<Vec<(ViewportId, egui::CursorIcon)>> = const { RefCell::new(Vec::new()) };
    /// The time every pass of the frame runs at.
    static NOW: Cell<f64> = const { Cell::new(0.0) };
    /// Each child's builder as its window has it: a later builder patches it, and what changed goes to the window as
    /// commands, as an integration sends them.
    static BUILDERS: RefCell<Vec<(ViewportId, ViewportBuilder)>> = const { RefCell::new(Vec::new()) };
    /// The textures the shared renderer has allocated.
    static TEXTURES: RefCell<HashSet<TextureId>> = RefCell::new(HashSet::new());
}

#[derive(Default)]
struct WindowStack {
    /// Whether the desktop is macOS's: a window that comes back to the topmost level takes the place it had there, and one
    /// that gets the focus comes in front.
    mac: bool,
    step: i64,
    windows: Vec<(ViewportId, StackWindow)>,
}

struct StackWindow {
    visible: bool,
    level: egui::WindowLevel,
    /// The place in the stack, from the bottom up: the level, then the step that put the window at that level. `None`
    /// while the window is hidden.
    raised: Option<(i8, i64)>,
    /// The step of its last place at the topmost level, also while it is hidden or at another level.
    last_on_top: Option<i64>,
}

impl StackWindow {
    /// The window shows or takes its level: it comes in front of the windows there, or goes behind them all at the bottom
    /// level.
    fn record_raise(&mut self, step: i64) {
        self.place(if self.level == egui::WindowLevel::AlwaysOnBottom { -step } else { step });
    }

    /// The window stands at `at` among the windows at its level, a higher one in front.
    fn place(&mut self, at: i64) {
        let rank = match self.level {
            egui::WindowLevel::AlwaysOnBottom => -1,
            egui::WindowLevel::Normal => 0,
            egui::WindowLevel::AlwaysOnTop => 1,
        };
        self.raised = self.visible.then_some((rank, at));
        if self.visible && self.level == egui::WindowLevel::AlwaysOnTop {
            self.last_on_top = Some(at);
        }
    }
}

/// Paints `viewport`'s texture changes into the shared store, in order.
fn paint_textures(viewport: ViewportId, delta: &mut TexturesDelta) {
    TEXTURES.with(|textures| {
        let mut textures = textures.borrow_mut();
        for (id, images) in delta.set.drain() {
            for image in images {
                if image.is_whole() {
                    textures.insert(id);
                } else {
                    assert!(
                        textures.contains(&id),
                        "{viewport:?} updates {id:?}, which the renderer has not allocated yet: an earlier change to it has not reached the renderer"
                    );
                }
            }
        }
        for id in delta.free.drain() {
            textures.remove(&id);
        }
    });
}

/// Seconds between two frames.
const FRAME_SECONDS: f64 = 1.0 / 60.0;

/// The window facts the child `id` reports: its own or the shared ones, with the focus [`Windows::focus`] gave.
fn facts_of(id: ViewportId) -> ViewportInfo {
    let mut info = with_facts(id, |info| info.clone());
    if REFUSED.with(|refused| refused.borrow().iter().any(|(window, _)| *window == id)) {
        info.focused = Some(false);
    } else if let Some(focused) = FOCUSED.with(Cell::get) {
        info.focused = Some(focused == id);
    }
    info
}

/// Runs `f` on the facts `id` reports: its own for a child that has some ([`has_own_facts`], or given by
/// [`Windows::own_info`]), else the ones the other children opened from the root share.
fn with_facts<R>(id: ViewportId, f: impl FnOnce(&mut ViewportInfo) -> R) -> R {
    let own = OWN_INFO.with(|own| {
        let mut own = own.borrow_mut();
        own.iter().position(|(held, _)| *held == id).map(|at| own.swap_remove(at))
    });
    match own {
        Some((_, mut info)) => {
            let out = f(&mut info);
            OWN_INFO.with(|own| own.borrow_mut().push((id, info)));
            out
        }
        None => CHILD_INFO.with(|info| f(&mut info.borrow_mut())),
    }
}

/// The window system's answer to a move or a resize: the children's facts follow the commands (the fake window
/// has no decoration, so its inner and outer rects are one). Children without facts of their own share one set.
fn os_applies(id: ViewportId, command: &ViewportCommand) {
    if id == ViewportId::ROOT {
        return;
    }
    with_facts(id, |info| {
        let current = info.outer_rect.or(info.inner_rect).unwrap_or_else(|| Rect::from_min_size(Pos2::ZERO, CHILD_SIZE));
        let moved = match command {
            ViewportCommand::OuterPosition(pos) => Rect::from_min_size(*pos, current.size()),
            ViewportCommand::InnerSize(size) => Rect::from_min_size(current.min, *size),
            _ => return,
        };
        info.outer_rect = Some(moved);
        info.inner_rect = Some(moved);
    });
}

/// Records the window as opened by its first builder, including one that starts hidden.
fn os_opens(id: ViewportId, builder: &ViewportBuilder) {
    STACK.with(|stack| {
        let mut stack = stack.borrow_mut();
        stack.step += 1;
        let mut window = StackWindow {
            visible: builder.visible.unwrap_or(true),
            level: builder.window_level.unwrap_or(egui::WindowLevel::Normal),
            raised: None,
            last_on_top: None,
        };
        window.record_raise(stack.step);
        stack.windows.push((id, window));
    });
}

/// A window comes to the front of its level when it is shown or takes that level while visible; at the bottom level it
/// goes behind the others, and on macOS one that comes back to the topmost level takes the place it had there before. All
/// commands in one pass's output have the same step because their order between windows is undefined.
fn os_stacks<'a>(commands: impl IntoIterator<Item = (ViewportId, &'a ViewportCommand)>) {
    STACK.with(|stack| {
        let WindowStack { mac, step, windows } = &mut *stack.borrow_mut();
        *step += 1;
        for (id, command) in commands {
            let Some((_, window)) = windows.iter_mut().find(|(held, _)| *held == id) else { continue };
            match command {
                ViewportCommand::Visible(shown) if window.visible != *shown => window.visible = *shown,
                ViewportCommand::WindowLevel(level) if window.level != *level => {
                    window.level = *level;
                    let back = window.last_on_top.filter(|_| *mac && *level == egui::WindowLevel::AlwaysOnTop);
                    window.record_raise(back.unwrap_or(*step));
                    continue;
                }
                ViewportCommand::Focus if *mac => {}
                _ => continue,
            }
            window.record_raise(*step);
        }
    });
}

/// AppKit puts each shown window the runtime asked for in front of the others at its level, one after the other. It does so
/// during the pass, so before the commands of its output.
fn os_fronts(ctx: &Context) {
    let fronted = fronted_windows(ctx);
    STACK.with(|stack| {
        let WindowStack { step, windows, .. } = &mut *stack.borrow_mut();
        for id in &fronted {
            *step += 1;
            if let Some((_, window)) = windows.iter_mut().find(|(held, window)| held == id && window.visible) {
                window.record_raise(*step);
            }
        }
    });
    FRONTED.with(|kept| kept.borrow_mut().extend(fronted));
}

/// What `output` says to each viewport: the root's first, then the children's in the order their windows opened, then
/// those the window system refused, in the order the trial refused them. egui keeps them in the order of their ids,
/// which are hashes that change with the crates built together.
fn in_opening_order(output: &FullOutput) -> Vec<(ViewportId, &egui::ViewportOutput)> {
    let mut order = vec![ViewportId::ROOT];
    BUILDERS.with(|kept| order.extend(kept.borrow().iter().map(|(id, _)| *id)));
    REFUSED.with(|refused| order.extend(refused.borrow().iter().map(|(id, _)| *id)));
    let mut viewports: Vec<_> = output.viewport_output.iter().map(|(id, viewport)| (*id, viewport)).collect();
    viewports.sort_by_key(|(id, _)| order.iter().position(|listed| listed == id).unwrap_or(order.len()));
    viewports
}

fn keep_commands(output: &FullOutput) {
    let viewports = in_opening_order(output);
    os_stacks(viewports.iter().flat_map(|(id, viewport)| viewport.commands.iter().map(|command| (*id, command))));
    COMMANDS.with(|kept| {
        let mut kept = kept.borrow_mut();
        for (id, viewport) in viewports {
            for command in &viewport.commands {
                os_applies(id, command);
                kept.push((id, command.clone()));
            }
        }
    });
}

/// The window facts of every window the integration knows: the root and the children that ran, each with the
/// facts the trial gave it or its own.
fn all_viewports() -> egui::ViewportIdMap<ViewportInfo> {
    let mut all = egui::ViewportIdMap::default();
    all.insert(ViewportId::ROOT, ROOT_INFO.with(|info| info.borrow().clone()));
    CHILDREN.with(|children| {
        for id in children.borrow().iter() {
            let listed = LISTED.with(|listed| listed.borrow().clone());
            all.insert(*id, listed.unwrap_or_else(|| facts_of(*id)));
        }
    });
    all
}

/// Nested children and windows showing a lifted layer have their own facts.
fn has_own_facts(ctx: &Context, ids: egui::ViewportIdPair) -> bool {
    ids.parent != ViewportId::ROOT || is_lifted(ctx, ids.this)
}

/// Patches the window of `ids.this` with `builder`, as an integration does before the child's pass: the fields that
/// changed go to the window as commands. The first builder opens the window; one with its own facts ([`has_own_facts`])
/// opens where the builder puts it, with focus unless the builder opens it inactive, or with the facts the trial gave it
/// before. Returns the moves among the commands, which the window system carries out after the child's pass: the pass's
/// input reads the window where it was before.
fn patch_window(ctx: &Context, ids: egui::ViewportIdPair, builder: ViewportBuilder) -> Vec<ViewportCommand> {
    let id = ids.this;
    let commands = BUILDERS.with(|kept| {
        let mut kept = kept.borrow_mut();
        match kept.iter_mut().find(|(held, _)| *held == id) {
            Some((_, window)) => window.patch(builder).0,
            None => {
                os_opens(id, &builder);
                let given = OWN_INFO.with(|own| own.borrow().iter().any(|(held, _)| *held == id));
                if has_own_facts(ctx, ids) && !given {
                    let rect = Rect::from_min_size(builder.position.unwrap_or(Pos2::ZERO), builder.inner_size.unwrap_or(CHILD_SIZE));
                    let scale = CHILD_INFO.with(|info| info.borrow().native_pixels_per_point);
                    let info = ViewportInfo {
                        focused: Some(builder.active.unwrap_or(true)),
                        inner_rect: Some(rect),
                        outer_rect: Some(rect),
                        native_pixels_per_point: scale,
                        ..ViewportInfo::default()
                    };
                    OWN_INFO.with(|own| own.borrow_mut().push((id, info)));
                }
                kept.push((id, builder));
                Vec::new()
            }
        }
    });
    os_stacks(commands.iter().map(|command| (id, command)));
    let mut moves = Vec::new();
    COMMANDS.with(|kept| {
        for command in commands {
            if matches!(command, ViewportCommand::OuterPosition(_)) {
                moves.push(command.clone());
            } else {
                os_applies(id, &command);
            }
            kept.borrow_mut().push((id, command));
        }
    });
    moves
}

/// The window OS files hover over and drop on in [`Windows::frame_with_files`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilesOver {
    /// The root viewport's window.
    Root,
    /// The child viewport's window.
    Child,
}

/// A dropped file that exists only as a path.
#[derive(Debug)]
struct DroppedPath(std::path::PathBuf);

impl egui::DroppedFile for DroppedPath {
    fn path(&self) -> &std::path::Path {
        &self.0
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|error| error.to_string())
    }

    #[cfg(target_arch = "wasm32")]
    fn bytes_async(&self) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Vec<u8>, String>> + '_>> {
        Box::pin(std::future::ready(Err("there is no file system on the web".to_owned())))
    }
}

fn render_child(ctx: &Context, viewport: egui::ImmediateViewport<'_>) {
    let refused = REFUSED.with(|refused| {
        let mut refused = refused.borrow_mut();
        let Some((_, attempts)) = refused.iter_mut().find(|(id, _)| *id == viewport.ids.this) else { return false };
        *attempts += 1;
        true
    });
    if refused {
        let window = viewport.ids.this;
        CHILDREN.with(|children| children.borrow_mut().retain(|id| *id != window));
        OWN_INFO.with(|own| own.borrow_mut().retain(|(id, _)| *id != window));
        BUILDERS.with(|kept| kept.borrow_mut().retain(|(id, _)| *id != window));
        STACK.with(|stack| stack.borrow_mut().windows.retain(|(id, _)| *id != window));
        FOCUSED.with(|focused| {
            if focused.get() == Some(window) {
                focused.set(None);
            }
        });
        return;
    }
    os_fronts(ctx);
    let moves = patch_window(ctx, viewport.ids, viewport.builder);
    let mut callback = viewport.viewport_ui_cb;
    let this = viewport.ids.this;
    let mut events: Vec<Event> = CHILD_EVENTS.with(|events| {
        let mut events = events.borrow_mut();
        let (own, others): (Vec<_>, Vec<_>) = events.drain(..).partition(|(to, _)| to.is_none_or(|to| to == this));
        *events = others;
        own.into_iter().map(|(_, event)| event).collect()
    });
    // This egui takes the held modifiers as an event, not a RawInput field.
    events.insert(0, egui::Event::ModifiersChanged(CHILD_MODIFIERS.with(Cell::get)));
    let (hovered_files, dropped) = if FILES_VIEWPORT.with(|to| to.get().is_none_or(|to| to == this)) {
        CHILD_FILES.with(|files| std::mem::take(&mut *files.borrow_mut()))
    } else {
        Default::default()
    };
    let dropped_files = dropped.into_iter().map(|name| Arc::new(DroppedPath(name.into())) as egui::DroppedFileHandle).collect();
    let mut info = facts_of(this);
    info.parent = Some(viewport.ids.parent);
    if CLOSES.with(|closes| closes.borrow().contains(&this)) {
        CLOSES.with(|closes| closes.borrow_mut().retain(|held| *held != this));
        info.events.push(egui::ViewportEvent::Close);
    }
    let mut input = RawInput {
        viewport_id: viewport.ids.this,
        events,
        hovered_files,
        dropped_files,
        // The pass lays out in the window as large as its facts say, as the OS gives it.
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, info.inner_rect.map_or(CHILD_SIZE, |inner| inner.size()))),
        ..RawInput::default()
    };
    input.time = Some(NOW.with(Cell::get));
    CHILDREN.with(|children| {
        let mut children = children.borrow_mut();
        if !children.contains(&viewport.ids.this) {
            children.push(viewport.ids.this);
        }
    });
    input.viewports = all_viewports();
    input.viewports.insert(viewport.ids.this, info);
    let mut output = ctx.run_ui(input, |ui| callback(ui));
    paint_textures(viewport.ids.this, &mut output.textures_delta);
    os_fronts(ctx);
    for command in &moves {
        os_applies(this, command);
    }
    keep_commands(&output);
    keep_tree(&mut output, viewport.ids.this);
}

fn keep_tree(output: &mut FullOutput, viewport: ViewportId) {
    let tree = tree_of(output);
    TREES.with(|kept| kept.borrow_mut().push((viewport, tree)));
    let mut shapes = Vec::new();
    let mut texts = Vec::new();
    for clipped in &output.shapes {
        flatten(&clipped.shape, clipped.clip_rect, clipped.transform_after_tessellation, &mut shapes, &mut texts);
    }
    SHAPES.with(|kept| kept.borrow_mut().push((viewport, shapes)));
    TEXTS.with(|kept| kept.borrow_mut().push((viewport, texts)));
    CURSORS.with(|kept| kept.borrow_mut().push((viewport, output.platform_output.cursor_icon)));
}

fn flatten(shape: &egui::Shape, clip_rect: Rect, transform: egui::emath::TSTransform, into: &mut Vec<egui::Shape>, texts: &mut Vec<PaintedText>) {
    match shape {
        egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| flatten(shape, clip_rect, transform, into, texts)),
        egui::Shape::PaintChunk(shapes) => shapes.iter().for_each(|clipped| {
            flatten(
                &clipped.shape,
                clip_rect.intersect(transform * clipped.clip_rect),
                transform * clipped.transform_after_tessellation,
                into,
                texts,
            );
        }),
        shape => {
            if let egui::Shape::Text(text) = shape {
                let visible_bounds = clip_rect.intersect(transform * text.visual_bounding_rect());
                texts.push(PaintedText { text: text.galley.text().to_owned(), clip_rect, visible_bounds });
            }
            into.push(shape.clone());
        }
    }
}

/// An OS window as macOS runs egui's window commands on it through winit, in desktop points with y down: a position
/// moves the frame's top-left corner at its current size (`setFrameOrigin`); a size keeps the frame's bottom-left
/// corner (`setContentSize`), so a change of height moves the top edge; the largest size in force clamps the current
/// size the same way, and every size the window takes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AppKitWindow {
    /// Where the window is.
    pub rect: Rect,
    max: Option<Vec2>,
}

impl AppKitWindow {
    /// A window at `rect` whose largest size is `max`, the limit the commands of earlier frames left in force.
    pub fn new(rect: Rect, max: Option<Vec2>) -> Self {
        AppKitWindow { rect, max }
    }

    /// Runs `commands` in order.
    pub fn run(&mut self, commands: &[ViewportCommand]) {
        for command in commands {
            match command {
                ViewportCommand::OuterPosition(to) => self.rect = Rect::from_min_size(*to, self.rect.size()),
                ViewportCommand::InnerSize(size) => self.content_size(*size),
                ViewportCommand::MinInnerSize(least) => self.content_size(self.rect.size().max(*least)),
                ViewportCommand::MaxInnerSize(most) => {
                    self.max = Some(*most);
                    self.content_size(self.rect.size());
                }
                _ => {}
            }
        }
    }

    fn content_size(&mut self, size: Vec2) {
        let size = self.max.map_or(size, |max| size.min(max));
        self.rect = Rect::from_min_size(Pos2::new(self.rect.min.x, self.rect.max.y - size.y), size);
    }
}

/// A painted text and the clip rectangle through which it shows.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct PaintedText {
    /// The text of the galley.
    pub text: String,
    /// Its clip rectangle in the window's points.
    pub clip_rect: Rect,
    /// The bounds of the text's paint that intersect its clip, in window points.
    pub visible_bounds: Rect,
}

/// What a frame sent out.
#[non_exhaustive]
pub struct Out {
    /// The window commands of every pass of the frame, in pass order. Those of one pass are in the order of `builders`,
    /// though a window system gets them in no set order.
    pub commands: Vec<(ViewportId, ViewportCommand)>,
    /// The windows AppKit put in front of the others at their level, in order, each before the commands of the pass that
    /// asked for it: on macOS.
    pub fronted: Vec<ViewportId>,
    /// Whether the desktop is macOS's.
    mac: bool,
    /// How each viewport asked to open or change its window: the root first, then the children in the order their windows
    /// opened, then those the window system refused.
    pub builders: Vec<(ViewportId, ViewportBuilder)>,
    /// The AccessKit tree each viewport's pass produced, in pass order: the children's first, as they run inside the
    /// root's pass.
    pub trees: Vec<(ViewportId, AccessTree)>,
    /// The shapes each viewport's pass painted, nested shapes flattened, in the order of `trees`.
    pub shapes: Vec<(ViewportId, Vec<egui::Shape>)>,
    /// The texts each viewport's pass painted with their clip rectangles, in the order of `trees`.
    pub texts: Vec<(ViewportId, Vec<PaintedText>)>,
    /// The system cursor each viewport's pass asked its window for, in the order of `trees`.
    pub cursors: Vec<(ViewportId, egui::CursorIcon)>,
    /// How soon the root window asked for its next pass; `Duration::MAX` when it asked for none.
    pub root_repaint: std::time::Duration,
}

impl Out {
    /// How many times `window` was put in front of the others without the focus: by AppKit on macOS, where a level change
    /// moves no window, and elsewhere by the command for the topmost level.
    pub fn raises(&self, window: ViewportId) -> usize {
        if self.mac {
            return self.fronted.iter().filter(|id| **id == window).count();
        }
        let on_top = ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop);
        self.commands.iter().filter(|(id, command)| *id == window && *command == on_top).count()
    }
}

/// A context with the runtime installed whose child viewports are OS windows.
#[non_exhaustive]
pub struct Windows {
    /// The installed context.
    pub ctx: Context,
    root_info: RefCell<ViewportInfo>,
    root: RefCell<RootEnv>,
    app_modal: Cell<Option<ViewportId>>,
    external_modal: Cell<bool>,
    window_input: Cell<WindowInput>,
    commands: RefCell<CommandInput>,
}

impl Default for Windows {
    fn default() -> Self {
        Self::new()
    }
}

impl Windows {
    /// The running build's shell and a scripted system.
    pub fn new() -> Self {
        Self::with(InstallSpec::new(ShellInfo::default(), Arc::new(FakeSystem::new())))
    }

    /// A context installed with `spec`.
    pub fn with(spec: InstallSpec) -> Self {
        let ctx = Frames::uninstalled().ctx;
        ctx.set_embed_viewports(false);
        assert!(craft_ui::install(&ctx, spec).is_ok(), "the context takes the runtime once");
        Context::set_immediate_viewport_renderer(render_child);
        CHILD_EVENTS.with(|events| events.borrow_mut().clear());
        FILES_VIEWPORT.with(|to| to.set(None));
        CHILD_FILES.with(|files| *files.borrow_mut() = Default::default());
        CHILD_MODIFIERS.with(|held| held.set(Modifiers::NONE));
        CHILD_INFO.with(|info| *info.borrow_mut() = ViewportInfo::default());
        OWN_INFO.with(|own| own.borrow_mut().clear());
        LISTED.with(|listed| *listed.borrow_mut() = None);
        CHILDREN.with(|children| children.borrow_mut().clear());
        FOCUSED.with(|focused| focused.set(None));
        CLOSES.with(|closes| closes.borrow_mut().clear());
        STACK.with(|stack| *stack.borrow_mut() = WindowStack::default());
        os_opens(ViewportId::ROOT, &ViewportBuilder::default());
        REFUSED.with(|refused| refused.borrow_mut().clear());
        COMMANDS.with(|kept| kept.borrow_mut().clear());
        FRONTED.with(|kept| kept.borrow_mut().clear());
        BUILDERS.with(|kept| kept.borrow_mut().clear());
        TEXTURES.with(|textures| textures.borrow_mut().clear());
        NOW.with(|now| now.set(0.0));
        Windows {
            ctx,
            root_info: RefCell::new(ViewportInfo::default()),
            root: RefCell::new(RootEnv::default()),
            app_modal: Cell::new(None),
            external_modal: Cell::new(false),
            window_input: Cell::new(WindowInput::Live),
            commands: RefCell::new(CommandInput::new()),
        }
    }

    /// The window facts child passes report from now on.
    pub fn child_info(&self, info: ViewportInfo) {
        CHILD_INFO.with(|kept| *kept.borrow_mut() = info);
    }

    /// The window facts the child `viewport` reports from now on: its own, in place of those
    /// [`child_info`](Self::child_info) gives every child opened from the root, so two such windows lie apart.
    pub fn own_info(&self, viewport: ViewportId, info: ViewportInfo) {
        OWN_INFO.with(|own| {
            let mut own = own.borrow_mut();
            own.retain(|(held, _)| *held != viewport);
            own.push((viewport, info));
        });
    }

    /// The window facts the root's input lists for every child from now on, whatever the child's own passes see: eframe's
    /// listing of a child window can stay passes behind the child's own pass, which reads the window (wordcraft#8838).
    /// `None` lists what the children's passes see.
    pub fn child_listed(&self, info: Option<ViewportInfo>) {
        LISTED.with(|kept| *kept.borrow_mut() = info);
    }

    /// The window facts `viewport` reports: its own for a nested child, a window showing a lifted layer or a child given
    /// facts by [`own_info`](Self::own_info), else those
    /// [`child_info`](Self::child_info) gave, with the focus [`focus`](Self::focus) gave.
    pub fn facts(&self, viewport: ViewportId) -> ViewportInfo {
        facts_of(viewport)
    }

    /// Whether `window` stands in front of `other`: at a higher level, or at the same one and raised there later. Two that
    /// one pass's output raised have no order, so neither is in front.
    pub fn in_front(&self, window: ViewportId, other: ViewportId) -> bool {
        let came = |id: ViewportId| STACK.with(|stack| stack.borrow().windows.iter().find(|(held, _)| *held == id).map(|(_, window)| window.raised));
        came(window).zip(came(other)).is_some_and(|(window, other)| window > other)
    }

    /// Focuses the child `viewport`'s window and unfocuses every other child's, overriding the focus in
    /// [`child_info`](Self::child_info): from the next frame on their facts say so, and each open window whose focus
    /// changed gets `Event::WindowFocused`. The window comes in front of the others at its level, as a click on it
    /// brings it.
    pub fn focus(&self, viewport: ViewportId) {
        STACK.with(|stack| {
            let WindowStack { step, windows, .. } = &mut *stack.borrow_mut();
            *step += 1;
            if let Some((_, window)) = windows.iter_mut().find(|(held, _)| *held == viewport) {
                window.place(*step);
            }
        });
        let mut open = CHILDREN.with(|children| children.borrow().clone());
        if !open.contains(&viewport) {
            open.push(viewport);
        }
        let before: Vec<_> = open.iter().map(|&id| facts_of(id).focused).collect();
        FOCUSED.with(|focused| focused.set(Some(viewport)));
        for (id, was) in open.into_iter().zip(before) {
            let now = id == viewport;
            if was != Some(now) {
                self.send(id, vec![Event::WindowFocused(now)]);
            }
        }
    }

    /// Has the window system ask the child `viewport` to close: its next pass reports one close request, and no other
    /// child's does.
    pub fn close(&self, viewport: ViewportId) {
        CLOSES.with(|closes| closes.borrow_mut().push(viewport));
    }

    /// Refuses to open `viewport` without running its UI callback.
    pub fn refuse(&self, viewport: ViewportId) {
        REFUSED.with(|refused| refused.borrow_mut().push((viewport, 0)));
    }

    /// Returns the number of attempts to open a refused viewport.
    pub fn refused_attempts(&self, viewport: ViewportId) -> usize {
        REFUSED.with(|refused| refused.borrow().iter().find(|(id, _)| *id == viewport).map_or(0, |(_, attempts)| *attempts))
    }

    /// The modifiers held in the child's window, which its passes report from now on.
    pub fn child_modifiers(&self, held: Modifiers) {
        CHILD_MODIFIERS.with(|kept| kept.set(held));
    }

    /// The window in which the app's own egui code shows a modal (`FrameInput::app_modal`), from the next frame on.
    pub fn app_modal(&self, viewport: Option<ViewportId>) {
        self.app_modal.set(viewport);
    }

    /// Whether a native dialog outside the app holds the input (`FrameInput::external_modal`), from the next frame on.
    pub fn external_modal(&self, open: bool) {
        self.external_modal.set(open);
    }

    /// The window-input policy every following frame's input gives, as a host's `FrameInput::window_input` does.
    pub fn window_input(&self, policy: WindowInput) {
        self.window_input.set(policy);
    }

    /// The window facts the root viewport reports from now on.
    pub fn root_info(&self, info: ViewportInfo) {
        *self.root_info.borrow_mut() = info;
    }

    /// The app's root values every frame gives from now on, the defaults until then.
    pub fn root_env(&self, root: RootEnv) {
        *self.root.borrow_mut() = root;
    }

    /// The command input every following frame is given, as an app's `FrameInput.commands`: its catalog, states and
    /// gate.
    pub fn commands(&self, commands: CommandInput) {
        *self.commands.borrow_mut() = commands;
    }

    /// Gives the next frame's pass of the child `viewport` these `events`, as a popup window's, which runs inside its
    /// opener's pass.
    pub fn send(&self, viewport: ViewportId, events: Vec<Event>) {
        CHILD_EVENTS.with(|kept| kept.borrow_mut().extend(events.into_iter().map(|event| (Some(viewport), event))));
    }

    /// One frame: `root` events go to the root viewport, `child` events to the first child pass, and each other child
    /// gets the events [`send`](Self::send) gave it. Returns what the frame sent out.
    pub fn frame(&self, root: Vec<Event>, child: Vec<Event>, ui: impl FnMut(&mut Ui)) -> Out {
        self.frame_with_files(root, child, FilesOver::Root, Vec::new(), Vec::new(), ui)
    }

    /// [`frame`](Self::frame) where the next pass of the window `over` also gets the OS files hovering over it and the
    /// files dropped on it. The other window gets none, as the OS sends them only to the window under the pointer.
    pub fn frame_with_files(
        &self,
        root: Vec<Event>,
        child: Vec<Event>,
        over: FilesOver,
        hovered: Vec<HoveredFile>,
        dropped: Vec<String>,
        ui: impl FnMut(&mut Ui),
    ) -> Out {
        let (root_files, child_files) = match over {
            FilesOver::Root => ((hovered, dropped), Default::default()),
            FilesOver::Child => (Default::default(), (hovered, dropped)),
        };
        self.run(root, child, root_files, None, child_files, ui)
    }

    /// [`frame`](Self::frame) where the next pass of the child `viewport` also gets the OS files hovering over its window
    /// and the files dropped on it. No other window gets them.
    pub fn frame_with_files_over(
        &self,
        root: Vec<Event>,
        viewport: ViewportId,
        hovered: Vec<HoveredFile>,
        dropped: Vec<String>,
        ui: impl FnMut(&mut Ui),
    ) -> Out {
        self.run(root, Vec::new(), Default::default(), Some(viewport), (hovered, dropped), ui)
    }

    /// One frame in which the root gets `root_files`, hovering and dropped, and the child `to`, or else the next child
    /// pass, gets `child_files`.
    fn run(
        &self,
        root: Vec<Event>,
        child: Vec<Event>,
        (root_hovered, root_dropped): (Vec<HoveredFile>, Vec<String>),
        to: Option<ViewportId>,
        child_files: (Vec<HoveredFile>, Vec<String>),
        ui: impl FnMut(&mut Ui),
    ) -> Out {
        CHILD_EVENTS.with(|events| events.borrow_mut().extend(child.into_iter().map(|event| (None, event))));
        let root_dropped: Vec<egui::DroppedFileHandle> =
            root_dropped.into_iter().map(|name| Arc::new(DroppedPath(name.into())) as egui::DroppedFileHandle).collect();
        FILES_VIEWPORT.with(|viewport| viewport.set(to));
        CHILD_FILES.with(|files| *files.borrow_mut() = child_files);
        TREES.with(|kept| kept.borrow_mut().clear());
        SHAPES.with(|kept| kept.borrow_mut().clear());
        TEXTS.with(|kept| kept.borrow_mut().clear());
        CURSORS.with(|kept| kept.borrow_mut().clear());
        if !input_pending(&self.ctx) {
            set_input(
                &self.ctx,
                FrameInput::new(self.root.borrow().clone())
                    .app_modal(self.app_modal.get())
                    .external_modal(self.external_modal.get())
                    .window_input(self.window_input.get())
                    .commands(self.commands.borrow().clone()),
            );
        }
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, ROOT_SIZE)),
            events: root,
            hovered_files: root_hovered,
            dropped_files: root_dropped,
            ..RawInput::default()
        };
        input.time = Some(NOW.with(|now| {
            now.set(now.get() + FRAME_SECONDS);
            now.get()
        }));
        ROOT_INFO.with(|info| *info.borrow_mut() = self.root_info.borrow().clone());
        input.viewports = all_viewports();
        STACK.with(|stack| stack.borrow_mut().mac = os_of(&self.ctx) == Os::Mac);
        let mut output = self.ctx.run_ui(input, ui);
        CHILD_EVENTS.with(|events| events.borrow_mut().clear());
        // A child the frame no longer shows has closed: like an integration, the kit drops its window, so later inputs
        // stop listing it (and what its last pass left, such as a modal, stops counting), and a window opened again
        // opens anew.
        let shown = |id: &ViewportId| output.viewport_output.contains_key(id);
        CHILDREN.with(|children| children.borrow_mut().retain(shown));
        OWN_INFO.with(|own| own.borrow_mut().retain(|(id, _)| shown(id)));
        BUILDERS.with(|kept| kept.borrow_mut().retain(|(id, _)| shown(id)));
        STACK.with(|stack| stack.borrow_mut().windows.retain(|(id, _)| shown(id)));
        paint_textures(ViewportId::ROOT, &mut output.textures_delta);
        os_fronts(&self.ctx);
        keep_commands(&output);
        keep_tree(&mut output, ViewportId::ROOT);
        let builders = in_opening_order(&output).into_iter().map(|(id, viewport)| (id, viewport.builder.clone())).collect();
        let root_repaint = output.viewport_output.get(&ViewportId::ROOT).map_or(std::time::Duration::MAX, |viewport| viewport.repaint_delay);
        Out {
            commands: COMMANDS.with(|kept| std::mem::take(&mut *kept.borrow_mut())),
            fronted: FRONTED.with(|kept| std::mem::take(&mut *kept.borrow_mut())),
            mac: STACK.with(|stack| stack.borrow().mac),
            builders,
            trees: TREES.with(|kept| std::mem::take(&mut *kept.borrow_mut())),
            shapes: SHAPES.with(|kept| std::mem::take(&mut *kept.borrow_mut())),
            texts: TEXTS.with(|kept| std::mem::take(&mut *kept.borrow_mut())),
            cursors: CURSORS.with(|kept| std::mem::take(&mut *kept.borrow_mut())),
            root_repaint,
        }
    }
}
