//! `DockArea`: the docking pattern. It shows a workspace's docked tree, dock columns, flyouts and floating groups from
//! the parts of `docking`, takes the drops of tab and group drags, and applies their actions to the workspace.

use super::hide::{self, PruneKey};
use crate::contract::Revision;
use crate::contract::overlay::{Dismiss, Outside, PlacementChange, PlacementKind};
use crate::contract::{
    Bind, BindCheck, BindMut, BodyCx, Common, Component, Container, ContainerProps, Cx, Entry, Gap, MemoKey, MemoProps, MemoView, Mount, NoValue,
    Outbox, Outcome, Overlay, Pad, Pointer as _, Props as _, Role, Show as _, ShowContainer as _, SizeLimits, Sizing, Tracked, Validity, WindowKeys,
    WordSetCx as _,
};
use crate::docking::SplitFramesCx as _;
use crate::docking::stack::{StackSection, StackSections};
use crate::docking::tree::{FrameRules, stacked_leaves};
use crate::docking::{
    Arrangement, CardInset, close_requests, cross_window, end_replaced_drags, float_drop, float_follow_ups, forget_flyouts, native, open_requests,
    place_flyouts,
};
use crate::docking::{
    ColumnArrow, ColumnBar, ColumnBeside, ColumnsBeside, DividerKind, DockColumn, DockCommandNames, DockCommandWords, DockCommands, DockConfig,
    DockDropTarget, DockDropped, DockEvent, DockGrid, DockGroup, DockGroupOutput, DockPanels, DockRoot, DockScene, DockSizes, DockSource, DockSpot,
    DockTargets, DockTo, DockWords, DragUnit, FloatSpace, FloatingGroup, FlyoutResize, Ground, GroupAt, GroupDrag, GroupGrip, HeaderPlace,
    HidePanels, IconicColumn, IconicMode, IconicSizes, PanelDrag, PanelKey, PanelSpec, PanelSpecs, PanelTitle, Placing, RailRow, SourceKind,
    SpecSource, SplitArea, SplitAreaOutput, Titles, WindowColumn, ZoneRule, actions, column_height_limits, column_scrolls, dock_states, fit_widths,
    frame, group_rects, move_actions, stacked_height, stacked_saved_height,
};
use crate::layout_components::{Row, Stack};
use crate::menu::{GroupItem, MenuWords, PanelMenu, PanelRow};
use crate::primitives::HostStyle;
use crate::runtime::Shift;
use crate::runtime::commands::{CommandRef, CommandSet as _, CommandState, Commands as _, focus_within};
use crate::runtime::derived::derived;
use crate::runtime::drag;
use crate::runtime::env::{BodyMode, Env, Label, RevealEdge, ShellCx, ShellEntry, in_room};
use crate::runtime::focus::FocusPolicy;
use crate::runtime::memory::{Facts, Remember as _};
use crate::runtime::overlay::CloseReason;
use crate::runtime::windows::{ResizeEdge, WindowHost};
use crate::sections::{HeaderAction, Panel};
use crate::style::{ComponentStyle, StyleCx, SurfaceKind};
use craft_behavior::dock::{
    Action, Column, DockEdge, DockError, Floating, Group, Layout, Location, Node, PanelPlace, Permissions, SplitSize, Target, Workspace, node_at,
    tree_panels,
};
use craft_behavior::overlay::Side;
use craft_behavior::{Axis, CancelReason, DockSide, EditEvent, EditEvents, Flow, GestureId, GesturePhase, Metrics, Mixed, Proposal, Sense, Value};
use craft_host::target::{WindowKind, WindowState};
use egui::{Context, Id, Pos2, Rect, Response, Ui, UiBuilder, Vec2, ViewportId};
use std::borrow::Cow;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::fmt::Debug;
use std::hash::Hash;
use std::mem::discriminant;
use std::sync::Arc;

#[cfg(feature = "suite")]
pub(crate) mod stories;
#[cfg(feature = "suite")]
pub(crate) mod trials;

/// A layout the dock cannot show: the workspace failed `Workspace::validate`. The area draws nothing for it.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct InvalidGeometry {
    /// Why the model refused the workspace.
    pub error: DockError,
}

/// Files dropped on a floating OS window of the dock: the shown panel of the group under the drop (the first group's for
/// a drop on the title row, or when the pointer was not known), and the files.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct WindowFiles<P> {
    /// The shown panel of the group the files were dropped on.
    pub panel: P,
    /// The files, in the order the OS lists them.
    pub files: Vec<drag::OsFile>,
}

/// The key, text and clipboard events one floating OS window of the dock left this pass, with the modifiers held in that
/// window. One batch per window that left any, in the order the windows were drawn.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct WindowEvents<P> {
    /// The panel the area names the window by: its first, as in [`DockAreaOutput::windows`].
    pub panel: P,
    /// The modifiers held in that window while its events arrived. A clipboard event stands for its chord without the
    /// key, so these tell Ctrl+C in this window from the keyboard's own Copy key, and from another window's Ctrl+C.
    pub modifiers: egui::Modifiers,
    /// The events, in the order the window's pass left them.
    pub events: Vec<egui::Event>,
}

/// What a dock area reports in a pass: the actions it applied to the workspace and the events for the host.
#[derive(Debug)]
#[non_exhaustive]
pub struct DockAreaOutput<P> {
    /// The changes the user made through the area that the workspace took, in order: divider sizes and a floating
    /// window's move or resize (also in `edit`, as gestures), then tab picks, closes, moves, drops, floats and menu rows.
    /// An action the workspace refuses (a protected panel, a locked area) is left out, and so is one whose edit the
    /// binding's check refuses. A locked workspace still takes the resize of a floating window, told here as an
    /// `Action::MoveFloating`; a host that replays it applies it without the lock. A check that answers an action with
    /// another workspace (`Validity::Fix`) can change what no action says: `edit` holds the workspace it answered with. A
    /// divider or window gesture that ends back at its start, by Escape or a refused commit, gives its sizes back here too;
    /// a column whose width was never set gets the width it shows at, since no action takes a width back. A given workspace
    /// is never written. Use [`Self::edit`] to stage the changes with the dock's window ID floor, or
    /// [`Self::install_edit`] to install the final snapshot. A host that replays these actions and can restore an older
    /// snapshot (undo) replays them into a candidate and installs it with [`Self::install`]. Staging the candidate
    /// acknowledges no native report, so a report stays outstanding until the installation.
    pub actions: Vec<Action<P>>,
    /// The actions the panel bodies requested through [`request_actions`](crate::docking::request_actions) while the
    /// pass ran, in the order they came. The area applies none of them, to either binding: the host applies them
    /// after the area's edits. When applying these without an edit snapshot after undo, use
    /// [`Workspace::raise_window_floor`] with the floor saved before restoring the older workspace.
    pub requested: Vec<Action<P>>,
    /// Requests for host state and reports of where things ended up.
    pub events: Vec<DockEvent<P>>,
    /// The shown panel of the group that holds key focus: focus is on the group or on a control inside it.
    pub focused: Option<P>,
    /// The shown panel of the group whose body the primary press of this pass went down in, whatever took the press: a
    /// framework control, the group's empty body or the app's own egui widget in a host body
    /// ([`PanelSpec::host_body`](crate::docking::PanelSpec::host_body)), which keeps its presses and focus, so
    /// `focused` does not name its group. A host that keeps a focused panel of its own makes it this one.
    pub pressed: Option<P>,
    /// The panel whose tab the user clicked or picked this pass; a pick of the host's `DockArea::focus` is not the
    /// user's and shows only in `actions`.
    pub picked: Option<P>,
    /// Why nothing was drawn, when the workspace is invalid.
    pub error: Option<InvalidGeometry>,
    /// The edits of the whole workspace this pass, in order: a split divider's size, a floating window's move, the sizes
    /// set by the dividers of columns, flyouts and accordions, and the other `actions` as one undo step. A drag is one
    /// gesture from `Begin` to `Commit`. The commit of a column's divider drag holds the heights the area saves at the
    /// release, and its `before` holds the sizes the drag began with beside every other edit made since. When one of the
    /// other `actions`, such as closing a panel, runs during such a drag, the gesture ends before it, at the sizes the
    /// drag has reached. A workspace bound by reference takes the edits itself; a given one needs the host to apply
    /// them. Use [`Self::install_edit`] to install the final snapshot, or stage the events on a candidate for
    /// [`Self::install`]. The snapshots carry the dock's window ID floor.
    pub edit: EditEvents<Arc<Workspace<P>>>,
    /// Where commands float a panel, group or column: the area's float bounds and the sizes of what it drew.
    pub float_space: Option<FloatSpace<P>>,
    /// Where each dock column was placed this pass, named by a panel of its first group, in the area's layer space.
    /// Hosts that anchor their own surfaces to a column read it.
    pub columns: Vec<(P, Rect)>,
    /// The OS windows the floating windows showed in this pass, each named by a panel of the window (the first).
    pub windows: Vec<(P, ViewportId)>,
    /// The files dropped on the area's floating OS windows this pass that no target there took, one entry per drop,
    /// each with the panel it was dropped on, for the host to open.
    pub window_files: Vec<WindowFiles<P>>,
    /// The key, text and clipboard events (`Key`, `Text`, `Copy`, `Cut`, `Paste`, `PasteImage`) of the area's floating windows in their
    /// own OS windows that nothing took this pass, window by window, in the order of the windows: each batch with the
    /// modifiers held in its own window. egui hands each OS window only its own input, so the app's main window never
    /// sees these: an app that runs its shortcuts from its main window's input runs them on these too, to keep them
    /// working while a floating window has the focus. The framework took its own keys in the window (Escape, Tab and
    /// focus moves, claimed and edit chords, a command a shortcut fired), and the window's widgets theirs. A window
    /// where a component has keyboard focus forwards nothing: its keys are that component's. A clipboard chord stands
    /// for the `Copy`, `Cut` or `Paste` (or `PasteImage`) event without its key, so a host reads the chord's modifiers
    /// from the batch: a clipboard event carries none of its own, and two floats can leave events in one pass under
    /// different modifiers. Floating windows that show in the app window forward nothing: their keys are the app
    /// window's own.
    pub window_events: Vec<WindowEvents<P>>,
    /// Every window's events of `window_events`, flattened in the same order, for a host with one floating window: the
    /// modifiers of these are `forwarded_modifiers`, the modifiers held in the last window that left any. A host that
    /// reads input from more than one float in a pass wants each window's, in `window_events`.
    pub forwarded_events: Vec<egui::Event>,
    /// The modifiers held in the window that left the last of `forwarded_events`; `None` when no window left any.
    pub forwarded_modifiers: Option<egui::Modifiers>,
    /// Every place the area drew this pass where a press starts a dock gesture: each tab, each group's drag bar, each
    /// floating window's grip and resize grips, and each divider, with its rect, its OS window and the id of its
    /// accessibility node. Nothing the area did not draw reports: a hidden panel, the groups of a column collapsed to
    /// icons, a minimized window's resize grips.
    pub sources: Vec<DockSource<P>>,
    /// The area's response.
    pub response: Response,
    /// The area whose native placement reports an installation acknowledges.
    dock: u64,
}

impl<P> DockAreaOutput<P> {
    /// Installs the workspace carried by [`Self::edit`] for a given binding, returning whether there was an edit.
    /// Acknowledges native reports even if the host restores the previous workspace before drawing again.
    pub fn install_edit(&self, workspace: &mut Arc<Workspace<P>>) -> bool {
        let Some(next) = self.edit.landed() else { return false };
        self.install(workspace, Arc::clone(next));
        true
    }

    /// Installs `next`, a candidate the host staged from [`Self::edit`] or replayed [`Self::actions`] into, for a given
    /// binding. Like [`Workspace::install`], it acknowledges native reports even if the host restores the previous
    /// workspace before drawing again, but only the reports of this area, so another area showing a copy of the same
    /// workspace keeps its own reports outstanding.
    pub fn install(&self, workspace: &mut Arc<Workspace<P>>, next: Arc<Workspace<P>>) {
        let previous = std::mem::replace(workspace, next);
        previous.acknowledge_native_changes(workspace, Some(self.dock));
    }
}

impl<P> Outcome for DockAreaOutput<P> {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The docking pattern over a workspace.
///
/// - Shape: the docked tree is a `SplitArea`; a dock's columns are `DockColumn`s, or `IconicColumn`s with their
///   flyouts; a group is a `DockGroup`; a floating window is a `FloatingGroup` holding one column, shown as a dock's
///   column is, whose bar is the window's title row. The host's `DockPanels` supplies the panels.
/// - Edits: a divider drag and every [`Action`] of the pass (menu rows, drags, drops) are written to the workspace
///   through its binding, with the panels' [`SpecSource::permissions`](crate::docking::SpecSource::permissions) (narrowed when `locked`). The output lists the
///   actions the workspace took, divider sizes and window moves included. A given workspace is not written.
/// - Requests: while the pass runs, a body changes the workspace through
///   [`request_actions`](crate::docking::request_actions); the output returns those actions unapplied in `requested`.
///   The host moves key focus to a panel's group with [`focus`](DockArea::focus).
/// - Hiding: [`hide`](DockArea::hide), the shell's panel visibility and [`maximized`](DockArea::maximized) prune
///   what shows; a pruned panel keeps its place for restore.
/// - Drops: the area is the drop target of tab and group drags. Ctrl or Cmd held at the release floats the drop, and
///   so does a release no spot takes, with `DockConfig::float_on_empty_drop`.
/// - State: the open flyout (unless the host binds it with [`flyout`](DockArea::flyout)) lives in the area's root
///   container.
/// - Replacement: a tab or group drag records the workspace generation it started under; when another arrangement
///   replaces the workspace ([`Workspace::replace`]), the drag ends without a drop. The heights a divider drag showed
///   in the replaced arrangement are not saved in the new one.
/// - Specs: the panels' specs and permissions come from the host's [`PanelSpecs`] in a `Tracked`. The area reads them
///   only when that revision, the workspace's revision, the lock or a least width it measured
///   (`PanelSpec::least_width_from_content`) changed ([`derived`]), and keeps what it read otherwise: an idle pass reads
///   no spec.
#[derive(crate::contract::Pattern, crate::contract::Props)]
#[pattern(probe(DockArea<'static, usize>))]
pub struct DockArea<'a, P: Clone + Eq + Hash + Debug + Send + Sync + 'static> {
    label: Label,
    workspace: Bind<'a, Arc<Workspace<P>>>,
    specs: &'a dyn SpecSource<P>,
    panels: &'a mut dyn DockPanels<P>,
    config: DockConfig,
    /// Which panels the host hides.
    #[prop]
    hide: HidePanels<'a>,
    /// The panel whose frame shows alone.
    #[prop]
    maximized: Option<P>,
    /// Auto-Collapse Iconic Panels: a flyout closes on a press outside it and when the focus leaves it.
    #[prop(flag)]
    auto_collapse: bool,
    /// The workspace is locked: nothing moves, floats or closes, and with [`DockConfig::lock_holds_sizes`] nothing
    /// resizes.
    #[prop(flag)]
    locked: bool,
    /// The panel open in an iconic column's flyout, owned by the host. Without it the area keeps the value. A host
    /// that opens a panel whose column is collapsed to icons ([`Layout::opens_in_flyout`]), from its Window menu
    /// ([`WindowMenuRowsOutput::flyout`](crate::docking::WindowMenuRowsOutput::flyout)) or a command, writes this
    /// binding: the panel shows in its flyout, and the layout does not change. A change the binding's check
    /// refuses leaves the value as it was and reports no event.
    #[prop]
    flyout: Option<Bind<'a, Option<P>>>,
    /// The floating window holding the panel takes over the held primary press in this pass, with the pointer at the
    /// grab point inside the window ([`FloatingGroup::continue_move`]): the window follows the pointer and docks where it
    /// would dock on release. A request of the pass: a host that floats a panel from a rail's `torn_off` keeps it for
    /// the one pass after, when the window shows. Where the dock opens OS windows (`DockConfig::native_windows`), the
    /// window shows in the app window until the press ends, and then opens its OS window where it was released. Without
    /// a held press, when no window holds the panel, or when the window has shown in an OS window, it does nothing.
    #[prop(quantity = "panel and grab point")]
    continue_move: Option<(P, Vec2)>,
    /// Moves key focus into the panel's body and picks its tab, as a click on the tab does (which leaves key focus
    /// where it was): the group shows the panel in the request's pass, also when its tab is behind another, and the
    /// first stop of the body takes focus, so the keys of the panel's scope (`PanelSpec::command_scope`) and its
    /// controls reach it; a body with no stop leaves focus on the group's stop, as a press on the group's empty body
    /// does. The pick is one of the pass's `actions`. A floating window that holds the panel comes to the front of the windows it
    /// overlaps (`FloatingGroup::raise`); that order is the view's, and the workspace does not keep it. A request of
    /// the pass: a host that focuses a panel itself (it opened something in it) sets it for one pass. A panel the area
    /// does not show in this pass (hidden, pruned by a maximize, in a closed flyout, or in a group the host's
    /// `group_view` draws) takes neither; `DockAreaOutput::focused` tells the host where focus is.
    #[prop]
    focus: Option<P>,
    /// The floating window holding the panel comes to the front in this pass: an OS window gets
    /// `WindowAction::Focus`, an in-app window goes to the top of the floating windows. A request of the pass: a host
    /// that opens or activates a floating panel (its Window menu, a command) passes the panel in the pass after. When
    /// no floating window holds the panel, or the window opens in this pass (a new window opens in front), it does
    /// nothing.
    #[prop]
    raise: Option<P>,
    /// The panel the host's commands act on, where it keeps one of its own (a press in an app's egui body is the app's,
    /// so key focus does not follow it): with `DockConfig::current_outline`, the group showing it is outlined. None: the
    /// group that last held key focus (`DockAreaOutput::focused`) is the current one.
    #[prop]
    current_panel: Option<P>,
    /// Adds the host's fixed trailing controls to the docked rail containing `panel`. The panel identifies the
    /// column as it moves between dock sides. The host draws the controls through [`DockPanels::rail_footer`]; its
    /// icons scroll above them when the rail is short. Has no effect in flyout mode or on floating columns.
    #[prop]
    rail_footer: Option<P>,
    /// The optional host room for each transient side, in start/end order. Otherwise it uses the dock's body.
    #[prop]
    edge_reveal_bounds: [Option<Rect>; 2],
    top_inset: f32,
}

impl<'a, P: Clone + Eq + Hash + Debug + Send + Sync + 'static> DockArea<'a, P> {
    /// A dock area named `label` over `workspace`, with its panels' specs from `specs`, their views from `panels` and
    /// its behaviour from `config`. The root's id comes from the label under the parent's id, and inside an `AppShell`
    /// from the window too, so two windows' docks never share state. Keep one `Arc` across frames and clone the `Arc`,
    /// not the workspace: a new workspace value each frame is a new revision, which reads every spec each frame.
    pub fn new<S: PanelSpecs<P> + 'a>(
        label: impl Into<Label>,
        workspace: Bind<'a, Arc<Workspace<P>>>,
        specs: &'a Tracked<S>,
        panels: &'a mut dyn DockPanels<P>,
        config: DockConfig,
    ) -> Self {
        DockArea {
            label: label.into(),
            workspace,
            specs,
            panels,
            config,
            hide: HidePanels::None,
            maximized: None,
            auto_collapse: false,
            locked: false,
            flyout: None,
            continue_move: None,
            focus: None,
            raise: None,
            current_panel: None,
            rail_footer: None,
            edge_reveal_bounds: [None; 2],
            top_inset: 0.0,
        }
    }

    /// A dock area that only shows `workspace`: given, and locked, so nothing moves, floats or closes. It keys what it
    /// derives on the workspace's revision, so an idle pass reads no spec.
    pub fn read_only<S: PanelSpecs<P> + 'a>(
        label: impl Into<Label>,
        workspace: &Arc<Workspace<P>>,
        specs: &'a Tracked<S>,
        panels: &'a mut dyn DockPanels<P>,
        config: DockConfig,
    ) -> Self {
        DockArea { locked: true, ..Self::new(label, Bind::given(Arc::clone(workspace)), specs, panels, config) }
    }

    /// How [`floating_front_to_back`](crate::contract::overlay::floating_front_to_back) names the floating window
    /// whose top group shows `panel`: by the panel's key, so a host tells its windows apart by their panels.
    pub fn floating_window(panel: &P) -> crate::contract::overlay::FloatingWindow {
        crate::contract::overlay::FloatingWindow::Group(crate::runtime::memory::unique(PanelKey::of(panel)))
    }

    /// Keeps floating windows below the top `inset` points of the window: the height of the bars (notices) the
    /// windows float over. A window's place is clamped to the float bounds, so one at the top of the area sits just
    /// below the bars and moves with them as they show and close. A negative or non-finite inset is none.
    #[must_use]
    // design: allow[props/point-size](the inset is measured content, the height of the app's bars, not a size the area chooses)
    pub fn top_inset(mut self, inset: f32) -> Self {
        self.top_inset = if inset.is_finite() { inset.max(0.0) } else { 0.0 };
        self
    }
}

/// What the area keeps in its root container.
#[derive(Clone)]
struct AreaMemory<P> {
    /// The open flyout when the host binds none.
    open: Option<P>,
    /// The panel open in a flyout in the last pass, while its column was collapsed. The flyout closes in the pass that
    /// finds the panel out of a collapsed column (it floated out, or its column expanded or closed): left open, it
    /// would show again by itself when that panel's column collapses.
    in_flyout: Option<P>,
    /// The running resize or keyboard move of a floating window.
    moving: Option<Moving<P>>,
    /// Where another action committed the resize of a floating window ([`window_change`]), until the resize changes
    /// something again or ends.
    committed_at: Option<CommittedAt>,
    /// The running drag of a divider in a column, a flyout or an accordion.
    resizing: Option<Resizing<P>>,
    /// The splits that a running drag of a split's divider resized, each by its path from the root and at the size last
    /// reported.
    split_told: Vec<(Vec<bool>, SplitSize)>,
    /// The running drag of a split's divider.
    split: Option<SplitDrag<P>>,
    /// A change of the host ended a divider drag that the pointer still holds: the last pass that showed the area. The
    /// dividers set no size until the release.
    ended_drag: Option<u64>,
    /// The least window id above every id the workspaces this area showed held: an undo that brings back an older
    /// workspace keeps its new windows above it ([`Workspace::raise_window_floor`]).
    window_floor: u64,
    /// The group that last held key focus, by the panel it showed: the current group when the host names none.
    focused: Option<P>,
    /// The anchors of groups drawn by the host in the last pass.
    host_groups: HashSet<PanelKey>,
    /// How many passes ran each memoized column, by its first panel ([`Report::columns_ran`]). A stepped column's kept
    /// height ([`Pass::stepped_key`]) follows its own count, so the column is measured again after a run that may have
    /// changed what it shows (input reached it, or its version changed), and not after a run of another column.
    column_runs: HashMap<PanelKey, u64>,
    /// Whether the config laid the docks over the canvas in the last pass ([`DockConfig::docks_over_canvas`]).
    docks_over: Option<bool>,
}

impl<P> AreaMemory<P> {
    /// Whether the resize of a floating window runs, or the drag of a split's divider among the `dividers` this pass
    /// showed ([`Report::dividers`]): one that no longer shows does not report its end.
    fn gesture_open(&self, dividers: Option<bool>) -> bool {
        let split = self.split.as_ref().filter(|held| dividers == Some(held.over));
        self.moving.is_some() || split.is_some_and(|held| held.reported.is_some())
    }
}

/// A floating window's gesture and its geometry when the gesture began.
#[derive(Clone)]
struct Moving<P> {
    id: GestureId,
    window: u64,
    rect: Rect,
    edge: Option<DockEdge>,
    /// The workspace the gesture began with.
    start: Arc<Workspace<P>>,
    /// The first size the gesture gave the window's column ([`WindowChange::size`]): a cancel and the commit's `before`
    /// take that size back to `start`'s.
    sized: Option<Action<P>>,
    /// The workspace the gesture's last update reported: a host that replays the area's actions holds the window's
    /// sizes in it, also while the binding waits for the commit.
    told: Option<Arc<Workspace<P>>>,
    /// The last change the window reported: a resize by keys reports none in a pass without a key.
    last: Option<WindowChange<P>>,
}

/// `size`, a size of a window's column ([`WindowChange::size`]), named by `panel`.
fn size_named<P>(size: Action<P>, panel: P) -> Option<Action<P>> {
    match size {
        Action::ResizeIconic { width, .. } => Some(Action::resize_iconic(panel, width)),
        Action::SetColumnSteps { steps, .. } => Some(Action::set_column_steps(panel, steps)),
        _ => None,
    }
}

/// The first panel of the floating window `window` in `workspace`.
fn first_panel<P: Clone + Eq + Hash>(workspace: &Workspace<P>, window: u64) -> Option<P> {
    workspace.layout().floating.iter().find(|held| held.id == window)?.panels().next().cloned()
}

/// A workspace that holds only the floating window `window` of `workspace`, at its place and with its column's sizes, and
/// `panel` as its only panel. An action that names `panel` reads that window's sizes in it, though `workspace` holds the
/// window under other panels: the host can have renamed or replaced them since.
fn window_named<P: Clone + Eq + Hash>(workspace: &Workspace<P>, window: u64, panel: &P) -> Option<Workspace<P>> {
    let mut held = workspace.layout().floating.iter().find(|held| held.id == window)?.clone();
    held.column.groups = vec![Group::new(vec![panel.clone()], 0)];
    Some(Workspace::new(Layout::new(None, vec![held])))
}

impl<P: Clone + Eq + Hash> Moving<P> {
    /// The gesture's [`Moving::last`] change at the place and the size its window has in `current`, which the area shows:
    /// an edit of the host can have given it others since. The window's first panel names it. `None` when nothing changed
    /// since the gesture began, or the workspace no longer holds the window.
    fn resting(&self, current: &Workspace<P>) -> Option<WindowChange<P>> {
        let WindowChange { mut change, size, .. } = self.last.clone().filter(|last| last.change.phase == GesturePhase::Update)?;
        let window = current.layout().floating.iter().find(|window| window.id == self.window)?;
        let panel = window.panels().next()?.clone();
        change.rect = window.rect;
        let size = match size {
            Some(Action::ResizeIconic { .. }) => Some(Action::resize_iconic(panel.clone(), window.column.iconic_width)),
            Some(Action::SetColumnSteps { .. }) => window.column.steps.map(|steps| Action::set_column_steps(panel.clone(), steps)),
            _ => None,
        };
        Some(WindowChange { panel, change, edge: window.edge, size })
    }

    /// Keeps the workspace that the gesture's own events in `events` reported last, as [`Moving::told`].
    fn tell(&mut self, events: &EditEvents<Arc<Workspace<P>>>) {
        let own = events.iter().any(|event| event.id() == Some(self.id));
        if let Some(landed) = events.landed().filter(|_| own) {
            self.told = Some(Arc::clone(landed));
        }
    }

    /// The gesture's [`Moving::sized`], named by the first panel that its window holds in `current`: the panel that named
    /// it can have left the window since. Another workspace of the gesture tells that size by [`window_named`].
    fn sized_in(&self, current: &Workspace<P>) -> Option<Action<P>> {
        size_named(self.sized.clone()?, first_panel(current, self.window)?)
    }

    /// [`Moving::told`] with its window under the name `panel` ([`window_named`]).
    fn told_of(&self, panel: &P) -> Option<Workspace<P>> {
        window_named(self.told.as_deref()?, self.window, panel)
    }
}

/// What a move or resize of an in-app floating window reported in a pass.
#[derive(Clone)]
struct WindowChange<P> {
    /// The window's first panel.
    panel: P,
    /// The change, with the rect the window keeps.
    change: PlacementChange,
    edge: Option<DockEdge>,
    /// The size a resize gives the window's column beside its rect: its steps, or its width while it is collapsed.
    size: Option<Action<P>>,
}

/// Where a window's resize stood when another action committed it ([`window_change`]).
#[derive(Clone, Copy)]
struct CommittedAt {
    window: u64,
    /// Where the pointer is held; `None` for a resize by keys.
    pointer: Option<Pos2>,
    /// The rect the commit gave the window.
    rect: Rect,
}

impl CommittedAt {
    /// Whether `moved` reports no change since the commit. A held pointer reports its place in each pass. A resize by
    /// keys reports only its end then, at the rect it left the window at or the one the window has in `current` since.
    fn rests<P: Clone + Eq + Hash>(&self, moved: &WindowChange<P>, current: &Workspace<P>) -> bool {
        let Some(window) = current.layout().floating.iter().find(|window| window.id == self.window && window.contains(&moved.panel)) else {
            return false;
        };
        let change = &moved.change;
        if change.pointer != self.pointer {
            return false;
        }
        let same = |rect: Rect| (rect.min - change.rect.min).abs().max_elem() <= 0.5 && (rect.max - change.rect.max).abs().max_elem() <= 0.5;
        match change.phase {
            _ if self.pointer.is_some() => true,
            GesturePhase::Cancel => true,
            GesturePhase::Commit => same(self.rect) || same(window.rect),
            _ => false,
        }
    }
}

/// The drag of a split's divider. Its `SplitArea` owns the gesture, and another action of a pass can end it for the host
/// before the release ([`split_commit`]).
#[derive(Clone)]
struct SplitDrag<P> {
    /// The gesture of the `SplitArea`.
    own: GestureId,
    /// That `SplitArea` is the one that shows the dividers over the canvas ([`Pass::over_dividers`]).
    over: bool,
    /// The gesture the area reports for it. `None` once an action ended that one, until the divider moves again.
    reported: Option<GestureId>,
    label: Arc<str>,
    /// The workspace the reported gesture began with.
    start: Arc<Workspace<P>>,
    /// The workspace with the sizes the divider proposed last, before the binding's check.
    last: Arc<Workspace<P>>,
}

/// A divider drag's gesture and what its commit needs of the drag's start.
#[derive(Clone)]
struct Resizing<P> {
    id: GestureId,
    /// The workspace the drag began with.
    start: Arc<Workspace<P>>,
    /// The first resize of each size the drag changed: those go back to `start`'s in the commit's `before`.
    resized: Vec<Action<P>>,
    /// The workspace with the sizes the drag reached in the last pass.
    reached: Arc<Workspace<P>>,
    /// The binding took an update of the drag, or a host that gives the workspace showed one, so the host holds what the
    /// drag reached and no longer its start.
    written: bool,
    /// An edit beside the drag changed the workspace since the start.
    edited: bool,
    /// The pass that last showed the area.
    pass: u64,
}

/// The workspace a divider drag, or the resize or keyboard move of a floating window, reached in the last pass. The dock
/// `dock` shows it while its host still holds `host`: a host that waits for the commit sees the gesture as it moves, and
/// each key of a window starts from where the one before left it.
#[derive(Clone, Debug, PartialEq)]
struct Pending<P> {
    dock: Id,
    host: Arc<Workspace<P>>,
    reached: Arc<Workspace<P>>,
    /// The id of the window whose gesture runs, with the size it gives the window's column ([`Moving::sized`]).
    window: Option<(u64, Option<Action<P>>)>,
}

impl<P: Clone + Eq + Hash> Pending<P> {
    /// What the dock shows for the host's workspace `host`; `None` when that is `host` itself. A window's keys report
    /// nothing between two of them, so an edit of the host that leaves the window as it was keeps what they reached.
    fn shown(&self, host: &Arc<Workspace<P>>) -> Option<Arc<Workspace<P>>> {
        if self.host.generation() != host.generation() {
            return None;
        }
        if self.host == *host {
            return Some(Arc::clone(&self.reached));
        }
        let (id, size) = self.window.as_ref()?;
        let panel = first_panel(host, *id)?;
        let (before, reached) = (window_named(&self.host, *id, &panel)?, window_named(&self.reached, *id, &panel)?);
        let window = reached.layout().floating.first()?;
        let place = Action::move_floating_with_edge(panel.clone(), window.rect, window.edge);
        let size = size.clone().and_then(|size| size_named(size, panel));
        let resized: Vec<Action<P>> = std::iter::once(place).chain(size).collect();
        if !holds_sizes(host, &before, &resized) {
            return None;
        }
        let mut next = Workspace::clone(host);
        take_sizes(&mut next, &reached, &resized);
        Some(Arc::new(next))
    }
}

impl<P: Clone> Shift for Pending<P> {
    fn shifted(&self, _: &egui::RecordShift) -> Self {
        self.clone()
    }

    fn snapped(&self, _: &Self, _: f32) -> Self {
        self.clone()
    }
}

impl<P> Default for AreaMemory<P> {
    fn default() -> Self {
        AreaMemory {
            open: None,
            in_flyout: None,
            moving: None,
            committed_at: None,
            resizing: None,
            split_told: Vec::new(),
            split: None,
            ended_drag: None,
            window_floor: 0,
            focused: None,
            host_groups: HashSet::new(),
            column_runs: HashMap::new(),
            docks_over: None,
        }
    }
}

/// What the root's drop taker reads: the dock, the layout it shows, the rights, where a floating drop lands and what
/// the host hides.
struct Drops<'a, P> {
    dock: Id,
    layout: &'a Layout<P>,
    permissions: &'a dyn Fn(&P) -> Permissions,
    config: &'a DockConfig,
    specs: &'a HashMap<P, PanelSpec>,
    unnamed: &'a PanelSpec,
    hide: HidePanels<'a>,
    maximized: Option<&'a P>,
    rtl: bool,
    top_inset: f32,
}

impl<P: Clone + Eq + Hash + Debug + Send + Sync + 'static> Drops<'_, P> {
    /// Takes a group or tab drag released on the root.
    fn take(&self, cx: &mut Cx<'_, DockRoot<'_, DockDropped<P>>>) -> Option<DockDropped<P>> {
        let ctx = cx.core.ctx.clone();
        let sizes = area_sizes(*cx.style.sizes(), self.config);
        let shell = cx.env.get::<ShellEntry>().0;
        let bounds = inset_top(shell.as_ref().map_or(cx.rect, ShellCx::float_bounds), self.top_inset);
        let floats = hide::Prune::floating(self.hide, shell.as_ref(), self.config.overlay_edge_reveals);
        let shows = |panel: &P| floats.shows(panel, &|panel| (self.permissions)(panel).is_protected());
        let space = float_space(&ctx, bounds, &sizes, self.config, self.specs, &shows);
        let origin = FloatOrigin::of(self.config, bounds);
        let dropped = self.with_target(&ctx, self.dock, sizes, shell.as_ref(), (&space, origin), |target| {
            cx.drop_target::<GroupDrag<P>, _>(target).or_else(|| cx.drop_target::<PanelDrag, _>(target))
        });
        // The action keeps rects as the layout does.
        dropped.map(|mut dropped| {
            dropped.action = origin.stored(dropped.action);
            dropped
        })
    }

    /// The area's drop target, resolving against the spots `dock` registered: the area's, or a revealed edge dock's
    /// ([`revealed_dock_registry`]). The target works in the area's layer space, `space` and the floating windows
    /// shown `origin` from where the layout keeps them.
    fn with_target<R>(
        &self,
        ctx: &Context,
        dock: Id,
        sizes: DockSizes,
        shell: Option<&ShellCx>,
        (space, origin): (&FloatSpace<P>, FloatOrigin),
        take: impl FnOnce(&DockDropTarget<'_, P>) -> R,
    ) -> R {
        let spec = |panel: &P| spec_in(self.specs, self.unnamed, panel).clone();
        let protected = |panel: &P| (self.permissions)(panel).is_protected();
        let prune = hide::Prune::new(self.layout, self.hide, shell, self.config.overlay_edge_reveals);
        let shown = origin.shown(self.layout);
        let mut target = DockDropTarget::new(ctx, dock, &shown, self.permissions);
        target.rtl = self.rtl;
        target.space = Some(space);
        target.float_on_empty = self.config.float_on_empty_drop;
        target.title_bar_docks = self.config.title_bar_docks;
        target.marks = self.config.drop_marks;
        target.frames = self.config.side_edge_zones;
        target.placing = Some(Placing::new(sizes, &spec, &protected).shown(prune.hide(), self.maximized));
        take(&target)
    }
}

/// The sizes a dock area lays out with: the dock's style, with its docked columns as cards when `config` shows them
/// ([`DockConfig::column_cards`]) and no gap beside a flush dock ([`DockConfig::flush_docks`]).
fn area_sizes(mut sizes: DockSizes, config: &DockConfig) -> DockSizes {
    sizes.column_cards = config.column_cards;
    if config.flush_docks {
        sizes.dock_gap = 0.0;
    }
    sizes
}

/// A proposed rect for an in-app floating window sized by its content.
struct Fit<P> {
    /// The id of the window that was measured.
    window: u64,
    /// The panel that identifies the window for the move action.
    panel: P,
    /// The rect at the measured size.
    rect: Rect,
    /// The edge the window keeps to.
    edge: Option<DockEdge>,
}

/// An action and the follow-ups that depend on the workspace taking it.
struct Proposed<P> {
    action: Action<P>,
    then: Vec<Action<P>>,
    /// Whether a target of the dock took this drop, so its rect is the place let go: a move of a floating window that has
    /// a native placement also records that place there.
    dropped: bool,
    /// Whether this is the resize of an OS window, which a locked workspace takes: only the panels' own permissions can
    /// refuse it.
    resized: bool,
}

impl<P> From<Action<P>> for Proposed<P> {
    fn from(action: Action<P>) -> Self {
        Self { action, then: Vec::new(), dropped: false, resized: false }
    }
}

impl<P> From<DockDropped<P>> for Proposed<P> {
    fn from(drop: DockDropped<P>) -> Self {
        Self { action: drop.action, then: drop.then, dropped: true, resized: false }
    }
}

/// What the area collects while it shows its parts.
struct Report<P> {
    actions: Vec<Proposed<P>>,
    /// The sizes the dividers of columns, flyouts and accordions set, written before `actions` as one gesture per drag
    /// ([`resize_edit`]).
    resizes: Vec<Action<P>>,
    /// How many dividers of columns, flyouts and accordions the pointer drags. A view's replay adds its run's.
    drags: usize,
    /// Why the drag of one of those dividers ended in this pass without a release. Not part of what a view's replay
    /// adds: a drag ends in the pass that runs its view.
    canceled: Option<CancelReason>,
    /// The proposed rect changes for in-app windows sized by their content ([`shown_size_edit`]), applied before
    /// `actions` so a drop that moves a panel elsewhere leaves the edit with the window it measured.
    fitted: Vec<Fit<P>>,
    events: Vec<DockEvent<P>>,
    pressed: Option<P>,
    picked: Option<P>,
    /// The changes of the open flyout the iconic columns reported, which passed the host's check in the column's run
    /// ([`Scene::flyout_check`]).
    flyout: Vec<EditEvent<Option<P>>>,
    placed: Vec<Placed<P>>,
    /// The OS windows the floating windows showed in, by their first panel.
    windows: Vec<(P, ViewportId)>,
    /// The files dropped on the floating windows that no target there took.
    files: Vec<WindowFiles<P>>,
    /// The events the floating windows' own OS windows left, window by window, each with the modifiers held in it.
    window_events: Vec<WindowEvents<P>>,
    /// The gesture sources the parts drew, in the order they showed.
    sources: Vec<DockSource<P>>,
    /// The groups shown this pass, in the order they showed.
    shown: Vec<ShownGroup<P>>,
    /// The docked groups whose host view shows apart from the tree (`DockPanels::group_view_apart`), at the rect the
    /// tree reserved for each: the area shows them after the tree (`Pass::group_apart`).
    apart: Vec<ApartGroup<P>>,
    /// The tab each `DockGroup` picked this pass (a click, or the host's focus request), by the group's id.
    picks: Vec<(Id, P)>,
    /// The divider edits of the docked tree this pass.
    split: EditEvents<Layout<P>>,
    /// Whether the dividers of the docked tree showed over the canvas ([`Pass::over_dividers`]) this pass; `None` when none
    /// showed.
    dividers: Option<bool>,
    /// The first panels of the memoized columns that ran this pass rather than replaying ([`column_view`]).
    columns_ran: Vec<PanelKey>,
    /// The docks and groups that lie over the canvas ([`TreeAt::over`]), each with its frame: the tree lays them out and
    /// the area shows them after the views shown apart from the tree, so they show over the canvas.
    over: Vec<Over>,
}

/// A group the area showed: its shown panel, its rect and, where it is a `DockGroup` (not a host's view), its id.
#[derive(Clone, Debug, PartialEq)]
struct ShownGroup<P> {
    panel: P,
    anchor: PanelKey,
    rect: Rect,
    id: Option<Id>,
}

impl<P: Clone> Shift for ShownGroup<P> {
    fn shifted(&self, by: &egui::RecordShift) -> Self {
        ShownGroup { rect: self.rect.shifted(by), ..self.clone() }
    }

    fn snapped(&self, to: &Self, within: f32) -> Self {
        ShownGroup { rect: self.rect.snapped(&to.rect, within), ..self.clone() }
    }
}

/// A docked group whose host view shows apart from the tree (`DockPanels::group_view_apart`): its panels, the shown
/// one, the rect the tree reserved for the view (under the grip strip of a rail) and the place it reserved for the
/// view's focus stops (`focus::reserve_slot`), so they keep their place in Tab and F6 order. A group of a column whose
/// groups scroll carries the view the column shows them in, which cuts the host view. `rail` is the tool rail the view
/// shows above or below its neighbor.
#[derive(Clone, Debug, PartialEq)]
struct ApartGroup<P> {
    panels: Vec<P>,
    active: usize,
    rect: Rect,
    slot: Id,
    clip: Option<Rect>,
    rail: Option<StackedRail>,
}

impl<P: Clone> Shift for ApartGroup<P> {
    fn shifted(&self, by: &egui::RecordShift) -> Self {
        ApartGroup { rect: self.rect.shifted(by), clip: self.clip.map(|clip| clip.shifted(by)), ..self.clone() }
    }

    fn snapped(&self, to: &Self, within: f32) -> Self {
        let clip = match (self.clip, to.clip) {
            (Some(clip), Some(to)) => Some(clip.snapped(&to, within)),
            (clip, _) => clip,
        };
        ApartGroup { rect: self.rect.snapped(&to.rect, within), clip, ..self.clone() }
    }
}

/// Where a dock column was placed, named by a panel of its first group.
#[derive(Clone, Debug, PartialEq)]
struct Placed<P> {
    panel: P,
    rect: Rect,
}

impl<P: Clone> Shift for Placed<P> {
    fn shifted(&self, by: &egui::RecordShift) -> Self {
        Placed { rect: self.rect.shifted(by), ..self.clone() }
    }

    fn snapped(&self, to: &Self, within: f32) -> Self {
        Placed { rect: self.rect.snapped(&to.rect, within), ..self.clone() }
    }
}

/// A dock or group that lies over the canvas ([`TreeAt::over`]): its node's path in the tree, the frame the tree laid it
/// out at and the room its flyouts and its inner-edge divider keep to (the host's reveal bounds for a revealed dock).
#[derive(Clone, Debug, PartialEq)]
struct Over {
    path: Vec<bool>,
    rect: Rect,
    within: Rect,
}

impl Shift for Over {
    fn shifted(&self, by: &egui::RecordShift) -> Self {
        Over { rect: self.rect.shifted(by), within: self.within.shifted(by), ..self.clone() }
    }

    fn snapped(&self, to: &Self, within: f32) -> Self {
        Over { rect: self.rect.snapped(&to.rect, within), within: self.within.snapped(&to.within, within), ..self.clone() }
    }
}

/// What a column or the docked tree drew in its run that the area reports in every pass it shows: the gesture
/// sources, the groups, the placed dock columns, the groups whose host view shows apart from the tree, the docks
/// and groups laid out over the canvas, and how many dividers the pointer drags. A view's replay returns its run's, moved
/// with the record.
#[derive(Clone, Debug, PartialEq)]
struct Drawn<P> {
    sources: Vec<DockSource<P>>,
    shown: Vec<ShownGroup<P>>,
    placed: Vec<Placed<P>>,
    apart: Vec<ApartGroup<P>>,
    over: Vec<Over>,
    drags: usize,
}

impl<P: Clone> Shift for Drawn<P> {
    fn shifted(&self, by: &egui::RecordShift) -> Self {
        Drawn {
            sources: self.sources.shifted(by),
            shown: self.shown.shifted(by),
            placed: self.placed.shifted(by),
            apart: self.apart.shifted(by),
            over: self.over.shifted(by),
            drags: self.drags,
        }
    }

    fn snapped(&self, to: &Self, within: f32) -> Self {
        Drawn {
            sources: self.sources.snapped(&to.sources, within),
            shown: self.shown.snapped(&to.shown, within),
            placed: self.placed.snapped(&to.placed, within),
            apart: self.apart.snapped(&to.apart, within),
            over: self.over.snapped(&to.over, within),
            drags: self.drags,
        }
    }
}

/// How far the report had grown when a view's run began ([`Pass::drawn_since`]).
#[derive(Clone, Copy)]
struct Mark {
    sources: usize,
    shown: usize,
    placed: usize,
    apart: usize,
    over: usize,
    drags: usize,
}

/// The inputs of the workspace's derived values: the workspace, the panels' specs, the lock and the least widths
/// measured from the panels' content ([`LeastWidths::revision`]).
#[derive(Clone, Copy, crate::contract::MemoProps)]
pub(super) struct ModelKey {
    workspace: Revision,
    specs: Revision,
    locked: bool,
    least_widths: u64,
}

/// The least widths the area measured of the groups showing panels with `PanelSpec::least_width_from_content`, by
/// panel, and the heights of the tool rails it shows above or below their neighbor (`PanelSpec::rail_row`), kept in
/// the session memory under the area's id. Each change bumps the revision, which the model's key reads.
#[derive(Clone, Default)]
struct LeastWidths {
    revision: u64,
    widths: HashMap<PanelKey, f32>,
    rails: HashMap<PanelKey, RailRow>,
}

impl LeastWidths {
    fn id(dock: Id) -> Id {
        crate::runtime::memory::sub(dock, "least widths")
    }

    /// What `f` reads of the widths kept for the area `dock`.
    fn read<R>(ctx: &Context, dock: Id, f: impl FnOnce(&LeastWidths) -> R) -> R {
        crate::runtime::memory::with_session::<LeastWidths, _>(ctx, Self::id(dock), |kept| f(kept))
    }

    /// Keeps `width` as `panel`'s least width where it is the first, is wider than the kept one, or is more than half a
    /// point narrower, and returns whether it kept it. A width that is not finite, is negative or is above
    /// [`SizeLimits::BOUND`] is not one the content can take: the width kept before stays.
    fn note(ctx: &Context, dock: Id, panel: PanelKey, width: f32) -> bool {
        if !(width.is_finite() && (0.0..=SizeLimits::BOUND).contains(&width)) {
            return false;
        }
        crate::runtime::memory::with_session::<LeastWidths, _>(ctx, Self::id(dock), |kept| {
            let keeps = kept.widths.get(&panel).is_none_or(|before| width > *before || *before - width > 0.5);
            if keeps {
                kept.widths.insert(panel, width);
                kept.revision = kept.revision.wrapping_add(1);
            }
            keeps
        })
    }

    /// Keeps `row` as what the tool rail `panel` measured where a height of it differs from the kept one by more than half
    /// a point, and asks for a frame that lays the area out by it. Heights outside [`SizeLimits::BOUND`] are left.
    fn note_rail(ctx: &Context, dock: Id, panel: PanelKey, row: RailRow) {
        if matches!(row, RailRow::Heights(heights) if !heights.iter().all(|height| (0.0..=SizeLimits::BOUND).contains(height))) {
            return;
        }
        let keeps = crate::runtime::memory::with_session::<LeastWidths, _>(ctx, Self::id(dock), |kept| {
            let same = kept.rails.get(&panel).is_some_and(|before| match (before, &row) {
                (RailRow::Heights(before), RailRow::Heights(heights)) => {
                    before.iter().zip(heights).all(|(before, height)| (before - height).abs() <= 0.5)
                }
                (before, row) => before == row,
            });
            if !same {
                kept.rails.insert(panel, row);
                kept.revision = kept.revision.wrapping_add(1);
            }
            !same
        });
        if keeps {
            // Through the framework, so a memoized host view around the area runs again too.
            crate::runtime::frame::request_repaint(ctx);
        }
    }
}

/// A tool rail shown alone in a group of the docked tree above or below its neighbor: its grid, and whether it lies
/// flat, with the grip at the start of its row ([`DockGrid::lies_flat`]).
#[derive(Clone, Copy, Debug, PartialEq)]
struct StackedRail {
    grid: DockGrid,
    flat: bool,
}

impl StackedRail {
    /// The ground of the rail's row `rect`: the rail paints its own under its buttons, and the rest of a flat row, with
    /// the grip, has the same. The child takes its place among the ids in both shapes, so the view shown after it keeps
    /// its ids as the rail turns.
    fn ground(self, ui: &mut Ui, rect: Rect) {
        in_room(ui, rect, |ui| {
            if self.flat {
                Stack::new().fill().surface(SurfaceKind::Chrome).pad(Pad::None).show(ui, |_, _| {});
            }
        });
    }

    /// Measures the host view of the group `members` at the width of `view`, where the rail shows, and returns the heights
    /// the rail takes there ([`Scene::host_height`]), for `LeastWidths::note_rail`; `None` where the host leaves the
    /// group to the dock.
    fn measure<P: Clone + Eq + Hash>(
        self,
        ui: &mut Ui,
        body: &mut BodyCx<'_>,
        scene: &Scene<'_, P>,
        panels: &RefCell<&mut dyn DockPanels<P>>,
        (members, active): (&[P], usize),
        view: Rect,
    ) -> Option<RailRow> {
        let height = scene.host_height(ui, body, panels, (members, active), view);
        let height = height.filter(|height| height.is_finite() && *height >= 0.0)?;
        // A flat rail is as tall as its rows. Another one scrolls in less, down to one row.
        let grip = scene.sizes.grip;
        let one = self.grid.width(1) + grip;
        let heights = if self.flat { [height; 2] } else { [one, one.max(height + grip)] };
        Some(RailRow::Heights(heights))
    }
}

/// The dock of the floating window `window` of the area `dock`.
fn window_dock(dock: Id, window: u64) -> Id {
    dock.with(("floating", window))
}

/// Where the docked column `at` of the dock on `edge` stands among the area's columns.
fn docked_place(edge: DockEdge, at: usize) -> (&'static str, DockEdge, usize) {
    ("docked", edge, at)
}

/// The id of the area's column at `place`: a [`docked_place`], or a window's.
fn column_id(dock: Id, place: impl Hash + Debug) -> Id {
    dock.with(("column", place))
}

/// The id of the icons of the column `column`, while it is collapsed.
fn iconic_id(column: Id) -> Id {
    column.with("iconic column")
}

/// The columns of the dock on `edge` under `node`.
fn docked_columns<P>(node: &Node<P>, edge: DockEdge) -> &[Column<P>] {
    match node {
        Node::Dock { side, columns, .. } if *side == edge => columns,
        Node::Split { first, second, .. } => {
            let found = docked_columns(first, edge);
            if found.is_empty() { docked_columns(second, edge) } else { found }
        }
        _ => &[],
    }
}

/// The edge and the index of the docked column of `layout` that holds `panel`.
fn docked_at<P: Hash>(layout: &Layout<P>, panel: PanelKey) -> Option<(DockEdge, usize)> {
    let root = layout.root.as_ref()?;
    [DockEdge::Start, DockEdge::End].into_iter().find_map(|edge| {
        let holds = |column: &Column<P>| column.panels().any(|held| PanelKey::of(held) == panel);
        docked_columns(root, edge).iter().position(holds).map(|at| (edge, at))
    })
}

/// Moves what the docked iconic columns of the area `dock` keep of their flyouts to where the columns show in this pass.
/// A docked column's id counts the columns that show before it, so the record of a flyout follows its panel in `shown`,
/// the layout the area shows. It stays where it is while the panel is only hidden, and goes once `held`, the whole layout,
/// has no docked column with the panel.
fn place_docked_flyouts<P: Hash>(ctx: &Context, dock: Id, open: Option<&P>, held: &Layout<P>, shown: &Layout<P>, revealing: [bool; 2]) {
    let start = revealed_dock_registry(dock, DockEdge::Start);
    let end = revealed_dock_registry(dock, DockEdge::End);
    place_flyouts(ctx, &[dock, start, end], open.map(PanelKey::of), |from, panel| match docked_at(shown, panel) {
        Some((edge, at)) => {
            let registry = match edge {
                DockEdge::Start if revealing[0] => start,
                DockEdge::End if revealing[1] => end,
                _ => dock,
            };
            Some((registry, iconic_id(column_id(registry, docked_place(edge, at)))))
        }
        None => docked_at(held, panel).map(|_| from),
    });
}

/// The ids of the floating windows the area's workspace held when it last showed, kept in the session memory under the
/// area's id, so a panic in the area's run does not lose them.
#[derive(Clone, Default)]
struct HeldWindows(Vec<u64>);

impl HeldWindows {
    /// Takes the windows `layout` holds now, and drops what the columns of the closed ones kept of their flyouts. A
    /// window the host only hides is still in the layout.
    fn update<P>(ctx: &Context, dock: Id, layout: &Layout<P>) {
        let id = crate::runtime::memory::sub(dock, "held windows");
        let closed = crate::runtime::memory::with_session::<HeldWindows, _>(ctx, id, |held| {
            let closed: Vec<u64> = held.0.iter().copied().filter(|id| !layout.floating.iter().any(|window| window.id == *id)).collect();
            if !closed.is_empty() || held.0.len() != layout.floating.len() {
                held.0 = layout.floating.iter().map(|window| window.id).collect();
            }
            closed
        });
        for window in closed {
            forget_flyouts(ctx, window_dock(dock, window));
        }
    }
}

/// `spec` with its least width raised to `width` where it is less, its maximum width with it where that is below (the
/// least wins over a smaller most, as [`SizeLimits::clamp`] has it).
fn at_least_wide(mut spec: PanelSpec, width: f32) -> PanelSpec {
    if width > spec.limits.min.x {
        spec.limits.min.x = width;
        if let Some(max) = spec.limits.max.as_mut() {
            max.x = max.x.max(width);
        }
    }
    spec
}

/// What every part of one pass reads.
struct Scene<'s, P> {
    dock: Id,
    /// The window the area shows in. A floating window's parts may run in an OS window of their own.
    viewport: ViewportId,
    /// The key the pruned layout was derived under: what every group's derived values follow.
    view: u128,
    /// [`Workspace::generation`] of the workspace the area shows.
    generation: u64,
    sizes: DockSizes,
    config: &'s DockConfig,
    layout: &'s Layout<P>,
    host_groups: &'s HashSet<PanelKey>,
    /// The workspace's layout before the hidden-panel prune: the panels a close of a group acts on, hidden ones included.
    unpruned: &'s Layout<P>,
    /// The workspace shown, which takes the note of the heights its groups are drawn at.
    workspace: &'s Workspace<P>,
    /// Whether a panel shows in a floating window ([`hide::Prune::floating`]), also one a revealed dock shows now.
    floats: &'s dyn Fn(&P) -> bool,
    specs: &'s HashMap<P, PanelSpec>,
    /// The spec of a panel the specs do not name.
    unnamed: &'s PanelSpec,
    permissions: &'s HashMap<P, Permissions>,
    keys: &'s HashMap<PanelKey, P>,
    space: &'s FloatSpace<P>,
    bounds: Rect,
    /// Where the layout keeps its floating windows' rects from the area's layer space.
    origin: FloatOrigin,
    auto_collapse: bool,
    /// The check of the host's flyout binding (`DockArea::flyout`): a column learns in its own run that the host refuses
    /// a change of the open flyout.
    flyout_check: Option<BindCheck<'s, Option<P>>>,
    /// The panel whose window takes over the held press, with its grab point (`DockArea::continue_move`).
    continue_move: Option<(&'s P, Vec2)>,
    /// The panel whose group takes key focus in this pass (`DockArea::focus`).
    focus: Option<&'s P>,
    /// The panel whose window comes to the front (`DockArea::raise`).
    raise: Option<&'s P>,
    /// The panel the window cycle landed on (`focus::take_brought`): its group shows it, and its window comes to the
    /// front.
    brought: Option<&'s P>,
    /// The panel whose group is the current one: `DockArea::current_panel`, else the group that last held key focus.
    current_panel: Option<&'s P>,
    /// The panel whose frame is maximized (`DockArea::maximized`).
    maximized: Option<&'s P>,
    rtl: bool,
    /// The docked places floating panels left, for Dock Panel.
    floated: &'s [(P, Location<P>)],
    rail_footer: Option<&'s P>,
    /// The style of the `Ui` the area was shown in, which the bodies of `PanelSpec::host_body` panels lay out with.
    host_style: &'s HostStyle,
    /// [`AreaMemory::column_runs`] as the pass began.
    column_runs: HashMap<PanelKey, u64>,
    /// The workspace is locked (`DockArea::locked`).
    locked: bool,
}

/// What leaves the group of `anchor`, which shows `shown`, in this pass by a drag that starts, a tab torn off, a Float
/// command or a press of the flyout's Float button, which counts while `floats_out`.
fn leaving<P: Clone + Eq + Hash + Send + Sync + 'static>(
    scene: &Scene<'_, P>,
    output: &DockGroupOutput,
    (anchor, shown): (&P, &P),
    floats_out: bool,
) -> Option<DragUnit<P>> {
    let panel = |key: PanelKey| scene.panel(key).cloned().map(DragUnit::Panel);
    if output.drag_started {
        let tab = drag::active::<PanelDrag>(&output.response.ctx).and_then(|drag| panel(drag.panel));
        return Some(tab.unwrap_or_else(|| DragUnit::Group(anchor.clone())));
    }
    if let Some(torn) = &output.torn_off {
        return panel(torn.grabbed);
    }
    let runs = |command| output.commands.contains(&command);
    if runs(DockCommands::FloatGroup) {
        return Some(DragUnit::Group(anchor.clone()));
    }
    (runs(DockCommands::FloatPanel) || output.float && floats_out).then(|| DragUnit::Panel(shown.clone()))
}

/// The spec of `panel` in `specs`, or `unnamed`.
fn spec_in<'s, P: Eq + Hash>(specs: &'s HashMap<P, PanelSpec>, unnamed: &'s PanelSpec, panel: &P) -> &'s PanelSpec {
    specs.get(panel).unwrap_or(unnamed)
}

/// The least and the most height the docked group `node` is drawn at: its panels' limits with the strips it shows, none
/// over a canvas or a group whose tabs are hidden. `rail` is the heights of a tool rail above or below its neighbor
/// (`PanelSpec::rail_heights`), which shows no strip.
fn leaf_height_limits<'s, P: 's>(node: &Node<P>, sizes: &DockSizes, rail: Option<[f32; 2]>, spec: &dyn Fn(&P) -> &'s PanelSpec) -> [f32; 2] {
    if let Some(heights) = rail {
        return heights;
    }
    let least = |panel: &P| spec(panel).limits.min.y.max(sizes.least_pane);
    let most = |panel: &P| spec(panel).limits.max.map_or(f32::INFINITY, |max| max.y);
    match node {
        Node::Tabs { panels, tabs_hidden, .. } => {
            let bare = matches!(&panels[..], [only] if spec(only).canvas);
            let strip = if bare || *tabs_hidden { 0.0 } else { sizes.open_strip() };
            let low = panels.iter().map(least).fold(0.0, f32::max);
            [low + strip, panels.iter().map(most).fold(low, f32::max) + strip]
        }
        Node::Stack { entries, .. } => {
            let low = entries.iter().map(|entry| if entry.open { sizes.open_strip() + least(&entry.panel) } else { sizes.strip }).sum();
            [low, f32::INFINITY]
        }
        _ => [0.0, f32::INFINITY],
    }
}

/// What an area derives from its workspace, its panels' specs, its lock and the least widths it measured, kept while none
/// of them changes: whether the workspace is valid, and for each panel in its layout the spec (with its measured least
/// width), the permissions (narrowed when locked) and the key.
struct DockModel<P> {
    error: Option<InvalidGeometry>,
    specs: HashMap<P, PanelSpec>,
    /// The spec of a panel `specs` does not name.
    unnamed: PanelSpec,
    rights: HashMap<P, Permissions>,
    keys: HashMap<PanelKey, P>,
}

impl<P: Clone + Eq + Hash> DockModel<P> {
    /// The model of `workspace`, with each spec that asks for it (`PanelSpec::least_width_from_content`) at least as
    /// wide as `least` holds for its panel.
    fn of(workspace: &Workspace<P>, specs: &dyn SpecSource<P>, locked: bool, least: &LeastWidths) -> Self {
        let error = workspace.validate().err().map(|error| InvalidGeometry { error });
        let panels = if error.is_none() { workspace.layout().panels() } else { Vec::new() };
        let rights = panels
            .iter()
            .map(|panel| {
                let rights = specs.permissions(panel);
                ((*panel).clone(), if locked { rights.locked() } else { rights })
            })
            .collect();
        DockModel {
            error,
            specs: panels
                .iter()
                .map(|panel| {
                    let spec = specs.spec(panel);
                    let measured =
                        (spec.least_width_from_content && !spec.host_body).then(|| least.widths.get(&PanelKey::of(*panel)).copied()).flatten();
                    let mut spec = match measured {
                        Some(width) => at_least_wide(spec, width),
                        None => spec,
                    };
                    spec.rail_row = least.rails.get(&PanelKey::of(*panel)).copied().unwrap_or_default();
                    ((*panel).clone(), spec)
                })
                .collect(),
            unnamed: PanelSpec::new(Label::default()),
            rights,
            keys: panels.iter().map(|panel| (PanelKey::of(*panel), (*panel).clone())).collect(),
        }
    }
}

/// The parts of a group that show the host's code (`Scene::hosted`).
#[derive(Clone, Copy, Debug, Hash)]
enum HostPart {
    Body,
    Footer,
    RailFooter,
    Strip,
    View,
}

impl<'s, P: Clone + Eq + Hash> Scene<'s, P> {
    /// Gives `target` what every target of a floating window or a flyout takes from the area.
    fn set_up<'t>(&self, target: &mut DockDropTarget<'t, P>)
    where
        's: 't,
    {
        target.rtl = self.rtl;
        target.space = Some(self.space);
        target.float_on_empty = self.config.float_on_empty_drop;
        target.title_bar_docks = self.config.title_bar_docks;
        target.marks = self.config.drop_marks;
        target.frames = self.config.side_edge_zones;
    }

    /// The least and the most height the docked group `node` is drawn at: its panels' limits with the strips it shows.
    fn height_limits(&self, node: &Node<P>) -> [f32; 2] {
        let rail = match node {
            Node::Tabs { panels, .. } => panels.first().and_then(|panel| self.stacked_rail(panel)),
            _ => None,
        };
        leaf_height_limits(node, &self.sizes, rail, &|panel| self.spec(panel))
    }

    /// The least and the most height of `panel` where it is a tool rail alone in a group of the docked tree that lies
    /// above or below its neighbor; `None` for every other panel and place.
    fn stacked_rail(&self, panel: &P) -> Option<[f32; 2]> {
        let heights = self.spec(panel).rail_heights(&self.sizes)?;
        self.is_stacked(panel).then_some(heights)
    }

    /// The rail `panel` where it is one alone in a group of the docked tree above or below its neighbor, `width` wide
    /// beside its grip.
    fn rail_row(&self, panel: &P, width: f32) -> Option<StackedRail> {
        let spec = self.spec(panel);
        let grid = spec.rail_grid(&self.sizes).filter(|_| self.is_stacked(panel))?;
        Some(StackedRail { grid, flat: spec.rail_row != RailRow::Group && grid.lies_flat(width) })
    }

    /// The parts of a group's rect for its grip strip, `grip` points deep, and for the view the host shows: the strip is
    /// at the start of a `flat` rail and on top of any other view. With no grip the strip is empty.
    fn grip_and_view(&self, rect: Rect, grip: f32, flat: bool) -> (Rect, Rect) {
        if flat {
            let (strip, rest) = Flow::new(rect, self.rtl).take_start(grip.min(rect.width()));
            (strip, rest.rect())
        } else if grip > 0.0 {
            rect.split_top_bottom_at_y(rect.top() + grip.min(rect.height()))
        } else {
            (Rect::NOTHING, rect)
        }
    }

    /// Whether `panel` is alone in a group of the docked tree that lies above or below its neighbor.
    fn is_stacked(&self, panel: &P) -> bool {
        self.layout.root.as_ref().is_some_and(|root| stacked_leaves(root).into_iter().any(|(_, leaf)| leaf == panel))
    }

    /// [`Scene::flyout_check`] as props of the views whose columns ask it.
    fn flyout_check_props(&self) -> Option<&dyn MemoProps> {
        self.flyout_check.as_ref().map(|check| -> &dyn MemoProps { check })
    }

    /// Runs `run`, which shows host code of `panel` as its `part`, on `ui`. Where the panel's body is the app's own egui
    /// code (`PanelSpec::host_body`), it runs with the style of the `Ui` the area was shown in, and only in the pass's
    /// real run: a measuring run takes what its last real run took (`HostStyle::show`).
    fn hosted<R: Clone + Default + Send + Sync + 'static>(&self, panel: &P, part: HostPart, ui: &mut Ui, run: impl FnOnce(&mut Ui) -> R) -> R {
        if !self.host_body(panel) {
            return run(ui);
        }
        self.host_style.show(ui, self.host_id(panel, part), run)
    }

    /// Runs `run`, which measures `panel`'s host view at a width (`GroupAt::Measure`), on `ui`: with the style of the
    /// `Ui` the area was shown in where the panel's body is the app's own egui code. Where the view shows on the layer of
    /// `ui` (`shows_here`), the measure runs in the scope [`Scene::hosted`] shows the view in, so both runs use the same
    /// ids. A view that shows on another layer, as in a window, keeps those ids for that layer: egui takes an id on one
    /// layer in a pass.
    fn hosted_measure<R>(&self, panel: &P, shows_here: bool, ui: &mut Ui, run: impl FnOnce(&mut Ui) -> R) -> R {
        if !self.host_body(panel) {
            return run(ui);
        }
        if !shows_here {
            return self.host_style.run(ui, run);
        }
        let mut child = ui.new_child(UiBuilder::new().scope_id(self.host_id(panel, HostPart::View)));
        self.host_style.run(&mut child, run)
    }

    /// The height of the host view of the group `members` at the width of `view`, where the group shows. `None` where
    /// the host leaves the group to the dock. It paints nothing. It runs on the `Ui` the view shows on, before the view
    /// and in its scopes, so state the view keeps under its ids is what the measure reads. The measure has no bound on
    /// its height.
    fn host_height(
        &self,
        ui: &mut Ui,
        body: &mut BodyCx<'_>,
        panels: &RefCell<&mut dyn DockPanels<P>>,
        (members, active): (&[P], usize),
        view: Rect,
    ) -> Option<f32> {
        let shown = members.get(active)?;
        let ctx = ui.ctx().clone();
        let open = Rect::from_min_size(view.min, Vec2::new(view.width(), SizeLimits::BOUND));
        // The probe has the scope of `ui`, so the room in it has the scope of the view's room.
        let mut probe = ui.new_child(UiBuilder::new().scope_id(ui.scope_id()).sizing_pass().invisible());
        crate::runtime::measure::run(&ctx, || {
            in_room(&mut probe, open, |ui| {
                self.hosted_measure(shown, true, ui, |ui| panels.borrow_mut().group_view(members, active, ui, GroupAt::Measure(view.width()), body))
            })
        })
    }

    /// The scope the app's own egui code of `panel` runs in as its `part`.
    fn host_id(&self, panel: &P, part: HostPart) -> Id {
        self.dock.with(("host", part, PanelKey::of(panel)))
    }

    fn host_body(&self, panel: &P) -> bool {
        self.specs.get(panel).is_some_and(|spec| spec.host_body)
    }

    fn spec(&self, panel: &P) -> &'s PanelSpec {
        spec_in(self.specs, self.unnamed, panel)
    }

    fn permissions(&self, panel: &P) -> Permissions {
        self.permissions.get(panel).copied().unwrap_or(Permissions::ALL)
    }

    /// Whether the dividers and the window edges hold the sizes: the workspace is locked and
    /// [`DockConfig::lock_holds_sizes`] is on.
    fn holds_sizes(&self) -> bool {
        self.locked && self.config.lock_holds_sizes
    }

    /// Whether the group that shows `panel` hides its tab strip, `None` for a group with no strip to hide: one with
    /// none in the layout ([`Layout::tabs_hidden`]), and the lone panel of a floating window whose title row names it
    /// ([`named_by_window`]).
    fn tabs_hidden(&self, panel: &P) -> Option<bool> {
        let named = |window: &Floating<P>| window.contains(panel) && named_by_window(self.config, &window.column);
        self.layout.tabs_hidden(panel).filter(|_| !self.layout.floating.iter().any(named))
    }

    /// Whether a double-click on this docked panel's title can return it to a floating window.
    fn title_floats(&self, panel: &P, look: Look) -> bool {
        let rights = self.permissions(panel);
        self.config.title_double_docks && !look.in_window && look.flyout.is_none() && rights.movable && rights.floatable
    }

    fn panel(&self, key: PanelKey) -> Option<&P> {
        self.keys.get(&key)
    }

    /// Whether the docked `column` shows a rail of its icons beside it ([`IconicMode::Rail`]): an expanded column
    /// that collapses to icons.
    fn rail_beside(&self, column: &Column<P>) -> bool {
        let spec = |panel: &P| self.spec(panel).clone();
        let collapses = column.panels().all(|panel| self.permissions(panel).collapses);
        self.config.iconic_mode == IconicMode::Rail
            && !column.iconic
            && ColumnArrow::of(column, &self.sizes, &spec, collapses) == ColumnArrow::Collapse
    }

    /// The `(width, floor)` of each docked column of a dock, for [`fit_widths`]: a rail beside an expanded column adds
    /// its width to both.
    fn natural(&self, columns: &[Column<P>]) -> Vec<(f32, Option<f32>)> {
        let spec = |panel: &P| self.spec(panel).clone();
        let natural = self.sizes.natural(columns, &spec);
        columns
            .iter()
            .zip(natural)
            .map(|(column, (width, floor))| {
                if !self.rail_beside(column) {
                    return (width, floor);
                }
                let rail = self.sizes.iconic_width(column, &spec);
                (width + rail, floor.map(|floor| floor + rail))
            })
            .collect()
    }
}

/// What the docks' geometry and the docked tree's frames follow besides their room: the pruned layout (with the specs
/// and the lock), the sizes and the config.
#[derive(crate::contract::MemoProps)]
struct GeometryKey<'k> {
    view: u128,
    sizes: DockSizes,
    #[memo_props(hash = "the config derives `Hash` over every field")]
    config: &'k DockConfig,
}

/// The docks' columns as they lay out before the room shrinks them, derived per [`GeometryKey`]: for each dock, by its
/// window edge, each column's `(width, floor)` ([`Scene::natural`]) and its card's inset ([`DockSizes::card_place`]).
struct DockGeometry {
    docks: Vec<(DockEdge, Vec<ColumnExtent>, Vec<Option<CardInset>>)>,
}

/// A dock column's `(width, floor)` before the room shrinks it ([`Scene::natural`]).
type ColumnExtent = (f32, Option<f32>);

impl DockGeometry {
    fn of<P: Clone + Eq + Hash>(scene: &Scene<'_, P>, layout: &Layout<P>) -> Self {
        let spec = |panel: &P| scene.spec(panel).clone();
        let docks = [DockEdge::Start, DockEdge::End]
            .into_iter()
            .filter_map(|edge| {
                let path = layout.dock_path(edge)?;
                let Some(Node::Dock { columns, .. }) = node_at(layout.root.as_ref()?, &path) else { return None };
                let cards = columns.iter().enumerate().map(|(at, column)| scene.sizes.card_place(at, column, &spec)).collect();
                Some((edge, scene.natural(columns), cards))
            })
            .collect();
        DockGeometry { docks }
    }

    /// The `(width, floor)` and card place of each column of the dock at `edge`.
    fn dock(&self, edge: DockEdge) -> (&[ColumnExtent], &[Option<CardInset>]) {
        self.docks.iter().find(|(at, _, _)| *at == edge).map_or((&[], &[]), |(_, natural, cards)| (natural.as_slice(), cards.as_slice()))
    }
}

/// What a pass shows the docked tree with: the room, the docks' name, the open flyout, the shell and the docks'
/// geometry.
struct TreeAt<P> {
    room: Rect,
    label: Label,
    open: Option<P>,
    shell: Option<ShellCx>,
    geometry: Arc<DockGeometry>,
    claim: [Option<f32>; 2],
    /// The docks lie over the canvas: in body-only mode, or where the config asks ([`DockConfig::docks_over_canvas`]).
    over: bool,
    /// An edge reveal counts ([`DockConfig::overlay_edge_reveals`]); part of the frames' revision through the config.
    overlay_reveals: bool,
    reveal_bounds: [Option<Rect>; 2],
    /// The revision of the tree's frames: the layout, the specs, the sizes and the config ([`GeometryKey`]).
    frames: u128,
}

/// The docked tree as a memoized view: it replays while its key holds and no input reaches it.
#[derive(MemoProps)]
struct TreeView<'v, 's, P> {
    /// [`Pass::tree_key`].
    key: u128,
    #[memo_props(hash = "a dock's panels are plain values it keys by their hash")]
    rail_footer: Option<P>,
    /// [`Scene::flyout_check`], fed as props: a check input may ask for a run in every pass.
    check: Option<&'s dyn MemoProps>,
    #[memo_props(
        covered_by = "key",
        reason = "the key holds the arrangement, the specs, the requests and the versions of every panel the tree shows"
    )]
    pass: &'v mut Pass<'s, P>,
    #[memo_props(
        covered_by = "key",
        reason = "the key holds the room, the name, the open flyout, the shell's body mode and reveal, and the geometry's key"
    )]
    at: TreeAt<P>,
}

fn tree_view<P: Clone + Eq + Hash + Debug + Send + Sync + 'static>(view: &mut TreeView<'_, '_, P>, ui: &mut Ui) -> Drawn<P> {
    let mark = view.pass.mark();
    view.pass.show_tree(ui, &view.at);
    view.pass.drawn_since(mark)
}

/// A column as a memoized view: it replays while its key holds and no input reaches it.
#[derive(MemoProps)]
struct ColumnView<'v, 's, P> {
    /// The column placement, independent of the order of its tabs.
    id: Id,
    /// [`Pass::column_key`].
    key: u128,
    #[memo_props(hash = "a dock's panels are plain values it keys by their hash")]
    first: P,
    /// [`Scene::flyout_check`], as [`TreeView`] holds it.
    check: Option<&'s dyn MemoProps>,
    #[memo_props(
        covered_by = "key",
        reason = "the key holds the arrangement, the specs, the requests and the versions of the panels the column shows"
    )]
    pass: &'v mut Pass<'s, P>,
    #[memo_props(covered_by = "key", reason = "the arrangement in the key holds the column")]
    column: &'v Column<P>,
    #[memo_props(
        covered_by = "key",
        reason = "the key holds the column's size and the inputs a replay shift leaves unshifted; the column's place moves by that shift"
    )]
    at: ColumnAt<P>,
    name: Label,
}

fn column_view<P: Clone + Eq + Hash + Debug + Send + Sync + 'static>(view: &mut ColumnView<'_, '_, P>, ui: &mut Ui) -> Drawn<P> {
    let mark = view.pass.mark();
    let cell = view.at.cell;
    // A run of the replay audit stands in for a replay, which leaves the stepped heights as they are.
    if !crate::runtime::in_audit_run(ui.ctx()) {
        view.pass.report.columns_ran.extend(view.column.panels().next().map(PanelKey::of));
    }
    view.pass.column(ui, &view.name, view.column, view.at.clone(), view.id);
    // The column takes no room in flow; the run covers its cell, so the pointer over it runs it again.
    ui.expand_to_include_rect(cell);
    view.pass.drawn_since(mark)
}

/// What the area reports from one pass.
struct Passed<P> {
    /// The divider sizes and window moves of `edit`, as actions on the workspace the pass started with.
    geometry: Vec<Action<P>>,
    /// The pass's other actions, as `show_area` proposes them.
    actions: Vec<Proposed<P>>,
    /// The proposed fits at the start of `actions`, checked against the installed workspace.
    fitted: Vec<Fit<P>>,
    events: Vec<DockEvent<P>>,
    focused: Option<P>,
    pressed: Option<P>,
    picked: Option<P>,
    edit: EditEvents<Arc<Workspace<P>>>,
    space: Option<FloatSpace<P>>,
    columns: Vec<(P, Rect)>,
    windows: Vec<(P, ViewportId)>,
    files: Vec<WindowFiles<P>>,
    window_events: Vec<WindowEvents<P>>,
    sources: Vec<DockSource<P>>,
}

/// How a group is shown: minimized, its tab strip hidden, whether it is an accordion section (with its open state), and
/// whether it is in a floating window, where nothing goes beside it.
#[derive(Clone, Copy)]
struct Look {
    /// A column group keeps its identity across the addition or removal of the scrolling parent.
    id: Option<Id>,
    minimized: bool,
    tabs_hidden: bool,
    section: Option<bool>,
    in_window: bool,
    /// The group shows in the flyout of an iconic column at this edge, a popup of its own: it draws there, never apart
    /// from the tree.
    flyout: Option<DockEdge>,
    /// The group is the lone one of a floating window whose title row names its panel ([`named_by_window`]): it shows
    /// no header of its own.
    named: bool,
    /// The group is a tool rail alone in a compact floating window ([`Pass::bare_rail`]): it shows no grip strip.
    bare: bool,
}

/// Whether a floating window holding `column` names its panel in its title row, so its group shows no header: under
/// `DockConfig::titled_headers`, an expanded column of one group of one panel.
fn named_by_window<P>(config: &DockConfig, column: &Column<P>) -> bool {
    config.titled_headers && !column.iconic && matches!(column.groups.as_slice(), [group] if group.panels.len() == 1)
}

/// `column` as a floating window lays it out: the group of a window whose title row names its panel ([`named_by_window`])
/// shows no tab strip, so the column's heights count none, as for a group whose tabs are hidden.
fn laid_in_window<'c, P: Clone>(config: &DockConfig, column: &'c Column<P>) -> Cow<'c, Column<P>> {
    if !named_by_window(config, column) {
        return Cow::Borrowed(column);
    }
    let mut stripless = column.clone();
    for group in &mut stripless.groups {
        group.tabs_hidden = true;
    }
    Cow::Owned(stripless)
}

/// How a group runs: shown or measured as [`GroupAt`] says, or measured at the size its content wants
/// (`Proposal::Ideal`), which gives its width; the host's `group_view` takes no such measure.
#[derive(Clone, Copy)]
enum GroupRun {
    At(GroupAt),
    Ideal,
}

impl From<GroupAt> for GroupRun {
    fn from(at: GroupAt) -> Self {
        GroupRun::At(at)
    }
}

/// What a group's header shows besides its panels' bodies: the tab titles, whether the host gave any panel menu rows,
/// whether the panel menu has any row at all, the tab menu's rows when the dock shows one, and the panel commands'
/// states.
struct GroupParts {
    titles: Titles,
    hosted: bool,
    menu: bool,
    tab: Vec<PanelRow>,
    states: Vec<(DockCommands, CommandState)>,
}

/// A dock to show: its window edge, its columns and its rect.
struct DockPlan<'p, P> {
    edge: DockEdge,
    columns: &'p [Column<P>],
    rect: Rect,
    within: Rect,
    flow: Flow,
    open: Option<P>,
    /// Each column's `(width, floor)` and card place ([`DockGeometry::dock`]).
    natural: &'p [(f32, Option<f32>)],
    cards: &'p [Option<CardInset>],
}

/// What the dock at `dock`, on the left when `left`, leaves bare of the group at `leaf` it lies over.
fn beside(leaf: Rect, dock: Rect, left: bool) -> Rect {
    if left { leaf.with_min_x(leaf.min.x.max(dock.right()).min(leaf.max.x)) } else { leaf.with_max_x(leaf.max.x.min(dock.left()).max(leaf.min.x)) }
}

/// Whether a tab, a group, a window or a column of panels is dragged.
fn dock_drag<P: Send + Sync + 'static>(ctx: &Context) -> bool {
    drag::active::<PanelDrag>(ctx).is_some() || drag::active::<GroupDrag<P>>(ctx).is_some()
}

/// The point `at` of an OS window in the main window's points, and how many of those one of the window's own is, for a drop
/// that moves the whole window `moved`, if it moves one.
fn in_main_window<P>(ctx: &Context, at: Pos2, moved: Option<&Floating<P>>) -> (Pos2, f32) {
    let placed = moved.and_then(|window| window.native.as_ref()).map(|native| native.scale);
    native::to_main(ctx, at, placed).unwrap_or((at, 1.0))
}

/// The registry the revealed edge dock at `edge` of the area `dock` registers its drop spots in.
fn revealed_dock_registry(dock: Id, edge: DockEdge) -> Id {
    dock.with(("revealed dock targets", edge))
}

/// A fixed modeless layer. The shell owns its lifetime and the dock still owns its controls.
#[derive(crate::contract::Component)]
#[component(container, unregistered)]
struct RevealedDock {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    open: Bind<'static, bool>,
}

#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[style(closed = "a layer fixed at the revealed dock's rect; the dock's columns in it have their own styles")]
struct RevealedDockStyle {
    #[style(metrics)]
    metrics: Metrics,
}

impl RevealedDock {
    fn new(rect: Rect) -> Self {
        let overlay = Overlay::floating()
            .placed(rect)
            .bounds(rect)
            .size_limits(SizeLimits::new(rect.size(), rect.size()))
            .sized_by_caller()
            .body_scroll(false)
            .focus(FocusPolicy::NONE)
            .dismiss(Dismiss::new().outside(Outside::Keep).commands(false).modal(false));
        Self {
            common: Common::new(),
            props: ContainerProps::new().mount(Mount::Layer(overlay)).sizing(Sizing::Fill).pad(Pad::None),
            open: Bind::given(true),
        }
    }
}

impl Component for RevealedDock {
    const ROLE: Role = Role::GROUP;
    const PARTS: bool = false;
    const STOPS: bool = false;
    type Style = RevealedDockStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: RevealedDockStyleKey) -> Self::Style {
        Self::Style::default()
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for RevealedDock {
    fn open(&mut self) -> Option<BindMut<'_, bool>> {
        Some(self.open.reborrow())
    }
}

/// Where and how a column shows: its rect; the edge it keeps to, a dock's window edge or the float area's edge a
/// floating window keeps to; where its bar is; the rect its inner edge and flyouts stay within; and the open flyout.
/// Its flyouts open away from its edge: towards the canvas for a dock column, towards the float area's room for a
/// floating one.
#[derive(Clone)]
struct ColumnAt<P> {
    cell: Rect,
    edge: DockEdge,
    bar: ColumnBar,
    within: Rect,
    open: Option<P>,
    /// Which outer inset the column's card takes, a docked column's in a dock that shows cards ([`DockSizes::card_place`]).
    card: Option<CardInset>,
    /// The column is a tool rail alone in a compact floating window whose band holds the grip mark ([`Pass::bare_rail`]).
    bare: bool,
    /// What stands beside this column in the dock.
    beside: ColumnsBeside,
}

/// A column while the pointer drags the divider between two of its groups, where it scrolls, its saved heights are taller
/// than it, or it shows a group that was never resized or is taller or shorter than its saved height: a fact the column's
/// next pass reads. A pass that does not show the column drops it, so a drag that ends while the column is hidden saves
/// nothing when it shows again.
#[derive(Clone, Debug, PartialEq)]
struct Divided<P> {
    /// The column's component id.
    column: Id,
    /// The workspace generation the drag ran under. Another arrangement in the same place takes nothing from this.
    generation: u64,
    /// The column's height, which the drag does not make shorter; 0 until the column scrolls.
    height: f32,
    /// The column scrolled, or its saved heights were taller than it, in a pass of the drag.
    tight: bool,
    /// The drag changed the height of a group.
    moves: bool,
    /// The saved heights of its groups (`stacked_saved_height`) before the first pass that was `tight`, which size a
    /// floating window.
    saved: f32,
    /// The groups whose shown heights are not saved (`DockColumnOutput::dividing`), without those the drag resized.
    shown: Vec<DividedGroup<P>>,
}

/// A group of a column as it shows while a divider moves, at a height that is not the one saved for it.
#[derive(Clone, Debug, PartialEq)]
struct DividedGroup<P> {
    /// The first panel of the group.
    panel: P,
    /// The height saved for the group: `None` when it was never resized.
    saved: Option<f32>,
    /// The height it shows at.
    height: f32,
}

impl<P: PartialEq> DividedGroup<P> {
    /// Whether `group` is this one and still has the height that was saved for it. One the host resized since keeps its new
    /// height.
    fn matches(&self, group: &Group<P>) -> bool {
        group.height == self.saved && group.panels.contains(&self.panel)
    }

    /// Whether the group shows shorter than the height saved for it.
    fn is_shorter(&self) -> bool {
        self.saved.is_some_and(|saved| saved > self.height)
    }
}

impl<P: Clone + PartialEq> DividedGroup<P> {
    /// `column` with each group of `shown` that it still has at the height the group shows at.
    fn applied<'a>(column: &Column<P>, shown: impl Iterator<Item = &'a Self>) -> Column<P>
    where
        P: 'a,
    {
        let mut column = column.clone();
        for shown in shown {
            if let Some(group) = column.groups.iter_mut().find(|group| shown.matches(group)) {
                group.height = Some(shown.height);
            }
        }
        column
    }

    /// [`DividedGroup::applied`] for the groups that show shorter than their saved heights alone. The column needs the
    /// height of these groups as they show: with their saved heights it could scroll where the groups on screen fit.
    fn shorter_applied(column: &Column<P>, shown: &[Self]) -> Column<P> {
        Self::applied(column, shown.iter().filter(|shown| shown.is_shorter()))
    }

    /// Adds the groups of `column` that a pass reports as `reported` (`DockColumnOutput::dividing`) to `shown`. A group
    /// that `shown` has takes the height it shows at now, and its record keeps the height that was saved for it.
    fn merge(shown: &mut Vec<Self>, column: &Column<P>, reported: Vec<(P, f32)>) {
        for (panel, height) in reported {
            let Some(group) = column.groups.iter().find(|group| group.panels.contains(&panel)) else { continue };
            match shown.iter_mut().find(|shown| group.panels.contains(&shown.panel)) {
                Some(shown) => shown.height = height,
                None => shown.push(DividedGroup { panel, saved: group.height, height }),
            }
        }
    }
}

impl<P: Clone> Shift for Divided<P> {
    fn shifted(&self, _: &egui::RecordShift) -> Self {
        self.clone()
    }

    fn snapped(&self, _: &Self, _: f32) -> Self {
        self.clone()
    }
}

/// What a column reported.
struct ColumnWork<P> {
    iconic: Option<bool>,
    picked: Option<GroupItem>,
    /// The row of the host's picked in the column menu.
    after_picked: Option<GroupItem>,
    /// The dock commands run from the host's rows of the column menu.
    after_commands: Vec<DockCommands>,
    /// The row picked in an icon's menu of an iconic column, with that icon's panel.
    icon_picked: Option<(P, GroupItem)>,
    resized: Vec<(P, f32)>,
    /// The expanded width the user gave an expanded column, or the iconic width of an iconic one.
    width: Option<f32>,
    /// The size the user gave an iconic column's open flyout.
    flyout: Option<FlyoutResize<P>>,
}

/// The parts of one pass with the host's panels and what they reported.
struct Pass<'s, P> {
    scene: &'s Scene<'s, P>,
    drops: &'s Drops<'s, P>,
    /// The host, shared: the components that key their sources ask it while the bodies that show the host's panels
    /// borrow it, each borrow lasting one call.
    panels: &'s RefCell<&'s mut dyn DockPanels<P>>,
    report: Report<P>,
    /// The dock whose registry the groups shown now register their drop spots in: the area's, or a floating window's
    /// own, which takes the drops over that window on the window's layer.
    dock: Id,
    /// How many replay records are open where the area shows the host views apart from the tree
    /// (`replay::open_depth`): the records the tree's run opens beyond them leave those views' rects as holes.
    apart_depth: usize,
    /// A revealed dock's host views stay in its layer, including views normally drawn apart.
    revealing_dock: bool,
    /// The view the groups shown now scroll in, while a column whose groups are taller than it shows them: it cuts the
    /// host views of those groups shown apart from the tree.
    scroll_clip: Option<Rect>,
    /// The double arrow of the flyout's group shown last was pressed; [`Pass::column`] takes it for the group's column.
    flyout_collapsed: bool,
}

impl<'a, P: Clone + Eq + Hash + Debug + Send + Sync + 'static> DockArea<'a, P> {
    /// Shows the area across the room offered.
    pub fn show(self, ui: &mut Ui) -> DockAreaOutput<P> {
        let DockArea {
            label,
            mut workspace,
            specs,
            panels,
            config,
            hide,
            maximized,
            auto_collapse,
            locked,
            mut flyout,
            continue_move,
            focus,
            raise,
            current_panel,
            rail_footer,
            edge_reveal_bounds,
            top_inset,
        } = self;
        let ctx = ui.ctx().clone();
        let host_style = HostStyle::of(ui);
        let (rtl, window) = {
            let env = Env::of(ui);
            (env.direction.is_rtl(), env.get::<ShellEntry>().0.map(|shell| shell.window().clone()))
        };
        let id = ui.scope_id().with(("dock area", label.as_str(), window));
        let host_workspace: Arc<Workspace<P>> = match workspace.reborrow().get() {
            Some(Mixed::Same(held)) => held,
            _ => Arc::default(),
        };
        let pending = |facts: &[Pending<P>]| facts.iter().filter(|pending| pending.dock == id).find_map(|pending| pending.shown(&host_workspace));
        // What a running gesture reached that the host has yet to take.
        let mut untaken = Facts::with_last_pass(&ctx, pending);
        let held = untaken.clone().unwrap_or_else(|| Arc::clone(&host_workspace));
        let least_widths = LeastWidths::read(&ctx, id, |least| least.revision);
        let key = ModelKey { workspace: held.revision(), specs: specs.revision(), locked, least_widths };
        let model = derived(&ctx, id, &key, || LeastWidths::read(&ctx, id, |least| DockModel::of(&held, specs, locked, least)));
        let error = model.error.clone();
        let current = if error.is_none() { held } else { Arc::default() };
        // A workspace the area cannot show still holds its windows.
        if error.is_none() {
            HeldWindows::update(&ctx, id, current.layout());
        }
        let rights = &model.rights;
        let policy = |panel: &P| rights.get(panel).copied().unwrap_or(Permissions::ALL);
        let drops = Drops {
            dock: id,
            layout: current.layout(),
            permissions: &policy,
            config: &config,
            specs: &model.specs,
            unnamed: &model.unnamed,
            hide,
            maximized: maximized.as_ref(),
            rtl,
            top_inset,
        };
        let shows = Arrangement { dock: id, generation: current.generation() };
        end_replaced_drags::<P>(&ctx, shows);
        let dropped = RefCell::new(None);
        let root = DockRoot::new(|cx| {
            let taken = drops.take(cx);
            *dropped.borrow_mut() = taken.clone().map(Proposed::from);
            taken
        })
        .id(id)
        .label(label.clone())
        .shows(shows);
        let mut passed = None;
        let mut actions = Vec::new();
        open_requests::<P>(&ctx);
        // The panel the window cycle landed on (`focus::pane_windows`, declared by each group below): its group shows
        // it and its window comes to the front, as the host's `raise` brings it; the cycle puts the focus in its group.
        let brought = crate::runtime::focus::take_brought(&ctx, id).and_then(|key| model.keys.get(&PanelKey::new(key)).cloned());
        let shown = root.show(ui, |ui, body| {
            let Some(sizes) = body.style::<DockRoot<'_, DockDropped<P>>>().map(|style| area_sizes(*style.sizes(), &config)) else { return };
            let memory = body.memory::<AreaMemory<P>>();
            let window_floor = memory.window_floor.max(current.layout().window_floor());
            memory.window_floor = window_floor;
            let raise_window_floor = |snapshot: Arc<Workspace<P>>| above_floor(snapshot, window_floor);
            if workspace.reborrow().is_given()
                && let Some(held) = memory.resizing.as_mut()
                && held.reached == host_workspace
                && !holds_sizes(&host_workspace, &held.start, &held.resized)
            {
                held.written = true;
            }
            let bound = workspace.reborrow();
            let judge =
                |edit: EditEvent<Arc<Workspace<P>>>| checked_edit(&bound, edit.map(raise_window_floor)).map(|edit| edit.map(raise_window_floor));
            let input = Input {
                id,
                ctx: &ctx,
                current: &current,
                holds: error.is_none(),
                config: &config,
                panel_specs: specs,
                specs: &model.specs,
                unnamed: &model.unnamed,
                keys: &model.keys,
                hide,
                model: key,
                maximized: maximized.as_ref(),
                auto_collapse,
                continue_move: continue_move.as_ref().map(|(panel, grab)| (panel, *grab)),
                focus: focus.as_ref(),
                raise: raise.as_ref(),
                brought: brought.as_ref(),
                current_panel: current_panel.as_ref(),
                sizes,
                rtl,
                rail_footer: rail_footer.as_ref(),
                edge_reveal_bounds,
                top_inset,
                host_style: &host_style,
                judge: &judge,
                root_drop: dropped.borrow().is_some(),
            };
            let mut result = show_area(ui, body, &input, &drops, rights, &mut *panels, flyout.as_mut());
            for edit in &result.edit {
                let written = write_judged(&mut workspace, body, edit);
                // The check may give the drag another size than the pointer proposed, also one the binding holds already.
                if let Some(value) = edit.value()
                    && let Some(held) = body.memory::<AreaMemory<P>>().resizing.as_mut().filter(|held| edit.id() == Some(held.id))
                {
                    held.reached = Arc::clone(value);
                    held.written |= written;
                }
                let moving = body.memory::<AreaMemory<P>>().moving.as_ref().map(|held| held.id);
                match edit {
                    EditEvent::Update { id, value, .. } if moving == Some(*id) => {
                        // The window shows at a new size in the next pass.
                        if !written && *value != current {
                            crate::runtime::frame::request_repaint(&ctx);
                        }
                        untaken = (!written).then(|| Arc::clone(value));
                    }
                    // The binding, or the host of a given workspace, takes the end of a gesture.
                    EditEvent::Commit { .. } | EditEvent::Cancel { before: Some(_), .. } => untaken = None,
                    _ => {}
                }
            }
            // Once the host shows a drag update, the area uses the workspace the host supplies on each pass.
            let memory = body.memory::<AreaMemory<P>>();
            let window = memory.moving.as_ref().map(|held| (held.window, held.sized.clone()));
            let dragged = memory.resizing.as_ref().filter(|held| !held.written).map(|held| Arc::clone(&held.reached));
            if let Some(reached) = dragged.or_else(|| untaken.take().filter(|_| window.is_some())) {
                Facts::register(&ctx, Pending { dock: id, host: Arc::clone(&host_workspace), reached, window });
            }
            result.actions.extend(dropped.take());
            if !result.actions.is_empty() {
                let bound = workspace.reborrow();
                let before = if bound.is_given() {
                    Arc::clone(result.edit.landed().unwrap_or(&current))
                } else {
                    match bound.read(body) {
                        Some(Mixed::Same(held)) => held,
                        _ => Arc::clone(&current),
                    }
                };
                let proposed = std::mem::take(&mut result.actions);
                // The panels a floating window shows: a float is measured with those of its column.
                let prune = hide::Prune::floating(hide, body.shell().as_ref(), config.overlay_edge_reveals);
                let protected = |panel: &P| policy(panel).is_protected();
                let shown = |panel: &P| prune.shows(panel, &protected);
                let applied = apply_actions(body, &mut workspace, before, (specs, &sizes, &shown), locked, (&label, id, &ctx, &config), proposed);
                // Repaint when the measured window holds its proposed rect after the binding's checks and the pass's other actions.
                if applied.installed.as_ref().is_some_and(|installed| {
                    result
                        .fitted
                        .iter()
                        .any(|fit| installed.layout().floating.iter().any(|window| window.id == fit.window && window.rect == fit.rect))
                }) {
                    crate::runtime::frame::request_repaint(&ctx);
                }
                actions = applied.actions;
                result.edit.extend(applied.edit);
            }
            passed = Some(result);
        });
        let requested = close_requests::<P>(&ctx);
        let Passed { geometry, events, focused, pressed, picked, edit, space, columns, windows, files, window_events, sources, .. } = passed
            .unwrap_or_else(|| Passed {
                geometry: Vec::new(),
                actions: Vec::new(),
                fitted: Vec::new(),
                events: Vec::new(),
                focused: None,
                pressed: None,
                picked: None,
                edit: EditEvents::new(),
                space: None,
                columns: Vec::new(),
                windows: Vec::new(),
                files: Vec::new(),
                window_events: Vec::new(),
                sources: Vec::new(),
            });
        if shown.output.dropped.is_some() {
            cross_window::accept_cross_window(&ctx);
        }
        DockAreaOutput {
            // The edits were written before the actions were judged, so they come first.
            actions: geometry.into_iter().chain(actions).collect(),
            requested,
            events,
            focused,
            pressed,
            picked,
            error,
            edit,
            float_space: space,
            columns,
            windows,
            window_files: files,
            // The one-window view of the batches, from them, so the two cannot disagree.
            forwarded_events: window_events.iter().flat_map(|window| window.events.iter().cloned()).collect(),
            forwarded_modifiers: window_events.last().map(|window| window.modifiers),
            window_events,
            sources,
            response: shown.output.response,
            dock: id.value(),
        }
    }
}

/// Writes `edit`, which the binding's check has judged, and returns whether the value changed. The value the check gave
/// in place of another is no new proposal, and the check may change it again, so it is not asked here.
fn write_judged<T: Value>(bind: &mut Bind<'_, T>, body: &mut BodyCx<'_>, edit: &EditEvent<T>) -> bool {
    bind.reborrowed().check(|_| Validity::Ok).reborrow().write(body, edit)
}

/// What the workspace took of a pass's actions.
struct Applied<P> {
    actions: Vec<Action<P>>,
    edit: Option<EditEvent<Arc<Workspace<P>>>>,
    /// The workspace read back after a successful binding write, including any changes the binding made.
    /// A given workspace leaves installation to the host and returns `None` here.
    installed: Option<Arc<Workspace<P>>>,
}

/// The panel that `action` moves to another place, alone or with its group, column or window; `None` for an action that
/// moves none.
fn moved_panel<P>(action: &Action<P>) -> Option<&P> {
    match action {
        Action::Move { panel, .. }
        | Action::Float { panel, .. }
        | Action::MoveGroup { panel, .. }
        | Action::StepGroup { panel, .. }
        | Action::MoveColumn { panel, .. }
        | Action::MoveWindow { panel, .. }
        | Action::MovePanel { panel, .. }
        | Action::Restore { panel, .. } => Some(panel),
        _ => None,
    }
}

/// The panels' specs, the sizes of the dock's columns, and whether a panel is shown.
type PanelSizing<'a, P> = (&'a dyn SpecSource<P>, &'a DockSizes, &'a dyn Fn(&P) -> bool);

/// The workspace `snapshot` with the ids of its new windows at or above `floor` ([`Workspace::raise_window_floor`]).
fn above_floor<P: Clone + Eq + Hash>(mut snapshot: Arc<Workspace<P>>, floor: u64) -> Arc<Workspace<P>> {
    if snapshot.layout().window_floor() < floor {
        Arc::make_mut(&mut snapshot).raise_window_floor(floor);
    }
    snapshot
}

/// Applies `proposed` after this pass's geometry edits. Permissions come from `specs`, narrowed when `locked` but for the
/// resize of an OS window.
/// A refused action and its follow-ups are left out of the result. The accepted actions form one edit, which a
/// given workspace leaves for the host to apply, with the value the binding's check gives it; where the check refuses it
/// or keeps `before`, neither the edit nor an action is reported. The column a move makes for a toolbar gets its steps with it
/// ([`DockSizes::missing_steps`], at `sizes` and by the panels that are `shown`).
/// New windows take ids above every id the area has shown (`AreaMemory::window_floor`). A write through a live binding
/// acknowledges the native reports of the area `dock` only.
fn apply_actions<P: Clone + Eq + Hash + Debug + Send + Sync + 'static>(
    body: &mut BodyCx<'_>,
    workspace: &mut Bind<'_, Arc<Workspace<P>>>,
    before: Arc<Workspace<P>>,
    (specs, sizes, shown): PanelSizing<'_, P>,
    locked: bool,
    (label, dock, ctx, config): (&Label, Id, &Context, &DockConfig),
    proposed: Vec<Proposed<P>>,
) -> Applied<P> {
    let permissions = |panel: &P| specs.permissions(panel);
    let mut next = Workspace::clone(&before);
    let window_floor = body.memory::<AreaMemory<P>>().window_floor;
    next.raise_window_floor(window_floor);
    let mut actions = Vec::new();
    for Proposed { action, then, dropped, resized } in proposed {
        let locked = locked && !resized;
        let held = next.layout().clone();
        if next.apply(action.clone(), locked, permissions).is_err() {
            continue;
        }
        let steps = moved_panel(&action).and_then(|panel| sizes.missing_steps(&held, next.layout(), panel, &|panel| specs.spec(panel), shown));
        // A drop that moves a native window records the marked position and keeps the window's reported size. The rect of
        // one that shows in the app window is in the main window's points, so its place is recorded at that scale.
        let placed = match &action {
            Action::MoveFloating { panel, rect, .. } if dropped => {
                next.layout().floating.iter().find(|window| window.contains(panel)).and_then(|window| {
                    let shows: Vec<PanelSpec> = window.panels().filter(|panel| shown(panel)).map(|panel| specs.spec(panel)).collect();
                    let mut window = window.clone();
                    if let Some(native) = window.native.as_mut()
                        && !native::allowed(ctx, config, &shows)
                    {
                        native.scale = WindowHost::of(ctx).facts(ViewportId::ROOT).and_then(|main| main.scale).unwrap_or(native.scale);
                    }
                    native::dropped(ctx, &window, *rect)
                })
            }
            _ => None,
        };
        actions.push(action);
        for follow_up in steps.into_iter().chain(placed).chain(then) {
            if next.apply(follow_up.clone(), locked, permissions).is_ok() {
                actions.push(follow_up);
            }
        }
    }
    if actions.is_empty() {
        return Applied { actions, edit: None, installed: None };
    }
    let edit = EditEvent::set(Mixed::Same(Arc::clone(&before)), Arc::new(next), Arc::from(label.as_str()), None);
    let Some(edit) = checked_edit(&workspace.reborrow(), edit) else {
        return Applied { actions: Vec::new(), edit: None, installed: None };
    };
    // The check can answer with a workspace that never held the windows the area showed.
    let edit = edit.map(|snapshot| above_floor(snapshot, window_floor));
    let installed = if write_judged(workspace, body, &edit)
        && let Some(Mixed::Same(installed)) = workspace.reborrow().read(body)
    {
        before.acknowledge_native_changes(&installed, Some(dock.value()));
        Some(installed)
    } else {
        None
    };
    Applied { actions, edit: Some(edit), installed }
}

/// What the pattern gives one pass.
struct Input<'i, P> {
    id: Id,
    ctx: &'i Context,
    /// The workspace the area shows: the host's, or what a divider drag or a window's gesture proposed that the host has
    /// yet to take ([`Pending`]).
    current: &'i Arc<Workspace<P>>,
    /// Whether `current` is the host's workspace: one the area cannot show gives its place to an empty one.
    holds: bool,
    config: &'i DockConfig,
    panel_specs: &'i dyn SpecSource<P>,
    specs: &'i HashMap<P, PanelSpec>,
    unnamed: &'i PanelSpec,
    keys: &'i HashMap<PanelKey, P>,
    hide: HidePanels<'i>,
    model: ModelKey,
    maximized: Option<&'i P>,
    auto_collapse: bool,
    continue_move: Option<(&'i P, Vec2)>,
    focus: Option<&'i P>,
    raise: Option<&'i P>,
    brought: Option<&'i P>,
    current_panel: Option<&'i P>,
    sizes: DockSizes,
    rtl: bool,
    rail_footer: Option<&'i P>,
    edge_reveal_bounds: [Option<Rect>; 2],
    top_inset: f32,
    host_style: &'i HostStyle,
    judge: &'i Judge<'i, P>,
    /// Whether the area's root took a drop in this pass, which follows the pass's other actions.
    root_drop: bool,
}

/// What the binding's check makes of an edit ([`checked_edit`]), with the dock's window id floor in its snapshots; `None`
/// for one the check leaves out.
type Judge<'j, P> = dyn Fn(EditEvent<Arc<Workspace<P>>>) -> Option<EditEvent<Arc<Workspace<P>>>> + 'j;

/// `rect` at `size`, at its place: a resize of `kind` by the left side keeps the right one, and one by the top the bottom.
fn resized_at(rect: Rect, kind: PlacementKind, size: Vec2) -> Rect {
    let left = match kind {
        PlacementKind::Size(ResizeEdge::Left | ResizeEdge::TopLeft | ResizeEdge::BottomLeft) => rect.right() - size.x,
        _ => rect.left(),
    };
    let top = match kind {
        PlacementKind::Size(ResizeEdge::Top | ResizeEdge::TopLeft | ResizeEdge::TopRight) => rect.bottom() - size.y,
        _ => rect.top(),
    };
    Rect::from_min_size(Pos2::new(left, top), size)
}

/// `bounds` without its top `inset` points, never past its bottom.
fn inset_top(bounds: Rect, inset: f32) -> Rect {
    let top = (bounds.min.y + inset).min(bounds.max.y);
    Rect::from_min_max(egui::pos2(bounds.min.x, top), bounds.max)
}

/// Where the layout keeps its floating windows' rects, as the offset from there to the area's layer space. A dock that
/// keeps its windows in the app window (`DockConfig::native_windows` off) keeps them from its float area's top-left
/// corner, so one workspace shows alike in areas at different places (two previews of one app side by side); any other
/// keeps them in the viewport, as saved app layouts hold them, and the offset is zero. The area works in its layer
/// space: it shows the layout's rects moved by the offset, and moves the rects of the actions it measured back.
#[derive(Clone, Copy, Debug, PartialEq)]
struct FloatOrigin(Vec2);

impl FloatOrigin {
    /// The origin of a dock with `config` whose float area is `bounds`.
    fn of(config: &DockConfig, bounds: Rect) -> Self {
        FloatOrigin(if config.native_windows { Vec2::ZERO } else { bounds.min.to_vec2() })
    }

    /// `layout` with its floating windows where the area shows them.
    fn shown<'l, P: Clone>(self, layout: &'l Layout<P>) -> Cow<'l, Layout<P>> {
        let mut shown = Cow::Borrowed(layout);
        self.show(&mut shown);
        shown
    }

    /// Moves the floating windows of `layout` to where the area shows them.
    fn show<P: Clone>(self, layout: &mut Cow<'_, Layout<P>>) {
        if self.0 != Vec2::ZERO {
            layout.to_mut().translate_floating(self.0);
        }
    }

    /// Where the area shows a window whose rect the layout keeps as `rect`.
    fn shown_rect(self, rect: Rect) -> Rect {
        rect.translate(self.0)
    }

    /// The layer-space `rect` of a window as the layout keeps it.
    fn stored_rect(self, rect: Rect) -> Rect {
        rect.translate(-self.0)
    }

    /// The float space the area measured, with its area where the layout keeps rects.
    fn stored_space<P>(self, mut space: FloatSpace<P>) -> FloatSpace<P> {
        space.area = self.stored_rect(space.area);
        space
    }

    /// The action the area measured in its layer space, with its rects as the layout keeps them.
    fn stored<P>(self, action: Action<P>) -> Action<P> {
        if self.0 == Vec2::ZERO { action } else { action.translated(-self.0) }
    }
}

fn open_of<P: Clone + Send + Sync + 'static + PartialEq + Debug>(
    flyout: &mut Option<&mut Bind<'_, Option<P>>>,
    body: &mut BodyCx<'_>,
    memory: &AreaMemory<P>,
) -> Option<P> {
    match flyout.as_mut() {
        Some(bind) => match bind.reborrow().read(body) {
            Some(Mixed::Same(open)) => open,
            _ => None,
        },
        None => memory.open.clone(),
    }
}

/// Whether the docks lie over the canvas in this pass, from where they lay in the `last` one and where the config wants
/// them. A dock over the canvas shows apart from the tree, which holds the presses in a dock beside it: the docks move
/// once no press runs, so a click or a drag that is under way in one ends there. A held press asks for no repaint; the
/// pass that ends it does.
fn docks_over_in_pass(ctx: &Context, last: Option<bool>, wanted: bool) -> bool {
    if last.is_none_or(|last| last == wanted) || !crate::runtime::pointer::press_running(ctx) {
        return wanted;
    }
    // Only the pass that ends the press asks for another: the release of a held button, or no button held any more while
    // a capture outlives it. A pass of a held press needs none, since the release is an input of its own and runs a
    // pass. Through the framework, so a memoized host view runs again in the pass that finishes the switch.
    let state = crate::runtime::pointer::press_state(ctx);
    if state.release.is_some() || state.buttons.is_empty() {
        crate::runtime::frame::request_repaint(ctx);
    }
    !wanted
}

fn show_area<P: Clone + Eq + Hash + Debug + Send + Sync + 'static>(
    ui: &mut Ui,
    body: &mut BodyCx<'_>,
    input: &Input<'_, P>,
    drops: &Drops<'_, P>,
    rights: &HashMap<P, Permissions>,
    panels: &mut dyn DockPanels<P>,
    mut flyout: Option<&mut Bind<'_, Option<P>>>,
) -> Passed<P> {
    let Input {
        id,
        ctx,
        current,
        holds,
        config,
        panel_specs,
        specs,
        unnamed,
        keys,
        hide,
        model,
        maximized,
        auto_collapse,
        continue_move,
        focus,
        raise,
        brought,
        current_panel,
        sizes,
        rtl,
        rail_footer,
        edge_reveal_bounds,
        top_inset,
        host_style,
        judge,
        root_drop,
    } = *input;
    let shell = body.shell();
    let mut memory = body.memory::<AreaMemory<P>>().clone();
    let protected = |panel: &P| rights.get(panel).is_some_and(|rights| rights.is_protected());
    let bounds = inset_top(shell.as_ref().map_or(body.rect, ShellCx::float_bounds), top_inset);
    let origin = FloatOrigin::of(config, bounds);
    let prune = PruneKey::new(model, hide, shell.as_ref(), maximized.map(PanelKey::of), config.overlay_edge_reveals, origin.0);
    let view = derived(ctx, id.with("pruned"), &prune, || {
        let mut view = hide::shown(current.layout(), maximized, &prune, &protected).into_owned();
        origin.show(&mut view.layout);
        view
    });
    let layout: &Layout<P> = &view.layout;
    // In body-only mode revealed docks use the area's registry and claim no width.
    let overlay_shell = shell.as_ref().filter(|shell| shell.body_mode() != BodyMode::Only);
    let revealing = hide::reveal_edges(overlay_shell, config.overlay_edge_reveals);
    let open = open_of(&mut flyout, body, &memory);
    // A workspace the area cannot show still holds its columns.
    if holds {
        place_docked_flyouts(ctx, id, open.as_ref(), current.layout(), layout, revealing);
    }
    let windows = hide::Prune::floating(hide, shell.as_ref(), config.overlay_edge_reveals);
    let floats = |panel: &P| windows.shows(panel, &protected);
    let space = float_space(ctx, bounds, &sizes, config, specs, &floats);
    let last_focused = memory.focused.clone();
    let flyout_bind = flyout.as_mut().map(|bind| bind.reborrow());
    let scene = Scene {
        dock: id,
        viewport: ctx.viewport_id(),
        view: MemoKey::of(&prune),
        generation: current.generation(),
        sizes,
        config,
        layout,
        host_groups: &memory.host_groups,
        unpruned: current.layout(),
        workspace: current,
        floats: &floats,
        specs,
        unnamed,
        permissions: rights,
        keys,
        space: &space,
        bounds,
        origin,
        auto_collapse,
        flyout_check: flyout_bind.as_ref().map(BindMut::check_of),
        continue_move,
        focus,
        raise,
        brought,
        current_panel: current_panel.or(last_focused.as_ref()),
        maximized,
        rtl,
        floated: current.floated(),
        rail_footer,
        host_style,
        column_runs: memory.column_runs.clone(),
        locked: model.locked,
    };
    let host: RefCell<&mut dyn DockPanels<P>> = RefCell::new(panels);
    let mut pass = Pass {
        scene: &scene,
        drops,
        panels: &host,
        report: Report {
            actions: Vec::new(),
            resizes: Vec::new(),
            drags: 0,
            canceled: None,
            fitted: Vec::new(),
            events: Vec::new(),
            pressed: None,
            picked: None,
            flyout: Vec::new(),
            placed: Vec::new(),
            windows: Vec::new(),
            files: Vec::new(),
            window_events: Vec::new(),
            sources: Vec::new(),
            shown: Vec::new(),
            apart: Vec::new(),
            picks: Vec::new(),
            split: EditEvents::new(),
            dividers: None,
            columns_ran: Vec::new(),
            over: Vec::new(),
        },
        dock: id,
        apart_depth: crate::runtime::open_depth(ctx),
        revealing_dock: false,
        scroll_clip: None,
        flyout_collapsed: false,
    };

    let key = GeometryKey { view: scene.view, sizes, config };
    let docks = derived(ctx, id.with("geometry"), &key, || DockGeometry::of(&scene, layout));
    let body_only = shell.as_ref().is_some_and(|shell| shell.body_mode() == BodyMode::Only);
    let docks_over = docks_over_in_pass(ctx, memory.docks_over, config.docks_over_canvas);
    memory.docks_over = Some(docks_over);
    let over = body_only || docks_over;
    // Docks that lie over the canvas already (`FrameRules::docks_over`) claim no width when revealed.
    let claim: [Option<f32>; 2] = if let Some(shell) = overlay_shell.filter(|_| revealing.contains(&true) && !over) {
        let rest = shell.clone().with_edge_reveal(RevealEdge::Start, false).with_edge_reveal(RevealEdge::End, false);
        // Only the docks' widths are read, so the floating windows stay where the layout keeps them.
        let rest_prune = PruneKey::new(model, hide, Some(&rest), maximized.map(PanelKey::of), false, Vec2::ZERO);
        let rest_key = GeometryKey { view: MemoKey::of(&rest_prune), sizes, config };
        let resting = derived(ctx, id.with("dock claim geometry"), &rest_key, || {
            let base = hide::shown(current.layout(), maximized, &rest_prune, &protected);
            DockGeometry::of(&scene, &base.layout)
        });
        std::array::from_fn(|index| {
            let edge = [DockEdge::Start, DockEdge::End][index];
            revealing[index].then(|| resting.dock(edge).0.iter().map(|(width, _)| *width).sum())
        })
    } else {
        [None; 2]
    };
    let label = Label::from(body.words::<DockWords>().panels.as_str().to_owned());
    let mut frames = MemoKey::new();
    key.key(&mut frames);
    claim.key(&mut frames);
    let tree = TreeAt {
        room: body.rect,
        label,
        open: open.clone(),
        shell: shell.clone(),
        geometry: Arc::clone(&docks),
        claim,
        over,
        overlay_reveals: config.overlay_edge_reveals,
        reveal_bounds: edge_reveal_bounds,
        frames: frames.finish(),
    };
    let (split_label, split_frames) = (tree.label.clone(), tree.frames);
    pass.tree(ui, tree);
    // The host views shown apart from the tree, at the rects the tree reserved (its run's, or its replay's moved with
    // the record): each runs on its own, and what it reads of the pointer is no fact of the tree's record.
    for group in std::mem::take(&mut pass.report.apart) {
        pass.group_apart(ui, body, &group);
    }
    // The docks and groups that lie over the canvas show after it, so they paint over it and take the pointer there.
    for Over { path, rect, within } in std::mem::take(&mut pass.report.over) {
        let Some(node) = layout.root.as_ref().and_then(|root| node_at(root, &path)) else { continue };
        // Each holds its rect against the canvas beneath: a press on its empty body is its own.
        let Node::Dock { side, columns, .. } = node else {
            crate::runtime::pointer::hold_ground(ui, id.with(("over group", &path)), rect);
            pass.leaf(ui, body, node, rect);
            continue;
        };
        let edge = *side;
        let (natural, cards) = docks.dock(edge);
        let flow = Flow::new(body.rect, rtl);
        crate::runtime::pointer::hold_ground(ui, id.with(("over dock", edge)), rect);
        pass.dock(ui, body, &DockPlan { edge, columns, rect, within, flow, open: open.clone(), natural, cards });
    }
    // A group of those whose host view shows apart from the tree shows after its dock, over the canvas too.
    for group in std::mem::take(&mut pass.report.apart) {
        pass.group_apart(ui, body, &group);
    }
    if over {
        pass.over_dividers(ui, body.rect, split_label, split_frames);
    }
    let split = std::mem::take(&mut pass.report.split);
    // The binding's check judges each edit before the next one of the pass builds on it, so a value it refused or
    // replaced reaches no later edit, and `geometry` tells what the check left.
    let split = split.map(|edited| {
        let mut layout = current.layout().clone();
        view.write_back(&edited, &mut layout);
        let resized = match (current.layout().root.as_ref(), layout.root.as_ref()) {
            (Some(from), Some(to)) => split_changes(from, to).into_iter().map(|(path, size)| Action::resize_split(path, size)).collect(),
            _ => Vec::new(),
        };
        let mut next = Workspace::clone(current);
        // A divider drag only resizes splits, which no permission refuses. A lock that holds the sizes moves no divider.
        let _ = next.apply_all(resized, false, |_| Permissions::ALL);
        Arc::new(next)
    });
    let (drag, told, over) = (&mut memory.split, &memory.split_told, pass.report.dividers == Some(true));
    let mut edit: EditEvents<Arc<Workspace<P>>> =
        split.into_iter().flat_map(|event| split_events(ctx, (drag, over), told, event, current)).filter_map(judge).collect();
    let mut geometry = split_resizes(current, &edit, &mut memory.split_told);
    // Only a float in this pass's in-app view can deliver the end of its gesture.
    let shown_width = |column: &Column<P>| sizes.expanded_width(column, &|panel: &P| spec_in(specs, unnamed, panel).clone());
    let started = memory.moving.clone();
    if started.as_ref().is_some_and(|moving| !prune.floating || !layout.floating.iter().any(|window| window.id == moving.window)) {
        memory.moving = None;
    }
    let moved = if prune.floating { pass.windows(ui, body, &open, &mut memory.moving) } else { None };
    let host_groups = pass.report.shown.iter().filter(|group| group.id.is_none()).map(|group| group.anchor).collect();
    if let Some(removed) = started.filter(|_| memory.moving.is_none()) {
        // A window the host hid or moved to an OS window goes back to where its gesture began. A closed one is gone.
        let (cancel, restores) = removed_window(edit.landed().unwrap_or(current), &removed, &shown_width);
        geometry.extend(restores);
        edit.extend(judge(cancel));
    }
    pass.fit_icon_drag(ui, body);
    let mut report = pass.report;
    // A measuring run reports no groups.
    if !crate::runtime::measure::active(ctx) && memory.host_groups != host_groups {
        memory.host_groups = host_groups;
        crate::runtime::frame::request_repaint(ctx);
    }
    for first in std::mem::take(&mut report.columns_ran) {
        let runs = memory.column_runs.entry(first).or_insert(0);
        *runs = runs.wrapping_add(1);
    }
    let label: Arc<str> = Arc::from(body.words::<DockWords>().move_window.as_str());
    let moved = moved.map(|mut moved| {
        moved.change.rect = origin.stored_rect(moved.change.rect);
        moved
    });
    let followed = root_drop || !report.actions.is_empty();
    let (ended, resized) = split_followed(&mut memory, followed, edit.landed().unwrap_or(current), judge);
    edit.extend(ended);
    geometry.extend(resized);
    let (changes, untouched) = window_change(&mut memory, moved, followed, edit.landed().unwrap_or(current));
    edit.extend(untouched.map(|id| EditEvent::cancel(id, CancelReason::Unchanged, None)));
    for moved in changes.into_iter().flatten() {
        let base = Arc::clone(edit.landed().unwrap_or(current));
        // A cancel takes back the size an earlier pass of the gesture set.
        let sized = moved.size.clone().or_else(|| memory.moving.as_ref().and_then(|held| held.sized_in(&base)));
        let told = memory.moving.as_ref().and_then(|held| held.told_of(&moved.panel));
        // A resize can change the rect even when the lock forbids moving the window.
        let policy = |panel: &P| {
            if model.locked && moved.change.resizes { panel_specs.permissions(panel) } else { rights.get(panel).copied().unwrap_or(Permissions::ALL) }
        };
        let events = window_edit(ctx, &base, (&policy, model.locked), &mut memory.moving, &moved, Arc::clone(&label));
        let events: EditEvents<Arc<Workspace<P>>> = events.into_iter().filter_map(judge).collect();
        if let Some(landed) = events.landed() {
            let place = Action::move_floating_with_edge(moved.panel.clone(), moved.change.rect, moved.edge);
            let resized: Vec<Action<P>> = std::iter::once(place).chain(sized).collect();
            geometry.extend(size_changes((&base, told.as_ref()), landed, &resized, &shown_width));
        }
        if let Some(held) = &mut memory.moving {
            held.tell(&events);
            held.last = Some(moved);
        }
        edit.extend(events);
    }
    // The fitted rects as the layout keeps them, as the actions name them and the host compares them.
    let mut fitted: Vec<Fit<P>> =
        std::mem::take(&mut report.fitted).into_iter().map(|fit| Fit { rect: origin.stored_rect(fit.rect), ..fit }).collect();
    // The drag keeps what it did in the arrangement another one replaced.
    let pass_nr = ctx.cumulative_pass_nr();
    let mut resizes = std::mem::take(&mut report.resizes);
    let mut drag_ended = memory.ended_drag.take().is_some_and(|last| pass_nr <= last + 1);
    if let Some(ended) = memory.resizing.take_if(|held| held.replaced(ctx, current)) {
        geometry.extend(ended.taken_back(current, &shown_width));
        edit.push(EditEvent::cancel(ended.id, CancelReason::HostChanged, None));
        drag_ended = true;
    }
    // The divider follows its press until the release, which also saves heights: none of it reaches the host's change.
    if drag_ended {
        resizes.clear();
        memory.ended_drag = (report.drags > 0).then_some(pass_nr);
    }
    if memory.resizing.is_some() || !resizes.is_empty() {
        // A window sized by its content grows with a drag in it, so its fit joins the drag's gesture. The fits of other
        // windows wait for the drag's end: an edit beside a gesture would end it.
        let (fits, others): (Vec<Fit<P>>, Vec<Fit<P>>) =
            fitted.into_iter().partition(|fit| Resizing::sizes_window(memory.resizing.as_ref(), &resizes, current, fit.window));
        let end = report.drag_end(memory.resizing.is_some(), followed);
        let fits = fits.into_iter().map(|fit| Action::move_floating_with_edge(fit.panel, fit.rect, fit.edge));
        let label = Arc::from(body.words::<DockWords>().resize.as_str());
        let base = Arc::clone(edit.landed().unwrap_or(current));
        let told = memory.resizing.as_ref().map(|held| Arc::clone(&held.reached));
        let (events, resized) = resize_edit(
            ctx,
            Arc::clone(&base),
            (rights, model.locked),
            &mut memory.resizing,
            fits.chain(resizes.iter().cloned()).collect(),
            end,
            label,
        );
        let events: EditEvents<Arc<Workspace<P>>> = events.into_iter().filter_map(judge).collect();
        if let Some(landed) = events.landed() {
            geometry.extend(size_changes((&base, told.as_deref()), landed, &resized, &shown_width));
        }
        edit.extend(events);
        fitted = if memory.resizing.is_none() { others } else { Vec::new() };
    }
    // They wait for the end of a window's resize and of a split's drag as well.
    fitted.retain(|_| !memory.gesture_open(report.dividers));

    // The panel the area itself proposes for the open flyout, which the host's check has yet to judge.
    let mut proposed: Option<Option<P>> = None;
    let last = memory.in_flyout.take();
    if last == open && last.as_ref().is_some_and(|panel| !current.layout().opens_in_flyout(panel)) {
        proposed = Some(None);
    }

    // The collapsed column shows the panel named by its flyout binding. Activating a tab in
    // the underlying layout alone leaves the flyout displaying the previously opened panel.
    if proposed.is_none()
        && report.flyout.is_empty()
        && let (Some(open_panel), Some(picked)) = (&open, &report.picked)
        && open_panel != picked
        && current.layout().place(open_panel).and_then(|at| current.layout().group(&at)).is_some_and(|group| group.panels.contains(picked))
    {
        proposed = Some(Some(picked.clone()));
    }
    // A change the host's check refuses is not written, so no event tells of it; a value it fixes is written and told as
    // fixed.
    let proposed = proposed.and_then(|value| match flyout.as_mut().map(|bind| bind.reborrow().validity(&value)) {
        Some(Validity::Refuse(_)) => None,
        Some(Validity::Fix(fixed)) => Some(fixed),
        _ => Some(value),
    });
    if let Some(value) = proposed {
        let label = Arc::from(body.words::<DockWords>().panels.as_str());
        // First: a flyout opened in this pass stays open.
        report.flyout.insert(0, EditEvent::set(Mixed::Same(open.clone()), value, label, None));
    }
    let mut shown = open;
    for event in report.flyout.drain(..) {
        match flyout.as_mut() {
            // Every change here has passed the check. The value it gave in place of another is no new proposal, and the
            // check may refuse it.
            Some(bind) => {
                bind.reborrowed().check(|_| Validity::Ok).reborrow().write(body, &event);
            }
            None => {
                if let Some(value) = event.value() {
                    memory.open.clone_from(value);
                }
            }
        }
        if let Some(value) = event.value().filter(|value| **value != shown) {
            report.events.push(DockEvent::FlyoutChanged { panel: value.clone() });
            shown = value.clone();
        }
    }
    memory.in_flyout = shown.filter(|panel| current.layout().opens_in_flyout(panel));
    // The group holding key focus, by the panel it shows, or the one it picked in this pass: a replayed group reports
    // focus as a run does.
    let focused = report
        .shown
        .iter()
        .filter_map(|group| {
            let id = group.id.filter(|id| focus_within(ctx, *id))?;
            Some(report.picks.iter().find(|(picked, _)| *picked == id).map_or(&group.panel, |(_, panel)| panel).clone())
        })
        .last();
    // Key focus that leaves every group (a dialog, the menu bar) leaves the last group current.
    if focused.is_some() {
        memory.focused = focused.clone();
    }
    *body.memory::<AreaMemory<P>>() = memory;
    Passed {
        geometry,
        actions: fitted
            .iter()
            .map(|fit| Action::move_floating_with_edge(fit.panel.clone(), fit.rect, fit.edge).into())
            .chain(report.actions.into_iter().map(|proposed| Proposed {
                action: origin.stored(proposed.action),
                then: proposed.then.into_iter().map(|action| origin.stored(action)).collect(),
                dropped: proposed.dropped,
                resized: proposed.resized,
            }))
            .collect(),
        fitted,
        events: report.events,
        focused,
        pressed: report.pressed,
        picked: report.picked,
        edit,
        // Hosts turn commands into actions with it, so it names rects as the layout keeps them.
        space: Some(origin.stored_space(space)),
        columns: report.placed.into_iter().map(|placed| (placed.panel, placed.rect)).collect(),
        windows: report.windows,
        files: report.files,
        window_events: report.window_events,
        sources: report.sources,
    }
}

/// Registers the outer-edge bands, the bands between a canvas and the row under it, and the new-dock bands as the
/// dock's drop spots for the next pass, from the leaves the split area placed in this run (each as its tree path and
/// rect). A new-dock band runs along a start or end edge that holds no dock.
fn register_bands<P: Clone + Eq + Hash + Send + Sync + Debug + 'static>(
    scene: &Scene<'_, P>,
    ctx: &Context,
    area: Rect,
    leaves: &[(Vec<bool>, Rect)],
    over: &[Rect],
) {
    if scene.layout.root.is_none() {
        return;
    }
    let canvas = |panel: &P| scene.spec(panel).canvas;
    let bands = frame::edge_bands(scene.layout, leaves, &canvas, scene.config, &scene.sizes, scene.rtl);
    // The bands leave out the docks over the canvas.
    let bands: Vec<_> = over.iter().fold(bands, |bands, dock| bands.into_iter().flat_map(|band| band.beside(*dock)).collect());
    frame::register_edge_bands::<P>(ctx, scene.dock, &bands, scene.sizes.strip_reach);
    let accepts = |panel: &P| scene.permissions(panel).accepts_splits;
    for row in frame::row_bands(scene.layout, leaves, &canvas, &accepts, scene.config, &scene.sizes) {
        frame::register_row_band(ctx, scene.dock, &row);
    }
    if scene.config.new_dock_zones {
        let flow = Flow::new(area, scene.rtl);
        let band = scene.sizes.new_dock_band;
        let start = Rect::from_min_size(area.min, Vec2::new(band, area.height()));
        let end = Rect::from_min_max(Pos2::new(area.right() - band, area.top()), area.max);
        let edge_line = |x: f32| Rect::from_x_y_ranges(x..=x, area.y_range());
        let lines = [edge_line(area.left()), edge_line(area.right())];
        for ((side, edge, rect), line) in [(DockSide::Start, DockEdge::Start, start), (DockSide::End, DockEdge::End, end)].into_iter().zip(lines) {
            if scene.layout.dock_path(edge).is_none() {
                let (rect, line) = (flow.to_physical(rect), flow.to_physical(line));
                DockTargets::<P>::register_band(ctx, scene.dock, DockSpot::NewDock(side), rect, line, scene.sizes.strip_reach);
            }
        }
    }
}

/// Where floats land in an area whose float bounds are `bounds`: each panel at its spec's float size, else the
/// default float size of `sizes`, under the chrome of the windows the dock opens floats in, which the panels a window
/// shows decide: those `floats` tells.
fn float_space<P: Clone + PartialEq>(
    ctx: &Context,
    bounds: Rect,
    sizes: &DockSizes,
    config: &DockConfig,
    specs: &HashMap<P, PanelSpec>,
    floats: &dyn Fn(&P) -> bool,
) -> FloatSpace<P> {
    let os_windows = native::opens_os_windows(ctx, config);
    let mut space = FloatSpace::new(bounds, sizes)
        .in_os_windows(sizes, os_windows)
        .with_window_chromes(sizes, config, os_windows, specs)
        .with_hidden_panels(specs.keys().filter(|panel| !floats(panel)).cloned())
        .with_side_edge_zones(config.side_edge_zones);
    for (panel, spec) in specs {
        if let Some(size) = spec.float_size {
            space = space.with_panel_size(panel.clone(), size);
        }
    }
    space
}

/// The rows of the menu of `panel`'s group, and whether the host gave any (only then does the group show a menu
/// button; a context request opens the menu either way): with `DockConfig::tab_group_item` the Tab Group submenu of the
/// group's tabs and a separator, then the host's rows, then the panel commands the config shows and the host's
/// `show_dock_menu_command` keeps for `panel`, with the Move Panel To submenu of the groups the panel can move to.
fn panel_menu_rows<P: Clone + Eq + Hash>(
    scene: &Scene<'_, P>,
    panels: &mut dyn DockPanels<P>,
    words: &MenuWords,
    panel: &P,
) -> (Vec<PanelRow>, bool) {
    let mut group = dock_menu_rows(scene, &*panels, words, panel);
    let config = scene.config;
    let host = panels.panel_rows(panel);
    let hosted = !host.is_empty();
    // With the Tab Group item on, the menu starts with Tab Group > and a separator in either order (photocraft#19814).
    let mut rows = Vec::new();
    if config.tab_group_item {
        let (tabs, active) = group_tabs(scene.layout, panel);
        let tabs = tabs
            .iter()
            .enumerate()
            .map(|(at, tab)| PanelRow::Item(Entry::new(GroupItem::ShowTab(at), scene.spec(tab).label.clone()).checked(at == active)));
        rows.push(PanelRow::keyed("tabGroup", PanelRow::Submenu(Label::from(words.panel_tab_group.as_str().to_owned()), tabs.collect())));
        rows.push(PanelRow::Separator);
    }
    if config.menu_order == crate::docking::DockMenuOrder::DockFirst {
        // Closing first, then floating and moving, then the rest, as the order they were pushed in. A host row keyed
        // as a closing row (a panel that closes its own document in place of itself) takes the closing rows' place.
        let rank = |row: &PanelRow| match row {
            PanelRow::Keyed(part, _) if &**part == dock_row_part(DockCommands::ClosePanel) => 0,
            PanelRow::Keyed(part, _) if &**part == dock_row_part(DockCommands::CloseOthers) => 1,
            _ => 2,
        };
        let (closing, rest): (Vec<_>, Vec<_>) = host.into_iter().partition(|row| rank(row) < 2);
        group.extend(closing);
        group.sort_by_key(rank);
        if !rest.is_empty() {
            group.push(PanelRow::Separator);
        }
        group.extend(rest);
        rows.extend(group);
        return (rows, hosted);
    }
    rows.extend(host);
    if hosted {
        rows.push(PanelRow::Separator);
    }
    rows.extend(group);
    (rows, hosted)
}

/// The dock's own rows of the menu of `panel`'s group, in the order the dock lists them: each one the config shows and
/// the host's `show_dock_menu_command` keeps for `panel`. Close and Close Tab Group show only with
/// `DockConfig::close_menu_items` on: with it on, a host that hides every row but those two gets a menu of its own rows
/// and those two.
fn dock_menu_rows<P: Clone + Eq + Hash>(scene: &Scene<'_, P>, panels: &dyn DockPanels<P>, words: &MenuWords, panel: &P) -> Vec<PanelRow> {
    let config = scene.config;
    let shows = |command: DockCommands| panels.show_dock_menu_command(panel, command);
    // Each dock row is keyed `<menu key>.<part>` under the group's panel-menu key.
    let command = |command: DockCommands| PanelRow::keyed(dock_row_part(command), PanelRow::Command(CommandRef::from(command)));
    let floating = matches!(scene.layout.place(panel), Some(PanelPlace::Floating { .. }));
    let mut group = Vec::new();
    if shows(DockCommands::FloatPanel) {
        group.push(command(DockCommands::FloatPanel));
    }
    if floating && shows(DockCommands::DockPanel) {
        group.push(command(DockCommands::DockPanel));
    }
    if shows(DockCommands::MovePanelTo) {
        let targets = scene.layout.move_targets(panel, |other| scene.permissions(other));
        if scene.permissions(panel).movable && !targets.is_empty() {
            let rows =
                targets.iter().enumerate().map(|(at, target)| PanelRow::Item(Entry::new(GroupItem::MoveTo(at), scene.spec(target).label.clone())));
            let name = Label::from(words.panel_move_to.as_str().to_owned());
            // An item row outside the command scope, so the host's hold greys it here.
            let runs = panels.dock_command_enabled(panel, DockCommands::MovePanelTo);
            group.push(PanelRow::keyed("moveTo", PanelRow::SubmenuEnabled(name, runs, rows.collect())));
        }
    }
    if config.close_menu_items {
        if shows(DockCommands::ClosePanel) {
            group.push(command(DockCommands::ClosePanel));
        }
        if shows(DockCommands::CloseGroup) {
            group.push(command(DockCommands::CloseGroup));
        }
    }
    // A floating window minimizes as a docked group does; only a docked group steps along its column.
    if config.group_order_items {
        let order: &[DockCommands] = match scene.layout.place(panel) {
            Some(PanelPlace::Dock { .. }) => &[DockCommands::ToggleMinimized, DockCommands::StepGroupUp, DockCommands::StepGroupDown],
            Some(PanelPlace::Floating { .. }) => &[DockCommands::ToggleMinimized],
            _ => &[],
        };
        group.extend(order.iter().copied().filter(|&row| shows(row)).map(command));
    }
    if shows(DockCommands::FloatGroup) {
        group.push(command(DockCommands::FloatGroup));
    }
    if config.close_others_item && shows(DockCommands::CloseOthers) {
        group.push(command(DockCommands::CloseOthers));
    }
    if config.maximize_item && shows(DockCommands::ToggleMaximize) {
        // The row names what it does now: Restore Frame on the maximized panel's menu. A floating frame never maximizes.
        let word = if scene.maximized == Some(panel) { &words.panel_restore_frame } else { &words.panel_maximize_frame };
        let runs = !floating && panels.dock_command_enabled(panel, DockCommands::ToggleMaximize);
        let row = Entry::new(GroupItem::Maximize, Label::from(word.as_str().to_owned())).enabled(runs);
        group.push(PanelRow::keyed(dock_row_part(DockCommands::ToggleMaximize), PanelRow::Item(row)));
    }
    if offers_hide_tabs(scene, panels, panel) {
        group.push(command(DockCommands::HideTabs));
    }
    group
}

/// Whether a menu of the group that shows `panel` has the Hide Tabs row: with `DockConfig::hide_tabs_item`, in a group
/// whose strip hides ([`Scene::tabs_hidden`]), unless the host leaves the row out.
fn offers_hide_tabs<P: Clone + Eq + Hash>(scene: &Scene<'_, P>, panels: &dyn DockPanels<P>, panel: &P) -> bool {
    scene.config.hide_tabs_item && scene.tabs_hidden(panel).is_some() && panels.show_dock_menu_command(panel, DockCommands::HideTabs)
}

/// The state of each panel command in the scope of the group that shows `panel`: as the panel's permissions and place
/// allow ([`dock_states`]), and disabled where the host's `dock_command_enabled` holds the command or, for Hide Tabs,
/// where the group shows no strip ([`Scene::tabs_hidden`]).
fn menu_states<P: Clone + Eq + Hash>(scene: &Scene<'_, P>, panels: &dyn DockPanels<P>, panel: &P) -> Vec<(DockCommands, CommandState)> {
    let permissions = |panel: &P| scene.permissions(panel);
    let states = dock_states(&DockScene::new(scene.layout, scene.space, false, &permissions).floated(scene.floated).unpruned(scene.unpruned), panel);
    let held = |(command, state): (DockCommands, CommandState)| {
        let stripless = command == DockCommands::HideTabs && scene.tabs_hidden(panel).is_none();
        let state = if !stripless && panels.dock_command_enabled(panel, command) { state } else { state.enabled(false) };
        (command, state)
    };
    states.into_iter().map(held).collect()
}

/// The Auto-Collapse Iconic Panels row of a tab menu: the dock's own item row, checked from the dock's Auto-Collapse
/// setting, which its pick reports back as the host's toggle event. The host's hold greys it (`runs` is `false`).
fn auto_collapse_row(words: &MenuWords, on: bool, runs: bool) -> PanelRow {
    let name = Label::from(words.panel_auto_collapse.as_str().to_owned());
    PanelRow::Item(Entry::new(GroupItem::AutoCollapse, name).checked(on).enabled(runs))
}

/// Whether `panel` is in a tab group of a row under the canvas: on the way to it from the root, a split of rows has the
/// canvas in its first child and `panel` in its second.
fn under_canvas<P: Clone + Eq + Hash>(scene: &Scene<'_, P>, panel: &P) -> bool {
    let Some(PanelPlace::Node(path)) = scene.layout.place(panel) else { return false };
    let Some(mut node) = scene.layout.root.as_ref() else { return false };
    let mut under = false;
    for &second_child in &path {
        let Node::Split { axis, first, second, .. } = node else { return false };
        under |= second_child && *axis == Axis::Y && tree_panels(first).into_iter().any(|other| scene.spec(other).canvas);
        node = if second_child { second } else { first };
    }
    under && matches!(node, Node::Tabs { .. })
}

/// Whether `panel` is in a column, docked or a floating window's: its tab menu has the Collapse to Icons row.
fn in_column<P: Clone + Eq + Hash>(scene: &Scene<'_, P>, panel: &P) -> bool {
    matches!(scene.layout.place(panel), Some(PanelPlace::Dock { .. } | PanelPlace::Floating { .. }))
}

/// Whether a right click on the tab of `panel`, its group's shown panel, opens the tab menu: in a column, docked or a
/// floating window's, and in a row under the canvas.
fn has_tab_menu<P: Clone + Eq + Hash>(scene: &Scene<'_, P>, panel: &P) -> bool {
    in_column(scene, panel) || under_canvas(scene, panel)
}

/// The rows of the tab menu of a column group's shown panel, with `DockConfig::tab_context_menu`: the Close rows the
/// config shows first (each only where the host's `show_dock_menu_command` shows it, as in the group menu), then the
/// Minimize row it shows, a separator, the column's Collapse to Icons row and the Auto-Collapse Iconic Panels row, and
/// the host's `tab_rows` rows after them. A group in a row under the canvas is in no column, so its menu has no Collapse
/// to Icons row. The command rows reach the group's
/// command scope, whose published states enable and check the Close and Collapse rows.
fn panel_tab_menu_rows<P: Clone + Eq + Hash>(scene: &Scene<'_, P>, panels: &mut dyn DockPanels<P>, words: &MenuWords, panel: &P) -> Vec<PanelRow> {
    let config = scene.config;
    let command = |command: DockCommands| PanelRow::Command(CommandRef::from(command));
    let mut rows = Vec::new();
    if config.close_menu_items {
        if panels.show_dock_menu_command(panel, DockCommands::ClosePanel) {
            rows.push(command(DockCommands::ClosePanel));
        }
        if panels.show_dock_menu_command(panel, DockCommands::CloseGroup) {
            rows.push(command(DockCommands::CloseGroup));
        }
    }
    if config.group_order_items {
        rows.push(command(DockCommands::ToggleMinimized));
    }
    if offers_hide_tabs(scene, panels, panel) {
        rows.push(command(DockCommands::HideTabs));
    }
    if !rows.is_empty() {
        rows.push(PanelRow::Separator);
    }
    if in_column(scene, panel) {
        rows.push(command(DockCommands::CollapseToIcons));
    }
    let runs = panels.dock_command_enabled(panel, DockCommands::AutoCollapse);
    rows.push(auto_collapse_row(words, scene.auto_collapse, runs));
    rows.extend(panels.tab_rows(panel));
    rows
}

/// The rows of the tab menu of `panel`, whose tab is behind its group's shown one: those of [`panel_tab_menu_rows`]
/// without the Minimize and Hide Tabs rows, and in a `flyout`, whose column is collapsed already, without Collapse to
/// Icons. The
/// group's command scope is the shown panel's, so the dock's rows are item rows, which [`Pass::pick`] runs on `panel`.
fn behind_tab_menu_rows<P: Clone + Eq + Hash>(
    scene: &Scene<'_, P>,
    panels: &mut dyn DockPanels<P>,
    words: &MenuWords,
    panel: &P,
    flyout: bool,
) -> Vec<PanelRow> {
    let mut rows = icon_menu_rows(scene, panels, words, panel);
    if !rows.is_empty() {
        rows.push(PanelRow::Separator);
    }
    if !flyout && in_column(scene, panel) {
        let collapse = DockCommands::CollapseToIcons;
        let state = menu_states(scene, panels, panel).into_iter().find(|(command, _)| *command == collapse).map(|(_, state)| state);
        let name = Label::from(words.panel_collapse_to_icons.as_str().to_owned());
        let enabled = state.is_some_and(|state| state.is_enabled());
        rows.push(PanelRow::Item(Entry::new(GroupItem::CollapseToIcons, name).enabled(enabled)));
    }
    let runs = panels.dock_command_enabled(panel, DockCommands::AutoCollapse);
    rows.push(auto_collapse_row(words, scene.auto_collapse, runs));
    rows.extend(panels.tab_rows(panel));
    rows
}

/// The dock's rows at the top of the menu of `panel`'s icon in a collapsed column: Close and Close Tab Group when the
/// config shows them, each where the host's `show_dock_menu_command` shows it. Close is enabled when the panel may
/// close; Close Tab Group is enabled when every panel of the group may close, the panels the host hides included, as
/// the workspace closes the whole group. The host's `dock_command_enabled` greys either. The icon menu is outside the
/// group's command scope, so they are item rows that [`Pass::pick`] runs as the commands.
fn icon_menu_rows<P: Clone + Eq + Hash>(scene: &Scene<'_, P>, panels: &dyn DockPanels<P>, words: &MenuWords, panel: &P) -> Vec<PanelRow> {
    let mut rows = Vec::new();
    if !scene.config.close_menu_items {
        return rows;
    }
    let row = |item: GroupItem, label: &str, enabled: bool| PanelRow::Item(Entry::new(item, Label::from(label.to_owned())).enabled(enabled));
    let runs = |command: DockCommands| panels.dock_command_enabled(panel, command);
    let group_closes = scene
        .unpruned
        .closed_by(&Action::close_group(panel.clone()))
        .is_ok_and(|members| !members.is_empty() && members.iter().all(|member| scene.permissions(member).closable));
    if panels.show_dock_menu_command(panel, DockCommands::ClosePanel) {
        rows.push(row(GroupItem::ClosePanel, words.panel_close.as_str(), scene.permissions(panel).closable && runs(DockCommands::ClosePanel)));
    }
    if panels.show_dock_menu_command(panel, DockCommands::CloseGroup) {
        rows.push(row(GroupItem::CloseGroup, words.panel_close_group.as_str(), group_closes && runs(DockCommands::CloseGroup)));
    }
    rows
}

/// The key part of the dock's panel-menu row of `command`, under the group's menu key: Float is `undock` and Maximize
/// Frame `maximize`, the names hosts' scripts already use for those rows.
fn dock_row_part(command: DockCommands) -> &'static str {
    match command {
        DockCommands::FloatPanel => "undock",
        DockCommands::FloatGroup => "floatGroup",
        DockCommands::DockPanel => "dock",
        DockCommands::MovePanelTo => "movePanelTo",
        DockCommands::MoveGroupTo => "moveGroupTo",
        DockCommands::ClosePanel => "close",
        DockCommands::CloseOthers => "closeOthers",
        DockCommands::CloseGroup => "closeGroup",
        DockCommands::StepGroupUp => "groupUp",
        DockCommands::StepGroupDown => "groupDown",
        DockCommands::ToggleMinimized => "minimize",
        DockCommands::HideTabs => "hideTabs",
        DockCommands::CollapseToIcons => "collapseToIcons",
        DockCommands::ToggleMaximize => "maximize",
        DockCommands::AutoCollapse => "autoCollapse",
        _ => "command",
    }
}

/// The tabs of `panel`'s group in tab order and the index of the active one: a tab group's, a floating or dock
/// column group's, else `panel` alone, as an accordion section is.
fn group_tabs<P: Clone + Eq + Hash>(layout: &Layout<P>, panel: &P) -> (Vec<P>, usize) {
    let place = layout.place(panel);
    let group = place.as_ref().and_then(|place| layout.group(place)).map(|group| (group.panels.clone(), group.active));
    let node = || match place.as_ref().and_then(|place| layout.node_of(place)) {
        Some(Node::Tabs { panels, active, .. }) => Some((panels.clone(), *active)),
        _ => None,
    };
    group.or_else(node).unwrap_or_else(|| (vec![panel.clone()], 0))
}

/// Whether `spec` is a document's: its group shows its body edge to edge. Every other docked body fills its group's
/// body, inset from its edges by the panel padding: the group is the body's panel and its tab the body's title, so a
/// docked body pads and frames nothing itself.
fn document(spec: &PanelSpec) -> bool {
    matches!(spec.window_kind, WindowKind::Document)
}

impl<P: Clone + Eq + Hash + Debug + Send + Sync + 'static> Pass<'_, P> {
    /// One group of the docked tree or of a floating window: a tab group, or the sections of an accordion.
    fn leaf(&mut self, ui: &mut Ui, body: &mut BodyCx<'_>, node: &Node<P>, rect: Rect) {
        let scene = self.scene;
        match node {
            Node::Tabs { panels: members, active, minimized, tabs_hidden, .. } => {
                let look = Look {
                    id: None,
                    minimized: *minimized,
                    tabs_hidden: *tabs_hidden,
                    section: None,
                    in_window: false,
                    flyout: None,
                    named: false,
                    bare: false,
                };
                self.group(ui, body, members, *active, look, GroupAt::Show(rect));
            }
            Node::Stack { entries, .. } => {
                let sections: Vec<StackSection> = entries
                    .iter()
                    .map(|entry| {
                        let limits = scene.spec(&entry.panel).limits;
                        StackSection::new(entry.open).height(entry.height).limits(limits.min.y, limits.max.map_or(f32::INFINITY, |max| max.y))
                    })
                    .collect();
                let heights = scene.sizes.section_heights(&sections, rect.height());
                let shown = StackSections::new(sections).hold_sizes(scene.holds_sizes()).show_at(ui, rect, |ui, inner| {
                    let mut top = rect.top();
                    for (entry, height) in entries.iter().zip(&heights) {
                        let section = Rect::from_min_size(Pos2::new(rect.left(), top), Vec2::new(rect.width(), *height));
                        top += height;
                        let look = Look {
                            id: None,
                            minimized: !entry.open,
                            tabs_hidden: false,
                            section: Some(entry.open),
                            in_window: false,
                            flyout: None,
                            named: false,
                            bare: false,
                        };
                        self.group(ui, inner, std::slice::from_ref(&entry.panel), 0, look, GroupAt::Show(section));
                    }
                });
                self.report.drags += usize::from(shown.output.dragging);
                self.report.canceled = self.report.canceled.or(shown.output.canceled);
                for (at, height) in shown.output.resized {
                    if let Some(entry) = entries.get(at) {
                        self.report.resizes.push(Action::resize_stack(entry.panel.clone(), Some(height)));
                    }
                }
            }
            _ => {}
        }
    }

    /// Runs a panel command on `panel`: the event of a command the host carries out, else its actions. `source` is
    /// the size of the group the command runs from, which a float of it takes.
    fn run(&mut self, panel: &P, command: DockCommands, source: Option<Vec2>) {
        self.run_in(panel, command, source, self.scene.space);
    }

    /// [`Self::run`] with floats going in `space`.
    fn run_in(&mut self, panel: &P, command: DockCommands, source: Option<Vec2>, space: &FloatSpace<P>) {
        let scene = self.scene;
        if command == DockCommands::HideTabs {
            let host_drawn =
                scene.layout.place(panel).and_then(|place| scene.layout.group(&place)).and_then(|group| group.panels.first()).is_some_and(|anchor| {
                    let key = PanelKey::of(anchor);
                    self.report
                        .shown
                        .iter()
                        .rev()
                        .find(|group| group.anchor == key)
                        .map_or_else(|| scene.host_groups.contains(&key), |group| group.id.is_none())
                });
            if host_drawn || scene.tabs_hidden(panel).is_none() {
                return;
            }
        }
        let permissions = |panel: &P| scene.permissions(panel);
        // The area's permissions are narrowed for a locked workspace already.
        let mut commands = DockScene::new(scene.layout, space, false, &permissions).floated(scene.floated).unpruned(scene.unpruned);
        if let Some(size) = source {
            commands = commands.source(size);
        }
        let report = &mut self.report;
        if let Some(event) = command.event(panel) {
            report.events.push(event);
        } else if command.moves(panel).is_some() {
            report.events.push(DockEvent::PanelCommand { panel: panel.clone(), command });
        } else if let Ok(planned) = actions(&commands, command, panel) {
            report.actions.extend(planned.into_iter().map(Proposed::from));
        }
    }

    /// Whether the host holds `command` on `panel` now. A command queued before the host's answer changed (a shortcut
    /// between two passes) was enabled by the last pass's states, so it is asked again before it runs.
    fn held(&self, panel: &P, command: DockCommands) -> bool {
        !self.panels.borrow().dock_command_enabled(panel, command)
    }

    /// Runs the `commands` of the floating window whose active panel is `active`, `size` the size below its title row. A
    /// toolbar a Float command takes out of the window opens at its steps ([`Self::stepped_out`]).
    fn run_window(&mut self, ui: &mut Ui, body: &mut BodyCx<'_>, active: &P, commands: Vec<DockCommands>, size: Vec2) {
        for command in commands {
            if self.held(active, command) {
                continue;
            }
            let unit = match command {
                DockCommands::FloatPanel => Some(DragUnit::Panel(active.clone())),
                DockCommands::FloatGroup => Some(DragUnit::Group(active.clone())),
                _ => None,
            };
            // The measure takes ids of a `Ui` of its own: what shows after the window keeps its ids. The command runs
            // without the actions that keep a flyout's panel open.
            let stepped = unit.and_then(|unit| ui.scope_builder(UiBuilder::new(), |ui| self.stepped_out(ui, body, &unit, None)).inner);
            let space = self.scene.space.clone().fitted(stepped);
            self.run_in(active, command, Some(size), &space);
        }
    }

    /// Runs the `commands` of the group that shows `shown` open, `source` its size where there is one and `space` where
    /// they float it. The Float rows of an open flyout's menu float the panel as it shows, not its column's icons.
    fn run_shown(&mut self, shown: &P, commands: Vec<DockCommands>, source: Option<Vec2>, space: &FloatSpace<P>) {
        for command in commands {
            if self.held(shown, command) {
                continue;
            }
            let planned = self.report.actions.len();
            self.run_in(shown, command, source, space);
            if matches!(command, DockCommands::FloatPanel | DockCommands::FloatGroup) {
                for float in self.report.actions.split_off(planned) {
                    self.float_open(shown, float.action);
                }
            }
        }
    }

    /// Reports `action` and the actions that keep `panel` open when it floats out of its flyout
    /// ([`float_follow_ups`]).
    fn float_open(&mut self, panel: &P, action: Action<P>) {
        let scene = self.scene;
        // The unpruned layout is the one the action applies to: its group's active tab may be one the host hides.
        let then = float_follow_ups(scene.unpruned, &action, panel, &|panel| scene.permissions(panel));
        self.report.actions.push(Proposed { action, then, dropped: false, resized: false });
    }

    /// Moves `panel` into the group of the move target at `at`, as Move Panel To.
    fn move_to(&mut self, panel: &P, at: usize) {
        let scene = self.scene;
        let permissions = |panel: &P| scene.permissions(panel);
        let Some(target) = scene.layout.move_targets(panel, permissions).get(at).map(|target| (*target).clone()) else { return };
        let commands = DockScene::new(scene.layout, scene.space, false, &permissions).floated(scene.floated);
        if let Ok(planned) = move_actions(&commands, &DragUnit::Panel(panel.clone()), DockTo::tabs(target, None)) {
            self.report.actions.extend(planned.into_iter().map(Proposed::from));
        }
    }

    /// Runs a dock row of a panel's menu that is not a command row, unless the host holds its command. The rows the
    /// hold greys ask it again: a menu or submenu that was open when the hold began still offers its entries.
    fn pick(&mut self, panel: &P, item: GroupItem) {
        let greyed_by = match item {
            GroupItem::MoveTo(_) => Some(DockCommands::MovePanelTo),
            GroupItem::ClosePanel => Some(DockCommands::ClosePanel),
            GroupItem::CloseGroup => Some(DockCommands::CloseGroup),
            GroupItem::Maximize => Some(DockCommands::ToggleMaximize),
            GroupItem::CollapseToIcons => Some(DockCommands::CollapseToIcons),
            GroupItem::AutoCollapse => Some(DockCommands::AutoCollapse),
            GroupItem::ShowTab(_) => None,
        };
        if !greyed_by.is_some_and(|command| self.held(panel, command)) {
            self.run_item(panel, item);
        }
    }

    /// Runs a dock row that is not a command row on `panel`, whatever the host holds.
    fn run_item(&mut self, panel: &P, item: GroupItem) {
        match item {
            GroupItem::MoveTo(at) => self.move_to(panel, at),
            GroupItem::ShowTab(at) => {
                // The user's pick of a tab, as a click on it is.
                if let Some(tab) = group_tabs(self.scene.layout, panel).0.get(at) {
                    self.report.picked = Some(tab.clone());
                    self.report.actions.push(Action::activate(tab.clone()).into());
                }
            }
            GroupItem::CollapseToIcons => self.run(panel, DockCommands::CollapseToIcons, None),
            GroupItem::AutoCollapse => self.run(panel, DockCommands::AutoCollapse, None),
            GroupItem::ClosePanel => self.run(panel, DockCommands::ClosePanel, None),
            GroupItem::CloseGroup => self.run(panel, DockCommands::CloseGroup, None),
            GroupItem::Maximize => self.run(panel, DockCommands::ToggleMaximize, None),
        }
    }

    /// The size under its chrome of the window `unit` floats in when it is a toolbar that takes up its steps as it leaves
    /// ([`DockSizes::missing_steps`]): its column's width in steps and its content's height there, not the size of the
    /// frame it leaves. In the app window it takes the fewest steps whose content fits the float area's height (the most
    /// steps when none fits), as far as the area is wide; an OS window opens at one and wraps to its monitor ([`Self::wrap_to_room`]). `None` for any other
    /// unit.
    ///
    /// The window is measured as it will show: with the panels a floating window shows (`Scene::floats`) and, where the
    /// float keeps the panel of an open flyout open ([`float_follow_ups`]), with that panel, which is `shown` for a group
    /// and else the unit's own. The measure takes ids of `ui`.
    fn stepped_out(&mut self, ui: &mut Ui, body: &mut BodyCx<'_>, unit: &DragUnit<P>, shown: Option<&P>) -> Option<Vec2> {
        let scene = self.scene;
        let spec = |panel: &P| scene.spec(panel).clone();
        let permissions = |panel: &P| scene.permissions(panel);
        // Any rect does: only the column the float makes is read.
        let rect = scene.space.place(scene.space.size_of(unit, None));
        let float = match unit {
            DragUnit::Panel(panel) => Action::float(panel.clone(), rect),
            _ => Action::move_group(unit.lead().clone(), Target::float(rect)),
        };
        let open = shown.map(|shown| if matches!(unit, DragUnit::Group(_)) { shown } else { unit.lead() });
        let then = open.map(|panel| float_follow_ups(scene.unpruned, &float, panel, &permissions)).unwrap_or_default();
        let mut after = scene.unpruned.clone();
        after.apply(float).ok()?;
        let steps = scene.sizes.missing_steps(scene.unpruned, &after, unit.lead(), &spec, scene.floats)?;
        after.apply(steps).ok()?;
        for follow_up in then {
            // One the workspace refuses leaves the window as it is, as when the area applies them.
            let _ = after.apply_with_permissions(follow_up, permissions);
        }
        let place = after.place(unit.lead())?;
        let column = &shown_column_of(after.column(&place)?, scene.floats);
        let (grid, _) = scene.sizes.stepped(column, &spec)?;
        let native = native::allowed(ui.ctx(), scene.config, column.panels().map(|panel| scene.spec(panel)));
        let steps = if native {
            1
        } else {
            let room = scene.space.area.size() - Vec2::new(0.0, scene.space.chrome_of(column.panels()));
            let steps = grid.steps_for_height(room.y, |width| self.stepped_height(ui, body, column, width, true).unwrap_or(0.0));
            // A window wider than the area is cut to it, which leaves a width of no whole steps.
            steps.min(grid.steps_within(room.x))
        };
        let width = grid.width(steps);
        self.stepped_height(ui, body, column, width, true).map(|height| Vec2::new(width, height))
    }

    /// Gives a drag that started this frame on an icon of a collapsed column of this area the size its toolbar's window
    /// opens at ([`Self::stepped_out`]). The column starts the drag in a view that measures no group, so the area
    /// measures it after its columns and windows have shown.
    fn fit_icon_drag(&mut self, ui: &mut Ui, body: &mut BodyCx<'_>) {
        let scene = self.scene;
        let (ctx, dock) = (ui.ctx().clone(), scene.dock);
        let mut unit = None;
        // An icon's drag is the one that starts without a size of any kind. Another area may hold a panel of the same
        // key, so only the area the drag started in measures it.
        drag::amend::<GroupDrag<P>>(&ctx, |drag| {
            let icon = drag.source.is_none() && drag.strip.is_none() && drag.fitted.is_none();
            unit = (icon && drag.started_in(dock)).then(|| (drag.unit.clone(), drag.active));
        });
        if let Some(fitted) = unit.and_then(|(unit, active)| self.stepped_out(ui, body, &unit, scene.panel(active))) {
            drag::amend::<GroupDrag<P>>(&ctx, |drag| drag.fitted = Some(fitted));
        }
    }

    /// The grip strip of a tool rail the host shows itself: the dock's grip marks over a band that drags the
    /// group. A memoized view ([`rail_grip`]) held to the strip, so a frame whose input is elsewhere replays it, as the
    /// column bars and the groups' tab rows replay. A drag of it carries `size`, the group's size, which the group floats
    /// at, and the size its window opens at when the group takes up its steps ([`Self::stepped_out`]). A double click
    /// on it, or Enter or Space on it, asks for `opens`, which a minimized group gives. Returns the grip's id.
    fn rail_grip(
        &mut self,
        ui: &mut Ui,
        body: &mut BodyCx<'_>,
        (anchor, shown): (&P, &P),
        (strip, flat): (Rect, bool),
        size: Vec2,
        opens: Option<Action<P>>,
    ) -> Option<Id> {
        let scene = self.scene;
        let label = Label::from(scene.spec(shown).label.as_str().to_owned());
        // The grip is the group's bar source (`SourceKind::GroupBar`): it carries the host's key for it.
        let key = self.panels.borrow().source_key(&SourceKind::GroupBar(anchor.clone()));
        let (mut sent, mut pressed) = (Vec::new(), Vec::new());
        let grip = ui.scope_builder(UiBuilder::new().max_rect(strip), |ui| {
            let props = RailGrip {
                unit: DragUnit::Group(anchor.clone()),
                active: PanelKey::of(shown),
                movable: scene.permissions(shown).movable,
                flat,
                label,
                key,
                sent: Outbox::new(&mut sent),
                pressed: Outbox::new(&mut pressed),
            };
            // Keyed by the rail's group: unique among the rails a dock area shows.
            let id = MemoView::new(("rail grip", PanelKey::of(anchor)), props, rail_grip::<P>).show(ui);
            let started = !sent.is_empty();
            (id, started.then(|| self.stepped_out(ui, body, &DragUnit::Group(anchor.clone()), Some(shown))).flatten())
        });
        let (id, fitted) = grip.inner;
        if !pressed.is_empty() {
            self.report.actions.extend(opens.map(Proposed::from));
        }
        // The group's size goes on the drag here, outside the view, whose measuring runs see no size; so does the
        // press, which a floating rail's window keeps under the pointer when it is dropped on empty room.
        if let Some(&press) = sent.first() {
            let ctx = ui.ctx();
            let viewport = ctx.viewport_id();
            let host = WindowHost::of(ctx);
            // The floating layout and its drop target are in the main window's coordinates.
            let press = if viewport != ViewportId::ROOT
                && let Some(palette) = host.facts(viewport)
                && let Some(main) = host.facts(ViewportId::ROOT)
            {
                let local = ctx.layer_transform_to_global(ui.layer_id()).map_or(press, |to_viewport| to_viewport * press);
                local + (palette.inner.min - main.inner.min)
            } else {
                press
            };
            drag::amend::<GroupDrag<P>>(ctx, |drag| {
                drag.source = Some(size);
                drag.fitted = fitted;
                drag.press = Some(press);
            });
        }
        id
    }

    /// A click wins over the host's focus request, even on the front tab.
    /// The host hears every click. Only a change of tab activates a panel.
    fn pick_group_tab(&mut self, group: Id, front: &P, clicked: Option<&P>, shows: Option<&P>) {
        if let Some(panel) = clicked {
            self.report.picked = Some(panel.clone());
        }
        if let Some(panel) = clicked.or(shows).filter(|panel| *panel != front) {
            self.report.actions.push(Action::activate(panel.clone()).into());
            self.report.picks.push((group, panel.clone()));
        }
    }

    /// Shows the grip of a rail whose group the host's view took, where it has a `strip` for one, and with `reports`
    /// tells it as the group's bar. The rail shows as `look` says and has `size`. The grip of a rail that is `shut`
    /// (minimized) opens it again, as a double click on any other minimized group's strip does. It is all the group
    /// shows, so a key opens it there too.
    fn host_rail_grip(
        &mut self,
        ui: &mut Ui,
        body: &mut BodyCx<'_>,
        (anchor, shown): (&P, &P),
        look: Look,
        (strip, flat, size): (Rect, bool, Vec2),
        (shut, reports): (bool, bool),
    ) {
        if !strip.is_positive() {
            return;
        }
        let opens = (shut && !self.held(shown, DockCommands::ToggleMinimized)).then(|| match look.section {
            Some(_) => Action::set_stack_open(shown.clone(), true),
            None => Action::set_minimized(shown.clone(), false),
        });
        if let Some(node) = self.rail_grip(ui, body, (anchor, shown), (strip, flat), size, opens).filter(|_| reports) {
            self.report.sources.push(DockSource::new(SourceKind::GroupBar(anchor.clone()), strip, node));
        }
    }

    /// Where a drag can drop beside the group whose first panel is `anchor`: in a floating window, in a docked column, or
    /// in the area's row.
    fn zone_rule(&self, anchor: &P, in_window: bool) -> ZoneRule {
        let scene = self.scene;
        if in_window {
            ZoneRule::Window
        } else if matches!(scene.layout.place(anchor), Some(PanelPlace::Dock { .. })) {
            ZoneRule::Column
        } else if scene.config.side_edge_zones {
            ZoneRule::Frame
        } else {
            ZoneRule::Row
        }
    }

    /// One group, by the host's `group_view` when it takes the group, else as a `DockGroup` over the host's panels:
    /// shown in a rect, or measured at a width the way it would show, returning its height, or at its content's size
    /// ([`GroupRun::Ideal`]), returning its width.
    fn group(&mut self, ui: &mut Ui, body: &mut BodyCx<'_>, members: &[P], active: usize, look: Look, at: impl Into<GroupRun>) -> Option<f32> {
        let at = at.into();
        let scene = self.scene;
        let anchor = members.first()?;
        let zones = self.zone_rule(anchor, look.in_window);
        // The layout's front tab, which the host's pick and the user's click are changes of.
        let front = active.min(members.len() - 1);
        // The host's focus request, when it names a panel of this group. The group shows that panel in the request's
        // pass, as the pick it makes will, so the body the request puts key focus in is the one that shows.
        let focus = scene.focus.filter(|panel| members.contains(panel));
        // The panel the window cycle landed on shows as the host's focus request's does, and is picked as it is; the
        // cycle, not the group, puts the focus in it.
        let shows = focus.or(scene.brought.filter(|panel| members.contains(panel)));
        let active = shows.and_then(|panel| members.iter().position(|member| member == panel)).unwrap_or(front);
        // A tool rail (a panel with a grid) that the host shows itself gets the dock's grip strip on top, under its
        // column bar, as the references' toolbar: the host's view takes the room under it. A rail alone in a compact
        // window has the window's band as its grip and gets none. A rail that lies flat above or below its neighbor has
        // the grip at the start of its row instead, so its buttons stand against what is above them.
        let grip = if !look.bare && members.get(active).is_some_and(|panel| scene.spec(panel).grid.is_some()) { scene.sizes.grip } else { 0.0 };
        // A minimized group that the host draws is as tall as the tab strip of any other minimized group, which is the
        // height its column gives it. A tool rail shows its grip alone there. The flyout of a collapsed column shows the
        // host's view, which is what its icon opens.
        let minimized = look.minimized && look.flyout.is_none();
        let shut = minimized && grip > 0.0;
        // A measure runs in child `Ui`s with the scopes the show below runs in (the group's child `Ui`, and inside it
        // the host view's room), so the group measures under the ids it shows with: a memoized view inside it then
        // takes its shown run's measure instead of running in every measure. The area measures a window's groups before
        // the window shows them on its own layer; a flyout measures its group on the flyout's layer.
        let shows_here = !look.in_window || look.flyout.is_some();
        let mut measuring = matches!(at, GroupRun::At(GroupAt::Measure(_)) | GroupRun::Ideal).then(|| ui.new_child(UiBuilder::new()));
        if let Some(scope) = measuring.as_mut()
            && let GroupRun::At(at) = at
            && let Some(height) = {
                let mut room = scope.new_child(UiBuilder::new());
                scene.hosted_measure(&members[active], shows_here, &mut room, |ui| self.panels.borrow_mut().group_view(members, active, ui, at, body))
            }
        {
            return Some(if minimized { scene.sizes.strip } else { height + grip });
        }
        let shown = &members[active];
        let words = body.words::<MenuWords>();
        let (names, command_words) = (body.env.get::<DockCommandNames>(), body.words::<DockCommandWords>());
        let ctx = ui.ctx().clone();
        let panels = self.panels;
        // The tab titles, the menu rows and the panel commands' states, built when the group runs.
        // The tab titles, whether the host gives menu rows and the panel commands' states, built once per pass; the
        // menu's rows are built only while it is open.
        let parts: OnceCell<GroupParts> = OnceCell::new();
        let parts_of = || {
            parts.get_or_init(|| {
                let key = (scene.view, PanelKey::of(anchor));
                // Keyed by their content once built, so a group's tab row replays unless its own titles changed.
                let titles = derived(&ctx, scene.dock.with(("titles", key.1)), &key, || {
                    Titles::from_content(
                        members
                            .iter()
                            .map(|panel| {
                                let spec = scene.spec(panel);
                                let closable = scene.permissions(panel).closable;
                                let mut documents = spec.documents.clone();
                                // The strip derives both its close button and middle-click permission from each document.
                                if !closable {
                                    for document in &mut documents {
                                        document.closable = false;
                                    }
                                }
                                PanelTitle::new(PanelKey::of(panel), spec.label.clone())
                                    .closable(closable)
                                    .command(spec.command.clone())
                                    .count(spec.count)
                                    .caption(spec.caption.clone())
                                    .swatch(spec.swatch)
                                    .documents(documents)
                                    .hide_lone_tab(spec.hide_lone_tab)
                                    .tab_double_click_minimizes(spec.tab_double_click_minimizes)
                            })
                            .collect(),
                    )
                });
                let titles = Titles::clone(&titles);
                let hosted = !panels.borrow_mut().panel_rows(shown).is_empty();
                let tab = if scene.config.tab_context_menu && look.flyout.is_none() && has_tab_menu(scene, shown) {
                    panel_tab_menu_rows(scene, &mut **panels.borrow_mut(), &words, shown)
                } else {
                    Vec::new()
                };
                // A menu with no rows never opens, so its group takes none, and shows no button for it. The Tab Group
                // submenu is a row of its own.
                let menu = hosted || scene.config.tab_group_item || !dock_menu_rows(scene, &**panels.borrow(), &words, shown).is_empty();
                let mut states = menu_states(scene, &**panels.borrow(), shown);
                names.retitle(&mut states, &command_words);
                GroupParts { titles, hosted, menu, tab, states }
            })
        };
        // A flyout's Float button, where the dock turns it on, floats the shown panel where the flyout is, as far as
        // the panel may float and while the host does not hold Float. The press below reads the same value, so a press
        // only floats from a button this pass showed.
        let floats_out = scene.config.flyout_float_button
            && scene.permissions(shown).movable
            && scene.permissions(shown).floatable
            && !self.held(shown, DockCommands::FloatPanel);
        // The host's key of each source the group emits (its tabs and its bar), asked while the group reports its nodes:
        // the borrow lasts the call, never across the header hook, which borrows the host mutably.
        let source_key = |kind: &SourceKind<P>| panels.borrow().source_key(kind);
        let dock = self.dock;
        // The group with `members[at]` shown: as it shows, or as it is measured.
        let make = |at: usize, minimized: bool| {
            let panels = &panels;
            let words = &words;
            let GroupParts { titles, hosted, menu, tab, states } = parts_of();
            let (place, menu_key, menu_rows_key, panel_key) = {
                let host = panels.borrow();
                let panel = &members[at];
                (host.header_place(members, at), host.menu_key(panel), host.menu_rows_key(panel), host.panel_key(panel))
            };
            // The shown panel's header tools are an instance of its command scope, as its body is: a tool that takes key
            // focus keeps the panel's bindings, and the panel's commands reach the tools. Tools after the tab strip have
            // the rest of the line, as they do with no scope around them; before it, or in a titled header, they take
            // their content's width.
            let scope = scene.spec(&members[at]).command_scope;
            let tools = match place {
                HeaderPlace::End { .. } if !scene.config.titled_headers => Sizing::FillWidth,
                _ => Sizing::Content,
            };
            let mut group = DockGroup::new(anchor.clone(), titles.clone(), PanelKey::of(&members[at]))
                .extra(move |ui, body| match scope {
                    Some(scope) => {
                        Row::new()
                            .sizing(tools)
                            .gap(Gap::Item)
                            .command_scope(scope)
                            .show(ui, |ui, inner| panels.borrow_mut().group_header(members, at, ui, inner));
                    }
                    None => panels.borrow_mut().group_header(members, at, ui, body),
                })
                .header_place(place)
                .menu_key(menu_key)
                .menu_rows_key(menu_rows_key)
                .members(members)
                .source_key(&source_key)
                .dock(dock)
                .zones(zones)
                .movable(scene.permissions(shown).movable)
                .tab_menu(tab.clone())
                .panel_menu_shown(*hosted || scene.config.panel_menu_always || panels.borrow().panel_menu_button(&members[at]))
                .panel_menu_icon(scene.config.panel_menu_icon.clone())
                .panel_menu_glyphs(scene.config.panel_menu_glyphs)
                .tab_look(scene.config.tab_look)
                // A minimized group is its strip alone, which stays, a flyout's strip holds its tabs and buttons, and the
                // window's title row names a lone panel that has no strip to show again.
                .tabs_hidden(look.tabs_hidden && !minimized && look.flyout.is_none() && !look.named)
                .command_states(states.clone());
            if *menu {
                group = group.menu(move || panel_menu_rows(scene, &mut **panels.borrow_mut(), words, shown).0);
            }
            // In a locked workspace the click still shows the tab first: a docked group then opens the shown panel's
            // menu, and a flyout switches to the tab. A flyout's shown tab keeps the panel menu; only its tabs behind
            // have a tab menu. A floating window's group has the rows of a docked one.
            let behind = if look.flyout.is_some() { scene.config.tab_context_menu } else { !tab.is_empty() };
            if behind && !scene.locked {
                group = group.behind_menu(move |key| {
                    scene
                        .panel(key)
                        .map_or_else(Vec::new, |panel| behind_tab_menu_rows(scene, &mut **panels.borrow_mut(), words, panel, look.flyout.is_some()))
                });
            }
            if let Some(id) = look.id {
                group = group.id(id);
            }
            if look.flyout.is_some() && floats_out {
                group = group.float_button();
            }
            if scene.config.flyout_collapse_button && !look.in_window {
                group = group.collapse_button(look.flyout);
            }
            if scene.config.current_outline && scene.current_panel == Some(&members[at]) {
                group = group.current();
            }
            if let Some(key) = panel_key {
                group = group.automation_key(key);
            }
            let spec = scene.spec(&members[at]);
            if minimized {
                group = group.minimized();
            } else if !document(spec) && !spec.host_body {
                group = group.pad(spec.body_pad);
            }
            if spec.host_body {
                group = group.host_body();
            }
            if spec.footer {
                group = group.footer(move |ui, body| {
                    scene.hosted(&members[at], HostPart::Footer, ui, |ui| panels.borrow_mut().footer(&members[at], ui, body))
                });
            }
            if spec.strip && !minimized {
                group = group
                    .strip(move |ui, body| scene.hosted(&members[at], HostPart::Strip, ui, |ui| panels.borrow_mut().strip(&members[at], ui, body)));
            }
            if scene.config.tab_close_buttons {
                group = group.closable();
            }
            if scene.config.titled_headers {
                group = group.titled();
                if scene.config.centered_titled_headers || spec.menu_at_start {
                    group = group.centered_title().menu_at_start(spec.menu_at_start);
                }
            }
            if look.named {
                group = group.headless();
            }
            if scene.config.wheel_selects_tabs {
                group = group.wheel_selects_tabs();
            }
            if scene.config.tab_double_click_minimizes {
                group = group.tab_double_click_minimizes();
            }
            group
        };
        let rect = match at {
            GroupRun::At(GroupAt::Measure(width)) => {
                let scope = measuring.as_ref().unwrap_or(&*ui);
                let measured = make(active, look.minimized)
                    .with_changes(scope)
                    .measure_in(scope, Proposal::Width(width), |ui, body| panel_body(scene, panels, shown, ui, body));
                return Some(measured.y);
            }
            GroupRun::Ideal => {
                // Measured as wide as its content in a room with no bound, as a least width from content is, so
                // neither the room nor the group's fill sizing caps the width.
                let scope = measuring.as_mut().unwrap_or(ui);
                let open = Rect::from_min_size(scope.max_rect().min, Vec2::splat(SizeLimits::BOUND));
                let measured = in_room(scope, open, |ui| {
                    make(active, look.minimized)
                        .sizing(Sizing::Content)
                        .with_changes(ui)
                        .measure_in(ui, Proposal::Ideal, |ui, body| panel_body(scene, panels, shown, ui, body))
                });
                return Some(measured.x);
            }
            GroupRun::At(GroupAt::Show(rect)) => rect,
        };
        // A measuring run of the container around the group draws it too; the group reports what it drew from the
        // pass's real run only, once.
        let reports = crate::runtime::measure::effect(ui.ctx(), "dock::group_report");
        let at_shown = self.report.shown.len();
        if reports {
            self.report.shown.push(ShownGroup { panel: shown.clone(), anchor: PanelKey::of(anchor), rect, id: None });
        }
        // One child `Ui` held to the group's rect. It takes the parent's next id, so a change of the group's first tab
        // keeps every id inside. The host's view runs first, held to the group's rect and clipped to it: it lays out in
        // the group's room, never in the room the area has left. Where the host leaves the group to the dock, the
        // group shows in its place. Both run every pass; the host memoizes inside its view, the group inside its
        // header and its bodies.
        let pressed = Cell::new(false);
        let docked = grip > 0.0 && !look.in_window && look.flyout.is_none() && look.section.is_none();
        let stacked = docked.then(|| scene.rail_row(shown, rect.width() - grip)).flatten();
        let flat = stacked.is_some_and(|rail| rail.flat);
        let (strip, view) = scene.grip_and_view(rect, if shut { rect.height() } else { grip }, flat);
        // A docked group whose host view shows apart from the tree: the tree reserves its rect and the area shows the
        // view after the tree (`Pass::group_apart`), so a pointer the view follows runs the view and not the tree.
        let apart = !shut && !self.revealing_dock && !look.in_window && look.flyout.is_none() && panels.borrow().group_view_apart(members, active);
        let slot = self.dock.with(("apart", PanelKey::of(anchor)));
        let apart_depth = self.apart_depth;
        if apart && reports {
            self.report.apart.push(ApartGroup { panels: members.to_vec(), active, rect: view, slot, clip: self.scroll_clip, rail: stacked });
        }
        let output = ui
            .scope_builder(UiBuilder::new().max_rect(rect), |ui| {
                if let Some(rail) = stacked {
                    rail.ground(ui, rect);
                }
                // A view shown apart is measured where it shows (`Pass::group_apart`).
                let measured = stacked.filter(|_| reports && !apart).and_then(|rail| rail.measure(ui, body, scene, panels, (members, active), view));
                // The view is a layout room of its own: a view that fills takes the whole group.
                let taken = if apart {
                    // The view's focus stops go here, where the view would have registered them (`group_apart`), and
                    // a press or tap in the view's rect is the view's, not the tree's record's.
                    if reports {
                        crate::runtime::focus::reserve_slot(ui.ctx(), slot);
                        crate::runtime::shown_apart(ui.ctx(), view, apart_depth);
                    }
                    Some(view.height())
                } else if shut {
                    // The measure tells whether the host takes the group; nothing of its view shows.
                    scene.host_height(ui, body, panels, (members, active), rect)
                } else {
                    in_room(ui, view, |ui| {
                        scene.hosted(&members[active], HostPart::View, ui, |ui| {
                            panels.borrow_mut().group_view(members, active, ui, GroupAt::Show(view), body)
                        })
                    })
                };
                match taken {
                    Some(_) => {
                        if let Some(row) = measured {
                            LeastWidths::note_rail(ui.ctx(), scene.dock, PanelKey::of(shown), row);
                        }
                        None
                    }
                    None => {
                        if stacked.is_some() && reports {
                            LeastWidths::note_rail(ui.ctx(), scene.dock, PanelKey::of(shown), RailRow::Group);
                        }
                        let group = make(active, look.minimized);
                        // Measure the content minimum, including padding, before showing the group. A later
                        // sizing pass under the same id can overwrite the tab row's visible widget rect in the
                        // enclosing tree's replay record. Keep the id so the content reads its actual state.
                        let spec = scene.spec(shown);
                        if reports && spec.least_width_from_content && !spec.host_body && !look.minimized {
                            let id = group.next_id(ui);
                            let open = Rect::from_min_size(rect.min, Vec2::splat(SizeLimits::BOUND));
                            let least = in_room(ui, open, |ui| {
                                make(active, false).id(id).sizing(Sizing::Content).with_changes(ui).measure_in(ui, Proposal::Min, |ui, body| {
                                    panel_body(scene, panels, shown, ui, body);
                                })
                            });
                            if LeastWidths::note(ui.ctx(), scene.dock, PanelKey::of(shown), least.x) {
                                crate::runtime::frame::request_repaint(ui.ctx());
                            }
                        }
                        // The host's focus request puts key focus in the panel's body, on its first stop that is not a
                        // text entry; a body with none leaves it on the group's stop.
                        let group = if focus.is_some() { group.take_focus() } else { group };
                        let into_body = focus.is_some();
                        let mut output = group
                            .show_at(ui, rect, |ui, body| {
                                pressed.set(pressed.get() || body.pressed_within(ui));
                                pane_windows(ui.ctx(), scene, members, shown);
                                if into_body {
                                    let ctx = ui.ctx().clone();
                                    crate::runtime::focus::request_first_in(&ctx, || panel_body(scene, panels, shown, ui, body));
                                } else {
                                    panel_body(scene, panels, shown, ui, body);
                                }
                            })
                            .output;
                        if output.title_double_pressed && scene.title_floats(shown, look) {
                            output.commands.push(DockCommands::FloatPanel);
                        }
                        // Measured in the group's own `Ui`: a measure takes ids of the `Ui` it runs in, and what the
                        // parent shows after the group keeps its ids in the pass something leaves the group.
                        let stepped =
                            leaving(scene, &output, (anchor, shown), floats_out).and_then(|unit| self.stepped_out(ui, body, &unit, Some(shown)));
                        Some((output, stepped))
                    }
                }
            })
            .inner;
        // A host view took the group: a rail's grip drags the group, as the band of a group's header does.
        let Some((output, stepped)) = output else {
            self.host_rail_grip(ui, body, (anchor, shown), look, (strip, flat, rect.size()), (shut, reports));
            return None;
        };
        // A tab key is a panel's or one of its documents' (`Titles::document_of`).
        let kind_of = |key: PanelKey| match scene.panel(key) {
            Some(panel) => Some(SourceKind::Tab(panel.clone())),
            None => {
                let (panel, document) = parts_of().titles.document_of(key)?;
                Some(SourceKind::Document(scene.panel(panel)?.clone(), document))
            }
        };
        let tabs = output.tabs.iter().filter_map(|(key, rect, node)| Some(DockSource::new(kind_of(*key)?, *rect, *node)));
        if reports {
            self.report.sources.extend(tabs);
            if let Some((rect, node)) = output.overflow {
                self.report.sources.push(DockSource::new(SourceKind::Overflow(anchor.clone()), rect, node));
            }
            if let Some((rect, node)) = output.grip {
                self.report.sources.push(DockSource::new(SourceKind::GroupBar(anchor.clone()), rect, node));
            }
        }
        // The size `panel` floats at out of this group: the group's width, and the height the group measures at with
        // `panel` shown in the room of the floating window that takes `leaves`, so content that fills the body takes
        // that room.
        let fitted = |ui: &Ui, panel: &P, leaves: &[P]| {
            let at = members.iter().position(|member| member == panel).unwrap_or(active);
            let room = Vec2::new(rect.width(), scene.space.clone().for_window_of(leaves).content_room());
            let measured = make(at, false).id(output.response.id).with_changes(ui).measure_in(ui, Proposal::Size(room), |ui, body| {
                panel_body(scene, panels, &members[at], ui, body);
            });
            Vec2::new(rect.width(), measured.y)
        };
        // The space a float of what leaves the group in this pass goes in.
        let space = scene.space.clone().fitted(stepped);
        let floats = output.commands.iter().any(|command| matches!(command, DockCommands::FloatPanel | DockCommands::FloatGroup));
        let leaves = if output.commands.contains(&DockCommands::FloatGroup) { members } else { std::slice::from_ref(shown) };
        let source = if floats { fitted(ui, shown, leaves) } else { rect.size() };
        if output.drag_started {
            let ctx = ui.ctx().clone();
            let tab = drag::active::<PanelDrag>(&ctx).and_then(|drag| scene.panel(drag.panel).cloned());
            let size = fitted(ui, tab.as_ref().unwrap_or(shown), tab.as_ref().map_or(members, std::slice::from_ref));
            drag::amend::<PanelDrag>(&ctx, |drag| (drag.source, drag.fitted) = (Some(size), stepped));
            drag::amend::<GroupDrag<P>>(&ctx, |drag| (drag.source, drag.fitted) = (Some(size), stepped));
        }
        // A tear-off inside the window is a release no spot took and no dock refused: it floats only with
        // `float_on_empty_drop`.
        let torn =
            output.torn_off.as_ref().and_then(|torn| scene.panel(torn.grabbed).map(|panel| (panel, torn.pointer))).filter(|(panel, pointer)| {
                scene.permissions(panel).movable
                    && scene.permissions(panel).floatable
                    && (scene.config.float_on_empty_drop || !ui.ctx().content_rect().contains(*pointer))
            });
        // A group in an OS window reports the pointer in that window's points. Its panel floats in an OS window too,
        // which goes on the desktop where it was let go, also outside the main window, at the panel's own float size,
        // else the group's own size (a minimized group's expanded one, as the float opens expanded): its rect is in
        // the main window's points, as the floating layout's, and not fitted into the main window.
        let viewport = ui.ctx().viewport_id();
        let host = WindowHost::of(ui.ctx());
        let os_window = (viewport != ViewportId::ROOT).then(|| host.facts(viewport).zip(host.facts(ViewportId::ROOT))).flatten();
        let torn = torn.map(|(panel, pointer)| {
            let alone = std::slice::from_ref(panel);
            let space = space.clone().for_window_of(alone);
            let action = match os_window {
                Some((own, main)) => {
                    let at = pointer + (own.inner.min - main.inner.min);
                    let framed = |size: Vec2| size + Vec2::new(0.0, space.chrome);
                    let size = stepped.map(framed).or_else(|| space.panel(panel)).unwrap_or_else(|| {
                        let body = if look.minimized { fitted(ui, panel, alone).y } else { rect.height() };
                        framed(Vec2::new(rect.width(), body))
                    });
                    Action::float(panel.clone(), Rect::from_min_size(at - Vec2::new(size.x * 0.5, space.chrome * 0.5), size))
                }
                None => float_drop(&DragUnit::Panel(panel.clone()), &space, pointer, Some(fitted(ui, panel, alone)), None, scene.rtl).action,
            };
            (panel, action)
        });
        // A document's tab shows its panel, as the panel's own tab does, and names the document to the host.
        let document = output.picked_document.and_then(|(key, document)| Some((scene.panel(key)?, document)));
        let clicked = output.picked.and_then(|key| scene.panel(key)).or(document.map(|(panel, _)| panel));
        self.pick_group_tab(output.response.id, &members[front], clicked, shows);
        if let Some((panel, document)) = document {
            self.report.events.push(DockEvent::DocumentPicked { panel: panel.clone(), document });
        }
        for (panel, document) in output
            .closed_documents
            .into_iter()
            .filter_map(|(key, document)| Some((scene.panel(key)?, document)))
            .filter(|(panel, _)| scene.permissions(panel).closable)
        {
            self.report.events.push(DockEvent::DocumentClosed { panel: panel.clone(), document });
        }
        for (panel, document, index) in output
            .moved_documents
            .into_iter()
            .filter_map(|(key, document, index)| Some((scene.panel(key)?, document, index)))
            .filter(|(panel, _, _)| scene.permissions(panel).movable)
        {
            self.report.events.push(DockEvent::DocumentMoved { panel: panel.clone(), document, index });
        }
        if pressed.get() {
            self.report.pressed = Some(shown.clone());
        }
        // A tab picked in this pass is the group's shown panel from now on, though this pass drew the one before.
        if reports {
            self.report.shown[at_shown].id = Some(output.response.id);
        }
        for panel in output.closed.into_iter().filter_map(|key| scene.panel(key)) {
            self.report.actions.push(Action::close(panel.clone()).into());
        }
        // A row of a tab behind the shown one acts on that panel; when it is gone, the pick is dropped rather than
        // handed to the shown panel.
        let target = match output.item_panel {
            Some(key) => scene.panel(key),
            None => Some(shown),
        };
        if let (Some(item), Some(target)) = (output.item, target) {
            self.pick(target, item);
        }
        // The mark shows the tabs of the group it is on, so before a command of this pass moves the shown panel out of it.
        self.report.actions.extend(output.show_tabs.then(|| Action::set_tabs_hidden(shown.clone(), false).into()));
        self.run_shown(shown, output.commands, Some(source), &space);
        // A double click on the grip, the empty tab strip or a tab runs Minimize, so the host's hold stops it too, and a
        // group that has no minimized state takes none.
        if output.toggle_minimized
            && !self.held(shown, DockCommands::ToggleMinimized)
            && scene.unpruned.minimizes(shown, |panel| scene.permissions(panel))
        {
            self.report.actions.push(
                match look.section {
                    Some(open) => Action::set_stack_open(shown.clone(), !open),
                    // A maximized frame draws a minimized group open (`look`): the workspace has its state.
                    None => Action::set_minimized(shown.clone(), !scene.unpruned.minimized(shown)),
                }
                .into(),
            );
        }
        // The double arrow of a flyout's group: `body` is the flyout's, and its column takes the close as it takes
        // Escape's, so no layout action is made.
        if output.collapse {
            body.request_close_as(CloseReason::Activated);
            self.flyout_collapsed = true;
        }
        // The Float button of a flyout's group: the shown panel floats at the flyout's rect, a toolbar at its steps' size
        // from the flyout's corner as far as the float area has room, and the flyout closes once the panel is out of its
        // collapsed column ([`AreaMemory::in_flyout`]).
        let button = (output.float && floats_out).then(|| {
            let rect = stepped.map_or(rect, |size| {
                let (size, area) = (size + Vec2::new(0.0, scene.space.chrome_of([shown])), scene.space.area);
                Rect::from_min_size(rect.min.min(area.max - size).max(area.min), size)
            });
            (shown, Action::float(shown.clone(), rect))
        });
        for (panel, action) in torn.into_iter().chain(button) {
            self.float_open(panel, action);
        }
        None
    }

    /// Shows the host view of `group`, a docked group the tree reserved a rect for (`DockPanels::group_view_apart`),
    /// at that rect: as the tree shows a host view, in one child `Ui` held to the rect, the view a layout room of its
    /// own. Outside the tree's memoized view, so what the view reads of the pointer is a fact of its own record only.
    /// Its focus stops go into the place the tree reserved for them (`focus::fill_slot`), so Tab and F6 reach the view
    /// where its group stands, not after the whole tree. (Its AccessKit nodes stay children of this `Ui`'s node, after
    /// the tree's: egui parents a node by the `Ui` it is made in.)
    fn group_apart(&mut self, ui: &mut Ui, body: &mut BodyCx<'_>, group: &ApartGroup<P>) {
        let scene = self.scene;
        let ApartGroup { panels, active, rect, slot, clip, rail } = group;
        let Some(shown) = panels.get(*active) else { return };
        let (panels, active, rect, clip) = (panels.as_slice(), *active, *rect, *clip);
        let ctx = ui.ctx().clone();
        crate::runtime::focus::fill_slot(&ctx, *slot, || {
            ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| {
                // A group of a scrolled column shows only where the column's view shows it.
                if let Some(clip) = clip {
                    ui.set_clip_rect(ui.clip_rect().intersect(clip));
                }
                if let Some(rail) = rail.filter(|_| crate::runtime::measure::effect(ui.ctx(), "dock::rail_height"))
                    && let Some(row) = rail.measure(ui, body, scene, self.panels, (panels, active), rect)
                {
                    LeastWidths::note_rail(ui.ctx(), scene.dock, PanelKey::of(shown), row);
                }
                in_room(ui, rect, |ui| {
                    scene.hosted(shown, HostPart::View, ui, |ui| self.panels.borrow_mut().group_view(panels, active, ui, GroupAt::Show(rect), body))
                });
            });
        });
    }

    /// A group of a column, docked or in a floating window (`in_window`), in its column or in an iconic column's
    /// flyout (`flyout`).
    fn group_of(
        &mut self,
        ui: &mut Ui,
        body: &mut BodyCx<'_>,
        group: &Group<P>,
        at: GroupAt,
        in_window: bool,
        flyout: Option<DockEdge>,
    ) -> Option<f32> {
        let look = Look {
            id: None,
            minimized: group.minimized,
            tabs_hidden: group.tabs_hidden,
            section: None,
            in_window,
            flyout,
            named: false,
            bare: false,
        };
        self.group(ui, body, &group.panels, group.active, look, at)
    }

    /// The columns of a dock, from the window edge inwards.
    fn dock(&mut self, ui: &mut Ui, body: &mut BodyCx<'_>, plan: &DockPlan<'_, P>) {
        let widths = fit_widths(plan.natural, plan.rect.width());
        let name = Label::from(body.words::<DockWords>().panels.as_str().to_owned());
        let reading = plan.flow.to_physical(plan.rect);
        let start = plan.edge == DockEdge::Start;
        let mut cursor = if start { reading.left() } else { reading.right() };
        // How far the edge bands reach into each column, from its outer and from its inner edge: a rail beside an expanded
        // column is its outer part.
        let spec = |panel: &P| self.scene.spec(panel).clone();
        let reaches: Vec<[f32; 2]> = plan
            .columns
            .iter()
            .zip(&widths)
            .map(|(column, width)| {
                let sizes = &self.scene.sizes;
                if !self.scene.rail_beside(column) {
                    return [sizes.edge_reach(column.iconic, *width); 2];
                }
                let rail = sizes.iconic_width(column, &spec).min(*width);
                [sizes.edge_reach(true, rail), sizes.edge_reach(false, *width - rail)]
            })
            .collect();
        for (at, (column, width)) in plan.columns.iter().zip(widths).enumerate() {
            let span = if start { (cursor, cursor + width) } else { (cursor - width, cursor) };
            cursor = if start { span.1 } else { span.0 };
            let cell = plan.flow.to_physical(Rect::from_x_y_ranges(span.0..=span.1, reading.y_range()));
            let Some(first) = column.groups.first().and_then(|group| group.panels.first()) else { continue };
            // A docked column takes the dock's height, a stepped one (a tool rail) too: the references' docked
            // toolbar keeps its column's surface down to the dock's foot, with the tools at the top
            // (photocraft#16461). Content taller than the dock scrolls inside. Only a floating stepped window is as
            // tall as its content. A measuring run of the container around the dock places it too; the dock reports
            // its columns from the pass's real run only, once.
            if crate::runtime::measure::effect(ui.ctx(), "dock::placed_report") {
                self.report.placed.push(Placed { panel: first.clone(), rect: cell });
            }
            let card = plan.cards.get(at).copied().flatten();
            let place = docked_place(plan.edge, at);
            let outer =
                at.checked_sub(1).and_then(|outer| reaches.get(outer)).map_or(ColumnBeside::Nothing, |[_, inner]| ColumnBeside::Column(*inner));
            let inner = reaches.get(at + 1).map_or(ColumnBeside::Nothing, |[outer, _]| ColumnBeside::Column(*outer));
            let beside = if start { ColumnsBeside::new(outer, inner) } else { ColumnsBeside::new(inner, outer) };
            let at = ColumnAt { cell, edge: plan.edge, bar: ColumnBar::Own, within: plan.within, open: plan.open.clone(), card, bare: false, beside };
            self.shown_column(ui, &name, column, at, place);
        }
        // Columns narrower than the dock's room leave the rest of it empty; a rest as wide as the gap is the boundary.
        let rest = if start { cursor..=reading.right() } else { reading.left()..=cursor };
        if rest.end() - rest.start() > self.scene.sizes.dock_gap {
            let rest = plan.flow.to_physical(Rect::from_x_y_ranges(rest, reading.y_range()));
            DockTargets::<P>::register_ground(ui.ctx(), self.dock, Ground::Open, rest);
        }
    }

    /// Shows `column` at `at`: as a memoized view keyed by [`Pass::column_key`] where every panel it shows has a
    /// version, else run in this pass. `place` names the column among the area's: its dock edge and index, or its
    /// window, so the ids inside stay while its tabs move.
    fn shown_column(&mut self, ui: &mut Ui, name: &Label, column: &Column<P>, at: ColumnAt<P>, place: impl Hash + Debug) {
        let id = column_id(self.dock, place);
        let (Some(key), Some(first)) = (self.column_key(ui.ctx(), column, &at), column.panels().next().cloned()) else {
            self.column(ui, name, column, at, id);
            return;
        };
        let cell = at.cell;
        let check = self.scene.flyout_check_props();
        let view = ColumnView { id, key, first, check, pass: &mut *self, column, at, name: name.clone() };
        // The view's room is the column's cell, so the pointer over the cell, and nowhere else, runs it.
        let drawn = ui.scope_builder(UiBuilder::new().max_rect(cell), |ui| MemoView::new(id, view, column_view::<P>).show(ui)).inner;
        if let Some(drawn) = drawn {
            self.add_drawn(ui, drawn);
        }
    }

    /// The docked tree, with its docks: as a memoized view keyed by [`Pass::tree_key`] where every panel it shows has
    /// a version, else run in this pass. The host views shown apart from the tree (`DockPanels::group_view_apart`) are
    /// reported, by the run or its replay, and shown after it (`show_area`).
    fn tree(&mut self, ui: &mut Ui, at: TreeAt<P>) {
        // The live revealed layer must take a delivered drop in its own pass, even if the tree could replay.
        let ctx = ui.ctx();
        if at.claim.iter().any(Option::is_some) && dock_drag::<P>(ctx) {
            self.show_tree(ui, &at);
            return;
        }
        let Some(key) = self.tree_key(ctx, &at) else {
            self.show_tree(ui, &at);
            return;
        };
        let id = self.dock.with("docked tree");
        let rail_footer = self.scene.rail_footer.cloned();
        let check = self.scene.flyout_check_props();
        let view = TreeView { key, rail_footer, check, pass: &mut *self, at };
        if let Some(drawn) = MemoView::new(id, view, tree_view::<P>).show(ui) {
            self.add_drawn(ui, drawn);
        }
    }

    /// The docked tree in a `SplitArea`: each group at its frame, each dock's columns, and the drop bands along the
    /// area's edges.
    fn show_tree(&mut self, ui: &mut Ui, at: &TreeAt<P>) {
        let scene = self.scene;
        let ctx = ui.ctx().clone();
        let limits = |panel: &P| scene.spec(panel).limits;
        let dock_width = |columns: &[Column<P>]| scene.natural(columns).iter().map(|(width, _)| *width).sum::<f32>();
        let stripless = |panel: &P| scene.spec(panel).canvas;
        let dock_claim = |edge| match edge {
            DockEdge::Start => at.claim[0],
            DockEdge::End => at.claim[1],
            _ => None,
        };
        let rail_heights = |panel: &P| scene.spec(panel).rail_heights(&scene.sizes);
        let rules = FrameRules::new(&limits)
            .rail_heights(&rail_heights)
            .dock_width(&dock_width)
            .dock_claim_width(&dock_claim)
            .stripless(&stripless)
            .canvas(&stripless)
            .dock_gap(scene.sizes.dock_gap);
        // Over the canvas the docks and the groups between them lie over it, and it keeps its place.
        let body_only = at.shell.as_ref().is_some_and(|shell| shell.body_mode() == BodyMode::Only);
        let rules = if at.over { rules.docks_over() } else { rules };
        // The frames' revision holds the rules, so the frames follow the docks onto the canvas and back beside it.
        let mut revision = MemoKey::new();
        at.frames.key(&mut revision);
        at.over.key(&mut revision);
        // The dividers of groups that lie over the canvas show after those groups (`Pass::over_dividers`).
        let bare = scene.layout.root.as_ref().is_some_and(|root| rules.groups_over(root));
        // The split dividers carry the host's keys and hints, which the area asks for each divider.
        let host = self.panels;
        let source_key = |kind: &SourceKind<P>| host.borrow().source_key(kind);
        let source_hint = |kind: &SourceKind<P>| host.borrow().source_hint(kind);
        let area = SplitArea::new(at.label.clone(), Bind::given(scene.layout.clone()), rules, revision.finish())
            .source_key(&source_key)
            .source_hint(&source_hint)
            .hold_sizes(scene.holds_sizes());
        let area = if bare { area.without_dividers() } else { area };
        let area = area.show(ui, |ui, split| {
            DockTargets::<P>::register_room(&ctx, scene.dock, split.rect);
            if scene.layout.root.is_none() {
                DockTargets::<P>::register_ground(&ctx, scene.dock, Ground::Open, split.rect);
            }
            // The leaves of this run only: a measuring run of the area lays them out too, and registers nothing.
            let mut leaves: Vec<(Vec<bool>, Rect)> = Vec::new();
            let mut heights: Vec<(P, f32, [f32; 2])> = Vec::new();
            // In body-only mode what is revealed starts below the revealed bars that cover the body, not under them.
            let room = at.shell.as_ref().filter(|_| body_only).map(ShellCx::reveal_room);
            let groups = split.group_frames::<P>();
            let canvas = groups.iter().find(|(anchor, _)| at.over && stripless(anchor)).map(|(_, rect)| *rect);
            // A minimized row shows at its strip's height, but what is noted for it is the height it opens at: the
            // layout keeps that height, and closing or opening another row must not write the strip's height over it.
            let open_root = scene.layout.root.as_ref().and_then(opened);
            let open = open_root.as_ref().map(|root| crate::docking::tree::frames(root, split.rect, &scene.sizes, &rules, scene.rtl));
            let open_height =
                |path: &[bool]| open.as_ref().and_then(|open| open.groups.iter().find(|group| group.path == path)).map(|group| group.rect.height());
            for (anchor, rect) in groups {
                let Some(place) = scene.layout.place(&anchor) else { continue };
                let Some(node) = scene.layout.node_of(&place) else { continue };
                let limits = scene.height_limits(node);
                let noted = match (&place, node) {
                    (PanelPlace::Node(path), Node::Tabs { minimized: true, .. }) => open_height(path).unwrap_or(rect.height()),
                    _ => rect.height(),
                };
                heights.extend(tree_panels(node).into_iter().map(|panel| (panel.clone(), noted, limits)));
                if let PanelPlace::Node(path) = &place {
                    leaves.push((path.clone(), rect));
                    // A group over the canvas shows after it, as a dock over the canvas does.
                    if !stripless(&anchor) && canvas.is_some_and(|canvas| canvas.contains_rect(rect)) {
                        if let Some(rect) = room.map_or(Some(rect), |room| below_cover(rect, room))
                            && crate::runtime::measure::effect(ui.ctx(), "dock::over_report")
                        {
                            DockTargets::<P>::register_ground(&ctx, scene.dock, Ground::Panels, rect);
                            self.report.over.push(Over { path: path.clone(), rect, within: split.rect });
                        }
                        continue;
                    }
                }
                // An app may mark its canvas by its permissions alone (`Permissions::PROTECTED`).
                if stripless(&anchor) || scene.permissions(&anchor).is_protected() {
                    DockTargets::<P>::register_ground(&ctx, scene.dock, Ground::Open, rect);
                }
                self.leaf(ui, split, node, rect);
            }
            // With panels hidden the canvas has their room too, so the last heights of the whole tree stay noted.
            let panels = |layout: &Layout<P>| layout.root.as_ref().map(|root| tree_panels(root).into_iter().cloned().collect::<Vec<P>>());
            if crate::runtime::measure::effect(ui.ctx(), "dock::row_heights") {
                if panels(scene.layout) == panels(scene.unpruned) {
                    scene.workspace.note_row_heights(scene.dock.value(), split.rect.height(), scene.sizes.gap, heights);
                }
                if let Some(pass) = crate::runtime::frame::running(ui.ctx()) {
                    let host = WindowHost::of(ui.ctx());
                    scene.workspace.note_area_shown(scene.dock.value(), pass.viewport.0.value(), pass.frame_nr, |id| host.frame_of(id));
                }
            }
            let flow = Flow::new(split.rect, scene.rtl);
            let mut covered = Vec::new();
            let mut over = Vec::new();
            let grouped = leaves.len();
            for (edge, rect) in split.dock_frames() {
                // A dock the covering bars leave no room for does not show.
                let Some(rect) = room.map_or(Some(rect), |room| below_cover(rect, room)) else { continue };
                let Some(path) = scene.layout.dock_path(edge) else { continue };
                let Some(Node::Dock { columns, .. }) = scene.layout.root.as_ref().and_then(|root| node_at(root, &path)) else { continue };
                let revealing = dock_claim(edge).is_some();
                let start = edge == DockEdge::Start;
                // Over the canvas a revealed dock claims no width, and it keeps to the host's bounds all the same.
                let side = if start { RevealEdge::Start } else { RevealEdge::End };
                let over_revealed = at.over && !body_only && at.overlay_reveals && at.shell.as_ref().is_some_and(|shell| shell.edge_revealed(side));
                let bounded = revealing || over_revealed;
                let within =
                    if bounded { at.reveal_bounds[usize::from(!start)].filter(|room| room.is_positive()).unwrap_or(split.rect) } else { split.rect };
                let rect = if bounded { Rect::from_x_y_ranges(rect.x_range(), within.y_range()).intersect(within) } else { rect };
                // A revealed dock the host's bounds leave no room for does not show, not even outside its layer.
                if bounded && !rect.is_positive() {
                    continue;
                }
                leaves.push((path.clone(), rect));
                if let Some(shell) = at.shell.as_ref().filter(|shell| shell.revealed()) {
                    shell.reveal_rect(&ctx, side, rect);
                }
                if at.over {
                    // The area's edge bands run along the part of the groups the dock leaves bare.
                    // A dock that covers only a part of a group's height leaves the group's edge where it is, and
                    // cuts the bands there.
                    for (_, leaf) in &mut leaves[..grouped] {
                        let shown = room.map_or(*leaf, |room| leaf.intersect(room)).y_range();
                        if rect.y_range().contains(shown.min) && rect.y_range().contains(shown.max) {
                            *leaf = beside(*leaf, rect, start != scene.rtl);
                        }
                    }
                    over.push(rect);
                    DockTargets::<P>::register_ground(&ctx, scene.dock, Ground::Panels, rect);
                    // The area shows it once, from the pass's real run; a measuring run lays it out only.
                    if crate::runtime::measure::effect(ui.ctx(), "dock::over_report") {
                        self.report.over.push(Over { path: path.clone(), rect, within });
                    }
                    continue;
                }
                let (natural, cards) = at.geometry.dock(edge);
                let plan = DockPlan { edge, columns, rect, within, flow, open: at.open.clone(), natural, cards };
                if revealing {
                    // The revealed dock's spots go to a registry of their own, so a release over it cannot land on
                    // a canvas group it covers.
                    let layer = revealed_dock_registry(scene.dock, edge);
                    DockTargets::<P>::register_room(&ctx, layer, split.rect);
                    covered.push(rect);
                    self.revealing_dock = true;
                    let area_dock = std::mem::replace(&mut self.dock, layer);
                    RevealedDock::new(rect).id_salt(("edge dock", scene.dock, edge)).show(ui, |ui, body| {
                        self.take_revealed_drop(ui, edge, rect, at.shell.as_ref());
                        self.dock(ui, body, &plan);
                    });
                    self.dock = area_dock;
                    self.revealing_dock = false;
                } else {
                    self.dock(ui, split, &plan);
                }
            }
            if at.over {
                // A group a dock covers whole leaves the bands no part to run along.
                leaves.retain(|(_, leaf)| leaf.is_positive());
            }
            register_bands(scene, &ctx, at.room, &leaves, &over);
            // The area's spots under a revealed dock take no drop: the layer above them takes it, or nothing does.
            // The own spots of a dock over the canvas follow, where the area shows it.
            for rect in covered.into_iter().chain(over) {
                DockTargets::<P>::register(&ctx, scene.dock, DockSpot::Blocked, rect);
            }
        });
        self.report_dividers(area.output, (!bare).then_some(false));
    }

    /// The dividers of the groups that lie over the canvas ([`TreeAt::over`]), shown after those groups in `rect`, the
    /// tree's: the tree itself shows none there, where the groups would cover them.
    fn over_dividers(&mut self, ui: &mut Ui, rect: Rect, label: Label, frames: u128) {
        let scene = self.scene;
        let limits = |panel: &P| scene.spec(panel).limits;
        let dock_width = |columns: &[Column<P>]| scene.natural(columns).iter().map(|(width, _)| *width).sum::<f32>();
        let stripless = |panel: &P| scene.spec(panel).canvas;
        let rail_heights = |panel: &P| scene.spec(panel).rail_heights(&scene.sizes);
        let rules = FrameRules::new(&limits)
            .rail_heights(&rail_heights)
            .dock_width(&dock_width)
            .stripless(&stripless)
            .canvas(&stripless)
            .dock_gap(scene.sizes.dock_gap)
            .docks_over();
        if !scene.layout.root.as_ref().is_some_and(|root| rules.groups_over(root)) {
            return;
        }
        let host = self.panels;
        let source_key = |kind: &SourceKind<P>| host.borrow().source_key(kind);
        let source_hint = |kind: &SourceKind<P>| host.borrow().source_hint(kind);
        // A room of its own over the tree, so the two areas do not share the body's.
        let area = ui
            .scope_builder(UiBuilder::new().max_rect(rect), |ui| {
                in_room(ui, rect, |ui| {
                    let area = SplitArea::new(label, Bind::given(scene.layout.clone()), rules, frames);
                    area.source_key(&source_key).source_hint(&source_hint).hold_sizes(scene.holds_sizes()).show_at(ui, rect, |_, _| {})
                })
            })
            .inner;
        self.report_dividers(area.output, Some(true));
    }

    /// Reports the dividers a split area showed and what the pointer or the keys did to them. `over` is
    /// [`Report::dividers`].
    fn report_dividers(&mut self, area: SplitAreaOutput<P>, over: Option<bool>) {
        let splits = area.dividers.into_iter().map(|(path, rect, node)| DockSource::new(SourceKind::Divider(DividerKind::Split(path)), rect, node));
        self.report.sources.extend(splits);
        self.report.split = area.edit.events;
        self.report.dividers = over;
    }

    /// The root's target cannot see through the revealed layer, so take its spots on that layer.
    fn take_revealed_drop(&mut self, ui: &Ui, edge: DockEdge, rect: Rect, shell: Option<&ShellCx>) {
        if crate::runtime::measure::active(ui.ctx()) {
            return;
        }
        let scene = self.scene;
        let owner = scene.dock.with(("edge dock drop", edge));
        let zone = drag::DropZone::new(ui.layer_id(), rect);
        let layer = revealed_dock_registry(scene.dock, edge);
        let dropped = self.drops.with_target(ui.ctx(), layer, scene.sizes, shell, (scene.space, scene.origin), |target| {
            drag::zone_target::<GroupDrag<P>, _>(ui, owner, zone, target).or_else(|| drag::zone_target::<PanelDrag, _>(ui, owner, zone, target))
        });
        if let Some(dropped) = dropped {
            self.report.actions.push(dropped.into());
            cross_window::accept_cross_window(ui.ctx());
        }
    }

    /// Takes a drop over the flyout of `group`, which shows in `rect` on a layer of its own that the target of its dock or
    /// window cannot see through. The flyout has no drop spots, so the unit stays there as over any other panel of the dock,
    /// and with Ctrl or Cmd held it floats. It registers before the flyout's body, whose own targets win over it.
    fn take_flyout_drop(&mut self, ui: &Ui, group: &Group<P>, rect: Rect) {
        let ctx = ui.ctx();
        let Some(first) = group.panels.first().filter(|_| !crate::runtime::measure::active(ctx)) else { return };
        let scene = self.scene;
        let registry = scene.dock.with(("flyout drop", PanelKey::of(first)));
        DockTargets::<P>::register_room(ctx, registry, rect);
        let zone = drag::DropZone::new(ui.layer_id(), rect);
        let take = |target: &DockDropTarget<'_, P>| {
            drag::zone_target::<GroupDrag<P>, _>(ui, registry, zone, target).or_else(|| drag::zone_target::<PanelDrag, _>(ui, registry, zone, target))
        };
        let dropped = match scene.layout.floating.iter().find(|window| window.contains(first)) {
            Some(window) => {
                let policy = |panel: &P| scene.permissions(panel);
                let protected = |panel: &P| scene.permissions(panel).is_protected();
                let spec_of = |panel: &P| scene.spec(panel).clone();
                let shows_natively = |panels: &[P]| native::allowed(ctx, scene.config, panels.iter().map(|panel| scene.spec(panel)));
                let in_main = |at: Pos2, moved: Option<&Floating<P>>| in_main_window(ctx, at, moved);
                let mut target = DockDropTarget::new(ctx, registry, scene.layout, &policy);
                scene.set_up(&mut target);
                target.in_space = (ctx.viewport_id() != scene.viewport).then_some(&in_main);
                target.shows_natively = Some(&shows_natively);
                target.placing = Some(Placing::new(scene.sizes, &spec_of, &protected).window(window.id));
                take(&target)
            }
            // A docked flyout's drops follow the docked tree's target, which knows the panels the host hides.
            None => {
                let shell = Env::of(ui).get::<ShellEntry>().0;
                self.drops.with_target(ctx, registry, scene.sizes, shell.as_ref(), (scene.space, scene.origin), take)
            }
        };
        if let Some(dropped) = dropped {
            self.report.actions.push(dropped.into());
            cross_window::accept_cross_window(ctx);
        }
    }

    /// A key fed with what every column and the docked tree read of the area: the pruned layout, the dock their spots
    /// register in, the direction, the look and the host's requests.
    fn area_key(&self, open: Option<&P>) -> MemoKey {
        let scene = self.scene;
        let mut key = MemoKey::new();
        scene.view.key(&mut key);
        self.dock.key(&mut key);
        scene.rtl.key(&mut key);
        scene.auto_collapse.key(&mut key);
        key.feed_hash(scene.config);
        scene.holds_sizes().key(&mut key);
        scene.focus.map(PanelKey::of).key(&mut key);
        scene.current_panel.filter(|_| scene.config.current_outline).map(PanelKey::of).key(&mut key);
        scene.rail_footer.map(PanelKey::of).key(&mut key);
        open.map(PanelKey::of).key(&mut key);
        key
    }

    /// The key of `column` shown at `at` ([`Pass::area_key`], its size, any unshifted coordinates its splitters or open
    /// flyout read, and the versions of the panels it shows, a tab behind with its menu open among them, and of its
    /// first panel, whose menu its bar opens), or `None` where one of those panels has no version
    /// ([`DockPanels::content`]).
    fn column_key(&self, ctx: &Context, column: &Column<P>, at: &ColumnAt<P>) -> Option<u128> {
        let scene = self.scene;
        let open = at.open.as_ref().filter(|panel| column.iconic && column.panels().any(|held| held == *panel));
        let mut key = self.area_key(open);
        if column.iconic {
            // The column's record of an ended flyout goes once the value names another panel, also while the ended panel
            // is in another column.
            at.open.as_ref().map(PanelKey::of).key(&mut key);
        }
        at.cell.size().key(&mut key);
        let in_window = at.bar == ColumnBar::Window;
        if open.is_some() {
            // An open flyout places its popup from the column's rect inside `within` (`IconicColumn::flyout_plan`).
            at.cell.min.key(&mut key);
            at.within.key(&mut key);
        } else {
            // While AccessKit builds nodes, each splitter describes its screen coordinate and travel (`divider::describe`),
            // which `RecordShift` does not move: a docked column's inner edge (`Axis::X`) reads `cell.min.x` and its travel
            // ceiling in `within`, and stacked open groups' dividers (`Axis::Y`) read `cell.min.y`.
            if ctx.with_accesskit_parents(|_| ()).is_some() {
                if at.bar == ColumnBar::Own {
                    at.cell.min.x.key(&mut key);
                    self.feed_edge_ceiling(&mut key, column, at);
                }
                if !column.iconic && column.groups.iter().filter(|group| !group.minimized).count() >= 2 {
                    at.cell.min.y.key(&mut key);
                }
            }
            // An iconic column in flyout mode registers its closed popup anchors only while `within` leaves positive room
            // beside the column (`IconicColumn::overlay`).
            if column.iconic && (in_window || scene.config.iconic_mode == IconicMode::Flyouts) {
                let right = (at.edge == DockEdge::Start) != scene.rtl;
                let within = if at.within.is_positive() { at.within } else { crate::contract::overlay::layer_room(ctx) };
                let bounds =
                    if right { within.with_min_x(within.min.x.max(at.cell.right())) } else { within.with_max_x(within.max.x.min(at.cell.left())) };
                bounds.is_positive().key(&mut key);
            }
        }
        key.feed_hash(&(at.edge, at.bar, at.card, at.bare));
        at.beside.key(&mut key);
        // A window's column shows every group in its window, and an iconic column in its flyout; an expanded docked
        // column leaves a group shown apart to the area.
        let inline = self.revealing_dock || in_window || column.iconic;
        self.revealing_dock.key(&mut key);
        self.feed_column(ctx, &mut key, self.dock, column, [open, scene.rail_footer], inline)?;
        self.feed_menu(&mut key, column, in_window)?;
        Some(key.finish())
    }

    /// Feeds the room `within` leaves `column`'s inner-edge divider when that room lowers the divider's travel below the
    /// column's own maximum width (`DockColumn::edge_divider`, `IconicColumn::edge_divider`).
    fn feed_edge_ceiling(&self, key: &mut MemoKey, column: &Column<P>, at: &ColumnAt<P>) {
        let scene = self.scene;
        let spec = |panel: &P| scene.spec(panel).clone();
        let inset = at.card.map_or(0.0, |place| scene.sizes.inset(place));
        let most = if column.iconic {
            scene.sizes.iconic_bounds(column, &spec).1 + inset
        } else {
            let expanded = scene.sizes.shown_bounds(column, &spec).1 + inset;
            if scene.rail_beside(column) { expanded.max(scene.sizes.iconic_bounds(column, &spec).1) } else { expanded }
        };
        let room = at.within.width() - scene.sizes.least_pane;
        (room < most || !room.is_finite()).then_some(room).key(key);
    }

    /// The key of the docked tree shown at `at` ([`Pass::area_key`], its room, name, the shell's body mode and reveal,
    /// its frames' revision and the versions of every panel it shows), or `None` where one of those panels has no
    /// version.
    fn tree_key(&self, ctx: &Context, at: &TreeAt<P>) -> Option<u128> {
        let mut key = self.area_key(at.open.as_ref());
        let body_only = at.shell.as_ref().is_some_and(|shell| shell.body_mode() == BodyMode::Only);
        at.room.key(&mut key);
        at.label.key(&mut key);
        at.over.key(&mut key);
        body_only.key(&mut key);
        at.shell.as_ref().map(ShellCx::revealed).key(&mut key);
        at.shell.as_ref().filter(|_| body_only).map(ShellCx::reveal_room).key(&mut key);
        at.frames.key(&mut key);
        at.reveal_bounds.key(&mut key);
        [RevealEdge::Start, RevealEdge::End].map(|edge| at.shell.as_ref().is_some_and(|shell| shell.edge_revealed(edge))).key(&mut key);
        if let Some(root) = self.scene.layout.root.as_ref() {
            self.feed_node(ctx, &mut key, root, at.open.as_ref(), at.claim, at.over)?;
        }
        Some(key.finish())
    }

    /// Feeds the versions of the panels `node` shows: each group's shown panel and a tab behind with its menu open
    /// ([`Pass::feed_menu_behind`]), each section and each dock column's ([`Pass::feed_column`]). `None` where one has
    /// none. A group whose host view shows apart from the tree (`DockPanels::group_view_apart`) feeds only that it does:
    /// the tree shows nothing of it but the rect it reserves, which the arrangement and the room in the key hold.
    fn feed_node(&self, ctx: &Context, key: &mut MemoKey, node: &Node<P>, open: Option<&P>, claim: [Option<f32>; 2], over: bool) -> Option<()> {
        match node {
            Node::Split { first, second, .. } => {
                self.feed_node(ctx, key, first, open, claim, over)?;
                self.feed_node(ctx, key, second, open, claim, over)
            }
            Node::Tabs { panels, active, minimized, .. } => {
                key.feed_hash(minimized);
                let active = (*active).min(panels.len().saturating_sub(1));
                let apart = self.panels.borrow().group_view_apart(panels, active);
                // The placement is in the key, so a group that turns apart or back runs the tree that places it.
                key.feed_hash(&apart);
                if apart {
                    return Some(());
                }
                self.feed_versions(key, panels.get(active).into_iter())?;
                self.feed_menu_behind(ctx, key, self.dock, panels)
            }
            Node::Stack { entries, .. } => {
                for panel in entries.iter().map(|entry| &entry.panel) {
                    let apart = self.panels.borrow().group_view_apart(std::slice::from_ref(panel), 0);
                    key.feed_hash(&apart);
                    if !apart {
                        self.feed_versions(key, std::iter::once(panel))?;
                    }
                }
                Some(())
            }
            Node::Dock { side, columns, .. } => {
                // The tree only records the frame of a dock over the canvas (`Over`); `show_area` draws its columns.
                if over {
                    return Some(());
                }
                let layered = match side {
                    DockEdge::Start => claim[0].is_some(),
                    DockEdge::End => claim[1].is_some(),
                    _ => false,
                };
                // A revealed dock's groups register in the registry of its layer (`show_tree`).
                let dock = if layered { revealed_dock_registry(self.scene.dock, *side) } else { self.dock };
                for column in columns {
                    self.feed_column(ctx, key, dock, column, [open, self.scene.rail_footer], column.iconic || layered)?;
                    self.feed_menu(key, column, false)?;
                }
                Some(())
            }
            _ => None,
        }
    }

    /// Feeds what `column`, whose groups register in the dock `dock`, shows: for each group whether it shows apart
    /// from the tree (never in a column that shows every group `inline`: a window's, or an iconic one's flyout), then
    /// unless it does its shown panel's version and that of a tab behind with its menu open
    /// ([`Pass::feed_menu_behind`]), and the version of each of `extra` (the open flyout's, the rail footer's) that the
    /// column holds. During a dock drag it feeds the pass too for a column with an open flyout. `None` where one of those
    /// panels has no version.
    fn feed_column(&self, ctx: &Context, key: &mut MemoKey, dock: Id, column: &Column<P>, extra: [Option<&P>; 2], inline: bool) -> Option<()> {
        for group in &column.groups {
            let apart = !inline && self.apart(group);
            key.feed_hash(&apart);
            if !apart {
                self.feed_versions(key, group.active_panel().into_iter())?;
                self.feed_menu_behind(ctx, key, dock, &group.panels)?;
            }
        }
        let held = |panel: &P| column.panels().any(|held| held == panel);
        // The flyout takes drops in every pass of a drag ([`Pass::take_flyout_drop`]), and lies outside its column's cell.
        if column.iconic && extra[0].is_some_and(held) && dock_drag::<P>(ctx) {
            ctx.cumulative_pass_nr().key(key);
        }
        self.feed_versions(key, extra.into_iter().flatten().filter(|panel| held(panel)))
    }

    /// Feeds the version of the first panel of the docked `column`, whose rows and holds its bar's menu reads
    /// (`DockPanels::tab_rows`, `DockPanels::dock_command_enabled`) with `DockConfig::tab_context_menu`, whichever
    /// panel its first group shows; the menu opens from the bar and from an icon group's grip. A window's column has no
    /// such menu. `None` where the panel has no version.
    fn feed_menu(&self, key: &mut MemoKey, column: &Column<P>, in_window: bool) -> Option<()> {
        if in_window || !self.scene.config.tab_context_menu {
            return Some(());
        }
        self.feed_versions(key, column.panels().next().into_iter())
    }

    /// Feeds the version of the panel of `group` whose tab is behind the shown one and has its menu open in the dock
    /// `dock`, where there is one: the menu's rows read that panel (`behind_tab_menu_rows`). `None` where it has no
    /// version.
    fn feed_menu_behind(&self, ctx: &Context, key: &mut MemoKey, dock: Id, group: &[P]) -> Option<()> {
        let behind = group
            .first()
            .filter(|_| self.scene.config.tab_context_menu)
            .and_then(|panel| DockTargets::<P>::menu_behind(ctx, dock, PanelKey::of(panel)));
        self.feed_versions(key, behind.and_then(|behind| group.iter().find(|panel| PanelKey::of(*panel) == behind)).into_iter())
    }

    /// Whether the docked group `group` shows its host view apart from the tree (`DockPanels::group_view_apart`), asked
    /// with its selected tab clamped as `group` clamps it when it shows the group.
    fn apart(&self, group: &Group<P>) -> bool {
        self.panels.borrow().group_view_apart(&group.panels, group.active.min(group.panels.len().saturating_sub(1)))
    }

    /// Feeds the host's version of each of `panels` ([`DockPanels::content`]); `None` where one has none.
    fn feed_versions<'p>(&self, key: &mut MemoKey, panels: impl Iterator<Item = &'p P>) -> Option<()>
    where
        P: 'p,
    {
        for panel in panels {
            self.panels.borrow().content(panel)?.key(key);
        }
        Some(())
    }

    /// How far the report has grown, for [`Pass::drawn_since`].
    fn mark(&self) -> Mark {
        Mark {
            sources: self.report.sources.len(),
            shown: self.report.shown.len(),
            placed: self.report.placed.len(),
            apart: self.report.apart.len(),
            over: self.report.over.len(),
            drags: self.report.drags,
        }
    }

    /// What the report gained since `mark`, taken out of it: what a view's run drew.
    fn drawn_since(&mut self, mark: Mark) -> Drawn<P> {
        Drawn {
            sources: self.report.sources.split_off(mark.sources),
            shown: self.report.shown.split_off(mark.shown),
            placed: self.report.placed.split_off(mark.placed),
            apart: self.report.apart.split_off(mark.apart),
            over: self.report.over.split_off(mark.over),
            drags: std::mem::replace(&mut self.report.drags, mark.drags) - mark.drags,
        }
    }

    /// Adds what a view drew, by its run or its replay, to the report: in the pass's real run only. A measuring run's
    /// replay returns the kept real run's report, which the real run adds once.
    fn add_drawn(&mut self, ui: &Ui, drawn: Drawn<P>) {
        if !crate::runtime::measure::effect(ui.ctx(), "dock::drawn_report") {
            return;
        }
        self.report.sources.extend(drawn.sources);
        self.report.shown.extend(drawn.shown);
        self.report.placed.extend(drawn.placed);
        self.report.apart.extend(drawn.apart);
        self.report.over.extend(drawn.over);
        self.report.drags += drawn.drags;
    }

    /// The steps a resize `change` of the floating window of the stepped `column`, whose first panel is `first`, sets,
    /// and the window's rect at them: as wide as its steps and as tall as its chrome and its content at that width.
    /// `fitted` is the content's size under the chrome before the change, `chrome` the height above the window's body
    /// (`DockSizes::window_chrome`). A grip on the top or bottom edge sets the
    /// steps by height (the fewest whose content fits), any other grip by width (the most that fit); keyboard Size
    /// mode, which names no grip, by the side it changed. A resize by height keeps the steps of a column whose every
    /// group is minimized, which is as tall at any width. The body is never taller than `room`. The window keeps its
    /// place: a grip on the left keeps the right edge where it is and one on the top the bottom edge, so the window
    /// grows or shrinks that way. Returns the rect with the action that sets the steps, `None` while they stay. `None` for a column without steps.
    fn stepped_resize(
        &mut self,
        ui: &mut Ui,
        body: &mut BodyCx<'_>,
        column: &Column<P>,
        first: &P,
        change: &PlacementChange,
        (fitted, chrome, room): (Vec2, f32, f32),
    ) -> Option<(Rect, Option<Action<P>>)> {
        let scene = self.scene;
        let spec_of = |panel: &P| scene.spec(panel).clone();
        let (grid, steps) = scene.sizes.stepped(column, &spec_of)?;
        let by_height = match change.kind {
            PlacementKind::Size(grip) => matches!(grip, ResizeEdge::Top | ResizeEdge::Bottom),
            _ => (change.rect.width() - fitted.x).abs() <= 0.5,
        };
        let to = if !by_height {
            grid.steps_within(change.rect.width())
        } else if scene.sizes.minimized_height(column).is_some() {
            steps
        } else {
            let wanted = change.rect.height() - chrome;
            grid.steps_for_height(wanted, |width| self.stepped_height(ui, body, column, width, true).unwrap_or(0.0))
        };
        let set = (to != steps).then(|| Action::set_column_steps(first.clone(), to));
        let size = Vec2::new(grid.width(to), chrome + self.stepped_height(ui, body, column, grid.width(to), true).unwrap_or(0.0).min(room));
        Some((resized_at(change.rect, change.kind, size), set))
    }

    /// How the floating `window` of panels with `specs` shows ([`native::opening`]; `group` is its group's id and
    /// whether it continues a move), with its column's width and, for a column with steps ([`stepped`]), its content's
    /// height at that width; a column whose panels fit their content ([`Self::content_fit`]) takes its content's width
    /// and height. Such a column shows at its steps' width and its content's height under `chrome`, the
    /// chrome of an OS window (`DockSizes::window_chrome`), and opens at that size. One that opens taller than its
    /// monitor's work area wraps to the fewest steps whose content fits it ([`Self::wrap_to_room`]) and is placed at
    /// their size in the same pass, which may be the last before the window's place is recorded. Content that is still
    /// taller than the work area gets the height that the work area has under `chrome`. A window whose saved
    /// place the work area moved it from records the place it opens at. Any other column with an open group whose
    /// opening height would be below the minimum is fitted to its work area using the body `limits` and `chrome`
    /// ([`native::opening_within`]). The last value is the room that an open OS window's content was fitted to
    /// ([`Self::window_room`]), `None` where none was looked up.
    fn window_opening(
        &mut self,
        ui: &mut Ui,
        body: &mut BodyCx<'_>,
        window: &Floating<P>,
        specs: &[PanelSpec],
        group: (Id, bool),
        (chrome, limits): (f32, SizeLimits),
    ) -> (native::Opening, (f32, Option<f32>), Option<f32>) {
        let scene = self.scene;
        let ctx = ui.ctx().clone();
        let spec_of = |panel: &P| scene.spec(panel).clone();
        let width = scene.sizes.expanded_width(&window.column, &spec_of);
        let (width, content) = match self.stepped_height(ui, body, &window.column, width, true) {
            Some(content) => (width, Some(content)),
            None => self.content_fit(ui, body, &window.column, chrome).map_or((width, None), |fit| (fit.x, Some(fit.y))),
        };
        let shown = content.map(|content| Vec2::new(width, content + chrome));
        // A collapsed window is as tall as its icons, and one whose every group is minimized as their strips, whatever the
        // expanded height its place keeps.
        let expanded = !window.column.iconic && window.column.groups.iter().any(|group| !group.minimized);
        let opening = if shown.is_none() && expanded {
            native::opening_within(&ctx, scene.config, window, specs, group, limits.around(Vec2::new(0.0, chrome)))
        } else {
            native::opening(&ctx, scene.config, window, specs, group, shown)
        };
        let wrapped = window
            .panels()
            .next()
            .and_then(|first| self.wrap_to_room(ui, body, &window.column, first, shown.map(|shown| shown.y), (opening.room, chrome)));
        let (width, whole) = match wrapped {
            Some(width) => (width, self.stepped_height(ui, body, &window.column, width, true)),
            None => (width, content),
        };
        // An OS window is no taller than the work area of its monitor, also while it is open: what its content needs
        // more than that scrolls. A window that opens reads the monitor it opens on.
        let open = whole.is_some() && opening.spec.is_some() && opening.room.is_none();
        let live = open.then(|| self.window_room(&ctx, window, (group.0, true), chrome));
        let most = opening.spec.as_ref().and(opening.room).map(|room| (room - chrome).max(0.0)).or(live);
        let content = whole.map(|whole| most.map_or(whole, |most| whole.min(most)));
        let opening = if wrapped.is_some() || (opening.room.is_some() && content != whole) {
            // The window stays on the monitor whose work area it was made to fit.
            let fitted = content.map(|content| Vec2::new(width, content + chrome));
            native::rewrapped(&ctx, scene.config, window, specs, group, fitted, shown)
        } else {
            opening
        };
        // A saved place the work area moved the window from, or saved at another scale than the one it opens at, is
        // recorded as the place it opens at, at that scale, which it keeps.
        let saved = opening.room.and(window.native.as_ref()).filter(|saved| saved.position().is_some());
        if let (Some(saved), Some(scale)) = (saved, opening.scale) {
            let mut at_scale = window.clone();
            if let Some(native) = at_scale.native.as_mut() {
                native.scale = scale;
            }
            let moved = saved.position().is_some_and(|at| (Pos2::from(at) - opening.rect.min).length() > 0.5);
            if (moved || saved.scale != scale)
                && let Some(rect) = native::in_app(&ctx, opening.rect)
            {
                self.report.actions.extend(native::dropped(&ctx, &at_scale, rect).into_iter().map(Proposed::from));
            }
        }
        (opening, (width, content), live)
    }

    /// The size under the window's `chrome` of the floating `column` whose every panel fits its content
    /// ([`PanelSpec::float_fits_content`]): as wide as its widest group's content wants, and its groups' heights at
    /// that width, and at least its panels' least widths ([`PanelSpec::limits`]), at most the float area's size.
    /// `None` for any other column, a collapsed one, and one whose every group is minimized.
    fn content_fit(&mut self, ui: &mut Ui, body: &mut BodyCx<'_>, column: &Column<P>, chrome: f32) -> Option<Vec2> {
        let scene = self.scene;
        let fits = column.panels().all(|panel| scene.spec(panel).float_fits_content);
        if !fits || column.iconic || column.groups.iter().all(|group| group.minimized) {
            return None;
        }
        let mut width = column.panels().map(|panel| scene.spec(panel).limits.min.x).fold(0.0_f32, f32::max);
        for group in &column.groups {
            let named = named_by_window(scene.config, column);
            let look = Look {
                id: None,
                minimized: group.minimized,
                tabs_hidden: group.tabs_hidden,
                section: None,
                in_window: true,
                flyout: None,
                named,
                bare: false,
            };
            width = width.max(self.group(ui, body, &group.panels, group.active, look, GroupRun::Ideal)?);
        }
        let room = scene.bounds.size() - Vec2::new(0.0, chrome);
        let width = width.min(room.x);
        Some(Vec2::new(width, self.measure_groups(ui, body, column, width, true).min(room.y.max(0.0))))
    }

    /// Wraps the stepped `column`, whose first panel is `first`, to the fewest steps above its own whose content fits
    /// `room` (the most steps when none fits), the
    /// height of its monitor's work area ([`native::Opening::room`]), when its OS window opens `height` tall, more
    /// than `room`: the window's `chrome` (`DockSizes::window_chrome`) above its content. The width of the steps it
    /// wraps to. A column that fits keeps its steps, a wrap never lowers them, and without a height or a room nothing
    /// changes.
    fn wrap_to_room(
        &mut self,
        ui: &mut Ui,
        body: &mut BodyCx<'_>,
        column: &Column<P>,
        first: &P,
        height: Option<f32>,
        (room, chrome): (Option<f32>, f32),
    ) -> Option<f32> {
        let scene = self.scene;
        let spec_of = |panel: &P| scene.spec(panel).clone();
        let (Some(height), Some(room)) = (height, room) else { return None };
        let (grid, steps) = scene.sizes.stepped(column, &spec_of).filter(|_| height > room + 0.5)?;
        let to = grid.steps_above_for_height(steps, room - chrome, |width| self.stepped_height(ui, body, column, width, true).unwrap_or(0.0));
        (to > steps).then(|| {
            self.report.actions.push(Action::set_column_steps(first.clone(), to).into());
            grid.width(to)
        })
    }

    /// The height of the groups of an expanded stepped column ([`stepped`]) measured at `width`, the width of its
    /// steps: what the column shows under its bar. `None` for any other column.
    ///
    /// Where every panel the column shows has a version ([`DockPanels::content`]), the height is kept per column and
    /// measured again only when its key ([`Pass::stepped_key`]) changes: a version, the arrangement, the width, the
    /// scope, or a memoized column that ran in an earlier pass. A floating stepped window at rest then does not lay out
    /// its groups to size itself each pass. A column that shows a panel without a version, or a panel that is the app's own
    /// egui code (`PanelSpec::host_body`), is measured every pass.
    fn stepped_height(&mut self, ui: &mut Ui, body: &mut BodyCx<'_>, column: &Column<P>, width: f32, in_window: bool) -> Option<f32> {
        let scene = self.scene;
        let spec = |panel: &P| scene.spec(panel).clone();
        if column.iconic || scene.sizes.stepped(column, &spec).is_none() {
            return None;
        }
        let (Some(key), Some(first)) = (self.stepped_key(ui, column, width, in_window), column.panels().next()) else {
            return Some(self.measure_groups(ui, body, column, width, in_window));
        };
        let ctx = ui.ctx().clone();
        let id = scene.dock.with(("stepped height", PanelKey::of(first)));
        let mut measured = false;
        let height = *derived(&ctx, id, &key, || {
            measured = true;
            self.measure_groups(ui, body, column, width, in_window)
        });
        // Each group's measure takes one child `Ui` of `ui` ([`Pass::group`]); a kept height skips as many auto ids, so
        // the ids of what `ui` shows next are the same whether the groups were measured or not.
        if !measured {
            ui.skip_ahead_auto_ids(column.groups.iter().filter(|group| !group.panels.is_empty()).count());
        }
        Some(height)
    }

    /// The sum of the heights of `column`'s groups measured at `width` ([`GroupAt::Measure`]), and at least the height
    /// of its groups at their least heights (`stacked_height`), which the column lays them out at and scrolls them
    /// under in a shorter body. A window's body is as tall as this, so there the height saved for the last group counts
    /// too (`stacked_saved_height`). A rail alone in a compact window ([`Pass::bare_rail`]) fills the body and keeps none,
    /// and neither does a minimized group that the window's title row names ([`named_by_window`]), which shows nothing.
    fn measure_groups(&mut self, ui: &mut Ui, body: &mut BodyCx<'_>, column: &Column<P>, width: f32, in_window: bool) -> f32 {
        let scene = self.scene;
        let spec = |panel: &P| scene.spec(panel).clone();
        let named = in_window && named_by_window(self.scene.config, column);
        if named && column.groups.iter().all(|group| group.minimized) {
            // The group's measure would take one child `Ui`, as `stepped_height` counts, so the ids of what `ui` shows
            // next are the same while the group is open and while it is minimized.
            ui.skip_ahead_auto_ids(1);
            return 0.0;
        }
        let bare = in_window && self.bare_rail(ui, column, width);
        let mut height = 0.0;
        for group in &column.groups {
            let look =
                Look { id: None, minimized: group.minimized, tabs_hidden: group.tabs_hidden, section: None, in_window, flyout: None, named, bare };
            height += self.group(ui, body, &group.panels, group.active, look, GroupAt::Measure(width)).unwrap_or(0.0);
        }
        if bare {
            return height;
        }
        height.max(if in_window {
            stacked_saved_height(&laid_in_window(scene.config, column), &spec, &scene.sizes)
        } else {
            stacked_height(column, &spec, &scene.sizes)
        })
    }

    /// Whether the floating window of `column`, `width` wide, shows a tool rail alone in a compact window whose band
    /// holds the grip mark: the column is stepped ([`DockSizes::stepped`]), so the window fits its body to the rail's
    /// rows, its only group is open and shows a panel with a grid, every panel of the column asks for a compact window
    /// (`PanelSpec::compact_window`), the window's title row is not a grip (`DockConfig::floating_grip`), and the band
    /// has room for the mark beside Close and the double arrow (`FloatingGroup::compact_band_holds_grip`). The band is
    /// then the rail's grip: the rail shows no grip strip of its own and fills the window's body. A rail in a band too
    /// narrow for the mark keeps its grip strip.
    fn bare_rail(&self, ui: &Ui, column: &Column<P>, width: f32) -> bool {
        let scene = self.scene;
        let spec = |panel: &P| scene.spec(panel).clone();
        let [group] = column.groups.as_slice() else { return false };
        let active = scene.focus.filter(|panel| group.panels.contains(panel)).or_else(|| group.active_panel());
        let closes = scene.config.close_button && column.panels().all(|panel| scene.permissions(panel).closable);
        !column.iconic
            && !group.minimized
            && !scene.config.floating_grip
            && active.is_some_and(|panel| scene.spec(panel).grid.is_some())
            && column.panels().all(|panel| scene.spec(panel).compact_window)
            && scene.sizes.stepped(column, &spec).is_some()
            && FloatingGroup::compact_band_holds_grip(ui, width, usize::from(closes), self.arrow_of(column) != ColumnArrow::Fixed)
    }

    /// The key of the height of the stepped `column` measured at `width` ([`Pass::stepped_height`]): the area's
    /// ([`Pass::area_key`]), the dock's sizes, the width, the scale, the column's own runs
    /// ([`AreaMemory::column_runs`]), what the scope hands down ([`Env::inherited_key`]), the column's groups and what
    /// it shows ([`Pass::feed_column`]: whether each group shows apart, and the versions of the panels it shows). `None` where one of those panels has no version ([`DockPanels::content`]), where
    /// the active panel of one of its groups is the app's own egui code (`PanelSpec::host_body`: its measure takes the style of the `Ui` the
    /// area was shown in, which no key follows), or where the scope holds an input a key cannot follow.
    fn stepped_key(&self, ui: &Ui, column: &Column<P>, width: f32, in_window: bool) -> Option<u128> {
        let scene = self.scene;
        if column.groups.iter().filter_map(Group::active_panel).any(|panel| scene.host_body(panel)) {
            return None;
        }
        let mut key = self.area_key(None);
        scene.sizes.key(&mut key);
        let runs = column.panels().next().and_then(|first| scene.column_runs.get(&PanelKey::of(first)));
        key.feed_hash(&(width.to_bits(), in_window, ui.ctx().pixels_per_point().to_bits(), runs));
        key.feed_hash(&Env::of(ui).inherited_key(ui.ctx())?);
        for group in &column.groups {
            let panels: Vec<PanelKey> = group.panels.iter().map(PanelKey::of).collect();
            key.feed_hash(&(panels, group.active, group.minimized));
        }
        self.feed_column(ui.ctx(), &mut key, self.dock, column, [None, scene.rail_footer], in_window)?;
        Some(key.finish())
    }

    /// What the double arrow of `column` does ([`ColumnArrow::of`]): it names the arrow and decides what a click asks
    /// for. A lock that holds the sizes leaves no arrow that switches the column's steps, which are its width.
    fn arrow_of(&self, column: &Column<P>) -> ColumnArrow {
        let scene = self.scene;
        let spec = |panel: &P| scene.spec(panel).clone();
        match ColumnArrow::of(column, &scene.sizes, &spec, column.panels().all(|panel| scene.permissions(panel).collapses)) {
            ColumnArrow::Steps(_) if scene.holds_sizes() => ColumnArrow::Fixed,
            arrow => arrow,
        }
    }

    /// The limits of the body of the floating `window`, whose first panel is `anchor`, for panels with `specs`. Its width
    /// keeps the first panel's limits and the least width of every panel sized by its content. Its height holds each of
    /// its groups under its strip ([`column_height_limits`]).
    fn window_limits(&self, window: &Floating<P>, anchor: &P, specs: &[PanelSpec]) -> SizeLimits {
        let scene = self.scene;
        // Every panel shares the window's width, including inactive tabs and later groups. Keep the anchor's
        // width limits, raising its width floor for content-sized panels just as the model raises each spec.
        // A fitted stepped column still takes its steps' width instead of these limits.
        let mut limits = specs
            .iter()
            .filter(|spec| spec.least_width_from_content && !spec.host_body)
            .fold(scene.spec(anchor).clone(), |limits, spec| at_least_wide(limits, spec.limits.min.x))
            .limits;
        let spec_of = |panel: &P| scene.spec(panel).clone();
        let [least, most] = column_height_limits(&laid_in_window(scene.config, &window.column), &spec_of, &scene.sizes);
        limits.min.y = least;
        // The window has a most height or a most width where either one has a bound.
        let widest = limits.max.map(|max| max.x);
        limits.max =
            (widest.is_some() || most.is_finite()).then(|| Vec2::new(widest.unwrap_or(SizeLimits::BOUND), most.min(SizeLimits::BOUND).max(least)));
        limits
    }

    /// The most height that the body of the floating `window` of the group `group` has room for under `chrome`: in the
    /// float area, or for an OS window (`os_window`) in the work area of its monitor. [`SizeLimits::BOUND`] where the
    /// height of that area is not known.
    fn window_room(&self, ctx: &Context, window: &Floating<P>, (group, os_window): (Id, bool), chrome: f32) -> f32 {
        let bounds = self.scene.bounds;
        let room = if os_window { native::work_height(ctx, window, group) } else { bounds.is_positive().then(|| bounds.height()) };
        room.map_or(SizeLimits::BOUND, |room| (room - chrome).max(0.0))
    }

    /// The shape of a window's `column` kept to `edge`, with its double arrow: collapsed to its icons, as wide as its
    /// steps (`width`) and as tall as their `content`, its minimized groups' strips, or expanded. A window whose title
    /// row names its panel ([`named_by_window`]) has no strip, so its minimized group leaves the title row alone.
    fn window_shape(&self, ui: &Ui, column: &Column<P>, edge: DockEdge, width: f32, content: Option<f32>) -> WindowColumn {
        let scene = self.scene;
        let spec_of = |panel: &P| scene.spec(panel).clone();
        let shape = if column.iconic {
            let size = Vec2::new(scene.sizes.width(column, &spec_of), IconicSizes::of_scope(ui).icons_height(column));
            WindowColumn::collapsed(edge, size, scene.sizes.iconic_bounds(column, &spec_of))
        } else if let Some(content) = content {
            WindowColumn::fitted(edge, Vec2::new(width, content))
        } else if let Some(strips) = scene.sizes.minimized_height(column) {
            WindowColumn::minimized(edge, if named_by_window(scene.config, column) { 0.0 } else { strips })
        } else {
            WindowColumn::expanded(edge)
        };
        shape.arrow(self.arrow_of(column))
    }

    /// What a click on the double arrow of `column`, whose first panel is `first`, asks for when it reports
    /// `iconic`: the steps it switches to, or the collapse or expansion of the column; nothing for a column with no
    /// double arrow, whose bar's double click reports the same.
    fn arrow(&self, column: &Column<P>, first: &P, iconic: bool) -> Option<Action<P>> {
        match self.arrow_of(column) {
            ColumnArrow::Fixed => None,
            arrow => Some(match arrow.switched_steps() {
                Some(steps) => Action::set_column_steps(first.clone(), steps),
                None => Action::set_iconic(first.clone(), iconic),
            }),
        }
    }

    /// One column, docked or floating: its icons and their flyouts while it is collapsed, else its stacked groups,
    /// each group shown by `group_of`. What the user did on it becomes actions.
    fn column(&mut self, ui: &mut Ui, name: &Label, column: &Column<P>, at: ColumnAt<P>, placement_id: Id) {
        let scene = self.scene;
        let spec = |panel: &P| scene.spec(panel).clone();
        let dock = self.dock;
        let ColumnAt { mut cell, edge, bar, within, open, card, bare, mut beside } = at;
        let in_window = bar == ColumnBar::Window;
        if in_window {
            DockTargets::<P>::register_room(ui.ctx(), dock, cell);
            // The window's title row is the column's bar. It is registered here, not by the column, whose view cuts it off
            // while the groups scroll.
            if let Some(first) = column.panels().next() {
                let title = Rect::from_x_y_ranges(cell.x_range(), (cell.top() - scene.sizes.window_chrome(true))..=cell.top());
                DockTargets::<P>::register_in(ui.ctx(), dock, DockSpot::group(first.clone(), DockSide::Top), title, cell);
            }
        }
        let opens = if edge == DockEdge::Start { Side::End } else { Side::Start };
        // Only a docked column's icons are a rail; a floating window's open flyouts, which stand in the windows' order.
        let mode = if in_window { IconicMode::Flyouts } else { scene.config.iconic_mode };
        // The width the user gives a column by its inner edge leaves out its card's inset.
        let inset = card.map_or(0.0, |place| scene.sizes.inset(place));
        let words = Env::of(ui).words::<MenuWords>();
        let panels = self.panels;
        let icon_rows = |panel: &P| icon_menu_rows(scene, &**panels.borrow(), &words, panel);
        let icon_runs = |panel: &P, command: DockCommands| panels.borrow().dock_command_enabled(panel, command);
        // With the tab menu on, an icon's menu ends with the host's tab rows, as the tab's menu does.
        let icon_after = |panel: &P| panels.borrow_mut().tab_rows(panel);
        // The menu of the column's own bar ends with them too. It is no panel's, so they are the first panel's, on which
        // the bar's own rows run.
        let column_after = || column.panels().next().map_or_else(Vec::new, |first| panels.borrow_mut().tab_rows(first));
        // The dock commands among them read the first panel's states, as in its group's scope.
        let (names, command_words) = (Env::of(ui).get::<DockCommandNames>(), Env::of(ui).words::<DockCommandWords>());
        let column_states = || {
            let Some(first) = column.panels().next() else { return Vec::new() };
            let mut states = menu_states(scene, &**panels.borrow(), first);
            names.retitle(&mut states, &command_words);
            states
        };
        let mut icons = |cell: Rect, open: Option<P>, card: Option<CardInset>, beside: ColumnsBeside| {
            let footer = scene.rail_footer.filter(|panel| mode == IconicMode::Rail && column.panels().any(|item| item == *panel));
            let pass = RefCell::new(&mut *self);
            let draw = |ui: &mut Ui, rect: Rect, open: Option<P>| {
                let collapsed = Cell::new(false);
                let open = Bind::given(open);
                // A rail opens no flyout, so it asks nothing of the host's check.
                let flyout_check = scene.flyout_check.as_ref().filter(|_| column.iconic && mode == IconicMode::Flyouts);
                let open = match flyout_check {
                    Some(check) => open.check_with(check, |check, open| check.validity(open)),
                    None => open,
                };
                let shown = IconicColumn::new(name.clone(), dock, column, open, &spec)
                    .beside(beside)
                    .id(iconic_id(placement_id))
                    .edge(edge)
                    .opens(opens)
                    .bar(bar)
                    .within(within)
                    .auto_collapse(scene.auto_collapse)
                    .mode(mode)
                    .tab_look(scene.config.tab_look)
                    .framed(scene.config.flush_docks && !in_window)
                    .pointer_keeps_focus(scene.config.flyout_pointer_keeps_focus)
                    .hold_sizes(scene.holds_sizes())
                    .icon_menu(&icon_rows)
                    .icon_command_enabled(&icon_runs)
                    .collapse_pressed(&collapsed);
                let shown = if scene.config.tab_context_menu { shown.icon_menu_after(&icon_after) } else { shown };
                let shown = if scene.config.tab_context_menu && !in_window {
                    shown.column_menu_after(&column_after).column_menu_command_states(&column_states)
                } else {
                    shown
                };
                // The rail look is a docked rail's, as `framed` and the rail mode are: a floating window's icons keep
                // the look around the dock.
                let shown = match scene.config.rail_active_look.filter(|_| !in_window) {
                    Some(look) => shown.active_look(look),
                    None => shown,
                };
                let shown = match card {
                    Some(place) => shown.card(place),
                    None => shown,
                };
                shown.show_flyouts_at(ui, rect, |group, at, ui, body| {
                    let mut pass = pass.borrow_mut();
                    if let GroupAt::Show(rect) = at {
                        pass.take_flyout_drop(ui, group, rect);
                    }
                    let height = pass.group_of(ui, body, group, at, in_window, Some(edge));
                    if std::mem::take(&mut pass.flyout_collapsed) {
                        collapsed.set(true);
                    }
                    height
                })
            };
            let icons = IconicSizes::of_scope(ui).icons_height(column);
            let shown = match footer {
                Some(panel) => {
                    let shown = Panel::new(name.clone()).id(dock.with(("rail footer", panel))).pad(Pad::None).footer(|ui, _| {
                        // Compact rail controls leave room for the scrolling panel icons in short windows.
                        Stack::new().fill_width().gap(Gap::None).show(ui, |ui, body| {
                            scene.hosted(panel, HostPart::RailFooter, ui, |ui| pass.borrow_mut().panels.borrow_mut().rail_footer(panel, ui, body))
                        });
                    });
                    (shown, icons + scene.sizes.bar)
                }
                None => {
                    let bar_height = if bar == ColumnBar::Own { scene.sizes.bar } else { 0.0 };
                    let height = icons + bar_height + card.map_or(0.0, |_| 2.0 * scene.sizes.card);
                    if height <= cell.height() {
                        return Some(draw(ui, cell, open));
                    }
                    // Icons taller than the column scroll, so every panel's icon stays reachable in a short window.
                    (Panel::new(name.clone()).id(placement_id.with("icon scroll")).pad(Pad::None), height)
                }
            };
            let (shown, height) = shown;
            shown
                .show_at(ui, cell, |ui, _| {
                    // design: allow[contract/allocate](the column lays its icons out in a rect of their own: the panel body claims their height and scrolls it, and a host's footer sits under them)
                    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), egui::Sense::hover());
                    draw(ui, rect, open.clone())
                })
                .inner
        };
        let work = if column.iconic {
            let Some(output) = icons(cell, open, card, beside) else { return };
            self.report.drags += usize::from(output.dragging);
            self.report.canceled = self.report.canceled.or(output.canceled);
            self.report.flyout.extend(output.edit.events);
            self.rail_work(output.front);
            let width = output.width.map(|width| width - inset);
            ColumnWork {
                iconic: output.iconic,
                picked: output.picked,
                after_picked: output.after_picked,
                after_commands: output.after_commands,
                icon_picked: output.icon_picked,
                resized: Vec::new(),
                width,
                flyout: output.flyout,
            }
        } else {
            if !in_window && scene.rail_beside(column) {
                // The rail keeps to the dock's window edge and the expanded column shows inward of it.
                let rail = scene.sizes.iconic_width(column, &spec).min(cell.width());
                let at_left = (edge == DockEdge::Start) != scene.rtl;
                let (rail_cell, rest) = if at_left {
                    (cell.with_max_x(cell.left() + rail), cell.with_min_x(cell.left() + rail))
                } else {
                    (cell.with_min_x(cell.right() - rail), cell.with_max_x(cell.right() - rail))
                };
                cell = rest;
                // The rail stands square at the window edge; the expanded column's card is inward of it.
                let mut beside_rail = beside;
                if edge == DockEdge::Start {
                    (beside_rail.end, beside.start) = (ColumnBeside::OwnPart, ColumnBeside::OwnPart);
                } else {
                    (beside_rail.start, beside.end) = (ColumnBeside::OwnPart, ColumnBeside::OwnPart);
                }
                let Some(output) = icons(rail_cell, None, None, beside_rail) else { return };
                self.report.drags += usize::from(output.dragging);
                self.report.canceled = self.report.canceled.or(output.canceled);
                self.rail_work(output.front);
                // The rail's inner edge sets its own width, not the expanded column's.
                let work = ColumnWork {
                    iconic: output.iconic,
                    picked: output.picked,
                    after_picked: output.after_picked,
                    after_commands: output.after_commands,
                    icon_picked: output.icon_picked,
                    resized: Vec::new(),
                    width: None,
                    flyout: None,
                };
                self.column_work(column, work);
                if let (Some(width), Some(first)) = (output.width, column.groups.first().and_then(|group| group.panels.first())) {
                    self.report.resizes.push(Action::resize_iconic(first.clone(), Some(width)));
                }
            }
            // The column's dividers carry the host's keys, which the column asks for each divider it reports.
            let host = self.panels;
            let source_key = |kind: &SourceKind<P>| host.borrow().source_key(kind);
            let source_hint = |kind: &SourceKind<P>| host.borrow().source_hint(kind);
            let arrow = self.arrow_of(column);
            let column_id = placement_id.with("expanded column");
            let named = in_window && named_by_window(scene.config, column);
            let laid = if in_window { laid_in_window(scene.config, column) } else { Cow::Borrowed(column) };
            let column = laid.as_ref();
            // A tool rail alone in a compact window fills the window's body, which is as tall as the rail's rows: it
            // keeps no group's least height there and never scrolls.
            let show = |ui: &mut Ui, rect: Rect, scrolling: bool, column: &Column<P>, pass: &mut Self| {
                let fill = bare.then_some(rect);
                let shown = DockColumn::new(name.clone(), dock, column, &spec)
                    .id(column_id)
                    .saved_height_floors(scrolling)
                    .view_height(cell.height())
                    .source_key(&source_key)
                    .source_hint(&source_hint)
                    .edge(edge)
                    .bar(bar)
                    .arrow(arrow)
                    .within(within)
                    .beside(beside)
                    .auto_collapse(scene.auto_collapse)
                    .tab_look(scene.config.tab_look)
                    .hold_sizes(scene.holds_sizes());
                let shown = if scene.config.tab_context_menu && !in_window {
                    shown.column_menu_after(&column_after).column_menu_command_states(&column_states)
                } else {
                    shown
                };
                let shown = match card {
                    Some(place) => shown.card(place),
                    None => shown,
                };
                shown.show_groups_at(ui, rect, |group, at, ui, body| {
                    // Measuring and replay may invoke this callback again, so the position comes from the layout.
                    let index = column.groups.iter().position(|candidate| std::ptr::eq(candidate, group));
                    let look = Look {
                        id: Some(column_id.with(("group", index))),
                        minimized: group.minimized,
                        tabs_hidden: group.tabs_hidden,
                        section: None,
                        in_window,
                        flyout: None,
                        named,
                        bare,
                    };
                    pass.group(ui, body, &group.panels, group.active, look, GroupAt::Show(fill.unwrap_or(at)));
                })
            };
            let bar_height = if bar == ColumnBar::Own { scene.sizes.bar } else { 0.0 };
            let insets = card.map_or(0.0, |_| 2.0 * scene.sizes.card);
            let around = bar_height + insets;
            let least_of = |column: &Column<P>| if bare { cell.height() } else { stacked_height(column, &spec, &scene.sizes) + around };
            // A drag of the divider above the last group makes a scrolling column shorter, which at the end of its
            // scroll would move the divider away from the pointer: the column gets no shorter until the release. It keeps
            // its height in the pass of the release too, which can bring the drag's last move and saves the heights of
            // `Divided`.
            let ctx = ui.ctx().clone();
            let shows = |divided: &&Divided<P>| divided.column == column_id && divided.generation == scene.generation;
            let divided = Facts::<Divided<P>>::with_last_pass(&ctx, |facts| facts.iter().find(shows).cloned());
            // The column with the groups that the drag shows shorter than their saved heights at the heights they show at.
            let shorter = divided.as_ref().map(|divided| DividedGroup::shorter_applied(column, &divided.shown));
            let standing = shorter.as_ref().unwrap_or(column);
            let least = least_of(standing);
            let height = divided.as_ref().map_or(least, |divided| divided.height.max(least));
            let was_tight = divided.as_ref().filter(|divided| divided.tight);
            let saved = was_tight.map_or_else(|| stacked_saved_height(column, &spec, &scene.sizes), |divided| divided.saved);
            // Whether the last group shows shorter than the height saved for it, under the other groups as the drag shows
            // them.
            let last_shortened = column_scrolls(stacked_saved_height(standing, &spec, &scene.sizes) + around, cell.height());
            let was_tight = was_tight.is_some();
            let scrolls = column_scrolls(height, cell.height());
            // The window grew past the height the drag holds, or the column did not scroll when it began: the groups whose
            // heights are not the saved ones keep those the drag showed, and only the release saves them.
            let held = divided.as_ref().filter(|_| !scrolls).map(|divided| DividedGroup::applied(column, divided.shown.iter()));
            let mut output = if !scrolls {
                show(ui, cell, false, held.as_ref().unwrap_or(column), self)
            } else {
                // Groups whose least heights are taller than the column scroll, so each group keeps its minimum and
                // every group stays reachable in a short window.
                let shown = Panel::new(name.clone()).id(placement_id.with("group scroll")).pad(Pad::None).show_at(ui, cell, |ui, _| {
                    // design: allow[contract/allocate](the column lays its groups out in a rect of their own: the panel body claims their least heights and scrolls them)
                    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), egui::Sense::hover());
                    // The groups take drops and the pointer only where the view shows them.
                    let outer = self.scroll_clip.replace(ui.clip_rect());
                    DockTargets::<P>::register_clip(ui.ctx(), dock, self.scroll_clip);
                    let output = show(ui, rect, true, standing, self);
                    DockTargets::<P>::register_clip(ui.ctx(), dock, outer);
                    self.scroll_clip = outer;
                    output
                });
                let Some(output) = shown.inner else { return };
                output
            };
            self.report.drags += usize::from(output.dragged.is_some());
            self.report.canceled = self.report.canceled.or(output.canceled);
            // The drag's own press: another button held beside it neither keeps the drag going nor makes a key's move one.
            let dragging = matches!(output.dragged, Some(DividerKind::Groups(_)));
            if crate::runtime::measure::effect(&ctx, "dock::divided_height") {
                // The column with the heights the user gave its groups this pass.
                let mut moved = column.clone();
                for group in &mut moved.groups {
                    if let Some((_, height)) = output.resized.iter().find(|(panel, _)| group.panels.first() == Some(panel)) {
                        group.height = Some(*height);
                    }
                }
                // The saved heights are taller than the column, which shows its last group shorter than the height saved for
                // it instead of scrolling. A move there saves the height that group shows.
                let shortened = !scrolls && !output.resized.is_empty() && last_shortened;
                // The column drew its held heights as saved ones, so it reports only the groups that show at another height:
                // the drag's record has the others, also when a key moves a divider in the pass of the release.
                let holding = held.is_some();
                let scrolled = scrolls || divided.as_ref().is_some_and(|divided| divided.height > 0.0);
                let tight = scrolls || shortened || was_tight;
                // A group whose height is not the saved one shares the room anew once the move saves the heights around it, so
                // a move is held wherever the column shows one. A group the move resized keeps the height it got.
                let dividing = output.dividing.take().filter(|heights| tight || holding || !heights.is_empty());
                let shown = dividing.map(|heights| {
                    let mut shown = divided.as_ref().map_or_else(Vec::new, |divided| divided.shown.clone());
                    // A scrolling column drew only the shorter groups at the heights they show at, and reports the others.
                    if scrolls {
                        shown.retain(|shown| shown.is_shorter() && column.groups.iter().any(|group| shown.matches(group)));
                    }
                    // A window resized during the drag gives the groups other heights than the record has.
                    DividedGroup::merge(&mut shown, column, heights);
                    shown.retain(|group| output.resized.iter().all(|(resized, _)| *resized != group.panel));
                    shown
                });
                let moves = !output.resized.is_empty() || divided.as_ref().is_some_and(|divided| divided.moves);
                // The pass of the release kept what the drag held: the next one lets the column take its own.
                if divided.is_some() && !dragging {
                    crate::runtime::frame::request_repaint(&ctx);
                }
                let ended = match shown {
                    Some(shown) if dragging => {
                        let generation = scene.generation;
                        let height = if scrolled { height } else { 0.0 };
                        Facts::register(&ctx, Divided { column: column_id, generation, height, tight, moves, saved, shown });
                        None
                    }
                    // A key moved the divider, which is a whole move of its own, or the drag's last move came with its
                    // release.
                    Some(shown) => Some(shown),
                    None => divided.map(|divided| divided.shown),
                };
                // A drag along the divider in a column with room for its groups moved nothing, so it saves nothing, and a
                // canceled drag keeps nothing it showed.
                let ended = ended.filter(|_| (tight || moves) && output.canceled.is_none());
                // The move ended. Where the groups fit, those whose heights are not the saved ones would share the free room
                // anew. The heights of those that would change are saved, so they and the divider stay where the move showed
                // them. A saved height changes how the others share the room, so the groups are laid out again after each.
                // One that would make the column scroll, as in a window made shorter meanwhile, is not saved. A group that
                // got a height, was minimized or left the column since keeps what it has, and so does one that is now the
                // last open group. The groups that show shorter than their saved heights come first: one is saved also where
                // its saved height would make the column scroll.
                let fits = |moved: &Column<P>, shown: &[DividedGroup<P>]| {
                    !column_scrolls(least_of(&DividedGroup::shorter_applied(moved, shown)), cell.height())
                };
                if let Some(mut shown) = ended.filter(|shown| fits(&moved, shown)) {
                    shown.sort_by_key(|shown| !shown.is_shorter());
                    let body = cell.with_max_y(cell.bottom() - insets);
                    let filling = moved.groups.iter().rposition(|group| !group.minimized).unwrap_or(0);
                    loop {
                        let next = group_rects(&moved, &spec, body, bar, &scene.sizes);
                        let overflows = column_scrolls(least_of(&moved), cell.height());
                        let changed = shown.iter().enumerate().find_map(|(index, shown)| {
                            let at = moved.groups[..filling].iter().position(|group| !group.minimized && shown.matches(group))?;
                            let changes = (next.get(at)?.height() - shown.height).abs() > 0.1;
                            (changes || (overflows && shown.is_shorter())).then_some((index, at))
                        });
                        let Some((index, at)) = changed else { break };
                        // Each group is saved once, so the loop ends also where the layout gives one more than it showed.
                        let group = shown.remove(index);
                        moved.groups[at].height = Some(group.height);
                        if !fits(&moved, &shown) {
                            moved.groups[at].height = group.saved;
                            break;
                        }
                        output.resized.push((group.panel, group.height));
                    }
                }
                // A window that fits its content (`content_fit`, `stepped_height`) is as tall as its groups' saved heights,
                // so its last group gives and takes what the move gave the others: the window keeps the height it had when
                // the move began, and grows only once the last group is at its minimum. In an area too low for that height
                // the last group shows shorter than its saved height without a scroll too, and the height it shows at is
                // not the one to save.
                let sized_to_groups = || column.panels().all(|panel| spec(panel).float_fits_content) || scene.sizes.stepped(column, &spec).is_some();
                if in_window
                    && (scrolls || was_tight || last_shortened)
                    && !output.resized.is_empty()
                    && sized_to_groups()
                    && let Some(last) = column.groups.iter().rfind(|group| !group.minimized)
                    && let Some(panel) = last.panels.first()
                {
                    let min = stacked_height(&Column::new(vec![last.clone()]), &spec, &scene.sizes);
                    let others = stacked_height(&moved, &spec, &scene.sizes) - min;
                    let given = (saved - others).max(min);
                    output.resized.retain(|(resized, _)| resized != panel);
                    if last.height.unwrap_or(min).max(min) != given {
                        output.resized.push((panel.clone(), given));
                    }
                }
            }
            if crate::runtime::measure::effect(ui.ctx(), "dock::divider_report") {
                let dividers = output.dividers.into_iter().map(|(divider, rect, node)| DockSource::new(SourceKind::Divider(divider), rect, node));
                self.report.sources.extend(dividers);
            }
            let width = output.width.map(|width| width - inset);
            ColumnWork {
                iconic: output.iconic,
                picked: output.picked,
                after_picked: output.after_picked,
                after_commands: output.after_commands,
                icon_picked: None,
                resized: output.resized,
                width,
                flyout: None,
            }
        };
        self.column_work(column, work);
    }

    /// Brings the panel a click on its rail icon chose, `front`, to the front of its group.
    fn rail_work(&mut self, front: Option<P>) {
        self.report.actions.extend(front.map(Action::activate).into_iter().map(Proposed::from));
    }

    /// Turns what a column reported into actions and drags.
    fn column_work(&mut self, column: &Column<P>, work: ColumnWork<P>) {
        let Some(first) = column.groups.first().and_then(|group| group.panels.first()) else { return };
        if let Some(iconic) = work.iconic {
            let action = self.arrow(column, first, iconic);
            self.report.actions.extend(action.into_iter().map(Proposed::from));
        }
        if let Some(item) = work.picked {
            // The bar's own rows are no panel's: a hold on the first panel does not stop them.
            self.run_item(first, item);
        }
        if let Some(item) = work.after_picked {
            // A row of the host's is the first panel's, as in its tab menu, even where it repeats one of the bar's own.
            self.pick(first, item);
        }
        if !work.after_commands.is_empty() {
            // A dock command among the host's rows is the first panel's too: run as from its group, under the host's
            // hold, and at no group's size, as the menu's item rows are.
            let space = self.scene.space.clone();
            self.run_shown(first, work.after_commands, None, &space);
        }
        if let Some((panel, item)) = work.icon_picked {
            self.pick(&panel, item);
        }
        for (anchor, height) in work.resized {
            self.report.resizes.push(Action::resize_group(anchor, Some(height)));
        }
        let resized = work.width.and_then(|width| self.width_resize(column, first, width));
        self.report.resizes.extend(resized);
        if let Some(resize) = work.flyout {
            let panel = resize.panel;
            if let Some(width) = resize.width {
                self.report.resizes.push(Action::resize_flyout_width(panel.clone(), Some(width)));
            }
            if let Some(height) = resize.height {
                self.report.resizes.push(Action::resize_flyout_height(panel.clone(), Some(height)));
            }
            if resize.offset.is_some() {
                self.report.resizes.push(Action::move_flyout_top(panel, resize.offset));
            }
        }
    }

    /// The action that makes `column`, whose first panel is `first`, `width` points wide; `None` when a column with
    /// steps keeps the ones it has.
    fn width_resize(&self, column: &Column<P>, first: &P, width: f32) -> Option<Action<P>> {
        let scene = self.scene;
        let spec = |panel: &P| scene.spec(panel).clone();
        match scene.sizes.stepped(column, &spec) {
            _ if column.iconic => Some(Action::resize_iconic(first.clone(), Some(width))),
            // The edge of a stepped column moves in whole steps: the most that fit where it is dragged.
            Some((grid, steps)) => Some(grid.steps_within(width)).filter(|to| *to != steps).map(|to| Action::set_column_steps(first.clone(), to)),
            None => Some(Action::resize_column(first.clone(), width)),
        }
    }

    /// What `change` makes of the in-app window whose first panel is `anchor` and whose column shows in `shape`. The
    /// layer host shows a window its title row moves under the pointer, so the move reaches the workspace once, when it
    /// ends: one edit. A collapsed window keeps `edge` until then, and the move ends where its strip was dropped; a
    /// resize keeps the edge, and one that sets no width leaves the `stored` one alone. `rect` and `size` are the rect of
    /// the column's steps and the size the change gives the column, which the window records.
    fn in_app_change(
        &mut self,
        anchor: &P,
        mut change: PlacementChange,
        (shape, edge, stored): (WindowColumn, DockEdge, Option<DockEdge>),
        rect: Option<Rect>,
        size: Option<Action<P>>,
    ) -> WindowChange<P> {
        let mut keeps = shape.collapsed.and_then(|_| if change.resizes && size.is_none() { stored } else { Some(edge) });
        if change.phase == GesturePhase::Commit && !change.resizes {
            (change.rect, keeps) = shape.dropped(change.rect, self.scene.bounds, self.scene.rtl);
        }
        if let Some(rect) = rect {
            change.rect = rect;
        }
        if change.phase == GesturePhase::Commit {
            self.report.events.push(DockEvent::FloatPlaced { panel: anchor.clone(), rect: change.rect });
        }
        WindowChange { panel: anchor.clone(), change, edge: keeps, size }
    }

    /// What a floating window handed back this pass besides its layout: the files dropped on it, for the group under
    /// the drop, else its first group (a drop on the title row, or with no pointer known), from `first_group` on in the
    /// shown groups, else `active`; and the keys nothing in it took, with the modifiers held in it, as that window's
    /// own batch (`anchor` names the window as the area does).
    fn take_window_input(
        &mut self,
        first_group: usize,
        anchor: &P,
        active: &P,
        (files, files_at): (Vec<drag::OsFile>, Option<Pos2>),
        (forwarded, modifiers): (Vec<egui::Event>, Option<egui::Modifiers>),
    ) {
        if !files.is_empty() {
            let groups = &self.report.shown[first_group..];
            let under = files_at.and_then(|at| groups.iter().find(|group| group.rect.contains(at)));
            let panel = under.or(groups.first()).map_or_else(|| active.clone(), |group| group.panel.clone());
            self.report.files.push(WindowFiles { panel, files });
        }
        if !forwarded.is_empty() {
            // One batch per window: its own modifiers travel with its events, whatever the windows drawn after it hold.
            let modifiers = modifiers.unwrap_or_default();
            self.report.window_events.push(WindowEvents { panel: anchor.clone(), modifiers, events: forwarded });
        }
    }

    /// The floating windows of the pruned layout, each a `FloatingGroup` holding its one column, drawn as a dock
    /// column is with the window's title row as the column's bar, in an OS window where the config, the platform and
    /// its panels allow one. A window takes the drops over it on its own layer, from the spots its column registers in
    /// its own registry. `open` is the open flyout, which a collapsed window's icons share with the docks'.
    /// Clears the in-app gesture in `moving` if its float opens an OS window. Returns the move or resize of a window
    /// in the app this pass, with the edge the window keeps to after it, which the area reports as a workspace edit.
    ///
    /// A window keeps to its edge of the float area (`Floating::edge`, else the one nearer it): its collapsed column
    /// shows against that edge of its rect, while its title row's double arrow sits at the row's end. A move or resize
    /// keeps the edge the window had when it began, so nothing jumps while the window crosses the middle. A collapsed
    /// window's move ends at the edge nearer the strip where it was dropped, with the rect that shows the strip there
    /// ([`WindowColumn::dropped`]); an expanded window's move leaves its edge to its rect. A collapsed window's sides
    /// resize its column's width within [`DockSizes::iconic_bounds`] (`Action::ResizeIconic`, as a docked collapsed
    /// column's inner edge does), and the window keeps its edge and its expanded rect's size. An OS window is measured
    /// where it would sit in the app window ([`native::in_app`]), and the end of each of its moves and resizes records
    /// that rect and edge; its placement keeps its expanded rect while its column is collapsed ([`WindowColumn::kept`]).
    ///
    /// A window whose every group is minimized shows its title row and their strips at its rect's place and width
    /// ([`WindowColumn::minimized`]): its sides resize its width, and its placement keeps its expanded height, so a
    /// restore shows it at that height again.
    ///
    /// A window whose column has steps ([`stepped`]) is as wide as its steps and as tall as its content at that
    /// width, at its rect's place: a drag of its side sets the most steps that fit the width, one of its top or
    /// bottom the fewest whose content fits the height, and the window keeps its place; a drag of its left side keeps
    /// its right edge. An OS window takes that rect at once ([`native::place`]); the app runs its grips, so the OS
    /// sizes it no other way. An OS window that is not yet at a recorded place opens at that size inside the work area
    /// of its monitor, and one taller than the work area first wraps to the fewest steps whose content fits it. A
    /// resize of an in-app window records the rect of the steps it sets. An in-app window at rest whose rect holds
    /// another size than the one it shows at records the shown size at its rect's place (`Action::MoveFloating`) when
    /// it shows every panel it holds and all of them may move. Its move and its drop outline then take that size.
    fn windows(&mut self, ui: &mut Ui, body: &mut BodyCx<'_>, open: &Option<P>, moving: &mut Option<Moving<P>>) -> Option<WindowChange<P>> {
        let scene = self.scene;
        let ctx = ui.ctx().clone();
        let policy = |panel: &P| scene.permissions(panel);
        let protected = |panel: &P| scene.permissions(panel).is_protected();
        let spec_of = |panel: &P| scene.spec(panel).clone();
        let mut moved = None;
        for window in &scene.layout.floating {
            let Some(anchor) = window.panels().next().cloned() else { continue };
            // The window's menu acts on the shown panel of its top group.
            let active = window.groups().first().and_then(Group::active_panel).cloned().unwrap_or_else(|| anchor.clone());
            let specs: Vec<PanelSpec> = window.panels().map(|panel| scene.spec(panel).clone()).collect();
            let rights: Vec<Permissions> = window.panels().map(|panel| scene.permissions(panel)).collect();
            let dock = window_dock(scene.dock, window.id);
            let group_id = dock.with("window");
            let continued = scene.continue_move.filter(|(panel, _)| window.panels().any(|held| held == *panel)).map(|(_, grab)| grab);
            // An OS window lays out at its own monitor's scale, which sizes its chrome; one in the app window at the
            // main window's. A grip title row and a compact one, which a window of panels that all ask for it shows,
            // draw no rule under them.
            let compact = !specs.is_empty() && specs.iter().all(|spec| spec.compact_window);
            let ruled = !scene.config.floating_grip && !compact;
            let os_scale = WindowHost::of(&ctx).viewport_of(group_id).and_then(|viewport| native::pixels_per_point(&ctx, viewport));
            let sizes = scene.sizes.titled(named_by_window(scene.config, &window.column) && !scene.config.floating_grip);
            let os_chrome = os_scale.map_or(sizes, |scale| sizes.at_scale(scale)).window_chrome_ruled(false, ruled);
            let mut limits = self.window_limits(window, &anchor, &specs);
            let (opening, (width, content), live) =
                self.window_opening(ui, body, window, &specs, (group_id, continued.is_some()), (os_chrome, limits));
            // The window's column lays out as it was measured at that width.
            let bare = self.bare_rail(ui, &window.column, width);
            if opening.spec.is_some() && moving.as_ref().is_some_and(|gesture| gesture.window == window.id) {
                *moving = None;
            }
            let scale = opening.spec.as_ref().and(os_scale);
            let window_sizes = scale.map_or(sizes, |scale| sizes.at_scale(scale));
            let movable = rights.iter().all(|rights| rights.movable);
            // The title row is the column's bar: its double arrow and Close; the menu opens from a context request on
            // its band.
            let (mut rows, _) = panel_menu_rows(scene, &mut **self.panels.borrow_mut(), &body.words::<MenuWords>(), &active);
            // The title menu is built before the window draws its groups.
            let anchor_key = PanelKey::of(&anchor);
            let host_drawn = scene.host_groups.contains(&anchor_key);
            if host_drawn {
                rows.retain(|row| !matches!(row, PanelRow::Keyed(part, _) if &**part == dock_row_part(DockCommands::HideTabs)));
            }
            // A window that names its one panel shows that panel's menu button in its title row, where the panel's own
            // header showed it, keyed with the host's menu key.
            let asked = self.panels.borrow().panel_menu_button(&active);
            let menu_button = named_by_window(scene.config, &window.column)
                && !rows.is_empty()
                && (asked || scene.config.panel_menu_always || !self.panels.borrow_mut().panel_rows(&active).is_empty());
            let menu_key = if menu_button { self.panels.borrow().menu_key(&active) } else { None };
            // The menu's rows take the keys the panel's docked menu gives them, whether its button or a context request
            // on the band opens it.
            let menu_rows_key = self.panels.borrow().menu_rows_key(&active);
            let close = scene.config.close_button && rights.iter().all(|rights| rights.closable);
            let actions: Vec<HeaderAction> =
                [menu_button.then_some(HeaderAction::Menu), close.then_some(HeaderAction::Close)].into_iter().flatten().collect();
            let picked = Cell::new(None);
            let dropped = RefCell::new(None);
            let mut target = DockDropTarget::new(&ctx, dock, scene.layout, &policy);
            scene.set_up(&mut target);
            // An OS window's points are its own, while the floating layout is in the main window's, but for the windows that
            // show in an OS window. One kept in the app window can have a placement from before.
            let in_main = |at: Pos2, moved: Option<&Floating<P>>| in_main_window(&ctx, at, moved);
            let shows_natively = |panels: &[P]| native::allowed(&ctx, scene.config, panels.iter().map(|panel| scene.spec(panel)));
            target.in_space = opening.spec.is_some().then_some(&in_main);
            target.shows_natively = Some(&shows_natively);
            // The scene's layout is the pruned view the windows show, so the placing hides nothing more.
            target.placing = Some(Placing::new(scene.sizes, &spec_of, &protected).window(window.id));
            // The window is an instance of the group scope: its menu's command rows reach it, and run on its active
            // panel through the same path as a docked group's.
            let mut states = menu_states(scene, &**self.panels.borrow(), &active);
            if host_drawn && let Some((_, state)) = states.iter_mut().find(|(command, _)| *command == DockCommands::HideTabs) {
                *state = state.clone().enabled(false);
            }
            body.env.get::<DockCommandNames>().retitle(&mut states, &body.words::<DockCommandWords>());
            let mut commands = Vec::new();
            let title_docks = scene.config.title_double_docks
                && named_by_window(scene.config, &window.column)
                && states.iter().any(|(cmd, state)| matches!(cmd, DockCommands::DockPanel) && state.is_enabled());
            let spec = scene.spec(&active);
            let began = moving.as_ref().filter(|began| began.window == window.id);
            // The window's rect in the app window: for an OS window, where it would sit there.
            let in_app = opening.spec.as_ref().and_then(|_| native::in_app(&ctx, opening.rect)).unwrap_or(opening.rect);
            let (began_rect, began_edge) = began.map_or((in_app, window.edge), |began| (scene.origin.shown_rect(began.rect), began.edge));
            // An OS window's rect is in points of its own scale.
            let bounds = if opening.spec.is_some() { native::bounds_for(&ctx, scene.bounds, opening.scale) } else { scene.bounds };
            let edge = began_edge.unwrap_or_else(|| WindowColumn::nearer_edge(began_rect, bounds, scene.rtl));
            // The stored edge, or the one a width that the gesture has set hangs from.
            let stored_edge = began_edge.or_else(|| began?.sized.as_ref().map(|_| edge));
            let shape = self.window_shape(ui, &window.column, edge, width, content);
            // The host's keys of the window's move band and resize grips, resolved here: the window's body step, which
            // emits their nodes, takes them as keys.
            let window_keys = {
                let host = self.panels.borrow();
                WindowKeys::new(host.source_key(&SourceKind::WindowGrip(anchor.clone())), |edge| {
                    host.source_key(&SourceKind::WindowResize(anchor.clone(), edge))
                })
            };
            // The height above the window's body at its scale: the title row, the rule under it unless the row is a
            // grip, and in the app window the band over it.
            let chrome = window_sizes.window_chrome_ruled(opening.spec.is_none(), ruled);
            // Groups that need more height than the window has room for scroll in a window as tall as that room.
            let room = live.unwrap_or_else(|| self.window_room(&ctx, window, (group_id, opening.spec.is_some()), chrome));
            limits.min.y = limits.min.y.min(room);
            // The hold is for windows inside the main window: an OS window resizes as the system does it.
            let held = scene.holds_sizes() && opening.spec.is_none();
            let resizable = !held && specs.iter().all(|spec| spec.allow_float_resize) && !specs.iter().all(|spec| spec.float_fits_content);
            let mut group = FloatingGroup::new(spec.label.clone(), opening.rect)
                .keys(window_keys)
                .limits(limits)
                .sized(Sizing::Fill)
                .column(shape)
                .resizable(resizable)
                .actions(actions)
                .menu_key(menu_key)
                .menu_rows_key(menu_rows_key)
                .grip(scene.config.floating_grip)
                .compact(compact)
                .rounded_body(scene.config.floating_rounded_body)
                .window_of(anchor.clone())
                .takes_drops(target, &dropped)
                .command_scope(DockCommands::SCOPE)
                .id(group_id);
            if let Some(scale) = scale {
                group = group.scale(scale);
            }
            if named_by_window(scene.config, &window.column) {
                group = group.titled();
            }
            // The host's focus or raise request, and the window cycle's landing, bring the window that holds the panel to
            // the front.
            let holds = |asked: Option<&P>| asked.is_some_and(|asked| window.panels().any(|held| held == asked));
            let raised = holds(scene.focus) || holds(scene.raise) || holds(scene.brought);
            if raised {
                group = group.raise();
            }
            if let Some(grab) = continued {
                group = group.continue_move(grab);
            }
            group = match opening.spec.clone() {
                Some(window_spec) => group.native(window_spec),
                None => group.bounds(scene.bounds),
            };
            if !rows.is_empty() {
                let picked = &picked;
                group = group.menu(move |ui, _| {
                    if let Some(item) = PanelMenu::new(Vec::new(), rows.clone()).show(ui).picked {
                        picked.set(Some(item));
                    }
                });
            }
            let area_dock = std::mem::replace(&mut self.dock, dock);
            let drawn = self.report.sources.len();
            let first_group = self.report.shown.len();
            let first_action = self.report.actions.len();
            let shown = group.show_group(ui, |ui, body| {
                for (command, state) in states.iter().cloned() {
                    body.publish(command, state);
                }
                while let Some((command, _)) = body.take_command::<DockCommands>() {
                    commands.push(command);
                }
                // An OS window's flyouts and other layers take the room around the window (`overlay::layer_room`); an
                // in-app window's stay in the float area.
                let within = if opening.spec.is_some() { Rect::NOTHING } else { scene.bounds };
                let at = ColumnAt {
                    cell: body.rect,
                    edge,
                    bar: ColumnBar::Window,
                    within,
                    open: open.clone(),
                    card: None,
                    bare,
                    beside: ColumnsBeside::default(),
                };
                let name = Label::from(body.words::<DockWords>().panels.as_str().to_owned());
                self.shown_column(ui, &name, &window.column, at, window.id);
            });
            self.dock = area_dock;
            let output = shown.output;
            crate::contract::overlay::note_floating_group(&ctx, DockArea::<P>::floating_window(&active), output.response.id, raised);
            native::waited(&ctx, &opening, &output);
            // The window's grips, then everything it drew, in the OS window it shows in, if it has one.
            let grips = output.grip.map(|(rect, node)| DockSource::new(SourceKind::WindowGrip(anchor.clone()), rect, node));
            let resize =
                output.resize.iter().map(|(edge, rect, node)| DockSource::new(SourceKind::WindowResize(anchor.clone(), *edge), *rect, *node));
            let inside = self.report.sources.split_off(drawn);
            self.report.sources.extend(grips.into_iter().chain(resize).chain(inside));
            if let Some(viewport) = opening.spec.as_ref().and_then(|_| WindowHost::of(&ctx).viewport_of(output.response.id)) {
                for source in &mut self.report.sources[drawn..] {
                    source.viewport = viewport;
                }
            }
            self.take_window_input(
                first_group,
                &anchor,
                &active,
                (output.files, output.files_at),
                (output.forwarded_events, output.forwarded_modifiers),
            );
            if let Some(dropped) = dropped.into_inner() {
                cross_window::accept_cross_window(&ctx);
                self.report.actions.push(dropped.into());
            }
            // A resize of a window whose column has steps: the steps it sets, and the window's rect at them.
            let most = if opening.spec.is_some() { room } else { SizeLimits::BOUND };
            let resized = output
                .placed
                .filter(|change| change.resizes)
                .zip(shape.fitted)
                .and_then(|(change, fitted)| self.stepped_resize(ui, body, &window.column, &anchor, &change, (fitted, chrome, most)));
            let (resized, steps) = resized.map_or((None, None), |(rect, steps)| (Some(rect), steps));
            // The sides of a collapsed window set its column's width, as a docked collapsed column's inner edge does.
            let mut size = steps.or_else(|| output.collapsed_width.and_then(|width| self.width_resize(&window.column, &anchor, width)));
            if opening.spec.is_some() {
                // The place of an OS window is recorded when the resize ends, so its column's size is an action.
                self.report.actions.extend(size.take().map(Proposed::from));
                if let Some(viewport) = WindowHost::of(&ctx).viewport_of(output.response.id) {
                    // The OS window takes the rect of its steps at once, so the place recorded below is that rect.
                    if let Some(rect) = resized {
                        native::send_to(&ctx, viewport, opening.rect, rect);
                    }
                    self.report.windows.push((anchor.clone(), viewport));
                    // A move or resize that ends records where the window would sit in the app window, and the edge it
                    // keeps to: a collapsed window's the edge nearer its strip where it was dropped, as for a window
                    // in the app window ([`WindowColumn::dropped`]). The window's placement keeps the rect the
                    // collapsed column shows against that edge.
                    let mut kept = shape;
                    // The OS can have resized the strip in this pass: the place goes by the width it has now, which the
                    // column takes only with the pass's actions.
                    kept.collapsed = output.collapsed_width.or(kept.collapsed);
                    // A lock refuses moves, not the resize of an OS window: its size is recorded at the place the layout
                    // has, and the panels' own permissions judge it. The size of a maximized or full screen window is the
                    // system's, and the layout keeps the one from before. The facts can miss a window that the user
                    // zoomed on macOS.
                    let host = WindowHost::of(&ctx);
                    let facts = host.facts(viewport);
                    let normal = facts.is_none_or(|facts| facts.state == WindowState::Normal) && !host.maximized_now(viewport);
                    let sized = normal && (movable || scene.locked);
                    let recorded = |change: &PlacementChange| change.phase == GesturePhase::Commit && if change.resizes { sized } else { movable };
                    if let Some(change) = output.placed.filter(recorded)
                        && let Some(rect) = native::in_app(&ctx, change.rect)
                    {
                        // A resize of a collapsed window keeps its edge; a move ends where its strip was dropped, on a monitor
                        // whose scale the window now has.
                        let bounds = native::bounds_for(&ctx, scene.bounds, facts.and_then(|facts| facts.scale));
                        // The system can have moved the window before, which the lock left out.
                        let rect = if scene.locked { resized_at(window.rect, change.kind, rect.size()) } else { rect };
                        let (rect, keeps) =
                            if change.resizes { (rect, shape.collapsed.map(|_| edge)) } else { shape.dropped(rect, bounds, scene.rtl) };
                        kept.edge = keeps.unwrap_or(kept.edge);
                        let action = Action::move_floating_with_edge(anchor.clone(), rect, keeps);
                        self.report.actions.push(Proposed { action, then: Vec::new(), dropped: false, resized: change.resizes });
                    }
                    // The OS window's place changes in every pass of a move; the workspace records it once, when the move
                    // ends.
                    let reported = native::recorded(&ctx, (window, scene.dock), viewport, kept, (opening.rect, chrome, scene.rtl), output.moving);
                    self.report.actions.extend(reported.into_iter().map(Proposed::from));
                }
            } else if let Some(change) =
                output.placed.filter(|change| change.kind != PlacementKind::Move || (!scene.locked && change.phase == GesturePhase::Commit))
            {
                moved = Some(self.in_app_change(&anchor, change, (shape, edge, stored_edge), resized, size.take()));
            }
            // A fit records the shown size of an in-app window at rest when it shows every panel it holds and every
            // panel may move.
            let at_rest = output.placed.is_none() && !output.moving && began.is_none() && continued.is_none();
            // Record the fit with the selection that it was measured for. A click can override
            // the host's focus request for this pass.
            let transient_focus = scene.focus.is_some_and(|focus| {
                window.column.groups.iter().any(|group| group.panels.contains(focus) && group.active_panel() != Some(focus))
                    && !self.report.actions[first_action..]
                        .iter()
                        .flat_map(|proposed| std::iter::once(&proposed.action).chain(&proposed.then))
                        .any(|action| matches!(action, Action::Activate { panel, .. } if panel == focus))
            });
            let fitted = shape.fitted.filter(|_| {
                at_rest
                    && !transient_focus
                    && opening.spec.is_none()
                    && scene
                        .unpruned
                        .floating
                        .iter()
                        .find(|held| held.id == window.id)
                        .is_some_and(|held| held.panels().eq(window.panels()) && held.panels().all(|panel| scene.permissions(panel).movable))
            });
            self.report.fitted.extend(shown_size_edit(window, &anchor, &opening, (fitted, chrome)));
            // The OS close of a native window arrives here as well, also where the title row offers no Close.
            if output.action == Some(HeaderAction::Close) && rights.iter().all(|rights| rights.closable) {
                self.report.actions.push(Action::close_window(anchor.clone()).into());
            }
            if let Some(item) = picked.get() {
                self.pick(&active, item);
            }
            // The window's commands run from its body, below the title row.
            let size = opening.rect.size() - Vec2::new(0.0, chrome);
            if self.report.shown[first_group..].iter().any(|group| group.anchor == anchor_key && group.id.is_none()) {
                commands.retain(|command| *command != DockCommands::HideTabs);
            }
            self.run_window(ui, body, &active, commands, size);
            // The title row is the column's bar: its double arrow collapses or expands the column.
            if title_docks && output.title_double_pressed {
                self.run(&active, DockCommands::DockPanel, Some(size));
            } else if let Some(iconic) = output.iconic {
                let action = self.arrow(&window.column, &anchor, iconic);
                self.report.actions.extend(action.into_iter().map(Proposed::from));
            }
        }
        moved
    }
}

/// The splits whose size `to` changes from `from`, each with its path from the root, where both trees split alike.
fn split_changes<P>(from: &Node<P>, to: &Node<P>) -> Vec<(Vec<bool>, SplitSize)> {
    fn walk<P>(from: &Node<P>, to: &Node<P>, path: &mut Vec<bool>, out: &mut Vec<(Vec<bool>, SplitSize)>) {
        let (Node::Split { size: was, first: first_was, second: second_was, .. }, Node::Split { size, first, second, .. }) = (from, to) else {
            return;
        };
        if was != size {
            out.push((path.clone(), *size));
        }
        for (second, (was, now)) in [(false, (first_was, first)), (true, (second_was, second))] {
            path.push(second);
            walk(was, now, path, out);
            path.pop();
        }
    }
    let mut out = Vec::new();
    walk(from, to, &mut Vec::new(), &mut out);
    out
}

/// The resizes of the splits whose size `edit` changes from `current`, and of those in `told` that it leaves at another
/// size than the one reported: a binding that waits for the commit does not hold that one. `told` keeps the sizes that a
/// running drag reported, until the drag ends. A cancel with no value leaves `current` as it is.
fn split_resizes<P>(current: &Workspace<P>, edit: &EditEvents<Arc<Workspace<P>>>, told: &mut Vec<(Vec<bool>, SplitSize)>) -> Vec<Action<P>> {
    let ended = matches!(edit.iter().last(), Some(EditEvent::Cancel { .. }));
    let landed = edit.landed().map(|landed| &**landed).or(ended.then_some(current)).and_then(|landed| landed.layout().root.as_ref());
    let mut changes = current.layout().root.as_ref().zip(landed).map(|(from, to)| split_changes(from, to)).unwrap_or_default();
    let stale = told.iter().filter_map(|(path, size)| match node_at(landed?, path) {
        Some(Node::Split { size: now, .. }) if now != size && changes.iter().all(|(changed, _)| changed != path) => Some((path.clone(), *now)),
        _ => None,
    });
    let stale: Vec<_> = stale.collect();
    changes.extend(stale);
    match edit.iter().last() {
        Some(EditEvent::Update { .. }) => {
            told.retain(|(path, _)| changes.iter().all(|(changed, _)| changed != path));
            told.extend(changes.iter().cloned());
        }
        Some(EditEvent::Commit { .. } | EditEvent::Cancel { .. }) => told.clear(),
        _ => {}
    }
    changes.into_iter().map(|(path, size)| Action::resize_split(path, size)).collect()
}

/// `workspace` with the splits that `sizes` name by their paths at those sizes. A path that leads to no split is skipped.
fn with_splits<P: Clone + Eq + Hash>(workspace: &Workspace<P>, sizes: impl IntoIterator<Item = (Vec<bool>, SplitSize)>) -> Arc<Workspace<P>> {
    let mut next = workspace.clone();
    for (path, size) in sizes {
        // The tree can have changed since the drag told the size.
        let _ = next.apply(Action::resize_split(path, size), false, |_| Permissions::ALL);
    }
    Arc::new(next)
}

/// The size that the split at `path` has in `start`; `None` where `workspace` holds another split there, one that shares no
/// panel with it on either side. A panel closed or moved since can change the paths of the splits.
fn split_size_in<P: PartialEq>(start: &Workspace<P>, workspace: &Workspace<P>, path: &[bool]) -> Option<SplitSize> {
    let (was, now) = (node_at(start.layout().root.as_ref()?, path)?, node_at(workspace.layout().root.as_ref()?, path)?);
    let (Node::Split { size, first, second, .. }, Node::Split { first: first_now, second: second_now, .. }) = (was, now) else { return None };
    let shares = |was: &Node<P>, now: &Node<P>| {
        let now = tree_panels(now);
        tree_panels(was).iter().any(|panel| now.contains(panel))
    };
    (shares(first, first_now) && shares(second, second_now)).then_some(*size)
}

/// `workspace` with the splits that `told` names at the sizes they have in `start`, keeping its other edits.
fn splits_restored<P: Clone + Eq + Hash>(workspace: &Workspace<P>, start: &Workspace<P>, told: &[(Vec<bool>, SplitSize)]) -> Arc<Workspace<P>> {
    with_splits(workspace, told.iter().filter_map(|(path, _)| Some((path.clone(), split_size_in(start, workspace, path)?))))
}

/// The events the area reports for `event` of a split's divider, whose drag `drag` keeps. They are the same until an
/// action ended the gesture ([`split_commit`]). After that, the next change begins another gesture, which starts at
/// `current`, and an end with no change since reports nothing. `told` are the sizes the running gesture reported
/// ([`split_resizes`]).
fn split_events<P: Clone + Eq + Hash>(
    ctx: &Context,
    (drag, over): (&mut Option<SplitDrag<P>>, bool),
    told: &[(Vec<bool>, SplitSize)],
    event: EditEvent<Arc<Workspace<P>>>,
    current: &Arc<Workspace<P>>,
) -> EditEvents<Arc<Workspace<P>>> {
    let mut events = EditEvents::new();
    if let EditEvent::Begin { id, label, .. } = &event {
        let (start, last) = (Arc::clone(current), Arc::clone(current));
        *drag = Some(SplitDrag { own: *id, over, reported: Some(*id), label: Arc::clone(label), start, last });
    }
    let ends = matches!(event, EditEvent::Commit { .. } | EditEvent::Cancel { .. });
    let Some(held) = drag.as_mut().filter(|held| event.id() == Some(held.own)) else {
        events.push(event);
        return events;
    };
    // The divider still proposes a size that the check refused, so that size alone is no change.
    let moved = event.value().is_some_and(|value| {
        let last = std::mem::replace(&mut held.last, Arc::clone(value));
        let roots = last.layout().root.as_ref().zip(value.layout().root.as_ref());
        value != current && roots.is_some_and(|(last, value)| !split_changes(last, value).is_empty())
    });
    if held.reported == Some(held.own) {
        events.push(event);
    } else if held.reported.is_some() || moved {
        let id = *held.reported.get_or_insert_with(|| {
            let id = crate::runtime::edit::next_gesture_id(ctx);
            held.start = Arc::clone(current);
            events.push(EditEvent::begin(id, Mixed::Same(Arc::clone(current)), Arc::clone(&held.label), None));
            id
        });
        let before = || Mixed::Same(splits_restored(current, &held.start, told));
        events.push(match event {
            EditEvent::Update { value, .. } => EditEvent::update(id, value),
            EditEvent::Commit { after, .. } => EditEvent::commit(id, before(), after),
            EditEvent::Cancel { reason, before: restores, .. } => EditEvent::cancel(id, reason, restores.map(|_| before())),
            other => other,
        });
    }
    if ends {
        *drag = None;
    }
    events
}

/// The end of the gesture of a split's divider when another action of the pass, which `followed` tells, follows it: an
/// undo history ends the gesture at that action. So the gesture is committed before it, at the sizes it `told`, as those of
/// the other dividers are ([`Report::drag_end`]). A host's change that took a dragged split away cancels it. `None` when no
/// gesture is open.
fn split_commit<P: Clone + Eq + Hash>(
    drag: &mut Option<SplitDrag<P>>,
    told: &[(Vec<bool>, SplitSize)],
    followed: bool,
    current: &Workspace<P>,
) -> Option<EditEvent<Arc<Workspace<P>>>> {
    let held = drag.as_mut().filter(|_| followed)?;
    let id = held.reported.take()?;
    let stays = |(path, _): &(Vec<bool>, SplitSize)| split_size_in(&held.start, current, path).is_some();
    if held.start.generation() != current.generation() || !told.iter().all(stays) {
        return Some(EditEvent::cancel(id, CancelReason::HostChanged, None));
    }
    let (before, after) = (splits_restored(current, &held.start, told), with_splits(current, told.iter().cloned()));
    Some(if before == after {
        EditEvent::cancel(id, CancelReason::Unchanged, (!told.is_empty()).then(|| Mixed::Same(before)))
    } else {
        EditEvent::commit(id, Mixed::Same(before), after)
    })
}

/// The end that [`split_commit`] gives the drag of a split's divider on `current`, as `judge` leaves it, with the resizes
/// it makes for a host that replays them ([`split_resizes`]).
fn split_followed<P: Clone + Eq + Hash>(
    memory: &mut AreaMemory<P>,
    followed: bool,
    current: &Workspace<P>,
    judge: &Judge<'_, P>,
) -> (EditEvents<Arc<Workspace<P>>>, Vec<Action<P>>) {
    let ended: EditEvents<Arc<Workspace<P>>> =
        split_commit(&mut memory.split, &memory.split_told, followed, current).and_then(judge).into_iter().collect();
    let resized = if ended.is_empty() { Vec::new() } else { split_resizes(current, &ended, &mut memory.split_told) };
    (ended, resized)
}

/// `column` as a window shows it: with the panels `floats` tells, or all of them where it tells none, and with the
/// selected panel still selected when it shows.
fn shown_column_of<P: Clone + PartialEq>(column: &Column<P>, floats: &dyn Fn(&P) -> bool) -> Column<P> {
    let mut shown = column.clone();
    if !column.panels().any(floats) {
        return shown;
    }
    for group in &mut shown.groups {
        let selected = group.active_panel().cloned();
        group.panels.retain(floats);
        group.active = selected.and_then(|selected| group.panels.iter().position(|panel| *panel == selected)).unwrap_or(0);
    }
    shown.groups.retain(|group| !group.panels.is_empty());
    shown
}

/// The fit that records the size an in-app floating window shows at, when the rect it opened at (`opening`) holds
/// another size: a new or copied window's rect, or one whose content grew or shrank. The window keeps its place and
/// edge, and takes `fitted`, its content's size, with its `chrome` above it. The caller supplies `fitted` for a window
/// at rest that shows every panel it holds and whose panels may all move. The move of its title row and the outline
/// of its drop then take that rect. Returns `None` for an OS window, one waiting to open as one, one without a
/// `fitted` size, and one whose rect is within half a point of that size.
fn shown_size_edit<P: Clone>(window: &Floating<P>, panel: &P, opening: &native::Opening, (fitted, chrome): (Option<Vec2>, f32)) -> Option<Fit<P>> {
    let size = fitted.filter(|_| opening.spec.is_none() && !opening.waits)? + Vec2::new(0.0, chrome);
    let differs = (opening.rect.size() - size).abs().max_elem() > 0.5;
    differs.then(|| Fit { window: window.id, panel: panel.clone(), rect: Rect::from_min_size(opening.rect.min, size), edge: window.edge })
}

/// The workspace `current` with the window of the gesture `held` back at the rect, the edge and the column's size the
/// gesture began with, keeping the workspace's other edits. `None` once the workspace no longer holds the window.
fn restored_window<P: Clone + Eq + Hash>(current: &Arc<Workspace<P>>, held: &Moving<P>) -> Option<Mixed<Arc<Workspace<P>>>> {
    let panel = first_panel(current, held.window)?;
    let start = window_named(&held.start, held.window, &panel)?;
    let mut next = Workspace::clone(current);
    next.apply(Action::move_floating_with_edge(panel, held.rect, held.edge), false, |_| Permissions::ALL).ok()?;
    next.restore_sizes(&start, held.sized_in(current).as_slice());
    Some(Mixed::Same(Arc::new(next)))
}

/// The end of the gesture `held` of a window that `current` no longer shows in the app's window, back at the gesture's
/// start ([`restored_window`]), with the actions that restore it for a host that replays them.
fn removed_window<P: Clone + Eq + Hash>(
    current: &Arc<Workspace<P>>,
    held: &Moving<P>,
    shown_width: &dyn Fn(&Column<P>) -> f32,
) -> (EditEvent<Arc<Workspace<P>>>, Vec<Action<P>>) {
    let restored = restored_window(current, held);
    let mut restores = Vec::new();
    if let Some(Mixed::Same(restored)) = &restored
        && let Some(panel) = first_panel(current, held.window)
    {
        let told = held.told_of(&panel);
        let place = Action::move_floating_with_edge(panel, held.rect, held.edge);
        let resized: Vec<Action<P>> = std::iter::once(place).chain(held.sized_in(current)).collect();
        restores = size_changes((current, told.as_ref()), restored, &resized, shown_width);
    }
    (EditEvent::cancel(held.id, CancelReason::Removed, restored), restores)
}

/// The changes of a floating window that the pass takes, in order, of the one it reported, `moved`. Another action of the
/// pass, which `followed` tells, is an edit of its own and ends the gesture for an undo history. So the gesture is committed
/// before it, at its last change, as a divider's drag is ([`Report::drag_end`]), and the next change begins another
/// one. A gesture that begins while one runs, as when the keys go from a resize to a move, commits that one first too: the
/// window reports only the last change of a pass. The id is of a gesture that ends so before it changed anything.
fn window_change<P: Clone + Eq + Hash>(
    memory: &mut AreaMemory<P>,
    mut moved: Option<WindowChange<P>>,
    followed: bool,
    current: &Workspace<P>,
) -> ([Option<WindowChange<P>>; 2], Option<GestureId>) {
    let committed = memory.committed_at.take();
    // The window takes no size again until the pointer or a key changes it.
    let rests = moved.take_if(|moved| committed.is_some_and(|committed| committed.rests(moved, current)));
    memory.committed_at = committed.filter(|committed| match &rests {
        Some(rests) => rests.change.phase == GesturePhase::Update,
        // Keys report nothing between two of them, and a held pointer reports in each pass.
        None => committed.pointer.is_none() && moved.is_none(),
    });
    if !followed {
        if moved.as_ref().is_none_or(|moved| moved.change.phase != GesturePhase::Begin) {
            return ([None, moved], None);
        }
        let mut last = memory.moving.as_ref().and_then(|held| held.resting(current));
        if let Some(last) = &mut last {
            last.change.phase = GesturePhase::Commit;
        }
        let untouched = if last.is_none() { memory.moving.take() } else { None };
        return ([last, moved], untouched.map(|held| held.id));
    }
    moved = moved.filter(|moved| moved.change.phase != GesturePhase::Begin).or_else(|| memory.moving.as_ref()?.resting(current));
    if let Some(moved) = moved.as_mut().filter(|moved| moved.change.phase == GesturePhase::Update) {
        moved.change.phase = GesturePhase::Commit;
        let window = current.layout().floating.iter().find(|window| window.contains(&moved.panel));
        memory.committed_at = window.map(|window| CommittedAt { window: window.id, pointer: moved.change.pointer, rect: moved.change.rect });
    }
    let untouched = if moved.is_none() { memory.moving.take() } else { None };
    ([moved, None], untouched.map(|held| held.id))
}

/// Builds one step of a floating window's move or resize, with the size the resize gives its column. A drag is one undo
/// step, and a title-row move arrives as a single commit. Restoring the starting rect, edge and size preserves the
/// workspace's other edits.
fn window_edit<P: Clone + Eq + Hash>(
    ctx: &Context,
    current: &Arc<Workspace<P>>,
    (policy, locked): (&dyn Fn(&P) -> Permissions, bool),
    moving: &mut Option<Moving<P>>,
    moved: &WindowChange<P>,
    label: Arc<str>,
) -> EditEvents<Arc<Workspace<P>>> {
    let mut events = EditEvents::new();
    let Some(window) = current.layout().floating.iter().find(|window| window.contains(&moved.panel)) else { return events };
    let placed = || {
        let mut next = Workspace::clone(current);
        let place = Action::move_floating_with_edge(moved.panel.clone(), moved.change.rect, moved.edge);
        let placed = next.apply(place, false, policy).is_ok();
        // A window that may not move still takes the size of its column.
        let sized = moved.size.clone().is_some_and(|size| next.apply(size, locked, policy).is_ok());
        (placed || sized).then(|| Arc::new(next))
    };
    let phase = moved.change.phase;
    // Another tab can become the anchor during a resize. The window ID stays the same.
    let matches = moving.as_ref().is_some_and(|held| held.window == window.id);
    let begins = match phase {
        GesturePhase::Begin => moving.is_none() || matches,
        GesturePhase::Update => moving.is_none(),
        _ => false,
    };
    if begins {
        let id = crate::runtime::edit::next_gesture_id(ctx);
        let start = Arc::clone(current);
        *moving = Some(Moving { id, window: window.id, rect: window.rect, edge: window.edge, start, sized: None, told: None, last: None });
        events.push(EditEvent::begin(id, Mixed::Same(Arc::clone(current)), Arc::clone(&label), None));
    }
    let Some(held) = moving.as_mut().filter(|held| held.window == window.id) else {
        if phase == GesturePhase::Commit {
            events.extend(placed().map(|after| EditEvent::set(Mixed::Same(Arc::clone(current)), after, label, None)));
        }
        return events;
    };
    if matches!(phase, GesturePhase::Update | GesturePhase::Commit) && held.sized.is_none() {
        held.sized.clone_from(&moved.size);
    }
    match phase {
        GesturePhase::Begin => {}
        GesturePhase::Update => events.extend(placed().map(|value| EditEvent::update(held.id, value))),
        GesturePhase::Commit => {
            let (id, before) = (held.id, restored_window(current, held));
            *moving = None;
            events.push(match (before, placed()) {
                (Some(before), Some(after)) => EditEvent::commit(id, before, after),
                // A commit the permissions refuse ends the gesture back at its start.
                (before, _) => EditEvent::cancel(id, CancelReason::Refused, before),
            });
        }
        _ => {
            events.push(EditEvent::cancel(held.id, CancelReason::Dismissed, restored_window(current, held)));
            *moving = None;
        }
    }
    events
}

/// The resizes among `resized` whose size in `to` differs from the one in `from`, or from the one in `told`, the workspace
/// the actions of the running gesture last told: a binding that waits for the commit does not hold it. Each is at the
/// size `to` holds, for a host that replays the area's actions. A column with no width of its own gets the one it shows
/// at, `shown_width`, since no action takes a width back.
fn size_changes<P: Clone + Eq + Hash>(
    (from, told): (&Workspace<P>, Option<&Workspace<P>>),
    to: &Workspace<P>,
    resized: &[Action<P>],
    shown_width: &dyn Fn(&Column<P>) -> f32,
) -> Vec<Action<P>> {
    let changes = |action: &Action<P>| std::iter::once(from).chain(told).any(|held| !holds_sizes(to, held, std::slice::from_ref(action)));
    let changed = resized.iter().filter(|action| changes(action));
    changed.filter_map(|action| size_in(to.layout(), action, shown_width)).collect()
}

/// The resize `action` with the size `layout` holds for what it resizes; `None` where the layout holds no such place.
fn size_in<P: Clone + Eq + Hash>(layout: &Layout<P>, action: &Action<P>, shown_width: &dyn Fn(&Column<P>) -> f32) -> Option<Action<P>> {
    let panel = sized_panel(action)?;
    let place = layout.place(panel)?;
    let named = panel.clone();
    if let Action::MoveFloating { .. } = action {
        let window = layout.floating.iter().find(|window| window.contains(panel))?;
        return Some(Action::move_floating_with_edge(named, window.rect, window.edge));
    }
    if let Some(Node::Stack { entries, .. }) = layout.node_of(&place) {
        let entry = entries.iter().find(|entry| entry.panel == *panel)?;
        return Some(Action::resize_stack(named, entry.height));
    }
    Some(match action {
        Action::ResizeGroup { .. } => Action::resize_group(named, layout.group(&place)?.height),
        Action::ResizeFlyoutHeight { .. } => Action::resize_flyout_height(named, layout.group(&place)?.flyout_height),
        Action::ResizeFlyoutWidth { .. } => Action::resize_flyout_width(named, layout.group(&place)?.flyout_width),
        Action::MoveFlyoutTop { .. } => Action::move_flyout_top(named, layout.group(&place)?.flyout_offset),
        Action::ResizeIconic { .. } => Action::resize_iconic(named, layout.column(&place)?.iconic_width),
        Action::SetColumnSteps { .. } => Action::set_column_steps(named, layout.column(&place)?.steps?),
        Action::ResizeColumn { .. } => {
            let column = layout.column(&place)?;
            Action::resize_column(named, column.width.unwrap_or_else(|| shown_width(column)))
        }
        _ => return None,
    })
}

/// Applies the check of `bind` to `edit`. A refused edit or a fixed value equal to the starting value produces `None`
/// for a `Set` and a cancel for a `Commit`. A refused update stays, as the check judges a drag at its commit.
fn checked_edit<T: Value>(bind: &BindMut<'_, T>, edit: EditEvent<T>) -> Option<EditEvent<T>> {
    let Some(value) = edit.value() else { return Some(edit) };
    let verdict = bind.validity(value);
    Some(match (verdict, edit) {
        (Validity::Refuse(_), EditEvent::Set { .. }) => return None,
        (Validity::Refuse(_), EditEvent::Commit { id, before, .. }) => EditEvent::cancel(id, CancelReason::Refused, Some(before)),
        (Validity::Fix(value), EditEvent::Update { id, .. }) => EditEvent::update(id, value),
        (Validity::Fix(after), EditEvent::Commit { id, before, .. }) if matches!(&before, Mixed::Same(value) if *value == after) => {
            EditEvent::cancel(id, CancelReason::Unchanged, Some(before))
        }
        (Validity::Fix(after), EditEvent::Set { before: Mixed::Same(before), .. }) if before == after => return None,
        (Validity::Fix(after), EditEvent::Commit { id, before, .. }) => EditEvent::commit(id, before, after),
        (Validity::Fix(after), EditEvent::Set { before, label, doc_key, .. }) => EditEvent::set(before, after, label, doc_key),
        (_, edit) => edit,
    })
}

/// The panel that names what a divider's resize, or the fit of a window to it, sets the size of.
fn sized_panel<P>(action: &Action<P>) -> Option<&P> {
    match action {
        Action::ResizeGroup { panel, .. }
        | Action::ResizeStack { panel, .. }
        | Action::ResizeFlyoutHeight { panel, .. }
        | Action::ResizeFlyoutWidth { panel, .. }
        | Action::MoveFlyoutTop { panel, .. }
        | Action::ResizeColumn { panel, .. }
        | Action::SetColumnSteps { panel, .. }
        | Action::ResizeIconic { panel, .. }
        | Action::MoveFloating { panel, .. } => Some(panel),
        _ => None,
    }
}

/// The panels of each group in the column, or of each section in the accordion, that holds `panel`; `None` for a panel in
/// neither.
fn panels_beside<'w, P: Clone + Eq + Hash>(workspace: &'w Workspace<P>, panel: &P) -> Option<Vec<Vec<&'w P>>> {
    let layout = workspace.layout();
    let place = layout.place(panel)?;
    if let Some(Node::Stack { entries, .. }) = layout.node_of(&place) {
        return Some(entries.iter().map(|entry| vec![&entry.panel]).collect());
    }
    Some(layout.column(&place)?.groups.iter().map(|group| group.panels.iter().collect()).collect())
}

/// Gives `workspace` the sizes that the actions `resized` name as `from` holds them, keeping its other edits.
fn take_sizes<P: Clone + Eq + Hash>(workspace: &mut Workspace<P>, from: &Workspace<P>, resized: &[Action<P>]) {
    workspace.restore_sizes(from, resized);
    for action in resized {
        if let Action::MoveFloating { panel, .. } = action
            && let Some(window) = from.layout().floating.iter().find(|window| window.contains(panel))
        {
            // A window closed since takes no place.
            let _ = workspace.apply(Action::move_floating_with_edge(panel.clone(), window.rect, window.edge), false, |_| Permissions::ALL);
        }
    }
}

/// Whether `workspace` holds the sizes that the actions `resized` name as `from` holds them.
fn holds_sizes<P: Clone + Eq + Hash>(workspace: &Workspace<P>, from: &Workspace<P>, resized: &[Action<P>]) -> bool {
    let mut taken = workspace.clone();
    take_sizes(&mut taken, from, resized);
    taken == *workspace
}

impl<P: Clone + Eq + Hash> Resizing<P> {
    /// Whether the area shows another arrangement than the one the drag began in: a replacement
    /// ([`Workspace::replace`]), another workspace after passes that did not show the area, or a host's edit that moved
    /// what the drag sizes, its whole column to another dock or window included, or gave it another size, so the commit has
    /// no start to go back to.
    fn replaced(&self, ctx: &Context, current: &Arc<Workspace<P>>) -> bool {
        if self.start.generation() != current.generation() {
            return true;
        }
        if self.reached == *current {
            return false;
        }
        let changed = |action: &Action<P>| {
            let moved = |panel| {
                panels_beside(current, panel) != panels_beside(&self.start, panel)
                    || hide::dock_side(current.layout(), panel) != hide::dock_side(self.start.layout(), panel)
            };
            let action = std::slice::from_ref(action);
            let at_start = || !self.written && holds_sizes(current, &self.start, action);
            sized_panel(&action[0]).is_some_and(moved) || !(holds_sizes(current, &self.reached, action) || at_start())
        };
        ctx.cumulative_pass_nr() > self.pass + 1 || self.resized.iter().any(changed)
    }

    /// The actions that take the drag's sizes back to those of `current` when a change of the host ends it. None when the
    /// host took the drag's updates: what it holds since is its own change.
    fn taken_back(&self, current: &Workspace<P>, shown_width: &dyn Fn(&Column<P>) -> f32) -> Vec<Action<P>> {
        if self.written {
            return Vec::new();
        }
        size_changes((current, Some(&self.reached)), current, &self.resized, shown_width)
    }

    /// Whether the drag, with this pass's `resizes`, resizes something in the window `id`.
    fn sizes_window(held: Option<&Self>, resizes: &[Action<P>], current: &Workspace<P>, id: u64) -> bool {
        let window = current.layout().floating.iter().find(|window| window.id == id);
        let mut sized = held.into_iter().flat_map(|held| &held.resized).chain(resizes).filter_map(sized_panel);
        window.is_some_and(|window| sized.any(|panel| window.contains(panel)))
    }
}

/// Where the drag of a divider of a column, a flyout or an accordion stands after a pass.
#[derive(Clone, Copy, Debug, PartialEq)]
enum DragEnd {
    /// The pointer still drags the divider, and no other action of the pass has to follow the gesture's commit.
    Running,
    /// The drag was released, or another action of the pass follows it: its sizes are committed.
    Committed,
    /// The drag ended without a release, by Escape for one: its sizes go back to its start.
    Canceled(CancelReason),
}

impl<P> Report<P> {
    /// Where the divider drag stands after this pass; `running` tells whether its gesture is open, and `followed` whether
    /// another action of the pass follows it. A cancel counts only for an open gesture and while no other divider is
    /// dragged.
    fn drag_end(&self, running: bool, followed: bool) -> DragEnd {
        match self.canceled.filter(|_| running && self.drags == 0) {
            Some(reason) => DragEnd::Canceled(reason),
            None if self.drags > 0 && !followed => DragEnd::Running,
            None => DragEnd::Committed,
        }
    }
}

/// Applies `resizes` to `base`, the workspace after this pass's earlier edits. Returns the edit events and the first
/// resize of each size the gesture has changed so far. A resize starts a gesture if none is running. The gesture ends
/// after this pass's resizes unless `end` says that it runs on. A committed one commits changed sizes or cancels with
/// `Unchanged`. A canceled one gives back the sizes the drag began with, keeping the other edits made meanwhile.
/// [`EditEvents::push`] folds a gesture that begins and commits in one pass into one `Set`.
fn resize_edit<P: Clone + Eq + Hash>(
    ctx: &Context,
    base: Arc<Workspace<P>>,
    (rights, locked): (&HashMap<P, Permissions>, bool),
    resizing: &mut Option<Resizing<P>>,
    resizes: Vec<Action<P>>,
    end: DragEnd,
    label: Arc<str>,
) -> (EditEvents<Arc<Workspace<P>>>, Vec<Action<P>>) {
    let policy = |panel: &P| rights.get(panel).copied().unwrap_or(Permissions::ALL);
    let mut next = Workspace::clone(&base);
    // A host that waits for the commit still holds the sizes the drag began with ([`Resizing::replaced`]).
    if let Some(held) = resizing.as_mut().filter(|held| held.reached != base) {
        take_sizes(&mut next, &held.reached, &held.resized);
        held.edited = true;
    }
    let taken: Vec<Action<P>> = resizes.into_iter().filter(|action| next.apply(action.clone(), locked, policy).is_ok()).collect();
    let mut events = EditEvents::new();
    if resizing.is_none() && taken.is_empty() {
        return (events, taken);
    }
    let next = Arc::new(next);
    let changed = next != base;
    // A window that took the size of its content shows at it in the next pass.
    if changed && taken.iter().any(|action| matches!(action, Action::MoveFloating { .. })) {
        crate::runtime::frame::request_repaint(ctx);
    }
    let pass = ctx.cumulative_pass_nr();
    let held = resizing.get_or_insert_with(|| {
        let id = crate::runtime::edit::next_gesture_id(ctx);
        events.push(EditEvent::begin(id, Mixed::Same(Arc::clone(&base)), label, None));
        Resizing { id, start: base, resized: Vec::new(), reached: Arc::clone(&next), written: false, edited: false, pass }
    });
    (held.reached, held.pass) = (Arc::clone(&next), pass);
    for action in &taken {
        let same = |resized: &Action<P>| discriminant(resized) == discriminant(action) && sized_panel(resized) == sized_panel(action);
        if !held.resized.iter().any(same) {
            held.resized.push(action.clone());
        }
    }
    let resized = held.resized.clone();
    if end == DragEnd::Running {
        if !taken.is_empty() {
            events.push(EditEvent::update(held.id, next));
        }
    } else if let Some(held) = resizing.take() {
        // The start as it was also takes back what the binding's check changed beside the drag's sizes.
        let before = if held.edited {
            let mut before = Workspace::clone(&next);
            take_sizes(&mut before, &held.start, &held.resized);
            Arc::new(before)
        } else {
            held.start
        };
        events.push(if let DragEnd::Canceled(reason) = end {
            EditEvent::cancel(held.id, reason, Some(Mixed::Same(before)))
        } else if before == next {
            // The resizes of this pass went back to the start, which the host does not hold yet.
            EditEvent::cancel(held.id, CancelReason::Unchanged, changed.then(|| Mixed::Same(next)))
        } else {
            EditEvent::commit(held.id, Mixed::Same(before), next)
        });
    }
    (events, resized)
}

/// Declares a group's panels as the windows its pane holds, `shown` in front, so the window cycle visits each of them,
/// a covered one included, and brings the one it lands on to the front through the area (`focus::pane_windows`).
fn pane_windows<P: Clone + Eq + Hash>(ctx: &Context, scene: &Scene<'_, P>, members: &[P], shown: &P) {
    let windows =
        members.iter().map(|panel| crate::runtime::focus::PaneWindow::new(PanelKey::of(panel).0, scene.spec(panel).label.as_str())).collect();
    crate::runtime::focus::pane_windows(ctx, scene.dock, windows, PanelKey::of(shown).0);
}

/// Shows `panel`'s body in a group's body, in the host's style and once per pass where the body is the app's own egui
/// code (`Scene::hosted`). It runs every pass the group shows; the host memoizes inside it.
fn panel_body<'p, P: Clone + Eq + Hash>(
    scene: &Scene<'_, P>,
    panels: &RefCell<&mut (dyn DockPanels<P> + 'p)>,
    panel: &P,
    ui: &mut Ui,
    body: &mut BodyCx<'_>,
) {
    let host = scene.host_body(panel);
    // The guard sits next to the app's code, inside any container the dock holds the body in, so a container's own
    // measuring run does not run the app's egui code a second time in the pass.
    let show = |ui: &mut Ui, body: &mut BodyCx<'_>| {
        scene.hosted(panel, HostPart::Body, ui, |ui| {
            // The app's own egui body keeps its background: the host's panel fill over the group's surface, as it showed
            // outside the dock.
            if host {
                scene.host_style.paint_panel(ui, ui.max_rect());
            }
            panels.borrow_mut().body(panel, ui, body);
        });
    };
    match scene.spec(panel).command_scope {
        // The body is an instance of the panel's scope, inside the group's: the scope's bindings match while focus is in
        // the body.
        Some(scope) => {
            Stack::new().fill().gap(Gap::None).command_scope(scope).show(ui, |ui, inner| show(ui, inner));
        }
        None => show(ui, body),
    }
}

/// The props of a tool rail's grip strip: the group it drags, its name, and the outbox the drag's start goes to, with
/// the point its press went down.
#[derive(MemoProps)]
struct RailGrip<'a, P> {
    #[memo_props(hash = "a dock's panels are plain values it keys by their hash")]
    unit: DragUnit<P>,
    active: PanelKey,
    movable: bool,
    flat: bool,
    label: Label,
    /// The host's script name of the grip, from `DockPanels::source_key`.
    #[memo_props(hash = "a key text is a plain value")]
    key: Option<Arc<str>>,
    sent: Outbox<'a, Pos2>,
    /// Gets an entry when the grip is double-clicked or activated by a key.
    pressed: Outbox<'a, ()>,
}

/// A tool rail's grip strip: the dock's grip marks over the view's room, which a drag moves the rail's group by.
/// Returns the grip's id.
fn rail_grip<P: Clone + Hash + Send + Sync + 'static>(props: &mut RailGrip<'_, P>, ui: &mut Ui) -> Id {
    let strip = ui.max_rect();
    let grip = GroupGrip::new(props.unit.clone(), props.active)
        .ticks(true)
        .ticks_down(props.flat)
        .movable(props.movable)
        .ghost(props.label.clone())
        .label(props.label.clone());
    let grip = match &props.key {
        Some(key) => grip.automation_key(key.clone()),
        None => grip,
    };
    let held = grip.show_at(ui, strip);
    if let Some(origin) = held.drag_origin {
        props.sent.send(origin);
    }
    if held.double_pressed || held.key_pressed {
        props.pressed.send(());
    }
    // The grip takes no room in flow; the run covers the strip, so the pointer over it runs it again.
    ui.expand_to_include_rect(strip);
    held.response.id
}

/// `root` with every minimized row open, as the layout keeps it; `None` when no row of it is minimized.
fn opened<P: Clone>(root: &Node<P>) -> Option<Node<P>> {
    fn open_all<P>(node: &mut Node<P>) -> bool {
        match node {
            Node::Split { first, second, .. } => {
                let (first, second) = (open_all(first), open_all(second));
                first || second
            }
            Node::Tabs { minimized, .. } => std::mem::take(minimized),
            _ => false,
        }
    }
    let mut open = root.clone();
    open_all(&mut open).then_some(open)
}

/// `rect`, a dock's frame, cut to the rows of `room`: what the bars covering the body leave of it. `None` when that
/// leaves no height.
fn below_cover(rect: Rect, room: Rect) -> Option<Rect> {
    let (top, bottom) = (rect.top().max(room.top()), rect.bottom().min(room.bottom()));
    (bottom > top).then(|| Rect::from_x_y_ranges(rect.x_range(), top..=bottom))
}
