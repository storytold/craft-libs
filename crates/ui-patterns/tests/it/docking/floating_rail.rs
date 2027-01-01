//! A floating tool rail window: the window and every surface its content paints keep the window's rounded corners, and
//! the window sizes itself to its rail's measured height and records that size in the workspace. A compact window is
//! its title band and its rail's rows.

use craft_behavior::Axis;
use craft_behavior::dock::{Action, Column, DockEdge, Floating, Group, Layout, Node, Permissions, SplitSize, Workspace};
use craft_ui::contract::{Bind, BodyCx, Tracked, Validity};
use craft_ui::docking::{DockConfig, DockGrid, DockPanels, DockSizes, GroupAt, HidePanels, PanelKey, PanelSpec, PanelSpecs, SourceKind};
use craft_ui::patterns::dock::DockArea;
use craft_ui::rails::{LastUsed, RailTool, ToolRail, ToolSlot};
use craft_ui::runtime::windows::ResizeEdge;
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::{Fixture, audit_replays, trial};
use egui::{Key, Modifiers, Pos2, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;

const RAIL: usize = 1;
const WINDOW_AT: Rect = Rect { min: Pos2::new(100.0, 40.0), max: Pos2::new(148.0, 440.0) };

/// A panel of the app's own beside the rail, and its window.
const BESIDE: usize = 9;
const BESIDE_AT: Rect = Rect { min: Pos2::new(250.0, 40.0), max: Pos2::new(500.0, 440.0) };

#[derive(craft_ui::contract::PlainData)]
struct Specs;

impl PanelSpecs<usize> for Specs {
    fn spec(&self, panel: &usize) -> PanelSpec {
        if *panel == BESIDE { PanelSpec::new("Other") } else { PanelSpec::new("Toolbar").grid(DockGrid::rail(4)) }
    }
}

/// The rail of [`Specs`] as the app's own egui code (`PanelSpec::host_body`).
#[derive(craft_ui::contract::PlainData)]
struct HostSpecs;

impl PanelSpecs<usize> for HostSpecs {
    fn spec(&self, panel: &usize) -> PanelSpec {
        Specs.spec(panel).host_body()
    }
}

struct Panels {
    slots: Tracked<Vec<ToolSlot<u8>>>,
    last: Tracked<LastUsed<u8>>,
}

impl DockPanels<usize> for Panels {
    fn body(&mut self, _: &usize, _: &mut Ui, _: &mut BodyCx<'_>) {}

    fn group_view(&mut self, _: &[usize], _: usize, ui: &mut Ui, at: GroupAt, _: &mut BodyCx<'_>) -> Option<f32> {
        let rail = ToolRail::new("Toolbar", &self.slots, &0u8, &self.last);
        match at {
            GroupAt::Measure(width) => Some(rail.measure_rail(ui, width, |_, _| {}).y),
            GroupAt::Show(rect) => {
                rail.show_rail(ui, |_, _| {});
                Some(rect.height())
            }
        }
    }
}

fn slots(tools: u8) -> Vec<ToolSlot<u8>> {
    (0..tools).map(|id| ToolSlot::new(u32::from(id), vec![RailTool::new(id, craft_ui::runtime::commands::EditCommands::Undo)])).collect()
}

fn panels() -> Panels {
    Panels { slots: Tracked::new(slots(4)), last: Tracked::new(LastUsed::default()) }
}

/// What a trial sets on and reads from a [`Counted`] rail.
#[derive(Clone)]
struct RailState {
    /// The rail's version ([`DockPanels::content`]); `None` gives the rail none.
    version: Rc<Cell<Option<u64>>>,
    /// How many tools the rail holds.
    tools: Rc<Cell<u8>>,
    /// How many times the dock measured the rail.
    measures: Rc<Cell<usize>>,
    /// The rect the rail last showed in.
    shown: Rc<Cell<Rect>>,
    /// The `interact_size.y` of the `Ui` the dock is shown in; the rail's measure adds it to the rail's height.
    interact: Rc<Cell<f32>>,
    /// How many times the body of a panel other than the rail ran.
    others: Rc<Cell<usize>>,
}

impl RailState {
    fn height(&self) -> f32 {
        self.shown.get().height()
    }
}

/// A floating rail that counts its measures and records where it shows.
struct Counted {
    slots: Tracked<Vec<ToolSlot<u8>>>,
    last: Tracked<LastUsed<u8>>,
    state: RailState,
}

impl DockPanels<usize> for Counted {
    fn body(&mut self, _: &usize, _: &mut Ui, _: &mut BodyCx<'_>) {
        self.state.others.set(self.state.others.get() + 1);
    }

    fn content(&self, _: &usize) -> Option<u64> {
        self.state.version.get()
    }

    fn group_view(&mut self, panels: &[usize], _: usize, ui: &mut Ui, at: GroupAt, _: &mut BodyCx<'_>) -> Option<f32> {
        if panels.contains(&BESIDE) {
            return None;
        }
        let tools = self.state.tools.get();
        if self.slots.len() != usize::from(tools) {
            self.slots = Tracked::new(slots(tools));
        }
        let rail = ToolRail::new("Toolbar", &self.slots, &0u8, &self.last);
        match at {
            GroupAt::Measure(width) => {
                self.state.measures.set(self.state.measures.get() + 1);
                Some(rail.measure_rail(ui, width, |_, _| {}).y + ui.spacing().interact_size.y)
            }
            GroupAt::Show(rect) => {
                rail.show_rail(ui, |_, _| {});
                self.state.shown.set(rect);
                Some(rect.height())
            }
        }
    }
}

/// A settled dock whose one floating window holds a [`Counted`] rail of four tools at `version`.
fn counted(version: Option<u64>) -> (Fixture, RailState) {
    counted_with(version, Specs)
}

/// [`counted`] with the rail's spec from `specs`.
fn counted_with<S: PanelSpecs<usize> + 'static>(version: Option<u64>, specs: S) -> (Fixture, RailState) {
    counted_beside(version, specs, Vec::new())
}

/// [`counted_with`] with the windows `others` beside the rail's.
fn counted_beside<S: PanelSpecs<usize> + 'static>(version: Option<u64>, specs: S, others: Vec<Floating<usize>>) -> (Fixture, RailState) {
    let state = RailState {
        others: Rc::new(Cell::new(0)),
        version: Rc::new(Cell::new(version)),
        tools: Rc::new(Cell::new(4)),
        measures: Rc::new(Cell::new(0)),
        shown: Rc::new(Cell::new(Rect::NOTHING)),
        interact: Rc::new(Cell::new(18.0)),
    };
    let mut windows = vec![Floating::new(1, Column::new(vec![Group::new(vec![RAIL], 0)]).with_steps(1), WINDOW_AT)];
    windows.extend(others);
    let workspace = std::cell::RefCell::new(Arc::new(Workspace::new(Layout::new(None, windows))));
    let specs = Tracked::new(specs);
    let mut panels = Counted { slots: Tracked::new(slots(4)), last: Tracked::new(LastUsed::default()), state: state.clone() };
    let interact = state.interact.clone();
    let mut fixture = Fixture::new(move |ui| {
        ui.spacing_mut().interact_size.y = interact.get();
        let mut shown = workspace.borrow().clone();
        let _ = DockArea::new("Dock", Bind::bound(&mut shown), &specs, &mut panels, DockConfig::default().native_windows(false)).show(ui);
        *workspace.borrow_mut() = shown;
    });
    fixture.room(Vec2::new(600.0, 900.0));
    fixture.settle();
    (fixture, state)
}

/// A floating stepped window sizes itself to its rail's measured height. While the rail's version holds, the window at
/// rest keeps that height and does not measure the rail again; a new version measures it once more and the window
/// takes the new height.
#[trial]
fn a_floating_rail_at_rest_is_measured_again_only_when_its_version_changes() {
    let (mut fixture, state) = counted(Some(0));
    let before = state.height();
    assert!(before > 0.0, "the rail shows in the window");
    state.measures.set(0);
    fixture.idle(3);
    assert_eq!(state.measures.get(), 0, "an idle window keeps its rail's height");

    state.version.set(Some(1));
    fixture.idle(3);
    assert!(state.measures.get() > 0, "a new version measures the rail again");

    state.tools.set(12);
    state.version.set(Some(2));
    fixture.idle(3);
    assert!(state.height() > before, "the window grows to the taller rail: {before} to {}", state.height());
    state.measures.set(0);
    fixture.idle(3);
    assert_eq!(state.measures.get(), 0, "and the window at rest keeps the new height");
}

/// The replay audit runs a column that would replay; that run stands in for the replay, so the window at rest still
/// keeps its rail's height and does not measure the rail again.
#[trial]
fn a_floating_rail_at_rest_keeps_its_height_while_the_replay_audit_runs_its_column() {
    let (mut fixture, state) = counted(Some(0));
    audit_replays(fixture.ctx(), true);
    fixture.idle(3);
    state.measures.set(0);
    fixture.idle(3);
    audit_replays(fixture.ctx(), false);
    assert_eq!(state.measures.get(), 0, "an audit run of the column keeps the rail's height");
}

/// Input that reaches the window runs its column, and what the run shows can change without a new version (state the
/// version does not cover, such as a section the user opened). The next pass measures the rail again, and the window
/// takes the new height.
#[trial]
fn a_floating_rail_is_measured_again_after_input_runs_its_column() {
    let (mut fixture, state) = counted(Some(0));
    let before = state.height();
    fixture.idle(3);
    state.tools.set(12);
    state.measures.set(0);
    fixture.frame(vec![moved(state.shown.get().center())]).idle(3);
    assert!(state.measures.get() > 0, "the run under the pointer measures the rail again");
    assert!(state.height() > before, "the window grows to the taller rail: {before} to {}", state.height());
}

/// Input that runs another window's column leaves the rail alone: only a run of its own column measures it again.
#[trial]
fn a_floating_rail_is_not_measured_again_when_another_window_runs() {
    let other = Floating::new(2, Column::new(vec![Group::new(vec![BESIDE], 0)]), BESIDE_AT);
    let (mut fixture, state) = counted_beside(Some(0), Specs, vec![other]);
    fixture.idle(3);
    state.measures.set(0);
    state.others.set(0);
    fixture.frame(vec![moved(BESIDE_AT.center())]).idle(3);
    assert!(state.others.get() > 0, "the pointer runs the other window's column");
    assert_eq!(state.measures.get(), 0, "the rail keeps its height");
}

/// A rail without a version is measured every pass, since the dock cannot tell when its content changes: a rail that
/// grows without a version still resizes its window.
#[trial]
fn a_floating_rail_without_a_version_is_measured_every_pass() {
    let (mut fixture, state) = counted(None);
    let before = state.height();
    state.measures.set(0);
    fixture.idle(3);
    assert!(state.measures.get() >= 3, "each pass measures the rail: {} measures in 3 passes", state.measures.get());
    state.tools.set(12);
    fixture.idle(3);
    assert!(state.height() > before, "the window grows to the taller rail: {before} to {}", state.height());
}

/// A rail that is the app's own egui code (`PanelSpec::host_body`) is measured with the style of the `Ui` the dock is
/// shown in. A change to that style measures the rail again while its version holds, and the window takes the new
/// height.
#[trial]
fn a_floating_host_rail_is_measured_again_when_the_outer_style_changes() {
    let (mut fixture, state) = counted_with(Some(0), HostSpecs);
    let before = state.height();
    fixture.idle(3);
    state.interact.set(60.0);
    state.measures.set(0);
    fixture.idle(3);
    assert!(state.measures.get() > 0, "a new outer style measures the rail again");
    assert!(state.height() > before, "the window grows with the taller measure: {before} to {}", state.height());
}

/// What a trial reads from the dock of [`stored_at`].
struct Stored {
    /// The workspace the dock edits.
    workspace: Rc<RefCell<Arc<Workspace<usize>>>>,
    /// The rect of the window's right resize grip in the latest pass.
    grip: Rc<Cell<Option<Rect>>>,
    /// Whether the dock reported a fit in any pass.
    proposed_fit: Rc<Cell<bool>>,
}

/// The panel [`FixedSpecs`] does not let move.
const FIXED: usize = 2;

/// The movable tab hidden in [`WorkspaceMode::HiddenTab`].
const OTHER: usize = 3;

thread_local! {
    /// Reads of the fixed panel's permissions on this trial's thread.
    static FIXED_PERMISSION_READS: Cell<usize> = const { Cell::new(0) };
}

/// The rail's specs and its companion tabs' specs, with [`FIXED`] not movable.
#[derive(craft_ui::contract::PlainData)]
struct FixedSpecs;

impl PanelSpecs<usize> for FixedSpecs {
    fn spec(&self, panel: &usize) -> PanelSpec {
        match *panel {
            FIXED => PanelSpec::new("Fixed"),
            OTHER => PanelSpec::new("Other"),
            _ => Specs.spec(panel),
        }
    }

    fn permissions(&self, panel: &usize) -> Permissions {
        if *panel == FIXED {
            FIXED_PERMISSION_READS.set(FIXED_PERMISSION_READS.get() + 1);
        }
        let mut rights = Permissions::ALL;
        rights.movable = *panel != FIXED;
        rights
    }
}

/// A settled dock whose one floating window holds a [`Counted`] rail of four tools at version 0. The window starts
/// with rect `at`, and the settled workspace may already hold the fitted rect.
fn stored_at(at: Rect) -> (Fixture, Stored, RailState) {
    stored_with(at, WorkspaceMode::Bound)
}

/// How the host presents the workspace and which changes it allows.
enum WorkspaceMode {
    /// The dock edits the bound workspace.
    Bound,
    /// The window's group also holds the movable tab [`OTHER`], which the dock hides.
    HiddenTab,
    /// The window's group also shows the tab [`FIXED`], which may not move.
    FixedTab,
    /// The dock shows the workspace as given, and the host never installs its edits.
    Given,
    /// The binding's check writes its own rect for the window in place of each fit.
    Checked,
}

/// A settled dock as in [`stored_at`], with the workspace and panels presented according to `mode`. The window
/// starts with rect `at`, and the settled workspace may already hold the fitted rect.
fn stored_with(at: Rect, mode: WorkspaceMode) -> (Fixture, Stored, RailState) {
    let state = RailState {
        version: Rc::new(Cell::new(Some(0))),
        tools: Rc::new(Cell::new(4)),
        measures: Rc::new(Cell::new(0)),
        shown: Rc::new(Cell::new(Rect::NOTHING)),
        interact: Rc::new(Cell::new(18.0)),
        others: Rc::new(Cell::new(0)),
    };
    let tabs = match mode {
        WorkspaceMode::HiddenTab => vec![RAIL, OTHER],
        WorkspaceMode::FixedTab => vec![RAIL, FIXED],
        _ => vec![RAIL],
    };
    let layout = Layout::new(None, vec![Floating::new(1, Column::new(vec![Group::new(tabs, 0)]).with_steps(1), at)]);
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(layout))));
    let specs = Tracked::new(FixedSpecs);
    let keep = Tracked::new(BTreeSet::from([PanelKey::of(&RAIL)]));
    let mut panels = Counted { slots: Tracked::new(slots(4)), last: Tracked::new(LastUsed::default()), state: state.clone() };
    let grip = Rc::new(Cell::new(None));
    let proposed_fit = Rc::new(Cell::new(false));
    let (edited, drawn) = (workspace.clone(), grip.clone());
    let proposed = Rc::clone(&proposed_fit);
    let mut fixture = Fixture::new(move |ui| {
        let mut shown = edited.borrow().clone();
        let hide = if matches!(mode, WorkspaceMode::HiddenTab) { HidePanels::Except(&keep) } else { HidePanels::None };
        let config = DockConfig::default().native_windows(false);
        let bind = match mode {
            WorkspaceMode::Given => Bind::given(Arc::clone(&shown)),
            WorkspaceMode::Checked => {
                let previous = shown.layout().floating[0].rect;
                Bind::bound(&mut shown).check_with(previous, |previous, proposed| {
                    // Alternate between two tall rects so every fit writes a different workspace.
                    let height = if previous.height() > WINDOW_AT.height() { WINDOW_AT.height() } else { WINDOW_AT.height() + 10.0 };
                    let rect = Rect::from_min_size(previous.min, Vec2::new(previous.width(), height));
                    let mut fixed = Arc::clone(proposed);
                    Arc::make_mut(&mut fixed)
                        .apply(Action::move_floating(RAIL, rect), false, |_| Permissions::ALL)
                        .expect("the check fits the window");
                    Validity::Fix(fixed)
                })
            }
            WorkspaceMode::Bound | WorkspaceMode::HiddenTab | WorkspaceMode::FixedTab => Bind::bound(&mut shown),
        };
        let output = DockArea::new("Dock", bind, &specs, &mut panels, config).hide(hide).show(ui);
        if output.actions.iter().any(|action| matches!(action, Action::MoveFloating { panel: RAIL, .. })) {
            proposed.set(true);
        }
        let right = output.sources.iter().find(|source| matches!(source.kind, SourceKind::WindowResize(RAIL, ResizeEdge::Right)));
        drawn.set(right.map(|source| source.rect));
        *edited.borrow_mut() = shown;
    });
    fixture.room(Vec2::new(600.0, 900.0));
    fixture.settle();
    (fixture, Stored { workspace, grip, proposed_fit }, state)
}

/// The rect the workspace stores for the one floating window.
fn stored(workspace: &RefCell<Arc<Workspace<usize>>>) -> Rect {
    let workspace = workspace.borrow();
    workspace.layout().floating.first().map(|window| window.rect).unwrap_or_else(|| panic!("the window floats"))
}

/// The window's surface: the widest opaque rect painted with its top left corner at `at`.
fn surface_at(shapes: &[(Rect, egui::Shape)], at: Pos2) -> Rect {
    let rects = shapes.iter().filter_map(|(_, shape)| if let egui::Shape::Rect(rect) = shape { Some(rect) } else { None });
    let at_place = rects.filter(|rect| rect.fill.a() == 255 && (rect.rect.min - at).length() < 1.0).map(|rect| rect.rect);
    at_place.max_by(|a, b| a.area().total_cmp(&b.area())).unwrap_or_else(|| panic!("the window's surface is painted at {at:?}"))
}

/// A floating rail whose stored rect holds another size than the one its content shows it at (a new toolbar stored at
/// the float size, a copy that kept its source's width and took a default height) records the size it shows at, at
/// the same place, so its move and its drop outline take that size. A window at rest at that size edits nothing more.
#[trial]
fn a_floating_rail_records_the_size_it_shows_at() {
    let short = Rect::from_min_size(WINDOW_AT.min, Vec2::new(200.0, 60.0));
    for at in [WINDOW_AT, short] {
        let (mut fixture, dock, _) = stored_at(at);
        let shown = surface_at(&fixture.frame_clipped_shapes(), at.min);
        assert!((shown.size() - at.size()).length() > 1.0, "the rail shows at {:?}, not the stored {:?}", shown.size(), at.size());
        let rect = stored(&dock.workspace);
        assert!((rect.min - at.min).length() <= 0.5, "the window keeps its place: {:?} to {:?}", at.min, rect.min);
        assert!((rect.size() - shown.size()).length() <= 0.5, "the stored size {:?} is the shown {:?}", rect.size(), shown.size());

        let before = dock.workspace.borrow().clone();
        fixture.idle(3);
        assert!(Arc::ptr_eq(&before, &dock.workspace.borrow()), "a window at rest at its shown size edits nothing");
    }
}

/// A rail that grows records its window's new size.
#[trial]
fn a_floating_rail_that_grows_records_its_new_size() {
    let (mut fixture, dock, state) = stored_at(WINDOW_AT);
    let before = stored(&dock.workspace);
    state.tools.set(12);
    state.version.set(Some(1));
    fixture.idle(3);
    let shown = surface_at(&fixture.frame_clipped_shapes(), WINDOW_AT.min);
    let rect = stored(&dock.workspace);
    assert!(rect.height() > before.height(), "the stored rect grows with the rail: {before:?} to {rect:?}");
    assert!((rect.size() - shown.size()).length() <= 0.5, "the stored size {:?} is the shown {:?}", rect.size(), shown.size());
}

/// A floating rail with a hidden tab keeps its stored rect and the dock at rest asks for no further passes.
#[trial]
fn a_floating_rail_with_a_hidden_tab_keeps_its_rect_and_rests() {
    let (mut fixture, dock, _) = stored_with(WINDOW_AT, WorkspaceMode::HiddenTab);
    let shown = surface_at(&fixture.frame_clipped_shapes(), WINDOW_AT.min);
    assert!((shown.size() - WINDOW_AT.size()).length() > 1.0, "the rail shows at {:?}, not the stored rect", shown.size());
    fixture.idle(2);
    assert!(!dock.proposed_fit.get(), "the dock proposes no fit for a window with a hidden tab");
    assert_eq!(stored(&dock.workspace), WINDOW_AT, "the window keeps its stored rect");
    assert!(!fixture.repaint_requested(), "the dock at rest asks for no further passes");
}

/// A floating rail with a tab that may not move keeps its stored rect without proposing a fit.
#[trial]
fn a_floating_rail_with_a_fixed_tab_keeps_its_rect() {
    let (mut fixture, dock, _) = stored_with(WINDOW_AT, WorkspaceMode::FixedTab);
    let shown = surface_at(&fixture.frame_clipped_shapes(), WINDOW_AT.min);
    assert!((shown.size() - WINDOW_AT.size()).length() > 1.0, "the rail shows at {:?}, not the stored rect", shown.size());

    // The dock keeps the fixed panel's permissions at rest. Applying a proposed move reads them again before refusing it.
    FIXED_PERMISSION_READS.set(0);
    fixture.idle(2);
    assert_eq!(FIXED_PERMISSION_READS.get(), 0, "the dock attempts no fit for a window with a fixed tab");
    assert!(!dock.proposed_fit.get(), "the dock reports no fit for a window with a fixed tab");
    assert_eq!(stored(&dock.workspace), WINDOW_AT, "the window keeps its stored rect");
}

/// A given workspace whose host does not install the dock's edits keeps the stored rect, and the dock at rest asks for
/// no further passes while it proposes the size again.
#[trial]
fn a_given_floating_rail_the_host_does_not_install_rests() {
    let (mut fixture, dock, _) = stored_with(WINDOW_AT, WorkspaceMode::Given);
    fixture.idle(2);
    assert!(dock.proposed_fit.get(), "the dock proposes a fit to the host");
    assert_eq!(stored(&dock.workspace), WINDOW_AT, "the host keeps the stored rect");
    assert!(!fixture.repaint_requested(), "the dock at rest asks for no further passes");
}

/// A binding check can write a new workspace while keeping the stored height different from the rail's height.
#[trial]
fn a_floating_rail_whose_fit_is_normalized_rests() {
    let (mut fixture, dock, _) = stored_with(WINDOW_AT, WorkspaceMode::Checked);
    let shown = surface_at(&fixture.frame_clipped_shapes(), WINDOW_AT.min);
    fixture.idle(1);
    let rect = stored(&dock.workspace);
    assert!(dock.proposed_fit.get(), "the dock proposes a fit, which the check replaces");
    assert!(rect.height() > shown.height() + 0.5, "the check keeps the stored window taller than the rail: {rect:?}");
    assert!(!fixture.repaint_requested(), "the normalized fit asks for no further passes");
}

/// A drag of the window's right side sets more steps, and the resize records the size of those steps as it ends.
#[trial]
fn a_floating_rail_resize_records_the_size_of_its_steps() {
    let (mut fixture, dock, _) = stored_at(WINDOW_AT);
    let before = stored(&dock.workspace);
    let grip = dock.grip.get().unwrap_or_else(|| panic!("the window has a right grip")).center();
    let end = grip + Vec2::new(before.width() * 2.0, 0.0);
    for events in [vec![moved(grip)], vec![press(grip)], vec![moved(grip.lerp(end, 0.5))], vec![moved(end)], vec![release(end)]] {
        fixture.frame(events);
    }
    let rect = stored(&dock.workspace);
    assert!(rect.width() > before.width(), "the resize sets more steps: {before:?} to {rect:?}");
    fixture.idle(1);
    let shown = surface_at(&fixture.frame_clipped_shapes(), WINDOW_AT.min);
    assert!((rect.size() - shown.size()).length() <= 0.5, "the resize records the shown {:?}, not {:?}", shown.size(), rect.size());
}

/// The window's own surface: the rect painted at its place with an opaque fill and round corners.
fn window_of(shapes: &[(Rect, egui::Shape)]) -> egui::epaint::RectShape {
    let mut rects = shapes.iter().filter_map(|(_, shape)| if let egui::Shape::Rect(rect) = shape { Some(rect) } else { None });
    let window = rects.find(|rect| rect.fill.a() == 255 && (rect.rect.min - WINDOW_AT.min).length() < 1.0 && rect.corner_radius.sw > 0);
    window.cloned().unwrap_or_else(|| panic!("the window's surface is painted at {WINDOW_AT:?}"))
}

/// The opaque rect surfaces that reach a lower corner of `window` with a smaller radius there than the window's.
fn square_at_the_foot(shapes: &[(Rect, egui::Shape)], window: &egui::epaint::RectShape) -> Vec<String> {
    let near = |a: egui::Pos2, b: egui::Pos2| (a - b).length() <= 0.75;
    let (rect, radius) = (window.rect, window.corner_radius);
    let mut out = Vec::new();
    for (_, shape) in shapes {
        let egui::Shape::Rect(inner) = shape else { continue };
        if inner.fill.a() < 255 || inner.rect == rect {
            continue;
        }
        let left = near(inner.rect.left_bottom(), rect.left_bottom()) && inner.corner_radius.sw < radius.sw;
        let right = near(inner.rect.right_bottom(), rect.right_bottom()) && inner.corner_radius.se < radius.se;
        if left || right {
            out.push(format!("{:?} {:?}", inner.rect, inner.corner_radius));
        }
    }
    out
}

fn shown(rounded: bool) -> Vec<(Rect, egui::Shape)> {
    let layout = Layout::new(None, vec![Floating::new(1, Column::new(vec![Group::new(vec![RAIL], 0)]).with_steps(1), WINDOW_AT)]);
    let workspace = std::cell::RefCell::new(Arc::new(Workspace::new(layout)));
    let specs = Tracked::new(Specs);
    let mut panels = panels();
    let mut fixture = Fixture::new(move |ui| {
        let mut shown = workspace.borrow().clone();
        let config = DockConfig::default().native_windows(false).floating_grip(true).floating_rounded_body(rounded);
        let _ = DockArea::new("Dock", Bind::bound(&mut shown), &specs, &mut panels, config).show(ui);
        *workspace.borrow_mut() = shown;
    });
    fixture.room(Vec2::new(600.0, 600.0));
    fixture.settle();
    fixture.frame_clipped_shapes()
}

/// A floating tool rail (production's quick toolbar) is one rounded piece: the dock column and the rail's chrome inside
/// the window keep to its rounded lower corners, and the window's edge is drawn again over them. Without the opt-in the
/// inner surfaces run square to the window's foot, over its corners.
#[trial]
fn a_rounded_window_body_keeps_its_surfaces_inside_the_rounded_corners() {
    let plain = shown(false);
    let window = window_of(&plain);
    assert!(!square_at_the_foot(&plain, &window).is_empty(), "by default the inner surfaces run square to the window's foot");

    let rounded = shown(true);
    let window = window_of(&rounded);
    let square = square_at_the_foot(&rounded, &window);
    assert!(square.is_empty(), "no inner surface squares a corner of {:?}: {square:?}", window.rect);
    let rect_at = |at: usize| if let Some((_, egui::Shape::Rect(rect))) = rounded.get(at) { Some(rect) } else { None };
    let edge = (0..rounded.len())
        .rev()
        .find(|at| rect_at(*at).is_some_and(|rect| rect.rect == window.rect && rect.fill.a() == 0 && rect.stroke.width > 0.0));
    let inner = (0..rounded.len()).rev().find(|at| {
        rect_at(*at).is_some_and(|rect| {
            rect.fill.a() == 255 && rect.rect != window.rect && window.rect.contains_rect(rect.rect) && rect.rect.width() >= window.rect.width() - 1.0
        })
    });
    assert!(edge.zip(inner).is_some_and(|(edge, inner)| edge > inner), "the window's edge ({edge:?}) is drawn over the inner surfaces ({inner:?})");
}

/// The rail of [`Specs`] in a compact window (`PanelSpec::compact_window`) when `compact`, with a double arrow that
/// switches its steps, as a toolbar's that never collapses.
#[derive(Clone, Copy, craft_ui::contract::PlainData)]
struct StripSpecs {
    compact: bool,
}

impl PanelSpecs<usize> for StripSpecs {
    fn spec(&self, panel: &usize) -> PanelSpec {
        let spec = Specs.spec(panel);
        if self.compact { spec.compact_window() } else { spec }
    }

    fn permissions(&self, _: &usize) -> Permissions {
        Permissions::ALL.collapses(false)
    }
}

/// A rail that records the height the dock last measured it at and the rect it last showed in. With `rows` it
/// measures that tall instead of as tall as its tools' rows.
struct Recorded {
    slots: Tracked<Vec<ToolSlot<u8>>>,
    last: Tracked<LastUsed<u8>>,
    rows: Option<f32>,
    measured: Rc<Cell<f32>>,
    shown: Rc<Cell<Rect>>,
}

impl DockPanels<usize> for Recorded {
    fn body(&mut self, _: &usize, _: &mut Ui, _: &mut BodyCx<'_>) {}

    fn group_view(&mut self, panels: &[usize], _: usize, ui: &mut Ui, at: GroupAt, _: &mut BodyCx<'_>) -> Option<f32> {
        if !panels.contains(&RAIL) {
            return None;
        }
        let rail = ToolRail::new("Toolbar", &self.slots, &0u8, &self.last);
        match at {
            GroupAt::Measure(width) => {
                let height = self.rows.unwrap_or_else(|| rail.measure_rail(ui, width, |_, _| {}).y);
                self.measured.set(height);
                Some(height)
            }
            GroupAt::Show(rect) => {
                rail.show_rail(ui, |_, _| {});
                self.shown.set(rect);
                Some(rect.height())
            }
        }
    }
}

/// What a trial reads from the dock of [`rail_window`].
struct RailWindow {
    /// The workspace the dock edits.
    workspace: Rc<RefCell<Arc<Workspace<usize>>>>,
    /// The height the dock last measured the rail at.
    measured: Rc<Cell<f32>>,
    /// The rect the rail last showed in.
    shown: Rc<Cell<Rect>>,
    /// The height above the body of a window in the app window under a title row with no rule
    /// (`DockSizes::window_chrome_ruled`).
    band: Rc<Cell<f32>>,
    /// Where the dock reported the rail's grip strip (`SourceKind::GroupBar`) in the latest pass.
    grip: Rc<Cell<Option<Rect>>>,
    /// The height of a minimized group (`DockSizes::strip`).
    strip: Rc<Cell<f32>>,
}

impl RailWindow {
    /// Minimizes or opens the rail's group in the workspace, as a saved layout or the app does.
    fn set_minimized(&self, on: bool) {
        let mut workspace = self.workspace.borrow_mut();
        let _ = Arc::make_mut(&mut *workspace).apply(Action::set_minimized(RAIL, on), false, |_| Permissions::ALL).expect("the group takes it");
    }

    fn minimized(&self) -> bool {
        let workspace = self.workspace.borrow();
        let layout = workspace.layout();
        layout.place(&RAIL).and_then(|place| layout.group(&place)).is_some_and(|group| group.minimized)
    }
}

/// A settled dock whose one floating window holds a [`Recorded`] rail of four tools in `steps` columns (a column with
/// no steps when `None`), in a compact window when `compact`.
fn rail_window(steps: Option<u16>, compact: bool) -> (Fixture, RailWindow) {
    rail_window_with(steps, compact, None, DockConfig::default())
}

/// [`rail_window`] with a rail that measures `rows` tall when given, in a dock with `config` whose windows show in the
/// app window.
fn rail_window_with(steps: Option<u16>, compact: bool, rows: Option<f32>, config: DockConfig) -> (Fixture, RailWindow) {
    let column = Column::new(vec![Group::new(vec![RAIL], 0)]);
    let column = match steps {
        Some(steps) => column.with_steps(steps),
        None => column,
    };
    rail_dock(Layout::new(None, vec![Floating::new(1, column, WINDOW_AT)]), compact, rows, config)
}

/// The settled dock of `layout`, which holds a [`Recorded`] rail, as [`rail_window_with`] makes it.
fn rail_dock(layout: Layout<usize>, compact: bool, rows: Option<f32>, config: DockConfig) -> (Fixture, RailWindow) {
    let config = config.native_windows(false);
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(layout))));
    let specs = Tracked::new(StripSpecs { compact });
    let (measured, shown) = (Rc::new(Cell::new(0.0)), Rc::new(Cell::new(Rect::NOTHING)));
    let mut panels = Recorded {
        slots: Tracked::new(slots(4)),
        last: Tracked::new(LastUsed::default()),
        rows,
        measured: Rc::clone(&measured),
        shown: Rc::clone(&shown),
    };
    let (band, grip) = (Rc::new(Cell::new(0.0)), Rc::new(Cell::new(None)));
    let strip = Rc::new(Cell::new(0.0));
    let (edited, chrome, bar, low) = (Rc::clone(&workspace), Rc::clone(&band), Rc::clone(&grip), Rc::clone(&strip));
    let mut fixture = Fixture::new(move |ui| {
        chrome.set(DockSizes::of_scope(ui).window_chrome_ruled(true, false));
        low.set(DockSizes::of_scope(ui).strip);
        let mut shown = edited.borrow().clone();
        let output = DockArea::new("Dock", Bind::bound(&mut shown), &specs, &mut panels, config.clone()).show(ui);
        bar.set(output.sources.iter().find(|source| matches!(source.kind, SourceKind::GroupBar(RAIL))).map(|source| source.rect));
        *edited.borrow_mut() = shown;
    });
    fixture.room(Vec2::new(600.0, 900.0));
    fixture.settle();
    (fixture, RailWindow { workspace, measured, shown, band, grip, strip })
}

/// While its group is minimized, a rail that the host draws shows its grip alone, as tall as the tab strip of any other
/// minimized group: in an ordinary and in a compact floating window, which are then that much lower, and in a docked
/// column. A double click on that grip, or Enter or Space on it, opens the group, and the rail shows where it did. On the grip of an open rail a
/// double click changes nothing.
#[trial]
fn a_minimized_rail_the_host_draws_shows_its_grip_alone() {
    let floating = |steps: u16| {
        let column = Column::new(vec![Group::new(vec![RAIL], 0)]).with_steps(steps);
        Layout::new(None, vec![Floating::new(1, column, WINDOW_AT)])
    };
    let rail = Column::new(vec![Group::new(vec![RAIL], 0), Group::new(vec![OTHER], 0)]).with_steps(1);
    let docked = Layout::new(
        Some(Node::split(Axis::X, SplitSize::FixedFirst(WINDOW_AT.width()), Node::dock(DockEdge::Start, vec![rail]), Node::tabs(vec![BESIDE], 0))),
        Vec::new(),
    );
    let cases = [("one step", floating(1), false), ("four steps", floating(4), false), ("compact", floating(1), true), ("docked", docked, false)];
    for (case, layout, compact) in cases {
        let (mut fixture, dock) = rail_dock(layout, compact, None, DockConfig::default());
        let (open, grip) = (dock.shown.get(), dock.grip.get().unwrap_or_else(|| panic!("{case}: the open rail shows its grip strip")));
        let strip = dock.strip.get();
        assert!(open.height() > strip, "{case}: the open rail ({open:?}) is taller than a strip ({strip})");
        fixture.click_at(grip.center()).click_at(grip.center()).settle();
        assert!(!dock.minimized(), "{case}: a double click on the grip of an open rail does not minimize it");

        dock.set_minimized(true);
        fixture.settle();
        dock.shown.set(Rect::NOTHING);
        fixture.idle(3);
        assert_eq!(dock.shown.get(), Rect::NOTHING, "{case}: the host's view does not show while its group is minimized");
        let shut = dock.grip.get().unwrap_or_else(|| panic!("{case}: the minimized rail shows its grip"));
        assert!((shut.height() - strip).abs() <= 0.5, "{case}: the grip ({shut:?}) is as tall as a strip ({strip})");
        assert!((shut.min - grip.min).length() <= 0.5, "{case}: the grip stays where it was: {grip:?} to {shut:?}");
        if case != "docked" {
            let window = surface_at(&fixture.frame_clipped_shapes(), WINDOW_AT.min);
            assert!((window.bottom() - shut.bottom()).abs() <= 0.5, "{case}: the window ({window:?}) ends under the grip ({shut:?})");
        }

        fixture.click_at(shut.center()).click_at(shut.center()).settle();
        assert!(!dock.minimized(), "{case}: a double click on the grip opens the group");
        assert!((dock.shown.get().min - open.min).length() <= 0.5, "{case}: the rail shows where it did: {open:?} to {:?}", dock.shown.get());
        assert!((dock.shown.get().size() - open.size()).length() <= 0.5, "{case}: the rail has its size back: {open:?}");

        for key in [Key::Enter, Key::Space] {
            dock.set_minimized(true);
            fixture.settle();
            let shut = dock.grip.get().unwrap_or_else(|| panic!("{case}: the minimized rail shows its grip"));
            let on_grip = |fixture: &Fixture| {
                let stop = fixture.focused().and_then(|id| fixture.node_of(id));
                stop.is_some_and(|stop| (stop.rect.center() - shut.center()).length() <= 0.5)
            };
            let mut stops = Vec::new();
            for _ in 0..16 {
                if !on_grip(&fixture) {
                    fixture.key(Key::Tab, Modifiers::NONE).settle();
                    let rect = fixture.focused().and_then(|id| fixture.node_of(id)).map(|stop| stop.rect);
                    stops.push((fixture.focused_stop(), rect));
                }
            }
            assert!(on_grip(&fixture), "{case}, {key:?}: Tab reaches the grip at {shut:?}: {stops:?}");
            fixture.key(key, Modifiers::NONE).settle();
            assert!(!dock.minimized(), "{case}: {key:?} on the grip opens the group");
        }
    }
}

/// A rail alone in a compact window whose band holds the grip mark, at two steps and at four, shows at the height it
/// measures, from under the window's band to its foot, with no grip strip of its own: the window is the band and the
/// rail's rows. The band holds the grip mark, Close and the double arrow. An ordinary window keeps more than that band
/// above its rail: the rule and the grip strip.
#[trial]
fn a_compact_rail_window_is_its_band_and_its_rails_rows() {
    for steps in [2, 4] {
        let (mut fixture, compact) = rail_window(Some(steps), true);
        let window = surface_at(&fixture.frame_clipped_shapes(), WINDOW_AT.min);
        let (rail, measured, band) = (compact.shown.get(), compact.measured.get(), compact.band.get());
        assert!((rail.height() - measured).abs() <= 0.5, "{steps} steps: the rail shows at its measured height {measured}: {rail:?}");
        assert!((window.bottom() - rail.bottom()).abs() <= 0.5, "{steps} steps: the rail reaches the window's foot: {rail:?} in {window:?}");
        assert!(
            (window.height() - (band + measured)).abs() <= 0.5,
            "{steps} steps: the window ({window:?}) is its band ({band}) and the rail's rows ({measured})"
        );
        assert_eq!(compact.grip.get(), None, "{steps} steps: the rail shows no grip strip of its own");
        for name in ["Move panel window", "Close", "Show in one column"] {
            let part = fixture.by_label(name).unwrap_or_else(|| panic!("{steps} steps: the band shows {name}")).rect;
            assert!(
                window.top() <= part.top() && part.bottom() <= rail.top() + 0.5,
                "{steps} steps: {name} ({part:?}) stands in the band above the rail ({rail:?})"
            );
        }

        let (mut fixture, ordinary) = rail_window(Some(steps), false);
        let window = surface_at(&fixture.frame_clipped_shapes(), WINDOW_AT.min);
        let above = ordinary.shown.get().top() - window.top();
        assert!(ordinary.grip.get().is_some(), "{steps} steps: an ordinary window's rail shows its grip strip");
        assert!(above > band + 0.5, "{steps} steps: an ordinary window keeps more ({above}) than the band ({band}) above its rail");
    }
}

/// Close and the double arrow fill the band of a one-column compact window and leave no room for the grip mark, so
/// the rail keeps its grip strip under the band: the window is the band, the grip strip and the rail's rows. At each
/// width the window shows one move handle: the grip mark in its band or the rail's grip strip.
#[trial]
fn a_one_column_compact_rail_window_keeps_the_rails_grip_strip_under_its_band() {
    let (mut fixture, compact) = rail_window(Some(1), true);
    let window = surface_at(&fixture.frame_clipped_shapes(), WINDOW_AT.min);
    let (rail, measured, band) = (compact.shown.get(), compact.measured.get(), compact.band.get());
    let grip = compact.grip.get().unwrap_or_else(|| panic!("the rail shows its grip strip"));
    for name in ["Close", "Show in two columns"] {
        let part = fixture.by_label(name).unwrap_or_else(|| panic!("the band shows {name}")).rect;
        assert!(
            window.top() <= part.top() && part.bottom() <= grip.top() + 0.5,
            "{name} ({part:?}) stands in the band above the grip strip ({grip:?})"
        );
    }
    assert!(fixture.by_label("Move panel window").is_none(), "the band shows no grip mark");
    assert!(grip.bottom() <= rail.top() + 0.5, "the grip strip ({grip:?}) stands above the rail ({rail:?})");
    assert!((rail.height() - measured).abs() <= 0.5, "the rail shows at its measured height {measured}: {rail:?}");
    assert!((window.bottom() - rail.bottom()).abs() <= 0.5, "the rail reaches the window's foot: {rail:?} in {window:?}");
    assert!(
        (window.height() - (band + grip.height() + measured)).abs() <= 0.5,
        "the window ({window:?}) is its band ({band}), the grip strip ({grip:?}) and the rail's rows ({measured})"
    );
    for steps in [1, 2, 4] {
        let (fixture, compact) = rail_window(Some(steps), true);
        let mark = fixture.by_label("Move panel window").is_some();
        assert_ne!(mark, compact.grip.get().is_some(), "{steps} steps: the window shows one move handle (grip mark: {mark})");
    }
}

/// The band of a compact rail window works as a title row: its double arrow switches the rail between one and two
/// steps, and its Close closes the window.
#[trial]
fn the_band_of_a_compact_rail_window_switches_its_steps_and_closes_it() {
    let (mut fixture, compact) = rail_window(Some(1), true);
    for (name, expected) in [("Show in two columns", 2), ("Show in one column", 1)] {
        let arrow = fixture.by_label(name).unwrap_or_else(|| panic!("the band shows the double arrow named {name}"));
        fixture.click(&arrow).settle();
        assert_eq!(steps_of(&compact.workspace), Some(expected), "the double arrow switches the steps");
    }
    let close = fixture.by_label("Close").unwrap_or_else(|| panic!("the band shows Close"));
    fixture.click(&close).settle();
    assert!(compact.workspace.borrow().layout().floating.is_empty(), "Close closes the window");
}

/// The steps the workspace stores for the one floating window's column.
fn steps_of(workspace: &RefCell<Arc<Workspace<usize>>>) -> Option<u16> {
    workspace.borrow().layout().floating.first().and_then(|window| window.column.steps)
}

/// A compact rail window moves by its move handle and keeps its steps: at one column by the rail's grip strip, at four
/// steps by the grip mark in its band.
#[trial]
fn a_compact_rail_window_moves_by_its_move_handle() {
    for steps in [1, 4] {
        let (mut fixture, compact) = rail_window(Some(steps), true);
        let handle = match compact.grip.get() {
            Some(grip) if steps == 1 => grip.center(),
            _ => fixture.by_label("Move panel window").unwrap_or_else(|| panic!("{steps} steps: the band shows the grip mark")).rect.center(),
        };
        let before = stored(&compact.workspace);
        let by = Vec2::new(120.0, 60.0);
        fixture.drag_at(handle, by).settle();
        let after = stored(&compact.workspace);
        assert!(
            ((after.min - before.min) - by).length() <= 1.0,
            "{steps} steps: a drag from {handle:?} moves the window by {by:?}: {before:?} to {after:?}"
        );
        assert_eq!(steps_of(&compact.workspace), Some(steps), "{steps} steps: the window keeps its steps");
    }
}

/// A compact window whose rail column has no steps keeps the height it was given instead of fitting the rail's rows,
/// so its rail keeps the grip strip and the column's least height under the band.
#[trial]
fn a_compact_window_whose_rail_has_no_steps_keeps_the_rails_grip_strip() {
    let (mut fixture, compact) = rail_window(None, true);
    let window = surface_at(&fixture.frame_clipped_shapes(), WINDOW_AT.min);
    assert!(fixture.by_label("Close").is_some(), "the band shows Close");
    assert!(compact.grip.get().is_some(), "the rail shows its grip strip");
    let above = compact.shown.get().top() - window.top();
    assert!(above > compact.band.get() + 0.5, "the grip strip stands between the band ({}) and the rail ({above})", compact.band.get());
}

/// A grip title row (`DockConfig::floating_grip`) takes precedence over a compact band, and the rail under it keeps
/// its grip strip, as under any grip title row.
#[trial]
fn a_grip_title_row_keeps_a_compact_rails_grip_strip() {
    let (fixture, compact) = rail_window_with(Some(4), true, None, DockConfig::default().floating_grip(true));
    assert!(fixture.by_label("Close").is_none(), "the grip title row shows no Close");
    assert!(compact.grip.get().is_some(), "the rail keeps its grip strip");
}

/// A stepped window's column lays its groups out at least at their least heights and scrolls them in a shorter body,
/// so a window whose rail measures shorter than that is as tall as those heights, and the rail shows whole inside it,
/// in an ordinary window and in a one-column compact one. A rail alone in a compact window whose band holds the grip
/// mark keeps no least height: its window is its band and the rows the rail measures.
#[trial]
fn a_stepped_window_holds_its_groups_least_heights_unless_its_rail_fills_a_compact_window() {
    let rows = 8.0;
    for compact in [false, true] {
        let (mut fixture, short) = rail_window_with(Some(1), compact, Some(rows), DockConfig::default());
        let window = surface_at(&fixture.frame_clipped_shapes(), WINDOW_AT.min);
        let rail = short.shown.get();
        assert!(rail.bottom() <= window.bottom() + 0.5, "compact {compact}: the rail ({rail:?}) shows whole inside the window ({window:?})");
        assert!(rail.height() > rows + 0.5, "compact {compact}: the rail ({rail:?}) takes its group's least height, not the {rows} it measures");
    }
    let (mut fixture, bare) = rail_window_with(Some(4), true, Some(rows), DockConfig::default());
    let window = surface_at(&fixture.frame_clipped_shapes(), WINDOW_AT.min);
    let band = bare.band.get();
    assert!((window.height() - (band + rows)).abs() <= 0.5, "the window ({window:?}) is its band ({band}) and the rail's {rows}");
}
