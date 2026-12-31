//! What a dock area shows while the shell hides the panels and keeps the tools (Shift+Tab) or hides the dock (Tab).

use craft_behavior::Axis;
use craft_behavior::dock::{Column, DockEdge, Floating, Group, Layout, Node, Permissions, SplitSize, Workspace};
use craft_ui::buttons::Button;
use craft_ui::contract::overlay::{OpenFilter, any_open};
use craft_ui::contract::{Bind, BodyCx, PlainData, Show as _, Tracked};
use craft_ui::docking::{DockConfig, DockPanels, GroupAt, HidePanels, PanelDrag, PanelKey, PanelSpec, PanelSpecs};
use craft_ui::patterns::dock::DockArea;
use craft_ui::runtime::drag;
use craft_ui::runtime::env::{BodyMode, RevealEdge, ShellCx, ShellEntry, WindowKey};
use craft_ui::testing::{Fixture, trial};
use egui::{Event, Modifiers, PointerButton, Pos2, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;

const CANVAS: usize = 1;
/// Docked, and named by the host's `HidePanels::Except`.
const TOOLBAR: usize = 2;
const LAYERS: usize = 3;
/// Floating, and named by the host's `HidePanels::Except`.
const PALETTE: usize = 4;
const NAVIGATOR: usize = 5;

/// Records the panels whose bodies ran.
struct Panels {
    shown: Rc<RefCell<BTreeSet<usize>>>,
    canvas: Rc<Cell<Option<Rect>>>,
}

/// Panels named by number; the canvas is protected.
#[derive(PlainData)]
struct Specs;

impl PanelSpecs<usize> for Specs {
    fn spec(&self, panel: &usize) -> PanelSpec {
        PanelSpec::new(format!("Panel {panel}"))
    }

    fn permissions(&self, panel: &usize) -> Permissions {
        if *panel == CANVAS { Permissions::PROTECTED } else { Permissions::ALL }
    }
}

impl DockPanels<usize> for Panels {
    fn body(&mut self, panel: &usize, ui: &mut Ui, _: &mut BodyCx<'_>) {
        self.shown.borrow_mut().insert(*panel);
        if *panel == CANVAS {
            self.canvas.set(Some(ui.max_rect()));
        }
    }
}

/// The toolbar in a start dock, the canvas, Layers in an end dock, and two floating windows.
fn layout() -> Layout<usize> {
    let start = Node::dock(DockEdge::Start, vec![Column::new(vec![Group::new(vec![TOOLBAR], 0)])]);
    let end = Node::dock(DockEdge::End, vec![Column::new(vec![Group::new(vec![LAYERS], 0)])]);
    let root = Node::split(Axis::X, SplitSize::Ratio(0.2), start, Node::split(Axis::X, SplitSize::Ratio(0.7), Node::tabs(vec![CANVAS], 0), end));
    let window =
        |panel: usize, x: f32| Floating::single(panel as u64, vec![panel], 0, Rect::from_min_size(Pos2::new(x, 60.0), Vec2::new(120.0, 120.0)));
    Layout::new(Some(root), vec![window(PALETTE, 90.0), window(NAVIGATOR, 220.0)])
}

/// The panels the area shows under `shell`, with the host keeping the toolbar and the palette when `keeps`.
fn shown_under(shell: ShellCx, keeps: bool) -> BTreeSet<usize> {
    layout_under(shell, keeps, false).0
}

fn layout_under(shell: ShellCx, keeps: bool, overlays: bool) -> (BTreeSet<usize>, Rect) {
    let shown: Rc<RefCell<BTreeSet<usize>>> = Rc::default();
    let seen = Rc::clone(&shown);
    let canvas = Rc::new(Cell::new(None));
    let canvas_in_view = Rc::clone(&canvas);
    let mut fixture = Fixture::new(move |ui| {
        seen.borrow_mut().clear();
        let mut workspace = Arc::new(Workspace::new(layout()));
        canvas_in_view.set(None);
        let mut panels = Panels { shown: Rc::clone(&seen), canvas: Rc::clone(&canvas_in_view) };
        let specs = Tracked::new(Specs);
        let keep = Tracked::new(BTreeSet::from([PanelKey::of(&TOOLBAR), PanelKey::of(&PALETTE)]));
        let config = DockConfig::default().overlay_edge_reveals(overlays);
        let mut area = DockArea::new("Hidden dock", Bind::bound(&mut workspace), &specs, &mut panels, config);
        if keeps {
            area = area.hide(HidePanels::Except(&keep));
        }
        area.show(ui);
    });
    fixture.root_value(ShellEntry(Some(shell))).settle();
    (shown.take(), canvas.get().expect("the protected canvas draws"))
}

#[trial]
fn shift_tab_keeps_the_panels_the_host_names_docked_and_floating_and_tab_hides_them_all() {
    let room = Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 300.0));
    let normal = ShellCx::detached(WindowKey::main(), BodyMode::Normal, room);
    let all = BTreeSet::from([CANVAS, TOOLBAR, LAYERS, PALETTE, NAVIGATOR]);
    assert_eq!(shown_under(normal.clone(), false), all, "every panel shows while nothing hides them");
    let shift_tab = normal.with_panels_hidden(true);
    assert_eq!(
        shown_under(shift_tab.clone(), true),
        BTreeSet::from([CANVAS, TOOLBAR, PALETTE]),
        "Shift+Tab keeps the canvas and what the host names, docked and floating"
    );
    assert_eq!(shown_under(shift_tab, false), BTreeSet::from([CANVAS]), "Shift+Tab with nothing named keeps the canvas only");
    let tab = ShellCx::detached(WindowKey::main(), BodyMode::Only, room);
    assert_eq!(shown_under(tab, true), BTreeSet::from([CANVAS]), "Tab keeps the canvas only, whatever the host names");
}

#[trial]
fn the_standard_chrome_hiding_hides_every_dock_panel_and_floating_window_yet_keeps_the_body() {
    let room = Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 300.0));
    let chrome = ShellCx::detached(WindowKey::main(), BodyMode::Normal, room).with_chrome_hidden(true);
    assert_eq!(
        shown_under(chrome.clone(), true),
        BTreeSet::from([CANVAS]),
        "the standard Tab hides keeps the protected canvas alone, whatever the host names"
    );
    assert_eq!(
        shown_under(chrome.with_edge_reveal(RevealEdge::Start, true), false),
        BTreeSet::from([CANVAS, TOOLBAR]),
        "the start edge's reveal shows the start dock alone, as under Tab"
    );
}

#[trial]
fn a_revealed_edge_shows_its_dock_alone_under_tab_and_shift_tab() {
    let room = Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 300.0));
    let tab = ShellCx::detached(WindowKey::main(), BodyMode::Only, room);
    let shift_tab = ShellCx::detached(WindowKey::main(), BodyMode::Normal, room).with_panels_hidden(true);
    for (keys, hiding) in [("Tab", tab), ("Shift+Tab", shift_tab)] {
        let under = |edge: Option<RevealEdge>| match edge {
            Some(edge) => shown_under(hiding.clone().with_edge_reveal(edge, true), false),
            None => shown_under(hiding.clone(), false),
        };
        assert_eq!(under(Some(RevealEdge::Start)), BTreeSet::from([CANVAS, TOOLBAR]), "{keys}: the start edge shows the start dock alone");
        assert_eq!(under(Some(RevealEdge::End)), BTreeSet::from([CANVAS, LAYERS]), "{keys}: the end edge shows the end dock alone");
        assert_eq!(under(None), BTreeSet::from([CANVAS]), "{keys}: with no edge revealed no dock shows");
    }
}

/// photocraft#16843: after Shift+Tab the host names the panels that stay (the toolbar, a floating palette); the end
/// edge's reveal still shows the whole end dock, and the named panels stay.
#[trial]
fn a_revealed_edge_after_shift_tab_shows_its_whole_dock_beside_what_the_host_keeps() {
    let room = Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 300.0));
    let shift_tab = ShellCx::detached(WindowKey::main(), BodyMode::Normal, room).with_panels_hidden(true);
    assert_eq!(
        shown_under(shift_tab.clone().with_edge_reveal(RevealEdge::End, true), true),
        BTreeSet::from([CANVAS, TOOLBAR, LAYERS, PALETTE]),
        "the end edge shows Layers, and the toolbar and the palette the host keeps stay"
    );
    assert_eq!(shown_under(shift_tab, true), BTreeSet::from([CANVAS, TOOLBAR, PALETTE]), "with no edge revealed the end dock stays hidden");
}

#[trial]
fn showing_a_transient_edge_keeps_the_hidden_canvas_allocation() {
    let room = Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 300.0));
    let standard = ShellCx::detached(WindowKey::main(), BodyMode::Normal, room);
    let only = ShellCx::detached(WindowKey::main(), BodyMode::Only, room);
    let chrome = standard.clone().with_chrome_hidden(true);
    for (hidden, body_only) in [(chrome, false), (only, true)] {
        let (base_panels, base_canvas) = layout_under(hidden.clone(), false, true);
        assert_eq!(base_panels, BTreeSet::from([CANVAS]));
        for (side, panel) in [(RevealEdge::Start, TOOLBAR), (RevealEdge::End, LAYERS)] {
            let visible = hidden.clone().with_edge_reveal(side, true);
            let (panels, canvas) = layout_under(visible.clone(), false, true);
            assert_eq!(panels, BTreeSet::from([CANVAS, panel]), "the actual edge panel is drawn");
            assert_eq!(canvas, base_canvas, "its temporary reveal keeps the protected canvas size and origin");
            // Without the overlay a standard-mode reveal reserves its dock's space; in body-only mode revealed docks lie
            // over the canvas anyway.
            let default_canvas = layout_under(visible, false, false).1;
            if body_only {
                assert_eq!(default_canvas, base_canvas, "body-only docks lie over the canvas");
            } else {
                assert_ne!(default_canvas, base_canvas, "default docks still reserve space");
            }
        }
    }

    let shift = standard.with_panels_hidden(true);
    let (base_panels, base_canvas) = layout_under(shift.clone(), true, true);
    assert_eq!(base_panels, BTreeSet::from([CANVAS, TOOLBAR, PALETTE]));
    let end = shift.with_edge_reveal(RevealEdge::End, true);
    let (panels, canvas) = layout_under(end, true, true);
    assert_eq!(panels, BTreeSet::from([CANVAS, TOOLBAR, LAYERS, PALETTE]), "only the transient end dock is added");
    assert_eq!(canvas, base_canvas, "the original toolbar still reserves the same space");
}

/// Buttons fill their actual panel bodies, so the same pointer position can hit both layers.
struct ClickPanels(Rc<RefCell<Vec<usize>>>);

impl DockPanels<usize> for ClickPanels {
    fn body(&mut self, panel: &usize, ui: &mut Ui, _: &mut BodyCx<'_>) {
        let name = match *panel {
            CANVAS => "Canvas action",
            LAYERS => "Revealed action",
            _ => return,
        };
        let rect = ui.max_rect();
        if Button::new(name).show_at(ui, rect).clicked() {
            self.0.borrow_mut().push(*panel);
        }
    }

    fn content(&self, _: &usize) -> Option<u64> {
        Some(0)
    }
}

#[trial]
fn a_revealed_dock_receives_pointer_input_in_front_of_the_canvas() {
    let width = Vec2::new(780.0, 400.0);
    let room = Rect::from_min_size(Pos2::ZERO, width);
    let hidden = ShellCx::detached(WindowKey::main(), BodyMode::Only, room);
    let revealed = hidden.clone().with_edge_reveal(RevealEdge::End, true);
    let clicks = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&clicks);
    let workspace = Arc::new(Workspace::new(layout()));
    let specs = Tracked::new(Specs);

    let mut fixture = Fixture::new(move |ui| {
        let mut panels = ClickPanels(Rc::clone(&seen));
        let config = DockConfig::default().overlay_edge_reveals(true);
        DockArea::new("Reveal test", Bind::given(Arc::clone(&workspace)), &specs, &mut panels, config).show(ui);
    });
    fixture.room(width).root_value(ShellEntry(Some(revealed))).settle();
    let at = fixture.by_label("Revealed action").expect("the overlay's button is visible").center();
    let canvas = fixture.by_label("Canvas action").expect("the canvas under it is visible");
    assert!(canvas.rect.contains(at), "the pointer is over both panel bodies");
    assert!(!any_open(fixture.ctx(), OpenFilter::Keys), "the transient window does not freeze the shell's edge tracking");
    fixture.click_at(at).settle();
    assert_eq!(clicks.borrow().as_slice(), &[LAYERS], "the covered canvas does not receive the click");

    fixture.root_value(ShellEntry(Some(hidden))).settle();
    assert!(fixture.by_label("Revealed action").is_none(), "leaving the edge removes its controls");
    fixture.click_at(at).settle();
    assert_eq!(clicks.borrow().as_slice(), &[LAYERS, CANVAS], "the same point reaches the canvas after the reveal ends");
}

#[trial]
fn a_tab_drag_into_a_revealed_dock_joins_that_dock() {
    let size = Vec2::new(780.0, 400.0);
    let room = Rect::from_min_size(Pos2::ZERO, size);
    let shell = ShellCx::detached(WindowKey::main(), BodyMode::Normal, room).with_panels_hidden(true).with_edge_reveal(RevealEdge::End, true);
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(layout()))));
    let shown = Rc::clone(&workspace);
    let specs = Tracked::new(Specs);
    let keep = Tracked::new(BTreeSet::from([PanelKey::of(&TOOLBAR)]));
    let clicks = Rc::new(RefCell::new(Vec::new()));
    let mut fixture = Fixture::new(move |ui| {
        let mut workspace = shown.borrow_mut();
        let mut panels = ClickPanels(Rc::clone(&clicks));
        let config = DockConfig::default().overlay_edge_reveals(true);
        DockArea::new("Reveal drop", Bind::bound(&mut *workspace), &specs, &mut panels, config).hide(HidePanels::Except(&keep)).show(ui);
    });
    fixture.room(size).root_value(ShellEntry(Some(shell))).settle();
    let from = fixture.by_label("Panel 2").expect("the toolbar tab stayed open").center();
    let to = fixture.by_label("Panel 3").expect("the Layers tab is revealed").center();

    fixture.drag_hold_at(from, to - from);
    assert!(drag::active::<PanelDrag>(fixture.ctx()).is_some(), "the real tab drag started");
    assert!(drag::mark(fixture.ctx()).is_some(), "the revealed layer takes the dock's drop");
    fixture.release_at(to).settle();

    let workspace = workspace.borrow();
    let layout = workspace.layout();
    let target = layout.place(&LAYERS).and_then(|place| layout.group(&place)).expect("Layers is still in a dock group");
    assert!(target.panels.contains(&TOOLBAR), "the dragged tab joined Layers: {target:?}");
}

/// `DockConfig::docks_over_canvas` in a normal window: every panel shows, the canvas keeps the whole room and the docks
/// take the pointer over it.
#[trial]
fn docks_over_the_canvas_leave_it_the_whole_room_and_take_the_pointer() {
    let size = Vec2::new(780.0, 400.0);
    let room = Rect::from_min_size(Pos2::ZERO, size);
    let shell = ShellCx::detached(WindowKey::main(), BodyMode::Normal, room);
    let clicks = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&clicks);
    let over = Rc::new(Cell::new(false));
    let lies_over = Rc::clone(&over);
    let workspace = Arc::new(Workspace::new(layout()));
    let specs = Tracked::new(Specs);
    let mut fixture = Fixture::new(move |ui| {
        let mut panels = ClickPanels(Rc::clone(&seen));
        let config = DockConfig::default().docks_over_canvas(lies_over.get());
        DockArea::new("Docks over", Bind::given(Arc::clone(&workspace)), &specs, &mut panels, config).show(ui);
    });
    fixture.room(size).root_value(ShellEntry(Some(shell))).settle();
    let rect = |fixture: &Fixture, label: &str| fixture.by_label(label).expect("the panel shows").rect;
    let beside = (rect(&fixture, "Canvas action"), rect(&fixture, "Revealed action"));
    assert!(!beside.0.intersects(beside.1), "the dock stands beside the canvas");
    let tools = rect(&fixture, "Panel 2");

    over.set(true);
    fixture.settle();
    let (canvas, layers) = (rect(&fixture, "Canvas action"), rect(&fixture, "Revealed action"));
    assert_eq!(layers, beside.1, "the dock keeps its place");
    assert_eq!(rect(&fixture, "Panel 2"), tools, "the start dock too");
    assert!(canvas.contains_rect(layers) && canvas.left() < tools.center().x, "the canvas runs under both docks: {canvas:?} {tools:?}");
    fixture.click_at(layers.center()).settle();
    assert_eq!(clicks.borrow().as_slice(), &[LAYERS], "the dock takes the click, not the canvas under it");

    over.set(false);
    fixture.settle();
    assert_eq!((rect(&fixture, "Canvas action"), rect(&fixture, "Revealed action")), beside, "and back beside it");
}

/// A click in a dock lands there when the docks move over the canvas, or back beside it, in the pass of its press or of
/// its release. The docks move once it is over.
#[trial]
fn a_click_lands_in_the_dock_that_moves_over_the_canvas_during_it() {
    for (over_after, moves_at) in [(true, 1), (true, 2), (false, 1), (false, 2)] {
        let clicks = Rc::new(RefCell::new(Vec::new()));
        let seen = Rc::clone(&clicks);
        let over = Rc::new(Cell::new(!over_after));
        let lies_over = Rc::clone(&over);
        let workspace = Arc::new(Workspace::new(layout()));
        let specs = Tracked::new(Specs);
        let mut fixture = Fixture::new(move |ui| {
            let mut panels = ClickPanels(Rc::clone(&seen));
            let config = DockConfig::default().docks_over_canvas(lies_over.get());
            DockArea::new("Docks move", Bind::given(Arc::clone(&workspace)), &specs, &mut panels, config).show(ui);
        });
        fixture.room(Vec2::new(780.0, 400.0)).settle();
        let at = fixture.by_label("Revealed action").expect("the panel shows").center();
        let button = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        for (step, event) in [Event::PointerMoved(at), button(true), button(false)].into_iter().enumerate() {
            if step == moves_at {
                over.set(over_after);
            }
            fixture.frame(vec![event]);
        }
        fixture.settle();
        assert_eq!(clicks.borrow().as_slice(), &[LAYERS], "over the canvas {over_after}, from step {moves_at}: the dock has the click");
        let canvas = fixture.by_label("Canvas action").expect("the canvas shows").rect;
        assert_eq!(canvas.contains(at), over_after, "the docks have moved after it");
    }
}

/// The shell and the config of an end dock that covers the canvas: revealed at its edge after Shift+Tab, or over it in
/// a normal window (`DockConfig::docks_over_canvas`).
fn covering_docks(room: Rect) -> [(ShellCx, DockConfig); 2] {
    let normal = ShellCx::detached(WindowKey::main(), BodyMode::Normal, room);
    let revealed = normal.clone().with_panels_hidden(true).with_edge_reveal(RevealEdge::End, true);
    [(revealed, DockConfig::default().overlay_edge_reveals(true)), (normal, DockConfig::default().docks_over_canvas(true))]
}

/// Drags the toolbar's tab (kept by Shift+Tab) to the point `to` picks in the body of the end dock that covers the
/// canvas (`covering_docks`'s at `covering`), and returns the layout after the release.
fn release_in_covering_dock(covering: usize, to: impl Fn(Rect) -> Pos2) -> Layout<usize> {
    let size = Vec2::new(780.0, 400.0);
    let room = Rect::from_min_size(Pos2::ZERO, size);
    let (shell, config) = covering_docks(room)[covering].clone();
    let keeps = covering == 0;
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(layout()))));
    let shown = Rc::clone(&workspace);
    let specs = Tracked::new(Specs);
    let keep = Tracked::new(BTreeSet::from([PanelKey::of(&TOOLBAR)]));
    let clicks = Rc::new(RefCell::new(Vec::new()));
    let mut fixture = Fixture::new(move |ui| {
        let mut workspace = shown.borrow_mut();
        let mut panels = ClickPanels(Rc::clone(&clicks));
        let mut area = DockArea::new("Reveal drop", Bind::bound(&mut *workspace), &specs, &mut panels, config.clone());
        if keeps {
            area = area.hide(HidePanels::Except(&keep));
        }
        area.show(ui);
    });
    fixture.room(size).root_value(ShellEntry(Some(shell))).settle();
    let from = fixture.by_label("Panel 2").expect("the toolbar tab stayed open").center();
    let body = fixture.by_label("Revealed action").expect("the revealed Layers body shows").rect;
    let canvas = fixture.by_label("Canvas action").expect("the covered canvas shows").rect;
    let to = to(body);
    assert!(canvas.contains(to), "the release point lies over the covered canvas too");
    fixture.drag_hold_at(from, to - from);
    fixture.release_at(to).settle();
    workspace.borrow().layout().clone()
}

/// A named release point, picked in the revealed dock's body rect.
type ReleasePoint = (&'static str, fn(Rect) -> Pos2);

/// A release anywhere over a dock that covers the canvas lands in that dock, also where the canvas group it covers has a side zone
/// (its end edge, under the dock's end edge) or its body's centre.
#[trial]
fn a_release_over_a_covering_dock_never_lands_in_the_covered_canvas() {
    let points: [ReleasePoint; 3] = [
        ("the canvas's end side", |body| Pos2::new(body.right() - 2.0, body.center().y)),
        ("the dock body's centre", |body| body.center()),
        ("the dock's start edge", |body| Pos2::new(body.left() + 2.0, body.center().y)),
    ];
    for (covering, (name, to)) in [0, 1].into_iter().flat_map(|covering| points.map(|point| (covering, point))) {
        let layout = release_in_covering_dock(covering, to);
        let end = layout.dock_path(DockEdge::End).expect("the end dock stays");
        match layout.place(&TOOLBAR) {
            Some(craft_behavior::dock::PanelPlace::Dock { path, .. }) => assert_eq!(path, end, "{name}: the toolbar joined the end dock"),
            place => panic!("{name}: the toolbar landed at {place:?}, not in the revealed dock"),
        }
    }
}

/// A revealed dock that lies over the canvas keeps to the room the host gives its edge (`DockArea::edge_reveal_bounds`);
/// outside it the canvas takes the press.
#[trial]
fn a_revealed_dock_over_the_canvas_keeps_to_the_hosts_bounds() {
    let size = Vec2::new(780.0, 400.0);
    let room = Rect::from_min_size(Pos2::ZERO, size);
    let bounds = room.with_min_y(120.0);
    let shell = ShellCx::detached(WindowKey::main(), BodyMode::Normal, room).with_panels_hidden(true).with_edge_reveal(RevealEdge::End, true);
    let clicks = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&clicks);
    let workspace = Arc::new(Workspace::new(layout()));
    let specs = Tracked::new(Specs);
    let mut fixture = Fixture::new(move |ui| {
        let mut panels = ClickPanels(Rc::clone(&seen));
        let config = DockConfig::default().overlay_edge_reveals(true).docks_over_canvas(true);
        DockArea::new("Bounded reveal", Bind::given(Arc::clone(&workspace)), &specs, &mut panels, config)
            .edge_reveal_bounds([None, Some(bounds)])
            .show(ui);
    });
    fixture.room(size).root_value(ShellEntry(Some(shell))).settle();
    let dock = fixture.by_label("Revealed action").expect("the revealed dock shows").rect;
    assert!(bounds.contains_rect(dock), "the dock {dock:?} keeps to {bounds:?}");
    fixture.click_at(Pos2::new(dock.center().x, bounds.top() - 20.0)).settle();
    fixture.click_at(dock.center()).settle();
    assert_eq!(clicks.borrow().as_slice(), &[CANVAS, LAYERS], "the canvas takes the press above the dock's room, the dock the one in it");
}

/// Above and below a revealed dock that fills part of the height, the canvas keeps its own edge: a release beside the dock's
/// edge wraps nothing, and one at the canvas's end edge wraps the whole area.
#[trial]
fn the_canvas_above_and_below_a_bounded_dock_keeps_its_own_end_edge() {
    let size = Vec2::new(780.0, 400.0);
    let room = Rect::from_min_size(Pos2::ZERO, size);
    let shell = ShellCx::detached(WindowKey::main(), BodyMode::Normal, room).with_panels_hidden(true).with_edge_reveal(RevealEdge::End, true);
    let bounds = Rect::from_x_y_ranges(room.x_range(), 120.0..=200.0);
    for (at_canvas_edge, wraps, y) in [(false, false, 60.0), (true, true, 60.0), (true, true, 240.0)] {
        let one = |panel| vec![Column::new(vec![Group::new(vec![panel], 0)])];
        let groups = Node::split(Axis::Y, SplitSize::Ratio(0.7), Node::tabs(vec![CANVAS], 0), Node::tabs(vec![NAVIGATOR], 0));
        let inner = Node::split(Axis::X, SplitSize::Ratio(0.7), groups, Node::dock(DockEdge::End, one(LAYERS)));
        let root = Node::split(Axis::X, SplitSize::Ratio(0.2), Node::dock(DockEdge::Start, one(TOOLBAR)), inner);
        let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())))));
        let shown = Rc::clone(&workspace);
        let specs = Tracked::new(Specs);
        let keep = Tracked::new([TOOLBAR, NAVIGATOR].iter().map(PanelKey::of).collect::<BTreeSet<_>>());
        let mut fixture = Fixture::new(move |ui| {
            let mut panels = ClickPanels(Rc::default());
            // The end edge takes a frame only without the new-dock zones.
            let config = DockConfig::default().overlay_edge_reveals(true).docks_over_canvas(true).new_dock_zones(false);
            DockArea::new("Bounded bands", Bind::bound(&mut *shown.borrow_mut()), &specs, &mut panels, config)
                .edge_reveal_bounds([None, Some(bounds)])
                .hide(HidePanels::Except(&keep))
                .show(ui);
        });
        fixture.room(size).root_value(ShellEntry(Some(shell.clone()))).settle();
        let dock = fixture.by_label("Revealed action").expect("the revealed dock shows").rect;
        let canvas = fixture.by_label("Canvas action").expect("the canvas shows").rect;
        let to = Pos2::new(if at_canvas_edge { room.right() - 2.0 } else { dock.left() - 12.0 }, y);
        assert!(canvas.y_range().contains(to.y) && !bounds.y_range().contains(to.y), "the release is beside the dock: {to:?}, {dock:?}, {canvas:?}");
        let from = fixture.by_label("Panel 2").expect("the toolbar's tab shows").center();
        fixture.drag_hold_at(from, to - from);
        fixture.release_at(to).settle();
        let workspace = workspace.borrow();
        let node = |panel: usize| match workspace.layout().place(&panel) {
            Some(craft_behavior::dock::PanelPlace::Node(path)) => Some(path),
            _ => None,
        };
        let (toolbar, navigator) = (node(TOOLBAR), node(NAVIGATOR).expect("the Navigator group stays"));
        let wrapped = toolbar.as_deref().and_then(<[bool]>::split_last).is_some_and(|(_, around)| navigator.starts_with(around));
        assert_eq!(wrapped, wraps, "at the canvas's edge {at_canvas_edge}, y {y}: {toolbar:?} {navigator:?}");
    }
}

/// A dock over the canvas that covers a whole group beside the canvas keeps every release over it, also where the
/// covered group ends: no edge band of the area starts there. At the start edge and mirrored at the end edge.
#[trial]
fn a_dock_that_covers_a_whole_group_takes_the_releases_where_that_group_ends() {
    let size = Vec2::new(1200.0, 400.0);
    for (edge, by) in [DockEdge::Start, DockEdge::End].into_iter().flat_map(|edge| [-8.0, -4.0, 0.0, 4.0, 8.0].map(|by| (edge, by))) {
        let starts = edge == DockEdge::Start;
        let covering = || vec![Column::new(vec![Group::new(vec![LAYERS], 0)]).with_width(420.0)];
        let source = || vec![Column::new(vec![Group::new(vec![TOOLBAR], 0)])];
        let (start, end) = if starts { (covering(), source()) } else { (source(), covering()) };
        let (first, second, share) = if starts { (NAVIGATOR, CANVAS, 0.25) } else { (CANVAS, NAVIGATOR, 0.75) };
        let groups = Node::split(Axis::X, SplitSize::Ratio(share), Node::tabs(vec![first], 0), Node::tabs(vec![second], 0));
        let inner = Node::split(Axis::X, SplitSize::Ratio(0.7), groups, Node::dock(DockEdge::End, end));
        let root = Node::split(Axis::X, SplitSize::Ratio(0.2), Node::dock(DockEdge::Start, start), inner);
        let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())))));
        let shown = Rc::clone(&workspace);
        let specs = Tracked::new(Specs);
        let mut fixture = Fixture::new(move |ui| {
            let mut panels = ClickPanels(Rc::default());
            let config = DockConfig::default().docks_over_canvas(true);
            DockArea::new("Covered group", Bind::bound(&mut *shown.borrow_mut()), &specs, &mut panels, config).show(ui);
        });
        fixture.room(size).settle();
        let dock = fixture.by_label("Revealed action").expect("the covering dock shows").rect;
        let canvas = fixture.by_label("Canvas action").expect("the canvas shows").rect;
        let to = Pos2::new(if starts { canvas.left() } else { canvas.right() } + by, dock.center().y);
        assert!(dock.contains(to), "{edge:?}: the covered group ends under the dock: {to:?} in {dock:?}");
        let from = fixture.by_label("Panel 2").expect("the toolbar's tab shows").center();
        fixture.drag_hold_at(from, to - from);
        fixture.release_at(to).settle();
        let workspace = workspace.borrow();
        let layout = workspace.layout();
        let covering = layout.dock_path(edge).expect("the covering dock stays");
        match layout.place(&TOOLBAR) {
            Some(craft_behavior::dock::PanelPlace::Dock { path, .. }) => assert_eq!(path, covering, "{edge:?} {by}: the toolbar joined the dock"),
            place => panic!("{edge:?} {by}: the toolbar landed at {place:?}, not in the covering dock"),
        }
    }
}

/// Panels named by number, the canvas as a document canvas.
#[derive(PlainData)]
struct CanvasSpecs;

impl PanelSpecs<usize> for CanvasSpecs {
    fn spec(&self, panel: &usize) -> PanelSpec {
        let spec = PanelSpec::new(format!("Panel {panel}"));
        if *panel == CANVAS { spec.canvas() } else { spec }
    }

    fn permissions(&self, panel: &usize) -> Permissions {
        Specs.permissions(panel)
    }
}

/// Buttons that fill the bodies of the canvas and the row under it.
struct RowPanels(Rc<RefCell<Vec<usize>>>);

impl DockPanels<usize> for RowPanels {
    fn body(&mut self, panel: &usize, ui: &mut Ui, _: &mut BodyCx<'_>) {
        let rect = ui.max_rect();
        if Button::new(format!("Body {panel}")).show_at(ui, rect).clicked() {
            self.0.borrow_mut().push(*panel);
        }
    }

    // As an app's canvas does, which then shows after the docked tree.
    fn group_view_apart(&self, panels: &[usize], _: usize) -> bool {
        panels == [CANVAS]
    }

    fn group_view(&mut self, panels: &[usize], _: usize, ui: &mut Ui, at: GroupAt, cx: &mut BodyCx<'_>) -> Option<f32> {
        let GroupAt::Show(rect) = at else { return None };
        if panels != [CANVAS] {
            return None;
        }
        self.body(&CANVAS, ui, cx);
        Some(rect.height())
    }
}

/// storytold/photocraft#28305: Shift+Tab in body-only mode shows the docks and the row under the canvas over it: the
/// canvas keeps the whole body, the row stands between the docks and takes the pointer, and its edge still resizes it.
#[trial]
fn shift_tab_in_body_only_mode_lays_the_row_under_the_canvas_over_it_between_the_docks() {
    let size = Vec2::new(900.0, 500.0);
    let room = Rect::from_min_size(Pos2::ZERO, size);
    let dock = |edge, panel| Node::dock(edge, vec![Column::new(vec![Group::new(vec![panel], 0)])]);
    let middle = Node::split(Axis::Y, SplitSize::FixedSecond(140.0), Node::tabs(vec![CANVAS], 0), Node::tabs(vec![NAVIGATOR], 0));
    let inner = Node::split(Axis::X, SplitSize::Ratio(0.7), middle, dock(DockEdge::End, LAYERS));
    let root = Node::split(Axis::X, SplitSize::Ratio(0.2), dock(DockEdge::Start, TOOLBAR), inner);
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())))));
    let held = Rc::clone(&workspace);
    let specs = Tracked::new(CanvasSpecs);
    let clicks = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&clicks);
    let mut fixture = Fixture::new(move |ui| {
        let mut panels = RowPanels(Rc::clone(&seen));
        DockArea::new("Rows", Bind::bound(&mut *held.borrow_mut()), &specs, &mut panels, DockConfig::default()).show(ui);
    });
    let hidden = ShellCx::detached(WindowKey::main(), BodyMode::Only, room);
    fixture.room(size).root_value(ShellEntry(Some(hidden.clone()))).settle();
    let rect = |fixture: &Fixture, panel: usize| fixture.by_label(&format!("Body {panel}")).map(|node| node.rect);
    let alone = rect(&fixture, CANVAS).expect("the canvas shows");
    assert_eq!(rect(&fixture, NAVIGATOR), None, "body-only mode hides the row");

    fixture.root_value(ShellEntry(Some(hidden.with_dock_flipped(true)))).settle();
    assert_eq!(rect(&fixture, CANVAS), Some(alone), "the canvas keeps its place under the panels");
    let [start, row, end] = [TOOLBAR, NAVIGATOR, LAYERS].map(|panel| rect(&fixture, panel).expect("the panel shows"));
    assert!(start.right() <= row.left() && row.right() <= end.left(), "the row stands between the docks: {start} {row} {end}");
    assert!(alone.contains_rect(row), "over the canvas: {row} in {alone}");
    fixture.click_at(row.center()).settle();
    assert_eq!(clicks.borrow().as_slice(), &[NAVIGATOR], "a click on the row does not reach the canvas");

    let edge = fixture.by_label("Panel 5").expect("the row's tab").rect;
    let from = Pos2::new(row.center().x, 500.0 - 140.0);
    assert!(edge.top() >= from.y - 1.0, "the row's group starts at its edge: {edge}");
    fixture.drag_hold_at(from, Vec2::new(0.0, -60.0));
    fixture.release_at(from - Vec2::new(0.0, 60.0)).settle();
    assert!(rect(&fixture, NAVIGATOR).expect("the row stays").height() > row.height() + 30.0, "its edge resizes it over the canvas");
}
