//! A floating tool rail window: the window and every surface its content paints keep the window's rounded corners, and
//! the window sizes itself to its rail's measured height and records that size in the workspace.

use craft_behavior::dock::{Action, Column, Floating, Group, Layout, Permissions, Workspace};
use craft_ui::contract::{Bind, BodyCx, Tracked, Validity};
use craft_ui::docking::{DockConfig, DockGrid, DockPanels, GroupAt, HidePanels, PanelKey, PanelSpec, PanelSpecs, SourceKind};
use craft_ui::patterns::dock::DockArea;
use craft_ui::rails::{LastUsed, RailTool, ToolRail, ToolSlot};
use craft_ui::runtime::windows::ResizeEdge;
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::{Fixture, audit_replays, trial};
use egui::{Pos2, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;

const RAIL: usize = 1;
const WINDOW_AT: Rect = Rect { min: Pos2::new(100.0, 40.0), max: Pos2::new(148.0, 440.0) };

#[derive(craft_ui::contract::PlainData)]
struct Specs;

impl PanelSpecs<usize> for Specs {
    fn spec(&self, _: &usize) -> PanelSpec {
        PanelSpec::new("Toolbar").grid(DockGrid::rail(4))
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
    fn body(&mut self, _: &usize, _: &mut Ui, _: &mut BodyCx<'_>) {}

    fn content(&self, _: &usize) -> Option<u64> {
        self.state.version.get()
    }

    fn group_view(&mut self, _: &[usize], _: usize, ui: &mut Ui, at: GroupAt, _: &mut BodyCx<'_>) -> Option<f32> {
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
    let state = RailState {
        version: Rc::new(Cell::new(version)),
        tools: Rc::new(Cell::new(4)),
        measures: Rc::new(Cell::new(0)),
        shown: Rc::new(Cell::new(Rect::NOTHING)),
        interact: Rc::new(Cell::new(18.0)),
    };
    let layout = Layout::new(None, vec![Floating::new(1, Column::new(vec![Group::new(vec![RAIL], 0)]).with_steps(1), WINDOW_AT)]);
    let workspace = std::cell::RefCell::new(Arc::new(Workspace::new(layout)));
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
    fixture.rounded_theme().room(Vec2::new(600.0, 600.0));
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
