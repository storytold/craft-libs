//! `AppShell`: the window skeleton. An ordered stack of top bars starting with the title bar, bottom bars, start and end
//! rails, and the body in what is left. Each bar and rail is a container on `Mount::Pane`, so F6 pane focus and the
//! name of each region come from the pipeline.

mod dialogs;
#[cfg(feature = "suite")]
pub(crate) mod stories;

pub use self::dialogs::{ShellDialogsCx, WindowDialogs};
use super::canvas_shell::slots as keys;
use super::options_place::{
    DOCKING_OPACITY, DockedBarGrip, FloatingBar, FloatingBarGrip, FloatingOptionsBar, OptionsBarDrag, OptionsBarLayer, OptionsBarPlace,
    OptionsSlotOf, PlaceTarget,
};
use super::regions::{Claim, SlotSize, layout, layout_with_cover};
use super::reveal::{Aim, Reveal, Tracking, clear_strips};
use super::screen_mode::{FollowBy, ScreenMode, ScreenModeCommands, ScreenModeFollow, ScreenModeSet};
use super::title_bar::PageBand;
use super::words::ShellWords;
use crate::contract::overlay::{PopupRegion, Resize, layer_above_background_at};
use crate::contract::{
    Bind, BodyCx, BodyLayout, Common, Component, Container, ContainerProps, Cx, DragBand, DropZone, HeaderRegion, MemoView, Mount, NoValue, OsFile,
    OsFiles, Outcome, Overlay, PaneEdge, Pointer as _, Props as _, Remember as _, Role, ShellPane, ShowContainer as _, Sizing,
};
use crate::layout_components::Stack;
use crate::notices::ToastStack;
use crate::popover::WholeWindow;
use crate::runtime::commands::{CommandAccess as _, CommandScope, CommandSet as _};
use crate::runtime::drag::{self, zone_target};
use crate::runtime::egui::pass;
use crate::runtime::env::{AppValues, BodyMode, Env, Label, RevealEdge, ShellCx, ShellEntry, ShellRegions, SlotKey, WindowKey, with_env};
use crate::runtime::focus::{FocusPolicy, note_floating_windows};
use crate::runtime::frame::{note_shell, request_repaint_after, shell_root, take_chrome_toggles};
use crate::runtime::memory::{self, sub};
use crate::runtime::overlay::{CloseReason, OpenFilter, any_open, open_popups, request_close_when_shown};
use crate::runtime::pointer;
use crate::runtime::windows::{WindowAction, WindowHost};
use crate::shell::Slot;
use crate::style::{ComponentStyle, StyleCx, SurfaceKind, UiTokens};
use craft_behavior::{EditEvent, Metrics, Mixed, Sense};
use egui::{Context, Rect, Response, Ui, UiBuilder, ViewportId, pos2};
use std::sync::Arc;

/// The closure that fills a region.
pub(super) type RegionFn<'a> = Box<dyn FnMut(&mut Ui, &mut BodyCx<'_>) + 'a>;

/// The closure that fills a region, as a `func` prop.
pub(super) struct RegionBody<'a>(pub(super) RegionFn<'a>);

impl<'a> RegionBody<'a> {
    /// The body that runs `body`.
    pub(super) fn new(body: impl FnMut(&mut Ui, &mut BodyCx<'_>) + 'a) -> Self {
        RegionBody(Box::new(body))
    }
}

/// The closure that fills a slot or the body of an `AppShell`; it gets the app state the shell is shown with.
type SlotFn<'a, S> = Box<dyn FnMut(&mut Ui, &mut BodyCx<'_>, &mut S) + 'a>;

/// The closure that fills the body of an `AppShell`, as a `func` prop.
struct SlotBody<'a, S>(SlotFn<'a, S>);

impl<'a, S> SlotBody<'a, S> {
    /// The body that runs `body`.
    fn new(body: impl FnMut(&mut Ui, &mut BodyCx<'_>, &mut S) + 'a) -> Self {
        SlotBody(Box::new(body))
    }
}

/// The host's version of what a slot or the page shows, read from the app state at the slot's turn in the pass; `None`
/// runs the slot in every pass.
type VersionFn<'a, S> = Box<dyn Fn(&S) -> Option<u64> + 'a>;

/// Where and how one slot shows: everything its pane and its content take from the shell besides the app.
#[derive(Clone, crate::contract::MemoProps)]
struct SlotPlace {
    key: SlotKey,
    /// The surface of the pane ([`Placed::surface`]).
    surface: SurfaceKind,
    edge: PaneEdge,
    /// The slot's extent along its edge, as it was laid out.
    extent: f32,
    /// The pane's rect, or for a slot sized by its content the room it can grow into.
    room: Rect,
    /// The slot is as large as its content ([`SlotSize::Content`]).
    by_content: bool,
    /// The title slot mirrors with the traffic lights at the right end.
    mirrored: bool,
    /// The floating options bar's top-left corner and its opacity: the bar is a movable layer over the body, bounded by
    /// `room`.
    floating: Option<(egui::Pos2, f32)>,
    fixed_float: Option<(Rect, f32)>,
    /// Where the floating options bar sized by its content last showed.
    floating_at: Option<Rect>,
    label: Option<Label>,
    /// The region the popups opened in a top or bottom slot stay inside: for a bottom slot, above the bottom slots
    /// outside it, so a status bar's menu opens right above its control; for a top slot, above every bottom slot, so
    /// a title bar's menu drops over the slots below it. `None` keeps the body's region.
    popups: Option<Rect>,
    /// The shell lies over the desktop, where a bar keeps no room for frame buttons.
    over_desktop: bool,
}

/// A versioned slot as a memoized view: its pane and its content replay while the host's version holds and no input
/// reaches the slot.
#[derive(crate::contract::MemoProps)]
struct SlotView<'v, 'a, S> {
    version: u64,
    place: SlotPlace,
    #[memo_props(covered_by = "version", reason = "the host's version holds everything the slot shows of the app")]
    add: &'v mut SlotFn<'a, S>,
    #[memo_props(covered_by = "version", reason = "the host's version holds everything the slot shows of the app")]
    app: &'v mut S,
}

fn slot_view<S>(view: &mut SlotView<'_, '_, S>, ui: &mut Ui) -> (Rect, bool) {
    let drawn = show_slot(ui, &view.place, view.add, view.app);
    // A pane takes no room in flow; the run covers it, so the pointer over the slot, and nowhere else, runs it. A
    // floating bar's layer is its own.
    if view.place.floating.is_none() {
        ui.expand_to_include_rect(drawn.0);
    }
    drawn
}

/// Shows one slot at `place`: its chrome pane with `add` in it, or the floating options bar's layer. Returns the pane's
/// or the layer's rect, and whether it came from a real run (a sizing pass's run is not what shows).
fn show_slot<S>(ui: &mut Ui, place: &SlotPlace, add: &mut SlotFn<'_, S>, app: &mut S) -> (Rect, bool) {
    let SlotPlace { key, surface, edge, extent, room, by_content, mirrored, floating, fixed_float, floating_at, label, popups, over_desktop: _ } =
        place.clone();
    let slot_of = OptionsSlotOf(Env::of(ui).get::<ShellEntry>().0.filter(|_| key == keys::OPTIONS).map(|shell| shell.reveals_key()));
    let options = key == keys::OPTIONS;
    if let Some((rect, strip_width)) = fixed_float {
        let opacity = floating.map_or(1.0, |(_, opacity)| opacity);
        let overlay = Overlay::floating().modeless().placed(rect).body_scroll(false).opacity(opacity);
        let layer = FloatingBar::new(overlay, label, BodyLayout::TopRow, slot_of).id_salt(("slot", key)).show(ui, |ui, bcx| {
            let body = ui.max_rect();
            let strip = FloatingBarGrip(Some((body, strip_width * (body.width() / rect.width()))));
            ui.set_clip_rect(ui.clip_rect().intersect(body));
            with_env(
                ui,
                |overrides| {
                    overrides.values.set(strip);
                },
                |ui| with_bar_layer(ui, options, |ui| add(ui, bcx, app)),
            );
        });
        return (layer.output.response.rect, !ui.is_sizing_pass());
    }
    if let Some((corner, opacity)) = floating {
        let overlay = Overlay::floating().modeless().bounds(room).placed_at(corner).body_scroll(false).opacity(opacity);
        let layer = FloatingBar::new(overlay, label, BodyLayout::stack(), slot_of)
            .shown_at(floating_at)
            .id_salt(("slot", key))
            .show(ui, |ui, bcx| with_bar_layer(ui, options, |ui| add(ui, bcx, app)));
        return (layer.output.response.rect, !ui.is_sizing_pass());
    }
    // A slot sized by its content is as large as its content from its outer edge, in the room it can grow into; any
    // other slot takes its extent and fills its rect.
    let pane = ShellPane::new(key).edge(edge);
    let pane = if by_content { pane.at_content_extent(room) } else { pane.extent(extent).at(room) };
    // Every slot is a chrome pane: it paints the surface of its bar or rail under it and the rule toward the body.
    let mut region = ShellRegion::chrome(pane).surface(surface).id_salt(("slot", key));
    region.slot_of = Some(slot_of);
    // A slot sized by its content stacks it from the slot's outer edge: a top pane's own layout centres one line in its
    // height, which would lay a strip and the row under it side by side.
    if by_content {
        region.props = region.props.layout(BodyLayout::stack());
    }
    if let Some(label) = label {
        region = region.label(label);
    }
    // Under a frame the OS draws (macOS), the status bar's free part moves the window, as the title bar's does: a band
    // under the bar's controls, so they keep their presses. Elsewhere the bar stays out of the window's caption regions.
    if key == keys::STATUS && matches!(WindowHost::of(ui.ctx()).frame(), super::Frame::Inset(_)) {
        region.props = region.props.header(HeaderRegion::new().band(DragBand::Move).inline(true));
    }
    if let Some(popups) = popups {
        region = region.popups(popups);
    }
    if !by_content {
        region.props = region.props.fixed_extent();
        let shown = region.show(ui, |ui, bcx| {
            let bar = DockedBarGrip(options.then(|| ui.max_rect()));
            with_env(
                ui,
                |overrides| {
                    overrides.values.set(bar);
                },
                |ui| in_lights_flow(ui, mirrored, |ui| with_bar_layer(ui, options, |ui| add(ui, bcx, app))),
            )
        });
        return (shown.output.response.rect, !ui.is_sizing_pass());
    }
    // A top or bottom slot's content fills its width and is as tall as it is; a rail's is as wide as it is. Only the
    // slot's own real run counts: a run in a sizing pass (the scope's measuring run, which alone runs for a shell out of
    // sight) is not what shows.
    let along_x = matches!(edge, PaneEdge::Start | PaneEdge::End);
    let shown = region.show(ui, |ui, bcx| {
        let stack = if along_x { Stack::new() } else { Stack::new().fill_width() };
        stack.show(ui, |ui, _| in_lights_flow(ui, mirrored, |ui| with_bar_layer(ui, options, |ui| add(ui, bcx, app))));
        !ui.is_sizing_pass()
    });
    (shown.output.response.rect, shown.inner == Some(true))
}

/// Runs `body` with the layer it shows on set as the options bar's when `options`, else as it is.
fn with_bar_layer<R>(ui: &mut Ui, options: bool, body: impl FnOnce(&mut Ui) -> R) -> R {
    if !options {
        return body(ui);
    }
    let layer = OptionsBarLayer(Some(ui.layer_id()));
    with_env(
        ui,
        |overrides| {
            overrides.values.set(layer);
        },
        body,
    )
}

/// Shows a slot at `place`, held to its room: as a memoized view while the host's `version` is given, else run in
/// this pass. The view's content measures under the host's `layout` version when it gives one.
fn shown_slot<S>(ui: &mut Ui, place: SlotPlace, (version, layout): (Option<u64>, Option<u64>), add: &mut SlotFn<'_, S>, app: &mut S) -> (Rect, bool) {
    let room = place.room;
    ui.scope_builder(UiBuilder::new().max_rect(room), |ui| match version {
        Some(version) => {
            let key = place.key;
            let view = MemoView::new(("slot", key), SlotView { version, place, add, app }, slot_view::<S>);
            let view = match layout {
                Some(layout) => view.layout_version(layout),
                None => view,
            };
            view.show(ui).unwrap_or((room, false))
        }
        None => show_slot(ui, &place, add, app),
    })
    .inner
}

/// The full-window page as a memoized view: it replays while the host's version holds and no input reaches it.
#[derive(crate::contract::MemoProps)]
struct PageView<'v, 'a, S> {
    version: u64,
    /// The page's room: the window less nothing, or its body's for a shell as tall as its content.
    room: Rect,
    content_extent: bool,
    #[memo_props(hash = "a command scope is a name")]
    scope: CommandScope,
    label: Label,
    #[memo_props(covered_by = "version", reason = "the host's version holds everything the page shows of the app")]
    add: &'v mut SlotFn<'a, S>,
    #[memo_props(covered_by = "version", reason = "the host's version holds everything the page shows of the app")]
    app: &'v mut S,
}

fn page_view<S>(view: &mut PageView<'_, '_, S>, ui: &mut Ui) -> egui::Id {
    let id = show_page(ui, view.room, view.content_extent, view.scope, view.label.clone(), view.add, view.app);
    ui.expand_to_include_rect(view.room);
    id
}

/// Shows the page's region at `room` with `add` in it; returns the region's id, the root of the page's keys.
fn show_page<S>(ui: &mut Ui, room: Rect, content_extent: bool, scope: CommandScope, label: Label, add: &mut SlotFn<'_, S>, app: &mut S) -> egui::Id {
    let pane = ShellPane::new("page");
    let pane = if content_extent { pane.at_content_extent(room) } else { pane.at(room) };
    let mut region = ShellRegion::pane(pane).label(label);
    region.props = region.props.command_scope(scope);
    region.show(ui, |ui, bcx| add(ui, bcx, app)).output.response.id
}

/// The style of a shell region: the surface comes from the container.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[style(closed = "a plain wrapper, one for the window and one for each pane in it, which the shell places by its slots' sizes")]
#[non_exhaustive]
pub struct ShellRegionStyle {
    /// Padding, the least size and the gap between parts.
    #[style(metrics)]
    metrics: Metrics,
}

/// What a shell region reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct ShellRegionOutput {
    /// The region's response; its rect is the region's place in the window.
    pub response: Response,
    /// The OS files dropped on the window this pass that no other target took; empty unless the region takes them.
    pub dropped_files: Vec<OsFile>,
}

impl Outcome for ShellRegionOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// A region of the window skeleton: the root window's content, the scope that carries the shell to its slots, or one
/// pane (a bar, a rail or the body).
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(container)]
pub struct ShellRegion {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    /// The shell the scope carries to its slots.
    shell: Option<ShellCx>,
    /// The region popups opened inside it are contained in, and the popups opened from those: a scope's, or a bottom
    /// slot's. `None` keeps the inherited region.
    popups: Option<PopupRegion>,
    /// Sets the shell's screen modes for everything inside the region, beside its shell: a `ScreenModeButton` in a
    /// slot reads them with `Env::get`.
    #[prop(name = "with_mode_set", vis = "")]
    mode_set: Option<ScreenModeSet>,
    /// The shell whose slot the region is, for the options bar's slot.
    slot_of: Option<OptionsSlotOf>,
    /// Whether the region senses a press on its own surface, where no child or part takes it (`Sense::SURFACE`).
    #[prop(flag)]
    senses_surface: bool,
    /// Whether the region takes the OS files dropped on its window that no other target took
    /// ([`AppShellOutput::dropped_files`]).
    window_files: bool,
    /// The files taken this pass: `update` writes them, `finish` reports them. A region is built anew every pass, so
    /// nothing outlives it.
    dropped: Vec<OsFile>,
}

impl ShellRegion {
    /// A region with `props` and nothing else set.
    fn with_props(props: ContainerProps) -> Self {
        ShellRegion {
            common: Common::new(),
            props,
            shell: None,
            popups: None,
            mode_set: None,
            slot_of: None,
            senses_surface: false,
            window_files: false,
            dropped: Vec::new(),
        }
    }

    /// The whole content of the window: its edges resize the window where the app draws the frame. It paints the
    /// background surface under everything the shell places, so a gap between parts (a dock's gutter, the room beside
    /// the document tabs) shows the background, never the platform's clear colour. An [`AppShell`] whose window lies
    /// over the desktop ([`WindowHost::set_root_over_desktop`]) leaves it out.
    pub fn window() -> Self {
        Self::with_props(
            ContainerProps::new().mount(Mount::window(Resize::GRIPS)).surface(SurfaceKind::Background).command_scope(ScreenModeCommands::SCOPE),
        )
    }

    /// The content of a shell shown inside a region of another window: it fills its room, answers the screen-mode
    /// commands of its own scope and never frames or resizes the OS window.
    pub fn embedded() -> Self {
        Self::with_props(
            ContainerProps::new().sizing(crate::contract::Sizing::Fill).surface(SurfaceKind::Background).command_scope(ScreenModeCommands::SCOPE),
        )
    }

    /// An inline region that fills its room and sets `shell` for everything inside it.
    pub fn scope(shell: ShellCx) -> Self {
        let props = ContainerProps::new().sizing(crate::contract::Sizing::Fill).command_scope(crate::runtime::commands::CommandScope::APP);
        ShellRegion { shell: Some(shell), popups: Some(PopupRegion::new(None)), ..Self::with_props(props) }
    }

    /// The region's popups, and the popups opened from them, stay inside `rect`.
    fn popups(mut self, rect: Rect) -> Self {
        self.popups = Some(PopupRegion::new(Some(rect)));
        self
    }

    /// The region takes the OS files dropped on its window that no other target takes.
    fn takes_window_files(mut self) -> Self {
        self.window_files = true;
        self
    }

    /// A pane of the window; it fills the room its edge gives it. A top or bottom pane lays its content along its edge
    /// on one line at the middle of its height, so a bar in it fills that height and centres its members there; a
    /// start, end or centre pane stacks its content.
    pub fn pane(pane: ShellPane) -> Self {
        let layout = if matches!(pane.edge, PaneEdge::Top | PaneEdge::Bottom) { BodyLayout::row() } else { BodyLayout::stack() };
        Self::with_props(ContainerProps::new().mount(Mount::Pane(pane)).focus(FocusPolicy::PANE).layout(layout))
    }

    /// A bar or rail pane at an edge of the window: it paints the chrome surface, or the one set with `surface`,
    /// over the whole pane and a divider along its inner edge. A bar or rail inside that is smaller than the pane leaves
    /// no band of the backdrop, and the pane meets the body at the rule.
    pub fn chrome(pane: ShellPane) -> Self {
        let mut region = Self::pane(pane);
        region.props = region.props.surface(SurfaceKind::Chrome).edge_rule(true);
        region
    }
}

impl Component for ShellRegion {
    const ROLE: Role = Role::GROUP;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const OVERLAYS: bool = false;
    type Style = ShellRegionStyle;
    type Output = ShellRegionOutput;

    fn style(_: &StyleCx<'_>, _: ShellRegionStyleKey) -> ShellRegionStyle {
        ShellRegionStyle::default()
    }

    fn sense(&self) -> Sense {
        if self.senses_surface { Sense::SURFACE } else { Sense::empty() }
    }

    fn content_env(&self, _: &Cx<'_, Self>, values: &mut AppValues) {
        if let Some(shell) = &self.shell {
            shell.put(values);
        }
        if let Some(popups) = self.popups {
            values.set(popups);
        }
        if let Some(set) = self.mode_set {
            values.set(set);
        }
        if let Some(slot_of) = self.slot_of {
            values.set(slot_of);
        }
    }

    /// Takes the files dropped on the window that no other target took: a window target lies below every target over a
    /// component, which takes the drop wherever it accepts, and a positional one waits for the pointer, so the target at
    /// the drop's position takes the files first. No veil shows.
    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if !self.window_files {
            return;
        }
        let target = WholeWindow::new(cx.rect).positional().unmarked();
        if let Some(dropped) = cx.window_drop_target::<OsFiles, _>(&target) {
            self.dropped = dropped.files;
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> ShellRegionOutput {
        ShellRegionOutput { response: cx.response.clone(), dropped_files: self.dropped }
    }
}

impl Container for ShellRegion {}

/// One bar or rail with the edge it sits on and the closure that fills it.
struct Placed<'a, S> {
    slot: Slot,
    edge: PaneEdge,
    /// The size of a slot that sets none: the title bar for the title, else the edge's default.
    title: bool,
    /// The options bar: it follows the place, and it is the options bar's height at every edge.
    options: bool,
    /// An editor bar or rail: the user's Tab in standard screen mode hides it, while the title and the status bar
    /// stay.
    bars: bool,
    /// The slot's name in the shell's words, for a slot of the canvas preset.
    named: Option<fn(&ShellWords) -> Label>,
    version: VersionFn<'a, S>,
    /// The version of what decides the slot's layout, when the host gives one apart from `version`
    /// ([`AppShell::options_bar_layout`]).
    layout: Option<VersionFn<'a, S>>,
    add: SlotFn<'a, S>,
}

impl<S> Placed<'_, S> {
    /// The order slots claim space in: the title and top bars, the bottom bars, the start rails, the end rails.
    fn rank(&self) -> u8 {
        match self.edge {
            PaneEdge::Top => 0,
            PaneEdge::Bottom => 1,
            PaneEdge::Start => 2,
            _ => 3,
        }
    }

    /// The surface the slot's pane paints, which is that of the bar or rail it holds: a bar smaller than its pane then
    /// leaves no band of another colour. The shell cannot tell what a host's own top or bottom slot holds (a ribbon, a
    /// find bar), so its pane is the plain chrome.
    fn surface(&self) -> SurfaceKind {
        match self.edge {
            _ if self.title => SurfaceKind::MenuBar,
            _ if self.options => SurfaceKind::OptionsBar,
            _ if self.slot.key() == keys::STATUS => SurfaceKind::StatusBar,
            PaneEdge::Start | PaneEdge::End => SurfaceKind::ToolBar,
            _ => SurfaceKind::Chrome,
        }
    }

    /// The default size of the slot's edge: the title bar for the title, else the options bar, the status bar or the
    /// rail width.
    fn edge_size(&self) -> SlotSize {
        match self.edge {
            PaneEdge::Top if self.title => SlotSize::TitleBar,
            PaneEdge::Top => SlotSize::OptionsBar,
            PaneEdge::Bottom if self.options => SlotSize::OptionsBar,
            PaneEdge::Bottom => SlotSize::StatusBar,
            _ => SlotSize::RailWidth,
        }
    }

    /// Whether the slot is as large as its content ([`SlotSize::Content`]).
    fn sized_by_content(&self) -> bool {
        self.slot.slot_size() == Some(SlotSize::Content)
    }

    /// Whether the slot's extent runs along x: a start or end slot.
    fn along_x(&self) -> bool {
        matches!(self.edge, PaneEdge::Start | PaneEdge::End)
    }

    /// The slot's extent along its edge: its size, or the default of its edge. A slot sized by its content takes the
    /// extent `measured` holds for it, the default of its edge until it has one.
    fn extent(&self, tokens: &UiTokens, measured: &[(SlotKey, f32)]) -> f32 {
        match self.slot.slot_size() {
            Some(SlotSize::Content) => measured
                .iter()
                .find(|(key, _)| *key == self.slot.key())
                .map(|(_, extent)| *extent)
                .unwrap_or_else(|| self.edge_size().resolve(tokens)),
            Some(size) => size.resolve(tokens),
            None => self.edge_size().resolve(tokens),
        }
    }
}

/// How far a content slot's measure may move before the shell lays the window out again: less than a pixel at any
/// scale.
const MEASURE_SLACK: f32 = 0.5;

/// Writes the extents content slots took this pass (`now`, the last of a key winning) into `kept`, and says whether any
/// moved by more than [`MEASURE_SLACK`] from the one it was laid out at, or is new. A slot not shown this pass keeps
/// its extent.
fn remeasure(kept: &mut Vec<(SlotKey, f32)>, now: &[(SlotKey, f32)]) -> bool {
    let mut moved = false;
    for &(key, took) in now {
        match kept.iter_mut().find(|(kept_key, _)| *kept_key == key) {
            Some((_, extent)) => {
                if (*extent - took).abs() > MEASURE_SLACK {
                    *extent = took;
                    moved = true;
                }
            }
            None => {
                kept.push((key, took));
                moved = true;
            }
        }
    }
    moved
}

/// Whether `slot` covers the body instead of taking room from it: every slot of a body-only pass but the screen bar,
/// which Focus and Immersive lay out above the body.
fn covers(slot: &Slot, only: bool) -> bool {
    only && !slot.is_screen_bar()
}

/// What the shell keeps between passes, in the root container's slot.
#[derive(Clone, Debug, Default)]
struct ShellState {
    reveal: Reveal,
    screen: ScreenModeFollow,
    /// The extent each slot sized by its content ([`SlotSize::Content`]) took when it last showed, by key.
    measured: Vec<(SlotKey, f32)>,
    /// Whether the last pass showed the body's floating windows; `None` before the first one.
    windows_show: Option<bool>,
    /// Where the options bar last showed as a floating layer sized by its content.
    floating_at: Option<Rect>,
}

/// What a pass of the shell leaves.
#[derive(Clone, Debug)]
struct Parts {
    regions: ShellRegions,
    revealed: bool,
    panels_hidden: bool,
    mode: ScreenMode,
    dropped: bool,
}

/// The page arrangement: the whole window, below its title, or a full-screen presentation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum PageKind {
    /// Fills the window with its usual page band.
    #[default]
    Window,
    /// Keeps the title slot above the page and skips the page band.
    BelowTitle,
    /// Holds the window in full screen while the page shows. A presentation that replaces another without a pass
    /// between them continues its hold, so one the OS or the app took out of full screen stays out of it.
    Presentation,
}

/// What [`AppShell::show`] drew.
#[derive(Debug)]
#[non_exhaustive]
pub struct AppShellOutput {
    /// The response of the window's root region.
    pub response: Response,
    /// The body's rect and the rects of the shown slots, in the order drawn.
    pub regions: ShellRegions,
    /// Slots are shown by a reveal on this pass (Tab or edge).
    pub revealed: bool,
    /// The panels are hidden while the tools and bars stay (Shift+Tab). A body that hosts panels reads it with
    /// `ShellCx::panels_hidden`.
    pub panels_hidden: bool,
    /// The screen mode after this pass.
    pub screen_mode: ScreenMode,
    /// Whether the drop-down slot ([`Slot::drops`]) shows after this pass. A host that binds `dropped` with
    /// `Bind::given` writes it back, so a press in the body or a mode change that cleared it holds.
    pub dropped: bool,
    /// The OS files dropped on the window this pass that no other drop target took: the shell registers one whole-window
    /// positional drop target below every other target. Empty on a pass with no drop.
    pub dropped_files: Vec<crate::contract::OsFile>,
}

/// What a window hides, as the last pass of its shell left it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ChromeState {
    /// The user hid every panel, tool and bar.
    pub hidden: bool,
    /// In standard screen mode the user hid the editor's bars and rails with Tab; the title and status slots stay.
    pub chrome_hidden: bool,
    /// The panels are hidden while the tools and bars stay.
    pub panels_hidden: bool,
    /// The edge whose slots a reveal shows, when one is on.
    pub revealed: Option<RevealEdge>,
}

/// The hiding of the window `viewport` shows, as the last pass of its shell left it, read from the shell's one kept
/// reveal. It serves code that runs outside the shell's pass and has no [`AppShellOutput`]: the window commands'
/// handlers and the menu check refresh. A viewport with no shell reads `ChromeState::default()`.
pub fn chrome_state(ctx: &Context, viewport: ViewportId) -> ChromeState {
    shell_root(ctx, viewport).map_or_else(ChromeState::default, |root| {
        // A container keeps its session memory under `sub(id, "body")`, where the shell's body keeps its state.
        memory::with_session::<ShellState, _>(ctx, sub(root, "body"), |state| ChromeState::of(&state.reveal))
    })
}

impl ChromeState {
    /// What `reveal` says: the one source of a pass's output and of [`chrome_state`].
    fn of(reveal: &Reveal) -> Self {
        ChromeState {
            hidden: reveal.hidden(),
            chrome_hidden: reveal.chrome_hidden(),
            panels_hidden: reveal.panels_hidden(),
            revealed: reveal.revealed_edge(),
        }
    }
}

impl Outcome for AppShellOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The window skeleton.
///
/// - **Order.** Slots claim space in this order, which is also the F6 order: the title, then the `top` slots in call
///   order from the window's top edge inward; the `bottom` slots from the bottom edge inward; then `start`, then `end`;
///   then the body in what is left. Start and end swap sides in a right-to-left window; top and bottom do not. A theme or
///   size never changes the order.
/// - **Extent.** A slot is as high (top, bottom) or wide (start, end) as its [`SlotSize`] says, times its columns for a
///   rail. Without a size it takes the default of its edge. The shell lays out every shown slot and the body before any
///   slot runs, so `BodyCx::shell()` holds this pass's rects.
/// - **Screen mode.** The `screen_mode` binding holds the window's mode. The window's `screenMode.*` commands
///   (F and Shift+F cycle) change it, and a change to or from full screen is carried out through `WindowHost::act`.
///   In `FullScreen` no slot shows but those built with [`Slot::reveal`], during a reveal.
///   A presentation page holds full screen without writing the binding.
/// - **Reveal.** In body-only mode Tab (or the `window.toggle_panels` command) shows the revealing slots until the next
///   Tab; the pointer at the top, start or end edge shows that edge's slots, unless a button is held or a popup is
///   open or `edge_reveal` is off. Revealed slots cover the body and leave its rect as it is. A screen-mode change ends
///   a reveal. The shell takes its own window's Tab toggles from the frame state in the pass that records them: in
///   standard screen mode Tab hides the editor's bars and rails (the [`options_bar`](Self::options_bar) and the slots
///   put by [`top`](Self::top), [`bottom`](Self::bottom), [`start`](Self::start) and [`end`](Self::end)) and shows them
///   again, while the title and status slots stay shown; in the other normal-mode screen it hides every slot and panel.
/// - **Canvas preset.** [`title_bar_if`](Self::title_bar_if), [`options_bar`](Self::options_bar),
///   and [`status`](Self::status) add the slots of a document editor under the keys of [`slots`](super::slots),
///   named by `ShellWords`; the toolbar is a panel of the dock, not a slot; each takes the host's `visible` flag, passed every frame.
/// - **Shell data.** Slots and the body read the skeleton with `BodyCx::shell()`.
/// - **App state.** `S` is the state the slots and the body edit; [`show`](Self::show) hands each of them `&mut S` in
///   turn, so a title bar, a rail and a body that edit one document share it without interior mutability. An app with
///   no shared state uses `S = ()`.
/// - **Versions.** Every slot, and the page, comes with the host's version of what it shows: a function of `S` the
///   shell calls at the slot's turn in the pass, so it sees what the slots before it changed. While the version is the
///   same and no input reaches the slot, the slot's pane and content replay their last run instead of running: the
///   version must cover all the app data the slot shows that can change while no input reaches it. The framework's own
///   inputs (the slot's rect, the screen mode and reveal, the language, the theme, bound values and command states it
///   reads) reach the replay test themselves. A version of `None` runs the slot in every pass. The body runs in every
///   pass.
/// - **Dialogs.** The window owns one dialog host, shared by every body in it (`ShellDialogsCx::dialogs`). The shell runs it
///   after the body in each pass, so dialogs show over the window.
/// - **Embedded.** [`embedded`](Self::embedded) shows a shell inside a region of another window. Its screen modes
///   hide and reveal its slots in that region and never ask the OS window for anything. With
///   [`content_height`](Self::content_height) it is as tall as its body's content and its top and bottom slots.
#[must_use = "show the shell with `show`"]
#[derive(crate::contract::Pattern, crate::contract::Props)]
#[pattern(probe(AppShell<'static, ()>))]
pub struct AppShell<'a, S> {
    window: WindowKey,
    bare: bool,
    embedded: bool,
    /// An embedded shell as wide as the room of the flow it is shown in and as tall as its body's content and its top
    /// and bottom slots, from the measure its body keeps while its inputs hold; a body that fills takes at most this
    /// room. Shown with [`show`](Self::show), it takes that room in the flow.
    #[prop(name = "content_height", quantity = "room the host's flow offers, in points")]
    content_room: Option<f32>,
    /// The screen mode. Without a binding the shell keeps it, starting at `Standard`.
    #[prop]
    screen_mode: Bind<'a, ScreenMode>,
    /// Which screen modes the F key cycles through. The shell publishes it to its regions.
    #[prop]
    mode_set: ScreenModeSet,
    /// Whether the drop-down slot of a Focus window is shown. A body press edge or a mode change clears it.
    #[prop]
    dropped: Bind<'a, bool>,
    /// The bottom alignment of notices in the body; without one they use its trailing bottom corner.
    #[prop]
    toast_alignment: Option<egui::Align2>,
    /// Whether the Tab reveal and the edge reveal work in body-only mode. Off for a presentation.
    #[prop]
    allow_reveal: bool,
    /// Whether the pointer at the top, start or end edge reveals the hidden bars in body-only mode.
    #[prop]
    edge_reveal: bool,
    /// Whether pointer reveals at the start and end edges wait before showing or hiding.
    /// Explicit reveal commands and the top edge keep their ordinary response.
    #[prop]
    delay_side_reveal: bool,
    /// The host's flag for the document tabs, read back through `ShellCx::tabs_visible`.
    #[prop]
    document_tabs: bool,
    /// Whether the title slot mirrors with the window's macOS traffic lights when AppKit lays them out from the right
    /// end (`MacInset::lights_right`: a right-to-left system language, whatever the app's language): the slot's flow
    /// runs from the right, so what starts the title bar sits beside the lights and its document tabs read from the
    /// right, their overflow at the other end. Text keeps the interface's direction. Off, the bar keeps its order and
    /// only the lights' room moves to the right end.
    #[prop]
    title_follows_lights: bool,
    /// The window's title: the shell sends `WindowAction::SetTitle` every pass and the window host drops a title equal
    /// to the last one it set. Not in an embedded shell.
    #[prop(into)]
    window_title: Option<String>,
    /// The name of the body region; the translated "Document" without it.
    #[prop(into)]
    body_label: Option<Label>,
    title: Option<Placed<'a, S>>,
    slots: Vec<Placed<'a, S>>,
    /// The options bar follows the bound place: the top or the bottom slot, or, while floating, a movable modeless layer over
    /// the body that takes no room. A drag of a [`BarGrip`](super::BarGrip) writes the place on the release. Without the
    /// call the bar is the top slot, as [`options_bar`](Self::options_bar) shows it.
    #[prop(name = "options_place")]
    place: Bind<'a, OptionsBarPlace>,
    /// Whether a drop of the options bar in the bottom band docks it at the bottom. Off, only the top band docks it and a
    /// drop anywhere else floats it.
    #[prop(name = "options_bottom_dock")]
    bottom_dock: bool,
    /// How many points in from an edge a drop still docks the options bar; a thin line along the edge marks it. An edge
    /// counts from the outer edge of the slot the bar takes there: the slots added before the options bar lie outside it
    /// (the title bar always does), those added after it inside, so the bottom edge is the window's edge unless a status
    /// bar was added first. It is the same edge whether the bar is docked there, docked at the other edge or floating. Unset
    /// or zero, the band is as high as the bar and the mark is the area the docked bar takes.
    #[prop(name = "options_dock_band")]
    dock_band: u16,
    floating_options: Option<[u16; 3]>,
    /// The body, shown in what the slots leave.
    #[prop(func = "FnMut(&mut Ui, &mut BodyCx<'_>, &mut S)")]
    body: Option<SlotBody<'a, S>>,
    /// The full-window page and its command scope, set while it shows.
    page: Option<(CommandScope, VersionFn<'a, S>, SlotBody<'a, S>)>,
    /// The shown page's kind; a page below the title keeps its title slot and skips the page band.
    #[prop]
    page_kind: PageKind,
}

impl<'a, S> AppShell<'a, S> {
    /// A shell for `window` with no slots.
    pub fn new(window: WindowKey) -> Self {
        AppShell {
            window,
            bare: false,
            embedded: false,
            content_room: None,
            screen_mode: Bind::kept(),
            mode_set: ScreenModeSet::default(),
            dropped: Bind::kept(),
            toast_alignment: None,
            allow_reveal: true,
            edge_reveal: true,
            delay_side_reveal: false,
            document_tabs: true,
            title_follows_lights: false,
            window_title: None,
            body_label: None,
            title: None,
            slots: Vec::new(),
            place: Bind::kept(),
            bottom_dock: true,
            dock_band: 0,
            floating_options: None,
            body: None,
            page: None,
            page_kind: PageKind::default(),
        }
    }

    /// Use a fixed-width floating bar with a full-height drag strip in place of its leading [`BarGrip`](super::BarGrip).
    /// The ratios `wide:high` and `strip:high` use the theme's options bar height as their shared reference.
    /// A zero part or a strip wider than the bar leaves the default content-sized floating bar in use.
    pub fn fixed_floating_options_bar(mut self, wide: u16, strip: u16, high: u16) -> Self {
        self.floating_options = (strip > 0 && strip <= wide && high > 0).then_some([wide, strip, high]);
        self
    }

    /// A window with no chrome (a torn-off document window): only a body, with the same window scope. Slots added to
    /// it are not shown.
    pub fn bare(window: WindowKey) -> Self {
        AppShell { bare: true, ..Self::new(window) }
    }

    /// A shell shown inside a region of another window (a story cell, a preview). Its screen modes act inside its
    /// region: full screen hides and reveals its slots there and never asks the OS window for anything. `window` keys
    /// its state, its Tab toggle and its dialog host, so two embedded shells need two keys.
    pub fn embedded(window: WindowKey) -> Self {
        AppShell { embedded: true, ..Self::new(window) }
    }

    /// The title bar slot, the first top slot, keyed `"title"`: visible, and revealing in body-only mode. The title bar
    /// types fill it.
    pub fn title_bar(self, version: impl Fn(&S) -> Option<u64> + 'a, add: impl FnMut(&mut Ui, &mut BodyCx<'_>, &mut S) + 'a) -> Self {
        self.title(Slot::new(keys::TITLE).reveal(), version, add)
    }

    /// The title slot with a slot of your own, for a title that follows the host's menu bar flag.
    pub fn title(mut self, slot: Slot, version: impl Fn(&S) -> Option<u64> + 'a, add: impl FnMut(&mut Ui, &mut BodyCx<'_>, &mut S) + 'a) -> Self {
        self.title = Some(Placed {
            slot,
            edge: PaneEdge::Top,
            title: true,
            options: false,
            bars: false,
            named: None,
            version: Box::new(version),
            layout: None,
            add: Box::new(add),
        });
        self
    }

    /// The title bar slot with the host's menu bar flag: `visible` shows it, and it reveals in body-only mode only when
    /// it is on.
    pub fn title_bar_if(
        self,
        visible: bool,
        version: impl Fn(&S) -> Option<u64> + 'a,
        add: impl FnMut(&mut Ui, &mut BodyCx<'_>, &mut S) + 'a,
    ) -> Self {
        self.title(Slot::new(keys::TITLE).visible(visible).reveal_if(visible), version, add)
    }

    /// The options bar, a top slot keyed `"options"` that reveals in body-only mode and hides when the user hides the
    /// editor's chrome in standard screen mode.
    pub fn options_bar(
        self,
        visible: bool,
        version: impl Fn(&S) -> Option<u64> + 'a,
        add: impl FnMut(&mut Ui, &mut BodyCx<'_>, &mut S) + 'a,
    ) -> Self {
        self.options_slot(Slot::new(keys::OPTIONS).visible(visible).reveal(), version, add)
    }

    /// The options bar as [`options_bar`](Self::options_bar), as tall as its content ([`SlotSize::Content`]): a bar of
    /// several rows.
    pub fn options_bar_by_content(
        self,
        visible: bool,
        version: impl Fn(&S) -> Option<u64> + 'a,
        add: impl FnMut(&mut Ui, &mut BodyCx<'_>, &mut S) + 'a,
    ) -> Self {
        self.options_slot(Slot::new(keys::OPTIONS).visible(visible).reveal().size(SlotSize::Content), version, add)
    }

    fn options_slot(mut self, slot: Slot, version: impl Fn(&S) -> Option<u64> + 'a, add: impl FnMut(&mut Ui, &mut BodyCx<'_>, &mut S) + 'a) -> Self {
        self.slots.push(Placed {
            slot,
            edge: PaneEdge::Top,
            title: false,
            options: true,
            bars: true,
            named: Some(|words| words.options.clone()),
            version: Box::new(version),
            layout: None,
            add: Box::new(add),
        });
        self
    }

    /// The options bar's layout version, beside the version of everything it shows: what decides which controls the bar
    /// shows and how they lay out, not their values. While it holds, a run of the bar for new values (a transform's live
    /// position and size fields during a drag) takes the measures of its last run instead of measuring the bar again
    /// first. Call it after [`options_bar`](Self::options_bar).
    pub fn options_bar_layout(mut self, layout: impl Fn(&S) -> Option<u64> + 'a) -> Self {
        if let Some(placed) = self.slots.iter_mut().rev().find(|placed| placed.options) {
            placed.layout = Some(Box::new(layout));
        }
        self
    }

    /// The status bar, a bottom slot keyed `"status"` that never reveals and stays shown while the user hides the
    /// editor's chrome in standard screen mode.
    pub fn status(mut self, visible: bool, version: impl Fn(&S) -> Option<u64> + 'a, add: impl FnMut(&mut Ui, &mut BodyCx<'_>, &mut S) + 'a) -> Self {
        let slot = Slot::new(keys::STATUS).visible(visible);
        self.slots.push(Placed {
            slot,
            edge: PaneEdge::Bottom,
            title: false,
            options: false,
            bars: false,
            named: Some(|words| words.status.clone()),
            version: Box::new(version),
            layout: None,
            add: Box::new(add),
        });
        self
    }

    /// A top slot, below the ones added before it.
    pub fn top(self, slot: Slot, version: impl Fn(&S) -> Option<u64> + 'a, add: impl FnMut(&mut Ui, &mut BodyCx<'_>, &mut S) + 'a) -> Self {
        self.place(PaneEdge::Top, slot, version, add)
    }

    /// A bottom slot, above the ones added before it.
    pub fn bottom(self, slot: Slot, version: impl Fn(&S) -> Option<u64> + 'a, add: impl FnMut(&mut Ui, &mut BodyCx<'_>, &mut S) + 'a) -> Self {
        self.place(PaneEdge::Bottom, slot, version, add)
    }

    /// A slot at the reading start, inside the ones added before it.
    pub fn start(self, slot: Slot, version: impl Fn(&S) -> Option<u64> + 'a, add: impl FnMut(&mut Ui, &mut BodyCx<'_>, &mut S) + 'a) -> Self {
        self.place(PaneEdge::Start, slot, version, add)
    }

    /// A page that, while `shown`, fills the window in place of the slots and the body (a backstage, a print page). A
    /// move band with the window's ends (the traffic lights' room or the caption buttons) lies over its top; the page
    /// reads the room they take with `ShellCx::page_band` and keeps its controls clear of the band. The page's region is
    /// the instance of `scope`; dialogs run over it, and with nothing focused the page takes keys beside the window's,
    /// so `scope`'s commands get their default keys. `version` is read as a slot's is.
    pub fn page(
        mut self,
        shown: bool,
        scope: CommandScope,
        version: impl Fn(&S) -> Option<u64> + 'a,
        add: impl FnMut(&mut Ui, &mut BodyCx<'_>, &mut S) + 'a,
    ) -> Self {
        self.page = shown.then(|| (scope, Box::new(version) as VersionFn<'a, S>, SlotBody::new(add)));
        self
    }

    /// A slot at the reading end, inside the ones added before it.
    pub fn end(self, slot: Slot, version: impl Fn(&S) -> Option<u64> + 'a, add: impl FnMut(&mut Ui, &mut BodyCx<'_>, &mut S) + 'a) -> Self {
        self.place(PaneEdge::End, slot, version, add)
    }

    fn place(
        mut self,
        edge: PaneEdge,
        slot: Slot,
        version: impl Fn(&S) -> Option<u64> + 'a,
        add: impl FnMut(&mut Ui, &mut BodyCx<'_>, &mut S) + 'a,
    ) -> Self {
        self.slots.push(Placed {
            slot,
            edge,
            title: false,
            options: false,
            bars: true,
            named: None,
            version: Box::new(version),
            layout: None,
            add: Box::new(add),
        });
        self
    }

    /// Lays out the slots, then the body in what is left, runs the window's dialogs over them and shows the toasts of
    /// the window. Each slot and the body get `app`, one after the other: the slots that do not cover the body, then the
    /// body, then the slots a reveal lays over it.
    pub fn show(self, ui: &mut Ui, app: &mut S) -> AppShellOutput {
        self.show_in(ui, None, app)
    }

    /// Shows the shell at `rect` and takes that rect's room in the flow of `ui`, as [`show`](Self::show) does
    /// otherwise: for an embedded shell whose host sized it (a story preview sized to its story).
    pub fn show_at(self, ui: &mut Ui, rect: Rect, app: &mut S) -> AppShellOutput {
        self.show_in(ui, Some(rect), app)
    }

    fn show_in(self, ui: &mut Ui, at: Option<Rect>, app: &mut S) -> AppShellOutput {
        let AppShell {
            window,
            bare,
            embedded,
            content_room,
            mut screen_mode,
            mut place,
            bottom_dock,
            dock_band,
            floating_options,
            mode_set,
            mut dropped,
            toast_alignment,
            allow_reveal,
            edge_reveal,
            delay_side_reveal,
            document_tabs,
            title_follows_lights,
            window_title,
            body_label,
            title,
            slots,
            mut body,
            mut page,
            page_kind,
        } = self;
        let embedded = embedded || content_room.is_some();
        if let Some(title) = window_title
            && !embedded
            && !ui.is_sizing_pass()
        {
            // The window host skips a title equal to the one it last set for the viewport.
            let ctx = ui.ctx();
            WindowHost::of(ctx).act(pass::current_viewport(ctx), WindowAction::SetTitle(title));
        }
        let env = Env::of(ui);
        let outer = env.get::<ShellEntry>().0;
        let words = env.words::<ShellWords>();
        let tokens = env.tokens.clone();
        let floating_options = floating_options.map(|[wide, strip, high]| {
            let unit = tokens.size.bar.options / f32::from(high);
            let rtl = env.view().direction().is_rtl();
            let scale = ui.ctx().layer_transform_to_global(ui.layer_id()).map_or(1.0, |transform| transform.scaling);
            FloatingOptionsBar {
                width: f32::from(wide) * unit,
                strip_width: f32::from(strip) * unit,
                leading_inset: tokens.space.pad.regular / scale,
                rtl,
            }
        });
        let body_label = body_label.unwrap_or_else(|| words.document.clone());
        let held = match place.reborrow().get() {
            Some(Mixed::Same(held)) => held,
            _ => OptionsBarPlace::default(),
        };
        let floating = held.floating;
        let mut slots: Vec<Placed<'a, S>> = title.into_iter().chain(slots).collect();
        for placed in slots.iter_mut().filter(|placed| placed.options) {
            placed.edge = if held.bottom { PaneEdge::Bottom } else { PaneEdge::Top };
        }
        // The slots added before the options bar lie outside it wherever it docks: the sort below keeps the order in which
        // the slots were added within an edge.
        let before_options: Vec<SlotKey> = slots.iter().take_while(|placed| !placed.options).map(|placed| placed.slot.key()).collect();
        slots.sort_by_key(Placed::rank);

        let mut root = if embedded { ShellRegion::embedded() } else { ShellRegion::window() }.id_salt(window.as_str()).label(words.window.clone());
        // The window's own shell takes the files nothing in the window took; an embedded one leaves them to its window's.
        if !embedded {
            root = root.takes_window_files();
        }
        let over_desktop = !embedded && WindowHost::of(ui.ctx()).over_desktop();
        // A page takes the whole window, so it keeps the window's background under it.
        if over_desktop && page.is_none() {
            root.props.surface = None;
        }
        if let Some(room) = content_room {
            root.props = root.props.room_height(room);
            root = root.sizing(Sizing::FillWidth);
        } else if !embedded {
            root.props = root.props.fixed_extent();
        }
        let shell_body = |ui: &mut Ui, cx: &mut BodyCx<'_>| {
            let ctx = ui.ctx().clone();
            let viewport = pass::current_viewport(&ctx);
            let mut kept = cx.keep::<ShellState>().clone();

            let name: Arc<str> = words.screen_mode.as_str().into();
            let held_mode = page.as_ref().filter(|_| page_kind == PageKind::Presentation).map(|_| ScreenMode::FullScreen);
            let by = FollowBy { os: !embedded, set: mode_set, held: held_mode };
            let (mode, changed) = kept.screen.follow(&ctx, cx, screen_mode.reborrow(), Arc::clone(&name), by);
            if changed {
                kept.reveal.clear();
            }
            let dropped_before = matches!(dropped.reborrow().read(cx), Some(Mixed::Same(true)));
            // A mode change folds the drop-down slot away, whoever changed the mode.
            let mut is_dropped = dropped_before && !changed;

            let host_only = mode.body_only();
            if let Some(root) = cx.command_chain().innermost(ScreenModeCommands::SCOPE.name()) {
                note_shell(&ctx, viewport, &window, root);
            }
            // A page takes no part in the reveal: the toggles are taken, so they are not replayed once it closes.
            let paged = page.is_some();
            let covers_title = paged && page_kind != PageKind::BelowTitle;
            let toggles = take_chrome_toggles(&ctx, viewport, &window);
            if !paged {
                kept.reveal.apply(&toggles, host_only, allow_reveal, mode == ScreenMode::Standard);
            }
            let only = kept.reveal.only(host_only);
            // In standard screen mode the user's Tab hides the editor's bars and rails; those slots hide and reveal
            // like they do in body-only mode, while the title and status slots and the body's own parts stay.
            let bars = kept.reveal.chrome_hidden();
            let pointer = pointer::frame(&ctx);
            // A held button or any modal, one contained in a region included, freezes the reveal; an open popup does
            // when it was not opened from a revealed panel (`Reveal::track` decides). A floating window or bar, such as a
            // canvas task bar, does not.
            let frozen = !pointer.buttons.is_empty() || any_open(&ctx, OpenFilter::AnyModal);
            let popups = open_popups(&ctx);
            let rtl = cx.env.direction().is_rtl();
            // The top strip reveals in body-only mode, but not in Full Screen nor after Tab in Standard: there only the
            // start and end edges do, and the bars come back with Tab.
            let top = only && mode != ScreenMode::FullScreen;
            if paged {
                kept.reveal.cancel_dwell();
            } else if let Some(delay) = kept.reveal.track(
                Tracking::new(only || bars, top, allow_reveal, edge_reveal),
                Aim::new(pointer.pos, frozen, &popups, cx.rect, rtl),
                delay_side_reveal,
                mode,
                ctx.input(|input| input.time),
            ) {
                request_repaint_after(&ctx, delay);
            }
            // A list or menu opened in a panel the pointer hid closes with it, choosing nothing. The panel does not run
            // while hidden, so the close waits for it: the popup is closed when the panel shows again.
            for popup in kept.reveal.take_closing() {
                request_close_when_shown(&ctx, popup, CloseReason::Requested);
            }

            // Every shown slot's rect and the body's, before any slot runs. Slots that a reveal shows in body-only mode
            // cover the body; the screen bar takes its room from it.
            let plan = |is_dropped: bool| {
                let visible: Vec<bool> = slots
                    .iter()
                    .map(|placed| {
                        !bare
                            && !covers_title
                            && (!paged || placed.title)
                            && kept.reveal.shows(&placed.slot, placed.edge, only || (bars && placed.bars), allow_reveal, mode, is_dropped)
                    })
                    .collect();
                let claims: Vec<Claim> = slots
                    .iter()
                    .zip(&visible)
                    // A floating options bar is a layer over the body and takes no room.
                    .filter(|(placed, shown)| **shown && !(floating && placed.options))
                    .map(|(placed, _)| Claim {
                        key: placed.slot.key(),
                        edge: placed.edge,
                        extent: placed.extent(&tokens, &kept.measured),
                        overlay: !paged && covers(&placed.slot, only || (bars && placed.bars)),
                    })
                    .collect();
                let (mut regions, cover) = layout_with_cover(cx.rect, &claims, rtl);
                // In standard screen mode the body leaves the edge reveal's strips free where they reveal hidden
                // panels: both sides after Tab, the end after Shift+Tab.
                if !paged && allow_reveal && mode == ScreenMode::Standard {
                    let (start, end) = (bars, bars || kept.reveal.panels_hidden());
                    regions.body = clear_strips(regions.body, cx.rect, start, end, rtl);
                }
                (visible, claims, regions, cover)
            };
            let (mut visible, mut claims, mut regions, mut cover) = plan(is_dropped);
            // A press in the body folds the drop-down slot away; a press in the slot itself, which lies over the body,
            // is the slot's own. Only the pass that receives the press sees it: a rerun pass of the frame has none.
            if is_dropped
                && !paged
                && let Some(press) = pointer.press
                && regions.body.contains(press.origin)
                && !slots
                    .iter()
                    .zip(&visible)
                    .filter(|(placed, shown)| **shown && placed.slot.drops_down())
                    .any(|(placed, _)| regions.slots.iter().any(|(key, rect)| *key == placed.slot.key() && rect.contains(press.origin)))
            {
                is_dropped = false;
                (visible, claims, regions, cover) = plan(is_dropped);
            }
            if is_dropped != dropped_before {
                let event = EditEvent::set(Mixed::Same(dropped_before), is_dropped, Arc::from(""), None);
                let _ = dropped.reborrow().write(cx, &event);
            }
            let dropped_shown = slots.iter().zip(&visible).any(|(placed, shown)| *shown && placed.slot.drops_down());

            // A pass with no title bar has no move band: the OS moves the window from nowhere in it. A page's band is
            // the move band of its pass, and a modal over the page keeps it through the window's caption regions.
            if !embedded && !covers_title && !slots.iter().zip(&visible).any(|(placed, shown)| placed.title && *shown) {
                super::title_bar::set_window_movable(&ctx, false);
            }

            let chrome = ChromeState::of(&kept.reveal);
            let tabs = mode.tabs_visible() && document_tabs;
            // The title slot reads from the right while the lights sit there; a right-to-left window already does.
            let mirror_title =
                title_follows_lights && !embedded && !rtl && matches!(WindowHost::of(&ctx).frame(), super::Frame::Inset(inset) if inset.lights_right);
            let mut shell = ShellCx::new(window.clone(), if only { BodyMode::Only } else { BodyMode::Normal }, regions.clone())
                .with_tabs(tabs)
                .with_tab_reveal(kept.reveal.tab())
                .with_panels_hidden(chrome.panels_hidden)
                .with_chrome_hidden(chrome.chrome_hidden)
                .with_dock_flipped(kept.reveal.dock_flipped())
                .with_reveals_key(sub(cx.id, "reveals"));
            // Revealed panels start below the revealed bars that cover the body, not under them.
            if only {
                shell = shell.with_reveal_room(cover);
            }
            // The room an embedded shell shows: its rect less what a scroll or a parent clips. Its dialogs are contained in
            // it.
            let region = cx.rect.intersect(ui.clip_rect());
            let floating_options = floating_options.filter(|_| region.is_positive());
            // An embedded shell scrolled or clipped out of sight shows nothing in this pass: its region has no room for
            // its body or its dialogs. A measuring run measures it wherever it is.
            let unseen = embedded && !region.is_positive();
            if embedded {
                shell = shell.with_region(region);
            }
            for edge in [RevealEdge::Top, RevealEdge::Start, RevealEdge::End] {
                shell = shell.with_edge_reveal(edge, kept.reveal.edge(edge));
            }
            // A page runs in place of the body, so the body's floating windows go and come back with it too.
            let windows_show = !paged && shell.floating_visible();
            if kept.windows_show != Some(windows_show) && note_floating_windows(&ctx, cx.id, windows_show) {
                kept.windows_show = Some(windows_show);
            }
            if covers_title {
                shell = shell.with_page_band(super::title_bar::page_band_room(cx, &tokens, cx.rect, !embedded));
            }
            // Popups stay above every bottom slot the pass shows, the covering ones included: they are painted there. A
            // bottom slot's own popups stay above only the bottom slots outside it, the ones claimed before it.
            let shell_rect = if embedded { region } else { cx.rect };
            let popups_above = |outside: &[Claim]| {
                let floor = outside
                    .iter()
                    .filter(|claim| claim.edge == PaneEdge::Bottom)
                    .filter_map(|claim| regions.slots.iter().find(|(key, _)| *key == claim.key).map(|(_, rect)| rect.top()))
                    .fold(shell_rect.bottom(), f32::min);
                Rect::from_min_max(shell_rect.min, pos2(shell_rect.right(), floor.max(shell_rect.top())))
            };
            let above_bottom = popups_above(&claims);
            // What the body, its docks and its side slots open also stays below every top slot the pass shows, so a
            // tall menu stops under the title and options bars and scrolls there. A top slot's own popups keep the room
            // above the bottom slots. When nothing is left below the top slots, the body's popups keep that room too.
            let ceiling = claims
                .iter()
                .filter(|claim| claim.edge == PaneEdge::Top)
                .filter_map(|claim| regions.slots.iter().find(|(key, _)| *key == claim.key).map(|(_, rect)| rect.bottom()))
                .fold(above_bottom.top(), f32::max);
            let below_top = Rect::from_min_max(pos2(above_bottom.left(), ceiling), above_bottom.max);
            let popups = if below_top.is_positive() { below_top } else { above_bottom };
            let slot_popups = |key: SlotKey| {
                let at = claims.iter().position(|claim| claim.key == key)?;
                match claims[at].edge {
                    PaneEdge::Bottom => Some(popups_above(&claims[..at])),
                    PaneEdge::Top => Some(above_bottom),
                    _ => None,
                }
            };
            let bar_extent = slots.iter().find(|placed| placed.options).map(|placed| placed.extent(&tokens, &kept.measured));
            // Where a drag of this shell's options bar holds it in this pass: the bar shows there in place of where it was.
            let to_screen = ctx.layer_transform_to_global(ui.layer_id()).unwrap_or_default();
            let floating_before = kept.floating_at.filter(|_| floating_options.is_none());
            let content_width = floating_before.map(|rect| rect.width() / to_screen.scaling);
            let target = bar_extent.filter(|_| !bare && !paged).map(|bar| {
                let others: Vec<Claim> = claims.iter().copied().filter(|claim| claim.key != keys::OPTIONS).collect();
                // The body has the bar's band too, at whichever edge the bar is docked.
                let free = layout(cx.rect, &others, rtl).body.y_range();
                let body = Rect::from_x_y_ranges(regions.body.x_range(), regions.body.top().min(free.min)..=regions.body.bottom().max(free.max));
                let floating = floating_options.map(|geometry| (geometry, region));
                let dock_band = (dock_band > 0).then(|| f32::from(dock_band));
                // The room whose edges dock the bar: where the bar lands at an edge is at the outer side of the slots added
                // before it, so a status bar added after the options bar lies inside a bar docked at the bottom.
                let outside: Vec<Claim> = others
                    .iter()
                    .copied()
                    .filter(|claim| !matches!(claim.edge, PaneEdge::Top | PaneEdge::Bottom) || before_options.contains(&claim.key))
                    .collect();
                let dock = layout(cx.rect, &outside, rtl).body;
                PlaceTarget { body, bar, held, bottom_dock, dock_band, dock, floating, content_width, rtl }
            });
            let moving = target.as_ref().zip(drag::dragging::<OptionsBarDrag>(&ctx)).and_then(|(target, (drag, at))| {
                let own = drag.shell == Some(shell.reveals_key());
                target.landing(&drag, to_screen.inverse() * at).filter(|_| own).map(|landing| (landing, at))
            });
            let mut landed = None;
            let mut floated: Vec<(RevealEdge, Rect)> = Vec::new();

            let rect_of = |key| regions.slots.iter().find(|(shown, _)| *shown == key).map_or(Rect::ZERO, |(_, rect)| *rect);
            // The room a content slot can grow into: from its outer edge to the far edge of what the slots before it
            // leave. Its content runs there, so it measures at its own extent, never at the extent it was laid out at.
            let window_rect = cx.rect;
            let grow_room = |key: SlotKey| {
                let Some(at) = claims.iter().position(|claim| claim.key == key) else { return Rect::ZERO };
                let mut claimed = claims[..=at].to_vec();
                claimed[at].extent = f32::INFINITY;
                layout(window_rect, &claimed, rtl).slots.get(at).map_or(Rect::ZERO, |(_, rect)| *rect)
            };
            // The extents the content slots were laid out at, and what their content took in this pass.
            let measured_before = kept.measured.clone();
            let mut measured_now: Vec<(SlotKey, f32)> = Vec::new();
            let mut floating_now = None;
            // While the bar is dragged, its layer is held to the body the landing was worked out in.
            let float_room = target.as_ref().filter(|_| moving.is_some()).map_or(regions.body, |target| target.body);
            let scope = shell.clone();
            let mut scope_region = ShellRegion::scope(shell).with_mode_set(mode_set).id_salt("shell").popups(popups);
            if content_room.is_some() {
                scope_region = scope_region.sizing(Sizing::FillWidth);
            } else {
                scope_region.props = scope_region.props.fixed_extent();
            }
            scope_region.show(ui, |ui, _| {
                if unseen && !ui.is_sizing_pass() {
                    return;
                }
                let mut show_slots = |ui: &mut Ui, covering: bool, app: &mut S| {
                    for (placed, shown) in slots.iter_mut().zip(&visible) {
                        let dragged = moving.map(|(landing, _)| landing).filter(|_| placed.options);
                        let floats = placed.options && (floating || dragged.is_some());
                        // The band a bar is dragged out of stays, empty, until the release.
                        let covered = !paged && covers(&placed.slot, only || (bars && placed.bars));
                        if *shown && !covering && !covered && dragged.is_some() && rect_of(placed.slot.key()).is_positive() {
                            let band = ShellPane::new("options_band").edge(placed.edge).at(rect_of(placed.slot.key()));
                            let mut band = ShellRegion::chrome(band).surface(placed.surface()).id_salt("options_band");
                            band.props = band.props.fixed_extent();
                            band.show(ui, |_, _| {});
                        }
                        // A floating bar is a layer over the body: it shows with the covering slots in every mode.
                        if !*shown || if floats { !covering } else { covered != covering } {
                            continue;
                        }
                        let by_content = placed.sized_by_content();
                        let along_x = placed.along_x();
                        let key = placed.slot.key();
                        let extent = placed.extent(&tokens, &measured_before);
                        let corner =
                            floats.then(|| dragged.map_or_else(|| held.corner(regions.body, tokens.space.gap.section), |landing| landing.bar.min));
                        let opacity = if dragged.is_some_and(|landing| landing.dock.is_some()) { DOCKING_OPACITY } else { 1.0 };
                        let fixed_float =
                            corner.zip(floating_options).map(|(corner, geometry)| (geometry.rect(corner, extent, region), geometry.strip_width));
                        let place = SlotPlace {
                            key,
                            surface: placed.surface(),
                            edge: placed.edge,
                            extent,
                            room: if floats {
                                float_room
                            } else if by_content {
                                grow_room(key)
                            } else {
                                rect_of(key)
                            },
                            by_content,
                            over_desktop,
                            mirrored: placed.title && mirror_title,
                            floating: corner.map(|corner| (corner, opacity)),
                            fixed_float,
                            floating_at: floating_before.filter(|_| floats),
                            label: placed.slot.name().cloned().or_else(|| placed.named.map(|name| name(&words))),
                            popups: slot_popups(key),
                        };
                        // Read at the slot's turn, so it holds what the slots before it changed in this pass.
                        let version = (placed.version)(&*app);
                        let layout = placed.layout.as_ref().and_then(|layout| layout(&*app));
                        let (rect, real) = shown_slot(ui, place, (version, layout), &mut placed.add, app);
                        if floats {
                            floated.extend(placed.edge.reveal_edge().map(|edge| (edge, rect)));
                            if real && floating_options.is_none() && rect.is_positive() {
                                floating_now = Some(rect);
                            }
                            continue;
                        }
                        // The slot's extent along its edge is the pane's: its content's, with what the pane keeps around
                        // its body (its rule). Only the slot's own real run records it.
                        let took = if along_x { rect.width() } else { rect.height() };
                        if by_content && real && took.is_finite() && took > 0.0 {
                            measured_now.push((key, took));
                        }
                    }
                };
                show_slots(ui, false, app);
                if let Some((scope, version, SlotBody(page))) = page.as_mut() {
                    let (room, content_extent, label) = (regions.body, content_room.is_some(), body_label.clone());
                    let root = ui
                        .scope_builder(UiBuilder::new().max_rect(room), |ui| match version(&*app) {
                            Some(version) => {
                                let view = PageView { version, room, content_extent, scope: *scope, label, add: page, app: &mut *app };
                                MemoView::new("page", view, page_view::<S>).show(ui)
                            }
                            None => Some(show_page(ui, room, content_extent, *scope, label, page, app)),
                        })
                        .inner;
                    // With nothing focused the page takes keys beside the window's.
                    if let Some(root) = root {
                        crate::runtime::commands::note_page_root(&ctx, viewport, root);
                    }
                    if covers_title {
                        PageBand::new().show_over_page(ui);
                    }
                    if let Some(dialogs) = WindowDialogs::existing(ui.ctx(), &window) {
                        dialogs.run(ui);
                    }
                    return;
                }
                // Behind its body a shell paints the scrim where the user hid the chrome of a mode that shows it, else the
                // mode's surround (Focus's black). Otherwise the body paints what it shows, and the gaps between its parts
                // (the dock's gutters) show the window's background; Immersive's body fills the room with its own canvas.
                let pane = ShellPane::new("body");
                let pane = if content_room.is_some() { pane.at_content_extent(regions.body) } else { pane.at(regions.body) };
                let mut center = ShellRegion::pane(pane).label(body_label.clone());
                if content_room.is_none() {
                    center.props = center.props.fixed_extent();
                }
                let surround = if only && !host_only { Some(SurfaceKind::Scrim) } else { mode.surround() };
                // Over the desktop nothing stands behind the body, whatever the mode is.
                if let Some(surface) = surround.filter(|_| !over_desktop) {
                    center = center.surface(surface);
                }
                let shown = center.show(ui, |ui, bcx| {
                    if let Some(SlotBody(body)) = body.as_mut() {
                        body(ui, bcx, app);
                    }
                });
                // A shell as tall as its content reaches past its body by the bottom slots, which the layout puts there.
                if content_room.is_some() {
                    let bottom: f32 = claims.iter().filter(|claim| claim.edge == PaneEdge::Bottom && !claim.overlay).map(|claim| claim.extent).sum();
                    crate::runtime::egui::alloc::reach_down_to(ui, shown.output.response.rect.max.y + bottom);
                }
                if let Some((landing, at)) = moving {
                    // The dragged bar lies under the pointer, and so may a panel: the topmost layer there takes the drop,
                    // whichever it is, so the bar lands wherever it shows.
                    let layer = layer_above_background_at(&ctx, at).unwrap_or_else(|| ui.layer_id());
                    let to_zone = ctx.layer_transform_from_global(layer).unwrap_or_default() * to_screen;
                    let target = landing.dock_mapped(|rect| to_zone * rect);
                    let zone = DropZone::new(layer, Rect::EVERYTHING);
                    landed = zone_target::<OptionsBarDrag, _>(ui, ui.scope_id().with("options_place"), zone, &target);
                }
                show_slots(ui, true, app);
                if let Some(dialogs) = WindowDialogs::existing(ui.ctx(), &window) {
                    dialogs.run(ui);
                }
            });
            // The place is written only from a taken drop; a drop that leaves it as it is writes nothing.
            if let Some(landing) = landed.filter(|landing| landing.place != held) {
                let event = EditEvent::set(Mixed::Same(held), landing.place, Arc::from(words.move_bar.as_str()), None);
                let _ = place.reborrow().write(cx, &event);
            }
            // A content slot whose content took another extent than it was laid out at lays the window out again, so the
            // slot and the body under it take their places in this frame: the slot never clips its content, nor leaves
            // a band of its surface under it. Only a real run records: a measuring run's extent is not what shows.
            let real = (!measured_now.is_empty() || floating_now.is_some())
                && !ui.is_sizing_pass()
                && crate::runtime::measure::effect(&ctx, "shell::slot_extent");
            // The width the bar floats at places it only while it is dragged out of a dock.
            let mut moved = false;
            if let Some(rect) = floating_now.filter(|_| real) {
                let resized = kept.floating_at.is_none_or(|before| (before.width() - rect.width()).abs() > MEASURE_SLACK);
                kept.floating_at = Some(rect);
                moved = resized && moving.is_some() && !floating;
            }
            if real && (remeasure(&mut kept.measured, &measured_now) || moved) {
                if crate::runtime::frame::discardable(&ctx) {
                    crate::runtime::frame::discard_pass(&ctx, "craft_ui: a content slot's extent changed");
                } else {
                    crate::runtime::frame::request_repaint(&ctx);
                }
            }
            // What shows here counts for the shell around this one too, so a host reads it from its own shell.
            if scope.dialogs_shown() > 0
                && !ui.is_sizing_pass()
                && let Some(outer) = &outer
            {
                outer.note_dialog();
            }

            // The window's toasts sit in its body; an embedded shell's in the part of it in view.
            let body = if embedded { regions.body.intersect(region) } else { regions.body };
            ToastStack::show_at(ui, &window, body, toast_alignment);

            let mut edges: Vec<(RevealEdge, Rect)> = regions
                .slots
                .iter()
                .filter_map(|(key, rect)| {
                    slots.iter().find(|placed| placed.slot.key() == *key).and_then(|placed| placed.edge.reveal_edge()).map(|edge| (edge, *rect))
                })
                .collect();
            edges.extend(scope.revealed_rects(ui.ctx()));
            edges.extend(floated);
            kept.reveal.record(edges);
            // The screen bar and the drop-down slot show by the mode, never by a reveal.
            let revealed =
                only && slots.iter().zip(&visible).any(|(placed, shown)| *shown && !placed.slot.is_screen_bar() && !placed.slot.drops_down());
            *cx.keep::<ShellState>() = kept;
            Parts { regions, revealed, panels_hidden: chrome.panels_hidden, mode, dropped: dropped_shown }
        };
        let shown = match at {
            Some(rect) => root.show_at_taking_room(ui, rect, shell_body),
            None => root.show(ui, shell_body),
        };
        let response = shown.output.response;
        let dropped_files = shown.output.dropped_files;
        match shown.inner {
            Some(parts) => AppShellOutput {
                response,
                regions: parts.regions,
                revealed: parts.revealed,
                panels_hidden: parts.panels_hidden,
                screen_mode: parts.mode,
                dropped: parts.dropped,
                dropped_files,
            },
            None => AppShellOutput {
                response,
                regions: ShellRegions::new(Rect::ZERO),
                revealed: false,
                panels_hidden: false,
                screen_mode: ScreenMode::default(),
                dropped: false,
                dropped_files,
            },
        }
    }
}

/// Runs `body` with its flow from the right when `mirrored` (the title slot following traffic lights at the right end),
/// else as it is. Only the flow turns: text keeps the interface's direction.
fn in_lights_flow<R>(ui: &mut Ui, mirrored: bool, body: impl FnOnce(&mut Ui) -> R) -> R {
    if !mirrored {
        return body(ui);
    }
    // The slot's room is the bar's own: a bar that fills takes it all, whatever the flow of the body around it.
    let room = ui.max_rect();
    crate::runtime::env::with_env(
        ui,
        |overrides| overrides.flow = Some(craft_i18n::Direction::Rtl),
        |ui| crate::runtime::env::in_room(ui, room, body),
    )
}
