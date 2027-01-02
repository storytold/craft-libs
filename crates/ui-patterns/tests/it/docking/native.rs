//! Native dock windows: when a float gets an OS window, what the dock records when the OS moves it, the OS close, and
//! docking the whole window by dragging its title row. A context menu opened in a palette places its popup window as
//! it places the menu in the main window; the palette's own menus keep their place and take the arrow keys in theirs.

use craft_behavior::dock::{Action, Column, DockEdge, DockPlacement, Floating, Group, Layout, Node, Permissions, SplitSize, Target, Workspace};
use craft_behavior::placement::Placement;
use craft_behavior::value::{EditEvent, Mixed};
use craft_behavior::{Axis, Intent, Monitor, MonitorKey};
use craft_host::target::{Backend, Caps, Os, ShellInfo};
use craft_ui::buttons::Button;
use craft_ui::choice::Segmented;
use craft_ui::contract::Role;
use craft_ui::contract::{Bind, BodyCx, DropMark, Entry, PlainData, Show as _, ShowContainer as _, SizeLimits, Tracked};
use craft_ui::display::Text;
use craft_ui::docking::{
    DividerKind, DockConfig, DockGrid, DockPanels, DockSizes, GroupAt, HidePanels, PanelKey, PanelSpec, PanelSpecs, SourceKind, native,
};
use craft_ui::menu::{GroupItem, Menu, MenuItem, PanelRow};
use craft_ui::patterns::dock::DockArea;
use craft_ui::pickers::{ComboBox, Select};
use craft_ui::popover::DropVeil;
use craft_ui::runtime::InstallSpec;
use craft_ui::runtime::commands::{AppCatalog, Binding, CommandDef, CommandInput, CommandSet as _, EditCommands, FirePhase, Scope};
use craft_ui::runtime::env::{RootEnv, Scale};
use craft_ui::runtime::frame::take_output;
use craft_ui::runtime::windows::ResizeEdge;
use craft_ui::runtime::{drag, keys};
use craft_ui::testing::access::{AccessTree, focused_key};
use craft_ui::testing::focus::key_release;
use craft_ui::testing::input::{key_press, key_repeat};
use craft_ui::testing::pointer::{gone, moved, press, release, secondary};
use craft_ui::testing::trial;
use craft_ui::testing::windows::{DesktopPointer, FakeSystem, HeldButtons, NativeWindow, is_lifted, set_native_window};
use craft_ui::text::{NumberField, TextField};
use craft_ui_test_kit::windows::{AppKitWindow, FilesOver, Out, Windows};
use egui::{
    Event, HoveredFile, Key, Modifiers, Pos2, Rect, Shape, Ui, Vec2, ViewportBuilder, ViewportCommand, ViewportEvent, ViewportId, ViewportInfo,
};
use std::cell::Cell;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

/// The root window and the palette overlap; the palette is the larger.
const ROOT_AT: Rect = Rect { min: Pos2::new(100.0, 100.0), max: Pos2::new(300.0, 300.0) };
const PALETTE_AT: Rect = Rect { min: Pos2::new(200.0, 150.0), max: Pos2::new(600.0, 450.0) };
const PALETTE_TITLE: &str = "Tools";

/// The palettes are named `PALETTE_TITLE` and have `rights`. `least` sets their minimum size to `PALETTE_LEAST`.
/// `most` sets their maximum size to `PALETTE_MOST`, except panel 2's. `stepped` lays panel 1's content in a grid, as a
/// toolbar's that never collapses, beside a canvas. `sized` floats them at `PALETTE_FLOAT`. `fits` makes their windows
/// fit their content (`PanelSpec::float_fits_content`).
#[derive(Clone, Copy, PlainData)]
struct Specs {
    rights: Permissions,
    least: bool,
    most: bool,
    stepped: bool,
    sized: bool,
    fits: bool,
}

impl Specs {
    /// Palettes with `rights`.
    fn with(rights: Permissions) -> Tracked<Specs> {
        Tracked::new(Specs { rights, least: false, most: false, stepped: false, sized: false, fits: false })
    }
}

impl PanelSpecs<u32> for Specs {
    fn spec(&self, panel: &u32) -> PanelSpec {
        match (self.stepped, *panel) {
            (true, 1) => PanelSpec::new(PALETTE_TITLE).grid(tools_grid()),
            (true, _) => PanelSpec::new("Canvas"),
            _ if self.least => PanelSpec::new(PALETTE_TITLE).limits(SizeLimits::at_least(PALETTE_LEAST)),
            _ if self.most && *panel != 2 => PanelSpec::new(PALETTE_TITLE).limits(SizeLimits::at_most(PALETTE_MOST)),
            _ if self.sized => PanelSpec::new(PALETTE_TITLE).float_size(PALETTE_FLOAT),
            _ if self.fits => PanelSpec::new(PALETTE_TITLE).float_fits_content(),
            _ => PanelSpec::new(PALETTE_TITLE),
        }
    }

    fn permissions(&self, _: &u32) -> Permissions {
        if self.stepped { Permissions::ALL.collapses(false) } else { self.rights }
    }
}

/// Palette panels with empty bodies.
struct Palettes;

impl DockPanels<u32> for Palettes {
    fn body(&mut self, _: &u32, _: &mut Ui, _: &mut BodyCx<'_>) {}
}

/// Palette panels whose body records, in each pass of its window, whether the window host knows the app moves that
/// window.
struct MoveProbe(Vec<bool>);

impl DockPanels<u32> for MoveProbe {
    fn body(&mut self, _: &u32, ui: &mut Ui, _: &mut BodyCx<'_>) {
        let ctx = ui.ctx();
        self.0.push(craft_ui::testing::windows::moved_by_app(ctx, ctx.viewport_id()));
    }
}

/// A dock window's OS window is opened as one the app moves: its first pass knows it before the pass ends, where the
/// Windows hit test is routed, so the system never takes the title row's band for its own move loop.
#[trial]
fn a_native_dock_window_is_moved_by_the_app_from_its_first_pass() {
    let windows = Windows::new();
    windows.root_info(info(true, ROOT_AT));
    windows.child_info(info(true, PALETTE_AT));
    let mut window = float();
    let mut saved = Placement::new(PALETTE_AT.size().into(), 1.0);
    saved.position_px = Some([PALETTE_AT.min.x as i32, PALETTE_AT.min.y as i32]);
    window.native = Some(saved);
    let mut workspace = Arc::new(Workspace::new(Layout::new(None, vec![window])));
    let mut probe = MoveProbe(Vec::new());
    windows.frame(vec![], vec![], |ui| {
        let config = DockConfig::default().native_windows(true);
        let _ = DockArea::new("Native dock", Bind::bound(&mut workspace), &Specs::with(Permissions::ALL), &mut probe, config).show(ui);
    });
    assert!(!probe.0.is_empty(), "the window's first frame runs the panel's body");
    assert!(probe.0.iter().all(|known| *known), "every pass of the window knows the app moves it: {:?}", probe.0);
}

/// A dock restored with a native float in the second pass of the first frame, as an app that lays out its window in
/// the first pass and shows its dock in the next: the float's window paints during the frame's run, before the run's
/// output reaches the renderer the windows share, so its texture changes must come after the first pass's
/// allocations (the font atlas). The kit's renderer panics on a change to a texture it has not allocated.
#[trial]
fn a_dock_restored_with_a_native_float_in_a_later_pass_of_the_first_frame_paints() {
    let windows = Windows::new();
    windows.root_info(info(true, ROOT_AT));
    windows.child_info(info(true, PALETTE_AT));
    let mut window = float();
    window.native = Some(Placement::new(PALETTE_AT.size().into(), 1.0));
    let mut workspace = Arc::new(Workspace::new(Layout::new(None, vec![window])));
    let mut probe = MoveProbe(Vec::new());
    let mut passes = 0;
    windows.frame(vec![], vec![], |ui| {
        passes += 1;
        if passes == 1 {
            ui.label("Starting");
            ui.ctx().request_discard("the dock shows in the next pass");
            return;
        }
        let config = DockConfig::default().native_windows(true);
        let _ = DockArea::new("Native dock", Bind::bound(&mut workspace), &Specs::with(Permissions::ALL), &mut probe, config).show(ui);
    });
    assert_eq!(passes, 2, "the first frame runs two passes");
    assert!(!probe.0.is_empty(), "the float's window runs its pass in the second one");
}

/// The dock records a move the OS made to its native window, and nothing while the OS reports what the model holds.
#[trial]
fn the_dock_records_where_the_os_put_its_native_window() {
    let windows = Windows::new();
    windows.root_info(info(true, ROOT_AT));
    let mut window = Floating::single(100, vec![1], 0, Rect::from_min_size(Pos2::new(40.0, 40.0), Vec2::new(300.0, 200.0)));
    let mut saved = Placement::new(PALETTE_AT.size().into(), 1.0);
    saved.position_px = Some([200, 150]);
    window.native = Some(saved);
    let mut workspace = Arc::new(Workspace::new(Layout::new(None, vec![window])));
    let run = |workspace: &mut Arc<Workspace<u32>>| {
        let mut actions = Vec::new();
        windows.frame(vec![], vec![], |ui| {
            let config = DockConfig::default().native_windows(true);
            let shown = DockArea::new("Native dock", Bind::bound(workspace), &Specs::with(Permissions::ALL), &mut Palettes, config).show(ui);
            actions.extend(shown.actions);
        });
        actions
    };
    windows.child_info(info(true, PALETTE_AT));
    for _ in 0..3 {
        run(&mut workspace);
    }
    let rest = run(&mut workspace);
    assert!(rest.iter().all(|action| !matches!(action, Action::SetNative { .. })), "at rest: {rest:?}");
    let moved = PALETTE_AT.translate(Vec2::new(-120.0, 40.0));
    windows.child_info(info(true, moved));
    let after = run(&mut workspace);
    let recorded = |action: &Action<u32>| matches!(action, Action::SetNative { placement: Some(p), .. } if p.position_px == Some([80, 190]));
    assert!(after.iter().any(recorded), "the OS move is recorded: {after:?}");
}

/// A float made in the app window, never shown in an OS window: the dock opens it native over its place there, where
/// the host opens OS windows and reports where they are, and records where the OS put it. On Wayland, which reports
/// no positions, it shows in the app window.
#[trial]
fn a_float_opens_an_os_window_where_the_host_reports_window_positions() {
    let opened = |windows: Windows| {
        windows.root_info(info(true, ROOT_AT));
        windows.child_info(info(true, PALETTE_AT));
        let mut workspace = Arc::new(Workspace::new(Layout::new(None, vec![float()])));
        let (mut child, mut recorded) = (false, false);
        for _ in 0..3 {
            let out = windows.frame(vec![], vec![], |ui| {
                let shown =
                    DockArea::new("Native dock", Bind::bound(&mut workspace), &Specs::with(Permissions::ALL), &mut Palettes, DockConfig::default())
                        .show(ui);
                recorded |= shown.actions.iter().any(|action| matches!(action, Action::SetNative { .. }));
            });
            child |= out.builders.iter().any(|(viewport, _)| *viewport != ViewportId::ROOT);
        }
        (child, recorded)
    };
    assert_eq!(opened(Windows::new()), (true, true), "an OS window opens and its placement is recorded");
    let wayland = ShellInfo::default().os(Os::Linux).backend(Backend::Wayland).caps(Caps::native(Os::Linux));
    assert_eq!(opened(Windows::with(InstallSpec::new(wayland, Arc::new(FakeSystem::new())))), (false, false), "Wayland: in the app window");
}

/// A native dock window's own title row is its only title bar, on macOS and elsewhere, with no frame decision
/// installed: the OS title bar and its buttons are hidden.
#[trial]
fn a_native_dock_window_shows_no_os_title_bar() {
    let builder = |os: Os| {
        let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), Arc::new(FakeSystem::new())));
        windows.root_info(info(true, ROOT_AT));
        windows.child_info(info(true, PALETTE_AT));
        let mut workspace = Arc::new(Workspace::new(Layout::new(None, vec![float()])));
        let out = windows.frame(vec![], vec![], |ui| {
            DockArea::new("Native dock", Bind::bound(&mut workspace), &Specs::with(Permissions::ALL), &mut Palettes, DockConfig::default()).show(ui);
        });
        out.builders.into_iter().find(|(viewport, _)| *viewport != ViewportId::ROOT).map(|(_, builder)| builder).expect("an OS window opens")
    };
    let mac = builder(Os::Mac);
    assert_eq!((mac.titlebar_shown, mac.titlebar_buttons_shown, mac.fullsize_content_view), (Some(false), Some(false), Some(true)), "macOS");
    for os in [Os::Linux, Os::Windows] {
        assert_eq!(builder(os).decorations, Some(false), "{os:?}");
    }
}

/// A native float's OS window opens at the float's own size, not at what its content measured.
#[trial]
fn a_native_float_opens_at_its_own_size() {
    let windows = Windows::new();
    windows.root_info(info(true, ROOT_AT));
    let mut workspace = Arc::new(Workspace::new(Layout::new(None, vec![float()])));
    let mut sizes = Vec::new();
    for _ in 0..3 {
        let out = windows.frame(vec![], vec![], |ui| {
            DockArea::new("Native dock", Bind::bound(&mut workspace), &Specs::with(Permissions::ALL), &mut Palettes, DockConfig::default()).show(ui);
        });
        sizes.extend(out.builders.into_iter().filter(|(viewport, _)| *viewport != ViewportId::ROOT).map(|(_, builder)| builder.inner_size));
    }
    let size = float().rect.size();
    assert_eq!(sizes.first(), Some(&Some(size)), "{size:?} asked, {sizes:?} opened");
    assert!(sizes.iter().flatten().all(|shown| *shown == size), "{size:?} asked, {sizes:?} opened");
}

/// The OS close of a native float closes its window when every panel may close, and leaves it open otherwise.
#[trial]
fn the_os_close_of_a_native_float_closes_it_when_its_panels_may_close() {
    let closed = |rights: Permissions| {
        let windows = Windows::new();
        windows.root_info(info(true, ROOT_AT));
        windows.child_info(info(true, PALETTE_AT));
        let mut workspace = Arc::new(Workspace::new(Layout::new(None, vec![float()])));
        let run = |workspace: &mut Arc<Workspace<u32>>| {
            let mut actions = Vec::new();
            windows.frame(vec![], vec![], |ui| {
                actions.extend(
                    DockArea::new("Native dock", Bind::bound(workspace), &Specs::with(rights), &mut Palettes, DockConfig::default()).show(ui).actions,
                );
            });
            actions.iter().any(|action| matches!(action, Action::CloseWindow { .. }))
        };
        for _ in 0..3 {
            run(&mut workspace);
        }
        windows.child_info(ViewportInfo { events: vec![ViewportEvent::Close], ..info(true, PALETTE_AT) });
        let mut closed = run(&mut workspace);
        windows.child_info(info(true, PALETTE_AT));
        for _ in 0..2 {
            closed |= run(&mut workspace);
        }
        closed
    };
    assert!(closed(Permissions::ALL), "a closable palette's window closes");
    assert!(!closed(Permissions::ALL.closable(false)), "a window with a panel that may not close stays");
}

/// The main window, one docked group filling it, and a native palette window away from it.
const MAIN_AT: Rect = Rect { min: Pos2::new(100.0, 100.0), max: Pos2::new(900.0, 700.0) };
const FLOAT_AT: Rect = Rect { min: Pos2::new(1000.0, 150.0), max: Pos2::new(1400.0, 450.0) };
/// A point of the palette's title row, clear of the lights and the actions, in the palette's coordinates.
const ROW_AT: Pos2 = Pos2::new(150.0, 10.0);
/// A desktop point over the middle of the main window's group.
const OVER_GROUP: Pos2 = Pos2::new(550.0, 400.0);

/// How far from the pressed point the trials' drags on Windows are when the app hands the move to the OS.
const HANDED_AFTER: Vec2 = Vec2::new(30.0, 20.0);

/// The count of cells that stands for content of a fixed size, and that size.
const BLOCK: usize = usize::MAX;
const BLOCK_SIZE: Vec2 = Vec2::new(200.0, 600.0);

/// The grid of the stepped palette's content, as a toolbar's.
fn tools_grid() -> DockGrid {
    DockGrid::new(40.0, 32.0, 6)
}

/// A palette whose content lays out in a grid (a toolbar): its column has steps and its window fits its content. With
/// `cells`, the content is that many tool cells in as many grid columns as its width holds, so fewer steps make it
/// taller; without, two lines of text. With [`BLOCK`] cells it is one block of [`BLOCK_SIZE`] at any width.
struct SteppedPalette {
    cells: usize,
}

impl DockPanels<u32> for SteppedPalette {
    fn body(&mut self, panel: &u32, ui: &mut Ui, _: &mut BodyCx<'_>) {
        if *panel != 1 {
            return;
        }
        if self.cells == 0 {
            Text::new("One").show(ui);
            Text::new("Two").show(ui);
            return;
        }
        if self.cells == BLOCK {
            ui.allocate_space(BLOCK_SIZE);
            return;
        }
        // The body is the grid's width less the column's insets: one cell per step.
        let step = tools_grid().width(2) - tools_grid().width(1);
        let columns = (ui.available_width() / step).round().max(1.0) as usize;
        let rows = self.cells.div_ceil(columns);
        ui.allocate_space(Vec2::new(ui.available_width(), rows as f32 * step));
    }
}

/// A dock of one docked group and one native palette.
struct NativeDock {
    windows: Windows,
    workspace: Arc<Workspace<u32>>,
    stepped: bool,
    specs: Tracked<Specs>,
    /// The palette window's builder as the integration keeps it: each frame's builder patched onto it, which sends the
    /// window only the limits a builder carries.
    builder: Option<ViewportBuilder>,
    /// The palette's window: the first child window the dock opened.
    palette: Option<ViewportId>,
    /// The tree the palette window's pass produced in the last frame.
    palette_tree: Option<AccessTree>,
    /// The shapes the palette window's pass painted in the last frame.
    palette_shapes: Vec<Shape>,
    /// The shapes the main window's pass painted in the last frame.
    root_shapes: Vec<Shape>,
    /// The windows above the palettes that ran a pass in the last frame, each with the shapes it painted.
    lifted: Vec<(ViewportId, Vec<Shape>)>,
    /// The shapes each window painted in the last frame, in the order of their passes.
    painted: Vec<(ViewportId, Vec<Shape>)>,
    /// The commands every window got in the last frame.
    sent: Vec<(ViewportId, ViewportCommand)>,
    /// The windows AppKit put in front in the last frame.
    fronted: Vec<ViewportId>,
    /// How soon the main window asked for its next frame in the last one.
    root_repaint: Duration,
    /// Whether Auto-Collapse Iconic Panels is on in the frames of a collapsed palette.
    auto_collapse: bool,
    /// The panel the next frame asks the dock to raise (`DockArea::raise`).
    raise: Option<u32>,
    /// The tool cells of a stepped palette ([`SteppedPalette`]).
    cells: usize,
    /// Whether the floating windows have a grip title row (`DockConfig::floating_grip`).
    grip: bool,
    /// Whether every panel is a frame (`DockConfig::side_edge_zones`).
    frames: bool,
    /// Whether the workspace is locked with its sizes held (`DockConfig::lock_holds_sizes`).
    holds_sizes: bool,
    /// The width the app gives the palette in the next frame, before the dock draws, keeping the rest of the place
    /// `native::native_place` reads.
    widen: Option<f32>,
}

impl NativeDock {
    fn on(os: Os, system: Arc<FakeSystem>) -> Self {
        let palette = Floating::single(101, vec![1], 0, Rect::from_min_size(Pos2::new(40.0, 40.0), FLOAT_AT.size()));
        Self::with(os, system, palette, false)
    }

    /// The dock with a stepped palette of one step ([`SteppedPalette`]).
    fn stepped(os: Os, system: Arc<FakeSystem>) -> Self {
        let column = Column::new(vec![Group::new(vec![1], 0)]).with_steps(1);
        Self::with(os, system, Floating::new(102, column, Rect::from_min_size(Pos2::new(40.0, 40.0), FLOAT_AT.size())), true)
    }

    fn with(os: Os, system: Arc<FakeSystem>, palette: Floating<u32>, stepped: bool) -> Self {
        let mut dock = Self::unopened(os, system, palette, stepped, 0);
        dock.windows.child_info(info(true, FLOAT_AT));
        for _ in 0..3 {
            dock.frame(vec![]);
        }
        dock
    }

    /// The dock before its first frame, with a stepped palette of `cells` tool cells when `stepped`.
    fn unopened(os: Os, system: Arc<FakeSystem>, palette: Floating<u32>, stepped: bool, cells: usize) -> Self {
        let shell = ShellInfo::default().os(os).caps(Caps::native(os));
        let windows = Windows::with(InstallSpec::new(shell, system));
        windows.root_info(info(true, MAIN_AT));
        let workspace = Arc::new(Workspace::new(Layout::new(Some(Node::tabs(vec![2], 0)), vec![palette])));
        let specs = Tracked::new(Specs { rights: Permissions::ALL, least: false, most: false, stepped, sized: false, fits: false });
        NativeDock {
            windows,
            workspace,
            stepped,
            specs,
            builder: None,
            palette: None,
            palette_tree: None,
            palette_shapes: Vec::new(),
            root_shapes: Vec::new(),
            lifted: Vec::new(),
            painted: Vec::new(),
            sent: Vec::new(),
            fronted: Vec::new(),
            root_repaint: Duration::MAX,
            auto_collapse: false,
            raise: None,
            cells,
            grip: false,
            frames: false,
            holds_sizes: false,
            widen: None,
        }
    }

    /// One frame with `child` events for the palette's window: the dock's actions and the palette's window commands.
    fn frame(&mut self, child: Vec<Event>) -> (Vec<Action<u32>>, Vec<ViewportCommand>) {
        self.frame_with(vec![], child)
    }

    /// One frame with `root` events for the main window and `child` events for the palette's window.
    fn frame_with(&mut self, root: Vec<Event>, child: Vec<Event>) -> (Vec<Action<u32>>, Vec<ViewportCommand>) {
        let mut actions = Vec::new();
        let workspace = &mut self.workspace;
        let (mut palettes, mut stepped) = (Palettes, SteppedPalette { cells: self.cells });
        let panels: &mut dyn DockPanels<u32> = if self.stepped { &mut stepped } else { &mut palettes };
        let specs = &self.specs;
        let raise = self.raise.take();
        let (grip, frames, holds_sizes) = (self.grip, self.frames, self.holds_sizes);
        let widen = self.widen.take().zip(self.palette);
        // Another palette's pass may run first, which would get the events that name no window.
        let unnamed = match self.palette {
            Some(palette) => {
                self.windows.send(palette, child);
                Vec::new()
            }
            None => child,
        };
        let out = self.windows.frame(root, unnamed, |ui| {
            if let Some((width, viewport)) = widen {
                let mut place = native::native_place(ui.ctx(), &workspace.layout().floating[0], viewport).expect("the dock showed the palette");
                place.normal.size[0] = width;
                Arc::make_mut(workspace).apply(Action::set_native(1, Some(place)), false, |_| Permissions::ALL).expect("the model takes the place");
            }
            let config = DockConfig::default().floating_grip(grip).side_edge_zones(frames).lock_holds_sizes(holds_sizes);
            let mut area = DockArea::new("Native dock", Bind::bound(workspace), specs, &mut *panels, config);
            if holds_sizes {
                area = area.locked();
            }
            if let Some(panel) = raise {
                area = area.raise(panel);
            }
            actions.extend(area.show(ui).actions);
        });
        if self.palette.is_none() {
            self.palette = out.builders.iter().map(|(viewport, _)| *viewport).find(|viewport| *viewport != ViewportId::ROOT);
        }
        let palette = self.palette;
        self.palette_tree = out.trees.into_iter().find(|(viewport, _)| Some(*viewport) == palette).map(|(_, tree)| tree);
        let painted =
            |window: Option<ViewportId>| out.shapes.iter().find(|(viewport, _)| Some(*viewport) == window).map(|(_, shapes)| shapes.clone());
        self.palette_shapes = painted(palette).unwrap_or_default();
        self.root_shapes = painted(Some(ViewportId::ROOT)).unwrap_or_default();
        self.lifted = out.shapes.iter().filter(|(viewport, _)| is_lifted(&self.windows.ctx, *viewport)).cloned().collect();
        self.painted = out.shapes;
        self.sent = out.commands.clone();
        self.fronted = out.fronted.clone();
        self.root_repaint = out.root_repaint;
        for (_, builder) in out.builders.into_iter().filter(|(viewport, _)| Some(*viewport) == palette) {
            match self.builder.as_mut() {
                Some(kept) => {
                    let _ = kept.patch(builder);
                }
                None => self.builder = Some(builder),
            }
        }
        let commands = out.commands.into_iter().filter(|(viewport, _)| Some(*viewport) == palette).map(|(_, command)| command).collect();
        (actions, commands)
    }
}

/// A lock that holds the sizes leaves a native palette resizable: its window is the system's to resize.
#[trial]
fn a_lock_that_holds_sizes_leaves_a_native_palette_resizable() {
    for os in [Os::Windows, Os::Mac] {
        let mut dock = NativeDock::on(os, Arc::new(FakeSystem::new()));
        let resizable = |dock: &NativeDock| dock.builder.as_ref().expect("the palette's window opened").resizable;
        let free = resizable(&dock);
        assert_ne!(free, Some(false), "{os:?}: an unlocked palette resizes");
        dock.holds_sizes = true;
        for _ in 0..3 {
            dock.frame(vec![]);
        }
        assert_eq!(resizable(&dock), free, "{os:?}: the lock leaves the window resizable");
    }
}

/// The size of a locked native palette is recorded for the app window too, so the palette has that size once it shows
/// there. A move is not recorded, also when a resize follows it, and neither is the resize of a palette whose own panels
/// may not move.
#[trial]
fn a_locked_native_palette_records_its_size_for_the_app_window_and_no_move() {
    for os in [Os::Windows, Os::Mac] {
        let rect_after = |locked: bool, rights: Permissions, places: &[Rect]| {
            let mut dock = NativeDock::on(os, Arc::new(FakeSystem::new()));
            dock.specs = Tracked::new(Specs { rights, least: false, most: false, stepped: false, sized: false, fits: false });
            dock.holds_sizes = locked;
            dock.frame(vec![]);
            let start = dock.workspace.layout().floating[0].rect;
            for &place in places {
                dock.windows.child_info(info(true, place));
                for _ in 0..3 {
                    dock.frame(vec![]);
                }
            }
            let palette = &dock.workspace.layout().floating[0];
            let last = places.last().map(|place| place.size().into());
            assert_eq!(palette.native.as_ref().map(|native| native.normal.size), last, "{os:?}: the OS window's own place");
            (start, palette.rect)
        };
        let grown = Vec2::new(60.0, 40.0);
        let wider = Rect::from_min_size(FLOAT_AT.min, FLOAT_AT.size() + grown);
        let (start, free) = rect_after(false, Permissions::ALL, &[wider]);
        assert_eq!(free.size(), start.size() + grown, "{os:?}: an unlocked palette records its size");

        let locked = |places: &[Rect]| rect_after(true, Permissions::ALL, places).1;
        let resized = Rect::from_min_size(start.min, start.size() + grown);
        assert_eq!(locked(&[wider]), resized, "{os:?}: a locked one records it at its place");
        let by_the_left_top = Rect::from_min_max(FLOAT_AT.min - grown, FLOAT_AT.max);
        assert_eq!(locked(&[by_the_left_top]), Rect::from_min_max(start.min - grown, start.max), "{os:?}: the other corner stays");
        let away = Vec2::new(30.0, 20.0);
        assert_eq!(locked(&[FLOAT_AT.translate(away)]), start, "{os:?}: the lock refuses the move");
        assert_eq!(locked(&[FLOAT_AT.translate(away), wider.translate(away)]), resized, "{os:?}: a resize brings no move along");

        let mut fixed = Permissions::ALL;
        fixed.movable = false;
        assert_eq!(rect_after(true, fixed, &[wider]).1, start, "{os:?}: the panel's own permissions still count");
    }
}

/// A native palette that the system maximizes or shows in full screen keeps its own size for the app window, with and
/// without a lock.
#[trial]
fn the_size_of_a_maximized_native_palette_is_not_its_size_in_the_app_window() {
    for locked in [false, true] {
        for full_screen in [false, true] {
            let mut dock = NativeDock::on(Os::Windows, Arc::new(FakeSystem::new()));
            dock.holds_sizes = locked;
            dock.frame(vec![]);
            let start = dock.workspace.layout().floating[0].rect;
            let filled = Rect::from_min_size(Pos2::ZERO, Vec2::new(1920.0, 1040.0));
            let held = ViewportInfo { maximized: Some(!full_screen), fullscreen: Some(full_screen), ..info(true, filled) };
            dock.windows.child_info(held);
            for _ in 0..3 {
                dock.frame(vec![]);
            }
            assert_eq!(dock.workspace.layout().floating[0].rect, start, "locked: {locked}, full screen: {full_screen}");
        }
    }
}

/// A native palette that the user zooms on macOS keeps its own size for the app window too. The window still reports the
/// state it was created with there, and only the system tells of the zoom.
#[trial]
fn the_size_of_a_palette_zoomed_on_macos_is_not_its_size_in_the_app_window() {
    for (locked, zoomed) in [(false, true), (true, true), (true, false)] {
        let system = Arc::new(FakeSystem::new());
        let mut dock = NativeDock::on(Os::Mac, system.clone());
        dock.holds_sizes = locked;
        dock.frame(vec![]);
        let start = dock.workspace.layout().floating[0].rect;
        system.set_window_maximized(PALETTE_TITLE, zoomed);
        let filled = Rect::from_min_size(Pos2::ZERO, Vec2::new(1920.0, 1040.0));
        dock.windows.child_info(ViewportInfo { title: Some(PALETTE_TITLE.to_owned()), maximized: Some(false), ..info(true, filled) });
        for _ in 0..3 {
            dock.frame(vec![]);
        }
        let kept = dock.workspace.layout().floating[0].rect == start;
        assert_eq!(kept, zoomed, "locked: {locked}");
    }
}

/// `DockArea::raise` of a panel in a native palette focuses the palette's OS window once, in the pass it is given in;
/// a pass without it sends nothing.
#[trial]
fn a_raised_native_palette_gets_the_os_focus_once() {
    let mut dock = NativeDock::on(Os::Linux, Arc::new(FakeSystem::new()));
    let focus = |commands: &[ViewportCommand]| commands.iter().filter(|command| matches!(command, ViewportCommand::Focus)).count();
    let (_, settled) = dock.frame(vec![]);
    assert_eq!(focus(&settled), 0, "a pass without a raise focuses nothing");
    dock.raise = Some(1);
    let (_, raised) = dock.frame(vec![]);
    assert_eq!(focus(&raised), 1, "the raised palette's window gets the focus");
    let (_, after) = dock.frame(vec![]);
    assert_eq!(focus(&after), 0, "the raise is a request of its pass");
}

fn docks_window(actions: &[Action<u32>]) -> bool {
    actions.iter().any(|action| matches!(action, Action::MoveWindow { .. }))
}

fn outer_positions(commands: &[ViewportCommand]) -> Vec<Pos2> {
    commands.iter().filter_map(|command| if let ViewportCommand::OuterPosition(at) = command { Some(*at) } else { None }).collect()
}

/// Where the app moves windows itself (X11): a drag of the palette's title row moves the window so the pressed point
/// stays under the pointer, marks the main window's group under it, and the release docks the whole window there.
/// Escape puts the window back and docks nothing.
#[trial]
fn dragging_a_native_palette_by_its_title_row_docks_it_where_the_app_moves_windows() {
    // From the title row to the main window's group, in three moves the window follows.
    let step = (OVER_GROUP - (FLOAT_AT.min + ROW_AT.to_vec2())) / 3.0;
    let drag_over_group = |dock: &mut NativeDock| {
        let mut to = Vec::new();
        for events in [vec![moved(ROW_AT)], vec![press(ROW_AT)]] {
            dock.frame(events);
        }
        for _ in 0..3 {
            to.extend(outer_positions(&dock.frame(vec![moved(ROW_AT + step)]).1));
        }
        for _ in 0..2 {
            dock.frame(vec![]);
        }
        to
    };

    let mut dock = NativeDock::on(Os::Linux, Arc::new(FakeSystem::new()));
    let to = drag_over_group(&mut dock);
    assert_eq!(to.len(), 3, "the window follows each move: {to:?}");
    assert_eq!(to.last().map(|at| *at + ROW_AT.to_vec2()), Some(OVER_GROUP), "the pressed point stays under the pointer");
    assert!(drag::mark(&dock.windows.ctx).is_some(), "the group under the pointer shows the drop mark");
    let mut docked = false;
    for events in [vec![release(ROW_AT)], vec![], vec![]] {
        docked |= docks_window(&dock.frame(events).0);
    }
    assert!(docked, "the release docks the whole window");

    let mut dock = NativeDock::on(Os::Linux, Arc::new(FakeSystem::new()));
    drag_over_group(&mut dock);
    let (actions, commands) = dock.frame(vec![key_press(Key::Escape, Modifiers::NONE)]);
    assert_eq!(outer_positions(&commands).last(), Some(&FLOAT_AT.min), "Escape puts the window back");
    let mut docked = docks_window(&actions);
    for events in [vec![release(ROW_AT)], vec![], vec![]] {
        docked |= docks_window(&dock.frame(events).0);
    }
    assert!(!docked, "a cancelled move docks nothing");
}

/// Drags the palette's title row over the main window's group, with the palette on a display of `pixels_per_point`: the app
/// moves the window on X11, and the system on Windows.
fn drag_over_group(dock: &mut NativeDock, system: &FakeSystem, os: Os, pixels_per_point: f32) {
    if os == Os::Windows {
        hand_windows_move_to_os(dock, system, HANDED_AFTER);
        drag_on(dock, system, os, Vec2::ZERO, pixels_per_point);
        return;
    }
    let step = (OVER_GROUP - (FLOAT_AT.min + ROW_AT.to_vec2())) / 3.0;
    for events in [vec![moved(ROW_AT)], vec![press(ROW_AT)]] {
        dock.frame(events);
    }
    for _ in 0..3 {
        dock.frame(vec![moved(ROW_AT + step)]);
    }
}

/// Goes on with [`drag_over_group`] by `by` from the main window's group.
fn drag_on(dock: &mut NativeDock, system: &FakeSystem, os: Os, by: Vec2, pixels_per_point: f32) {
    if os == Os::Windows {
        let to = OVER_GROUP + by;
        dock.windows.child_info(scaled(true, Rect::from_min_size(to - ROW_AT.to_vec2(), FLOAT_AT.size()), pixels_per_point));
        system.set_pointer(Some([to.x, to.y]));
    } else {
        dock.frame(vec![moved(ROW_AT + by)]);
    }
}

/// The edges of `rect`, in points, on the pixels of a display of `scale`.
fn pixels(rect: Rect, scale: f32) -> [i32; 4] {
    [rect.min.x, rect.min.y, rect.max.x, rect.max.y].map(|at| (at * scale).round() as i32)
}

/// The top left corner and the size of `rect`, in points, on the pixels of a display of `scale`.
fn place(rect: Rect, scale: f32) -> ([i32; 2], [u32; 2]) {
    let [left, top, right, bottom] = pixels(rect, scale);
    ([left, top], [(right - left) as u32, (bottom - top) as u32])
}

/// On Windows and X11 a window of the window system's, not one of egui's, shows the lines of the mark over the main window,
/// on its pixels whatever the scale of the palette's display, and as the main window paints them while the app is away and
/// that window is hidden. The main window paints only the wash under it, and the palette nothing of the mark. The same window
/// stays while the drag goes on: it shows nothing while no target takes the palette, the app is away or the main window is
/// minimized, and closes with the palette. Another palette beside it changes nothing. On Windows nothing touches the palette
/// meanwhile: a change of its styles or of the focus ends the move loop of the system.
#[trial]
fn a_drop_mark_under_a_dragged_palette_shows_in_a_still_window_of_rects() {
    let cases = [(Os::Linux, 1.0, 1.0), (Os::Linux, 1.5, 1.5), (Os::Windows, 1.0, 1.0), (Os::Windows, 1.5, 1.5), (Os::Windows, 1.5, 1.0)];
    for (os, scale, palette_scale) in cases {
        let system = Arc::new(FakeSystem::new());
        let mut dock = NativeDock::unopened(os, Arc::clone(&system), single_float(101, 1), false, 0);
        let palettes = vec![single_float(101, 1), single_float(103, 3)];
        dock.workspace = Arc::new(Workspace::new(Layout::new(Some(Node::tabs(vec![2], 0)), palettes)));
        dock.windows.root_info(scaled(true, MAIN_AT, scale));
        dock.windows.child_info(scaled(true, FLOAT_AT, palette_scale));
        dock.frame(vec![]);
        // The palettes share the place above, which goes along with a drag: the other one gets its own.
        let other = dock.painted.iter().map(|(window, _)| *window).find(|window| *window != ViewportId::ROOT && Some(*window) != dock.palette);
        dock.windows.own_info(other.expect("the other palette has its window"), scaled(false, OTHER_AT, palette_scale));
        for _ in 0..2 {
            dock.frame(vec![]);
        }
        drag_over_group(&mut dock, &system, os, palette_scale);
        for _ in 0..2 {
            dock.frame(vec![]);
        }
        let shown = system.open_rects_windows();
        let [Some(mark)] = shown.as_slice() else { panic!("{os:?}: one window shows the mark: {shown:?}") };
        assert_eq!((mark.origin, mark.size), place(MAIN_AT, scale), "{os:?}: over the main window");
        let Some(DropMark::Region { area, .. }) = drag::mark(&dock.windows.ctx) else { panic!("the main window's group marks the region") };
        let own_lines = |dock: &NativeDock| {
            let root = rects(&dock.root_shapes);
            // The mark is the last the main window paints: its wash, then any lines.
            let wash = root.iter().rposition(|(rect, _)| *rect == area)?;
            Some(root[wash + 1..].iter().map(|(rect, color)| (pixels(*rect, scale), color.to_array())).collect::<Vec<_>>())
        };
        let painted: Vec<_> = mark.rects.iter().map(|filled| (filled.rect, filled.color)).collect();
        assert_eq!(own_lines(&dock), Some(vec![]), "{os:?}: the main window paints the wash alone");
        assert!(!painted.is_empty() && painted.iter().all(|(_, color)| color[3] == u8::MAX), "all opaque: {painted:?}");

        type Pause = (&'static str, fn(&mut NativeDock, &FakeSystem, (Os, f32), bool));
        let pauses: [Pause; 4] = [
            // The pointer goes on to the desktop beside the main window, and comes back.
            ("no target", |dock, system, (os, scale), on| {
                let by = match (os, on) {
                    (_, true) => Vec2::new(500.0, 0.0),
                    (Os::Windows, false) => Vec2::ZERO,
                    _ => Vec2::new(-500.0, 0.0),
                };
                drag_on(dock, system, os, by, scale);
            }),
            // Ctrl keeps the palette floating. Only Windows tells its state in a move.
            ("Ctrl", |_, system, (os, _), on| system.set_command_held((os == Os::Windows).then_some(on))),
            ("app away", |_, system, _, on| system.set_app_active(Some(!on))),
            ("main window minimized", |dock, _, _, on| {
                let info = dock.windows.ctx.input(|input| input.viewport().clone());
                dock.windows.root_info(ViewportInfo { minimized: Some(on), events: vec![], ..info });
            }),
        ];
        for (what, pause) in pauses {
            pause(&mut dock, &system, (os, palette_scale), true);
            for _ in 0..3 {
                dock.frame(vec![]);
            }
            if what != "Ctrl" || os == Os::Windows {
                assert_eq!(system.open_rects_windows(), [None], "{os:?}, {what}: the window stays and shows nothing");
            }
            if what == "app away" {
                assert_eq!(own_lines(&dock).as_ref(), Some(&painted), "{os:?}: the main window paints the same lines, in the same order");
            }
            pause(&mut dock, &system, (os, palette_scale), false);
            for _ in 0..4 {
                dock.frame(vec![]);
            }
            assert_eq!(system.open_rects_windows(), shown, "{os:?}, {what}: the mark comes back");
        }
        assert_eq!(system.rects_asked(), 1, "{os:?}: in the same window");
        assert!(dock.lifted.is_empty(), "{os:?}: and no window of egui's opened for it");

        for by in [Vec2::new(26.0, 14.0), Vec2::new(-40.0, 30.0)] {
            if os == Os::Windows {
                drag_on(&mut dock, &system, os, by, palette_scale);
            } else {
                dock.windows.child_info(scaled(true, FLOAT_AT.translate(by), palette_scale));
            }
            dock.frame(vec![]);
            assert_eq!(system.open_rects_windows(), shown, "{os:?}: the mark stays in place as the palette moves");
            assert!(own_lines(&dock) == Some(vec![]) && !palette_copies(&dock));
            assert!(os != Os::Windows || dock.sent.is_empty(), "nothing touches a window of the app: {:?}", dock.sent);
        }

        dock.workspace = Arc::new(Workspace::new(Layout::new(Some(Node::tabs(vec![2], 0)), vec![])));
        dock.frame(vec![]);
        assert_eq!(system.open_rects_windows(), [], "{os:?}: a palette that closes in the drag ends the mark");
    }
}

/// The zones of a frame show in the window of rects as well: their slanted edges as rects of a pixel row each, so the main
/// window paints no line of them, only the fill.
#[trial]
fn the_zones_of_a_frame_under_a_dragged_palette_show_in_the_window_of_rects() {
    for (os, scale) in [(Os::Linux, 1.0), (Os::Windows, 1.5)] {
        let system = Arc::new(FakeSystem::new());
        let mut dock = NativeDock::unopened(os, Arc::clone(&system), single_float(101, 1), false, 0);
        dock.frames = true;
        dock.windows.root_info(scaled(true, MAIN_AT, scale));
        dock.windows.child_info(scaled(true, FLOAT_AT, scale));
        for _ in 0..3 {
            dock.frame(vec![]);
        }
        drag_over_group(&mut dock, &system, os, scale);
        for _ in 0..2 {
            dock.frame(vec![]);
        }
        let Some(DropMark::Zones { zones, .. }) = drag::mark(&dock.windows.ctx) else { panic!("{os:?}: the main window's frame shows its zones") };
        let shown = system.open_rects_windows();
        let [Some(mark)] = shown.as_slice() else { panic!("{os:?}: one window shows the mark: {shown:?}") };
        let covered = |at: Pos2| {
            let [x, y] = [at.x, at.y].map(|at| (at * scale) as i32);
            mark.rects.iter().any(|filled| {
                let [left, top, right, bottom] = filled.rect;
                (left - 1..=right).contains(&x) && (top - 1..=bottom).contains(&y)
            })
        };
        let mut slanted = 0;
        for shape in zones.shapes() {
            for (one, other) in shape.corners.iter().zip(shape.corners.iter().cycle().skip(1)) {
                slanted += usize::from(one.x != other.x && one.y != other.y);
                assert!([0.25, 0.5, 0.75].iter().all(|along| covered(one.lerp(*other, *along))), "{os:?}: {one:?} to {other:?} shows");
            }
        }
        assert_eq!(slanted, 8, "{os:?}: two zones share the slanted edge in each corner");
        let lines = dock.root_shapes.iter().any(|shape| matches!(shape, Shape::LineSegment { points: [a, b], .. } if a.x != b.x && a.y != b.y));
        assert!(!lines, "{os:?}: the main window paints none of them");
    }
}

/// Where the other palette of [`dock_with_another`] is.
const OTHER_AT: Rect = Rect { min: Pos2::new(1500.0, 500.0), max: Pos2::new(1800.0, 740.0) };

fn single_float(id: u64, panel: u32) -> Floating<u32> {
    Floating::single(id, vec![panel], 0, Rect::from_min_size(Pos2::new(40.0, 40.0), FLOAT_AT.size()))
}

/// A dock with a second palette, at [`OTHER_AT`], whose pass runs before the first one's when `other_first`. Returns the
/// second one's window.
fn dock_with_another(os: Os, system: Arc<FakeSystem>, other_first: bool) -> (NativeDock, ViewportId) {
    let mut dock = NativeDock::unopened(os, system, single_float(101, 1), false, 0);
    let mut palettes = vec![single_float(101, 1), single_float(103, 3)];
    if other_first {
        palettes.reverse();
    }
    dock.workspace = Arc::new(Workspace::new(Layout::new(Some(Node::tabs(vec![2], 0)), palettes)));
    dock.windows.child_info(info(true, FLOAT_AT));
    dock.frame(vec![]);
    dock.frame(vec![]);
    let children: Vec<ViewportId> = dock.painted.iter().map(|(window, _)| *window).filter(|window| *window != ViewportId::ROOT).collect();
    let [first, second] = children[..] else { panic!("the palettes have their windows: {children:?}") };
    let (dragged, other) = if other_first { (second, first) } else { (first, second) };
    dock.palette = Some(dragged);
    dock.windows.own_info(other, info(false, OTHER_AT));
    dock.frame(vec![]);
    (dock, other)
}

/// On Windows and X11 the window of the mark goes with the mark, from the main window to another palette and back.
#[trial]
fn the_window_of_rects_follows_the_drop_mark_to_another_palette() {
    for (os, other_first) in [Os::Linux, Os::Windows].into_iter().flat_map(|os| [(os, false), (os, true)]) {
        let system = Arc::new(FakeSystem::new());
        let (mut dock, _) = dock_with_another(os, Arc::clone(&system), other_first);
        drag_over_group(&mut dock, &system, os, 1.0);
        let to_other = OTHER_AT.center() - OVER_GROUP;
        let back = if os == Os::Windows { Vec2::ZERO } else { -to_other };
        for (by, over) in [(None, MAIN_AT), (Some(to_other), OTHER_AT), (Some(back), MAIN_AT)] {
            if let Some(by) = by {
                drag_on(&mut dock, &system, os, by, 1.0);
            }
            for _ in 0..3 {
                dock.frame(vec![]);
            }
            let shown = system.open_rects_windows();
            let [Some(mark)] = shown.as_slice() else { panic!("{os:?}: one window shows the mark: {shown:?}") };
            assert_eq!((mark.origin, mark.size), place(over, 1.0), "{os:?}: over the window the target is in");
            assert!(!mark.rects.is_empty(), "{os:?}: and shows the mark");
        }
        drag_on(&mut dock, &system, os, to_other, 1.0);
        for _ in 0..3 {
            dock.frame(vec![]);
        }
        dock.workspace = Arc::new(Workspace::new(Layout::new(Some(Node::tabs(vec![2], 0)), vec![single_float(101, 1)])));
        dock.frame(vec![]);
        assert_eq!(system.open_rects_windows(), [None], "{os:?}: a palette that closes takes its mark with it");
        assert_eq!(system.rects_asked(), 1, "{os:?}: the same window");
    }
}

/// A palette collapsed to icons lies over the main window's group. While the title row of another palette is dragged over it,
/// its icons or its title row, no window shows the mark of the group under it, whichever palette's pass runs first. Beside it
/// the group marks the drop, before and after.
#[trial]
fn a_collapsed_palette_keeps_the_drop_mark_from_the_dock_under_it() {
    const STRIP_AT: Rect = Rect { min: Pos2::new(630.0, 390.0), max: Pos2::new(670.0, 450.0) };
    let mut wrong = Vec::new();
    for (os, other_first) in [Os::Linux, Os::Mac, Os::Windows].into_iter().flat_map(|os| [(os, false), (os, true)]) {
        let system = Arc::new(FakeSystem::new());
        let (mut dock, strip) = dock_with_another(os, Arc::clone(&system), other_first);
        Arc::make_mut(&mut dock.workspace).apply(Action::set_iconic(3, true), false, |_| Permissions::ALL).expect("the column collapses");
        for _ in 0..3 {
            dock.frame(vec![]);
        }
        // The collapse has sized the window by now.
        dock.windows.own_info(strip, info(false, STRIP_AT));
        dock.frame(vec![]);
        if os == Os::Mac {
            drag_mac_palette(&mut dock, &system, OVER_GROUP);
        } else {
            drag_over_group(&mut dock, &system, os, 1.0);
        }
        for _ in 0..3 {
            dock.frame(vec![]);
        }
        let Some(DropMark::Region { area, .. }) = drag::mark(&dock.windows.ctx) else { panic!("{os:?}: the group beside the strip marks the drop") };
        let translucent = |dock: &NativeDock| {
            let painted: Vec<_> = dock.painted.iter().flat_map(|(_, shapes)| rects(shapes)).collect();
            painted.into_iter().filter(|(_, color)| !color.is_opaque() && color.a() > 0).collect::<Vec<_>>()
        };
        let wash = translucent(&dock).into_iter().find(|(rect, _)| *rect == area).map(|(_, color)| color).expect("the mark has a wash");
        let marks_group = |dock: &NativeDock| {
            // Any region of the group is wider than the strip.
            let washed = translucent(dock).iter().any(|(rect, color)| *color == wash && rect.width() > STRIP_AT.width());
            washed || system.open_rects_windows().iter().flatten().any(|shown| (shown.origin, shown.size) == place(MAIN_AT, 1.0))
        };
        assert!(marks_group(&dock), "{os:?}: the mark of the group shows");
        let mut from = OVER_GROUP;
        for (over, part) in [(STRIP_AT.min + Vec2::new(20.0, 10.0), "title row"), (STRIP_AT.min + Vec2::new(20.0, 45.0), "icons")] {
            match os {
                Os::Mac => move_palette(&dock, &system, over),
                Os::Windows => drag_on(&mut dock, &system, os, over - OVER_GROUP, 1.0),
                _ => drag_on(&mut dock, &system, os, over - from, 1.0),
            }
            from = over;
            for frame in 0..4 {
                dock.frame(vec![]);
                assert_eq!(dock.windows.facts(strip).inner_rect, Some(STRIP_AT), "{os:?}: the strip stays where it is");
                // The mark of the group may take a frame to go.
                if frame > 0 && marks_group(&dock) {
                    wrong.push(format!("{os:?}, other first {other_first}, {part}, frame {frame}"));
                }
            }
        }
        // Back beside the strip the mark returns, so the drag has gone on all the while.
        match os {
            Os::Mac => move_palette(&dock, &system, OVER_GROUP),
            Os::Windows => drag_on(&mut dock, &system, os, Vec2::ZERO, 1.0),
            _ => drag_on(&mut dock, &system, os, OVER_GROUP - from, 1.0),
        }
        for _ in 0..4 {
            dock.frame(vec![]);
        }
        assert!(marks_group(&dock), "{os:?}: the mark of the group comes back");
    }
    assert!(wrong.is_empty(), "the group under the strip shows a mark: {wrong:#?}");
}

/// What happens between the focus of the palettes of an [`Overlap`] and the drag.
#[derive(Clone, Copy, Debug)]
enum Then {
    Drag,
    /// The app goes away and comes back, and every palette takes its level back.
    Away,
    /// The palette with the last focus opens and closes a modal, which lowers the other one meanwhile.
    Modal,
}

/// Two palettes, of the panels 3 and 4, overlap over the main window's group, and a third, of panel 1, is dragged to where
/// all of them lie. The main window counts as 0.
#[derive(Clone, Copy, Debug)]
struct Overlap {
    os: Os,
    /// The palette's tab is dragged, not its title row; on X11, where its window tells the pointer.
    tab: bool,
    /// The panels as their palettes open and run their passes.
    order: [u32; 3],
    /// The one of the two that had the focus last.
    focused: u32,
    then: Then,
    /// The windows the system tells the order of, the one in front first; `None` where it tells none.
    told: Option<&'static [u8]>,
}

impl Overlap {
    const X11: Overlap = Overlap { os: Os::Linux, tab: false, order: [1, 3, 4], focused: 3, then: Then::Drag, told: None };

    /// What goes wrong when `front` is to get the drag, show the mark and take the drop, and no other window.
    fn wrong(self, front: u32) -> Vec<String> {
        const PLACES: [Rect; 2] = [
            Rect { min: Pos2::new(250.0, 250.0), max: Pos2::new(600.0, 600.0) },
            Rect { min: Pos2::new(350.0, 300.0), max: Pos2::new(700.0, 650.0) },
        ];
        // Off the middle of either palette, so the mark of one is not that of the other.
        const SPOT: Pos2 = Pos2::new(475.0, 450.0);
        let Overlap { os, tab, order, focused, then, told } = self;
        let mut wrong = Vec::new();
        let system = Arc::new(FakeSystem::new());
        let mut dock = NativeDock::unopened(os, Arc::clone(&system), single_float(101, 1), false, 0);
        let palettes = order.map(|panel| single_float(100 + u64::from(panel), panel)).to_vec();
        dock.workspace = Arc::new(Workspace::new(Layout::new(Some(Node::tabs(vec![2], 0)), palettes)));
        dock.windows.child_info(info(true, FLOAT_AT));
        dock.frame(vec![]);
        dock.frame(vec![]);
        let children: Vec<ViewportId> = dock.painted.iter().map(|(window, _)| *window).filter(|window| *window != ViewportId::ROOT).collect();
        let window_of = |panel: u32| children[order.iter().position(|shown| *shown == panel).expect("every palette is in the order")];
        dock.palette = Some(window_of(1));
        let under = [3, 4].map(window_of);
        for (window, number) in [(ViewportId::ROOT, 0), (window_of(1), 1), (under[0], 3), (under[1], 4)] {
            set_native_window(&dock.windows.ctx, window, Some(NativeWindow::stand_in(number)));
        }
        system.set_window_order(told.map(|told| told.iter().copied().map(NativeWindow::stand_in).collect()));
        // Each has the focus once, `focused` last, before the dragged one takes it.
        dock.windows.root_info(info(false, MAIN_AT));
        for focus in [Some(window_of(7 - focused)), Some(window_of(focused)), None] {
            for (window, place) in under.into_iter().zip(PLACES) {
                dock.windows.own_info(window, info(focus == Some(window), place));
            }
            dock.windows.child_info(info(focus.is_none(), FLOAT_AT));
            dock.frame(vec![]);
        }
        for on in [true, false] {
            match then {
                Then::Drag => continue,
                Then::Away => system.set_app_active(Some(!on)),
                Then::Modal => dock.windows.app_modal(on.then(|| window_of(focused))),
            }
            for _ in 0..2 {
                dock.frame(vec![]);
            }
        }
        let mut let_go = ROW_AT;
        if tab {
            let tree = dock.palette_tree.as_ref().expect("the palette's tree");
            let at = node_rect(tree, PALETTE_TITLE, Role::TAB).expect("the palette's tab").center();
            let_go = SPOT - FLOAT_AT.min.to_vec2();
            for event in [moved(at), press(at), moved(at.lerp(let_go, 0.5)), moved(let_go)] {
                dock.frame(vec![event]);
            }
        } else if os == Os::Mac {
            drag_mac_palette(&mut dock, &system, SPOT);
        } else {
            drag_over_group(&mut dock, &system, os, 1.0);
            drag_on(&mut dock, &system, os, SPOT - OVER_GROUP, 1.0);
        }
        // The windows that show the lines of the mark, in their own paint or in a window of rects over them.
        let mut marked = BTreeSet::new();
        for frame in 0..4 {
            dock.frame(vec![]);
            // The mark of the place before may take a frame to go.
            if let Some(DropMark::Region { area, .. }) = drag::mark(&dock.windows.ctx).filter(|_| frame > 0) {
                let own = |window: &ViewportId| dock.painted.iter().any(|(painted, shapes)| painted == window && paints_lines(shapes, area));
                let above = system.open_rects_windows();
                let above = |at: Rect| above.iter().flatten().any(|shown| (shown.origin, shown.size) == place(at, 1.0));
                let windows = [(0, ViewportId::ROOT, MAIN_AT), (3, under[0], PLACES[0]), (4, under[1], PLACES[1])];
                marked.extend(windows.into_iter().filter(|(_, window, at)| own(window) || above(*at)).map(|(panel, ..)| panel));
            }
        }
        let reached: Vec<u32> = [(0, ViewportId::ROOT), (3, under[0]), (4, under[1])]
            .into_iter()
            .filter(|(_, window)| drag::cross_window_pointer(&dock.windows.ctx, *window).is_some())
            .map(|(panel, _)| panel)
            .collect();
        if reached != [front] {
            wrong.push(format!("{self:?}: {reached:?} get the drag, not {front}"));
        }
        if marked != BTreeSet::from([front]) {
            wrong.push(format!("{self:?}: {marked:?} show the mark, not {front}"));
        }
        system.set_buttons_held((os != Os::Linux).then_some(HeldButtons::NONE));
        dock.frame(if tab || os == Os::Linux { vec![release(let_go)] } else { vec![] });
        for _ in 0..4 {
            dock.frame(vec![]);
        }
        let layout = dock.workspace.layout();
        if !layout.floating.iter().any(|window| window.contains(&1) && window.contains(&front)) {
            wrong.push(format!("{self:?}: the drop went to {:?}, not {front}", layout.floating));
        }
        wrong
    }
}

/// The palette that had the focus last is in front where the window system tells no order, whichever opened or runs its pass
/// first, for a drag of a title row and of a tab.
#[trial]
fn of_two_overlapping_palettes_the_one_focused_last_shows_the_mark_and_takes_the_drop() {
    let cases = [
        (Overlap::X11, 3),
        (Overlap { os: Os::Mac, focused: 4, ..Overlap::X11 }, 4),
        (Overlap { os: Os::Windows, order: [4, 3, 1], ..Overlap::X11 }, 3),
        (Overlap { tab: true, ..Overlap::X11 }, 3),
    ];
    let wrong: Vec<String> = cases.into_iter().flat_map(|(overlap, front)| overlap.wrong(front)).collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A palette that alone takes its level back, after a modal of the other one, comes in front of it without the focus. When
/// both do at once, as the app comes back, nothing tells their order, and the one before stays.
#[trial]
fn of_two_overlapping_palettes_the_one_that_took_its_level_last_takes_the_drop() {
    let cases = [(Overlap { then: Then::Modal, ..Overlap::X11 }, 4), (Overlap { then: Then::Away, ..Overlap::X11 }, 3)];
    let wrong: Vec<String> = cases.into_iter().flat_map(|(overlap, front)| overlap.wrong(front)).collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Where the window system tells the order of the app's windows, the palette it has in front gets the drag, whichever had the
/// focus last. A window it does not tell of keeps the place the app knows, and still only one gets the drag.
#[trial]
fn of_two_overlapping_palettes_the_one_the_system_has_in_front_takes_the_drop() {
    let told = Overlap { told: Some(&[1, 4, 3, 0]), ..Overlap::X11 };
    let cases = [
        (Overlap { os: Os::Mac, then: Then::Away, ..told }, 4),
        (Overlap { os: Os::Windows, ..told }, 4),
        (Overlap { os: Os::Windows, told: Some(&[1, 4, 0]), ..told }, 3),
    ];
    let wrong: Vec<String> = cases.into_iter().flat_map(|(overlap, front)| overlap.wrong(front)).collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Whether `shapes` hold the opaque lines of the mark of the region `area`.
fn paints_lines(shapes: &[Shape], area: Rect) -> bool {
    // The mark's wash with its first line after it: a palette may have a translucent background of that place too.
    let thin = |rect: Rect| rect.width().min(rect.height()) < 12.0;
    let marked = |[(wash, light), (line, solid)]: [(Rect, egui::Color32); 2]| wash == area && !light.is_opaque() && thin(line) && solid.is_opaque();
    rects(shapes).array_windows().any(|pair| marked(*pair))
}

/// On Windows and X11 the lines of the mark have one source in every frame, the window of rects or the target's window, since
/// the two reach the screen at different times and would show an old mark beside a new one. The mark goes from one target of
/// the main window to another, to another palette, whichever pass runs first, and back. The app goes
/// away and comes back, and last the system fails the window: the frame in which either happens may show no lines, and the
/// next one does.
#[trial]
fn the_lines_of_a_drop_mark_have_one_source_in_every_frame() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Step {
        Over(Pos2),
        Away(bool),
        Refused,
    }
    let main = Step::Over(OVER_GROUP);
    let edge = Step::Over(Pos2::new(MAIN_AT.min.x + 40.0, OVER_GROUP.y));
    let other = Step::Over(OTHER_AT.center());
    let gap = Step::Over(Pos2::new(1200.0, 900.0));
    let (away, back) = (Step::Away(true), Step::Away(false));
    let steps = [edge, main, other, main, gap, other, gap, edge, away, back, other, away, main, back, other];
    for (os, other_first, refused_over) in
        [Os::Linux, Os::Windows].into_iter().flat_map(|os| [(os, false, main), (os, false, other), (os, true, main), (os, true, other)])
    {
        let system = Arc::new(FakeSystem::new());
        let (mut dock, _) = dock_with_another(os, Arc::clone(&system), other_first);
        drag_over_group(&mut dock, &system, os, 1.0);
        let (mut at, mut hidden) = (OVER_GROUP, false);
        let mut areas = Vec::new();
        for step in steps.into_iter().chain([refused_over, Step::Refused, edge, other, main]) {
            let mut events = Vec::new();
            match step {
                Step::Over(to) if os == Os::Windows => drag_on(&mut dock, &system, os, to - OVER_GROUP, 1.0),
                Step::Over(to) => {
                    events = vec![moved(ROW_AT + (to - at))];
                    at = to;
                }
                Step::Away(away) => {
                    system.set_app_active(Some(!away));
                    hidden = away;
                }
                Step::Refused => {
                    system.refuse_rects(true);
                    hidden = true;
                }
            }
            let mut missing = 0;
            for frame in 0..5 {
                dock.frame(std::mem::take(&mut events));
                let shown = system.open_rects_windows();
                let what = format!("{os:?}, other first {other_first}, {step:?}, frame {frame}");
                let area = match drag::mark(&dock.windows.ctx) {
                    Some(DropMark::Region { area, .. }) => area,
                    None => {
                        assert!(shown.iter().all(Option::is_none), "{what}: no mark shows: {shown:?}");
                        continue;
                    }
                    mark => panic!("{what}: every target here marks a region: {mark:?}"),
                };
                areas.push(area);
                let above: Vec<_> = shown.iter().flatten().filter(|shown| !shown.rects.is_empty()).collect();
                for shown in &above {
                    let bounds =
                        shown.rects.iter().map(|filled| filled.rect).reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]);
                    assert_eq!(bounds, Some(pixels(area, 1.0)), "{what}: the window shows the mark of this frame");
                }
                let own = dock.painted.iter().filter(|(_, shapes)| paints_lines(shapes, area)).count();
                missing += usize::from(above.len() + own == 0);
                assert!(above.len() + own <= 1, "{what}: {} windows of rects and {own} of the app show the lines", above.len());
                if frame == 4 {
                    assert_eq!((above.len(), own), if hidden { (0, 1) } else { (1, 0) }, "{what}: the source of the lines");
                }
            }
            let allowed = usize::from(matches!(step, Step::Away(true) | Step::Refused));
            assert!(missing <= allowed, "{os:?}, other first {other_first}, {step:?}: {missing} frames without lines");
        }
        areas.dedup();
        assert!(areas.len() > steps.len() / 2, "the target changes: {areas:?}");
        assert_eq!(system.rects_asked(), 1, "one window in the drag");
    }
}

/// On Wayland a float is a layer in the main window, over which the main window paints the mark: no window opens for either.
#[trial]
fn a_float_dragged_over_a_drop_target_opens_no_window_on_wayland() {
    let system = Arc::new(FakeSystem::new());
    let shell = ShellInfo::default().os(Os::Linux).backend(Backend::Wayland).caps(Caps::native(Os::Linux));
    let windows = Windows::with(InstallSpec::new(shell, Arc::clone(&system) as _));
    windows.root_info(info(true, MAIN_AT));
    let mut workspace = Arc::new(Workspace::new(Layout::new(Some(Node::tabs(vec![2], 0)), vec![float()])));
    let from = float().rect.min + ROW_AT.to_vec2();
    let over = OVER_GROUP - MAIN_AT.min.to_vec2();
    let mut marked = false;
    for events in [vec![], vec![], vec![moved(from)], vec![press(from)], vec![moved(from.lerp(over, 0.5))], vec![moved(over)], vec![], vec![]] {
        let out = windows.frame(events, vec![], |ui| {
            let config = DockConfig::default();
            let _ = DockArea::new("Native dock", Bind::bound(&mut workspace), &Specs::with(Permissions::ALL), &mut Palettes, config).show(ui);
        });
        marked |= drag::mark(&windows.ctx).is_some_and(|mark| mark != DropMark::None);
        assert!(out.builders.iter().all(|(viewport, _)| *viewport == ViewportId::ROOT), "no window opens");
    }
    assert!(marked, "the group under the pointer shows the drop mark");
    assert_eq!(system.rects_asked(), 0, "nor one of the window system's");
}

/// The filled rects among `shapes`, each with its colour.
fn rects(shapes: &[Shape]) -> Vec<(Rect, egui::Color32)> {
    shapes.iter().filter_map(|shape| if let Shape::Rect(rect) = shape { Some((rect.rect, rect.fill)) } else { None }).collect()
}

/// Starts a drag of the palette's title row on macOS, where the OS moves the window, and puts the system pointer at `to`
/// with the palette under it.
fn drag_mac_palette(dock: &mut NativeDock, system: &FakeSystem, to: Pos2) {
    let pressed_at = FLOAT_AT.min + ROW_AT.to_vec2();
    system.set_pointer(Some([pressed_at.x, pressed_at.y]));
    system.set_buttons_held(Some(HeldButtons::PRIMARY));
    for events in [vec![moved(ROW_AT)], vec![press(ROW_AT)], vec![]] {
        dock.frame(events);
    }
    move_palette(dock, system, to);
}

/// The OS moves the dragged palette so its title row is under the system pointer at `to`.
fn move_palette(dock: &NativeDock, system: &FakeSystem, to: Pos2) {
    dock.windows.child_info(info(true, Rect::from_min_size(to - ROW_AT.to_vec2(), FLOAT_AT.size())));
    system.set_pointer(Some([to.x, to.y]));
}

/// On macOS the mark of a drop target under a dragged palette shows in a window above the palette that stays where the
/// target's window is, however the OS moves the palette between frames. It has the colours of the target's own mark, its
/// lines opaque; the target's window paints the mark until that window is above the palette, and leaves it to it then. The
/// window stays open and empty while there is no mark, and closes in the frame Escape ends the drag in.
#[trial]
fn a_drop_mark_under_a_dragged_palette_shows_in_a_still_window_above_it_on_macos() {
    let system = Arc::new(FakeSystem::new());
    let mut dock = NativeDock::on(Os::Mac, Arc::clone(&system));
    let palette = dock.palette.expect("the palette has its window");
    drag_mac_palette(&mut dock, &system, OVER_GROUP);
    // Each frame until the mark's window is above the palette: what the target's window painted, whether the mark's
    // window ran, and what the windows were sent.
    let mut frames = Vec::new();
    let mut fronted = Vec::new();
    let mut mark = Vec::new();
    let mut opened = None;
    for frame in 0..8 {
        dock.frame(vec![]);
        assert!(!dock.sent.contains(&(palette, ViewportCommand::Visible(false))), "the palette stays shown");
        if let [(window, shapes)] = dock.lifted.as_slice() {
            opened.get_or_insert((frame, *window));
            mark = rects(shapes);
        }
        fronted.push(dock.fronted.clone());
        frames.push((rects(&dock.root_shapes), !dock.lifted.is_empty(), dock.sent.clone()));
    }
    let (opened, window) = opened.expect("a window above the palette shows the mark");
    let Some(DropMark::Region { area, .. }) = drag::mark(&dock.windows.ctx) else { panic!("the main window's group marks the region") };
    assert!(mark.iter().any(|(rect, _)| *rect == area), "the mark lies at the target's place: {mark:?}");
    let lines: Vec<_> = mark.iter().filter(|(rect, _)| *rect != area).collect();
    assert!(!lines.is_empty() && lines.iter().all(|(_, colour)| colour.is_opaque()), "the mark's lines are opaque: {mark:?}");
    let own = |root: &[(Rect, egui::Color32)]| mark.iter().all(|shape| root.contains(shape));
    let marked = frames.iter().position(|(root, ..)| own(root)).expect("the target's window first paints the same mark itself");
    assert!(marked < opened, "before the window above opens");
    assert!(frames[marked..].iter().all(|(root, lifted, _)| own(root) || *lifted), "every frame shows the mark");
    let doubled = lines.iter().any(|line| frames.last().is_some_and(|(root, ..)| root.contains(line)));
    assert!(!doubled, "the target's window leaves the mark to the window above it");
    // The focus the new window may have taken goes back to the palette, which that brings in front.
    let focused = frames.iter().rposition(|(_, _, sent)| sent.contains(&(palette, ViewportCommand::Focus)));
    let raised = fronted.iter().rposition(|fronted| fronted.contains(&window));
    assert_eq!(focused, Some(opened), "the palette keeps the focus as the window opens");
    assert!(raised > focused, "the mark's window goes above the palette again: {raised:?} after {focused:?}");
    assert!(dock.windows.in_front(window, palette), "and stays there");
    let until_raised = &frames[marked..=raised.expect("the window was raised")];
    assert!(until_raised.iter().all(|(root, ..)| own(root)), "the target's window paints the mark until then");

    for by in [Vec2::new(26.0, 14.0), Vec2::new(-40.0, 30.0)] {
        move_palette(&dock, &system, OVER_GROUP + by);
        dock.frame(vec![]);
        let place = dock.windows.facts(palette).inner_rect.expect("the palette reports its place");
        let inside = rects(&dock.palette_shapes);
        let copied = lines.iter().any(|(line, _)| inside.iter().any(|(rect, _)| *rect == line.translate(MAIN_AT.min - place.min)));
        assert!(!copied, "the palette paints no copy of the mark");
        let shown: Vec<_> = dock.lifted.iter().map(|(window, shapes)| (*window, rects(shapes))).collect();
        assert_eq!(shown, [(window, mark.clone())], "the same window shows the same mark");
        assert_eq!(dock.windows.facts(window).inner_rect, Some(MAIN_AT), "over the target's window");
        assert!(!dock.sent.iter().any(|(to, _)| *to == window), "and nothing moves it: {:?}", dock.sent);
    }

    // Cmd floats the palette, so no target takes it, or another app is in front of this one, whose main window then shows
    // the mark alone: the mark's window stays, empty, and shows the next mark.
    for away in [false, true] {
        system.set_command_held(Some(!away));
        system.set_app_active(Some(!away));
        for _ in 0..3 {
            dock.frame(vec![]);
        }
        assert_eq!(drag::mark(&dock.windows.ctx).is_some(), away);
        assert_eq!(own(&rects(&dock.root_shapes)), away);
        let shown: Vec<_> = dock.lifted.iter().map(|(window, shapes)| (*window, rects(shapes))).collect();
        assert_eq!(shown, [(window, vec![])], "the same window shows nothing");
        system.set_command_held(Some(false));
        system.set_app_active(Some(true));
        for _ in 0..5 {
            dock.frame(vec![]);
            let (lifted, own) = (!rects(&dock.lifted[0].1).is_empty(), own(&rects(&dock.root_shapes)));
            assert!(lifted || own || drag::mark(&dock.windows.ctx).is_none(), "every frame with a mark shows it");
            assert!(away || !(lifted && own), "and one window at a time does");
        }
        let shown: Vec<_> = dock.lifted.iter().map(|(window, shapes)| (*window, rects(shapes))).collect();
        assert_eq!(shown, [(window, mark.clone())], "the same window shows the mark again");
        assert!(!own(&rects(&dock.root_shapes)), "and the target's window leaves it to it");
    }
    dock.frame(vec![key_press(Key::Escape, Modifiers::NONE)]);
    assert!(dock.lifted.is_empty(), "Escape closes the window in its own frame");
}

/// On macOS the window of the drop mark closes in the frame of the release that docks the palette.
#[trial]
fn the_window_above_a_dragged_palette_closes_with_the_release_on_macos() {
    let system = Arc::new(FakeSystem::new());
    let mut dock = NativeDock::on(Os::Mac, Arc::clone(&system));
    drag_mac_palette(&mut dock, &system, OVER_GROUP);
    for _ in 0..4 {
        dock.frame(vec![]);
    }
    assert_eq!(dock.lifted.len(), 1, "the mark shows in its window");
    system.set_buttons_held(Some(HeldButtons::NONE));
    let mut docked = docks_window(&dock.frame(vec![]).0);
    assert!(dock.lifted.is_empty(), "the release closes the window in its own frame");
    for _ in 0..2 {
        docked |= docks_window(&dock.frame(vec![]).0);
        assert!(dock.lifted.is_empty(), "and it stays closed");
    }
    assert!(docked, "the release docks the palette");
}

/// A drop that waits a frame more, as the pointer moved on over the target in the frame of the release, shows no mark
/// meanwhile, on any system.
#[trial]
fn a_drop_that_waits_for_its_target_shows_no_mark() {
    for os in [Os::Linux, Os::Windows, Os::Mac] {
        let system = Arc::new(FakeSystem::new());
        let mut dock = NativeDock::on(os, Arc::clone(&system));
        if os == Os::Mac {
            drag_mac_palette(&mut dock, &system, OVER_GROUP)
        } else {
            drag_over_group(&mut dock, &system, os, 1.0)
        }
        for _ in 0..5 {
            dock.frame(vec![]);
        }
        let shown = |dock: &NativeDock| dock.lifted.len() + system.open_rects_windows().len();
        assert_eq!(shown(&dock), 1, "{os:?}: a window shows the mark during the drag");
        let by = Vec2::new(4.0, 0.0);
        let events = match os {
            Os::Mac => {
                move_palette(&dock, &system, OVER_GROUP + by);
                vec![]
            }
            Os::Windows => {
                drag_on(&mut dock, &system, os, by, 1.0);
                vec![release(ROW_AT)]
            }
            _ => vec![moved(ROW_AT + by), release(ROW_AT + by)],
        };
        if os != Os::Linux {
            system.set_buttons_held(Some(HeldButtons::NONE));
        }
        let mut events = Some(events);
        let docked: Vec<bool> = (0..5)
            .map(|_| {
                let docked = docks_window(&dock.frame(events.take().unwrap_or_default()).0);
                assert_eq!(shown(&dock), 0, "{os:?}: no window shows a mark from the release on");
                docked
            })
            .collect();
        assert_eq!(docked.iter().filter(|docked| **docked).count(), 1, "{os:?}: the palette docks once: {docked:?}");
    }
}

/// The mark of a target in another palette shows above both palettes, over the one the target is in. The dragged palette gets
/// the focus back when a second window opens for a mark, and both windows go above it again, whichever palette's pass runs
/// first.
#[trial]
fn a_drop_mark_in_another_palette_shows_in_a_window_over_that_palette_on_macos() {
    for other_first in [false, true] {
        mark_shows_over_another_palette(other_first);
    }
}

fn mark_shows_over_another_palette(other_first: bool) {
    let system = Arc::new(FakeSystem::new());
    let (mut dock, other) = dock_with_another(Os::Mac, Arc::clone(&system), other_first);
    let palette = dock.palette.expect("the palette has its window");
    drag_mac_palette(&mut dock, &system, OTHER_AT.center());
    for _ in 0..6 {
        dock.frame(vec![]);
    }
    let [(window, shapes)] = dock.lifted.as_slice() else { panic!("one window shows the mark, not {}", dock.lifted.len()) };
    assert_eq!(dock.windows.facts(*window).inner_rect, Some(OTHER_AT), "over the palette the target is in");
    assert!(!rects(shapes).is_empty(), "and paints the mark");
    assert!(dock.windows.in_front(*window, palette) && dock.windows.in_front(*window, other), "above both palettes");

    // Over the main window's target the mark shows in a window over that one; the first stays for the drag, and is empty.
    let first = *window;
    move_palette(&dock, &system, OVER_GROUP);
    for _ in 0..6 {
        dock.frame(vec![]);
    }
    assert_eq!(dock.lifted.len(), 2, "each window with a target the drag marked has a window for its marks");
    for (window, shapes) in &dock.lifted {
        let (at, shows) = if *window == first { (OTHER_AT, false) } else { (MAIN_AT, true) };
        assert_eq!(dock.windows.facts(*window).inner_rect, Some(at));
        assert_eq!(!rects(shapes).is_empty(), shows, "only the window over the marked target shows a mark");
        assert!(dock.windows.in_front(*window, palette), "above the dragged palette, over the main window: {shows}, other first {other_first}");
    }
    dock.frame(vec![key_press(Key::Escape, Modifiers::NONE)]);
    assert!(dock.lifted.is_empty(), "the end of the drag closes both");
}

/// On macOS every frame of a drag shows the mark of the target, once or, while the window above the palettes takes it over or a
/// new target does, twice. It does so whichever palette's pass runs first, over another palette and over the main window,
/// while the app goes away and comes back, no target takes the palette for a while, and the target changes. In the end the
/// window above shows it alone, and the target's window alone while the app is away.
#[trial]
fn every_frame_of_a_drag_shows_the_drop_mark_on_macos() {
    /// What the drag comes to.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Step {
        Over(Pos2),
        Away(bool),
        /// Cmd floats the palette, so no target takes it.
        Gap(bool),
    }
    let (other, main) = (Step::Over(OTHER_AT.center()), Step::Over(OVER_GROUP));
    let pauses = [Step::Away(true), Step::Away(false), Step::Gap(true), Step::Gap(false)];
    let steps =
        [other, main, other].into_iter().chain(pauses).chain([main]).chain(pauses).chain([other, Step::Away(true), Step::Away(false), main, other]);
    for other_first in [false, true] {
        let system = Arc::new(FakeSystem::new());
        let (mut dock, other) = dock_with_another(Os::Mac, Arc::clone(&system), other_first);
        let palette = dock.palette.expect("the palette has its window");
        drag_mac_palette(&mut dock, &system, OTHER_AT.center());
        for step in steps.clone() {
            match step {
                Step::Over(at) => move_palette(&dock, &system, at),
                Step::Away(away) => system.set_app_active(Some(!away)),
                Step::Gap(gap) => system.set_command_held(Some(gap)),
            }
            let mut painters = Vec::new();
            for frame in 0..7 {
                dock.frame(vec![]);
                let pass = |window| dock.painted.iter().position(|(of, _)| *of == window);
                assert_eq!(pass(other) < pass(palette), other_first, "the passes run in this order");
                let Some(DropMark::Region { area, .. }) = drag::mark(&dock.windows.ctx) else {
                    painters = Vec::new();
                    continue;
                };
                painters = dock
                    .painted
                    .iter()
                    .filter(|(_, shapes)| paints_lines(shapes, area))
                    .map(|(window, _)| (*window, is_lifted(&dock.windows.ctx, *window)))
                    .filter(|(window, lifted)| !lifted || dock.windows.in_front(*window, palette))
                    .map(|(_, lifted)| lifted)
                    .collect();
                assert!(
                    (1..=2).contains(&painters.len()),
                    "{step:?}, other first {other_first}, frame {frame}: {} windows show the mark",
                    painters.len()
                );
            }
            let settled: &[bool] = match step {
                Step::Gap(true) => &[],
                Step::Away(true) => &[false],
                _ => &[true],
            };
            assert_eq!(painters, settled, "{step:?}, other first {other_first}: whether each window that shows the mark is the one above");
        }
    }
}

/// Whether the palette paints any opaque line of the mark the main window paints.
fn palette_copies(dock: &NativeDock) -> bool {
    let place = dock.windows.facts(dock.palette.expect("the palette has its window")).inner_rect.expect("the palette reports its place");
    let inside = rects(&dock.palette_shapes);
    let Some(DropMark::Region { area, .. }) = drag::mark(&dock.windows.ctx) else { return false };
    let near = |a: Rect, b: Rect| (a.min - b.min).length() < 0.5 && (a.max - b.max).length() < 0.5;
    inside.iter().any(|(rect, _)| near(*rect, area.translate(MAIN_AT.min - place.min)))
}

/// How a drag of a palette over a drop target ends.
#[derive(Clone, Copy, Debug, PartialEq)]
enum End {
    /// The release docks the palette.
    Drop,
    /// The release with Ctrl held leaves the palette floating.
    Float,
    /// Escape.
    Cancel,
}

/// On Windows and X11 the window that shows the drop mark closes in the frame that ends the drag, however it ends.
#[trial]
fn the_window_of_a_drop_mark_closes_as_the_drag_ends() {
    for (os, end) in [Os::Windows, Os::Linux].into_iter().flat_map(|os| [End::Drop, End::Float, End::Cancel].map(|end| (os, end))) {
        let system = Arc::new(FakeSystem::new());
        let mut dock = NativeDock::on(os, Arc::clone(&system));
        drag_over_group(&mut dock, &system, os, 1.0);
        let open = || system.open_rects_windows().len();
        for _ in 0..5 {
            dock.frame(vec![]);
        }
        assert_eq!(open(), 1, "{os:?}, {end:?}: a window shows the mark");
        if end == End::Float && os == Os::Windows {
            system.set_command_held(Some(true));
            dock.frame(vec![]);
            assert_eq!(open(), 1, "{os:?}, {end:?}: the window stays while the drag goes on");
        }
        let mut last = release(ROW_AT);
        if let Event::PointerButton { modifiers, .. } = &mut last {
            *modifiers = if end == End::Float { Modifiers::CTRL | Modifiers::COMMAND } else { Modifiers::NONE };
        }
        if end == End::Cancel {
            last = key_press(Key::Escape, Modifiers::NONE);
        } else if os == Os::Windows {
            system.set_buttons_held(Some(HeldButtons::NONE));
        }
        let mut docked = docks_window(&dock.frame(vec![last]).0);
        assert_eq!(open(), 0, "{os:?}, {end:?} closes the window in its own frame");
        for _ in 0..3 {
            docked |= docks_window(&dock.frame(vec![]).0);
            assert_eq!(open(), 0, "{os:?}, {end:?}: and it stays closed");
        }
        assert_eq!(docked, end == End::Drop, "{os:?}, {end:?}");
    }
}

/// Runs a frame of the dock with `root` and `child` events, and then the frames the main window asks for at once, as the
/// integration does when no more input arrives, until it asks for none. The palettes' requests don't count: the kit gives their
/// windows an event in every frame, after which egui asks for another.
fn run_asked_frames(dock: &mut NativeDock, root: Vec<Event>, child: Vec<Event>) {
    dock.frame_with(root, child);
    let mut frames = 1;
    while dock.root_repaint.is_zero() {
        assert!(frames < 200, "the main window stops asking for frames");
        dock.frame(vec![]);
        frames += 1;
    }
}

/// On Windows and X11, Escape in a drag of a palette over a drop target leaves nothing of the mark once the frames the app asks
/// for have run, with no input after the key: the target's window paints what it did before the drag, and the window of rects
/// is closed. It does so whichever of the two shows the mark's lines, whichever window gets the key, over the main window and
/// over another palette, whose pass runs before or after the dragged one's.
#[trial]
fn escape_leaves_no_drop_mark_without_further_input() {
    /// Over the lower of the main window's two groups, whose mark begins at the splitter.
    const LOWER: Pos2 = Pos2::new(550.0, 440.0);
    let cases = [Os::Linux, Os::Windows]
        .into_iter()
        .flat_map(|os| [(LOWER, false), (OTHER_AT.center(), false), (OTHER_AT.center(), true)].map(|to| (os, to)));
    let cases = cases.flat_map(|case| [(false, false), (false, true), (true, false), (true, true)].map(|how| (case, how)));
    for ((os, (to, other_first)), (own_lines, key_to_root)) in cases {
        let what = format!("{os:?}, over {to:?}, other first {other_first}, own lines {own_lines}, key to the main window {key_to_root}");
        let system = Arc::new(FakeSystem::new());
        let (mut dock, other) = dock_with_another(os, Arc::clone(&system), other_first);
        let docked = Node::split(Axis::Y, SplitSize::Ratio(0.5), Node::tabs(vec![2], 0), Node::tabs(vec![4], 0));
        dock.workspace = Arc::new(Workspace::new(Layout::new(Some(docked), dock.workspace.layout().floating.clone())));
        system.refuse_rects(own_lines);
        let target = if to == LOWER { ViewportId::ROOT } else { other };
        let painted = |dock: &NativeDock| {
            let shapes = dock.painted.iter().find(|(window, _)| *window == target).map(|(_, shapes)| shapes.clone());
            shapes.expect("the target's window ran its pass")
        };
        run_asked_frames(&mut dock, vec![], vec![]);
        let before = painted(&dock);

        drag_over_group(&mut dock, &system, os, 1.0);
        drag_on(&mut dock, &system, os, to - OVER_GROUP, 1.0);
        for _ in 0..5 {
            dock.frame(vec![]);
        }
        let mark = drag::mark(&dock.windows.ctx);
        let Some(DropMark::Region { area, .. }) = mark else { panic!("{what}: the target marks a region: {mark:?}") };
        let above = system.open_rects_windows().iter().flatten().count();
        assert_eq!((paints_lines(&painted(&dock), area), above), (own_lines, usize::from(!own_lines)), "{what}: the source of the lines");

        let escape = vec![key_press(Key::Escape, Modifiers::NONE)];
        let (root, child) = if key_to_root { (escape, vec![]) } else { (vec![], escape) };
        run_asked_frames(&mut dock, root, child);
        assert_eq!(drag::mark(&dock.windows.ctx), None, "{what}: Escape ends the drag");
        assert_eq!(system.open_rects_windows(), [], "{what}: the window of rects is closed");
        let after = painted(&dock);
        let left: Vec<_> = after.iter().filter(|shape| !before.contains(shape)).collect();
        assert!(left.is_empty(), "{what}: the target's window paints as before the drag, and not {left:?}");
    }
}

/// Where the window system gives no window for the mark, or fails the one it gave, the main window alone shows the mark. None
/// is asked for again in that drag; the next one asks anew.
#[trial]
fn a_drop_mark_the_system_gives_no_window_for_shows_only_in_the_targets_window() {
    for (os, opened) in [Os::Linux, Os::Windows].into_iter().flat_map(|os| [(os, false), (os, true)]) {
        let system = Arc::new(FakeSystem::new());
        let mut dock = NativeDock::on(os, Arc::clone(&system));
        system.refuse_rects(!opened);
        drag_over_group(&mut dock, &system, os, 1.0);
        dock.frame(vec![]);
        assert_eq!(system.open_rects_windows().len(), usize::from(opened), "{os:?}");
        system.refuse_rects(true);
        for frame in 0..3 {
            dock.frame(vec![]);
            assert_eq!(system.open_rects_windows(), [], "{os:?}: no window is left");
            let Some(DropMark::Region { area, .. }) = drag::mark(&dock.windows.ctx) else { panic!("the main window's group marks the region") };
            // The main window left the lines to the window that fails in the first of these frames.
            assert_eq!(paints_lines(&dock.root_shapes, area), !opened || frame > 0, "{os:?}, frame {frame}: the main window paints the whole mark");
            assert!(!palette_copies(&dock), "the palette shows none");
        }
        assert_eq!(system.rects_asked(), 1, "{os:?}: one attempt in a drag");
        system.refuse_rects(false);
        dock.frame(vec![key_press(Key::Escape, Modifiers::NONE)]);
        system.set_buttons_held(None);
        dock.windows.child_info(info(true, FLOAT_AT));
        dock.frame(vec![release(ROW_AT)]);
        dock.frame(vec![]);
        drag_over_group(&mut dock, &system, os, 1.0);
        dock.frame(vec![]);
        assert_eq!((system.rects_asked(), system.open_rects_windows().len()), (2, 1), "{os:?}: the next drag has a window");
    }
}

/// Where the app moves windows itself and the platform tells the system pointer: the window follows the
/// system pointer, not the pass's pointer event, which can be an older sample than the window's current place (the
/// window moves between passes). Measured from such an event the window lands a step behind the pointer each pass and
/// stays behind after the release; from the system pointer the pressed point stays under the pointer, also at the
/// release that comes a move after the last pass.
#[trial]
fn a_native_palette_the_app_moves_follows_the_system_pointer_not_a_stale_event() {
    let system = Arc::new(FakeSystem::new());
    let mut dock = NativeDock::on(Os::Linux, Arc::clone(&system));
    let mut window = FLOAT_AT;
    let mut desktop = FLOAT_AT.min + ROW_AT.to_vec2();
    system.set_pointer(Some([desktop.x, desktop.y]));
    for events in [vec![moved(ROW_AT)], vec![press(ROW_AT)]] {
        window = Rect::from_min_size(*outer_positions(&dock.frame(events).1).last().unwrap_or(&window.min), window.size());
    }
    // Away from the main window, so the release docks nothing.
    let step = Vec2::new(40.0, 25.0);
    let mut moves = 0;
    for _ in 0..4 {
        let older = desktop;
        desktop += step;
        system.set_pointer(Some([desktop.x, desktop.y]));
        // The pass's event is the previous sample, relative to where the window is now. The first one is still the
        // pressed point, so the drag starts a pass later.
        let event = moved(older - window.min.to_vec2());
        if let Some(to) = outer_positions(&dock.frame(vec![event]).1).last() {
            window = Rect::from_min_size(*to, window.size());
            moves += 1;
            assert_eq!(window.min + ROW_AT.to_vec2(), desktop, "the pressed point stays under the system pointer");
        }
    }
    assert_eq!(moves, 3, "the window follows every pass once the drag has started");
    // The pointer moves once more before the release reaches the app.
    desktop += step;
    system.set_pointer(Some([desktop.x, desktop.y]));
    for events in [vec![release(desktop - window.min.to_vec2())], vec![], vec![]] {
        if let Some(to) = outer_positions(&dock.frame(events).1).last() {
            window = Rect::from_min_size(*to, window.size());
        }
    }
    assert_eq!(window.min + ROW_AT.to_vec2(), desktop, "the window lands where the pointer let go");
}

/// While the app moves a native palette by its title row, the dock records no placement, though the OS window reports
/// a new place in every pass: the workspace takes no edit per pass of the drag, and records where the window was let
/// go once the move ends.
#[trial]
fn a_native_palette_records_its_place_once_its_move_ends_and_not_in_each_pass_of_it() {
    let system = Arc::new(FakeSystem::new());
    let mut dock = NativeDock::on(Os::Linux, Arc::clone(&system));
    let mut window = FLOAT_AT;
    let mut desktop = FLOAT_AT.min + ROW_AT.to_vec2();
    system.set_pointer(Some([desktop.x, desktop.y]));
    let recorded = |actions: &[Action<u32>]| actions.iter().filter(|action| matches!(action, Action::SetNative { .. })).count();
    // Each frame, the OS puts the window where the app sent it, and the window reports that place in the next.
    let frame = |dock: &mut NativeDock, window: &mut Rect, events: Vec<Event>| {
        let (actions, commands) = dock.frame(events);
        if let Some(to) = outer_positions(&commands).last() {
            *window = Rect::from_min_size(*to, window.size());
            dock.windows.child_info(info(true, *window));
        }
        actions
    };
    for events in [vec![moved(ROW_AT)], vec![press(ROW_AT)]] {
        frame(&mut dock, &mut window, events);
    }
    // Away from the main window, so the release docks nothing.
    let step = Vec2::new(40.0, 25.0);
    let mut during = 0;
    for _ in 0..6 {
        desktop += step;
        system.set_pointer(Some([desktop.x, desktop.y]));
        let event = moved(desktop - window.min.to_vec2());
        during += recorded(&frame(&mut dock, &mut window, vec![event]));
    }
    assert_ne!(window.min, FLOAT_AT.min, "the window follows the drag");
    assert_eq!(during, 0, "no placement is recorded while the move runs");
    let mut after = 0;
    let let_go = release(desktop - window.min.to_vec2());
    for events in [vec![let_go], vec![], vec![]] {
        after += recorded(&frame(&mut dock, &mut window, events));
    }
    assert!(after >= 1, "the place the window was let go at is recorded once the move ends");
    let placed = dock.workspace.layout().floating[0].native.as_ref().and_then(Placement::position);
    assert_eq!(placed.map(Pos2::from), Some(window.min), "the workspace holds where the window was let go");
}

/// App resizes on the first and a later title-row move pass wait until release and keep the release position.
#[trial]
fn a_native_palette_keeps_an_app_width_edited_during_a_title_row_move() {
    let system = Arc::new(FakeSystem::new());
    let mut dock = NativeDock::on(Os::Linux, Arc::clone(&system));
    let mut window = FLOAT_AT;
    let mut desktop = window.min + ROW_AT.to_vec2();
    system.set_pointer(Some([desktop.x, desktop.y]));
    for events in [vec![moved(ROW_AT)], vec![press(ROW_AT)]] {
        dock.frame(events);
    }
    let width = window.width() + 100.0;
    for pass in 0..4 {
        desktop += Vec2::new(40.0, 25.0);
        system.set_pointer(Some([desktop.x, desktop.y]));
        if pass == 0 {
            dock.widen = Some(width - 25.0);
        } else if pass == 3 {
            dock.widen = Some(width);
        }
        let commands = dock.frame(vec![moved(desktop - window.min.to_vec2())]).1;
        window = placed_by(&commands, window);
        dock.windows.child_info(info(true, window));
        assert_eq!(window.width(), FLOAT_AT.width(), "the palette receives no width edit on move pass {pass}: {commands:?}");
    }
    assert_ne!(window.min, FLOAT_AT.min, "the title row moved the window");
    desktop += Vec2::new(40.0, 25.0);
    system.set_pointer(Some([desktop.x, desktop.y]));
    for events in [vec![release(desktop - window.min.to_vec2())], vec![], vec![]] {
        window = placed_by(&dock.frame(events).1, window);
        dock.windows.child_info(info(true, window));
    }
    let expected = Rect::from_min_size(desktop - ROW_AT.to_vec2(), Vec2::new(width, FLOAT_AT.height()));
    assert_eq!(window, expected, "the edited width reaches the window at its release position");
    let place = dock.workspace.layout().floating[0].native.as_ref().expect("the palette has a placement");
    assert_eq!((place.position(), place.normal.size), (Some(expected.min.into()), expected.size().into()));
}

/// A minimized column still takes an app width after a title-row move, even before the host applies the dock's report.
#[trial]
fn a_minimized_native_palette_keeps_its_deferred_size_before_the_host_applies_the_report() {
    let system = Arc::new(FakeSystem::new());
    let mut dock = NativeDock::on(Os::Linux, Arc::clone(&system));
    Arc::make_mut(&mut dock.workspace).apply(Action::set_minimized(1, true), false, |_| Permissions::ALL).expect("the group minimizes");
    let mut window = FLOAT_AT;
    for _ in 0..3 {
        placed_frame(&mut dock, vec![], &mut window);
    }
    let strip = window.size();
    assert!(strip.y < FLOAT_AT.height(), "the window shrank to its strips");
    let viewport = dock.palette.expect("the dock opened the palette");
    let frame = |dock: &mut NativeDock, window: &mut Rect, events, edit: Option<Vec2>| {
        let mut actions = Vec::new();
        let workspace = &mut dock.workspace;
        let out = dock.windows.frame(vec![], events, |ui| {
            if let Some(size) = edit {
                let mut place = native::native_place(ui.ctx(), &workspace.layout().floating[0], viewport).expect("the dock showed the palette");
                place.normal.size = size.into();
                Arc::make_mut(workspace).apply(Action::set_native(1, Some(place)), false, |_| Permissions::ALL).expect("the app edits the size");
            }
            actions =
                DockArea::new("Native dock", Bind::given(Arc::clone(workspace)), &dock.specs, &mut Palettes, DockConfig::default()).show(ui).actions;
        });
        let commands: Vec<_> = out.commands.into_iter().filter(|(id, _)| *id == viewport).map(|(_, command)| command).collect();
        *window = placed_by(&commands, *window);
        dock.windows.child_info(info(true, *window));
        actions
    };
    let mut desktop = window.min + ROW_AT.to_vec2();
    system.set_pointer(Some([desktop.x, desktop.y]));
    for events in [vec![moved(ROW_AT)], vec![press(ROW_AT)]] {
        frame(&mut dock, &mut window, events, None);
    }
    let size = FLOAT_AT.size() + Vec2::new(100.0, 30.0);
    for step in 0..4 {
        desktop += Vec2::new(40.0, 25.0);
        system.set_pointer(Some([desktop.x, desktop.y]));
        let at = desktop - window.min.to_vec2();
        frame(&mut dock, &mut window, vec![moved(at)], (step == 0).then_some(size));
        assert_eq!(window.size(), strip, "the app size waits while the title row moves");
    }
    assert_ne!(window.min, FLOAT_AT.min, "the title row moved the window");
    let release_at = desktop - window.min.to_vec2();
    let expected_pos = window.min;
    frame(&mut dock, &mut window, vec![release(release_at)], None);
    let expected_strip = Rect::from_min_size(expected_pos, Vec2::new(size.x, strip.y));
    let mut actions = Vec::new();
    for _ in 0..3 {
        actions = frame(&mut dock, &mut window, vec![], None);
        assert_eq!(window, expected_strip, "the strip takes the edited width");
        assert!(
            actions.iter().any(|action| matches!(action, Action::SetNative { placement: Some(place), .. }
                if place.normal.size == <[f32; 2]>::from(size) && place.position() == Some(expected_pos.into()))),
            "each unapplied report keeps the expanded size at the release position: {actions:?}"
        );
    }
    for action in actions {
        Arc::make_mut(&mut dock.workspace).apply(action, false, |_| Permissions::ALL).expect("the host applies the report");
    }
    Arc::make_mut(&mut dock.workspace).apply(Action::set_minimized(1, false), false, |_| Permissions::ALL).expect("the group restores");
    placed_frame(&mut dock, vec![], &mut window);
    assert_eq!(window, Rect::from_min_size(expected_pos, size), "restoring takes the reported expanded height");
}

/// Where the OS moves windows and the app reads the system pointer and button meanwhile (macOS): the title row's press
/// hands the move to the OS in its own pass, the system pointer over the main window's group marks it (Cmd keeps the
/// drop floating), and the window docks when the system tells the button is up, not on the first pass after the
/// hand-off. A click on the row docks nothing.
#[trial]
fn dragging_a_native_palette_by_its_title_row_docks_it_where_the_os_moves_windows() {
    let system = Arc::new(FakeSystem::new());
    let mut dock = NativeDock::on(Os::Mac, system.clone());
    let pressed_at = FLOAT_AT.min + ROW_AT.to_vec2();
    system.set_pointer(Some([pressed_at.x, pressed_at.y]));
    system.set_buttons_held(Some(HeldButtons::PRIMARY));
    dock.frame(vec![moved(ROW_AT)]);
    let (_, commands) = dock.frame(vec![press(ROW_AT)]);
    assert!(commands.contains(&ViewportCommand::StartDrag), "the press hands the move to the OS: {commands:?}");
    system.set_buttons_held(Some(HeldButtons::NONE));
    let mut clicked = false;
    for _ in 0..3 {
        clicked |= docks_window(&dock.frame(vec![]).0);
    }
    assert!(!clicked && drag::mark(&dock.windows.ctx).is_none(), "a click on the row docks nothing");
    system.set_buttons_held(Some(HeldButtons::PRIMARY));
    dock.frame(vec![press(ROW_AT)]);
    dock.frame(vec![]);
    system.set_pointer(Some([OVER_GROUP.x, OVER_GROUP.y]));
    let mut docked = false;
    for _ in 0..3 {
        docked |= docks_window(&dock.frame(vec![]).0);
    }
    assert!(drag::mark(&dock.windows.ctx).is_some(), "the group under the system pointer shows the drop mark");
    system.set_command_held(Some(true));
    for _ in 0..2 {
        docked |= docks_window(&dock.frame(vec![]).0);
    }
    assert!(drag::mark(&dock.windows.ctx).is_none(), "Cmd keeps the drop floating");
    system.set_command_held(Some(false));
    for _ in 0..2 {
        docked |= docks_window(&dock.frame(vec![]).0);
    }
    assert!(!docked, "nothing docks while the system holds the button");
    system.set_buttons_held(Some(HeldButtons::NONE));
    for _ in 0..3 {
        docked |= docks_window(&dock.frame(vec![]).0);
    }
    assert!(docked, "the button's release docks the whole window");
}

/// On Windows the system's move loop moves the palette, so the window follows the pointer at the pointer's rate and
/// not once per frame: a press on the title row stays a click, and once the drag has passed the click distance the app
/// puts the pressed point under the pointer and then hands the move to the OS. The system pointer over the main
/// window's group marks it, Ctrl keeps the drop floating, and the window docks when the system tells the button is up.
#[trial]
fn dragging_a_native_palette_by_its_title_row_hands_the_move_to_the_os_on_windows() {
    let system = Arc::new(FakeSystem::new());
    let mut dock = NativeDock::on(Os::Windows, system.clone());
    let pressed_at = FLOAT_AT.min + ROW_AT.to_vec2();
    system.set_pointer(Some([pressed_at.x, pressed_at.y]));
    system.set_buttons_held(Some(HeldButtons::PRIMARY));
    dock.frame(vec![moved(ROW_AT)]);
    let (_, pressed) = dock.frame(vec![press(ROW_AT)]);
    assert!(!pressed.contains(&ViewportCommand::StartDrag), "a press alone hands nothing to the OS: {pressed:?}");
    // Away from the main window, so the start of the drag docks nothing.
    let by = Vec2::new(30.0, 20.0);
    system.set_pointer(Some([pressed_at.x + by.x, pressed_at.y + by.y]));
    let (_, started) = dock.frame(vec![moved(ROW_AT + by)]);
    let handed = started.iter().position(|command| *command == ViewportCommand::StartDrag);
    let placed = started.iter().position(|command| *command == ViewportCommand::OuterPosition(FLOAT_AT.min + by));
    assert!(handed.is_some(), "the drag hands the move to the OS: {started:?}");
    assert!(placed.is_some() && placed < handed, "with the pressed point under the pointer first: {started:?}");
    system.set_pointer(Some([OVER_GROUP.x, OVER_GROUP.y]));
    let mut docked = false;
    let mut placed_after = Vec::new();
    for _ in 0..3 {
        let (actions, commands) = dock.frame(vec![]);
        docked |= docks_window(&actions);
        placed_after.extend(outer_positions(&commands));
    }
    assert!(placed_after.is_empty(), "the OS moves the window, the app sends it no place: {placed_after:?}");
    assert!(drag::mark(&dock.windows.ctx).is_some(), "the group under the system pointer shows the drop mark");
    system.set_command_held(Some(true));
    for _ in 0..2 {
        docked |= docks_window(&dock.frame(vec![]).0);
    }
    assert!(drag::mark(&dock.windows.ctx).is_none(), "Ctrl keeps the drop floating");
    system.set_command_held(Some(false));
    for _ in 0..2 {
        docked |= docks_window(&dock.frame(vec![]).0);
    }
    assert!(!docked, "nothing docks while the system holds the button");
    system.set_buttons_held(Some(HeldButtons::NONE));
    for _ in 0..3 {
        docked |= docks_window(&dock.frame(vec![]).0);
    }
    assert!(docked, "the button's release docks the whole window");
}

/// Starts a drag of the palette's title row on Windows by `by` from the pressed point, which hands the move to the OS,
/// with the system pointer and the primary button following.
fn hand_windows_move_to_os(dock: &mut NativeDock, system: &FakeSystem, by: Vec2) {
    let pressed_at = FLOAT_AT.min + ROW_AT.to_vec2();
    system.set_pointer(Some([pressed_at.x, pressed_at.y]));
    system.set_buttons_held(Some(HeldButtons::PRIMARY));
    dock.frame(vec![moved(ROW_AT)]);
    dock.frame(vec![press(ROW_AT)]);
    system.set_pointer(Some([pressed_at.x + by.x, pressed_at.y + by.y]));
    let (_, started) = dock.frame(vec![moved(ROW_AT + by)]);
    assert!(started.contains(&ViewportCommand::StartDrag), "the drag hands the move to the OS: {started:?}");
}

/// On Windows the OS moves the palette up to the release, and the pointer can move past the last pass before the
/// release reaches the app: the move ends where the system pointer is at the release, not where the last pass saw it.
#[trial]
fn a_native_palette_the_os_moves_on_windows_ends_where_the_pointer_let_go() {
    // The window rect the move ends with, when the pointer moves by `past` after the last pass and before the release.
    let ended_at = |past: Vec2| {
        let system = Arc::new(FakeSystem::new());
        let mut dock = NativeDock::on(Os::Windows, system.clone());
        // Away from the main window, so nothing docks.
        hand_windows_move_to_os(&mut dock, &system, Vec2::new(30.0, 20.0));
        let last_pass = FLOAT_AT.min + ROW_AT.to_vec2() + Vec2::new(200.0, 120.0);
        system.set_pointer(Some([last_pass.x, last_pass.y]));
        dock.frame(vec![]);
        let let_go = last_pass + past;
        dock.windows.child_info(info(true, Rect::from_min_size(let_go - ROW_AT.to_vec2(), FLOAT_AT.size())));
        system.set_pointer(Some([let_go.x, let_go.y]));
        system.set_buttons_held(Some(HeldButtons::NONE));
        let mut actions = Vec::new();
        for events in [vec![release(ROW_AT)], vec![], vec![]] {
            actions.extend(dock.frame(events).0);
        }
        assert!(!docks_window(&actions), "a move away from the main window docks nothing");
        let ended: Vec<Rect> =
            actions.iter().filter_map(|action| if let Action::MoveFloating { rect, .. } = action { Some(*rect) } else { None }).collect();
        assert_eq!(ended.len(), 1, "the move ends once: {actions:?}");
        ended[0]
    };
    let past = Vec2::new(60.0, 40.0);
    let still = ended_at(Vec2::ZERO);
    let moved_on = ended_at(past);
    assert_eq!(moved_on.min - still.min, past, "the move ends where the pointer let go: {still:?} then {moved_on:?}");
}

#[trial]
fn a_touch_contact_keeps_a_windows_palette_move_in_the_app_until_release() {
    let system = Arc::new(FakeSystem::new());
    let mut dock = NativeDock::on(Os::Windows, system.clone());
    system.set_pointer(Some([9000.0, 9000.0]));
    system.set_buttons_held(Some(HeldButtons::NONE));
    let touch = |phase, pos| Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(7), phase, pos, force: Some(0.5) };
    dock.frame(vec![touch(egui::TouchPhase::Start, ROW_AT), moved(ROW_AT), press(ROW_AT)]);
    let at = ROW_AT + Vec2::new(30.0, 20.0);
    let (actions, commands) = dock.frame(vec![touch(egui::TouchPhase::Move, at), moved(at)]);
    assert!(!commands.contains(&ViewportCommand::StartDrag), "the contact stays app-controlled: {commands:?}");
    assert!(!outer_positions(&commands).is_empty(), "the app moves the palette for the contact");
    assert_eq!(
        outer_positions(&commands).last(),
        Some(&(FLOAT_AT.min + (at - ROW_AT))),
        "the contact moves the palette independently of the mouse cursor"
    );
    assert!(!actions.iter().any(|action| matches!(action, Action::MoveFloating { .. })), "the contact is still held");
    for _ in 0..3 {
        let (actions, commands) = dock.frame(vec![]);
        assert!(!commands.contains(&ViewportCommand::StartDrag), "an idle pass starts no OS handoff");
        assert!(!actions.iter().any(|action| matches!(action, Action::MoveFloating { .. })), "an idle pass does not release the contact");
    }
    let mut ended = 0;
    for events in [vec![touch(egui::TouchPhase::End, ROW_AT), release(ROW_AT)], vec![], vec![]] {
        ended += dock.frame(events).0.iter().filter(|action| matches!(action, Action::MoveFloating { .. })).count();
    }
    assert_eq!(ended, 1, "the contact's release ends the move once");
    hand_windows_move_to_os(&mut dock, &system, Vec2::new(20.0, 10.0));
}

#[trial]
fn a_windows_palette_move_uses_the_final_os_rect_after_the_cursor_moves_on() {
    let ended_at = |past: Vec2| {
        let system = Arc::new(FakeSystem::new());
        let mut dock = NativeDock::on(Os::Windows, system.clone());
        hand_windows_move_to_os(&mut dock, &system, Vec2::new(30.0, 20.0));
        let released = FLOAT_AT.translate(Vec2::new(210.0, 140.0));
        dock.windows.child_info(info(true, released));
        let releasing = released.min + ROW_AT.to_vec2();
        system.set_pointer(Some([releasing.x, releasing.y]));
        dock.frame(vec![]);
        let after_release = released.min + ROW_AT.to_vec2() + past;
        system.set_pointer(Some([after_release.x, after_release.y]));
        system.set_buttons_held(Some(HeldButtons::NONE));
        let mut ended = Vec::new();
        for events in [vec![release(ROW_AT)], vec![], vec![]] {
            ended.extend(dock.frame(events).0.into_iter().filter_map(
                |action| {
                    if let Action::MoveFloating { rect, .. } = action { Some(rect) } else { None }
                },
            ));
        }
        assert_eq!(ended.len(), 1, "the move ends once");
        assert_eq!(dock.workspace.layout().floating[0].rect, ended[0], "the floating layout keeps the completed move's rect");
        ended[0]
    };
    assert_eq!(ended_at(Vec2::ZERO), ended_at(Vec2::new(100.0, 0.0)), "unpressed cursor motion does not move the completed window");
}

/// How the OS runs a move of a palette on Windows, up to its release.
#[derive(Clone, Copy, Debug, Default)]
struct OsMove {
    /// How far from its place under the pointer the window lies: the pointer can go on before the OS takes the move.
    beside: Vec2,
    /// Windows shows only an outline and moves the window as the button goes up.
    outline: bool,
    /// The system tells the pointer in the points of a display of twice the density of the palette's.
    denser: bool,
    /// How far the cursor goes on before the app reads the release.
    past: Vec2,
}

/// On Windows a palette the OS moves docks on the spot where the drag showed its mark last, wherever over the main window
/// that is and however the OS moves the window. The release event repeats the last pointer move before the OS took the
/// move.
#[trial]
fn a_windows_palette_docks_where_it_was_let_go() {
    let drops = |on: Pos2, event: Pos2, os: OsMove| {
        let system = Arc::new(FakeSystem::new());
        let mut dock = NativeDock::on(Os::Windows, system.clone());
        hand_windows_move_to_os(&mut dock, &system, HANDED_AFTER);
        let points = |at: Pos2| if os.denser { [at.x / 2.0, at.y / 2.0] } else { [at.x, at.y] };
        let point_at = |at: Pos2| system.set_pointer_sample(DesktopPointer { points: Some(points(at)), pixels: Some([at.x, at.y]) });
        let lands = info(true, Rect::from_min_size(on - ROW_AT.to_vec2() + os.beside, FLOAT_AT.size()));
        let handed = info(true, FLOAT_AT.translate(HANDED_AFTER));
        dock.windows.child_info(if os.outline { handed } else { lands.clone() });
        point_at(on);
        for _ in 0..3 {
            dock.frame(vec![]);
        }
        dock.windows.child_info(lands);
        point_at(on + os.past);
        system.set_buttons_held(Some(HeldButtons::NONE));
        let mut docked = Vec::new();
        for events in [vec![release(event)], vec![], vec![], vec![], vec![]] {
            docked.extend(dock.frame(events).0.into_iter().filter(|action| matches!(action, Action::MoveWindow { .. })));
        }
        docked
    };
    let mut spots = Vec::new();
    for x in (0..=12).map(|step| MAIN_AT.left() + 10.0 + step as f32 * (MAIN_AT.width() - 20.0) / 12.0) {
        let on = Pos2::new(x, OVER_GROUP.y);
        let expected = drops(on, ROW_AT, OsMove::default());
        assert_eq!(expected.len(), 1, "the palette docks once at {on:?}");
        for os in [
            OsMove::default(),
            OsMove { beside: Vec2::new(-24.0, 9.0), ..OsMove::default() },
            OsMove { beside: Vec2::new(24.0, -9.0), past: Vec2::new(100.0, 0.0), ..OsMove::default() },
            OsMove { past: Vec2::new(0.0, 700.0), ..OsMove::default() },
            OsMove { outline: true, ..OsMove::default() },
            OsMove { denser: true, ..OsMove::default() },
        ] {
            assert_eq!(drops(on, ROW_AT + HANDED_AFTER, os), expected, "at {on:?}, {os:?}");
        }
        if !spots.contains(&expected) {
            spots.push(expected);
        }
    }
    assert!(spots.len() > 1, "the points reach more than one spot: {spots:?}");
}

/// Escape ends the Windows move loop without the button's release, and the OS then sends the app a release while the
/// button is still down: the move is canceled, the palette goes back to where it was before the drag, nothing docks
/// (even when the OS window was over the main window's group when the loop ended), modifiers in the main window are
/// no longer overridden by the ended move, and the palette can be dragged again.
#[trial]
fn a_native_palette_move_the_os_cancels_on_windows_puts_it_back_and_docks_nothing() {
    let system = Arc::new(FakeSystem::new());
    let mut dock = NativeDock::on(Os::Windows, system.clone());
    hand_windows_move_to_os(&mut dock, &system, Vec2::new(30.0, 20.0));
    let over_main = Rect::from_min_size(OVER_GROUP - ROW_AT.to_vec2(), FLOAT_AT.size());
    dock.windows.child_info(info(true, over_main));
    system.set_pointer(Some([OVER_GROUP.x, OVER_GROUP.y]));
    for _ in 0..2 {
        dock.frame(vec![]);
    }
    assert!(drag::mark(&dock.windows.ctx).is_some(), "the group under the system pointer shows the drop mark");
    let (actions, commands) = dock.frame(vec![release(ROW_AT)]);
    let mut docked = docks_window(&actions);
    assert_eq!(outer_positions(&commands).last(), Some(&FLOAT_AT.min), "the canceled move puts the window back: {commands:?}");
    dock.windows.child_info(info(true, FLOAT_AT));
    system.set_buttons_held(Some(HeldButtons::NONE));
    for _ in 0..3 {
        docked |= docks_window(&dock.frame(vec![]).0);
    }
    assert!(!docked, "a canceled move over a drop target docks nothing");
    assert!(drag::mark(&dock.windows.ctx).is_none(), "and shows no drop mark");
    dock.frame_with(vec![Event::ModifiersChanged(Modifiers { shift: true, ..Modifiers::NONE })], vec![]);
    assert!(dock.windows.ctx.input(|input| input.modifiers.shift), "the ended move stops overriding the main window's modifiers");
    hand_windows_move_to_os(&mut dock, &system, Vec2::new(25.0, 15.0));

    // A cancel of the press the app sees itself puts the window back in the same way.
    let mut dock = NativeDock::on(Os::Windows, system.clone());
    hand_windows_move_to_os(&mut dock, &system, Vec2::new(30.0, 20.0));
    dock.windows.child_info(info(true, over_main));
    system.set_pointer(Some([OVER_GROUP.x, OVER_GROUP.y]));
    dock.frame(vec![]);
    let (actions, commands) = dock.frame(vec![key_press(Key::Escape, Modifiers::NONE)]);
    let mut docked = docks_window(&actions);
    assert_eq!(outer_positions(&commands).last(), Some(&FLOAT_AT.min), "the canceled press puts the window back: {commands:?}");
    dock.windows.child_info(info(true, FLOAT_AT));
    system.set_buttons_held(Some(HeldButtons::NONE));
    for events in [vec![release(ROW_AT)], vec![], vec![]] {
        docked |= docks_window(&dock.frame(events).0);
    }
    assert!(!docked, "a canceled press docks nothing");
}

/// On Windows, changing `WS_EX_LAYERED` on a window inside `SC_MOVE` drops mouse capture and aborts the move loop, so
/// a tracked OS move over a drop target marks the target without fading the OS window, whereas macOS still fades its
/// `NSWindow`.
#[trial]
fn a_windows_tracked_palette_move_over_a_drop_target_does_not_fade_the_os_window() {
    use craft_ui::runtime::windows::WindowAction;
    use craft_ui::testing::windows::applied_actions;

    let faded_in =
        |sent: &[(ViewportId, WindowAction)]| sent.iter().any(|(_, action)| matches!(action, WindowAction::SetOpacity(alpha) if *alpha < 1.0));

    let system = Arc::new(FakeSystem::new());
    let mut dock = NativeDock::on(Os::Windows, system.clone());
    let _ = applied_actions(&dock.windows.ctx);
    hand_windows_move_to_os(&mut dock, &system, Vec2::new(30.0, 20.0));
    dock.windows.child_info(info(true, Rect::from_min_size(OVER_GROUP - ROW_AT.to_vec2(), FLOAT_AT.size())));
    system.set_pointer(Some([OVER_GROUP.x, OVER_GROUP.y]));
    for _ in 0..3 {
        dock.frame(vec![]);
    }
    assert!(drag::mark(&dock.windows.ctx).is_some(), "the main window's group marks the drop on Windows");
    let windows_sent = applied_actions(&dock.windows.ctx);
    assert!(!faded_in(&windows_sent), "Windows leaves WS_EX_LAYERED untouched during a tracked OS move: {windows_sent:?}");
    system.set_buttons_held(Some(HeldButtons::NONE));
    let mut docked = false;
    for events in [vec![release(ROW_AT)], vec![], vec![]] {
        docked |= docks_window(&dock.frame(events).0);
    }
    assert!(docked, "releasing over the marked group docks the palette");

    let system = Arc::new(FakeSystem::new());
    let mut mac = NativeDock::on(Os::Mac, system.clone());
    let _ = applied_actions(&mac.windows.ctx);
    let pressed_at = FLOAT_AT.min + ROW_AT.to_vec2();
    system.set_pointer(Some([pressed_at.x, pressed_at.y]));
    system.set_buttons_held(Some(HeldButtons::PRIMARY));
    mac.frame(vec![moved(ROW_AT)]);
    mac.frame(vec![press(ROW_AT)]);
    system.set_pointer(Some([OVER_GROUP.x, OVER_GROUP.y]));
    for _ in 0..3 {
        mac.frame(vec![]);
    }
    assert!(drag::mark(&mac.windows.ctx).is_some(), "the main window's group marks the drop on macOS");
    let mac_sent = applied_actions(&mac.windows.ctx);
    assert!(faded_in(&mac_sent), "macOS fades NSWindow while a drop target is marked: {mac_sent:?}");
}

/// On Windows a click on the palette's title row, with no drag, hands no move to the OS and docks nothing.
#[trial]
fn a_click_on_a_native_palettes_title_row_hands_no_move_to_the_os_on_windows() {
    let system = Arc::new(FakeSystem::new());
    let mut dock = NativeDock::on(Os::Windows, system.clone());
    let pressed_at = FLOAT_AT.min + ROW_AT.to_vec2();
    system.set_pointer(Some([pressed_at.x, pressed_at.y]));
    system.set_buttons_held(Some(HeldButtons::PRIMARY));
    let mut sent = dock.frame(vec![moved(ROW_AT)]).1;
    sent.extend(dock.frame(vec![press(ROW_AT)]).1);
    system.set_buttons_held(Some(HeldButtons::NONE));
    let mut docked = false;
    for events in [vec![release(ROW_AT)], vec![], vec![]] {
        let (actions, commands) = dock.frame(events);
        docked |= docks_window(&actions);
        sent.extend(commands);
    }
    assert!(!sent.contains(&ViewportCommand::StartDrag), "a click hands no move to the OS: {sent:?}");
    assert!(outer_positions(&sent).is_empty(), "and moves no window: {sent:?}");
    assert!(!docked, "a click on the row docks nothing");
}

/// A point near the main window's start edge, in its own coordinates: away from the middle of its group.
const STALE: Pos2 = Pos2::new(5.0, 300.0);

/// The main window keeps the place it saw the pointer last when the palette over it takes the pointer, and may never
/// learn that the pointer left: AppKit sends no exit for a window of the app laid over it, and the press holds the
/// pointer in the palette's window. A drag of the palette resolves the main window's drops at the system pointer all
/// the same, never at that place.
#[trial]
fn a_palette_drag_resolves_the_main_windows_drops_at_the_system_pointer_not_where_it_saw_the_pointer_last() {
    let system = Arc::new(FakeSystem::new());
    let mut dock = NativeDock::on(Os::Mac, system.clone());
    dock.frame_with(vec![moved(STALE)], vec![]);
    let pressed_at = FLOAT_AT.min + ROW_AT.to_vec2();
    system.set_pointer(Some([pressed_at.x, pressed_at.y]));
    system.set_buttons_held(Some(HeldButtons::PRIMARY));
    dock.frame(vec![moved(ROW_AT)]);
    dock.frame(vec![press(ROW_AT)]);
    dock.frame(vec![]);
    system.set_pointer(Some([OVER_GROUP.x, OVER_GROUP.y]));
    let mut docked = false;
    for _ in 0..3 {
        docked |= docks_window(&dock.frame(vec![]).0);
    }
    let mark = drag::mark(&dock.windows.ctx);
    // The group fills the main window: a drop in its middle joins it, so the mark is the whole group.
    let group = Rect::from_min_size(Pos2::ZERO, MAIN_AT.size());
    assert!(
        matches!(mark, Some(DropMark::Region { area, .. }) if area == group),
        "the middle of the group under the system pointer is marked, the whole group: {mark:?}"
    );
    system.set_buttons_held(Some(HeldButtons::NONE));
    for _ in 0..3 {
        docked |= docks_window(&dock.frame(vec![]).0);
    }
    assert!(docked, "the release docks the whole window");
}

/// The steps of the stepped palette's column.
fn palette_steps(dock: &NativeDock) -> Option<u16> {
    dock.workspace.layout().floating[0].column.steps
}

/// One frame of `dock` with `child` events, after which the palette's window is where the app sent it, as the OS
/// puts it: its commands, with `at` the window's rect.
fn placed_frame(dock: &mut NativeDock, child: Vec<Event>, at: &mut Rect) -> Vec<ViewportCommand> {
    placed_frame_at(dock, child, at, 1.0)
}

/// [`placed_frame`] with the palette's window on a display of `pixels_per_point`.
fn placed_frame_at(dock: &mut NativeDock, child: Vec<Event>, at: &mut Rect, pixels_per_point: f32) -> Vec<ViewportCommand> {
    let (_, commands) = dock.frame(child);
    for command in &commands {
        match command {
            ViewportCommand::OuterPosition(to) => *at = Rect::from_min_size(*to, at.size()),
            ViewportCommand::InnerSize(size) => *at = Rect::from_min_size(at.min, *size),
            _ => {}
        }
    }
    dock.windows.child_info(scaled(true, *at, pixels_per_point));
    commands
}

/// A native palette whose column has steps (a toolbar) is sized by the app, not the OS: a drag of its side sets whole
/// steps and the window takes their width at once, a drag of its left side keeps its right edge, and the OS is never
/// asked to resize it. The drag holds on where the OS resizes undecorated windows (Windows): a size change the app
/// makes under the held press ends no press.
#[trial]
fn a_native_stepped_palette_resizes_in_whole_steps_that_the_app_runs() {
    let grid = tools_grid();
    for os in [Os::Mac, Os::Windows] {
        let mut dock = NativeDock::stepped(os, Arc::new(FakeSystem::new()));
        let mut at = FLOAT_AT;
        let mut sent = Vec::new();
        for _ in 0..3 {
            sent.extend(placed_frame(&mut dock, vec![], &mut at));
        }
        assert_eq!(at.width(), grid.width(1), "{os:?}: the window is as wide as its one step");

        // The right grip straddles the window's right edge.
        let grip = Pos2::new(at.width() - 1.0, at.height() / 2.0);
        for events in [vec![moved(grip)], vec![press(grip)], vec![moved(grip + Vec2::new(1.6 * (grid.width(2) - grid.width(1)), 0.0))], vec![]] {
            sent.extend(placed_frame(&mut dock, events, &mut at));
        }
        assert_eq!(palette_steps(&dock), Some(2), "{os:?}: a drag of 1.6 steps sets the whole step it reached");
        assert_eq!(at.width(), grid.width(2), "{os:?}: the window takes the width of its steps while the drag runs");
        let end = grip + Vec2::new(1.6 * (grid.width(2) - grid.width(1)), 0.0);
        for events in [vec![release(end)], vec![], vec![]] {
            sent.extend(placed_frame(&mut dock, events, &mut at));
        }
        assert_eq!(palette_steps(&dock), Some(2), "{os:?}: the release keeps the steps");

        let right = at.right();
        let grip = Pos2::new(1.0, at.height() / 2.0);
        let end = grip - Vec2::new(1.6 * (grid.width(2) - grid.width(1)), 0.0);
        for events in [vec![moved(grip)], vec![press(grip)], vec![moved(end)], vec![], vec![release(end)], vec![], vec![]] {
            sent.extend(placed_frame(&mut dock, events, &mut at));
        }
        assert_eq!(palette_steps(&dock), Some(3), "{os:?}: a drag of the left side sets whole steps too");
        assert_eq!(at.width(), grid.width(3), "{os:?}: the window takes the width of its steps");
        assert!((at.right() - right).abs() <= 0.5, "{os:?}: the right edge stays: {right} then {at:?}");
        assert!(!sent.iter().any(|command| matches!(command, ViewportCommand::BeginResize(_))), "{os:?}: the OS never resizes the window");
    }
}

/// A drag of a native stepped palette's left side follows the system pointer, not the pass's pointer event. The app
/// moves the window left each time the drag reaches another step, and the event of the next pass was sent before that
/// move, relative to the window where it stood then. Measured from such an event against the window's new place, the
/// drag reads a step too far and the window jumps out from under the pointer; from the system pointer each pass sets
/// the steps the pointer has reached, and the right edge stays, also in a pass with no pointer event. Where the system
/// gives the pointer's physical pixels (Windows), they are read at the window's own scale, so a pointer over a monitor
/// of another density, whose points the system gives at that monitor's scale, still sets the steps it reached.
#[trial]
fn a_native_stepped_palettes_left_side_follows_the_system_pointer_not_a_stale_event() {
    let grid = tools_grid();
    let step = grid.width(2) - grid.width(1);
    // The window of the pixels case is on a display of 2 pixels per point, and its points are those of a monitor at 1.
    for (os, pixels) in [(Os::Mac, false), (Os::Windows, false), (Os::Windows, true)] {
        let scale = if pixels { 2.0 } else { 1.0 };
        let system = Arc::new(FakeSystem::new());
        let point = |at: Pos2| {
            if pixels {
                let physical = [at.x * scale, at.y * scale];
                system.set_pointer_sample(DesktopPointer { points: Some(physical), pixels: Some(physical) });
            } else {
                system.set_pointer(Some([at.x, at.y]));
            }
        };
        let mut dock = NativeDock::stepped(os, Arc::clone(&system));
        let mut at = FLOAT_AT;
        for _ in 0..3 {
            placed_frame_at(&mut dock, vec![], &mut at, scale);
        }
        let (right, start) = (at.right(), at.width());
        let grip = Pos2::new(1.0, at.height() / 2.0);
        let pressed = at.min + grip.to_vec2();
        point(pressed);
        for events in [vec![moved(grip)], vec![press(grip)]] {
            placed_frame_at(&mut dock, events, &mut at, scale);
        }
        let mut sent_from = at;
        let mut desktop = pressed;
        let mut steps = Vec::new();
        for _ in 0..6 {
            desktop.x -= 0.35 * step;
            point(desktop);
            let event = moved(desktop - sent_from.min.to_vec2());
            sent_from = at;
            placed_frame_at(&mut dock, vec![event], &mut at, scale);
            let wanted = grid.steps_within(start + (pressed.x - desktop.x));
            assert_eq!(palette_steps(&dock), Some(wanted), "{os:?} {scale}: the steps the pointer reached, {} points out", pressed.x - desktop.x);
            assert_eq!(at.width(), grid.width(wanted), "{os:?} {scale}: the window takes the width of those steps");
            assert!((at.right() - right).abs() <= 0.5, "{os:?} {scale}: the right edge stays: {right} then {at:?}");
            steps.push(wanted);
        }
        assert_eq!(steps, [1, 1, 2, 2, 2, 3], "{os:?} {scale}: the drag crosses two steps and stays on each while the pointer does");
        // The pointer crosses another step with no pointer event in the pass.
        desktop.x -= step;
        point(desktop);
        placed_frame_at(&mut dock, vec![], &mut at, scale);
        assert_eq!(palette_steps(&dock), Some(4), "{os:?} {scale}: a pass with no pointer event reads the system pointer");
        assert!((at.right() - right).abs() <= 0.5, "{os:?} {scale}: the right edge stays: {right} then {at:?}");
        for events in [vec![release(desktop - at.min.to_vec2())], vec![], vec![]] {
            placed_frame_at(&mut dock, events, &mut at, scale);
        }
        assert_eq!(palette_steps(&dock), Some(4), "{os:?} {scale}: the release keeps the steps");
    }
}

/// A native stepped palette (a toolbar) opens at its content's size fully inside the work area of its monitor, whatever
/// size its rect in the dock model has: one whose content fits the work area moves up into it and keeps its steps, and
/// one taller than the work area wraps to the fewest steps whose content fits it, and opens inside it at their width.
/// At an interface zoom the work area holds fewer points.
#[trial]
fn a_native_stepped_palette_opens_inside_its_monitors_work_area() {
    // 15 cells are 15 rows at one step, which fit the work area; 30 cells are too many rows for it at one step and fit
    // it at two, whose width passes the work area's right edge from where one step fits. At a zoom of 2 the 15 rows no
    // longer fit, and 8 rows at two steps do.
    let cases = [(15, Pos2::new(40.0, 400.0), 1.0, 1), (30, Pos2::new(1440.0, 40.0), 1.0, 2), (15, Pos2::new(40.0, 40.0), 2.0, 2)];
    for (cells, corner, zoom, steps) in cases {
        let work = Rect::from_min_size(Pos2::ZERO, Vec2::new(1600.0, 660.0) / zoom);
        let system = Arc::new(FakeSystem::new());
        let monitor = Monitor::new(MonitorKey::new("Display", [1600, 700]), [0, 0], [1600, 700], 1.0).with_work_px([0, 0], [1600, 660]);
        system.set_monitors(vec![monitor]);
        let column = Column::new(vec![Group::new(vec![1], 0)]).with_steps(1);
        let palette = Floating::new(102, column, Rect::from_min_size(corner, Vec2::new(192.0, 240.0)));
        let mut dock = NativeDock::unopened(Os::Windows, system, palette, true, cells);
        dock.windows.root_env(RootEnv::new().scale(Scale::new(zoom)));
        let at = opened_palette(&mut dock);
        assert_eq!(palette_steps(&dock), Some(steps), "{cells} cells at zoom {zoom}: the steps");
        assert!(at.height() > 240.0, "{cells} cells at zoom {zoom}: the window is its content's height, not its rect's: {at:?}");
        assert!(work.contains_rect(at), "{cells} cells at zoom {zoom}: the window is inside the work area {work:?}: {at:?}");
    }
}

/// A native stepped palette saved at a place where it hangs below the work area of its monitor (a layout saved before
/// its content grew) opens inside the work area, and its new place is recorded. One that wraps to more steps opens
/// inside the work area at their width, from a saved place where one step fits.
#[trial]
fn a_native_stepped_palette_saved_below_the_work_area_opens_inside_it() {
    let work = Rect::from_min_size(Pos2::ZERO, Vec2::new(1600.0, 660.0));
    for (cells, saved_at, steps) in [(15, [900, 400], 1), (30, [1560, 40], 2)] {
        let system = Arc::new(FakeSystem::new());
        let key = MonitorKey::new("Display", [1600, 700]);
        system.set_monitors(vec![Monitor::new(key.clone(), [0, 0], [1600, 700], 1.0).with_work_px([0, 0], [1600, 660])]);
        let column = Column::new(vec![Group::new(vec![1], 0)]).with_steps(1);
        let mut palette = Floating::new(102, column, Rect::from_min_size(Pos2::new(40.0, 40.0), Vec2::new(192.0, 240.0)));
        let mut saved = Placement::new([40.0, 240.0], 1.0);
        saved.position_px = Some(saved_at);
        saved.monitor = Some(key);
        palette.native = Some(saved);
        let mut dock = NativeDock::unopened(Os::Windows, system, palette, true, cells);
        let at = opened_palette(&mut dock);
        assert_eq!(palette_steps(&dock), Some(steps), "{cells} cells: the steps");
        assert!(at.height() > 240.0, "{cells} cells: the window is its content's height: {at:?}");
        assert!(work.contains_rect(at), "{cells} cells: the window is inside the work area: {at:?}");
        let recorded = dock.workspace.layout().floating[0].native.clone().expect("the model records the window");
        assert_eq!(recorded.position(), Some([at.min.x, at.min.y]), "{cells} cells: the model records where the window opened");
    }
}

/// A native palette whose content sets its size is never taller than the work area of its monitor: one that fits its
/// content, and a toolbar whose content is too tall at its most steps. It opens as tall as the work area and inside it.
/// Moved to a monitor with more room it takes the height of its content, and moved back it is as tall as the first work
/// area again.
#[trial]
fn a_native_palette_with_taller_content_is_as_tall_as_its_monitors_work_area() {
    const LOW: f32 = 300.0;
    // The cells of the toolbar are 60 rows at its most steps.
    for (fits, cells) in [(true, BLOCK), (false, 360)] {
        for zoom in [1.0, 2.0] {
            let case = format!("fits its content: {fits}, zoom {zoom}");
            // The work areas in pixels are points times the zoom, at a scale of 1. The second one is taller than any content.
            let (low, tall) = ((LOW * zoom) as u32, 6000);
            let monitors = vec![
                Monitor::new(MonitorKey::new("Low", [4000, 6000]), [0, 0], [4000, 6000], 1.0).with_work_px([0, 0], [4000, low]),
                Monitor::new(MonitorKey::new("Tall", [4000, 6001]), [4000, 0], [4000, 6001], 1.0).with_work_px([4000, 0], [4000, tall]),
            ];
            let system = Arc::new(FakeSystem::new());
            system.set_monitors(monitors);
            let group = Column::new(vec![Group::new(vec![1], 0)]);
            let column = if fits { group } else { group.with_steps(1) };
            let palette = Floating::new(102, column, Rect::from_min_size(Pos2::new(40.0, 40.0), Vec2::new(192.0, 240.0)));
            let mut dock = NativeDock::unopened(Os::Windows, system, palette, true, cells);
            if fits {
                dock.specs = Tracked::new(Specs { rights: Permissions::ALL, least: false, most: false, stepped: false, sized: false, fits: true });
            }
            dock.windows.root_env(RootEnv::new().scale(Scale::new(zoom)));
            let mut at = opened_palette(&mut dock);
            assert!((at.height() - LOW).abs() <= 0.5, "{case}: the palette opens as tall as the work area: {at:?}");
            assert!(at.top() >= -0.5 && at.bottom() <= LOW + 0.5, "{case}: the palette is inside the work area: {at:?}");

            for (left, name) in [(4000.0, "tall"), (0.0, "low")] {
                at = Rect::from_min_size(Pos2::new(left / zoom + 40.0, 0.0), at.size());
                dock.windows.child_info(scaled(true, at, 1.0));
                for _ in 0..6 {
                    placed_frame(&mut dock, vec![], &mut at);
                }
                let height = at.height();
                if name == "low" {
                    assert!((height - LOW).abs() <= 0.5, "{case}: back on the low monitor the palette is as tall as its work area: {at:?}");
                } else {
                    assert!(height > LOW + 100.0, "{case}: on the tall monitor the palette shows more of its content: {at:?}");
                }
            }
        }
    }
}

/// At an interface zoom too, a native stepped palette saved outside the work area of its monitor opens inside it and its
/// new place is recorded: the saved place and the place it opens at are both in points at that zoom, of which the work
/// area holds fewer.
#[trial]
fn a_native_stepped_palette_saved_below_the_work_area_records_its_new_place_at_an_interface_zoom() {
    let zoom = 2.0;
    let work = Rect::from_min_size(Pos2::ZERO, Vec2::new(1600.0, 660.0) / zoom);
    let system = Arc::new(FakeSystem::new());
    let key = MonitorKey::new("Display", [1600, 700]);
    system.set_monitors(vec![Monitor::new(key.clone(), [0, 0], [1600, 700], 1.0).with_work_px([0, 0], [1600, 660])]);
    let column = Column::new(vec![Group::new(vec![1], 0)]).with_steps(1);
    let mut palette = Floating::new(102, column, Rect::from_min_size(Pos2::new(40.0, 40.0), Vec2::new(192.0, 240.0)));
    let mut saved = Placement::new([40.0, 240.0], 1.0);
    // The work area moves the window to half its saved place, so a saved place taken in other units than the place it
    // opens at would match it.
    saved.position_px = Some([1520, 214]);
    saved.monitor = Some(key);
    palette.native = Some(saved);
    let mut dock = NativeDock::unopened(Os::Windows, system, palette, true, 5);
    dock.windows.root_env(RootEnv::new().scale(Scale::new(zoom)));
    // The pass that opens the window records its new place, before the OS reports where it put it.
    let (opening, _) = dock.frame(vec![]);
    let opened = opening.iter().find_map(|action| match action {
        Action::SetNative { placement: Some(placement), .. } => placement.position(),
        _ => None,
    });
    let at = opened_palette(&mut dock);
    assert!(work.contains_rect(at), "the window is inside the work area {work:?}: {at:?}");
    assert_eq!(opened, Some([at.min.x, at.min.y]), "the opening pass records where the window opened: {opening:?}");
}

/// A native stepped palette saved at a place where it fits the work area at an interface zoom keeps exactly that place,
/// also where its corner is between two pixels: the work area moves only a window whose pixels pass its edges. Its pixels
/// are its points times the zoom.
#[trial]
fn a_native_stepped_palette_saved_inside_the_work_area_keeps_its_place_at_an_interface_zoom() {
    for (zoom, saved_at) in [(2.0, [750, 40]), (0.5, [751, 41])] {
        let system = Arc::new(FakeSystem::new());
        let key = MonitorKey::new("Display", [1600, 700]);
        system.set_monitors(vec![Monitor::new(key.clone(), [0, 0], [1600, 700], 1.0).with_work_px([0, 0], [1600, 660])]);
        let column = Column::new(vec![Group::new(vec![1], 0)]).with_steps(1);
        let mut palette = Floating::new(102, column, Rect::from_min_size(Pos2::new(40.0, 40.0), Vec2::new(192.0, 240.0)));
        let mut saved = Placement::new([40.0, 240.0], 1.0);
        saved.position_px = Some(saved_at);
        saved.monitor = Some(key);
        palette.native = Some(saved);
        let mut dock = NativeDock::unopened(Os::Windows, system, palette, true, 5);
        dock.windows.root_env(RootEnv::new().scale(Scale::new(zoom)));
        let mut moves = Vec::new();
        for _ in 0..4 {
            let (actions, _) = dock.frame(vec![]);
            moves.extend(actions.into_iter().filter(|action| matches!(action, Action::SetNative { .. })));
            let at = dock.builder.as_ref().and_then(|builder| Some(Rect::from_min_size(builder.position?, builder.inner_size?)));
            dock.windows.child_info(info(true, at.unwrap_or(Rect::NOTHING)));
        }
        let recorded = dock.workspace.layout().floating[0].native.as_ref().and_then(|native| native.position_px);
        assert_eq!(recorded, Some(saved_at), "zoom {zoom}: the saved place is kept: {moves:?}");
    }
}

/// A native stepped palette saved on one monitor, near its foot, stays on that monitor's work area when most of its
/// content's height would hang onto the monitor below.
#[trial]
fn a_native_stepped_palette_stays_on_its_saved_monitor() {
    let system = Arc::new(FakeSystem::new());
    let (upper, lower) = (MonitorKey::new("Upper", [1600, 700]), MonitorKey::new("Lower", [1600, 700]));
    system.set_monitors(vec![
        Monitor::new(upper.clone(), [0, 0], [1600, 700], 1.0).with_work_px([0, 0], [1600, 660]),
        Monitor::new(lower, [0, 700], [1600, 700], 1.0).with_work_px([0, 700], [1600, 660]),
    ]);
    let column = Column::new(vec![Group::new(vec![1], 0)]).with_steps(1);
    let mut palette = Floating::new(102, column, Rect::from_min_size(Pos2::new(40.0, 40.0), Vec2::new(192.0, 240.0)));
    let mut saved = Placement::new([40.0, 240.0], 1.0);
    saved.position_px = Some([100, 600]);
    saved.monitor = Some(upper);
    palette.native = Some(saved);
    let mut dock = NativeDock::unopened(Os::Windows, system, palette, true, 15);
    let at = opened_palette(&mut dock);
    let work = Rect::from_min_size(Pos2::ZERO, Vec2::new(1600.0, 660.0));
    assert!(work.contains_rect(at), "the window is inside its saved monitor's work area: {at:?}");
}

/// A native stepped palette saved near the right edge of its monitor, which wraps to more steps to fit that monitor's
/// work area, opens inside that work area at their width, even when more of its title bar at that width would be on a
/// shorter monitor to the right.
#[trial]
fn a_native_stepped_palette_that_wraps_stays_on_its_saved_monitor() {
    let system = Arc::new(FakeSystem::new());
    let (left, right) = (MonitorKey::new("Left", [1600, 700]), MonitorKey::new("Right", [1600, 440]));
    system.set_monitors(vec![
        Monitor::new(left.clone(), [0, 0], [1600, 700], 1.0).with_work_px([0, 0], [1600, 660]),
        Monitor::new(right, [1600, 0], [1600, 440], 1.0).with_work_px([1600, 0], [1600, 400]),
    ]);
    let column = Column::new(vec![Group::new(vec![1], 0)]).with_steps(1);
    let mut palette = Floating::new(102, column, Rect::from_min_size(Pos2::new(40.0, 40.0), Vec2::new(192.0, 240.0)));
    let mut saved = Placement::new([40.0, 240.0], 1.0);
    saved.position_px = Some([1560, 40]);
    saved.monitor = Some(left);
    palette.native = Some(saved);
    // 64 rows at one step are taller than the left monitor's 660 points of work area and fit it at four steps, whose
    // title bar shows 40 pixels on the left monitor and 96 on the right one.
    let mut dock = NativeDock::unopened(Os::Windows, system, palette, true, 64);
    let at = opened_palette(&mut dock);
    assert_eq!(palette_steps(&dock), Some(4), "the column wraps to fit the left monitor's work area");
    let work = Rect::from_min_size(Pos2::ZERO, Vec2::new(1600.0, 660.0));
    assert!(work.contains_rect(at), "the window is inside its saved monitor's work area: {at:?}");
}

/// A native stepped palette that wraps to more steps keeps its saved place where it fits the work area at their size,
/// though it would not fit there at one step.
#[trial]
fn a_native_stepped_palette_that_wraps_keeps_its_saved_place_where_it_fits() {
    let system = Arc::new(FakeSystem::new());
    let key = MonitorKey::new("Display", [1600, 700]);
    system.set_monitors(vec![Monitor::new(key.clone(), [0, 0], [1600, 700], 1.0).with_work_px([0, 0], [1600, 660])]);
    let column = Column::new(vec![Group::new(vec![1], 0)]).with_steps(1);
    let mut palette = Floating::new(102, column, Rect::from_min_size(Pos2::new(40.0, 40.0), Vec2::new(192.0, 240.0)));
    let mut saved = Placement::new([40.0, 240.0], 1.0);
    saved.position_px = Some([100, 40]);
    saved.monitor = Some(key);
    palette.native = Some(saved);
    let mut dock = NativeDock::unopened(Os::Windows, system, palette, true, 64);
    let at = opened_palette(&mut dock);
    assert_eq!(palette_steps(&dock), Some(4), "the column wraps to fit the work area");
    assert!(at.height() < 620.0, "the window fits the work area below its saved place: {at:?}");
    assert_eq!(at.min, Pos2::new(100.0, 40.0), "the window keeps its saved place: {at:?}");
}

/// A native stepped palette that wraps to more steps, saved below its monitor at another scale, opens inside that
/// monitor's work area in the points of the monitor's current scale.
#[trial]
fn a_native_stepped_palette_that_wraps_opens_on_screen_after_a_scale_change() {
    let system = Arc::new(FakeSystem::new());
    let key = MonitorKey::new("Display", [3840, 2160]);
    system.set_monitors(vec![Monitor::new(key.clone(), [0, 0], [3840, 2160], 2.0).with_work_px([0, 0], [3840, 2080])]);
    let column = Column::new(vec![Group::new(vec![1], 0)]).with_steps(1);
    let mut palette = Floating::new(102, column, Rect::from_min_size(Pos2::new(40.0, 40.0), Vec2::new(192.0, 240.0)));
    let mut saved = Placement::new([40.0, 240.0], 1.0);
    saved.position_px = Some([3000, 3000]);
    saved.monitor = Some(key);
    palette.native = Some(saved);
    let mut dock = NativeDock::unopened(Os::Windows, system, palette, true, 128);
    let (opening, _) = dock.frame(vec![]);
    let recorded = opening.iter().find_map(|action| match action {
        Action::SetNative { placement: Some(placement), .. } => Some((placement.position_px, placement.scale)),
        _ => None,
    });
    let at = opened_palette_at(&mut dock, 2.0);
    assert!(palette_steps(&dock).is_some_and(|steps| steps > 1), "the column wraps to fit the work area");
    let work = Rect::from_min_size(Pos2::ZERO, Vec2::new(1920.0, 1040.0));
    assert!(work.contains_rect(at), "the window is inside the work area in the monitor's points: {at:?}");
    let pixels = [(at.min.x * 2.0).round() as i32, (at.min.y * 2.0).round() as i32];
    assert_eq!(recorded, Some((Some(pixels), 2.0)), "the opening pass records its place in the monitor's pixels: {opening:?}");
}

/// A native stepped palette with no saved place opens where its group sits in the main window, on the monitor there,
/// when the main window spans two monitors.
#[trial]
fn a_native_stepped_palette_opens_on_the_monitor_under_its_group() {
    let system = Arc::new(FakeSystem::new());
    system.set_monitors(vec![
        Monitor::new(MonitorKey::new("Upper", [1600, 700]), [0, 0], [1600, 700], 1.0).with_work_px([0, 0], [1600, 660]),
        Monitor::new(MonitorKey::new("Lower", [1600, 700]), [0, 700], [1600, 700], 1.0).with_work_px([0, 700], [1600, 660]),
    ]);
    let column = Column::new(vec![Group::new(vec![1], 0)]).with_steps(1);
    let palette = Floating::new(102, column, Rect::from_min_size(Pos2::new(40.0, 650.0), Vec2::new(192.0, 240.0)));
    let mut dock = NativeDock::unopened(Os::Windows, system, palette, true, 15);
    // Most of the main window is on the upper monitor; the group's place in it is on the lower one.
    dock.windows.root_info(info(true, Rect::from_min_max(Pos2::new(100.0, 100.0), Pos2::new(900.0, 900.0))));
    let at = opened_palette(&mut dock);
    let lower = Rect::from_min_size(Pos2::new(0.0, 700.0), Vec2::new(1600.0, 660.0));
    assert!(lower.contains_rect(at), "the window is inside the lower monitor's work area: {at:?}");
    assert_eq!(at.min, Pos2::new(140.0, 750.0), "the window opens where its group sits: {at:?}");
}

/// A native stepped palette with no saved place, whose group sits on a short upper monitor, wraps once, to fit that
/// monitor's work area, even when most of its content at one step overlaps the taller monitor below.
#[trial]
fn a_native_stepped_palette_wraps_once_on_the_monitor_its_group_sits_on() {
    let system = Arc::new(FakeSystem::new());
    system.set_monitors(vec![
        Monitor::new(MonitorKey::new("Upper", [1600, 700]), [0, 0], [1600, 700], 1.0).with_work_px([0, 0], [1600, 660]),
        Monitor::new(MonitorKey::new("Lower", [1600, 1400]), [0, 700], [1600, 1400], 1.0).with_work_px([0, 700], [1600, 1360]),
    ]);
    let column = Column::new(vec![Group::new(vec![1], 0)]).with_steps(1);
    let palette = Floating::new(102, column, Rect::from_min_size(Pos2::new(40.0, 40.0), Vec2::new(192.0, 240.0)));
    let mut dock = NativeDock::unopened(Os::Windows, system, palette, true, 64);
    let mut wraps = Vec::new();
    for _ in 0..8 {
        let (actions, _) = dock.frame(vec![]);
        wraps.extend(actions.iter().filter(|action| matches!(action, Action::SetColumnSteps { .. })).cloned());
        let at = dock.builder.as_ref().and_then(|builder| Some(Rect::from_min_size(builder.position?, builder.inner_size?)));
        dock.windows.child_info(info(true, at.unwrap_or(Rect::NOTHING)));
    }
    assert_eq!(wraps.len(), 1, "the column wraps once: {wraps:?}");
    assert_eq!(palette_steps(&dock), Some(4), "the column wraps to fit the upper monitor's work area");
    let at = opened_palette(&mut dock);
    let work = Rect::from_min_size(Pos2::ZERO, Vec2::new(1600.0, 660.0));
    assert!(work.contains_rect(at), "the window is inside the upper monitor's work area: {at:?}");
}

/// A native stepped palette that opens on a monitor of another scale than the main window's fits that monitor's work
/// area in its own points: at a scale of 2 the work area holds half as many.
#[trial]
fn a_native_stepped_palette_on_a_denser_monitor_fits_its_work_area_there() {
    let system = Arc::new(FakeSystem::new());
    system.set_monitors(vec![
        Monitor::new(MonitorKey::new("Main", [1600, 700]), [0, 0], [1600, 700], 1.0).with_work_px([0, 0], [1600, 660]),
        Monitor::new(MonitorKey::new("Dense", [3200, 1400]), [1600, 0], [3200, 1400], 2.0).with_work_px([1600, 0], [3200, 1320]),
    ]);
    let column = Column::new(vec![Group::new(vec![1], 0)]).with_steps(1);
    // Where the group sits, right of the main window, is on the dense monitor. 30 rows at one step are taller than
    // its 660 points of work area and shorter than its 1320 pixels.
    let palette = Floating::new(102, column, Rect::from_min_size(Pos2::new(1540.0, 40.0), Vec2::new(192.0, 240.0)));
    let mut dock = NativeDock::unopened(Os::Windows, system, palette, true, 30);
    opened_palette(&mut dock);
    assert_eq!(palette_steps(&dock), Some(2), "the column wraps to fit the dense monitor's work area");
}

/// A native stepped palette whose placement has no saved place but names a denser monitor opens where its group sits
/// in the main window, on the main window's monitor: the group's place is in the main window's points, at its scale.
#[trial]
fn a_native_stepped_palette_with_no_saved_place_opens_at_the_main_windows_scale() {
    let system = Arc::new(FakeSystem::new());
    let dense = MonitorKey::new("Dense", [3200, 2800]);
    system.set_monitors(vec![
        Monitor::new(MonitorKey::new("Main", [1600, 700]), [0, 0], [1600, 700], 1.0).with_work_px([0, 0], [1600, 660]),
        Monitor::new(dense.clone(), [1600, 0], [3200, 2800], 2.0).with_work_px([1600, 0], [3200, 2720]),
    ]);
    let column = Column::new(vec![Group::new(vec![1], 0)]).with_steps(1);
    // The group sits at x 1000 on the main monitor; at the dense monitor's scale that would be past its right edge.
    // 30 rows at one step are taller than the main monitor's 660 points of work area and shorter than the dense one's.
    let mut palette = Floating::new(102, column, Rect::from_min_size(Pos2::new(900.0, 40.0), Vec2::new(192.0, 240.0)));
    let mut saved = Placement::new([192.0, 240.0], 2.0);
    saved.monitor = Some(dense);
    palette.native = Some(saved);
    let mut dock = NativeDock::unopened(Os::Windows, system, palette, true, 30);
    let at = opened_palette(&mut dock);
    assert_eq!(palette_steps(&dock), Some(2), "the column wraps to fit the main monitor's work area");
    let work = Rect::from_min_size(Pos2::ZERO, Vec2::new(1600.0, 660.0));
    assert!(work.contains_rect(at), "the window is inside the main monitor's work area: {at:?}");
}

/// On macOS a window's points are desktop points shared by every monitor, so a native stepped palette with no saved
/// place, whose group sits on a denser monitor beside the main window's, opens on that monitor and fits its work area.
#[trial]
fn a_native_stepped_palette_with_no_saved_place_opens_on_a_denser_monitor_on_macos() {
    let system = Arc::new(FakeSystem::new());
    let main = MonitorKey::new("Main", [1600, 700]);
    system.set_monitors(vec![
        Monitor::new(main.clone(), [0, 0], [1600, 700], 1.0).with_work_px([0, 0], [1600, 660]),
        Monitor::new(MonitorKey::new("Dense", [3200, 2800]), [3200, 0], [3200, 2800], 2.0).with_work_px([3200, 0], [3200, 2720]),
    ]);
    let column = Column::new(vec![Group::new(vec![1], 0)]).with_steps(1);
    // The group sits at x 1700, on the dense monitor, which starts at 1600 points and 3200 of its own pixels. 30 rows
    // at one step are taller than the main monitor's 660 points of work area and shorter than the dense one's 1360.
    let mut palette = Floating::new(102, column, Rect::from_min_size(Pos2::new(1600.0, 40.0), Vec2::new(192.0, 240.0)));
    let mut saved = Placement::new([192.0, 240.0], 1.0);
    saved.monitor = Some(main);
    palette.native = Some(saved);
    let mut dock = NativeDock::unopened(Os::Mac, system, palette, true, 30);
    opened_palette(&mut dock);
    assert_eq!(palette_steps(&dock), Some(1), "the column fits the dense monitor's work area at one step");
}

/// On macOS a native stepped palette with no saved place whose top-left corner is on no monitor is on the monitor that
/// shows most of it at that monitor's own scale: here the denser one, whose work area it fits at one step.
#[trial]
fn a_native_stepped_palette_off_every_monitor_corner_is_measured_at_each_monitors_scale_on_macos() {
    let system = Arc::new(FakeSystem::new());
    let dense = MonitorKey::new("Dense", [3200, 2800]);
    system.set_monitors(vec![
        Monitor::new(MonitorKey::new("Main", [1600, 700]), [0, 0], [1600, 700], 1.0).with_work_px([0, 0], [1600, 660]),
        Monitor::new(dense.clone(), [3200, 0], [3200, 2800], 2.0).with_work_px([3200, 0], [3200, 2720]),
    ]);
    let column = Column::new(vec![Group::new(vec![1], 0)]).with_steps(1);
    // The main window's inside starts at 100, 100, so the group sits at 1580, -10 on the desktop, and its 40-point
    // column ends at 1620. That top-left corner is above both monitors. At one scale for the whole rect only the main
    // monitor shows any of it; at the dense monitor's own scale the column spans 3160 to 3240 pixels and covers more
    // of the dense monitor.
    let mut palette = Floating::new(102, column, Rect::from_min_max(Pos2::new(1480.0, -110.0), Pos2::new(1672.0, 890.0)));
    let mut saved = Placement::new([192.0, 1000.0], 1.0);
    saved.monitor = Some(dense);
    palette.native = Some(saved);
    let mut dock = NativeDock::unopened(Os::Mac, system, palette, true, 30);
    opened_palette(&mut dock);
    assert_eq!(palette_steps(&dock), Some(1), "the column fits the dense monitor's work area at one step");
}

/// On macOS a native stepped palette with no saved place that wraps to fit the monitor it opened on stays on that
/// monitor, even when its wider wrapped column shows more of another one.
#[trial]
fn a_native_stepped_palette_that_wraps_stays_on_the_monitor_it_opened_on_on_macos() {
    let system = Arc::new(FakeSystem::new());
    let dense = MonitorKey::new("Dense", [3200, 1000]);
    system.set_monitors(vec![
        Monitor::new(MonitorKey::new("Main", [1600, 700]), [0, 0], [1600, 700], 1.0).with_work_px([0, 0], [1600, 660]),
        Monitor::new(dense.clone(), [3200, 0], [3200, 1000], 2.0).with_work_px([3200, 0], [3200, 900]),
    ]);
    let column = Column::new(vec![Group::new(vec![1], 0)]).with_steps(1);
    // The group sits at 1580, -10 on the desktop. Its one-step column shows most of the main monitor, and wraps to fit
    // the main monitor's 660 points of work area; the wrapped column is wider and shows more of the dense monitor,
    // whose 450 points of work area are shorter than it.
    let mut palette = Floating::new(102, column, Rect::from_min_max(Pos2::new(1480.0, -110.0), Pos2::new(1672.0, 890.0)));
    let mut saved = Placement::new([192.0, 1000.0], 1.0);
    saved.monitor = Some(dense);
    palette.native = Some(saved);
    let mut dock = NativeDock::unopened(Os::Mac, system, palette, true, 30);
    let at = opened_palette(&mut dock);
    let work = Rect::from_min_size(Pos2::ZERO, Vec2::new(1600.0, 660.0));
    assert!(work.contains_rect(at), "the window stays inside the main monitor's work area: {at:?}, {:?} steps", palette_steps(&dock));
}

/// On macOS a native stepped palette with no saved place that wrapped to fit the monitor it opened on, and whose
/// content then grows before its place is recorded, wraps again for that monitor and stays on it.
#[trial]
fn a_native_stepped_palette_that_wraps_again_stays_on_the_monitor_it_wrapped_for_on_macos() {
    let system = Arc::new(FakeSystem::new());
    let dense = MonitorKey::new("Dense", [3200, 1000]);
    system.set_monitors(vec![
        Monitor::new(MonitorKey::new("Main", [1600, 700]), [0, 0], [1600, 700], 1.0).with_work_px([0, 0], [1600, 660]),
        Monitor::new(dense.clone(), [3200, 0], [3200, 1000], 2.0).with_work_px([3200, 0], [3200, 900]),
    ]);
    let column = Column::new(vec![Group::new(vec![1], 0)]).with_steps(1);
    let mut palette = Floating::new(102, column, Rect::from_min_max(Pos2::new(1480.0, -110.0), Pos2::new(1672.0, 890.0)));
    let mut saved = Placement::new([192.0, 1000.0], 1.0);
    saved.monitor = Some(dense);
    palette.native = Some(saved);
    let mut dock = NativeDock::unopened(Os::Mac, system, palette, true, 30);
    // The first pass wraps the column for the main monitor; the content then grows, and the next pass wraps it again.
    dock.frame(vec![]);
    dock.cells = 60;
    let at = opened_palette(&mut dock);
    let work = Rect::from_min_size(Pos2::ZERO, Vec2::new(1600.0, 660.0));
    assert!(work.contains_rect(at), "the window stays inside the main monitor's work area: {at:?}, {:?} steps", palette_steps(&dock));
}

/// A native stepped palette with a grip title row, which draws no rule under the row, opens at its content and title
/// row's height without the rule, and keeps its one step on a work area that height exactly fills.
#[trial]
fn a_native_stepped_palette_with_a_grip_title_row_fits_a_work_area_without_the_rule() {
    let open = |grip: bool, work_height: u32| {
        let system = Arc::new(FakeSystem::new());
        let monitor = Monitor::new(MonitorKey::new("Display", [1600, 2000]), [0, 0], [1600, 2000], 1.0).with_work_px([0, 0], [1600, work_height]);
        system.set_monitors(vec![monitor]);
        let column = Column::new(vec![Group::new(vec![1], 0)]).with_steps(1);
        let palette = Floating::new(102, column, Rect::from_min_size(Pos2::new(40.0, 0.0), Vec2::new(192.0, 240.0)));
        let mut dock = NativeDock::unopened(Os::Windows, system, palette, true, 15);
        dock.grip = grip;
        let at = opened_palette(&mut dock);
        (at, palette_steps(&dock))
    };
    let (ruled, _) = open(false, 1960);
    let (grip, _) = open(true, 1960);
    assert!(grip.height() < ruled.height(), "the grip window leaves out the rule's height: {grip:?} and {ruled:?}");
    let (fitted, steps) = open(true, grip.height().round() as u32);
    assert_eq!(steps, Some(1), "a work area the grip window exactly fills keeps its one step: {fitted:?}");
}

/// Frames of `dock` until its palette's window settles, with the window where the app opened it and then sent it, as
/// the OS puts it: the window's rect.
fn opened_palette(dock: &mut NativeDock) -> Rect {
    opened_palette_at(dock, 1.0)
}

/// [`opened_palette`] on a display of `pixels_per_point`.
fn opened_palette_at(dock: &mut NativeDock, pixels_per_point: f32) -> Rect {
    let mut at = None;
    for _ in 0..8 {
        let (_, commands) = dock.frame(vec![]);
        // The window opens where the builder puts it; after that only the app's commands move it.
        if at.is_none()
            && let Some(builder) = dock.builder.as_ref()
            && let (Some(position), Some(size)) = (builder.position, builder.inner_size)
        {
            at = Some(Rect::from_min_size(position, size));
        }
        let at = at.insert(placed_by(&commands, at.unwrap_or(Rect::NOTHING)));
        dock.windows.child_info(scaled(true, *at, pixels_per_point));
    }
    at.unwrap_or(Rect::NOTHING)
}

fn placing(commands: &[ViewportCommand]) -> Vec<&ViewportCommand> {
    commands.iter().filter(|command| matches!(command, ViewportCommand::OuterPosition(_) | ViewportCommand::InnerSize(_))).collect()
}

/// The OS resizes a native palette live from its edge and then moves it, as AppKit does on macOS, while the dock model
/// records each place a pass after the OS reported it. The app sends the window none of those places back: each would
/// be a pass old, and the two writers would set the window to two places in turn for ever. At rest it stays where the
/// OS left it.
#[trial]
fn a_native_float_the_os_resizes_or_moves_gets_no_place_back() {
    let mut dock = NativeDock::on(Os::Mac, Arc::new(FakeSystem::new()));
    let mut sent = Vec::new();
    let mut at = FLOAT_AT;
    for step in 1..=4 {
        at = Rect::from_min_size(FLOAT_AT.min, FLOAT_AT.size() + Vec2::new(2.0, 8.0) * step as f32);
        dock.windows.child_info(info(true, at));
        sent.extend(dock.frame(vec![]).1);
    }
    for step in 1..=3 {
        at = at.translate(Vec2::new(-30.0, 12.0) * step as f32);
        dock.windows.child_info(info(true, at));
        sent.extend(dock.frame(vec![]).1);
    }
    for _ in 0..3 {
        sent.extend(dock.frame(vec![]).1);
    }
    assert!(placing(&sent).is_empty(), "the OS's places come back: {:?}", placing(&sent));
    let recorded = dock.workspace.layout().floating[0].native.clone().expect("the model records the window");
    assert_eq!(Vec2::from(recorded.normal.size), at.size(), "the model holds the OS's last size");
}

/// An app change of a native palette's place (an undo, a reloaded layout) moves and sizes its window, once, and the
/// window lands at that place: on Linux by one move and one size; on macOS, where AppKit keeps a resized window's
/// bottom-left corner, the move goes out again after the size.
#[trial]
fn an_app_change_of_a_native_floats_place_moves_its_window_once() {
    for os in [Os::Linux, Os::Mac] {
        let mut dock = NativeDock::on(os, Arc::new(FakeSystem::new()));
        let to = Rect::from_min_size(Pos2::new(1100.0, 200.0), Vec2::new(320.0, 260.0));
        let mut placement = Placement::new(to.size().into(), 1.0);
        placement.position_px = Some([to.min.x as i32, to.min.y as i32]);
        Arc::make_mut(&mut dock.workspace)
            .apply(Action::set_native(1, Some(placement)), false, |_| Permissions::ALL)
            .expect("the model takes the place");
        let (mut at, mut window) = (FLOAT_AT, AppKitWindow::new(FLOAT_AT, None));
        let mut sent = Vec::new();
        for _ in 0..3 {
            let commands = dock.frame(vec![]).1;
            window.run(&commands);
            at = if os == Os::Mac { window.rect } else { placed_by(&commands, at) };
            dock.windows.child_info(info(true, at));
            sent.push(placing(&commands).into_iter().cloned().collect::<Vec<_>>());
        }
        let expected = match os {
            Os::Mac => vec![ViewportCommand::OuterPosition(to.min), ViewportCommand::InnerSize(to.size()), ViewportCommand::OuterPosition(to.min)],
            _ => vec![ViewportCommand::OuterPosition(to.min), ViewportCommand::InnerSize(to.size())],
        };
        assert_eq!(sent.concat(), expected, "{os:?}: one move and one size");
        assert_eq!(sent.iter().filter(|frame| !frame.is_empty()).count(), 1, "{os:?}: in one frame");
        assert_eq!(at, to, "{os:?}: the window lands at the place");
    }
}

#[trial]
fn an_app_placement_before_the_first_native_geometry_report_reaches_the_window() {
    let mut dock = NativeDock::unopened(Os::Linux, Arc::new(FakeSystem::new()), float(), false, 0);
    dock.frame(vec![]);
    assert!(dock.palette.is_some(), "the viewport is registered");
    assert!(dock.workspace.layout().floating[0].native.is_none(), "the window has not reported geometry");
    let target = Rect::from_min_size(Pos2::new(1100.0, 230.0), Vec2::new(340.0, 270.0));
    let mut placement = Placement::new(target.size().into(), 1.0);
    placement.position_px = Some([target.min.x as i32, target.min.y as i32]);
    Arc::make_mut(&mut dock.workspace).apply(Action::set_native(1, Some(placement)), false, |_| Permissions::ALL).expect("set the placement");
    dock.windows.child_info(info(true, FLOAT_AT));
    dock.windows.child_listed(Some(ViewportInfo::default()));
    let (_, commands) = dock.frame(vec![]);
    assert_eq!(placed_by(&commands, FLOAT_AT), target, "the window takes the placement set before its first report");
    let place = dock.workspace.layout().floating[0].native.as_ref().expect("the workspace retains the placement");
    assert_eq!(place.position(), Some(target.min.into()));
    assert_eq!(Vec2::from(place.normal.size), target.size());
}

/// The OS moves a native palette and changes its height, and in the frame that reports it the app gives the palette a
/// width of its own before the dock draws, keeping the rest of the place `native::native_place` reads. Only the
/// palette's own pass sees the move: the root input still lists the old place, as eframe's listing of a child window
/// can. The window stays where the OS put it at the OS's height, and the model records that place with the app's width.
#[trial]
fn an_app_width_in_the_frame_of_an_os_move_keeps_the_reported_place_and_height() {
    let mut dock = NativeDock::on(Os::Linux, Arc::new(FakeSystem::new()));
    let moved = Rect::from_min_size(Pos2::new(1150.0, 260.0), FLOAT_AT.size() + Vec2::new(0.0, 40.0));
    dock.windows.child_info(info(true, moved));
    dock.windows.child_listed(Some(info(true, FLOAT_AT)));
    dock.widen = Some(500.0);
    let (mut at, mut sent) = (moved, Vec::new());
    for frame in 0..3 {
        if frame == 1 {
            dock.windows.child_listed(None);
        }
        let commands = dock.frame(vec![]).1;
        at = placed_by(&commands, at);
        dock.windows.child_info(info(true, at));
        sent.extend(commands);
    }
    assert_eq!(outer_positions(&sent), Vec::<Pos2>::new(), "the window stays where the OS put it");
    assert_eq!(at, Rect::from_min_size(moved.min, Vec2::new(500.0, moved.height())), "at the app's width and the OS's height");
    let recorded = dock.workspace.layout().floating[0].native.clone().expect("the model records the window");
    assert_eq!(recorded.position(), Some(moved.min.into()), "the model records the place the OS put the window at");
    assert_eq!(recorded.normal.size, [500.0, moved.height()], "with the app's width and the OS's height");
}

/// When the app widens a native palette past its limit and the OS changes its height, the window and the model use
/// the maximum width and the height from the OS.
#[trial]
fn an_app_width_above_a_native_palettes_limit_is_clamped_in_the_model() {
    let mut dock = NativeDock::on(Os::Linux, Arc::new(FakeSystem::new()));
    dock.specs = Tracked::new(Specs { rights: Permissions::ALL, least: false, most: true, stepped: false, sized: false, fits: false });
    let resized = Rect::from_min_size(FLOAT_AT.min, FLOAT_AT.size() + Vec2::new(0.0, 40.0));
    dock.windows.child_info(info(true, resized));
    dock.windows.child_listed(Some(info(true, FLOAT_AT)));
    dock.widen = Some(PALETTE_MOST.x + 100.0);
    let commands = dock.frame(vec![]).1;
    let expected = Vec2::new(PALETTE_MOST.x, resized.height());
    assert_eq!(placed_by(&commands, resized).size(), expected, "the window gets the clamped width and the OS height");
    let recorded = dock.workspace.layout().floating[0].native.as_ref().expect("the model records the window");
    assert_eq!(recorded.normal.size, [expected.x, expected.y], "the model records the clamped width and the OS height");
}

/// The OS moves a native palette and resizes it to the width the app gives it in the same frame, at a new height.
/// The dock resolves the edit against the geometry the child reports and keeps its new height.
#[trial]
fn an_app_width_that_matches_the_os_width_keeps_the_os_height() {
    let mut dock = NativeDock::on(Os::Linux, Arc::new(FakeSystem::new()));
    let moved = Rect::from_min_size(Pos2::new(1150.0, 260.0), FLOAT_AT.size() + Vec2::new(100.0, 40.0));
    dock.windows.child_info(info(true, moved));
    dock.windows.child_listed(Some(info(true, FLOAT_AT)));
    dock.widen = Some(moved.width());
    let commands = dock.frame(vec![]).1;
    assert_eq!(placed_by(&commands, moved), moved, "the window keeps the OS's place and height");
    let recorded = dock.workspace.layout().floating[0].native.as_ref().expect("the model records the window");
    assert_eq!((recorded.position(), recorded.normal.size), (Some(moved.min.into()), moved.size().into()), "and so does the model");
}

/// The OS moves a native palette of a dock whose workspace is given, and the host reads `native::native_place` after
/// the dock drew and before it applies the dock's actions. It reads the place the OS moved the window to.
#[trial]
fn an_app_reads_the_native_place_before_applying_the_docks_report() {
    let dock = NativeDock::on(Os::Linux, Arc::new(FakeSystem::new()));
    let viewport = dock.palette.expect("the dock opened the palette");
    let window = &dock.workspace.layout().floating[0];
    let moved = FLOAT_AT.translate(Vec2::new(150.0, 110.0));
    dock.windows.child_info(info(true, moved));
    dock.windows.child_listed(Some(info(true, FLOAT_AT)));
    dock.windows.frame(vec![], vec![], |ui| {
        let out = DockArea::new("Native dock", Bind::given(Arc::clone(&dock.workspace)), &dock.specs, &mut Palettes, DockConfig::default()).show(ui);
        assert_eq!(window.native.as_ref().and_then(Placement::position), Some(FLOAT_AT.min.into()), "the host has yet to apply the report");
        let reports_move = out
            .actions
            .iter()
            .any(|action| matches!(action, Action::SetNative { placement: Some(place), .. } if place.position() == Some(moved.min.into())));
        assert!(reports_move, "the dock reports the new position");
        let place = native::native_place(ui.ctx(), window, viewport).expect("the dock showed the palette");
        assert_eq!(place.position(), Some(moved.min.into()), "the host reads the new position before applying the report");
    });
    dock.windows.child_listed(None);
    for _ in 0..2 {
        let out = dock.windows.frame(vec![], vec![], |ui| {
            let ctx = ui.ctx().clone();
            let read = || native::native_place(&ctx, window, viewport).expect("the dock showed the palette");
            assert_eq!(read().position(), Some(moved.min.into()), "the report remains readable in the next frame");
            DockArea::new("Native dock", Bind::given(Arc::clone(&dock.workspace)), &dock.specs, &mut Palettes, DockConfig::default()).show(ui);
            assert_eq!(read().position(), Some(moved.min.into()), "drawing still reads the OS position");
        });
        assert!(
            !out.commands.iter().any(|(id, cmd)| *id == viewport && matches!(cmd, ViewportCommand::OuterPosition(_))),
            "an unapplied report cannot send the palette back"
        );
    }
}

/// The app puts a native palette back at the place it had before the OS last moved it, as an undo does, in the frame in
/// which the OS also resizes it. The window and the model take the app's position and the OS's height.
#[trial]
fn an_app_restore_to_the_previous_native_place_keeps_the_restored_position() {
    let mut dock = NativeDock::on(Os::Linux, Arc::new(FakeSystem::new()));
    let before = dock.workspace.layout().floating[0].native.clone().expect("the model records the window");
    let moved = FLOAT_AT.translate(Vec2::new(150.0, 110.0));
    dock.windows.child_info(info(true, moved));
    dock.frame(vec![]);
    let resized = Rect::from_min_size(moved.min, moved.size() + Vec2::new(0.0, 40.0));
    dock.windows.child_info(info(true, resized));
    dock.windows.child_listed(Some(info(true, moved)));
    Arc::make_mut(&mut dock.workspace).apply(Action::set_native(1, Some(before)), false, |_| Permissions::ALL).expect("the model takes the place");
    let commands = dock.frame(vec![]).1;
    let restored = Rect::from_min_size(FLOAT_AT.min, resized.size());
    assert_eq!(placed_by(&commands, resized), restored, "the restored position and the OS's height reach the window");
    let recorded = dock.workspace.layout().floating[0].native.as_ref().expect("the model records the window");
    assert_eq!((recorded.position(), recorded.normal.size), (Some(restored.min.into()), restored.size().into()), "and so does the model");
}

/// An app change of a native palette's place sends its window there, and the OS goes on reporting the window at its
/// old place for a while. A width the app gives the palette meanwhile keeps the place the dock sent the window to, and
/// the window is never sent back to the old one.
#[trial]
fn an_app_width_before_a_sent_move_lands_keeps_the_place_it_was_sent_to() {
    let mut dock = NativeDock::on(Os::Linux, Arc::new(FakeSystem::new()));
    let to = Rect::from_min_size(Pos2::new(1100.0, 200.0), Vec2::new(320.0, 260.0));
    let mut placement = Placement::new(to.size().into(), 1.0);
    placement.position_px = Some([to.min.x as i32, to.min.y as i32]);
    Arc::make_mut(&mut dock.workspace).apply(Action::set_native(1, Some(placement)), false, |_| Permissions::ALL).expect("the model takes the place");
    let sent = dock.frame(vec![]).1;
    assert_eq!(outer_positions(&sent), vec![to.min], "the dock sends the window to the place");
    // The move has not landed: the window and the root input still report the old place.
    dock.windows.child_info(info(true, FLOAT_AT));
    dock.windows.child_listed(Some(info(true, FLOAT_AT)));
    dock.widen = Some(500.0);
    let sent = dock.frame(vec![]).1;
    assert_eq!(outer_positions(&sent), Vec::<Pos2>::new(), "the window is not sent back to the place the OS still reports");
    let recorded = dock.workspace.layout().floating[0].native.clone().expect("the model records the window");
    assert_eq!(recorded.position(), Some(to.min.into()), "the model keeps the place the window was sent to");
    assert_eq!(recorded.normal.size, [500.0, to.height()], "with the app's width");
    // The move and the size land.
    let landed = Rect::from_min_size(to.min, Vec2::new(500.0, to.height()));
    dock.windows.child_listed(None);
    dock.windows.child_info(info(true, landed));
    let sent = dock.frame(vec![]).1;
    assert!(placing(&sent).is_empty(), "the window is at its place: {sent:?}");
    let recorded = dock.workspace.layout().floating[0].native.clone().expect("the model records the window");
    assert_eq!((recorded.position(), recorded.normal.size), (Some(to.min.into()), [500.0, to.height()]), "the model keeps that place");
}

/// A native palette whose every group is minimized shows its title row and tab strip, and the app gives it a width of
/// its own before the dock draws, keeping the rest of the place `native::native_place` reads. That place has the
/// expanded height, not the strip's, so restored, the window comes back at that height and the app's width.
#[trial]
fn an_app_width_for_a_minimized_native_palette_keeps_its_expanded_height() {
    let mut dock = NativeDock::on(Os::Windows, Arc::new(FakeSystem::new()));
    let expanded = FLOAT_AT.size();
    let mut at = FLOAT_AT;
    // The OS follows the window commands of each frame, within the size limits in force, and reports where the window is.
    let follow = |dock: &mut NativeDock, at: &mut Rect| {
        for _ in 0..3 {
            let mut max = dock.builder.as_ref().and_then(|builder| builder.max_inner_size);
            for command in dock.frame(vec![]).1 {
                match command {
                    ViewportCommand::MaxInnerSize(limit) => max = Some(limit),
                    ViewportCommand::InnerSize(size) => *at = Rect::from_min_size(at.min, max.map_or(size, |max| size.min(max))),
                    ViewportCommand::OuterPosition(to) => *at = Rect::from_min_size(to, at.size()),
                    _ => {}
                }
            }
            dock.windows.child_info(info(true, *at));
        }
    };
    Arc::make_mut(&mut dock.workspace).apply(Action::set_minimized(1, true), false, |_| Permissions::ALL).expect("the group minimizes");
    follow(&mut dock, &mut at);
    assert!(at.height() < expanded.y / 4.0, "the window shrinks to its title row and strip: {at:?}");
    let width = expanded.x + 60.0;
    dock.widen = Some(width);
    follow(&mut dock, &mut at);
    let recorded = dock.workspace.layout().floating[0].native.clone().expect("the model records the window");
    assert_eq!(recorded.normal.size, [width, expanded.y], "the model takes the app's width and keeps the expanded height");
    Arc::make_mut(&mut dock.workspace).apply(Action::set_minimized(1, false), false, |_| Permissions::ALL).expect("the group restores");
    follow(&mut dock, &mut at);
    assert_eq!(at, Rect::from_min_size(FLOAT_AT.min, Vec2::new(width, expanded.y)), "restored, the window takes its height back");
}

/// The app gives a native palette whose every group is minimized an expanded height of its own, lower than its title
/// row and tab strip. The window keeps showing the strip at its height, and the model keeps the app's height.
#[trial]
fn an_app_height_for_a_minimized_native_palette_keeps_the_expanded_height_it_gives() {
    let mut dock = NativeDock::on(Os::Windows, Arc::new(FakeSystem::new()));
    Arc::make_mut(&mut dock.workspace).apply(Action::set_minimized(1, true), false, |_| Permissions::ALL).expect("the group minimizes");
    let strip = placed_by(&dock.frame(vec![]).1, FLOAT_AT);
    assert!(strip.height() < FLOAT_AT.height(), "the window shrinks to its title row and strip: {strip:?}");
    dock.windows.child_info(info(true, strip));
    dock.frame(vec![]);
    let mut place = dock.workspace.layout().floating[0].native.clone().expect("the model records the window");
    let height = strip.height() / 2.0;
    place.normal.size[1] = height;
    Arc::make_mut(&mut dock.workspace).apply(Action::set_native(1, Some(place)), false, |_| Permissions::ALL).expect("the model takes the place");
    assert_eq!(placed_by(&dock.frame(vec![]).1, strip), strip, "the window keeps its strip");
    let recorded = dock.workspace.layout().floating[0].native.as_ref().expect("the model records the window");
    assert_eq!(recorded.normal.size[1], height, "the model keeps the height the app gives it");
}

/// The app moves a native palette whose every group is minimized across, in the frame in which the OS moves it down.
/// The window takes both moves at the size of its strip, and the model keeps the expanded height.
#[trial]
fn an_app_move_of_a_minimized_native_palette_keeps_the_os_move_on_the_other_axis() {
    let mut dock = NativeDock::on(Os::Windows, Arc::new(FakeSystem::new()));
    Arc::make_mut(&mut dock.workspace).apply(Action::set_minimized(1, true), false, |_| Permissions::ALL).expect("the group minimizes");
    let strip = placed_by(&dock.frame(vec![]).1, FLOAT_AT);
    assert!(strip.height() < FLOAT_AT.height(), "the window shrinks to its title row and strip: {strip:?}");
    dock.windows.child_info(info(true, strip));
    dock.frame(vec![]);
    let moved = strip.translate(Vec2::new(0.0, 100.0));
    let to = Pos2::new(strip.min.x + 80.0, moved.min.y);
    dock.windows.child_info(info(true, moved));
    dock.windows.child_listed(Some(info(true, strip)));
    let mut place = dock.workspace.layout().floating[0].native.clone().expect("the model records the window");
    place.normal.pos[0] = to.x;
    place.position_px = Some([to.x as i32, strip.min.y as i32]);
    Arc::make_mut(&mut dock.workspace).apply(Action::set_native(1, Some(place)), false, |_| Permissions::ALL).expect("the model takes the place");
    let commands = dock.frame(vec![]).1;
    dock.windows.child_listed(None);
    assert_eq!(placed_by(&commands, moved), Rect::from_min_size(to, strip.size()), "the window takes both moves at its strip size");
    let recorded = dock.workspace.layout().floating[0].native.as_ref().expect("the model records the window");
    assert_eq!(recorded.position(), Some(to.into()), "the model records both moves");
    assert_eq!(recorded.normal.size[1], FLOAT_AT.height(), "the model keeps the expanded height");
}

/// The app widens a native palette and marks it maximized or full screen in the same placement. The model keeps the
/// app's width and the window state the OS reports.
#[trial]
fn an_app_resize_keeps_the_os_window_state_in_the_native_placement() {
    for (maximized, fullscreen) in [(true, false), (false, true)] {
        let mut dock = NativeDock::on(Os::Linux, Arc::new(FakeSystem::new()));
        let mut place = dock.workspace.layout().floating[0].native.clone().expect("the model records the window");
        let width = place.normal.size[0] + 100.0;
        place.normal.size[0] = width;
        place.maximized = maximized;
        place.fullscreen = fullscreen;
        Arc::make_mut(&mut dock.workspace).apply(Action::set_native(1, Some(place)), false, |_| Permissions::ALL).expect("the model takes the place");
        let viewport = dock.palette.expect("the palette opened");
        let read = native::native_place(&dock.windows.ctx, &dock.workspace.layout().floating[0], viewport).expect("the edit is readable");
        assert_eq!((read.maximized, read.fullscreen), (false, false), "a read before drawing takes the OS's window state");
        assert_eq!(read.normal.size[0], width, "a read before drawing keeps the app's width");
        dock.frame(vec![]);
        let recorded = dock.workspace.layout().floating[0].native.as_ref().expect("the model records the window");
        assert_eq!((recorded.maximized, recorded.fullscreen), (false, false), "the model records the OS's normal window state");
        assert_eq!(recorded.normal.size[0], width, "the model keeps the app's width");
        let read = native::native_place(&dock.windows.ctx, &dock.workspace.layout().floating[0], viewport).expect("the placement is readable");
        assert_eq!((read.maximized, read.fullscreen, read.normal.size[0]), (false, false, width), "a read after drawing agrees");
    }
}

/// A read of an app width the dock has not drawn yet keeps a corner the host sent the window since the dock drew.
#[trial]
fn reading_an_undrawn_app_width_keeps_a_commanded_corner() {
    use craft_ui::runtime::windows::{WindowAction, WindowHost};

    let mut dock = NativeDock::on(Os::Windows, Arc::new(FakeSystem::new()));
    let viewport = dock.palette.expect("the palette opened");
    let mut place = dock.workspace.layout().floating[0].native.clone().expect("the model records the window");
    let width = place.normal.size[0] + 100.0;
    place.normal.size[0] = width;
    Arc::make_mut(&mut dock.workspace).apply(Action::set_native(1, Some(place)), false, |_| Permissions::ALL).expect("the model takes the width");
    let corner = FLOAT_AT.min + Vec2::new(60.0, 25.0);
    let mut read = None;
    dock.windows.frame(vec![], vec![], |ui| {
        assert!(WindowHost::of(ui.ctx()).act(viewport, WindowAction::SetOuterPosition(corner)));
        read = native::native_place(ui.ctx(), &dock.workspace.layout().floating[0], viewport);
    });
    let read = read.expect("the edit is readable");
    assert_eq!(read.position().map(Pos2::from), Some(corner), "the read keeps the commanded corner");
    assert_eq!(read.normal.size[0], width, "the read keeps the app's width");
}

/// The app moves a native palette that the OS holds minimized, and the OS restores it on a display of twice the scale.
/// The window lands on the pixel the app gave. On macOS, whose displays share their points, it lands on the point.
#[trial]
fn an_app_move_of_a_held_native_palette_lands_there_on_a_display_of_another_scale() {
    for (os, across) in [(Os::Linux, 540.0), (Os::Windows, 540.0), (Os::Mac, 1080.0)] {
        let mut dock = NativeDock::on(os, Arc::new(FakeSystem::new()));
        dock.windows.child_info(ViewportInfo { minimized: Some(true), ..info(false, FLOAT_AT) });
        dock.frame(vec![]);
        let mut place = dock.workspace.layout().floating[0].native.clone().expect("the model records the window");
        place.normal.pos[0] = 1080.0;
        place.position_px = Some([1080, FLOAT_AT.min.y as i32]);
        Arc::make_mut(&mut dock.workspace).apply(Action::set_native(1, Some(place)), false, |_| Permissions::ALL).expect("the model takes the place");
        for _ in 0..2 {
            let commands = dock.frame(vec![]).1;
            assert!(placing(&commands).is_empty(), "{os:?}: the held window receives no geometry: {commands:?}");
        }
        let restored = Rect::from_min_size(Pos2::new(1100.0, 200.0), FLOAT_AT.size());
        dock.windows.child_info(scaled(true, restored, 2.0));
        let commands = dock.frame(vec![]).1;
        let expected = Pos2::new(across, restored.min.y);
        assert_eq!(placed_by(&commands, restored), Rect::from_min_size(expected, restored.size()), "{os:?}: where the window goes");
        let recorded = dock.workspace.layout().floating[0].native.as_ref().expect("the model records the window");
        assert_eq!(recorded.position_px, Some([(across * 2.0) as i32, 400]), "{os:?}: the pixel the model records");
    }
}

/// The OS widens the strip of a collapsed native palette that keeps to the end edge, in the frame in which the app moves
/// the palette down. The strip moves down and stays where the OS put it across.
#[trial]
fn an_app_move_of_a_collapsed_native_palette_the_os_widens_leaves_its_strip_in_place_across() {
    for os in [Os::Mac, Os::Windows, Os::Linux] {
        let mut dock = NativeDock::on(os, Arc::new(FakeSystem::new()));
        Arc::make_mut(&mut dock.workspace).apply(Action::set_iconic(1, true), false, |_| Permissions::ALL).expect("the column collapses");
        let mut strip = FLOAT_AT;
        for _ in 0..4 {
            placed_frame(&mut dock, vec![], &mut strip);
        }
        assert_eq!(strip.right(), FLOAT_AT.right(), "{os:?}: the strip keeps to the end edge");
        let widened = Rect::from_min_max(strip.min - Vec2::new(60.0, 0.0), strip.max);
        dock.windows.child_info(info(true, widened));
        let mut place = dock.workspace.layout().floating[0].native.clone().expect("the model records the window");
        let down = strip.min.y + 40.0;
        place.normal.pos[1] = down;
        place.position_px = place.position_px.map(|[x, _]| [x, down as i32]);
        Arc::make_mut(&mut dock.workspace).apply(Action::set_native(1, Some(place)), false, |_| Permissions::ALL).expect("the model takes the place");
        let mut at = widened;
        for frame in 0..3 {
            placed_frame(&mut dock, vec![], &mut at);
            assert_eq!(at, Rect::from_min_size(Pos2::new(widened.min.x, down), widened.size()), "{os:?}: the strip after frame {frame}");
        }
    }
}

/// Native geometry edits wait for the OS to restore a held palette.
#[trial]
fn an_app_width_for_an_os_held_palette_is_sent_on_restore() {
    for (minimized, maximized, fullscreen) in [(true, false, false), (false, true, false), (false, false, true)] {
        let mut dock = NativeDock::on(Os::Linux, Arc::new(FakeSystem::new()));
        dock.windows.child_info(ViewportInfo {
            minimized: Some(minimized),
            maximized: Some(maximized),
            fullscreen: Some(fullscreen),
            ..info(false, FLOAT_AT)
        });
        dock.frame(vec![]);
        dock.windows.child_listed(Some(info(true, FLOAT_AT)));
        let width = FLOAT_AT.width() + 100.0;
        dock.widen = Some(width);
        for _ in 0..2 {
            let commands = dock.frame(vec![]).1;
            assert!(placing(&commands).is_empty(), "the held window receives no geometry: {commands:?}");
        }

        let restored = Rect::from_min_size(FLOAT_AT.min + Vec2::new(80.0, 45.0), FLOAT_AT.size() + Vec2::new(20.0, 40.0));
        dock.windows.child_info(info(true, restored));
        let (actions, commands) = dock.frame(vec![]);
        let expected = Rect::from_min_size(restored.min, Vec2::new(width, restored.height()));
        assert_eq!(placed_by(&commands, restored), expected, "the edit keeps the unedited restore geometry");
        let place = dock.workspace.layout().floating[0].native.as_ref().expect("the palette has a placement");
        assert_eq!((place.position(), place.normal.size), (Some(expected.min.into()), expected.size().into()));
        assert!(actions.iter().any(|action| matches!(action, Action::SetNative { .. })));
        dock.windows.child_info(info(true, expected));
        assert!(placing(&dock.frame(vec![]).1).is_empty(), "an acknowledged edit sends no further commands");
    }
}

/// The size and place an OS window takes from `commands`, starting at `at`.
fn placed_by(commands: &[ViewportCommand], at: Rect) -> Rect {
    commands.iter().fold(at, |at, command| match command {
        ViewportCommand::OuterPosition(to) => Rect::from_min_size(*to, at.size()),
        ViewportCommand::InnerSize(size) => Rect::from_min_size(at.min, *size),
        _ => at,
    })
}

/// A native palette collapsed to icons keeps its expanded size in the model while its OS window shows the strip of
/// icons. Moved across the main window, the strip stays where it was dropped and keeps to the edge nearer it. Expanded
/// again, the window takes its expanded size back and the OS lets it: the strip's size limits are lifted.
#[trial]
fn a_native_palette_collapsed_moved_and_expanded_comes_back_at_its_size() {
    let mut dock = NativeDock::on(Os::Mac, Arc::new(FakeSystem::new()));
    let expanded = FLOAT_AT.size();
    // AppKit follows the window commands of each frame, within the largest size the previous frames left in force,
    // and the window reports where it is.
    let follow = |dock: &mut NativeDock, at: &mut Rect, frames: usize| {
        let mut sent = Vec::new();
        for _ in 0..frames {
            let mut window = AppKitWindow::new(*at, dock.builder.as_ref().and_then(|builder| builder.max_inner_size));
            let commands = dock.frame(vec![]).1;
            window.run(&commands);
            *at = window.rect;
            dock.windows.child_info(info(true, *at));
            sent.extend(commands);
        }
        sent
    };
    let mut at = FLOAT_AT;
    Arc::make_mut(&mut dock.workspace).apply(Action::set_iconic(1, true), false, |_| Permissions::ALL).expect("the column collapses");
    follow(&mut dock, &mut at, 3);
    let strip = at;
    assert!(strip.width() < expanded.x, "the OS window shows the strip: {strip:?}");
    let recorded = |dock: &NativeDock| dock.workspace.layout().floating[0].native.clone().expect("the model records the window");
    assert_eq!(Vec2::from(recorded(&dock).normal.size), expanded, "collapsed, the model keeps the expanded size");

    // The OS moves the strip over the start half of the main window.
    let dropped = Rect::from_min_size(Pos2::new(MAIN_AT.min.x + 50.0, strip.min.y), strip.size());
    at = dropped;
    dock.windows.child_info(info(true, at));
    let sent = follow(&mut dock, &mut at, 4);
    assert!(placing(&sent).is_empty(), "the strip stays where it was dropped: {:?}", placing(&sent));
    assert_eq!(at, dropped);
    assert_eq!(dock.workspace.layout().floating[0].edge, Some(DockEdge::Start), "it keeps to the edge nearer the strip");
    assert_eq!(Vec2::from(recorded(&dock).normal.size), expanded, "moved, the model keeps the expanded size");

    Arc::make_mut(&mut dock.workspace).apply(Action::set_iconic(1, false), false, |_| Permissions::ALL).expect("the column expands");
    let sent = follow(&mut dock, &mut at, 3);
    assert!(sent.contains(&ViewportCommand::InnerSize(expanded)), "the window takes its expanded size back: {:?}", placing(&sent));
    assert_eq!(at.min, dropped.min, "it opens from the strip's place, against the start edge, at the strip's top");
    assert_eq!(at.size(), expanded, "the OS window grows although the strip's limits capped it when the size was sent");
    let max = dock.builder.as_ref().and_then(|builder| builder.max_inner_size);
    assert!(max.is_none_or(|max| max.x >= expanded.x && max.y >= expanded.y), "the OS lets it take that size: max {max:?}");
}

/// On macOS a native palette collapsed to icons is a window AppKit resizes, in its width only: it opens resizable with
/// its height fixed to the strip's, the app stands no grips of its own at its sides, and a width the OS gives it is the
/// column's iconic width while the model keeps the expanded size; the app sends no size back.
#[trial]
fn a_collapsed_native_palette_on_macos_is_resized_by_appkit_in_its_width_only() {
    let mut dock = NativeDock::on(Os::Mac, Arc::new(FakeSystem::new()));
    let mut at = FLOAT_AT;
    // AppKit follows the window commands of each frame, and the window reports where it is.
    let follow = |dock: &mut NativeDock, at: &mut Rect, events: Vec<Event>| {
        let mut window = AppKitWindow::new(*at, dock.builder.as_ref().and_then(|builder| builder.max_inner_size));
        let commands = dock.frame(events).1;
        window.run(&commands);
        *at = window.rect;
        dock.windows.child_info(info(true, *at));
        commands
    };
    Arc::make_mut(&mut dock.workspace).apply(Action::set_iconic(1, true), false, |_| Permissions::ALL).expect("the column collapses");
    for _ in 0..3 {
        follow(&mut dock, &mut at, vec![]);
    }
    let strip = at;
    let builder = dock.builder.clone().expect("the palette's window opened");
    assert_eq!(builder.resizable, Some(true), "the collapsed window is resizable");
    let (least, most) = (builder.min_inner_size.expect("a least size"), builder.max_inner_size.expect("a most size"));
    assert!(least.y == most.y && (least.y - strip.height()).abs() <= 0.5, "the height is fixed to the strip's: {least:?}..{most:?}, {strip:?}");
    assert!(least.x < most.x, "the width resizes: {least:?}..{most:?}");

    // A press and drag at the strip's start side, in its title row, clear of the double arrow at the row's end: no
    // app grip stands there, so nothing asks the OS for a resize.
    let side = Pos2::new(2.0, 4.0);
    let mut sent = Vec::new();
    for events in [vec![moved(side)], vec![press(side)], vec![moved(side + Vec2::new(0.0, 1.0))], vec![release(side)], vec![]] {
        sent.extend(follow(&mut dock, &mut at, events));
    }
    assert!(!sent.iter().any(|command| matches!(command, ViewportCommand::BeginResize(_))), "the app stands no grip: {sent:?}");

    // AppKit widens the window.
    let width = strip.width() + 60.0;
    at = Rect::from_min_size(at.min, Vec2::new(width, at.height()));
    dock.windows.child_info(info(true, at));
    let mut sent = Vec::new();
    for _ in 0..3 {
        sent.extend(follow(&mut dock, &mut at, vec![]));
    }
    let palette = &dock.workspace.layout().floating[0];
    assert!(palette.column.iconic_width.is_some_and(|kept| (kept - width).abs() <= 0.5), "the column keeps the width: {:?}", palette.column);
    let recorded = palette.native.clone().expect("the model records the window");
    assert_eq!(Vec2::from(recorded.normal.size), FLOAT_AT.size(), "the model keeps the expanded size");
    assert!(!sent.iter().any(|command| matches!(command, ViewportCommand::InnerSize(_))), "no size goes back: {sent:?}");
    assert_eq!(at.width(), width, "the window keeps the width the OS gave it");
}

/// A native palette whose every group is minimized shrinks to its title row and tab strip at its place and width.
/// The OS resizes its width and never its height: AppKit takes the height as fixed, and the app sends no size back
/// for the width the OS gave it. The model keeps the expanded height throughout, and restored, the window takes that
/// height back at the width it was given.
#[trial]
fn a_minimized_native_palette_keeps_its_width_resizable_and_comes_back_at_its_height() {
    for os in [Os::Mac, Os::Windows] {
        let mut dock = NativeDock::on(os, Arc::new(FakeSystem::new()));
        let expanded = FLOAT_AT.size();
        let mut at = FLOAT_AT;
        // The OS follows the window commands of each frame, within the limits in force, and the window reports where it is:
        // AppKit keeps a resized window's bottom-left corner, Windows its top-left corner.
        let follow = |dock: &mut NativeDock, at: &mut Rect, frames: usize| {
            let mut sent = Vec::new();
            for _ in 0..frames {
                let mut max = dock.builder.as_ref().and_then(|builder| builder.max_inner_size);
                let mut window = AppKitWindow::new(*at, max);
                let commands = dock.frame(vec![]).1;
                if os == Os::Mac {
                    window.run(&commands);
                    *at = window.rect;
                }
                for command in commands.iter().filter(|_| os != Os::Mac) {
                    match command {
                        ViewportCommand::MaxInnerSize(limit) => max = Some(*limit),
                        ViewportCommand::InnerSize(size) => *at = Rect::from_min_size(at.min, max.map_or(*size, |max| size.min(max))),
                        ViewportCommand::OuterPosition(to) => *at = Rect::from_min_size(*to, at.size()),
                        _ => {}
                    }
                }
                dock.windows.child_info(info(true, *at));
                sent.extend(commands);
            }
            sent
        };
        let recorded =
            |dock: &NativeDock| Vec2::from(dock.workspace.layout().floating[0].native.clone().expect("the model records the window").normal.size);
        Arc::make_mut(&mut dock.workspace).apply(Action::set_minimized(1, true), false, |_| Permissions::ALL).expect("the group minimizes");
        follow(&mut dock, &mut at, 3);
        let strips = at;
        assert!(strips.height() < expanded.y / 4.0, "{os:?}: the window shrinks to its title row and strip: {strips:?}");
        if let Err(fit) = fits_exactly(dock.palette_tree.as_ref().expect("the palette ran a pass"), strips.size(), Role::TAB_LIST) {
            panic!("{os:?}: the minimized window fits its title row and strip: {fit}");
        }
        assert_eq!((strips.min, strips.width()), (FLOAT_AT.min, expanded.x), "{os:?}: at its place and width");
        assert_eq!(recorded(&dock), expanded, "{os:?}: minimized, the model keeps the expanded size");
        let builder = dock.builder.clone().expect("the palette's window opened");
        let (least, most) = (builder.min_inner_size.expect("a least size"), builder.max_inner_size.expect("a most size"));
        assert!(least.y == most.y && (least.y - strips.height()).abs() <= 0.5, "{os:?}: the height is fixed: {least:?}..{most:?}, {strips:?}");
        assert!(least.x < most.x, "{os:?}: the width resizes: {least:?}..{most:?}");
        if os == Os::Mac {
            assert_eq!(builder.resizable, Some(true), "AppKit resizes the minimized window");
        }

        // The OS widens the window.
        let width = expanded.x + 60.0;
        at = Rect::from_min_size(at.min, Vec2::new(width, at.height()));
        dock.windows.child_info(info(true, at));
        let sent = follow(&mut dock, &mut at, 3);
        assert!(!sent.iter().any(|command| matches!(command, ViewportCommand::InnerSize(_))), "{os:?}: no size goes back: {sent:?}");
        assert_eq!(recorded(&dock), Vec2::new(width, expanded.y), "{os:?}: the model takes the width and keeps the expanded height");

        Arc::make_mut(&mut dock.workspace).apply(Action::set_minimized(1, false), false, |_| Permissions::ALL).expect("the group restores");
        follow(&mut dock, &mut at, 3);
        assert_eq!(at, Rect::from_min_size(FLOAT_AT.min, Vec2::new(width, expanded.y)), "{os:?}: restored, the window takes its height back");
    }
}

/// On a display at 125 % (Windows), a click on the double arrow of a native palette collapsed to icons expands its
/// column, and the OS window takes its expanded size.
#[trial]
fn a_click_on_the_double_arrow_of_a_collapsed_native_palette_expands_it() {
    const SCALE: f32 = 1.25;
    let mut dock = NativeDock::on(Os::Windows, Arc::new(FakeSystem::new()));
    dock.windows.root_info(scaled(true, MAIN_AT, SCALE));
    let mut at = FLOAT_AT;
    // The OS follows the window commands of each frame, and the window reports where it is.
    let frame = |dock: &mut NativeDock, at: &mut Rect, events: Vec<Event>| {
        let (actions, commands) = dock.frame(events);
        *at = placed_by(&commands, *at);
        dock.windows.child_info(scaled(true, *at, SCALE));
        actions
    };
    frame(&mut dock, &mut at, vec![]);
    Arc::make_mut(&mut dock.workspace).apply(Action::set_iconic(1, true), false, |_| Permissions::ALL).expect("the column collapses");
    for _ in 0..3 {
        frame(&mut dock, &mut at, vec![]);
    }
    assert!(dock.workspace.layout().floating[0].column.iconic, "the column is collapsed");
    assert!(at.width() < FLOAT_AT.width(), "the OS window shows the strip: {at:?}");

    // The double arrow is the title row's square at its end: a point just inside its outer corner.
    let arrow = Pos2::new(at.width() - 4.0, 4.0);
    let mut actions = Vec::new();
    for events in [vec![moved(arrow)], vec![press(arrow)], vec![release(arrow)], vec![], vec![]] {
        actions.extend(frame(&mut dock, &mut at, events));
    }
    assert!(!dock.workspace.layout().floating[0].column.iconic, "the click expands the column: {actions:?}");
    assert_eq!(at.size(), FLOAT_AT.size(), "the OS window takes its expanded size");
}

/// The display scale of a MacBook's built-in display.
const RETINA: f32 = 2.0;

/// A native palette on a Retina Mac whose window AppKit runs, after its first frames.
fn appkit_palette(system: &Arc<FakeSystem>) -> (NativeDock, AppKitWindow) {
    let mut dock = NativeDock::on(Os::Mac, Arc::clone(system));
    dock.windows.root_info(scaled(true, MAIN_AT, RETINA));
    let mut window = AppKitWindow::new(FLOAT_AT, None);
    dock.windows.child_info(scaled(true, window.rect, RETINA));
    for _ in 0..2 {
        appkit_frame(&mut dock, &mut window, vec![]);
    }
    (dock, window)
}

/// One frame with `child` events for the palette's window, whose commands AppKit runs; the window then reports where
/// it is.
fn appkit_frame(dock: &mut NativeDock, window: &mut AppKitWindow, child: Vec<Event>) -> (Vec<Action<u32>>, Vec<ViewportCommand>) {
    let (actions, commands) = dock.frame(child);
    window.run(&commands);
    dock.windows.child_info(scaled(true, window.rect, RETINA));
    (actions, commands)
}

/// A click at `at` in the palette's window, with the system pointer and button as macOS tells them, and the frames
/// after it.
fn appkit_click(dock: &mut NativeDock, system: &FakeSystem, window: &mut AppKitWindow, at: Pos2) -> Vec<Action<u32>> {
    let desktop = window.rect.min + at.to_vec2();
    system.set_pointer(Some([desktop.x, desktop.y]));
    let mut actions = appkit_frame(dock, window, vec![moved(at)]).0;
    system.set_buttons_held(Some(HeldButtons::PRIMARY));
    actions.extend(appkit_frame(dock, window, vec![press(at)]).0);
    system.set_buttons_held(Some(HeldButtons::NONE));
    actions.extend(appkit_frame(dock, window, vec![release(at)]).0);
    for _ in 0..3 {
        actions.extend(appkit_frame(dock, window, vec![]).0);
    }
    actions
}

/// The rect of the palette's button whose name starts with `name`, in its window's points.
fn palette_button(dock: &NativeDock, name: &str) -> Rect {
    let tree = dock.palette_tree.as_ref().expect("the palette ran a pass");
    tree.keys()
        .into_iter()
        .find(|key| tree.role_of(*key) == Some(Role::BUTTON) && tree.name_of(*key).is_some_and(|shown| shown.starts_with(name)))
        .and_then(|key| tree.bounds_of(key))
        .unwrap_or_else(|| panic!("the palette shows a button named {name}…: {:?}", nodes(tree)))
}

/// On a Retina Mac, clicks on the double arrow collapse a native palette to its strip of icons and expand it again,
/// as AppKit runs the window commands: the strip shows at the window's top against the edge the window keeps to, and
/// expanded, the window takes its size back at its place.
#[trial]
fn the_double_arrow_collapses_and_expands_a_native_palette_on_macos() {
    let system = Arc::new(FakeSystem::new());
    let (mut dock, mut window) = appkit_palette(&system);
    let collapse = palette_button(&dock, "Collapse").center();
    let actions = appkit_click(&mut dock, &system, &mut window, collapse);
    let strip = window.rect;
    assert!(dock.workspace.layout().floating[0].column.iconic, "the click collapses the column: {actions:?}");
    assert!(strip.width() < FLOAT_AT.width() && strip.height() < FLOAT_AT.height(), "the window shows the strip: {strip:?}");
    assert!((strip.max.x - FLOAT_AT.max.x).abs() <= 0.5, "the strip keeps to the window's end edge: {strip:?} from {FLOAT_AT:?}");
    assert!((strip.min.y - FLOAT_AT.min.y).abs() <= 0.5, "the strip keeps the window's top: {strip:?} from {FLOAT_AT:?}");

    let expand = palette_button(&dock, "Expand").center();
    let actions = appkit_click(&mut dock, &system, &mut window, expand);
    assert!(!dock.workspace.layout().floating[0].column.iconic, "the click expands the column: {actions:?}");
    assert_eq!(window.rect.size(), FLOAT_AT.size(), "the window takes its expanded size");
    assert!((window.rect.min - FLOAT_AT.min).length() <= 0.5, "at its place: {:?} from {FLOAT_AT:?}", window.rect);
}

/// A native palette on a Retina Mac collapsed to icons by its double arrow.
fn collapsed_appkit_palette(system: &Arc<FakeSystem>) -> (NativeDock, AppKitWindow) {
    let (mut dock, mut window) = appkit_palette(system);
    let collapse = palette_button(&dock, "Collapse").center();
    appkit_click(&mut dock, system, &mut window, collapse);
    assert!(dock.workspace.layout().floating[0].column.iconic, "the click collapses the column");
    (dock, window)
}

/// Whether `actions` dock a window or a group of it.
fn docks(actions: &[Action<u32>]) -> bool {
    actions.iter().any(|action| matches!(action, Action::MoveWindow { .. } | Action::MoveGroup { .. }))
}

/// Drags the collapsed palette from `from`, a point of its window, until the system pointer is over the main window's
/// group, as macOS runs a drag: the press holds the pointer in the palette's window, and AppKit moves the window
/// itself when the press hands it the move. Returns the commands of the press's frame and whether anything docked.
fn appkit_drag_over_group(dock: &mut NativeDock, system: &FakeSystem, window: &mut AppKitWindow, from: Pos2) -> (Vec<ViewportCommand>, bool) {
    let pressed_at = window.rect.min + from.to_vec2();
    system.set_pointer(Some([pressed_at.x, pressed_at.y]));
    system.set_buttons_held(Some(HeldButtons::PRIMARY));
    appkit_frame(dock, window, vec![moved(from)]);
    let (actions, pressed) = appkit_frame(dock, window, vec![press(from)]);
    let mut docked = docks(&actions);
    let handed = pressed.contains(&ViewportCommand::StartDrag);
    let step = (OVER_GROUP - pressed_at) / 3.0;
    for at in 1..=3 {
        let pointer = pressed_at + step * at as f32;
        system.set_pointer(Some([pointer.x, pointer.y]));
        if handed {
            // AppKit keeps the pressed point under the pointer and sends the app no pointer events.
            window.rect = Rect::from_min_size(pointer - from.to_vec2(), window.rect.size());
            dock.windows.child_info(scaled(true, window.rect, RETINA));
            docked |= docks(&appkit_frame(dock, window, vec![]).0);
        } else {
            docked |= docks(&appkit_frame(dock, window, vec![moved(pointer - window.rect.min.to_vec2())]).0);
        }
    }
    for _ in 0..2 {
        docked |= docks(&appkit_frame(dock, window, vec![]).0);
    }
    (pressed, docked)
}

/// On a Retina Mac a native palette collapsed to icons moves by its title row as an expanded one does: the press hands
/// the move to the OS, the system pointer over the main window's group marks it, and the button's release docks the
/// whole window there.
#[trial]
fn dragging_a_collapsed_native_palette_by_its_title_row_docks_it_on_macos() {
    let system = Arc::new(FakeSystem::new());
    let (mut dock, mut window) = collapsed_appkit_palette(&system);
    let arrow = palette_button(&dock, "Expand");
    // The band: the title row beside the double arrow, half way to the strip's other side.
    let width = window.rect.width();
    let band = Pos2::new(if arrow.center().x > width / 2.0 { arrow.min.x / 2.0 } else { (arrow.max.x + width) / 2.0 }, arrow.center().y);
    let (pressed, docked) = appkit_drag_over_group(&mut dock, &system, &mut window, band);
    assert!(pressed.contains(&ViewportCommand::StartDrag), "the press hands the move to the OS: {pressed:?}");
    assert!(drag::mark(&dock.windows.ctx).is_some(), "the group under the system pointer shows the drop mark");
    assert!(!docked, "nothing docks while the system holds the button");
    system.set_buttons_held(Some(HeldButtons::NONE));
    let mut docked = false;
    for _ in 0..3 {
        docked |= docks(&appkit_frame(&mut dock, &mut window, vec![]).0);
    }
    assert!(docked, "the button's release docks the whole window");
}

/// On a Retina Mac the grip of a native palette's icon group, collapsed to icons, drags the group: over the main
/// window's group it shows the drop mark, and the release docks it there.
#[trial]
fn dragging_the_group_grip_of_a_collapsed_native_palette_docks_it_on_macos() {
    let system = Arc::new(FakeSystem::new());
    let (mut dock, mut window) = collapsed_appkit_palette(&system);
    let grip = palette_button(&dock, "Move tab group").center();
    let (pressed, docked) = appkit_drag_over_group(&mut dock, &system, &mut window, grip);
    assert!(!pressed.contains(&ViewportCommand::StartDrag), "the grip does not move the window: {pressed:?}");
    assert!(drag::mark(&dock.windows.ctx).is_some(), "the group under the pointer shows the drop mark");
    assert!(!docked, "nothing docks while the button is held");
    let release_at = OVER_GROUP - window.rect.min.to_vec2();
    system.set_buttons_held(Some(HeldButtons::NONE));
    let mut docked = docks(&appkit_frame(&mut dock, &mut window, vec![release(release_at)]).0);
    for _ in 0..2 {
        docked |= docks(&appkit_frame(&mut dock, &mut window, vec![]).0);
    }
    assert!(docked, "the release docks the group");
}

/// Panels whose palette panel's body records, in each of its real runs, the viewport it runs in.
#[derive(Default)]
struct BodyProbe(Vec<ViewportId>);

impl DockPanels<u32> for BodyProbe {
    fn body(&mut self, panel: &u32, ui: &mut Ui, _: &mut BodyCx<'_>) {
        let ctx = ui.ctx();
        if *panel == 1 && !craft_ui::testing::is_measuring(ctx) {
            self.0.push(ctx.viewport_id());
        }
    }
}

/// The scale of the display the collapsed palette trials run on: Windows at 125 %, where the issue was reported.
const COLLAPSED_SCALE: f32 = 1.25;

/// A native palette collapsed to icons on Windows at 125 %, and the rect its OS window shows the strip at.
fn collapsed_palette() -> (NativeDock, Rect) {
    collapsed_palette_on(Arc::new(FakeSystem::new()))
}

/// [`collapsed_palette`] on a desktop whose pointer `system` reports.
fn collapsed_palette_on(system: Arc<FakeSystem>) -> (NativeDock, Rect) {
    let mut dock = NativeDock::on(Os::Windows, system);
    // Both windows report the display at 125 % before the column collapses.
    dock.windows.root_info(scaled(true, MAIN_AT, COLLAPSED_SCALE));
    let mut at = FLOAT_AT;
    dock.windows.child_info(scaled(true, at, COLLAPSED_SCALE));
    collapsed_frame(&mut dock, &mut BodyProbe::default(), &mut at, vec![], vec![]);
    Arc::make_mut(&mut dock.workspace).apply(Action::set_iconic(1, true), false, |_| Permissions::ALL).expect("the column collapses");
    for _ in 0..4 {
        collapsed_frame(&mut dock, &mut BodyProbe::default(), &mut at, vec![], vec![]);
    }
    (dock, at)
}

/// One frame of `dock` with `panels`, `root` events for the main window and `child` events for the palette's window,
/// whose OS window follows its commands at `at`: the frame's output.
fn collapsed_frame(dock: &mut NativeDock, panels: &mut dyn DockPanels<u32>, at: &mut Rect, root: Vec<Event>, child: Vec<Event>) -> Out {
    let (workspace, specs, auto_collapse) = (&mut dock.workspace, &dock.specs, dock.auto_collapse);
    let out = dock.windows.frame(root, child, |ui| {
        let area = DockArea::new("Native dock", Bind::bound(workspace), specs, &mut *panels, DockConfig::default());
        let _ = if auto_collapse { area.auto_collapse() } else { area }.show(ui);
    });
    let palette = dock.palette;
    let commands: Vec<ViewportCommand> =
        out.commands.iter().filter(|(viewport, _)| Some(*viewport) == palette).map(|(_, command)| command.clone()).collect();
    *at = placed_by(&commands, *at);
    dock.windows.child_info(scaled(true, *at, COLLAPSED_SCALE));
    out
}

/// The windows the frame showed other than the main window and the palette's: its popup windows.
fn popups(dock: &NativeDock, out: &Out) -> Vec<ViewportId> {
    out.builders.iter().map(|(viewport, _)| *viewport).filter(|viewport| *viewport != ViewportId::ROOT && Some(*viewport) != dock.palette).collect()
}

/// The rect of `viewport`'s window in desktop points, as the window system reports it.
fn window_rect(dock: &NativeDock, viewport: ViewportId) -> Rect {
    dock.windows.facts(viewport).inner_rect.expect("the window reports its rect")
}

/// The rect, in its window's points, of the node of `tree` named `name` whose role is `role`.
fn node_rect(tree: &AccessTree, name: &str, role: Role) -> Option<Rect> {
    tree.keys().into_iter().find(|key| tree.name_of(*key) == Some(name) && tree.role_of(*key) == Some(role)).and_then(|key| tree.bounds_of(key))
}

/// How far a node's edge may stray from the window's for float rounding: far under a pixel at any scale.
const FIT_ROUNDING: f32 = 0.05;

/// Whether a window `size` big fits what its pass shows in `tree` exactly: every node lies inside it, and the lowest
/// node of `role` ends at its bottom, within float rounding.
fn fits_exactly(tree: &AccessTree, size: Vec2, role: Role) -> Result<(), String> {
    let window = Rect::from_min_size(Pos2::ZERO, size);
    let outside: Vec<Rect> =
        tree.keys().into_iter().filter_map(|key| tree.bounds_of(key)).filter(|rect| !window.expand(FIT_ROUNDING).contains_rect(*rect)).collect();
    let bottom = tree.with_role(role).into_iter().filter_map(|key| tree.bounds_of(key)).map(|rect| rect.max.y).fold(f32::MIN, f32::max);
    if !outside.is_empty() {
        return Err(format!("nodes past the {size:?} window: {outside:?}"));
    }
    if (bottom - size.y).abs() > FIT_ROUNDING {
        return Err(format!("the content ends at {bottom}, the {size:?} window at {}", size.y));
    }
    Ok(())
}

/// The role and name of each named node of `tree`.
fn nodes(tree: &AccessTree) -> Vec<(Option<Role>, String)> {
    let mut nodes: Vec<(Option<Role>, String)> =
        tree.keys().into_iter().filter_map(|key| tree.name_of(key).map(|name| (tree.role_of(key), name.to_owned()))).collect();
    nodes.sort_by(|a, b| format!("{a:?}").cmp(&format!("{b:?}")));
    nodes
}

/// The tree the frame's pass of `viewport` produced.
fn tree_of_viewport(out: &Out, viewport: ViewportId) -> &AccessTree {
    &out.trees.iter().find(|(shown, _)| *shown == viewport).expect("the viewport ran a pass").1
}

/// Opens the flyout of the collapsed palette's panel by a click on its icon; returns the flyout's popup window.
fn open_flyout(dock: &mut NativeDock, panels: &mut dyn DockPanels<u32>, at: &mut Rect) -> ViewportId {
    let out = collapsed_frame(dock, panels, at, vec![], vec![]);
    let palette = dock.palette.expect("the palette's window opened");
    let icon = node_rect(tree_of_viewport(&out, palette), PALETTE_TITLE, Role::BUTTON).expect("the strip shows the panel's icon").center();
    for events in [vec![moved(icon)], vec![press(icon)], vec![release(icon)]] {
        collapsed_frame(dock, panels, at, vec![], events);
    }
    let out = collapsed_frame(dock, panels, at, vec![], vec![]);
    let opened = popups(dock, &out);
    assert_eq!(opened.len(), 1, "the click opens one popup window: {opened:?}");
    opened[0]
}

/// With Ctrl held, the tab let go over its own flyout moves the palette to the pointer: the flyout's window is not the
/// palette's, and the layout keeps the place in the main window's points.
#[trial]
fn a_tab_let_go_over_its_palettes_flyout_moves_the_palette_under_the_pointer() {
    let system = Arc::new(FakeSystem::new());
    let (mut dock, mut at) = collapsed_palette_on(Arc::clone(&system));
    let mut probe = BodyProbe::default();
    let popup = open_flyout(&mut dock, &mut probe, &mut at);
    let out = collapsed_frame(&mut dock, &mut probe, &mut at, vec![], vec![]);
    let tab = node_rect(tree_of_viewport(&out, popup), PALETTE_TITLE, Role::TAB).expect("the flyout shows the tab").center();
    let flyout = window_rect(&dock, popup);
    let to = flyout.size().to_pos2() * 0.5;
    let main = flyout.min + to.to_vec2() - MAIN_AT.min.to_vec2();
    let stood = dock.workspace.layout().floating[0].rect;

    let mut let_go = release(to);
    if let Event::PointerButton { modifiers, .. } = &mut let_go {
        *modifiers = Modifiers::CTRL | Modifiers::COMMAND;
    }
    system.set_command_held(Some(true));
    for (point, event) in [(tab, moved(tab)), (tab, press(tab)), (tab.lerp(to, 0.5), moved(tab.lerp(to, 0.5))), (to, moved(to)), (to, let_go)] {
        let desktop = flyout.min + point.to_vec2();
        system.set_pointer(Some([desktop.x, desktop.y]));
        system.set_buttons_held(Some(if matches!(event, Event::PointerButton { pressed: true, .. }) || point != tab {
            HeldButtons::PRIMARY
        } else {
            HeldButtons::NONE
        }));
        dock.windows.send(popup, vec![event]);
        collapsed_frame(&mut dock, &mut probe, &mut at, vec![], vec![]);
    }
    system.set_buttons_held(Some(HeldButtons::NONE));
    for _ in 0..3 {
        collapsed_frame(&mut dock, &mut probe, &mut at, vec![], vec![]);
    }
    let windows = &dock.workspace.layout().floating;
    let moved_there = |window: &Floating<u32>| window.rect != stood && window.rect.contains(main);
    assert!(matches!(&windows[..], [window] if moved_there(window)), "from {stood:?} to {main:?}: {windows:?}");
}

/// A click on the icon of a native palette collapsed to icons opens the panel's flyout in a popup OS window of its
/// own, beside the strip against its side away from the edge it keeps to, in desktop points: a window the palette owns,
/// with no taskbar entry, that takes the focus. The flyout's body runs in the popup's pass only, as often in each
/// frame, never in the palette's.
#[trial]
fn a_click_on_an_icon_of_a_collapsed_native_palette_opens_its_flyout_in_an_os_window_beside_it() {
    let (mut dock, mut at) = collapsed_palette();
    let mut probe = BodyProbe::default();
    let palette = dock.palette.expect("the palette's window opened");
    let strip = nodes(tree_of_viewport(&collapsed_frame(&mut dock, &mut probe, &mut at, vec![], vec![]), palette));
    let popup = open_flyout(&mut dock, &mut probe, &mut at);
    let flyout = window_rect(&dock, popup);
    let end = at.max.x >= FLOAT_AT.max.x - 1.0;
    let outer = if end { (flyout.max.x - at.min.x).abs() } else { (flyout.min.x - at.max.x).abs() };
    assert!(outer <= 0.5, "the flyout stands against the strip's side away from its edge: {flyout:?} beside {at:?}");
    assert!(flyout.min.y >= at.min.y - 0.5 && flyout.min.y < at.max.y, "the flyout's top is level with the strip: {flyout:?}, {at:?}");
    let out = collapsed_frame(&mut dock, &mut probe, &mut at, vec![], vec![]);
    let builder = &out.builders.iter().find(|(viewport, _)| *viewport == popup).expect("the popup shows").1;
    let stands = (builder.owner, builder.window_level);
    assert_eq!(stands, (Some(palette), Some(egui::WindowLevel::Normal)), "the palette owns the popup, so Windows keeps it above the palette");
    assert_eq!(builder.taskbar, Some(false), "the popup has no taskbar entry");
    assert_ne!(builder.active, Some(false), "the flyout takes the focus");
    assert_eq!(builder.transparent, Some(true), "the popup's window is transparent outside the flyout's rounded frame");
    let palette_builder = &out.builders.iter().find(|(viewport, _)| *viewport == palette).expect("the palette shows").1;
    assert_eq!(palette_builder.transparent, Some(false), "the palette's own window is opaque");
    assert_eq!(nodes(tree_of_viewport(&out, palette)), strip, "the palette's window shows none of the flyout");
    assert!(!tree_of_viewport(&out, popup).keys().is_empty(), "the popup window shows the flyout");
    let runs = |probe: &mut BodyProbe, dock: &mut NativeDock, at: &mut Rect| {
        probe.0.clear();
        collapsed_frame(dock, probe, at, vec![], vec![]);
        std::mem::take(&mut probe.0)
    };
    let (first, second) = (runs(&mut probe, &mut dock, &mut at), runs(&mut probe, &mut dock, &mut at));
    assert!(!first.is_empty() && first.iter().all(|viewport| *viewport == popup), "the body runs in the popup's pass: {first:?}");
    assert_eq!(first.len(), second.len(), "the body runs as often in each frame");
}

/// The pointer rests on the double arrow of a collapsed native palette past the tooltip delay: the frame that follows.
fn hovered_arrow(dock: &mut NativeDock, at: &mut Rect) -> (Out, Rect) {
    let end = at.max.x >= FLOAT_AT.max.x - 1.0 && at.min.x > FLOAT_AT.min.x + 1.0;
    let arrow = Pos2::new(if end { at.width() - 4.0 } else { 4.0 }, 4.0);
    collapsed_frame(dock, &mut BodyProbe::default(), at, vec![], vec![moved(arrow)]);
    // The tooltip shows after its delay, at 60 frames a second.
    let frames = (craft_ui::contract::tooltip::DELAY * 60.0).ceil() as usize + 2;
    for _ in 0..frames {
        collapsed_frame(dock, &mut BodyProbe::default(), at, vec![], vec![]);
    }
    let out = collapsed_frame(dock, &mut BodyProbe::default(), at, vec![], vec![]);
    let palette = dock.palette.expect("the palette's window opened");
    let name = tree_of_viewport(&out, palette).keys().into_iter().find_map(|key| {
        let tree = tree_of_viewport(&out, palette);
        tree.name_of(key)
            .filter(|name| name.starts_with("Expand"))
            .filter(|_| tree.role_of(key) == Some(Role::BUTTON))
            .and_then(|_| tree.bounds_of(key))
    });
    let arrow_rect = name.expect("the title row shows the double arrow");
    (out, arrow_rect)
}

/// A native palette collapsed to icons paints the icons of its panels and no text cut by its window, also while the
/// pointer rests on its double arrow: the arrow's tooltip shows outside the strip, not wrapped inside it, and the
/// window fits the title row, its rule and the icons exactly.
#[trial]
fn a_collapsed_native_palette_paints_its_icons_and_no_clipped_text() {
    let (mut dock, mut at) = collapsed_palette();
    let (out, _) = hovered_arrow(&mut dock, &mut at);
    let palette = dock.palette.expect("the palette's window opened");
    let tree = tree_of_viewport(&out, palette);
    let window = Rect::from_min_size(Pos2::ZERO, at.size());
    let icon = node_rect(tree, PALETTE_TITLE, Role::BUTTON).expect("the strip shows the panel's icon");
    assert!(window.contains(icon.center()), "the icon shows in the strip: {icon:?} in {window:?}");
    assert!(tree.with_role(Role::TOOLTIP).is_empty(), "no tooltip shows inside the strip");
    if let Err(fit) = fits_exactly(tree, at.size(), Role::BUTTON) {
        panic!("the strip's window fits its icons: {fit}");
    }
}

/// A native palette on a monitor at 1x while the main window is on one at 2x (a laptop with an external display):
/// collapsed to icons, its window fits the title row, the rule under it and the icons exactly at its own scale.
#[trial]
fn a_collapsed_native_palette_on_a_1x_monitor_beside_a_2x_main_window_fits_its_icons_exactly() {
    let mut dock = NativeDock::on(Os::Mac, Arc::new(FakeSystem::new()));
    dock.windows.root_info(scaled(true, MAIN_AT, 2.0));
    let mut at = FLOAT_AT;
    dock.windows.child_info(scaled(true, at, 1.0));
    Arc::make_mut(&mut dock.workspace).apply(Action::set_iconic(1, true), false, |_| Permissions::ALL).expect("the column collapses");
    for _ in 0..4 {
        let commands = dock.frame(vec![]).1;
        at = placed_by(&commands, at);
        dock.windows.child_info(scaled(true, at, 1.0));
    }
    let tree = dock.palette_tree.as_ref().expect("the palette ran a pass");
    if let Err(fit) = fits_exactly(tree, at.size(), Role::BUTTON) {
        panic!("the strip's window fits its icons at its own scale: {fit}");
    }
}

/// The tooltip of a collapsed native palette's double arrow opens in a popup OS window below the arrow, in desktop
/// points, on one line: the window takes no focus and lets the pointer through to the palette.
#[trial]
fn a_tooltip_from_a_native_palette_opens_in_a_popup_os_window() {
    let (mut dock, mut at) = collapsed_palette();
    let (out, arrow) = hovered_arrow(&mut dock, &mut at);
    let shown = popups(&dock, &out);
    let tip = shown
        .iter()
        .copied()
        .find(|viewport| !tree_of_viewport(&out, *viewport).with_role(Role::TOOLTIP).is_empty())
        .expect("the tooltip shows in a popup window");
    let builder = &out.builders.iter().find(|(viewport, _)| *viewport == tip).expect("the popup shows").1;
    assert_eq!(builder.active, Some(false), "the tooltip's window takes no focus");
    assert_eq!(builder.mouse_passthrough, Some(true), "the pointer passes through the tooltip's window");
    assert_eq!(builder.transparent, Some(true), "the tooltip's window is transparent outside its rounded frame");
    let rect = window_rect(&dock, tip);
    assert!(rect.min.y >= at.min.y + arrow.max.y - 0.5, "the tooltip stands below the arrow: {rect:?}, arrow {arrow:?} in {at:?}");
    assert!(rect.width() > at.width() && rect.height() < rect.width(), "the tooltip's text runs on one line, wider than the strip: {rect:?}");
}

/// The tooltips of the two segments of a [`FillRule`] panel.
const SEGMENT_TIPS: [&str; 2] = ["Fill the outer region", "Fill the inner region"];

/// A palette panel whose body shows a segmented strip with a tooltip on each segment.
struct FillRule;

impl DockPanels<u32> for FillRule {
    fn body(&mut self, panel: &u32, ui: &mut Ui, _: &mut BodyCx<'_>) {
        if *panel == 1 {
            let [outer, inner] = SEGMENT_TIPS;
            let entries = [Entry::new(0_u8, "Outer").description(outer), Entry::new(1, "Inner").description(inner)];
            let _ = Segmented::new("Fill rule", Bind::given(0_u8), &entries).show(ui);
        }
    }
}

/// The pointer that goes along a segmented strip in a native palette on Windows gets the next segment's tooltip in a
/// popup window without the delay, while the first one's closes. No frame shows both, and the second stays while the
/// pointer rests.
#[trial]
fn the_tooltips_of_a_native_palettes_segments_follow_the_pointer() {
    let mut dock = NativeDock::on(Os::Windows, Arc::new(FakeSystem::new()));
    let mut at = FLOAT_AT;
    let mut run = |events| collapsed_frame(&mut dock, &mut FillRule, &mut at, vec![], events);
    let tips = |out: &Out| -> Vec<String> {
        let texts = out.texts.iter().flat_map(|(_, texts)| texts).map(|text| text.text.clone());
        texts.filter(|text| SEGMENT_TIPS.contains(&text.as_str())).collect()
    };
    let out = (0..3).map(|_| run(vec![])).last().expect("frames ran");
    let segment = |name| {
        let shown = out.trees.iter().find_map(|(_, tree)| node_rect(tree, name, Role::RADIO_BUTTON));
        shown.expect("the palette shows the segment").center()
    };
    let (outer, inner) = (segment("Outer"), segment("Inner"));
    run(vec![moved(outer)]);
    let rest = (craft_ui::contract::tooltip::DELAY * 60.0).ceil() as usize + 2;
    let rested = (0..rest).map(|_| run(vec![])).last().expect("frames ran");
    assert_eq!(tips(&rested), [SEGMENT_TIPS[0]], "premise: a rest shows the first segment's tooltip");
    let swap = [tips(&run(vec![moved(inner)])), tips(&run(vec![]))];
    assert!(!swap.iter().flatten().any(|text| text == SEGMENT_TIPS[0]), "the first tooltip goes with the pointer: {swap:?}");
    assert_eq!(swap[1], [SEGMENT_TIPS[1]], "the next segment's tooltip shows once its window measured it");
    for frame in 0..rest {
        assert_eq!(tips(&run(vec![])), [SEGMENT_TIPS[1]], "it stays while the pointer rests, frame {frame}");
    }
}

/// With Auto-Collapse Iconic Panels on, a press in the main window closes the flyout a collapsed native palette opened
/// in a popup window; with it off the flyout stays open.
#[trial]
fn a_press_in_the_main_window_closes_a_native_palettes_flyout_with_auto_collapse() {
    for auto_collapse in [true, false] {
        let (mut dock, mut at) = collapsed_palette();
        dock.auto_collapse = auto_collapse;
        let mut probe = BodyProbe::default();
        let popup = open_flyout(&mut dock, &mut probe, &mut at);
        let over = OVER_GROUP - MAIN_AT.min.to_vec2();
        for root in [vec![moved(over)], vec![press(over)], vec![release(over)]] {
            collapsed_frame(&mut dock, &mut probe, &mut at, root, vec![]);
        }
        // The flyout fades out, then its window closes.
        let closed = (0..60).any(|_| {
            let out = collapsed_frame(&mut dock, &mut probe, &mut at, vec![], vec![]);
            !popups(&dock, &out).contains(&popup)
        });
        assert_eq!(closed, auto_collapse, "auto-collapse {auto_collapse}: the flyout's window closed only with it on");
    }
}

/// Palettes no smaller than `PALETTE_LEAST`.
struct Least;

const PALETTE_LEAST: Vec2 = Vec2::new(240.0, 160.0);
const PALETTE_MOST: Vec2 = Vec2::new(500.0, 400.0);

impl DockPanels<u32> for Least {
    fn body(&mut self, _: &u32, _: &mut Ui, _: &mut BodyCx<'_>) {}
}

/// A model place smaller than the palette's limits sizes its OS window within them: the window is never asked for a
/// size the OS would clamp, so the size the model records is the one the window has.
#[trial]
fn a_native_palette_is_never_sized_below_its_limits() {
    let windows = Windows::new();
    windows.root_info(info(true, MAIN_AT));
    windows.child_info(info(true, FLOAT_AT));
    let mut window = Floating::single(103, vec![1], 0, Rect::from_min_size(Pos2::new(40.0, 40.0), FLOAT_AT.size()));
    let mut saved = Placement::new(FLOAT_AT.size().into(), 1.0);
    saved.position_px = Some([FLOAT_AT.min.x as i32, FLOAT_AT.min.y as i32]);
    window.native = Some(saved);
    let mut workspace = Arc::new(Workspace::new(Layout::new(None, vec![window])));
    let run = |workspace: &mut Arc<Workspace<u32>>| {
        let out = windows.frame(vec![], vec![], |ui| {
            let _ = DockArea::new(
                "Native dock",
                Bind::bound(workspace),
                &Tracked::new(Specs { rights: Permissions::ALL, least: true, most: false, stepped: false, sized: false, fits: false }),
                &mut Least,
                DockConfig::default().native_windows(true),
            )
            .show(ui);
        });
        out.commands.into_iter().filter(|(viewport, _)| *viewport != ViewportId::ROOT).map(|(_, command)| command).collect::<Vec<_>>()
    };
    for _ in 0..3 {
        run(&mut workspace);
    }
    let mut small = Placement::new([80.0, 60.0], 1.0);
    small.position_px = Some([FLOAT_AT.min.x as i32, FLOAT_AT.min.y as i32]);
    Arc::make_mut(&mut workspace).apply(Action::set_native(1, Some(small)), false, |_| Permissions::ALL).expect("the model takes the place");
    let mut sent = Vec::new();
    for _ in 0..3 {
        sent.extend(run(&mut workspace));
    }
    let sizes: Vec<Vec2> =
        sent.iter().filter_map(|command| if let ViewportCommand::InnerSize(size) = command { Some(*size) } else { None }).collect();
    assert!(!sizes.is_empty(), "the window is sized to the model's place");
    assert!(sizes.iter().all(|size| size.x >= PALETTE_LEAST.x && size.y >= PALETTE_LEAST.y), "within the limits: {sizes:?}");
}

/// The least height of a native palette's window holds its title row, its tab strip and its panel's least body, and is no
/// more than the work area of the monitor the window is on, in the window's points at the interface zoom. The window's own
/// scale counts where the monitor is listed with no scale.
#[trial]
fn a_native_palettes_least_height_counts_its_strip_inside_the_work_area() {
    for (work, scale, viewport_scale, zoom) in
        [(None, 1.0, 1.0, 1.0), (Some(200), 1.0, 1.0, 1.0), (Some(300), 1.0, 1.0, 2.0), (Some(200), 0.0, 1.0, 1.0), (Some(300), 0.0, 2.0, 1.0)]
    {
        let system = Arc::new(FakeSystem::new());
        if let Some(height) = work {
            let key = MonitorKey::new("Display", [4000, 2000]);
            system.set_monitors(vec![Monitor::new(key, [0, 0], [4000, 2000], scale).with_work_px([0, 0], [4000, height])]);
        }
        let palette = Floating::single(101, vec![1], 0, Rect::from_min_size(Pos2::new(40.0, 40.0), FLOAT_AT.size()));
        let mut dock = NativeDock::unopened(Os::Linux, system, palette, false, 0);
        dock.specs = Tracked::new(Specs { rights: Permissions::ALL, least: true, most: false, stepped: false, sized: false, fits: false });
        dock.windows.root_env(RootEnv::new().scale(Scale::new(zoom)));
        dock.windows.child_info(scaled(true, FLOAT_AT, viewport_scale));
        for _ in 0..3 {
            dock.frame(vec![]);
        }
        let sizes = DockSizes::of(&dock.windows.ctx);
        let whole = sizes.window_chrome(false) + sizes.open_strip() + PALETTE_LEAST.y;
        let expected = work.map_or(whole, |height| height as f32 / (viewport_scale * zoom));
        assert!(expected <= whole, "the work area {work:?} is lower than the whole palette, {whole}");
        let least = dock.builder.as_ref().and_then(|builder| builder.min_inner_size).expect("the window has a least size");
        assert!(
            (least.y - expected).abs() <= 0.5,
            "work area {work:?} at monitor scale {scale}, viewport scale {viewport_scale} and zoom {zoom}: the least height is {expected}: {least:?}"
        );
    }
}

/// The dock with the palette of panel 1, which has a least height, before its first frame, with the connected `monitors`:
/// at `size`, saved on the monitor and at the place `saved` gives, or never shown on the desktop, at the foot of the
/// main window.
fn saved_palette(monitors: Vec<Monitor>, saved: Option<(MonitorKey, [i32; 2])>, size: Vec2) -> NativeDock {
    saved_palette_on(Os::Linux, monitors, saved, size)
}

/// [`saved_palette`] on the system `os`.
fn saved_palette_on(os: Os, monitors: Vec<Monitor>, saved: Option<(MonitorKey, [i32; 2])>, size: Vec2) -> NativeDock {
    let system = Arc::new(FakeSystem::new());
    system.set_monitors(monitors);
    let mut palette = Floating::single(101, vec![1], 0, Rect::from_min_size(Pos2::new(40.0, 600.0), size));
    palette.native = saved.map(|(key, at)| {
        let mut saved = Placement::new(size.into(), 1.0);
        saved.position_px = Some(at);
        saved.monitor = Some(key);
        saved
    });
    let mut dock = NativeDock::unopened(os, system, palette, false, 0);
    dock.specs = Tracked::new(Specs { rights: Permissions::ALL, least: true, most: false, stepped: false, sized: false, fits: false });
    dock
}

/// The height of the palette of [`saved_palette`] with its whole least body.
fn whole_palette(dock: &NativeDock) -> f32 {
    let sizes = DockSizes::of(&dock.windows.ctx);
    sizes.window_chrome(false) + sizes.open_strip() + PALETTE_LEAST.y
}

/// A native palette that has not reported its place yet takes the work area of the monitor it opens on, not that of the
/// main window's monitor: the one its saved placement names, or the one under its saved place when that monitor is
/// listed at another size. When its live rect is on another monitor, it uses that monitor's work area even when its
/// corner is off-screen and the dock model still names the saved monitor.
#[trial]
fn a_native_palettes_least_height_fits_the_work_area_of_the_monitor_it_is_on() {
    let (main, low) = (MonitorKey::new("Main", [1000, 1000]), MonitorKey::new("Low", [1000, 1000]));
    for saved_on in [low.clone(), MonitorKey::new("Low", [1920, 1080])] {
        let monitors = vec![
            Monitor::new(main.clone(), [0, 0], [1000, 1000], 1.0).with_work_px([0, 0], [1000, 1000]),
            Monitor::new(low.clone(), [1000, 0], [1000, 1000], 1.0).with_work_px([1000, 0], [1000, 180]),
        ];
        let mut dock = saved_palette(monitors, Some((saved_on.clone(), [1100, 0])), Vec2::new(300.0, 170.0));
        let least_of = |dock: &NativeDock| dock.builder.as_ref().and_then(|builder| builder.min_inner_size).expect("a least size").y;
        dock.frame(vec![]);
        let least = least_of(&dock);
        assert!((least - 180.0).abs() <= 0.5, "saved on {saved_on:?}: the least height is the low work area's: {least}");

        let model = Arc::clone(&dock.workspace);
        for left in [100.0, -20.0] {
            dock.windows.child_info(info(true, Rect::from_min_size(Pos2::new(left, 100.0), Vec2::new(300.0, 180.0))));
            for _ in 0..3 {
                dock.workspace = Arc::clone(&model);
                dock.frame(vec![]);
            }
            let (least, whole) = (least_of(&dock), whole_palette(&dock));
            assert!((least - whole).abs() <= 0.5, "saved on {saved_on:?}: on the main monitor at x={left} the least height is {whole}: {least}");
        }
    }
}

/// The least height of an open native palette with the frame that the system draws around it is no more than the work area
/// of the monitor under its corner. On macOS that is in desktop points at the monitor's own scale, whatever scale the
/// window reports.
#[trial]
fn a_native_palettes_least_height_leaves_room_for_its_frame_in_its_monitors_points() {
    for (os, reported, zoom, frame) in
        [(Os::Mac, 2.0, 1.0, 0.0), (Os::Mac, 2.0, 1.0, 30.0), (Os::Windows, 1.0, 1.0, 30.0), (Os::Windows, 1.0, 0.5, 60.0)]
    {
        let low = MonitorKey::new("Low", [1000, 1000]);
        let monitors = vec![
            Monitor::new(low.clone(), [0, 0], [1000, 1000], 1.0).with_work_px([0, 0], [1000, (180.0 * zoom) as u32]),
            Monitor::new(MonitorKey::new("Dense", [2000, 2000]), [2000, 0], [2000, 2000], 2.0),
        ];
        let size = Vec2::new(300.0, 250.0);
        let mut dock = saved_palette_on(os, monitors, Some((low, [900, 100])), size);
        dock.windows.root_env(RootEnv::new().scale(Scale::new(zoom)));
        dock.frame(vec![]);
        let model = Arc::clone(&dock.workspace);
        let inner = Rect::from_min_size(Pos2::new(900.0, 100.0), size);
        let outer = Rect::from_min_max(inner.min - Vec2::new(0.0, frame), inner.max);
        for _ in 0..3 {
            // The fake window takes the dock's commands with no frame, so it gets its frame back before each pass.
            dock.windows.child_info(ViewportInfo { outer_rect: Some(outer), ..scaled(true, inner, reported) });
            dock.workspace = Arc::clone(&model);
            dock.frame(vec![]);
        }
        let least = dock.builder.as_ref().and_then(|builder| builder.min_inner_size).expect("a least size").y;
        let expected = 180.0 - frame;
        assert!((least - expected).abs() <= 0.5, "{os:?} at scale {reported}, zoom {zoom} and frame {frame}: {expected}: {least}");
    }
}

/// The corner of a native palette is above two monitors side by side, where no monitor is. Its least height is the work
/// area of the monitor that shows most of it, though the dock model still names a place on the other one: at an interface
/// zoom, and on macOS in desktop points, where the other monitor has two pixels to a point.
#[trial]
fn a_native_palettes_least_height_fits_the_monitor_that_shows_most_of_it() {
    // Each case has the system, the pixels of a point of the tall monitor, the interface zoom and the palette's left edge.
    for (os, dense, zoom, left) in [(Os::Linux, 1, 2.0, 550.0), (Os::Mac, 2, 1.0, 900.0)] {
        let side = 1000 * dense;
        let (tall, low) = (MonitorKey::new("Tall", [side, side]), MonitorKey::new("Low", [1000, 1000]));
        let monitors = vec![
            Monitor::new(tall.clone(), [0, 0], [side, side], dense as f32).with_work_px([0, 0], [side, side]),
            Monitor::new(low, [1000, 0], [1000, 1000], 1.0).with_work_px([1000, 0], [1000, 180]),
        ];
        let size = Vec2::new(300.0, 250.0);
        let mut dock = saved_palette_on(os, monitors, Some((tall, [100, 100])), size);
        dock.windows.root_env(RootEnv::new().scale(Scale::new(zoom)));
        dock.frame(vec![]);
        let model = Arc::clone(&dock.workspace);
        dock.windows.child_info(info(true, Rect::from_min_size(Pos2::new(left, -10.0), size)));
        for _ in 0..3 {
            dock.workspace = Arc::clone(&model);
            dock.frame(vec![]);
        }
        let least = dock.builder.as_ref().and_then(|builder| builder.min_inner_size).expect("a least size").y;
        let expected = 180.0 / zoom;
        assert!((least - expected).abs() <= 0.5, "{os:?} at zoom {zoom}: the least height is the low work area's, {expected}: {least}");
    }
}

/// A native palette saved lower than its least height opens at that height, moved up no more than it takes to show whole
/// on the monitor it was saved on, and the dock model records the place: at an interface zoom, over another monitor, and
/// on either of two monitors listed under one key. It also stays on a saved monitor that is listed with no scale and
/// overlaps another one. A palette that was never on the desktop opens whole too, and where the platform lists no
/// monitor, a saved one opens whole in its saved place.
#[trial]
fn a_low_native_palette_opens_whole_on_its_monitor() {
    let key = |name: &str| MonitorKey::new(name, [1600, 900]);
    let display = |name: &str, at: [i32; 2], work: u32| Monitor::new(key(name), at, [1600, 900], 1.0).with_work_px(at, [1600, work]);
    // Each case has the monitors, the interface zoom, the saved place and height in points at that zoom, and the end of
    // the work area in desktop pixels, of which a point covers as many as the zoom says.
    let cases = [
        ("at the foot of the work area", vec![display("A", [0, 0], 860)], 1.0, Some([200, 740]), 100.0, Some(860.0)),
        ("at an interface zoom", vec![display("A", [0, 0], 860)], 2.0, Some([200, 320]), 100.0, Some(860.0)),
        (
            "on the second monitor at an interface zoom",
            vec![display("A", [0, 0], 500), display("B", [1600, 0], 860)],
            2.0,
            Some([900, 320]),
            100.0,
            Some(860.0),
        ),
        ("over another monitor", vec![display("A", [0, 0], 900), display("B", [0, 900], 860)], 1.0, Some([200, 780]), 100.0, Some(900.0)),
        (
            "on the second monitor of its key",
            vec![display("A", [0, 0], 500), display("A", [1600, 0], 860)],
            1.0,
            Some([1800, 740]),
            100.0,
            Some(860.0),
        ),
        ("above a monitor of the same key", vec![display("A", [0, 0], 900), display("A", [0, 900], 120)], 1.0, Some([200, 822]), 100.0, Some(900.0)),
        (
            "with its title above most of its body on a monitor of the same key",
            vec![display("A", [0, 0], 900), display("A", [0, 900], 120)],
            1.0,
            Some([200, 835]),
            150.0,
            Some(900.0),
        ),
        (
            "on a saved monitor with an unknown scale",
            vec![
                Monitor::new(key("B"), [0, 0], [1600, 900], 2.0).with_work_px([0, 0], [1600, 500]),
                Monitor::new(key("A"), [100, 0], [1600, 900], f32::NAN).with_work_px([100, 0], [1600, 860]),
            ],
            1.0,
            Some([200, 740]),
            100.0,
            Some(860.0),
        ),
        ("never on the desktop", vec![display("A", [0, 0], 860)], 1.0, None, 100.0, Some(860.0)),
        ("without listed monitors", vec![], 1.0, Some([200, 740]), 100.0, None),
    ];
    for (name, monitors, zoom, saved, height, end) in cases {
        let mut dock = saved_palette(monitors, saved.map(|at| (key("A"), at)), Vec2::new(300.0, height));
        dock.windows.root_env(RootEnv::new().scale(Scale::new(zoom)));
        let (opened, whole) = (opened_palette(&mut dock), whole_palette(&dock));
        assert!((opened.height() - whole).abs() <= 0.5, "{name}: the window opens at its least height {whole}: {opened:?}");
        let recorded = dock.workspace.layout().floating[0].native.as_ref().and_then(|native| native.position_px).expect("a recorded place");
        let left = saved.map_or(MAIN_AT.min.x + 40.0, |at| at[0] as f32);
        let top = end.map_or_else(|| saved.expect("a saved place without a monitor")[1] as f32, |end| end / zoom - whole);
        if end.is_none() {
            assert!((opened.min - Pos2::new(left, top)).length() <= 0.5, "{name}: the window keeps its saved position: {opened:?}");
        }
        let off = Vec2::new(recorded[0] as f32 - left, recorded[1] as f32 - top);
        assert!(off.length() <= 1.5, "{name}: the window records its place at ({left}, {top}): {recorded:?}");
    }
}

/// A palette saved below its minimum height fits the work area at the width it opens at and records that position.
#[trial]
fn a_low_native_palette_fits_the_work_area_at_its_opening_width() {
    let key = MonitorKey::new("Display", [1600, 900]);
    let monitor = Monitor::new(key.clone(), [0, 0], [1600, 900], 1.0).with_work_px([0, 0], [1600, 860]);
    let mut dock = saved_palette(vec![monitor], Some((key, [1400, 740])), Vec2::new(150.0, 100.0));
    let opened = opened_palette(&mut dock);
    let size = Vec2::new(PALETTE_LEAST.x, whole_palette(&dock));
    let corner = Pos2::new(1600.0, 860.0);
    assert!((opened.size() - size).length() <= 0.5, "the palette opens at its minimum size {size:?}: {opened:?}");
    assert!((opened.max - corner).length() <= 0.5, "the palette fits the work area: {opened:?}");
    let recorded = dock.workspace.layout().floating[0].native.as_ref().and_then(|native| native.position_px).expect("a recorded place");
    let recorded = Pos2::new(recorded[0] as f32, recorded[1] as f32);
    assert!((recorded - (corner - size)).length() <= 1.5, "the model records the fitted position: {recorded:?}");
}

/// An unsaved palette whose corner is in a gap opens on the display showing most of it, even if that display has
/// a short work area and shares its key with another display.
#[trial]
fn a_low_unsaved_native_palette_keeps_the_display_it_overlaps() {
    let key = MonitorKey::new("Display", [1600, 900]);
    let monitors = vec![
        Monitor::new(key.clone(), [1800, 700], [1600, 900], 1.0).with_work_px([1800, 700], [1600, 80]),
        Monitor::new(key, [200, 700], [1600, 900], 1.0).with_work_px([200, 700], [1600, 120]),
    ];
    let mut dock = saved_palette(monitors, None, Vec2::new(300.0, 100.0));
    dock.frame(vec![]);
    let builder = dock.builder.as_ref().expect("the palette's window opened");
    let at = builder.position.expect("an opening position");
    let height = builder.inner_size.expect("an opening size").y;
    assert!((at - Pos2::new(200.0, 700.0)).length() <= 0.5, "the palette opens on the second display: {at:?}");
    assert!((height - 120.0).abs() <= 0.5, "the palette fills the second display's work area: {height}");
}

/// A native palette opens as tall as its monitor's work area, with its title row at the top of it, when the area cannot
/// hold its whole least body: one saved lower than the area, and one saved taller than the area holds at an interface
/// zoom. One saved across two monitors keeps its height where that is taller than the area.
#[trial]
fn a_low_native_palette_opens_at_the_top_of_a_short_work_area() {
    let monitor = |name: &str, top: i32, height: u32, work: u32| {
        Monitor::new(MonitorKey::new(name, [1600, height]), [0, top], [1600, height], 1.0).with_work_px([0, top], [1600, work])
    };
    // Each case has the monitors, the interface zoom, the saved height and the height the palette opens at.
    let cases = [
        (vec![monitor("A", 0, 900, 120)], 1.0, 100.0, 120.0),
        (vec![monitor("A", 0, 900, 300)], 2.0, 155.0, 150.0),
        (vec![monitor("A", 0, 140, 140), monitor("B", 140, 760, 760)], 1.0, 155.0, 155.0),
    ];
    for (monitors, zoom, saved, height) in cases {
        let key = monitors[0].key.clone();
        let mut dock = saved_palette(monitors, Some((key, [200, 40])), Vec2::new(300.0, saved));
        dock.windows.root_env(RootEnv::new().scale(Scale::new(zoom)));
        dock.frame(vec![]);
        let builder = dock.builder.as_ref().expect("the palette's window opened");
        let initial = Rect::from_min_size(builder.position.expect("an opening position"), builder.inner_size.expect("an opening size"));
        let opened = opened_palette(&mut dock);
        assert!(whole_palette(&dock) > height);
        for rect in [initial, opened] {
            assert!((rect.height() - height).abs() <= 0.5, "zoom {zoom}: the window opens {height} tall: {rect:?}");
            assert!(rect.top().abs() <= 0.5, "zoom {zoom}: the window opens at the top of the work area: {rect:?}");
        }
    }
}

/// A native palette that was never on the desktop opens no taller than the work area of the monitor that shows most of the
/// main window: on macOS in desktop points, where the other monitor has two pixels to a point, and at an interface zoom.
#[trial]
fn an_unsaved_native_palette_fits_the_monitor_of_the_main_window() {
    // Each case has the system, the pixels of a point of the tall monitor, the interface zoom and the main window's left edge.
    for (os, dense, zoom, left) in [(Os::Mac, 2, 1.0, 900.0), (Os::Linux, 1, 2.0, 550.0)] {
        let side = 1000 * dense;
        let monitors = vec![
            Monitor::new(MonitorKey::new("Tall", [side, side]), [0, 0], [side, side], dense as f32).with_work_px([0, 0], [side, side]),
            Monitor::new(MonitorKey::new("Low", [1000, 1000]), [1000, 0], [1000, 1000], 1.0).with_work_px([1000, 0], [1000, 600]),
        ];
        let mut dock = saved_palette_on(os, monitors, None, Vec2::new(300.0, 900.0) / zoom);
        dock.windows.root_env(RootEnv::new().scale(Scale::new(zoom)));
        dock.windows.root_info(info(true, Rect::from_min_size(Pos2::new(left, 10.0), Vec2::new(1000.0, 400.0) / zoom)));
        // The main window's place is measured at the zoom from the frame after the zoom is set.
        dock.windows.frame(vec![], vec![], |_| {});
        dock.frame(vec![]);
        let height = dock.builder.as_ref().and_then(|builder| builder.inner_size).expect("an opening size").y;
        let expected = 600.0 / zoom;
        assert!((height - expected).abs() <= 0.5, "{os:?} at zoom {zoom}: the palette is as tall as the low work area, {expected}: {height}");
    }
}

/// The OS window's height cap includes the title row and the strips and bodies of its capped groups. An uncapped open
/// group lifts the height cap while the width cap still applies.
#[trial]
fn a_native_palette_caps_its_height_only_while_all_open_groups_are_capped() {
    let column = Column::new(vec![Group::new(vec![1], 0), Group::new(vec![3], 0)]);
    let palette = Floating::new(101, column, FLOAT_AT);
    let mut dock = NativeDock::unopened(Os::Linux, Arc::new(FakeSystem::new()), palette, false, 0);
    dock.specs = Tracked::new(Specs { rights: Permissions::ALL, least: false, most: true, stepped: false, sized: false, fits: false });
    opened_palette(&mut dock);
    let sizes = DockSizes::of(&dock.windows.ctx);
    let expected = Vec2::new(PALETTE_MOST.x, sizes.window_chrome(false) + 2.0 * (sizes.open_strip() + PALETTE_MOST.y));
    let cap = |dock: &NativeDock| dock.builder.as_ref().and_then(|builder| builder.max_inner_size).expect("the window has a greatest size");
    let capped = cap(&dock);
    assert!((capped - expected).length() <= 0.5, "the capped groups give the OS window a greatest size of {expected:?}: {capped:?}");

    Arc::make_mut(&mut dock.workspace)
        .apply(Action::move_panel(2, Target::at(3, DockPlacement::group(true, None))), false, |_| Permissions::ALL)
        .expect("the uncapped group opens in the palette");
    let mut commanded = None;
    for _ in 0..3 {
        for command in dock.frame(vec![]).1 {
            if let ViewportCommand::MaxInnerSize(size) = command {
                commanded = Some(size);
            }
        }
    }
    let most = commanded.unwrap_or_else(|| cap(&dock));
    assert!(most.y >= SizeLimits::BOUND, "the OS window's height cap is lifted: {most:?}");
    assert!((most.x - PALETTE_MOST.x).abs() <= 0.5, "the OS window's width cap stays: {most:?}");
}

/// A collapsed native palette, as tall as its icons, and one whose group is minimized, as tall as its tab strip, keep the
/// place they were saved at, though the expanded height saved with it is lower than the palette's least.
#[trial]
fn a_low_native_palette_that_shows_no_body_keeps_its_place() {
    let key = MonitorKey::new("Display", [1600, 900]);
    for action in [Action::set_iconic(1, true), Action::set_minimized(1, true)] {
        let monitors = vec![Monitor::new(key.clone(), [0, 0], [1600, 900], 1.0).with_work_px([0, 0], [1600, 860])];
        let mut dock = saved_palette(monitors, Some((key.clone(), [200, 740])), Vec2::new(300.0, 100.0));
        Arc::make_mut(&mut dock.workspace).apply(action.clone(), false, |_| Permissions::ALL).expect("the palette takes the state");
        opened_palette(&mut dock);
        let recorded = dock.workspace.layout().floating[0].native.as_ref().and_then(|native| native.position_px);
        assert_eq!(recorded, Some([200, 740]), "{action:?}: the window keeps its place");
    }
}

/// While the main window is full screen, an OS window opened over it would cover it, so a float shows in the app
/// window instead, at its own rect there, and a drag of its title row moves it.
#[trial]
fn a_float_shows_and_moves_in_the_app_window_while_the_main_window_is_full_screen() {
    let windows = Windows::new();
    windows.root_info(ViewportInfo { fullscreen: Some(true), ..info(true, MAIN_AT) });
    windows.child_info(info(true, FLOAT_AT));
    let start = float().rect;
    let mut workspace = Arc::new(Workspace::new(Layout::new(None, vec![float()])));
    let mut child = false;
    let mut run = |workspace: &mut Arc<Workspace<u32>>, events: Vec<Event>| {
        let out = windows.frame(events, vec![], |ui| {
            let _ =
                DockArea::new("Native dock", Bind::bound(workspace), &Specs::with(Permissions::ALL), &mut Palettes, DockConfig::default()).show(ui);
        });
        child |= out.builders.iter().any(|(viewport, _)| *viewport != ViewportId::ROOT);
    };
    for _ in 0..3 {
        run(&mut workspace, vec![]);
    }
    let row = start.min + ROW_AT.to_vec2();
    let by = Vec2::new(60.0, 40.0);
    run(&mut workspace, vec![moved(row)]);
    run(&mut workspace, vec![press(row)]);
    for step in 1..=3 {
        run(&mut workspace, vec![moved(row + by * step as f32 / 3.0)]);
    }
    run(&mut workspace, vec![release(row + by)]);
    for _ in 0..2 {
        run(&mut workspace, vec![]);
    }
    assert!(!child, "no OS window opens over the full-screen window");
    let moved_to = workspace.layout().floating[0].rect.min;
    assert!(
        (moved_to - (start.min + by)).length() <= by.length() / 2.0,
        "the drag moved the float with the pointer: {moved_to:?} from {:?}",
        start.min
    );
}

#[trial]
fn an_in_app_resize_commits_when_a_tab_becomes_the_window_anchor() {
    let windows = Windows::new();
    windows.root_info(info(true, MAIN_AT));
    let palette = float();
    let (id, start) = (palette.id, palette.rect);
    let mut workspace = Arc::new(Workspace::new(Layout::new(Some(Node::tabs(vec![2], 0)), vec![palette])));
    let run = |workspace: &mut Arc<Workspace<u32>>, events| {
        let mut result = None;
        windows.frame(events, vec![], |ui| {
            let config = DockConfig::default().native_windows(false);
            result = Some(DockArea::new("Dock", Bind::bound(workspace), &Specs::with(Permissions::ALL), &mut Palettes, config).show(ui));
        });
        result.expect("the dock draws")
    };
    run(&mut workspace, vec![]);
    let out = run(&mut workspace, vec![]);
    let grip = out
        .sources
        .iter()
        .find(|source| matches!(source.kind, SourceKind::WindowResize(1, ResizeEdge::Right)))
        .expect("the window has a right resize grip")
        .rect
        .center();
    let end = grip + Vec2::new(48.0, 0.0);
    run(&mut workspace, vec![moved(grip)]);
    run(&mut workspace, vec![press(grip)]);
    run(&mut workspace, vec![moved(grip.lerp(end, 0.5))]);
    run(&mut workspace, vec![moved(end)]);
    assert!(workspace.layout().floating[0].rect.width() > start.width(), "the resize is in progress");
    Arc::make_mut(&mut workspace)
        .apply(Action::move_panel(2, Target::at(1, DockPlacement::tab(Some(1)))), false, |_| Permissions::ALL)
        .expect("a new tab joins the window first");
    let window = &workspace.layout().floating[0];
    assert_eq!(window.id, id);
    assert_eq!(window.panels().next(), Some(&2));
    let released = run(&mut workspace, vec![release(end)]);
    let commit = released.edit.iter().find_map(|event| match event {
        EditEvent::Commit { before: Mixed::Same(before), after, .. } => Some((before, after)),
        _ => None,
    });
    let (before, after) = commit.expect("releasing the resize commits the gesture");
    assert_eq!(before.layout().floating[0].rect, start, "undo restores the starting geometry");
    assert_eq!(before.layout().floating[0].panels().next(), Some(&2), "undo keeps the inserted tab");
    assert!(after.layout().floating[0].rect.width() > start.width(), "the commit keeps the resized width");
}

/// Palettes whose body is a veil over the window: a target inside the window that takes dropped files.
struct Veiled;

impl DockPanels<u32> for Veiled {
    fn body(&mut self, _: &u32, ui: &mut Ui, _: &mut BodyCx<'_>) {
        let _ = DropVeil::new("Drop").show_with_files(ui, |_, _| {});
    }
}

/// Files dropped on a native float's own OS window reach `DockAreaOutput::window_files` once, unless a target inside
/// that window took them. The main window, whose pass runs first, sees none of them, as the OS sends them only to the
/// window under the pointer: it must not end the drag of files over the float's window.
#[trial]
fn a_file_dropped_on_a_native_float_reaches_window_files_once() {
    let reached = |veiled: bool| {
        let windows = Windows::new();
        windows.root_info(info(true, ROOT_AT));
        windows.child_info(info(true, PALETTE_AT));
        let mut workspace = Arc::new(Workspace::new(Layout::new(None, vec![float()])));
        let mut frame = |hovered: Vec<HoveredFile>, dropped: Vec<String>| {
            let mut files = 0;
            windows.frame_with_files(vec![], vec![], FilesOver::Child, hovered, dropped, |ui| {
                let config = DockConfig::default();
                let shown = if veiled {
                    DockArea::new("Native dock", Bind::bound(&mut workspace), &Specs::with(Permissions::ALL), &mut Veiled, config).show(ui)
                } else {
                    DockArea::new("Native dock", Bind::bound(&mut workspace), &Specs::with(Permissions::ALL), &mut Palettes, config).show(ui)
                };
                files += shown.window_files.len();
            });
            files
        };
        for _ in 0..4 {
            frame(vec![], vec![]);
        }
        let mut total = frame(vec![HoveredFile::default()], vec![]);
        total += frame(vec![], vec!["a.png".to_owned()]);
        for _ in 0..2 {
            total += frame(vec![], vec![]);
        }
        total
    };
    assert_eq!(reached(false), 1, "a file no target took arrives once");
    assert_eq!(reached(true), 0, "a file a target in the window took does not");
}

/// Palettes whose body is a text field, which takes the keys of its window while it has focus. `at` is where it showed.
struct Fielded {
    text: String,
    at: Rc<Cell<Rect>>,
}

impl DockPanels<u32> for Fielded {
    fn body(&mut self, _: &u32, ui: &mut Ui, _: &mut BodyCx<'_>) {
        self.at.set(TextField::new("Name", Bind::bound(&mut self.text)).show(ui).response.rect);
    }
}

/// Palettes whose body is a combo box. `at` is where it showed.
struct Fonts {
    font: String,
    at: Rc<Cell<Rect>>,
}

impl DockPanels<u32> for Fonts {
    fn body(&mut self, panel: &u32, ui: &mut Ui, _: &mut BodyCx<'_>) {
        if *panel == 1 {
            let options = ["Arial", "Georgia"].map(|family| Entry::new(family.to_owned(), family));
            self.at.set(ComboBox::new("Font", Bind::bound(&mut self.font), &options).show(ui).edit.response.rect);
        }
    }
}

/// A field in a native float that has the focus only for the list of its arrow does not make the float the focused panel,
/// though the focus is in another window than the dock's; a click into its text does.
#[trial]
fn a_list_opened_with_the_arrow_in_a_native_float_reports_no_focused_panel() {
    let windows = Windows::new();
    windows.root_info(info(true, ROOT_AT));
    windows.child_info(info(true, PALETTE_AT));
    let mut workspace = Arc::new(Workspace::new(Layout::new(None, vec![float()])));
    let at = Rc::new(Cell::new(Rect::NOTHING));
    let mut panels = Fonts { font: "Arial".to_owned(), at: at.clone() };
    let mut focused_after = |events: Vec<Event>| {
        let mut focused = Vec::new();
        for event in events.into_iter().map(Some).chain([None, None]) {
            windows.frame(vec![], event.into_iter().collect(), |ui| {
                let config = DockConfig::default().native_windows(true);
                let shown = DockArea::new("Native dock", Bind::bound(&mut workspace), &Specs::with(Permissions::ALL), &mut panels, config).show(ui);
                focused.push(shown.focused);
            });
        }
        focused
    };
    focused_after(vec![]);
    let field = at.get();
    let click = |at: Pos2| vec![moved(at), press(at), release(at)];
    let opening = focused_after(click(Pos2::new(field.right() - 8.0, field.center().y)));
    assert!(opening.iter().all(Option::is_none), "in every pass while the list opens: {opening:?}");
    let entered = focused_after(click(Pos2::new(field.left() + 20.0, field.center().y)));
    assert_eq!(entered.last(), Some(&Some(1)), "after a click into the text");
}

/// A key pressed in a native float's own OS window that nothing there took reaches `DockAreaOutput::forwarded_events`, with the
/// modifiers held in that window, so an app can run its shortcuts from its main window's input while the float has the
/// focus; the same key is the field's own while a text field in that window has focus, and is not forwarded.
#[trial]
fn a_key_nothing_took_in_a_native_float_is_forwarded_unless_a_field_in_it_has_focus() {
    let windows = Windows::new();
    windows.root_info(info(true, ROOT_AT));
    windows.child_info(info(true, PALETTE_AT));
    let mut workspace = Arc::new(Workspace::new(Layout::new(None, vec![float()])));
    let at = Rc::new(Cell::new(Rect::NOTHING));
    let mut panels = Fielded { text: String::new(), at: at.clone() };
    let mut frame = |child: Vec<Event>| {
        let mut forwarded = (Vec::new(), None);
        windows.frame(vec![], child, |ui| {
            let config = DockConfig::default().native_windows(true);
            let shown = DockArea::new("Native dock", Bind::bound(&mut workspace), &Specs::with(Permissions::ALL), &mut panels, config).show(ui);
            forwarded = (shown.forwarded_events, shown.forwarded_modifiers);
        });
        forwarded
    };
    for _ in 0..5 {
        frame(vec![]);
    }
    let saved = key_press(Key::S, Modifiers::COMMAND);
    let is_saved = |event: &Event| matches!(event, Event::Key { key: Key::S, pressed: true, .. });

    // Nothing in the window has focus: the key is left to the app, with the modifiers held.
    windows.child_modifiers(Modifiers::COMMAND);
    let (keys, modifiers) = frame(vec![saved.clone()]);
    windows.child_modifiers(Modifiers::NONE);
    assert!(keys.iter().any(is_saved), "the key nothing took is forwarded: {keys:?}");
    assert_eq!(modifiers, Some(Modifiers::COMMAND), "with the modifiers held in the window");
    assert!(frame(vec![]).0.is_empty(), "a pass with no key forwards none");

    // A click focuses the field: its keys are its own.
    let field = at.get().center();
    for events in [vec![moved(field)], vec![press(field)], vec![release(field)], vec![]] {
        frame(events);
    }
    windows.child_modifiers(Modifiers::COMMAND);
    let (keys, modifiers) = frame(vec![saved, Event::Text("s".to_owned())]);
    windows.child_modifiers(Modifiers::NONE);
    assert!(keys.is_empty(), "no key is forwarded while a field in the window has focus: {keys:?}");
    assert_eq!(modifiers, None);
}

/// A key the app's command fired for in a native float's own OS window is the command's while it is held: neither the
/// press nor its auto-repeats in later passes nor its release are forwarded, whether the repeats run the command again
/// (`RootEnv::shortcuts_repeat` on) or not. A key no command is bound to is forwarded with its repeats.
#[trial]
fn a_held_key_a_command_fired_for_in_a_native_float_forwards_none_of_its_repeats() {
    for repeats in [false, true] {
        let windows = Windows::new();
        windows.root_info(info(true, ROOT_AT));
        windows.child_info(info(true, PALETTE_AT));
        let mut root = RootEnv::new();
        root.shortcuts_repeat = repeats;
        windows.root_env(root);
        let binding = Binding::parse("F1").expect("the trial's chord parses");
        let help = CommandDef::new("nativeKeysTrial.help", "Help", Scope::app()).with_default(binding);
        let catalog = AppCatalog::new(vec![help], 1).expect("the trial's catalog is valid");
        windows.commands(CommandInput::new().catalog(catalog));
        let mut workspace = Arc::new(Workspace::new(Layout::new(None, vec![float()])));
        let fired = std::cell::RefCell::new(Vec::new());
        let mut frame = |child: Vec<Event>| {
            let mut forwarded = Vec::new();
            windows.frame(vec![], child, |ui| {
                let config = DockConfig::default().native_windows(true);
                forwarded = DockArea::new("Native dock", Bind::bound(&mut workspace), &Specs::with(Permissions::ALL), &mut Palettes, config)
                    .show(ui)
                    .forwarded_events;
            });
            fired.borrow_mut().extend(take_output(&windows.ctx).fired.into_iter().map(|fired| fired.phase));
            forwarded
        };
        for _ in 0..5 {
            frame(vec![]);
        }
        fired.borrow_mut().clear();
        let keys_of = |events: &[Event]| -> Vec<(Key, bool, bool)> {
            events
                .iter()
                .filter_map(|event| if let Event::Key { key, pressed, repeat, .. } = event { Some((*key, *pressed, *repeat)) } else { None })
                .collect()
        };

        let none: Vec<(Key, bool, bool)> = Vec::new();
        assert_eq!(keys_of(&frame(vec![key_press(Key::F1, Modifiers::NONE)])), none, "repeats {repeats}: the press the command fired for is its own");
        assert_eq!(keys_of(&frame(vec![key_repeat(Key::F1, Modifiers::NONE)])), none, "repeats {repeats}: so is its repeat in a later pass");
        assert_eq!(keys_of(&frame(vec![key_repeat(Key::F1, Modifiers::NONE)])), none, "repeats {repeats}: and the next one");
        assert_eq!(keys_of(&frame(vec![key_release(Key::F1, Modifiers::NONE)])), none, "repeats {repeats}: and its release");
        let ran = if repeats { vec![FirePhase::Press, FirePhase::Repeat, FirePhase::Repeat] } else { vec![FirePhase::Press] };
        assert_eq!(*fired.borrow(), ran, "repeats {repeats}: the command ran at the press, and again at each repeat only with repeats on");

        assert_eq!(
            keys_of(&frame(vec![key_press(Key::F4, Modifiers::NONE)])),
            [(Key::F4, true, false)],
            "repeats {repeats}: an unbound key is forwarded"
        );
        assert_eq!(keys_of(&frame(vec![key_repeat(Key::F4, Modifiers::NONE)])), [(Key::F4, true, true)], "repeats {repeats}: with its repeats");
        assert_eq!(keys_of(&frame(vec![key_release(Key::F4, Modifiers::NONE)])), [(Key::F4, false, false)], "repeats {repeats}: and its release");
    }
}

/// The hold of a key a command fired for in a native float's own OS window ends at the key's release wherever it lands:
/// released in the main window, it leaves the float's next press and release of that key (with Shift, which no command
/// is bound to) forwarded, as they are no command's.
#[trial]
fn a_key_a_command_fired_for_in_a_native_float_and_released_elsewhere_forwards_its_next_press_and_release() {
    let windows = Windows::new();
    windows.root_info(info(true, ROOT_AT));
    windows.child_info(info(true, PALETTE_AT));
    let binding = Binding::parse("F1").expect("the trial's chord parses");
    let help = CommandDef::new("nativeKeysTrial.help", "Help", Scope::app()).with_default(binding);
    let catalog = AppCatalog::new(vec![help], 1).expect("the trial's catalog is valid");
    windows.commands(CommandInput::new().catalog(catalog));
    let mut workspace = Arc::new(Workspace::new(Layout::new(None, vec![float()])));
    let mut frame = |root: Vec<Event>, child: Vec<Event>| {
        let mut forwarded = Vec::new();
        windows.frame(root, child, |ui| {
            let config = DockConfig::default().native_windows(true);
            forwarded = DockArea::new("Native dock", Bind::bound(&mut workspace), &Specs::with(Permissions::ALL), &mut Palettes, config)
                .show(ui)
                .forwarded_events;
        });
        let fired = take_output(&windows.ctx).fired.len();
        // The key and whether it went down: egui may still count the key down in the float, and read its next press as
        // a repeat.
        let keys: Vec<(Key, bool)> =
            forwarded.iter().filter_map(|event| if let Event::Key { key, pressed, .. } = event { Some((*key, *pressed)) } else { None }).collect();
        (keys, fired)
    };
    for _ in 0..5 {
        frame(vec![], vec![]);
    }
    take_output(&windows.ctx);

    let none: Vec<(Key, bool)> = Vec::new();
    assert_eq!(frame(vec![], vec![key_press(Key::F1, Modifiers::NONE)]), (none.clone(), 1), "the command fires, and its press is its own");
    frame(vec![key_release(Key::F1, Modifiers::NONE)], vec![]);
    assert_eq!(
        frame(vec![], vec![key_press(Key::F1, Modifiers::SHIFT)]),
        (vec![(Key::F1, true)], 0),
        "the release in the main window ended the hold: the next press of the key is forwarded"
    );
    assert_eq!(frame(vec![], vec![key_release(Key::F1, Modifiers::SHIFT)]), (vec![(Key::F1, false)], 0), "and so is its release");
}

/// A clipboard chord no command takes in a native float's own OS window is forwarded as its clipboard event in its place
/// among the window's other leftover events: a Paste and a typed text in one pass are forwarded in the order they
/// arrived, whichever comes first.
#[trial]
fn a_paste_and_a_text_in_one_pass_of_a_native_float_are_forwarded_in_their_order() {
    let windows = Windows::new();
    windows.root_info(info(true, ROOT_AT));
    windows.child_info(info(true, PALETTE_AT));
    // No command takes the paste chord, so the paste is the app's to read.
    let mut unbound = craft_keymap::Overrides::new();
    unbound.insert(EditCommands::Paste.id(), Vec::new());
    windows.commands(CommandInput::new().overrides(Arc::new(unbound)));
    let mut workspace = Arc::new(Workspace::new(Layout::new(None, vec![float()])));
    let mut frame = |child: Vec<Event>| {
        let mut forwarded = Vec::new();
        windows.frame(vec![], child, |ui| {
            let config = DockConfig::default().native_windows(true);
            forwarded = DockArea::new("Native dock", Bind::bound(&mut workspace), &Specs::with(Permissions::ALL), &mut Palettes, config)
                .show(ui)
                .forwarded_events;
        });
        forwarded
    };
    for _ in 0..5 {
        frame(vec![]);
    }
    let (paste, text) = (Event::Paste("pasted".to_owned()), Event::Text("ab".to_owned()));
    assert_eq!(frame(vec![paste.clone(), text.clone()]), [paste.clone(), text.clone()], "the paste, then the text");
    assert_eq!(frame(vec![text.clone(), paste.clone()]), [text, paste], "the text, then the paste");
}

/// Two native floats' own OS windows in one pass: each window's events reach `DockAreaOutput::window_events` in a batch
/// of its own, with the modifiers held in that window, in the order the windows were drawn. A clipboard event carries
/// no modifiers of its own, so a host that reads both floats' input in one pass cannot tell their chords apart unless
/// each window's modifiers come with its own events.
#[trial]
fn two_native_floats_forward_a_batch_each_with_the_modifiers_held_in_its_window() {
    let windows = Windows::new();
    windows.root_info(info(true, ROOT_AT));
    windows.child_info(info(true, FLOAT_AT));
    // No command takes the paste chord, so each window's paste is the app's to read.
    let mut unbound = craft_keymap::Overrides::new();
    unbound.insert(EditCommands::Paste.id(), Vec::new());
    windows.commands(CommandInput::new().overrides(Arc::new(unbound)));
    let (first, second) = (1, 2);
    // Both windows take the facts the trial gives them, so they ask for the same rect and the frame settles.
    let at = Rect::from_min_size(Pos2::new(40.0, 40.0), FLOAT_AT.size());
    let layout = Layout::new(None, vec![Floating::single(110, vec![first], 0, at), Floating::single(111, vec![second], 0, at)]);
    let mut workspace = Arc::new(Workspace::new(layout));
    let mut frame = |child: Vec<Event>| {
        let mut opened: Vec<(u32, ViewportId)> = Vec::new();
        let mut batches: Vec<(u32, Modifiers, Vec<Event>)> = Vec::new();
        windows.frame(vec![], child, |ui| {
            let config = DockConfig::default().native_windows(true);
            let shown = DockArea::new("Native dock", Bind::bound(&mut workspace), &Specs::with(Permissions::ALL), &mut Palettes, config).show(ui);
            opened = shown.windows;
            batches = shown.window_events.into_iter().map(|window| (window.panel, window.modifiers, window.events)).collect();
        });
        (opened, batches)
    };
    for _ in 0..5 {
        frame(vec![]);
    }
    let (opened, batches) = frame(vec![]);
    assert!(batches.is_empty(), "a pass with no key forwards none");
    let viewport =
        |panel: u32| opened.iter().find(|(named, _)| *named == panel).map(|(_, viewport)| *viewport).expect("the float has a window of its own");
    let (upper, lower) = (viewport(first), viewport(second));
    assert_ne!(upper, lower, "each float has a window of its own");

    // Each window's passed events carry the modifiers held in it: a clipboard event has none of its own to read.
    windows.send(upper, vec![Event::ModifiersChanged(Modifiers::SHIFT), Event::Paste("upper".to_owned())]);
    windows.send(lower, vec![Event::ModifiersChanged(Modifiers::NONE), Event::Paste("lower".to_owned())]);
    let (_, batches) = frame(vec![]);
    assert_eq!(
        batches,
        [(first, Modifiers::SHIFT, vec![Event::Paste("upper".to_owned())]), (second, Modifiers::NONE, vec![Event::Paste("lower".to_owned())]),],
        "each window's batch keeps the modifiers held in it, in the order the windows were drawn"
    );

    // The other way round: the last window's modifiers are not the first window's.
    windows.send(upper, vec![Event::ModifiersChanged(Modifiers::NONE), Event::Paste("upper".to_owned())]);
    windows.send(lower, vec![Event::ModifiersChanged(Modifiers::SHIFT), Event::Paste("lower".to_owned())]);
    let (_, batches) = frame(vec![]);
    assert_eq!(
        batches,
        [(first, Modifiers::NONE, vec![Event::Paste("upper".to_owned())]), (second, Modifiers::SHIFT, vec![Event::Paste("lower".to_owned())]),],
        "a host reads each window's modifiers with its events, whichever window holds what"
    );
}

/// Palettes that record where each group showed, by its panels, in the window it showed in.
#[derive(Default)]
struct GroupRects(Vec<(Vec<u32>, Rect)>);

impl DockPanels<u32> for GroupRects {
    fn body(&mut self, _: &u32, _: &mut Ui, _: &mut BodyCx<'_>) {}

    fn group_view(&mut self, panels: &[u32], _: usize, _: &mut Ui, at: GroupAt, _: &mut BodyCx<'_>) -> Option<f32> {
        if let GroupAt::Show(rect) = at {
            self.0.retain(|(shown, _)| shown != panels);
            self.0.push((panels.to_vec(), rect));
        }
        None
    }
}

/// A file dropped on a native float of two groups names the shown panel of the group under the drop, once.
#[trial]
fn a_file_dropped_on_a_native_float_names_the_group_under_it() {
    let dropped_on = |lower: bool| {
        let windows = Windows::new();
        windows.root_info(info(true, ROOT_AT));
        windows.child_info(info(true, PALETTE_AT));
        let column = Column::new(vec![Group::new(vec![1], 0), Group::new(vec![2], 0)]);
        let mut workspace = Arc::new(Workspace::new(Layout::new(None, vec![Floating::new(105, column, PALETTE_AT)])));
        let mut panels = GroupRects::default();
        let specs = Specs::with(Permissions::ALL);
        let mut frame = |child: Vec<Event>, hovered: Vec<HoveredFile>, dropped: Vec<String>, panels: &mut GroupRects| {
            let mut reached = Vec::new();
            windows.frame_with_files(vec![], child, FilesOver::Child, hovered, dropped, |ui| {
                let area = DockArea::new("Native dock", Bind::bound(&mut workspace), &specs, panels, DockConfig::default());
                reached.extend(area.show(ui).window_files.into_iter().map(|files| files.panel));
            });
            reached
        };
        for _ in 0..4 {
            frame(vec![], vec![], vec![], &mut panels);
        }
        let group = |panel: u32| panels.0.iter().find(|(shown, _)| shown == &[panel]).map(|(_, rect)| *rect).expect("the group showed");
        let at = group(if lower { 2 } else { 1 }).center();
        let mut reached = frame(vec![moved(at)], vec![HoveredFile::default()], vec![], &mut panels);
        reached.extend(frame(vec![moved(at)], vec![], vec!["a.png".to_owned()], &mut panels));
        for _ in 0..2 {
            reached.extend(frame(vec![moved(at)], vec![], vec![], &mut panels));
        }
        reached
    };
    assert_eq!(dropped_on(true), vec![2], "a drop on the lower group names its panel once");
    assert_eq!(dropped_on(false), vec![1], "a drop on the upper group names its panel once");
}

/// A palette whose panel holds an Opacity field, then reads the keys its OS window's pass left, as an app passes a
/// panel window's leftover Enter and Escape on to its main window: how many of each it read.
#[derive(Default)]
struct FieldPalette {
    opacity: Option<f64>,
    submits: usize,
    cancels: usize,
}

impl DockPanels<u32> for FieldPalette {
    fn body(&mut self, _: &u32, ui: &mut Ui, _: &mut BodyCx<'_>) {
        NumberField::new("Opacity", Bind::bound(&mut self.opacity)).show(ui);
        if ui.ctx().viewport_id() != ViewportId::ROOT {
            self.submits += usize::from(keys::with_window_intents(ui.ctx(), false, |window| window.take(Intent::Submit)));
            self.cancels += usize::from(keys::with_window_intents(ui.ctx(), false, |window| window.take(Intent::Cancel)));
        }
    }
}

/// Enter and Escape in a field of a native palette are the field's, with `RootEnv::escape_leaves_fields` off or on:
/// neither reaches the palette window's leftover keys. A press on the field once it has the focus, which egui gives the
/// field's text widget, is no press on the group's empty body, which would hand the focus to the panel's tab. Once
/// Escape has taken the focus from the field, Enter is the window's.
#[trial]
fn enter_and_escape_in_a_native_palettes_field_stay_the_fields() {
    for leaves in [false, true] {
        let windows = Windows::new();
        windows.root_info(info(true, ROOT_AT));
        windows.child_info(info(true, PALETTE_AT));
        let mut root = RootEnv::new();
        root.escape_leaves_fields = leaves;
        windows.root_env(root);
        let mut workspace = Arc::new(Workspace::new(Layout::new(None, vec![float()])));
        let mut palette = FieldPalette { opacity: Some(50.0), ..FieldPalette::default() };
        let mut frame = |palette: &mut FieldPalette, child: Vec<Event>| {
            windows.frame(vec![], child, |ui| {
                let _ =
                    DockArea::new("Native dock", Bind::bound(&mut workspace), &Specs::with(Permissions::ALL), &mut *palette, DockConfig::default())
                        .show(ui);
            })
        };
        let mut out = frame(&mut palette, vec![]);
        for _ in 0..3 {
            out = frame(&mut palette, vec![]);
        }
        let child = out.trees.iter().find(|(viewport, _)| *viewport != ViewportId::ROOT).expect("the palette has an OS window");
        let tree = &child.1;
        let field = tree
            .keys()
            .into_iter()
            .find(|key| tree.name_of(*key) == Some("Opacity") && tree.role_of(*key) != Some(Role::LABEL))
            .and_then(|key| tree.bounds_of(key))
            .expect("the palette shows the field")
            .center();
        for key in [Key::Enter, Key::Escape] {
            for events in [vec![moved(field), press(field)], vec![release(field)], vec![], vec![]] {
                frame(&mut palette, events);
            }
            for events in [vec![key_press(key, Modifiers::NONE)], vec![key_release(key, Modifiers::NONE)], vec![], vec![]] {
                frame(&mut palette, events);
            }
            assert_eq!((palette.submits, palette.cancels), (0, 0), "leaves {leaves}: {key:?} in the field is the field's");
        }
        if leaves {
            for events in [vec![key_press(Key::Enter, Modifiers::NONE)], vec![key_release(Key::Enter, Modifiers::NONE)], vec![]] {
                frame(&mut palette, events);
            }
            assert_eq!(palette.submits, 1, "an Enter after Escape left the field is the window's");
        }
    }
}

/// What panel 1's body holds that takes an Escape pressed in its window.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Taker {
    Nothing,
    /// A field, which a click focuses.
    Field,
    /// A button whose context menu a secondary click opens.
    Menu,
    /// App code that reads the window's leftover Escape.
    App,
}

/// Panels of which panel 1 holds `taker`.
struct EscapePalette {
    taker: Taker,
    opacity: Option<f64>,
}

impl DockPanels<u32> for EscapePalette {
    fn body(&mut self, panel: &u32, ui: &mut Ui, _: &mut BodyCx<'_>) {
        match self.taker {
            _ if *panel != 1 => {}
            Taker::Nothing => {}
            Taker::Field => {
                NumberField::new("Opacity", Bind::bound(&mut self.opacity)).show(ui);
            }
            Taker::Menu => {
                let target = Button::new("Target").show(ui);
                let _ = Menu::context("Target menu", &target).show(ui, |ui, _| {
                    MenuItem::new("Row").show(ui);
                });
            }
            Taker::App => {
                keys::with_window_intents(ui.ctx(), false, |window| window.take(Intent::Cancel));
            }
        }
    }
}

/// An Escape pressed in a native palette that holds `taker`, with the field focused or the menu open: how many of the
/// main window's Cancels two readers found that the app runs before its dock, one after the other.
fn main_window_cancels(taker: Taker) -> (usize, usize) {
    let mut dock = NativeDock::on(Os::Windows, Arc::new(FakeSystem::new()));
    let palette = dock.palette.expect("the palette's window opened");
    let mut panels = EscapePalette { taker, opacity: Some(50.0) };
    let mut read = (0, 0);
    let mut frame = |child: Vec<Event>| {
        dock.windows.frame(vec![], child, |ui| {
            let cancel = |ui: &Ui| usize::from(keys::with_window_intents(ui.ctx(), false, |window| window.take(Intent::Cancel)));
            read.0 += cancel(ui);
            read.1 += cancel(ui);
            let _ = DockArea::new("Native dock", Bind::bound(&mut dock.workspace), &dock.specs, &mut panels, DockConfig::default()).show(ui);
        })
    };
    frame(vec![]);
    let out = frame(vec![]);
    let at = |name: &str| {
        let tree = tree_of_viewport(&out, palette);
        let part = tree.keys().into_iter().find(|key| tree.name_of(*key) == Some(name) && tree.role_of(*key) != Some(Role::LABEL));
        part.and_then(|key| tree.bounds_of(key)).expect("the palette shows it").center()
    };
    let opened = match taker {
        Taker::Field => {
            let field = at("Opacity");
            vec![vec![moved(field), press(field)], vec![release(field)]]
        }
        Taker::Menu => {
            let target = at("Target");
            vec![vec![moved(target)], vec![secondary(target, true)], vec![secondary(target, false)]]
        }
        Taker::Nothing | Taker::App => vec![],
    };
    let escape = [vec![key_press(Key::Escape, Modifiers::NONE)], vec![key_release(Key::Escape, Modifiers::NONE)], vec![], vec![]];
    for events in opened.into_iter().chain([vec![], vec![]]).chain(escape) {
        frame(events);
    }
    read
}

/// An Escape that nothing in a native palette takes is the main window's Cancel, once: the app reads it where it reads
/// the main window's own, and the read takes it.
#[trial]
fn an_escape_nothing_in_a_native_palette_takes_is_the_main_windows_cancel_once() {
    assert_eq!(main_window_cancels(Taker::Nothing), (1, 0), "the first read finds the Escape, the second nothing");
}

/// An Escape in a native palette that a focused field, an open menu or the app's own code there takes or keeps never
/// reaches the main window.
#[trial]
fn an_escape_taken_in_a_native_palette_never_reaches_the_main_window() {
    for taker in [Taker::Field, Taker::Menu, Taker::App] {
        assert_eq!(main_window_cancels(taker), (0, 0), "{taker:?}: the Escape stays in the palette's window");
    }
}

/// A palette float made in the app window.
fn float() -> Floating<u32> {
    Floating::single(104, vec![1], 0, Rect::from_min_size(Pos2::new(40.0, 40.0), Vec2::new(300.0, 200.0)))
}

fn info(focused: bool, rect: Rect) -> ViewportInfo {
    scaled(focused, rect, 1.0)
}

/// The facts of a window at `rect` on a display of `pixels_per_point`.
fn scaled(focused: bool, rect: Rect, pixels_per_point: f32) -> ViewportInfo {
    ViewportInfo {
        focused: Some(focused),
        inner_rect: Some(rect),
        outer_rect: Some(rect),
        native_pixels_per_point: Some(pixels_per_point),
        ..ViewportInfo::default()
    }
}

/// How far down panel 1's body the context menu's target sits, and the menu's rows: in the native palette at
/// `FLOAT_AT`, the pointer on the target has about 300 points above it and below it in the windows' span, and the
/// menu is taller than either and shorter than the span.
const CONTEXT_DROP: f32 = 220.0;
const CONTEXT_ROWS: usize = 18;

/// A palette whose panel 1 holds a button with a context menu of `CONTEXT_ROWS` rows.
struct ContextTarget;

impl DockPanels<u32> for ContextTarget {
    fn body(&mut self, panel: &u32, ui: &mut Ui, _: &mut BodyCx<'_>) {
        if *panel != 1 {
            return;
        }
        ui.add_space(CONTEXT_DROP);
        let target = Button::new("Target").show(ui);
        let _ = Menu::context("Target menu", &target).show(ui, |ui, _| {
            for at in 0..CONTEXT_ROWS {
                MenuItem::new(format!("Row {at}")).show(ui);
            }
        });
    }
}

/// A context menu opened in a native palette shows in a popup OS window; too tall for the room on either side of the
/// pointer but not for the room the popup has, it covers the pointer and shows every row, as it does in the main window.
#[trial]
fn a_context_menu_from_a_native_palette_too_tall_for_either_side_covers_the_pointer_in_its_popup_window() {
    let mut dock = NativeDock::on(Os::Windows, Arc::new(FakeSystem::new()));
    dock.windows.root_info(scaled(true, MAIN_AT, COLLAPSED_SCALE));
    let mut at = FLOAT_AT;
    dock.windows.child_info(scaled(true, at, COLLAPSED_SCALE));
    let mut panels = ContextTarget;
    let out = collapsed_frame(&mut dock, &mut panels, &mut at, vec![], vec![]);
    let palette = dock.palette.expect("the palette's window opened");
    let target = node_rect(tree_of_viewport(&out, palette), "Target", Role::BUTTON).expect("the palette shows the target").center();
    for events in [vec![moved(target)], vec![secondary(target, true)], vec![secondary(target, false)]] {
        collapsed_frame(&mut dock, &mut panels, &mut at, vec![], events);
    }
    let mut out = collapsed_frame(&mut dock, &mut panels, &mut at, vec![], vec![]);
    for _ in 0..4 {
        out = collapsed_frame(&mut dock, &mut panels, &mut at, vec![], vec![]);
    }
    let menu = popups(&dock, &out)
        .into_iter()
        .find(|viewport| !tree_of_viewport(&out, *viewport).with_role(Role::MENU).is_empty())
        .expect("the menu shows in a popup window");
    let rect = window_rect(&dock, menu);
    let pointer = at.min + target.to_vec2();
    let room = MAIN_AT.union(at);
    assert!(
        rect.height() > pointer.y - room.top() && rect.height() > room.bottom() - pointer.y,
        "the menu {rect:?} fits on neither side of {pointer:?}"
    );
    assert!(room.contains_rect(rect.shrink(0.5)), "the menu {rect:?} stays inside the windows' span {room:?}");
    assert!(rect.contains(pointer), "the menu {rect:?} covers the pointer at {pointer:?}");
    let tree = tree_of_viewport(&out, menu);
    let window = Rect::from_min_size(Pos2::ZERO, rect.size()).expand(FIT_ROUNDING);
    for row in [0, CONTEXT_ROWS - 1] {
        let shown = node_rect(tree, &format!("Row {row}"), Role::MENU_ITEM).unwrap_or_else(|| panic!("row {row} shows"));
        assert!(window.contains_rect(shown), "row {row} {shown:?} lies whole in the menu's window {window:?}");
    }
}

/// Opens the menu a secondary click at `at`, a point of the palette's window, asks for; returns its popup window.
fn open_menu(dock: &mut NativeDock, rect: &mut Rect, at: Pos2) -> ViewportId {
    for events in [vec![moved(at)], vec![secondary(at, true)], vec![secondary(at, false)], vec![], vec![]] {
        collapsed_frame(dock, &mut Palettes, rect, vec![], events);
    }
    let out = collapsed_frame(dock, &mut Palettes, rect, vec![], vec![]);
    let opened = popups(dock, &out).into_iter().find(|viewport| !tree_of_viewport(&out, *viewport).with_role(Role::MENU).is_empty());
    opened.expect("the menu shows in a popup window")
}

/// The arrow keys move the focus in a native palette's tab menu, and Enter runs the row they reach: Dock Panel, which
/// is not the first row, docks the panel. Opened again after Escape, the menu starts as it opened first.
#[trial]
fn the_arrow_keys_reach_a_row_of_a_native_palettes_tab_menu() {
    let mut dock = NativeDock::on(Os::Windows, Arc::new(FakeSystem::new()));
    let mut at = FLOAT_AT;
    dock.windows.root_info(scaled(true, MAIN_AT, COLLAPSED_SCALE));
    dock.windows.child_info(scaled(true, at, COLLAPSED_SCALE));
    let out = collapsed_frame(&mut dock, &mut Palettes, &mut at, vec![], vec![]);
    let palette = dock.palette.expect("the palette's window opened");
    let tab = node_rect(tree_of_viewport(&out, palette), PALETTE_TITLE, Role::TAB).expect("the palette shows the panel's tab").center();
    // A key in the menu's window, and the row focused in the frame after it.
    let key = |dock: &mut NativeDock, at: &mut Rect, menu: ViewportId, key: Key| -> Option<String> {
        dock.windows.send(menu, vec![key_press(key, Modifiers::NONE)]);
        collapsed_frame(dock, &mut Palettes, at, vec![], vec![]);
        dock.windows.send(menu, vec![key_release(key, Modifiers::NONE)]);
        collapsed_frame(dock, &mut Palettes, at, vec![], vec![]);
        let out = collapsed_frame(dock, &mut Palettes, at, vec![], vec![]);
        let tree = &out.trees.iter().find(|(shown, _)| *shown == menu)?.1;
        tree.name_of(focused_key(tree)).map(str::to_owned)
    };
    let menu = open_menu(&mut dock, &mut at, tab);
    let first = key(&mut dock, &mut at, menu, Key::ArrowDown);
    let second = key(&mut dock, &mut at, menu, Key::ArrowDown);
    assert_ne!(first, second, "the second arrow moves the focus on");
    key(&mut dock, &mut at, menu, Key::Escape);
    for _ in 0..30 {
        collapsed_frame(&mut dock, &mut Palettes, &mut at, vec![], vec![]);
    }
    let out = collapsed_frame(&mut dock, &mut Palettes, &mut at, vec![], vec![]);
    assert!(!popups(&dock, &out).contains(&menu), "Escape closed the menu");
    let menu = open_menu(&mut dock, &mut at, tab);
    let mut row = key(&mut dock, &mut at, menu, Key::ArrowDown);
    assert_eq!(row, first, "the menu starts at the same row again");
    for _ in 0..4 {
        if row.as_deref() == Some("Dock Panel") {
            break;
        }
        row = key(&mut dock, &mut at, menu, Key::ArrowDown);
    }
    key(&mut dock, &mut at, menu, Key::Enter);
    let layout = dock.workspace.layout();
    assert!(layout.floating.is_empty(), "Enter ran {row:?}, which docks the panel: {layout:?}");
}

/// The menu a secondary click on a native palette's title row hangs at the pointer stays there while the pointer
/// leaves the palette for the menu's window and comes back, and hangs at the new place of a second secondary click.
#[trial]
fn a_native_palettes_title_row_menu_stays_where_it_opened() {
    let mut dock = NativeDock::on(Os::Windows, Arc::new(FakeSystem::new()));
    let mut at = FLOAT_AT;
    dock.windows.root_info(scaled(true, MAIN_AT, COLLAPSED_SCALE));
    dock.windows.child_info(scaled(true, at, COLLAPSED_SCALE));
    let menu = open_menu(&mut dock, &mut at, ROW_AT);
    let opened = window_rect(&dock, menu);
    for events in [vec![gone()], vec![], vec![moved(ROW_AT + Vec2::new(-60.0, 80.0))], vec![]] {
        collapsed_frame(&mut dock, &mut Palettes, &mut at, vec![], events);
        assert_eq!(window_rect(&dock, menu), opened, "the menu stays where it opened");
    }
    let menu = open_menu(&mut dock, &mut at, ROW_AT - Vec2::new(40.0, 0.0));
    let moved = window_rect(&dock, menu);
    assert!(moved.min.x < opened.min.x - 1.0, "it hangs at the second click: {moved:?}, first {opened:?}");
}

/// Palette panels whose body holds a select over One to Four, the picked one kept between frames. The panel has a
/// version, as an app's panels have, so its column repaints its last run while nothing reaches it.
struct SelectPalette(u8);

impl DockPanels<u32> for SelectPalette {
    fn content(&self, _: &u32) -> Option<u64> {
        Some(u64::from(self.0))
    }

    fn body(&mut self, _: &u32, ui: &mut Ui, _: &mut BodyCx<'_>) {
        let entries = [Entry::new(1u8, "One"), Entry::new(2u8, "Two"), Entry::new(3u8, "Three"), Entry::new(4u8, "Four")];
        Select::new("Blend", Bind::bound(&mut self.0), &entries).show(ui);
    }
}

/// A click on an entry of a select's list in a native palette picks it. The list shows in a popup OS window of its
/// own, whose pass runs inside the palette's: while nothing reaches the palette's window its column, which has a
/// version, would repaint its last run, which shows no popup window, so the window closed and the click on the entry
/// was lost (photocraft#17190).
#[trial]
fn a_click_on_an_entry_of_a_selects_list_in_a_native_palette_picks_it() {
    let mut dock = NativeDock::on(Os::Windows, Arc::new(FakeSystem::new()));
    let mut at = FLOAT_AT;
    dock.windows.root_info(scaled(true, MAIN_AT, COLLAPSED_SCALE));
    dock.windows.child_info(scaled(true, at, COLLAPSED_SCALE));
    let mut panels = SelectPalette(1);
    let out = collapsed_frame(&mut dock, &mut panels, &mut at, vec![], vec![]);
    let palette = dock.palette.expect("the palette's window opened");
    let field = node_rect(tree_of_viewport(&out, palette), "Blend", Role::COMBO_BOX).expect("the palette shows the select").center();
    // The pointer opens the list and leaves the palette's window for it.
    for events in [vec![moved(field)], vec![press(field)], vec![release(field)], vec![gone()]] {
        collapsed_frame(&mut dock, &mut panels, &mut at, vec![], events);
    }
    let mut out = collapsed_frame(&mut dock, &mut panels, &mut at, vec![], vec![]);
    for _ in 0..4 {
        out = collapsed_frame(&mut dock, &mut panels, &mut at, vec![], vec![]);
    }
    let list = popups(&dock, &out)
        .into_iter()
        .find(|viewport| !tree_of_viewport(&out, *viewport).keys().is_empty())
        .expect("the list shows in a popup window");
    let tree = tree_of_viewport(&out, list);
    let row = tree
        .keys()
        .into_iter()
        .find(|key| tree.name_of(*key) == Some("Three"))
        .and_then(|key| tree.bounds_of(key))
        .expect("the list shows the entry Three")
        .center();
    assert_eq!(panels.0, 1, "opening the list picks nothing");
    for events in [vec![moved(row)], vec![press(row)], vec![release(row)]] {
        dock.windows.send(list, events);
        collapsed_frame(&mut dock, &mut panels, &mut at, vec![], vec![]);
    }
    for _ in 0..4 {
        collapsed_frame(&mut dock, &mut panels, &mut at, vec![], vec![]);
    }
    assert_eq!(panels.0, 3, "the click picks the entry it landed on");
}

/// One frame of `dock` with `panels` and the panel menu button on every group, `child` events for the palette's
/// window, whose OS window follows its commands at `at`: the frame's output.
fn menu_button_frame(dock: &mut NativeDock, panels: &mut dyn DockPanels<u32>, at: &mut Rect, child: Vec<Event>) -> Out {
    let (workspace, specs) = (&mut dock.workspace, &dock.specs);
    let out = dock.windows.frame(vec![], child, |ui| {
        let config = DockConfig::default().panel_menu_always(true);
        let _ = DockArea::new("Native dock", Bind::bound(workspace), specs, &mut *panels, config).show(ui);
    });
    let palette = dock.palette;
    let commands: Vec<ViewportCommand> =
        out.commands.iter().filter(|(viewport, _)| Some(*viewport) == palette).map(|(_, command)| command.clone()).collect();
    *at = placed_by(&commands, *at);
    dock.windows.child_info(scaled(true, *at, COLLAPSED_SCALE));
    out
}

/// Palette panels with a version whose menu starts with a submenu row and a plain row under it that collapses the
/// column to icons.
struct SubmenuPalettes;

impl DockPanels<u32> for SubmenuPalettes {
    fn content(&self, _: &u32) -> Option<u64> {
        Some(0)
    }

    fn body(&mut self, _: &u32, _: &mut Ui, _: &mut BodyCx<'_>) {}

    fn panel_rows(&mut self, _: &u32) -> Vec<PanelRow> {
        vec![
            PanelRow::Submenu("Filter Options".into(), vec![PanelRow::Item(Entry::new(GroupItem::AutoCollapse, "Show Filters"))]),
            PanelRow::Item(Entry::new(GroupItem::CollapseToIcons, "Panel Options")),
        ]
    }
}

/// In a native palette's group menu, the pointer that rests on a submenu row and then moves down onto the plain row
/// under it closes the submenu and leaves the menu open, and a click on that row runs it (photocraft#17190). The
/// submenu's window had the OS focus: when it closes, the OS takes the focus at once and hands it to the menu's window
/// only after a frame in which no window of the app has it, which is no sign that the user left the app.
#[trial]
fn leaving_a_submenu_row_of_a_native_palettes_group_menu_keeps_the_menu_open() {
    let mut dock = NativeDock::on(Os::Windows, Arc::new(FakeSystem::new()));
    let mut at = FLOAT_AT;
    dock.windows.root_info(scaled(false, MAIN_AT, COLLAPSED_SCALE));
    dock.windows.child_info(scaled(true, at, COLLAPSED_SCALE));
    let mut panels = SubmenuPalettes;
    let mut frame = |dock: &mut NativeDock, events: Vec<Event>| menu_button_frame(dock, &mut panels, &mut at, events);
    let out = frame(&mut dock, vec![]);
    let palette = dock.palette.expect("the palette's window opened");
    let button = node_rect(tree_of_viewport(&out, palette), "Panel Menu", Role::BUTTON).expect("the palette shows its menu button").center();
    for events in [vec![moved(button)], vec![press(button)], vec![release(button)], vec![gone()]] {
        frame(&mut dock, events);
    }
    let settle = |dock: &mut NativeDock, frame: &mut dyn FnMut(&mut NativeDock, Vec<Event>) -> Out, frames: usize| {
        let mut out = frame(dock, vec![]);
        for _ in 1..frames {
            out = frame(dock, vec![]);
        }
        out
    };
    let out = settle(&mut dock, &mut frame, 5);
    let menu = popups(&dock, &out)
        .into_iter()
        .find(|viewport| !tree_of_viewport(&out, *viewport).with_role(Role::MENU).is_empty())
        .expect("the menu shows in a popup window");
    // The menu's window took the OS focus as it opened.
    dock.windows.focus(menu);
    let tree = tree_of_viewport(&out, menu);
    let submenu_row = node_rect(tree, "Filter Options", Role::MENU_ITEM).expect("the menu shows its submenu row").center();
    let plain_row = node_rect(tree, "Panel Options", Role::MENU_ITEM).expect("the menu shows the plain row").center();
    dock.windows.send(menu, vec![moved(submenu_row)]);
    // Long past the submenu's open delay.
    let out = settle(&mut dock, &mut frame, 60);
    let shown: Vec<ViewportId> =
        popups(&dock, &out).into_iter().filter(|viewport| !tree_of_viewport(&out, *viewport).with_role(Role::MENU).is_empty()).collect();
    assert!(shown.len() >= 2, "resting on the submenu row opens the submenu in a popup window of its own: {shown:?}");
    let submenu = shown.into_iter().find(|viewport| *viewport != menu).expect("the submenu's window");
    // The submenu's window took the OS focus as it opened.
    dock.windows.focus(submenu);
    frame(&mut dock, vec![]);
    // Straight down onto the plain row, through the points between.
    let steps = 6;
    for step in 1..=steps {
        let t = step as f32 / steps as f32;
        dock.windows.send(menu, vec![moved(submenu_row + (plain_row - submenu_row) * t)]);
        frame(&mut dock, vec![]);
    }
    // The submenu's window closes; the OS hands the focus on only after a frame with no window of the app focused.
    let mut out = frame(&mut dock, vec![]);
    for _ in 0..60 {
        if !popups(&dock, &out).contains(&submenu) {
            break;
        }
        out = frame(&mut dock, vec![]);
    }
    assert!(!popups(&dock, &out).contains(&submenu), "leaving the submenu row closes the submenu");
    frame(&mut dock, vec![]);
    dock.windows.focus(menu);
    let out = settle(&mut dock, &mut frame, 60);
    assert!(popups(&dock, &out).contains(&menu), "the menu stays open after its submenu closed");
    assert!(dock.workspace.layout().floating.iter().all(|float| !float.column.iconic), "moving runs nothing");
    for events in [vec![press(plain_row)], vec![release(plain_row)]] {
        dock.windows.send(menu, events);
        frame(&mut dock, vec![]);
    }
    settle(&mut dock, &mut frame, 5);
    assert!(dock.workspace.layout().floating.iter().any(|float| float.column.iconic), "the click on the plain row runs it");
}

/// A pointer move from one row of a select's list in a native palette to the next asks for a pass of the list's popup
/// window, where the pointer-move gate is judged on that window's layers, so the hover highlight follows the pointer;
/// a move within one row asks for none (photocraft#17190).
#[trial]
fn a_move_between_rows_of_a_selects_list_in_a_native_palette_runs_a_pass() {
    use craft_ui::runtime::pointer::move_needs_pass;
    let mut dock = NativeDock::on(Os::Windows, Arc::new(FakeSystem::new()));
    let mut at = FLOAT_AT;
    dock.windows.root_info(scaled(false, MAIN_AT, COLLAPSED_SCALE));
    dock.windows.child_info(scaled(true, at, COLLAPSED_SCALE));
    let mut panels = SelectPalette(1);
    let out = collapsed_frame(&mut dock, &mut panels, &mut at, vec![], vec![]);
    let palette = dock.palette.expect("the palette's window opened");
    let field = node_rect(tree_of_viewport(&out, palette), "Blend", Role::COMBO_BOX).expect("the palette shows the select").center();
    for events in [vec![moved(field)], vec![press(field)], vec![release(field)], vec![gone()]] {
        collapsed_frame(&mut dock, &mut panels, &mut at, vec![], events);
    }
    let mut out = collapsed_frame(&mut dock, &mut panels, &mut at, vec![], vec![]);
    for _ in 0..4 {
        out = collapsed_frame(&mut dock, &mut panels, &mut at, vec![], vec![]);
    }
    let list = popups(&dock, &out).into_iter().find(|viewport| !tree_of_viewport(&out, *viewport).keys().is_empty()).expect("the list shows");
    let tree = tree_of_viewport(&out, list);
    let rect = |name: &str| {
        tree.keys().into_iter().find(|key| tree.name_of(*key) == Some(name)).and_then(|key| tree.bounds_of(key)).expect("the list shows the entry")
    };
    let (three, four) = (rect("Three"), rect("Four"));
    dock.windows.send(list, vec![moved(three.center())]);
    for _ in 0..30 {
        collapsed_frame(&mut dock, &mut panels, &mut at, vec![], vec![]);
    }
    let ctx = &dock.windows.ctx;
    assert!(move_needs_pass(ctx, list, Some(three.center()), four.center()), "a move onto the next row runs a pass");
    let within = three.center() + Vec2::new(2.0, 0.0);
    assert!(!move_needs_pass(ctx, list, Some(three.center()), within), "a move within the row runs none");
}

/// A native palette's tab dragged into the main window where no group takes it moves the palette's OS window to the
/// place the drop marks, the pointer on its title row; a move of the model's rect alone left the window where it was,
/// as the open window keeps its recorded place.
#[trial]
fn a_native_palettes_tab_dropped_on_free_room_of_the_main_window_moves_its_window_there() {
    let system = Arc::new(FakeSystem::new());
    let mut dock = NativeDock::on(Os::Windows, Arc::clone(&system));
    let floating = dock.workspace.layout().floating.clone();
    dock.workspace = Arc::new(Workspace::new(Layout::new(None, floating)));
    for _ in 0..3 {
        dock.frame(vec![]);
    }
    let palette = dock.palette.expect("the palette has its window");
    let before = window_rect(&dock, palette);
    let tab = node_rect(dock.palette_tree.as_ref().expect("the palette's tree"), PALETTE_TITLE, Role::TAB).expect("the palette's tab").center();
    let start = before.min + tab.to_vec2();
    let drop_at = Pos2::new(500.0, 400.0);
    assert!(MAIN_AT.contains(drop_at) && !before.contains(drop_at), "the drop lands in the main window, away from the palette");
    let local = |desktop: Pos2| desktop - before.min.to_vec2();
    system.set_pointer(Some([start.x, start.y]));
    system.set_buttons_held(Some(HeldButtons::PRIMARY));
    for events in [vec![moved(tab)], vec![press(tab)]] {
        dock.frame(events);
    }
    let step = (drop_at - start) / 4.0;
    let mut at = start;
    for _ in 0..4 {
        at += step;
        system.set_pointer(Some([at.x, at.y]));
        dock.frame(vec![moved(local(at))]);
    }
    let mark = match drag::mark(&dock.windows.ctx) {
        Some(DropMark::Region { area, .. }) => area.translate(MAIN_AT.min.to_vec2()),
        mark => panic!("the free room marks where the palette lands: {mark:?}"),
    };
    system.set_buttons_held(Some(HeldButtons::NONE));
    for events in [vec![release(local(drop_at))], vec![], vec![], vec![], vec![]] {
        dock.frame(events);
    }
    let after = window_rect(&dock, palette);
    assert!(dock.workspace.layout().floating.iter().any(|window| window.contains(&1)), "the palette still floats");
    assert!((after.min - mark.min).length() < 1.0, "the window lands at the marked place {mark:?}: {after:?}");
    assert!(
        after.x_range().contains(drop_at.x) && (after.min.y..=after.min.y + ROW_AT.y * 2.0).contains(&drop_at.y),
        "the pointer is on its title row: {after:?}"
    );
    assert!((after.size() - before.size()).length() < 1.0, "the window keeps its size: {before:?} -> {after:?}");
}

/// A native palette's tab dragged out of its window and released over the desktop, away from the main window, floats
/// the palette where it was let go: its OS window lands under the pointer, outside the main window, at its own size.
/// The tear-off used to read the pointer in the main window's points and fit the window into the main window, at the
/// in-app float size.
#[trial]
fn a_native_palettes_tab_released_outside_the_main_window_floats_it_under_the_pointer() {
    let system = Arc::new(FakeSystem::new());
    let mut dock = NativeDock::on(Os::Windows, Arc::clone(&system));
    let palette = dock.palette.expect("the palette has its window");
    let before = window_rect(&dock, palette);
    let tab = node_rect(dock.palette_tree.as_ref().expect("the palette's tree"), PALETTE_TITLE, Role::TAB).expect("the palette's tab").center();
    let start = before.min + tab.to_vec2();
    let drop_at = Pos2::new(before.center().x, before.max.y + 200.0);
    assert!(!MAIN_AT.contains(drop_at) && !before.contains(drop_at), "the drop lands on the desktop, outside both windows");
    let local = |desktop: Pos2| desktop - before.min.to_vec2();
    system.set_pointer(Some([start.x, start.y]));
    system.set_buttons_held(Some(HeldButtons::PRIMARY));
    for events in [vec![moved(tab)], vec![press(tab)]] {
        dock.frame(events);
    }
    let step = (drop_at - start) / 4.0;
    let mut at = start;
    for _ in 0..4 {
        at += step;
        system.set_pointer(Some([at.x, at.y]));
        dock.frame(vec![moved(local(at))]);
    }
    system.set_buttons_held(Some(HeldButtons::NONE));
    for events in [vec![release(local(drop_at))], vec![], vec![], vec![], vec![]] {
        dock.frame(events);
    }
    assert!(dock.workspace.layout().floating.iter().any(|window| window.contains(&1)), "the palette still floats");
    let after = window_rect(&dock, palette);
    assert!(
        after.x_range().contains(drop_at.x) && (after.min.y..=after.min.y + ROW_AT.y * 2.0).contains(&drop_at.y),
        "the pointer is on its title row: {after:?}"
    );
    assert!(!MAIN_AT.intersects(after), "the window stays outside the main window: {after:?}");
    assert!((after.size() - before.size()).length() < 1.0, "the window keeps its size: {before:?} -> {after:?}");
}

/// The float size a sized palette ([`Specs`]) has of its own, unlike its window's.
const PALETTE_FLOAT: Vec2 = Vec2::new(240.0, 160.0);

/// Drags the tab of `dock`'s palette from its window to the desktop below it, clear of the main window, and releases
/// it there: the release point in desktop points and the rect the dock floats the palette at.
fn tear_palette_off_to_the_desktop(dock: &mut NativeDock, system: &FakeSystem) -> (Pos2, Rect) {
    let before = window_rect(dock, dock.palette.expect("the palette has its window"));
    let tab = node_rect(dock.palette_tree.as_ref().expect("the palette's tree"), PALETTE_TITLE, Role::TAB).expect("the palette's tab").center();
    let start = before.min + tab.to_vec2();
    let drop_at = Pos2::new(before.center().x, before.max.y + 200.0);
    assert!(!MAIN_AT.contains(drop_at) && !before.contains(drop_at), "the drop lands on the desktop, outside both windows");
    let local = |desktop: Pos2| desktop - before.min.to_vec2();
    system.set_pointer(Some([start.x, start.y]));
    system.set_buttons_held(Some(HeldButtons::PRIMARY));
    for events in [vec![moved(tab)], vec![press(tab)]] {
        dock.frame(events);
    }
    let step = (drop_at - start) / 4.0;
    let mut at = start;
    for _ in 0..4 {
        at += step;
        system.set_pointer(Some([at.x, at.y]));
        dock.frame(vec![moved(local(at))]);
    }
    system.set_buttons_held(Some(HeldButtons::NONE));
    let mut actions = Vec::new();
    for events in [vec![release(local(drop_at))], vec![], vec![]] {
        actions.extend(dock.frame(events).0);
    }
    let rect = actions
        .iter()
        .find_map(|action| if let Action::Float { panel: 1, rect, .. } = action { Some(*rect) } else { None })
        .expect("the release floats the palette");
    (drop_at, rect)
}

/// The tab of a collapsed native palette's flyout, released over the desktop outside every window, floats the panel
/// expanded and closes the flyout: the palette's window does not carry the strip and an open flyout to the pointer.
#[trial]
fn a_collapsed_native_palettes_flyout_tab_released_on_the_desktop_floats_the_panel_expanded() {
    let system = Arc::new(FakeSystem::new());
    let (mut dock, mut at) = collapsed_palette_on(Arc::clone(&system));
    let mut probe = BodyProbe::default();
    let popup = open_flyout(&mut dock, &mut probe, &mut at);
    let out = collapsed_frame(&mut dock, &mut probe, &mut at, vec![], vec![]);
    let flyout = window_rect(&dock, popup);
    let tab = node_rect(tree_of_viewport(&out, popup), PALETTE_TITLE, Role::TAB).expect("the flyout shows the panel's tab").center();
    let start = flyout.min + tab.to_vec2();
    let drop_at = Pos2::new(flyout.center().x, flyout.max.y.max(MAIN_AT.max.y) + 200.0);
    let mut step = |pointer: Pos2, buttons: HeldButtons, event: fn(Pos2) -> Event| {
        system.set_pointer(Some([pointer.x, pointer.y]));
        system.set_buttons_held(Some(buttons));
        dock.windows.send(popup, vec![event(pointer - flyout.min.to_vec2())]);
        collapsed_frame(&mut dock, &mut probe, &mut at, vec![], vec![]);
    };
    step(start, HeldButtons::NONE, moved);
    step(start, HeldButtons::PRIMARY, press);
    for part in 1..=4 {
        step(start + (drop_at - start) * (part as f32 / 4.0), HeldButtons::PRIMARY, moved);
    }
    step(drop_at, HeldButtons::NONE, release);

    let closed = (0..60).any(|_| {
        let out = collapsed_frame(&mut dock, &mut probe, &mut at, vec![], vec![]);
        !popups(&dock, &out).contains(&popup)
    });
    let window = dock.workspace.layout().floating.iter().find(|window| window.contains(&1)).expect("the panel still floats");
    assert!(!window.column.iconic, "the panel floats expanded: {window:?}");
    assert!(closed, "the flyout's window closes");
    for _ in 0..4 {
        collapsed_frame(&mut dock, &mut probe, &mut at, vec![], vec![]);
    }
    let after = window_rect(&dock, dock.palette.expect("the palette has its window"));
    assert!(
        after.x_range().contains(drop_at.x) && (after.min.y..=after.min.y + ROW_AT.y * 2.0).contains(&drop_at.y),
        "the pointer is on its title row: {after:?}"
    );
}

/// A minimized native palette's tab torn off to the desktop floats the palette expanded, as a float opens: its window
/// has room for the body below its title row and tab strip, not only the strip's height the minimized group had.
#[trial]
fn a_minimized_native_palettes_tab_torn_off_floats_it_with_room_for_its_body() {
    let system = Arc::new(FakeSystem::new());
    let mut dock = NativeDock::on(Os::Windows, Arc::clone(&system));
    Arc::make_mut(&mut dock.workspace).apply(Action::set_minimized(1, true), false, |_| Permissions::ALL).expect("the group minimizes");
    // The OS follows the window's size commands, and the window reports where it is.
    let mut at = FLOAT_AT;
    for _ in 0..3 {
        for command in dock.frame(vec![]).1 {
            if let ViewportCommand::InnerSize(size) = command {
                at = Rect::from_min_size(at.min, size);
            }
        }
        dock.windows.child_info(info(true, at));
    }
    let strips = window_rect(&dock, dock.palette.expect("the palette has its window"));
    assert!(strips.height() < FLOAT_AT.height() / 4.0, "the minimized window shrinks to its title row and strip: {strips:?}");
    let (_, float) = tear_palette_off_to_the_desktop(&mut dock, &system);
    assert!(float.height() > strips.height() + 1.0, "the torn-off window has room for its body: {float:?}, minimized {strips:?}");
    assert!(float.height() <= FLOAT_AT.height() + 1.0, "and is no taller than the expanded window: {float:?}");
}

/// A native palette with a float size of its own, torn off to the desktop, floats at that size and not its window's.
#[trial]
fn a_native_palettes_tab_torn_off_floats_it_at_its_own_float_size() {
    let system = Arc::new(FakeSystem::new());
    let mut dock = NativeDock::on(Os::Windows, Arc::clone(&system));
    dock.specs = Tracked::new(Specs { rights: Permissions::ALL, least: false, most: false, stepped: false, sized: true, fits: false });
    dock.frame(vec![]);
    let window = window_rect(&dock, dock.palette.expect("the palette has its window"));
    assert!((window.size() - PALETTE_FLOAT).length() > 1.0, "the window's size is not the palette's float size: {window:?}");
    let (drop_at, float) = tear_palette_off_to_the_desktop(&mut dock, &system);
    assert!((float.size() - PALETTE_FLOAT).length() < 1.0, "the palette floats at its own size: {float:?}");
    // The float's rect is in the main window's points, as the floating layout's; the release point is the desktop's.
    let desktop = float.translate(MAIN_AT.min.to_vec2());
    assert!(
        desktop.x_range().contains(drop_at.x) && (desktop.min.y..=desktop.min.y + ROW_AT.y * 2.0).contains(&drop_at.y),
        "the pointer is on its title row: {desktop:?}"
    );
    assert!(!MAIN_AT.intersects(desktop), "outside the main window: {desktop:?}");
}

/// Applying a report and undoing it before the root frame ends is an edit, even when it restores the pre-report value.
#[trial]
fn a_same_frame_native_undo_is_distinct_from_an_unapplied_report() {
    let mut dock = NativeDock::on(Os::Linux, Arc::new(FakeSystem::new()));
    let viewport = dock.palette.expect("the palette opened");
    let before = dock.workspace.layout().floating[0].native.clone();
    let moved = FLOAT_AT.translate(Vec2::new(150.0, 110.0));
    dock.windows.child_info(info(true, moved));
    dock.windows.child_listed(Some(info(true, FLOAT_AT)));
    dock.windows.frame(vec![], vec![], |ui| {
        let out = DockArea::new("Native dock", Bind::given(Arc::clone(&dock.workspace)), &dock.specs, &mut Palettes, DockConfig::default()).show(ui);
        let read =
            |workspace: &Workspace<u32>| native::native_place(ui.ctx(), &workspace.layout().floating[0], viewport).expect("the palette is known");
        assert_eq!(read(&dock.workspace).position(), Some(moved.min.into()), "an unapplied report reads the OS position");
        Arc::make_mut(&mut dock.workspace).apply_all(out.actions, false, |_| Permissions::ALL).expect("apply the report");
        assert_eq!(read(&dock.workspace).position(), Some(moved.min.into()), "the applied report reads the same position");
        Arc::make_mut(&mut dock.workspace).apply(Action::set_native(1, before.clone()), false, |_| Permissions::ALL).expect("undo the report");
        assert_eq!(read(&dock.workspace), before.clone().expect("the saved position"), "the same frame reads the undo");
    });
}

/// An applied report can be undone by restoring the original workspace before another dock draw.
#[trial]
fn restoring_a_native_workspace_snapshot_moves_the_palette_back() {
    for bound in [false, true] {
        let mut dock = NativeDock::on(Os::Linux, Arc::new(FakeSystem::new()));
        let viewport = dock.palette.expect("the palette opened");
        let snapshot = Arc::clone(&dock.workspace);
        let moved = FLOAT_AT.translate(Vec2::new(150.0, 110.0));
        dock.windows.child_info(info(true, moved));
        if bound {
            dock.frame(vec![]);
        } else {
            dock.windows.frame(vec![], vec![], |ui| {
                let out = DockArea::new("Native dock", Bind::given(Arc::clone(&dock.workspace)), &dock.specs, &mut Palettes, DockConfig::default())
                    .show(ui);
                let mut candidate = dock.workspace.as_ref().clone();
                candidate.apply_all(out.actions, false, |_| Permissions::ALL).expect("apply the report");
                Workspace::install(&mut dock.workspace, Arc::new(candidate));
            });
        }
        let position = |workspace: &Workspace<u32>| workspace.layout().floating[0].native.as_ref().and_then(Placement::position);
        assert_eq!(position(&dock.workspace), Some(moved.min.into()), "the host applied the report");
        dock.workspace = snapshot;
        let mut read = None;
        let out = dock.windows.frame(vec![], vec![], |ui| {
            read = native::native_place(ui.ctx(), &dock.workspace.layout().floating[0], viewport);
            DockArea::new("Native dock", Bind::bound(&mut dock.workspace), &dock.specs, &mut Palettes, DockConfig::default()).show(ui);
        });
        let commands: Vec<_> = out.commands.into_iter().filter_map(|(id, command)| (id == viewport).then_some(command)).collect();
        assert_eq!(placed_by(&commands, moved), FLOAT_AT, "the window returns to the snapshot with bound={bound}");
        assert_eq!(read.and_then(|place| place.position()), Some(FLOAT_AT.min.into()), "the restored placement is readable before the draw");
        assert_eq!(position(&dock.workspace), Some(FLOAT_AT.min.into()), "the model keeps the snapshot");
    }
}

#[trial]
fn divider_snapshots_keep_the_window_id_floor_for_requested_floats_after_undo() {
    geometry_snapshot_after_undo(true);
}

#[trial]
fn in_app_resize_snapshots_keep_the_window_id_floor_for_requested_floats_after_undo() {
    geometry_snapshot_after_undo(false);
}

fn geometry_snapshot_after_undo(divider: bool) {
    struct RequestFloat(bool);

    impl DockPanels<u32> for RequestFloat {
        fn body(&mut self, panel: &u32, ui: &mut Ui, _: &mut BodyCx<'_>) {
            if self.0 && *panel == 2 {
                craft_ui::docking::request_actions(ui.ctx(), vec![Action::float(*panel, FLOAT_AT)]).expect("the dock accepts body requests");
            }
        }
    }

    for given in [true, false] {
        let windows = Windows::new();
        windows.root_info(info(true, MAIN_AT));
        let root = Node::split(Axis::X, SplitSize::Ratio(0.5), Node::tabs(vec![2], 0), Node::tabs(vec![3], 0));
        let older = Arc::new(Workspace::new(Layout::new(Some(root), vec![float()])));
        let mut workspace = Arc::clone(&older);
        Arc::make_mut(&mut workspace).apply(Action::float(3, FLOAT_AT), false, |_| Permissions::ALL).expect("float before the undo");
        let undone = workspace.layout().floating.last().expect("the new float").id;
        let specs = Specs::with(Permissions::ALL);
        let config = DockConfig::default().native_windows(false);
        let run = |workspace: &mut Arc<Workspace<u32>>, events, request| {
            let mut point = None;
            windows.frame(events, vec![], |ui| {
                let bind = if given { Bind::given(Arc::clone(workspace)) } else { Bind::bound(workspace) };
                let output = DockArea::new("Dock", bind, &specs, &mut RequestFloat(request), config.clone()).show(ui);
                if given {
                    output.install_edit(workspace);
                }
                if let Some(source) = output.sources.iter().find(|source| {
                    if divider {
                        matches!(source.kind, SourceKind::Divider(DividerKind::Split(_)))
                    } else {
                        matches!(source.kind, SourceKind::WindowResize(1, ResizeEdge::Right))
                    }
                }) {
                    point = Some(source.rect.center());
                }
                if request {
                    assert!(!output.actions.is_empty(), "the pass reports a geometry change");
                    assert!(output.actions.iter().all(|action| if divider {
                        matches!(action, Action::ResizeSplit { .. })
                    } else {
                        matches!(action, Action::MoveFloating { .. })
                    }));
                    assert!(!output.requested.is_empty(), "the body requests a float in the geometry pass");
                    Arc::make_mut(workspace).apply_all(output.requested, false, |_| Permissions::ALL).expect("apply the body request");
                }
            });
            point
        };
        run(&mut workspace, vec![], false);
        workspace = older;
        let at = run(&mut workspace, vec![], false).expect("the dock draws the geometry control");
        let end = at + Vec2::new(50.0, 0.0);
        run(&mut workspace, vec![moved(at)], false);
        run(&mut workspace, vec![press(at)], false);
        run(&mut workspace, vec![moved(at.lerp(end, 0.5))], false);
        run(&mut workspace, vec![moved(end)], true);
        let floated = workspace.layout().floating.iter().find(|window| window.contains(&2)).expect("the requested float");
        assert!(floated.id > undone, "the geometry snapshot keeps the floor (divider={divider}, given={given})");
    }
}

/// A divider edit and a native report can both land in one pass.
#[trial]
fn installing_a_dock_pass_keeps_the_split_resize_and_native_move() {
    let mut dock = NativeDock::on(Os::Linux, Arc::new(FakeSystem::new()));
    let original_size = SplitSize::Ratio(0.5);
    let root = Node::split(Axis::X, original_size, Node::tabs(vec![2], 0), Node::tabs(vec![3], 0));
    dock.workspace = Arc::new(Workspace::new(Layout::new(Some(root), dock.workspace.layout().floating.clone())));
    let show = |ui: &mut Ui, workspace: &Arc<Workspace<u32>>| {
        DockArea::new("Native dock", Bind::given(Arc::clone(workspace)), &dock.specs, &mut Palettes, DockConfig::default()).show(ui)
    };
    let mut divider = None;
    for _ in 0..2 {
        dock.windows.frame(vec![], vec![], |ui| {
            divider = show(ui, &dock.workspace)
                .sources
                .iter()
                .find(|source| matches!(source.kind, SourceKind::Divider(DividerKind::Split(_))))
                .map(|source| source.rect.center());
        });
    }
    let divider = divider.expect("the dock drew its split divider");
    dock.windows.frame(vec![moved(divider), press(divider)], vec![], |ui| {
        show(ui, &dock.workspace);
    });

    let desktop = FLOAT_AT.translate(Vec2::new(150.0, 110.0));
    dock.windows.child_info(info(true, desktop));
    dock.windows.frame(vec![moved(divider + Vec2::new(75.0, 0.0))], vec![], |ui| {
        let out = show(ui, &dock.workspace);
        let resized = out.actions.iter().find_map(|action| match action {
            Action::ResizeSplit { size, .. } => Some(*size),
            _ => None,
        });
        let resized = resized.expect("the pass reports a split resize");
        assert_ne!(resized, original_size);
        assert!(out.actions.iter().any(|action| matches!(action, Action::SetNative { .. })), "the pass reports the native move");
        assert!(out.install_edit(&mut dock.workspace));
        assert!(matches!(dock.workspace.layout().root, Some(Node::Split { size, .. }) if size == resized), "the installed edit keeps the resize");
        assert_eq!(dock.workspace.layout().floating[0].native.as_ref().and_then(Placement::position), Some(desktop.min.into()));
    });
}

#[trial]
fn undoing_a_dock_pass_that_moved_and_closed_a_native_palette_restores_its_position() {
    let mut dock = NativeDock::on(Os::Linux, Arc::new(FakeSystem::new()));
    let viewport = dock.palette.expect("the palette opened");
    let snapshot = Arc::clone(&dock.workspace);
    let desktop = FLOAT_AT.translate(Vec2::new(150.0, 110.0));
    dock.windows.child_info(ViewportInfo { events: vec![ViewportEvent::Close], ..info(true, desktop) });
    dock.windows.frame(vec![], vec![], |ui| {
        let out = DockArea::new("Native dock", Bind::given(Arc::clone(&dock.workspace)), &dock.specs, &mut Palettes, DockConfig::default()).show(ui);
        let native = out.actions.iter().position(|action| matches!(action, Action::SetNative { .. })).expect("the dock reports the move");
        let closed = out.actions.iter().position(|action| matches!(action, Action::CloseWindow { .. })).expect("the dock reports the close");
        assert!(native < closed);
        assert!(out.install_edit(&mut dock.workspace));
        assert!(dock.workspace.layout().floating.is_empty(), "the installed workspace closes the palette");
    });
    dock.workspace = snapshot;
    dock.windows.child_info(info(true, desktop));
    let out = dock.windows.frame(vec![], vec![], |ui| {
        let place = native::native_place(ui.ctx(), &dock.workspace.layout().floating[0], viewport).expect("the palette is still known");
        assert_eq!(place.position(), Some(FLOAT_AT.min.into()), "undo restores the placement before the dock draws");
        DockArea::new("Native dock", Bind::bound(&mut dock.workspace), &dock.specs, &mut Palettes, DockConfig::default()).show(ui);
    });
    let commands: Vec<_> = out.commands.into_iter().filter_map(|(id, command)| (id == viewport).then_some(command)).collect();
    assert_eq!(placed_by(&commands, desktop), FLOAT_AT, "the window takes the restored placement");
}

/// Installing a given binding's edit acknowledges the report before any subsequent dock call.
#[trial]
fn restoring_a_snapshot_after_installing_the_dock_edit_moves_the_palette_back() {
    let mut dock = NativeDock::on(Os::Linux, Arc::new(FakeSystem::new()));
    let viewport = dock.palette.expect("the palette opened");
    let snapshot = Arc::clone(&dock.workspace);
    let moved = FLOAT_AT.translate(Vec2::new(150.0, 110.0));
    dock.windows.child_info(info(true, moved));
    dock.windows.frame(vec![], vec![], |ui| {
        let out = DockArea::new("Native dock", Bind::given(Arc::clone(&dock.workspace)), &dock.specs, &mut Palettes, DockConfig::default()).show(ui);
        assert!(out.install_edit(&mut dock.workspace), "the host installs the returned edit");
        assert_eq!(dock.workspace.layout().floating[0].native.as_ref().and_then(Placement::position), Some(moved.min.into()));
    });
    dock.workspace = snapshot;
    let out = dock.windows.frame(vec![], vec![], |ui| {
        let place = native::native_place(ui.ctx(), &dock.workspace.layout().floating[0], viewport).expect("the palette is known");
        assert_eq!(place.position(), Some(FLOAT_AT.min.into()), "the restored position is readable before the draw");
        DockArea::new("Native dock", Bind::bound(&mut dock.workspace), &dock.specs, &mut Palettes, DockConfig::default()).show(ui);
    });
    let commands: Vec<_> = out.commands.into_iter().filter_map(|(id, command)| (id == viewport).then_some(command)).collect();
    assert_eq!(placed_by(&commands, moved), FLOAT_AT, "the window takes the restored placement");
}

/// Installing a workspace staged with edit events lets the host undo the report before the next draw.
#[trial]
fn restoring_a_snapshot_after_installing_staged_dock_events_moves_the_palette_back() {
    let mut dock = NativeDock::on(Os::Linux, Arc::new(FakeSystem::new()));
    let viewport = dock.palette.expect("the palette opened");
    let snapshot = Arc::clone(&dock.workspace);
    let moved = FLOAT_AT.translate(Vec2::new(150.0, 110.0));
    dock.windows.child_info(info(true, moved));
    dock.windows.frame(vec![], vec![], |ui| {
        let out = DockArea::new("Native dock", Bind::given(Arc::clone(&dock.workspace)), &dock.specs, &mut Palettes, DockConfig::default()).show(ui);
        let mut candidate = Arc::clone(&dock.workspace);
        for edit in &out.edit {
            edit.apply(&mut candidate);
        }
        Workspace::install(&mut dock.workspace, candidate);
        assert_eq!(dock.workspace.layout().floating[0].native.as_ref().and_then(Placement::position), Some(moved.min.into()));
    });
    dock.workspace = snapshot;
    let out = dock.windows.frame(vec![], vec![], |ui| {
        let place = native::native_place(ui.ctx(), &dock.workspace.layout().floating[0], viewport).expect("the palette is known");
        assert_eq!(place.position(), Some(FLOAT_AT.min.into()), "the restored position is readable before the draw");
        DockArea::new("Native dock", Bind::bound(&mut dock.workspace), &dock.specs, &mut Palettes, DockConfig::default()).show(ui);
    });
    let commands: Vec<_> = out.commands.into_iter().filter_map(|(id, command)| (id == viewport).then_some(command)).collect();
    assert_eq!(placed_by(&commands, moved), FLOAT_AT, "the window takes the restored placement");
}

#[trial]
fn discarding_a_candidate_keeps_the_live_native_report_outstanding() {
    keeps_native_report_outstanding(true);
}

#[trial]
fn reading_a_candidate_keeps_the_live_native_report_outstanding() {
    keeps_native_report_outstanding(false);
}

#[trial]
fn staging_a_dock_edit_event_keeps_the_live_native_report_outstanding() {
    let mut dock = NativeDock::on(Os::Linux, Arc::new(FakeSystem::new()));
    let viewport = dock.palette.expect("the palette opened");
    let desktop = FLOAT_AT.translate(Vec2::new(150.0, 110.0));
    dock.windows.child_info(info(true, desktop));
    dock.windows.frame(vec![], vec![], |ui| {
        let out = DockArea::new("Native dock", Bind::given(Arc::clone(&dock.workspace)), &dock.specs, &mut Palettes, DockConfig::default()).show(ui);
        let mut candidate = Arc::clone(&dock.workspace);
        for edit in &out.edit {
            edit.apply(&mut candidate);
        }
        assert_eq!(candidate.layout().floating[0].native.as_ref().and_then(Placement::position), Some(desktop.min.into()));
        let place = native::native_place(ui.ctx(), &dock.workspace.layout().floating[0], viewport).expect("the palette is known");
        assert_eq!(place.position(), Some(desktop.min.into()), "staging the edit leaves the live report outstanding");
    });
    let (_, commands) = dock.frame(vec![]);
    assert_eq!(placed_by(&commands, desktop), desktop, "the next draw keeps the OS position");
}

fn keeps_native_report_outstanding(replay: bool) {
    let mut dock = NativeDock::on(Os::Linux, Arc::new(FakeSystem::new()));
    let viewport = dock.palette.expect("the palette opened");
    let moved = FLOAT_AT.translate(Vec2::new(150.0, 110.0));
    dock.windows.child_info(info(true, moved));
    dock.windows.frame(vec![], vec![], |ui| {
        let out = DockArea::new("Native dock", Bind::given(Arc::clone(&dock.workspace)), &dock.specs, &mut Palettes, DockConfig::default()).show(ui);
        let read = |workspace: &Workspace<u32>| {
            native::native_place(ui.ctx(), &workspace.layout().floating[0], viewport).expect("the palette is known").position()
        };
        if replay {
            let mut candidate = dock.workspace.as_ref().clone();
            candidate.apply_all(out.actions, false, |_| Permissions::ALL).expect("the candidate accepts the move");
            assert_eq!(candidate.layout().floating[0].native.as_ref().and_then(Placement::position), Some(moved.min.into()));
        } else {
            assert_eq!(read(out.edit.landed().expect("the dock reports the move")), Some(moved.min.into()));
        }
        assert_eq!(read(&dock.workspace), Some(moved.min.into()), "the live workspace reads the OS position");
    });
    let (_, commands) = dock.frame(vec![]);
    assert_eq!(placed_by(&commands, moved), moved, "the next draw keeps the OS position");
}

/// Reloading the same saved layout supplies a fresh source, even while the original report is still outstanding.
#[trial]
fn reloading_a_saved_native_placement_supersedes_an_outstanding_report() {
    let mut dock = NativeDock::on(Os::Linux, Arc::new(FakeSystem::new()));
    let viewport = dock.palette.expect("the palette opened");
    let saved = serde_json::to_string(dock.workspace.as_ref()).expect("the workspace saves");
    dock.workspace = Arc::new(serde_json::from_str(&saved).expect("the workspace loads"));
    dock.frame(vec![]);
    let moved = FLOAT_AT.translate(Vec2::new(150.0, 110.0));
    dock.windows.child_info(info(true, moved));
    dock.windows.frame(vec![], vec![], |ui| {
        let out = DockArea::new("Native dock", Bind::given(Arc::clone(&dock.workspace)), &dock.specs, &mut Palettes, DockConfig::default()).show(ui);
        let landed = out.edit.landed().expect("the dock reports the move");
        assert_eq!(landed.layout().floating[0].native.as_ref().and_then(Placement::position), Some(moved.min.into()));
    });
    dock.workspace = Arc::new(serde_json::from_str(&saved).expect("the workspace reloads"));
    let out = dock.windows.frame(vec![], vec![], |ui| {
        let place = native::native_place(ui.ctx(), &dock.workspace.layout().floating[0], viewport).expect("the palette is known");
        assert_eq!(place.position(), Some(FLOAT_AT.min.into()), "the reloaded position is readable before the draw");
        DockArea::new("Native dock", Bind::bound(&mut dock.workspace), &dock.specs, &mut Palettes, DockConfig::default()).show(ui);
    });
    let commands: Vec<_> = out.commands.into_iter().filter_map(|(id, command)| (id == viewport).then_some(command)).collect();
    assert_eq!(placed_by(&commands, moved), FLOAT_AT, "the window takes the reloaded placement");
}

/// A viewport can report desktop geometry even when its host cannot send window commands.
#[trial]
fn a_native_palette_reports_actual_size_without_window_commands() {
    let shell = ShellInfo::default().os(Os::Linux).caps(Caps::native(Os::Linux).difference(Caps::WINDOW_COMMANDS));
    let system = Arc::new(FakeSystem::new());
    let palette = Floating::single(101, vec![1], 0, Rect::from_min_size(Pos2::new(40.0, 40.0), FLOAT_AT.size()));
    let mut dock = NativeDock::unopened(Os::Linux, Arc::clone(&system), palette, false, 0);
    dock.windows = Windows::with(InstallSpec::new(shell, system));
    dock.windows.root_info(info(true, MAIN_AT));
    dock.windows.child_info(info(true, FLOAT_AT));
    for _ in 0..3 {
        dock.frame(vec![]);
    }
    let viewport = dock.palette.expect("the palette opened");
    let width = FLOAT_AT.width() + 120.0;
    dock.widen = Some(width);
    let (actions, commands) = dock.frame(vec![]);
    assert!(placing(&commands).is_empty(), "the host sends no geometry: {commands:?}");
    assert!(
        actions.iter().any(|action| matches!(action, Action::SetNative { placement: Some(place), .. }
        if place.normal.size == <[f32; 2]>::from(FLOAT_AT.size()))),
        "the dock reports the actual size: {actions:?}"
    );
    dock.windows.frame(vec![], vec![], |ui| {
        let place = native::native_place(ui.ctx(), &dock.workspace.layout().floating[0], viewport).expect("the palette is known");
        assert_eq!(place.normal.size, <[f32; 2]>::from(FLOAT_AT.size()), "reads keep the actual size");
    });
    let (actions, commands) = dock.frame(vec![]);
    assert!(placing(&commands).is_empty(), "the host keeps sending no geometry: {commands:?}");
    assert!(!actions.iter().any(|action| matches!(action, Action::SetNative { .. })), "the refused edit is settled: {actions:?}");

    // During maximization the OS has no new normal size to report. The rejected width must stay out of that record.
    dock.windows.child_info(ViewportInfo { maximized: Some(true), ..info(true, FLOAT_AT) });
    dock.frame(vec![]);
    dock.widen = Some(width);
    let (_, commands) = dock.frame(vec![]);
    assert!(placing(&commands).is_empty(), "the held window receives no geometry: {commands:?}");
    let place = dock.workspace.layout().floating[0].native.as_ref().expect("the palette has a placement");
    assert!(place.maximized, "the model retains the OS state");
    assert_eq!(place.normal.size, <[f32; 2]>::from(FLOAT_AT.size()), "the held window keeps its last known normal size");

    dock.windows.child_info(info(true, FLOAT_AT));
    let (_, commands) = dock.frame(vec![]);
    assert!(placing(&commands).is_empty(), "restore does not retry the refused width: {commands:?}");
}

/// A direct host command changes the placement the app reads before a size edit. A newer child report supplies
/// the unedited position, rather than comparing that position with the previous draw.
#[trial]
fn a_native_size_edit_uses_the_placement_last_read_by_the_app() {
    for (os, axis) in [Os::Linux, Os::Mac].into_iter().flat_map(|os| (0..2).map(move |axis| (os, axis))) {
        let mut dock = NativeDock::on(os, Arc::new(FakeSystem::new()));
        let viewport = dock.palette.expect("the palette opened");
        let commanded = FLOAT_AT.min + Vec2::splat(100.0);
        let moved = Rect::from_min_size(FLOAT_AT.min + Vec2::new(200.0, 70.0), FLOAT_AT.size() + Vec2::new(30.0, 40.0));
        dock.windows.child_info(info(true, moved));
        dock.windows.child_listed(Some(info(true, FLOAT_AT)));
        let mut expected = moved.size();
        let out = dock.windows.frame(vec![], vec![], |ui| {
            let host = craft_ui::runtime::windows::WindowHost::of(ui.ctx());
            assert!(host.act(viewport, craft_ui::runtime::windows::WindowAction::SetOuterPosition(commanded)));
            let mut place = native::native_place(ui.ctx(), &dock.workspace.layout().floating[0], viewport).expect("the palette is known");
            assert_eq!(place.position(), Some(commanded.into()), "the app reads the direct command");
            place.normal.size[axis] += 100.0;
            expected[axis] = place.normal.size[axis];
            Arc::make_mut(&mut dock.workspace)
                .apply(Action::set_native(1, Some(place)), false, |_| Permissions::ALL)
                .expect("edit only one size axis");
            let pending = native::native_place(ui.ctx(), &dock.workspace.layout().floating[0], viewport).expect("the pending edit");
            assert_eq!(Some(&pending), dock.workspace.layout().floating[0].native.as_ref(), "rereading preserves the pending edit");
            DockArea::new("Native dock", Bind::bound(&mut dock.workspace), &dock.specs, &mut Palettes, DockConfig::default()).show(ui);
        });
        let commands: Vec<_> = out.commands.into_iter().filter(|(id, _)| *id == viewport).map(|(_, command)| command).collect();
        let actual = dock.workspace.layout().floating[0].native.as_ref().expect("the placement");
        assert_eq!(actual.position(), Some(moved.min.into()), "{os:?}, axis {axis}: the size edit keeps the new OS position");
        assert_eq!(actual.normal.size, <[f32; 2]>::from(expected), "the model keeps the requested and OS-reported axes");
        assert_eq!(placed_by(&commands, moved), Rect::from_min_size(moved.min, expected), "{os:?}: the final commands agree with the model");
    }
}

#[trial]
fn a_held_native_palette_keeps_the_position_read_before_an_app_resize() {
    for fullscreen in [false, true] {
        let mut dock = NativeDock::on(Os::Linux, Arc::new(FakeSystem::new()));
        let viewport = dock.palette.expect("the palette opened");
        let commanded = FLOAT_AT.min + Vec2::splat(100.0);
        let width = FLOAT_AT.width() + 100.0;
        dock.windows.child_listed(Some(info(true, FLOAT_AT)));
        dock.windows.child_info(ViewportInfo { maximized: Some(!fullscreen), fullscreen: Some(fullscreen), ..info(true, MAIN_AT) });
        for first in [true, false] {
            let out = dock.windows.frame(vec![], vec![], |ui| {
                if first {
                    let host = craft_ui::runtime::windows::WindowHost::of(ui.ctx());
                    assert!(host.act(viewport, craft_ui::runtime::windows::WindowAction::SetOuterPosition(commanded)));
                    let mut place = native::native_place(ui.ctx(), &dock.workspace.layout().floating[0], viewport).expect("the palette is known");
                    assert_eq!(place.position(), Some(commanded.into()), "the app reads the direct command");
                    place.normal.size[0] = width;
                    Arc::make_mut(&mut dock.workspace)
                        .apply(Action::set_native(1, Some(place)), false, |_| Permissions::ALL)
                        .expect("edit only the width");
                }
                let output =
                    DockArea::new("Native dock", Bind::given(Arc::clone(&dock.workspace)), &dock.specs, &mut Palettes, DockConfig::default())
                        .show(ui);
                let report = output
                    .actions
                    .iter()
                    .find_map(|action| match action {
                        Action::SetNative { placement, .. } => placement.as_ref(),
                        _ => None,
                    })
                    .expect("the dock reports the held state");
                let read = native::native_place(ui.ctx(), &dock.workspace.layout().floating[0], viewport).expect("the palette is known");
                for place in [report, &read] {
                    assert_eq!(place.position(), Some(commanded.into()), "the held placement keeps the position the app read");
                    assert_eq!(place.normal.size, [width, FLOAT_AT.height()], "the held placement keeps the edited width and normal height");
                    assert_eq!((place.maximized, place.fullscreen), (!fullscreen, fullscreen));
                }
            });
            assert!(
                !out.commands.iter().any(|(id, command)| *id == viewport && matches!(command, ViewportCommand::InnerSize(_))),
                "the resize waits for restore"
            );
        }
    }
}

#[trial]
fn a_given_native_palette_keeps_an_uninstalled_normal_resize_while_maximized_or_fullscreen() {
    for fullscreen in [false, true] {
        let dock = NativeDock::on(Os::Linux, Arc::new(FakeSystem::new()));
        let viewport = dock.palette.expect("the palette opened");
        let normal = Rect::from_min_size(FLOAT_AT.min + Vec2::new(60.0, 30.0), FLOAT_AT.size() + Vec2::new(50.0, 20.0));
        let frame = |expected: Rect, held: bool| {
            dock.windows.frame(vec![], vec![], |ui| {
                let output =
                    DockArea::new("Native dock", Bind::given(Arc::clone(&dock.workspace)), &dock.specs, &mut Palettes, DockConfig::default())
                        .show(ui);
                let read = native::native_place(ui.ctx(), &dock.workspace.layout().floating[0], viewport).expect("the palette is known");
                let report = output
                    .actions
                    .iter()
                    .find_map(|action| match action {
                        Action::SetNative { placement, .. } => placement.as_ref(),
                        _ => None,
                    })
                    .expect("the host has not installed the report");
                for place in [&read, report] {
                    assert_eq!(place.normal.size, <[f32; 2]>::from(expected.size()), "the last normal size survives");
                    assert_eq!(place.position(), Some(expected.min.into()), "the last normal position survives");
                    assert_eq!((place.maximized, place.fullscreen), (held && !fullscreen, held && fullscreen));
                }
            })
        };
        dock.windows.child_info(info(true, normal));
        dock.windows.child_listed(Some(info(true, FLOAT_AT)));
        frame(normal, false);
        dock.windows.child_info(ViewportInfo { maximized: Some(!fullscreen), fullscreen: Some(fullscreen), ..info(true, MAIN_AT) });
        frame(normal, true);
        let restored = normal.translate(Vec2::new(15.0, 25.0));
        dock.windows.child_info(info(true, restored));
        frame(restored, false);
    }
}

#[trial]
fn a_given_native_palette_keeps_a_merged_move_with_only_an_inner_rect() {
    let mut dock = NativeDock::on(Os::Linux, Arc::new(FakeSystem::new()));
    let viewport = dock.palette.expect("the palette opened");
    let command = FLOAT_AT.min + Vec2::new(75.0, 50.0);
    let size = FLOAT_AT.size() + Vec2::new(30.0, 45.0);
    let inner = Rect::from_min_size(FLOAT_AT.min, size);
    dock.windows.child_info(ViewportInfo { outer_rect: None, ..info(true, inner) });
    let mut app = dock.workspace.layout().floating[0].native.clone().expect("the saved placement");
    app.position_px = Some([command.x as i32, command.y as i32]);
    Arc::make_mut(&mut dock.workspace).apply(Action::set_native(1, Some(app)), false, |_| Permissions::ALL).expect("edit only the position");

    for first in [true, false] {
        let out = dock.windows.frame(vec![], vec![], |ui| {
            let output =
                DockArea::new("Native dock", Bind::given(Arc::clone(&dock.workspace)), &dock.specs, &mut Palettes, DockConfig::default()).show(ui);
            let report = output.edit.landed().expect("the host still owes a resize").layout().floating[0].native.as_ref().expect("the placement");
            let read = native::native_place(ui.ctx(), &dock.workspace.layout().floating[0], viewport).expect("the palette is known");
            assert_eq!(report.position(), Some(command.into()), "the merge reports the move");
            assert_eq!(report.normal.size, <[f32; 2]>::from(size), "the merge takes the OS size");
            assert_eq!((read.position(), read.normal.size), (report.position(), report.normal.size), "the read keeps the merged placement");
        });
        if first {
            assert!(out.commands.contains(&(viewport, ViewportCommand::OuterPosition(command))));
        }
    }
}

#[trial]
fn a_stepped_palettes_position_merge_reports_its_fitted_size() {
    let system = Arc::new(FakeSystem::new());
    let mut dock = NativeDock::stepped(Os::Linux, system);
    let viewport = dock.palette.expect("the palette opened");
    let fitted = dock.builder.as_ref().and_then(|builder| builder.inner_size).expect("the one-step palette has a fitted size");
    let at = Rect::from_min_size(FLOAT_AT.min, fitted);
    dock.windows.child_info(info(true, at));
    dock.frame(vec![]);
    let mut edit = dock.workspace.layout().floating[0].native.clone().expect("the palette has a recorded placement");
    let x = at.min.x + 55.0;
    let y = at.min.y + 35.0;
    edit.position_px = Some([x as i32, at.min.y as i32]);
    edit.normal.size[0] = fitted.x + 100.0;
    Arc::make_mut(&mut dock.workspace).apply(Action::set_native(1, Some(edit)), false, |_| Permissions::ALL).expect("the app edits the placement");
    let os = Rect::from_min_size(Pos2::new(at.min.x, y), fitted);
    dock.windows.child_listed(Some(info(true, at)));
    dock.windows.child_info(info(true, os));
    let (actions, commands) = dock.frame(vec![]);
    let placed = placed_by(&commands, os);
    assert_eq!(placed, Rect::from_min_size(Pos2::new(x, y), fitted), "the move keeps the OS Y and fitted size");
    let report = actions
        .iter()
        .find_map(|action| match action {
            Action::SetNative { placement, .. } => placement.as_ref(),
            _ => None,
        })
        .expect("the dock reports the merged position");
    let read = native::native_place(&dock.windows.ctx, &dock.workspace.layout().floating[0], viewport).expect("the palette is known");
    assert_eq!(report.position(), Some(placed.min.into()));
    assert_eq!(report.normal.size, <[f32; 2]>::from(fitted));
    assert_eq!(read.normal.size, report.normal.size);
}

#[trial]
fn os_minimized_native_palettes_keep_their_last_on_screen_geometry() {
    for collapsed in [false, true] {
        let mut dock = NativeDock::on(Os::Windows, Arc::new(FakeSystem::new()));
        if collapsed {
            Arc::make_mut(&mut dock.workspace).apply(Action::set_iconic(1, true), false, |_| Permissions::ALL).expect("the column collapses");
        }
        let viewport = dock.palette.expect("the palette opened");
        let mut at = FLOAT_AT;
        for _ in 0..3 {
            placed_frame(&mut dock, vec![], &mut at);
        }
        let read = |dock: &NativeDock| {
            native::native_place(&dock.windows.ctx, &dock.workspace.layout().floating[0], viewport).expect("the palette is known")
        };
        let before = read(&dock);
        assert!(before.normal.size[0] > 0.0 && before.normal.size[1] > 0.0);
        let minimized = Rect::from_min_size(Pos2::new(-32000.0, -32000.0), Vec2::ZERO);
        dock.windows.child_info(ViewportInfo { minimized: Some(true), ..info(false, minimized) });
        let (actions, commands) = dock.frame(vec![]);
        assert!(actions.iter().all(|action| !matches!(action, Action::SetNative { .. })), "temporary geometry produces no report: {actions:?}");
        assert_eq!(placed_by(&commands, at), at, "no geometry is sent while minimized");
        let held = read(&dock);
        assert_eq!((held.position(), held.normal.size), (before.position(), before.normal.size));
        let restored = at.translate(Vec2::new(50.0, 20.0));
        dock.windows.child_info(info(true, restored));
        dock.frame(vec![]);
        let after = read(&dock);
        assert_ne!(after.position(), before.position(), "restoring resumes tracking OS moves");
        assert_eq!(after.normal.size, before.normal.size);

        dock.windows.child_info(ViewportInfo { maximized: Some(true), ..info(true, MAIN_AT) });
        dock.frame(vec![]);
        dock.windows.child_info(ViewportInfo { minimized: Some(true), native_pixels_per_point: Some(1.0), ..ViewportInfo::default() });
        dock.frame(vec![]);
        let held = read(&dock);
        assert_eq!((held.position(), held.normal.size), (after.position(), after.normal.size), "an absent rect preserves the last normal place");
    }
}

#[trial]
fn a_held_palette_keeps_a_runtime_placement_read_after_the_dock_drew() {
    use craft_host::target::WindowState;
    use craft_ui::runtime::windows::{WindowAction, WindowHost};

    for (state, collapsed) in
        [(WindowState::Minimized, false), (WindowState::Minimized, true), (WindowState::Maximized, false), (WindowState::Fullscreen, false)]
    {
        let mut dock = NativeDock::on(Os::Windows, Arc::new(FakeSystem::new()));
        let viewport = dock.palette.expect("the palette opened");
        let mut shown = FLOAT_AT;
        if collapsed {
            let rect = dock.workspace.layout().floating[0].rect;
            Arc::make_mut(&mut dock.workspace)
                .apply_all([Action::move_floating_with_edge(1, rect, Some(DockEdge::End)), Action::set_iconic(1, true)], false, |_| Permissions::ALL)
                .expect("the palette collapses against its right edge");
            for _ in 0..3 {
                placed_frame(&mut dock, vec![], &mut shown);
            }
        }
        let saved = dock.workspace.layout().floating[0].native.clone().expect("the workspace has a placement");
        let offset = Vec2::new(50.0, 30.0);
        let mut latest = None;
        dock.windows.frame(vec![], vec![], |ui| {
            let window = &dock.workspace.layout().floating[0];
            let out =
                DockArea::new("Native dock", Bind::given(Arc::clone(&dock.workspace)), &dock.specs, &mut Palettes, DockConfig::default()).show(ui);
            assert!(out.actions.iter().all(|action| !matches!(action, Action::SetNative { .. })), "there is no placement report outstanding");
            let host = WindowHost::of(ui.ctx());
            assert!(host.act(viewport, WindowAction::SetOuterPosition(shown.min + offset)));
            if !collapsed {
                assert!(host.act(viewport, WindowAction::SetInnerSize(shown.size() + offset)));
            }
            latest = native::native_place(ui.ctx(), window, viewport);
        });
        let latest = latest.expect("the app read the new normal placement");
        assert_eq!(latest.position().map(Pos2::from), saved.position().map(|pos| Pos2::from(pos) + offset));
        let expected_size = if collapsed { saved.normal.size } else { (shown.size() + offset).into() };
        assert_eq!(latest.normal.size, expected_size);

        // The main window's listing can lag the palette's own report.
        dock.windows.child_listed(Some(info(true, shown)));
        dock.windows.child_info(ViewportInfo {
            minimized: Some(state == WindowState::Minimized),
            maximized: Some(state == WindowState::Maximized),
            fullscreen: Some(state == WindowState::Fullscreen),
            ..info(false, Rect::ZERO)
        });
        for _ in 0..2 {
            let (_, commands) = dock.frame(vec![]);
            assert!(placing(&commands).is_empty(), "holding the palette sends no geometry: {commands:?}");
            let window = &dock.workspace.layout().floating[0];
            let read = native::native_place(&dock.windows.ctx, window, viewport).expect("the app can still read the placement");
            let installed = window.native.as_ref().expect("the workspace has a placement");
            for place in [installed, &read] {
                assert_eq!((place.position(), place.normal.size), (latest.position(), latest.normal.size), "{state:?}, collapsed {collapsed}");
            }
        }
    }
}

#[trial]
fn expanding_an_os_minimized_native_palette_keeps_its_expanded_placement() {
    expand_while_os_minimized(true, (false, false));
}

#[trial]
fn restoring_the_groups_of_an_os_minimized_native_palette_keeps_its_expanded_placement() {
    expand_while_os_minimized(false, (false, false));
}

#[trial]
fn expanding_an_os_maximized_or_fullscreen_native_palette_keeps_its_expanded_placement() {
    for collapsed in [true, false] {
        for fullscreen in [false, true] {
            expand_while_os_minimized(collapsed, (!fullscreen, fullscreen));
        }
    }
}

/// Shrinks the palette, lets the OS hold it (minimized, or `(maximized, fullscreen)` when either is set), expands it
/// in the model, and restores it.
fn expand_while_os_minimized(collapsed: bool, (maximized, fullscreen): (bool, bool)) {
    let mut dock = NativeDock::on(Os::Windows, Arc::new(FakeSystem::new()));
    let viewport = dock.palette.expect("the palette opened");
    let rect = dock.workspace.layout().floating[0].rect;
    let expanded = dock.workspace.layout().floating[0].native.clone().expect("the palette has a placement");
    let (shrink, expand) = if collapsed {
        (Action::set_iconic(1, true), Action::set_iconic(1, false))
    } else {
        (Action::set_minimized(1, true), Action::set_minimized(1, false))
    };
    Arc::make_mut(&mut dock.workspace)
        .apply_all([Action::move_floating_with_edge(1, rect, Some(DockEdge::End)), shrink], false, |_| Permissions::ALL)
        .expect("the palette shrinks against its right edge");
    let mut strip = FLOAT_AT;
    for _ in 0..3 {
        placed_frame(&mut dock, vec![], &mut strip);
    }
    assert!(strip.height() < expanded.normal.size[1], "the OS saw the strip before it held the window");
    if collapsed {
        assert!(strip.width() < expanded.normal.size[0] && strip.left() > FLOAT_AT.left(), "the strip sits at the expanded right edge");
    }

    let held_infos = if maximized || fullscreen {
        let held = ViewportInfo { maximized: Some(maximized), fullscreen: Some(fullscreen), ..info(true, MAIN_AT) };
        [held.clone(), ViewportInfo { outer_rect: None, ..held }]
    } else {
        [
            ViewportInfo { minimized: Some(true), ..info(false, Rect::ZERO) },
            ViewportInfo { minimized: Some(true), native_pixels_per_point: Some(1.0), ..ViewportInfo::default() },
        ]
    };
    dock.windows.child_info(held_infos[0].clone());
    dock.frame(vec![]);
    Arc::make_mut(&mut dock.workspace).apply(expand, false, |_| Permissions::ALL).expect("the model expands the palette while the OS holds it");
    for held in held_infos {
        dock.windows.child_info(held);
        let (actions, commands) = dock.frame(vec![]);
        let window = &dock.workspace.layout().floating[0];
        let installed = window.native.as_ref().expect("the installed placement");
        assert_eq!(installed.normal.size, expanded.normal.size, "expanding while the OS holds the window keeps the saved size");
        assert_eq!(installed.position(), expanded.position(), "expanding while the OS holds the window keeps the saved corner");
        assert!(actions.iter().all(|action| !matches!(action, Action::SetNative { .. })), "the strip produces no placement edit");
        assert_eq!(placed_by(&commands, strip), strip, "no geometry is sent while the OS holds the window");
        let read = native::native_place(&dock.windows.ctx, window, viewport).expect("the placement remains readable");
        assert_eq!(read, *installed);
    }

    dock.windows.child_info(info(true, strip));
    placed_frame(&mut dock, vec![], &mut strip);
    assert_eq!(Some(<[f32; 2]>::from(strip.min)), expanded.position(), "the restored window uses the expanded corner");
    assert_eq!(<[f32; 2]>::from(strip.size()), expanded.normal.size, "the restored window uses the expanded size");
}

/// A palette with no placement whose first report is maximized or full screen records no normal placement until the
/// OS shows its normal rect.
#[trial]
fn a_first_maximized_or_fullscreen_report_records_no_normal_placement() {
    for fullscreen in [false, true] {
        let palette = Floating::single(101, vec![1], 0, Rect::from_min_size(Pos2::new(40.0, 40.0), FLOAT_AT.size()));
        let mut dock = NativeDock::unopened(Os::Windows, Arc::new(FakeSystem::new()), palette, false, 0);
        dock.windows.child_info(ViewportInfo { maximized: Some(!fullscreen), fullscreen: Some(fullscreen), ..info(true, MAIN_AT) });
        for _ in 0..3 {
            dock.frame(vec![]);
        }
        let viewport = dock.palette.expect("the palette opened");
        assert_eq!(dock.workspace.layout().floating[0].native, None, "the held rect is not recorded as a normal placement");
        assert_eq!(native::native_place(&dock.windows.ctx, &dock.workspace.layout().floating[0], viewport), None, "nothing is readable yet");

        dock.windows.child_info(info(true, FLOAT_AT));
        dock.frame(vec![]);
        let place = dock.workspace.layout().floating[0].native.clone().expect("the normal report records the placement");
        assert_eq!(place.normal.size, <[f32; 2]>::from(FLOAT_AT.size()), "the normal rect supplies the size");
        assert_eq!((place.maximized, place.fullscreen), (false, false));
    }
}

/// A report with only an inner rect at a new scale keeps the saved outer corner: in desktop points on macOS, which
/// places windows by points, and in desktop pixels elsewhere.
#[trial]
fn an_inner_only_report_at_a_new_scale_keeps_the_saved_corner() {
    for os in [Os::Mac, Os::Windows] {
        let mut dock = NativeDock::on(os, Arc::new(FakeSystem::new()));
        let viewport = dock.palette.expect("the palette opened");
        let before = dock.workspace.layout().floating[0].native.clone().expect("the palette has a placement");
        dock.windows.child_info(ViewportInfo { outer_rect: None, ..scaled(true, FLOAT_AT, 2.0) });
        dock.frame(vec![]);
        let model = dock.workspace.layout().floating[0].native.clone().expect("the palette has a placement");
        assert_eq!(model.scale, 2.0, "{os:?}: the report's scale is recorded");
        if os == Os::Mac {
            assert_eq!(model.position(), before.position(), "macOS keeps the corner in points");
        } else {
            assert_eq!(model.position_px, before.position_px, "{os:?} keeps the corner in pixels");
        }
        let read = native::native_place(&dock.windows.ctx, &dock.workspace.layout().floating[0], viewport).expect("the placement is readable");
        assert_eq!(read.position(), model.position(), "{os:?}: a read agrees with the model");
    }
}

#[trial]
fn minimizing_a_native_palette_with_only_an_inner_rect_keeps_its_saved_position() {
    for collapsed in [false, true] {
        let mut dock = NativeDock::on(Os::Windows, Arc::new(FakeSystem::new()));
        if collapsed {
            let rect = dock.workspace.layout().floating[0].rect;
            Arc::make_mut(&mut dock.workspace)
                .apply_all([Action::move_floating_with_edge(1, rect, Some(DockEdge::End)), Action::set_iconic(1, true)], false, |_| Permissions::ALL)
                .expect("the column collapses against its right edge");
        }
        let mut at = FLOAT_AT;
        for _ in 0..3 {
            placed_frame(&mut dock, vec![], &mut at);
        }
        let viewport = dock.palette.expect("the palette opened");
        let before = dock.workspace.layout().floating[0].native.clone().expect("the normal placement");
        let inner = at.translate(Vec2::new(15.0, 30.0));
        dock.windows.child_info(ViewportInfo { outer_rect: None, ..info(true, inner) });
        dock.frame(vec![]);
        let model = dock.workspace.layout().floating[0].native.as_ref().expect("the normal placement");
        assert_eq!(model.position(), before.position(), "an inner rect leaves the saved position alone");
        let host = craft_ui::runtime::windows::WindowHost::of(&dock.windows.ctx);
        assert_eq!(host.facts(viewport).expect("the child reports its inner rect").outer, None);

        dock.windows.child_info(ViewportInfo { minimized: Some(true), ..info(false, Rect::ZERO) });
        let (actions, _) = dock.frame(vec![]);
        assert!(!actions.iter().any(|action| matches!(action, Action::SetNative { .. })), "minimizing changes no normal geometry: {actions:?}");
        for place in [host.placement(viewport, None), host.observed_placement(viewport, None)] {
            let place = place.expect("the normal size is known");
            assert_eq!(place.normal.size, <[f32; 2]>::from(inner.size()));
            assert_eq!(place.position(), None, "the inner origin cannot supply an outer position");
        }
    }
}

#[trial]
fn resizing_a_native_palette_with_only_an_inner_rect_sends_no_inferred_position() {
    use craft_ui::runtime::windows::{WindowAction, WindowHost};

    let mut dock = NativeDock::on(Os::Mac, Arc::new(FakeSystem::new()));
    let viewport = dock.palette.expect("the palette opened");
    // Keep the reported origin steady so the mount has no independent position to send.
    let inner = FLOAT_AT;
    dock.windows.child_info(ViewportInfo { outer_rect: None, ..info(true, inner) });
    dock.frame(vec![]);
    let commanded = inner.min + Vec2::splat(25.0);
    for position in [None, Some(commanded)] {
        let size = inner.size() + Vec2::new(0.0, 50.0);
        let out = dock.windows.frame(vec![], vec![], |ui| {
            DockArea::new("Native dock", Bind::bound(&mut dock.workspace), &dock.specs, &mut Palettes, DockConfig::default()).show(ui);
            let host = WindowHost::of(ui.ctx());
            if let Some(position) = position {
                assert!(host.act(viewport, WindowAction::SetOuterPosition(position)));
            }
            assert!(host.act(viewport, WindowAction::SetInnerSize(size)));
        });
        let commands: Vec<_> = out.commands.into_iter().filter_map(|(id, command)| (id == viewport).then_some(command)).collect();
        assert!(commands.contains(&ViewportCommand::InnerSize(size)));
        let last = position.map_or(ViewportCommand::InnerSize(size), ViewportCommand::OuterPosition);
        assert_eq!(placing(&commands).last().copied(), Some(&last), "a resize only preserves a known outer position");
    }
}

#[trial]
fn a_native_palette_that_opens_os_minimized_waits_for_normal_geometry() {
    let mut dock = NativeDock::unopened(Os::Windows, Arc::new(FakeSystem::new()), float(), false, 0);
    let minimized = Rect::from_min_size(Pos2::new(-32000.0, -32000.0), Vec2::ZERO);
    dock.windows.child_info(ViewportInfo { minimized: Some(true), ..info(false, minimized) });
    for _ in 0..2 {
        let (actions, _) = dock.frame(vec![]);
        assert!(actions.iter().all(|action| !matches!(action, Action::SetNative { .. })), "no normal geometry has been reported");
    }
    let viewport = dock.palette.expect("the palette opened");
    assert!(native::native_place(&dock.windows.ctx, &dock.workspace.layout().floating[0], viewport).is_none());
    dock.windows.child_info(info(true, FLOAT_AT));
    dock.frame(vec![]);
    let place =
        native::native_place(&dock.windows.ctx, &dock.workspace.layout().floating[0], viewport).expect("the restored palette reports its place");
    assert_eq!((place.position(), place.normal.size), (Some(FLOAT_AT.min.into()), FLOAT_AT.size().into()));
}

#[trial]
fn a_float_going_native_ends_its_keyboard_gesture_before_another_float_resizes() {
    use craft_ui::runtime::commands::{self, FireSource, WindowCommand};
    use craft_ui::testing::focus::{AccessActionKind, access_request};

    #[derive(PlainData)]
    struct Mounts;

    impl PanelSpecs<u32> for Mounts {
        fn spec(&self, panel: &u32) -> PanelSpec {
            PanelSpec::new(PALETTE_TITLE).allow_native(*panel == 1)
        }
    }

    struct FocusButtons<'a>(&'a [Cell<egui::Id>; 2]);

    impl DockPanels<u32> for FocusButtons<'_> {
        fn body(&mut self, panel: &u32, ui: &mut Ui, _: &mut BodyCx<'_>) {
            let button = Button::new("Focus").show(ui);
            self.0[(*panel - 1) as usize].set(button.response.id);
        }
    }

    for command in [WindowCommand::Move, WindowCommand::Size] {
        let os = Os::Windows;
        let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), Arc::new(FakeSystem::new())));
        windows.root_info(info(true, MAIN_AT));
        windows.child_info(info(false, FLOAT_AT));
        let first = float();
        let second = Floating::single(first.id + 1, vec![2], 0, first.rect.translate(Vec2::new(350.0, 0.0)));
        let mut workspace = Arc::new(Workspace::new(Layout::new(None, vec![first, second])));
        let buttons = [Cell::new(egui::Id::NULL), Cell::new(egui::Id::NULL)];
        let native = Cell::new(false);
        let specs = Tracked::new(Mounts);
        let frame = |workspace: &mut Arc<Workspace<u32>>, events| {
            let mut output = None;
            let mut edits = craft_behavior::EditEvents::new();
            windows.frame(events, vec![], |ui| {
                let config = DockConfig::default().native_windows(native.get());
                let mut drawn = DockArea::new("Dock", Bind::bound(workspace), &specs, &mut FocusButtons(&buttons), config).show(ui);
                edits.extend(std::mem::take(&mut drawn.edit));
                output = Some(drawn);
            });
            let mut output = output.expect("the dock draws");
            output.edit = edits;
            output
        };
        let focus = |workspace: &mut Arc<Workspace<u32>>, index: usize| {
            let target = buttons[index].get();
            assert_ne!(target, egui::Id::NULL, "the float drew a button");
            frame(workspace, vec![access_request(AccessActionKind::Focus, target)]);
            assert_eq!(frame(workspace, vec![]).focused, Some(index as u32 + 1), "focus enters the float");
        };
        frame(&mut workspace, vec![]);
        frame(&mut workspace, vec![]);
        focus(&mut workspace, 0);
        assert!(commands::fire(&windows.ctx, command, FireSource::Menu));
        let began = (0..3).any(|_| frame(&mut workspace, vec![]).edit.iter().any(|event| matches!(event, EditEvent::Begin { .. })));
        assert!(began, "the first float begins a keyboard {command:?} gesture");

        native.set(true);
        let switched = frame(&mut workspace, vec![]);
        assert!(switched.windows.iter().any(|(panel, _)| *panel == 1));
        focus(&mut workspace, 1);
        assert!(commands::fire(&windows.ctx, WindowCommand::Size, FireSource::Menu));
        frame(&mut workspace, vec![]);
        let before = workspace.layout().floating[1].rect;
        frame(&mut workspace, vec![key_press(Key::ArrowRight, Modifiers::SHIFT)]);
        assert!(workspace.layout().floating[1].rect.width() > before.width(), "the second float resizes before commit");
        assert_eq!(switched.edit.cancel_reason(), Some(craft_behavior::value::CancelReason::Removed));
        let committed = frame(&mut workspace, vec![key_press(Key::Enter, Modifiers::NONE)]);
        assert!(committed.edit.iter().any(|event| matches!(event, EditEvent::Commit { .. })));
    }
}

/// A resize whose commit the permissions refuse ends as a refused cancel at the rect the resize began with.
#[trial]
fn a_refused_resize_commit_restores_the_starting_rect() {
    let windows = Windows::new();
    windows.root_info(info(true, MAIN_AT));
    let palette = float();
    let mut workspace = Arc::new(Workspace::new(Layout::new(Some(Node::tabs(vec![2], 0)), vec![palette.clone()])));
    let allowed = Specs::with(Permissions::ALL);
    let mut fixed = Permissions::ALL;
    fixed.movable = false;
    let refused = Specs::with(fixed);
    let refuse = Cell::new(false);
    let run = |workspace: &mut Arc<Workspace<u32>>, events| {
        let mut output = None;
        windows.frame(events, vec![], |ui| {
            let specs = if refuse.get() { &refused } else { &allowed };
            let config = DockConfig::default().native_windows(false);
            output = Some(DockArea::new("Dock", Bind::bound(workspace), specs, &mut Palettes, config).show(ui));
        });
        output.expect("the dock draws")
    };
    run(&mut workspace, vec![]);
    let grip = run(&mut workspace, vec![])
        .sources
        .iter()
        .find(|source| matches!(source.kind, SourceKind::WindowResize(1, ResizeEdge::Right)))
        .expect("the float has a grip")
        .rect
        .center();
    let end = grip + Vec2::new(48.0, 0.0);
    for events in [vec![moved(grip)], vec![press(grip)], vec![moved(grip.lerp(end, 0.5))], vec![moved(end)]] {
        run(&mut workspace, events);
    }
    assert!(workspace.layout().floating[0].rect.width() > palette.rect.width(), "the resize lands before release");
    refuse.set(true);
    let released = run(&mut workspace, vec![release(end)]);
    assert_eq!(released.edit.cancel_reason(), Some(craft_behavior::value::CancelReason::Refused));
    assert!(!released.edit.iter().any(|event| matches!(event, EditEvent::Commit { .. })), "the refused resize does not commit");
    assert_eq!(workspace.layout().floating[0].rect, palette.rect, "the refused resize returns to its starting rect");
}

#[trial]
fn closing_or_hiding_a_resizing_float_preserves_a_second_floats_move_and_resize() {
    for close in [true, false] {
        let windows = Windows::new();
        windows.root_info(info(true, MAIN_AT));
        let palette = float();
        let mut workspace = Arc::new(Workspace::new(Layout::new(Some(Node::tabs(vec![2], 0)), vec![palette.clone()])));
        let hide_first = Cell::new(false);
        let keep = Tracked::new(BTreeSet::from([PanelKey::of(&2u32)]));
        let run = |workspace: &mut Arc<Workspace<u32>>, events| {
            let mut output = None;
            windows.frame(events, vec![], |ui| {
                let hide = if hide_first.get() { HidePanels::Except(&keep) } else { HidePanels::None };
                output = Some(
                    DockArea::new(
                        "Dock",
                        Bind::bound(workspace),
                        &Specs::with(Permissions::ALL),
                        &mut Palettes,
                        DockConfig::default().native_windows(false),
                    )
                    .hide(hide)
                    .show(ui),
                );
            });
            output.expect("the dock draws")
        };
        run(&mut workspace, vec![]);
        let grip = run(&mut workspace, vec![])
            .sources
            .iter()
            .find(|source| matches!(source.kind, SourceKind::WindowResize(1, ResizeEdge::Right)))
            .expect("the float has a grip")
            .rect
            .center();
        let end = grip + Vec2::new(48.0, 0.0);
        for events in [vec![moved(grip)], vec![press(grip)], vec![moved(grip.lerp(end, 0.5))], vec![moved(end)]] {
            run(&mut workspace, events);
        }
        assert!(workspace.layout().floating[0].rect.width() > palette.rect.width());
        if close {
            Arc::make_mut(&mut workspace).apply(Action::close(1), false, |_| Permissions::ALL).expect("close during resize");
        } else {
            hide_first.set(true);
        }
        let interrupted = run(&mut workspace, vec![release(end)]);
        let start = palette.rect;
        let first = workspace.layout().floating.iter().find(|window| window.id == palette.id);
        assert_eq!(first.map(|window| window.rect), (!close).then_some(start), "a hidden float returns to its starting rect");
        let replayed = interrupted.actions.iter().any(|action| matches!(action, Action::MoveFloating { panel: 1, rect, .. } if *rect == start));
        assert_eq!(replayed, !close, "the actions restore a hidden float's starting rect for a host that replays them");
        Arc::make_mut(&mut workspace).apply(Action::float(2, start), false, |_| Permissions::ALL).expect("open the second float");
        run(&mut workspace, vec![]);
        run(&mut workspace, vec![]);
        let row = start.min + ROW_AT.to_vec2();
        let by = Vec2::new(60.0, 40.0);
        let mut standalone = false;
        for events in [vec![moved(row)], vec![press(row)], vec![moved(row + by / 2.0)], vec![moved(row + by)], vec![release(row + by)], vec![]] {
            let output = run(&mut workspace, events);
            standalone |= output.edit.iter().any(|event| match event {
                EditEvent::Set { after, .. } => after.layout().floating.iter().any(|window| window.contains(&2) && window.rect.min != start.min),
                _ => false,
            });
        }
        let second_rect = |workspace: &Workspace<u32>| {
            workspace.layout().floating.iter().find(|window| window.contains(&2)).expect("the second float is open").rect
        };
        let moved_rect = second_rect(&workspace);
        assert_ne!(moved_rect.min, start.min, "the second float saves its move");
        assert!(standalone, "the move belongs to its own edit");

        let grip = run(&mut workspace, vec![])
            .sources
            .into_iter()
            .find(|source| matches!(source.kind, SourceKind::WindowResize(2, ResizeEdge::Right)))
            .expect("the second float has a grip")
            .rect
            .center();
        let end = grip + Vec2::new(48.0, 0.0);
        for events in [vec![moved(grip)], vec![press(grip)], vec![moved(grip.lerp(end, 0.5))], vec![moved(end)]] {
            run(&mut workspace, events);
        }
        assert!(second_rect(&workspace).width() > moved_rect.width(), "the second float resizes before release");
        let released = run(&mut workspace, vec![release(end)]);
        assert!(released.edit.iter().any(|event| matches!(event, EditEvent::Commit { .. })), "the second resize commits");
        assert_eq!(interrupted.edit.cancel_reason(), Some(craft_behavior::value::CancelReason::Removed));
    }
}
