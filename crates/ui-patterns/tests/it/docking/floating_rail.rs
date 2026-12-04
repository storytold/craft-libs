//! A floating tool rail window: the window and every surface its content paints keep the window's rounded corners, and
//! the window sizes itself to its rail's measured height.

use craft_behavior::dock::{Column, Floating, Group, Layout, Workspace};
use craft_ui::contract::{Bind, BodyCx, Tracked};
use craft_ui::docking::{DockConfig, DockGrid, DockPanels, GroupAt, PanelSpec, PanelSpecs};
use craft_ui::patterns::dock::DockArea;
use craft_ui::rails::{LastUsed, RailTool, ToolRail, ToolSlot};
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, audit_replays, trial};
use egui::{Pos2, Rect, Ui, Vec2};
use std::cell::Cell;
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
    counted_with_active(version, specs, 0)
}

fn counted_with_active<S: PanelSpecs<usize> + 'static>(version: Option<u64>, specs: S, active: usize) -> (Fixture, RailState) {
    let state = RailState {
        version: Rc::new(Cell::new(version)),
        tools: Rc::new(Cell::new(4)),
        measures: Rc::new(Cell::new(0)),
        shown: Rc::new(Cell::new(Rect::NOTHING)),
        interact: Rc::new(Cell::new(18.0)),
    };
    let layout = Layout::new(None, vec![Floating::new(1, Column::new(vec![Group::new(vec![RAIL], active)]).with_steps(1), WINDOW_AT)]);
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

/// A stale selected-tab index still shows the last panel; its version must invalidate the kept height.
#[trial]
fn an_out_of_range_active_tab_still_invalidates_a_stepped_height() {
    let (mut fixture, state) = counted_with_active(Some(0), Specs, usize::MAX);
    let before = state.height();
    assert!(before > 0.0, "the clamped tab is shown");
    state.measures.set(0);
    fixture.idle(3);
    assert_eq!(state.measures.get(), 0, "the height is cached before the content changes");
    state.tools.set(12);
    state.version.set(Some(1));
    fixture.idle(3);
    assert!(state.measures.get() > 0, "the shown panel's new version triggers measurement");
    assert!(state.height() > before, "the window takes the taller content");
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

#[trial]
fn an_out_of_range_active_host_tab_does_not_cache_its_measure() {
    let (mut fixture, state) = counted_with_active(Some(0), HostSpecs, usize::MAX);
    let before = state.height();
    state.interact.set(60.0);
    state.measures.set(0);
    fixture.idle(3);
    assert!(state.measures.get() > 0, "the clamped host tab is measured after the outer style changes");
    assert!(state.height() > before, "the window takes the updated host measurement");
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
