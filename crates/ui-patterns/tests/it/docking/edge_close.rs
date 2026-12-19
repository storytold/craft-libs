//! A dock column whose panels ask for it (`Permissions::drag_closes`) closes when its inner edge is dragged well past
//! the column's least width and let go, or clicked; any other column's edge stops at the least width as before.

use craft_behavior::Axis;
use craft_behavior::dock::{Column, DockEdge, Group, Layout, Node, Permissions, SplitSize, Workspace};
use craft_ui::contract::{Bind, BodyCx, PlainData, SizeLimits, Tracked};
use craft_ui::docking::{DividerKind, DockConfig, DockPanels, DockSource, HidePanels, PanelKey, PanelSpec, PanelSpecs, SourceKind};
use craft_ui::patterns::dock::DockArea;
use craft_ui::runtime::frame::take_output;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Event, Key, Modifiers, Pos2, Rect, Ui, Vec2};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;

/// The panel alone in the start dock's column.
const TOOLS: u32 = 10;
/// A panel the host hides, below the panel in its column, that never collapses to icons.
const HIDDEN: u32 = 11;
/// The canvas beside the dock.
const CANVAS: u32 = 1;
/// The least width the column's panel asks for.
const LEAST: f32 = 200.0;
/// A pointer this far past the least width is well past it, wherever the column starts closing.
const WELL_PAST: f32 = 120.0;
/// A pointer this far past the least width overshoots it a little, as a drag to the narrowest the column goes does.
const OVERSHOOT: f32 = 20.0;
/// The hint over a column about to close.
const HINT: &str = "Let go to close the panel";
/// The hint over a column about to collapse to icons.
const COLLAPSE_HINT: &str = "Let go to collapse the column to icons";

/// The panel's rights: every one but collapsing, and the edge gesture when `drag_closes`; `collapses` lets the column
/// collapse to icons instead of closing. The hidden panel never collapses, asks for the gesture when
/// `hidden_drag_closes` and closes when `hidden_closable`.
#[derive(PlainData)]
struct Rights {
    drag_closes: bool,
    collapses: bool,
    hidden_drag_closes: bool,
    hidden_closable: bool,
}

impl PanelSpecs<u32> for Rights {
    fn spec(&self, panel: &u32) -> PanelSpec {
        let spec = PanelSpec::new(format!("Panel {panel}"));
        if *panel == TOOLS { spec.limits(SizeLimits::at_least(Vec2::new(LEAST, 0.0))) } else { spec }
    }

    fn permissions(&self, panel: &u32) -> Permissions {
        match *panel {
            TOOLS => Permissions::ALL.collapses(self.collapses).drag_closes(self.drag_closes),
            HIDDEN => Permissions::ALL.collapses(false).drag_closes(self.hidden_drag_closes).closable(self.hidden_closable),
            _ => Permissions::ALL,
        }
    }
}

struct Bodies;

impl DockPanels<u32> for Bodies {
    fn body(&mut self, _: &u32, _: &mut Ui, _: &mut BodyCx<'_>) {}
}

/// What the area reported in its last pass, shared with the fixture's closure.
type Reported<T> = Rc<RefCell<Vec<T>>>;

/// A way to end a press without a release, named for the messages.
type Cancel = (&'static str, fn(&mut Fixture));

/// A start dock whose one column holds the panel, beside the canvas, with what the area reported in its last pass.
struct Dock {
    fixture: Fixture,
    workspace: Rc<RefCell<Arc<Workspace<u32>>>>,
    columns: Reported<(u32, Rect)>,
    sources: Reported<DockSource<u32>>,
    /// The panel's rights, which a trial can change between passes.
    specs: Rc<RefCell<Tracked<Rights>>>,
}

impl Dock {
    fn new(drag_closes: bool, collapses: bool) -> Self {
        Self::build(Rights { drag_closes, collapses, hidden_drag_closes: false, hidden_closable: false }, false)
    }

    /// The dock with [`HIDDEN`] in a group below the panel's, hidden by the host, with the rights `rights`.
    fn with_hidden(rights: Rights) -> Self {
        Self::build(rights, true)
    }

    fn build(rights: Rights, hidden: bool) -> Self {
        let groups = if hidden { vec![Group::new(vec![TOOLS], 0), Group::new(vec![HIDDEN], 0)] } else { vec![Group::new(vec![TOOLS], 0)] };
        let columns = vec![Column::new(groups).with_width(300.0)];
        let root = Node::split(Axis::X, SplitSize::FixedFirst(300.0), Node::dock(DockEdge::Start, columns), Node::tabs(vec![CANVAS], 0));
        let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())))));
        let (columns, sources): (Reported<(u32, Rect)>, Reported<DockSource<u32>>) = (Rc::default(), Rc::default());
        let (held, placed, drawn) = (Rc::clone(&workspace), Rc::clone(&columns), Rc::clone(&sources));
        let specs = Rc::new(RefCell::new(Tracked::new(rights)));
        let rights = Rc::clone(&specs);
        let keep = Tracked::new(BTreeSet::from([PanelKey::of(&TOOLS), PanelKey::of(&CANVAS)]));
        let mut fixture = Fixture::new(move |ui| {
            let mut workspace = held.borrow().clone();
            let specs = rights.borrow();
            let mut bodies = Bodies;
            let mut area = DockArea::new("Edge dock", Bind::bound(&mut workspace), &*specs, &mut bodies, DockConfig::default());
            if hidden {
                area = area.hide(HidePanels::Except(&keep));
            }
            let out = area.show(ui);
            *held.borrow_mut() = workspace;
            *placed.borrow_mut() = out.columns;
            *drawn.borrow_mut() = out.sources;
        });
        fixture.room(Vec2::new(900.0, 500.0)).settle();
        Dock { fixture, workspace, columns, sources, specs }
    }

    /// Gives the panel the rights `drag_closes` and `collapses` from the next pass on, as a host that changes them.
    fn set_rights(&self, drag_closes: bool, collapses: bool) {
        self.specs.borrow_mut().edit(|rights| {
            rights.drag_closes = drag_closes;
            rights.collapses = collapses;
        });
    }

    /// The column's rect, while it shows expanded.
    fn column(&self) -> Option<Rect> {
        self.columns.borrow().iter().find(|(panel, _)| *panel == TOOLS).map(|(_, rect)| *rect)
    }

    /// Where a press takes the column's inner edge.
    fn edge(&self) -> Pos2 {
        let kind = SourceKind::Divider(DividerKind::ColumnEdge(TOOLS));
        self.sources.borrow().iter().find(|source| source.kind == kind).map(|source| source.rect.center()).expect("the column's inner edge shows")
    }

    /// Where the pointer asks the column for `width`: the inner edge's coordinate, at the edge's height.
    fn at_width(&self, width: f32) -> Pos2 {
        let column = self.column().expect("the column shows");
        Pos2::new(column.left() + width, self.edge().y)
    }

    /// Holds the inner edge, dragged to where it asks for `width`.
    fn hold_at_width(&mut self, width: f32) -> Pos2 {
        let (from, to) = (self.edge(), self.at_width(width));
        self.fixture.drag_hold_at(from, to - from);
        to
    }

    fn open(&self) -> bool {
        self.workspace.borrow().layout().contains(&TOOLS)
    }

    fn iconic(&self) -> bool {
        let workspace = self.workspace.borrow();
        let Some(Node::Split { first, .. }) = &workspace.layout().root else { return false };
        matches!(first.as_ref(), Node::Dock { columns, .. } if columns.first().is_some_and(|column| column.iconic))
    }

    fn faded(&self) -> bool {
        self.fixture.by_label(HINT).is_some()
    }

    /// The column is open, expanded and at least its least width.
    fn kept_open(&self) -> bool {
        self.open() && !self.iconic() && self.column().is_some_and(|column| column.width() >= LEAST - 0.5)
    }
}

/// Held well past its least width, an opted-in column rests faded under the hint, which is announced; let go, it
/// closes its panel, or collapses to icons where its panels collapse.
#[trial]
fn a_column_dragged_well_past_its_least_width_closes_on_release() {
    for collapses in [false, true] {
        let mut dock = Dock::new(true, collapses);
        let before = dock.column().expect("the column shows");
        let _ = take_output(dock.fixture.ctx());
        let to = dock.hold_at_width(LEAST - WELL_PAST);
        dock.fixture.idle(1);
        let hint = if collapses { COLLAPSE_HINT } else { HINT };
        assert!(dock.fixture.by_label(hint).is_some(), "the column about to close shows the hint");
        assert!(take_output(dock.fixture.ctx()).announcements.iter().any(|said| said == hint), "the hint is announced");
        let resting = dock.column().expect("the column still shows while held");
        assert!(resting.width() < before.width() && resting.width() >= LEAST - 0.5, "it rests at its least width: {resting:?}");
        assert!(dock.open(), "nothing closes while the edge is held");

        dock.fixture.release_at(to).settle();
        if collapses {
            assert!(dock.open() && dock.iconic(), "a column whose panels collapse goes to its icons");
        } else {
            assert!(!dock.open(), "letting go closes the column's panel");
        }
    }
}

/// Dragged well past and back out before letting go, the column is no longer about to close: it stays open, at least
/// its least width.
#[trial]
fn a_column_dragged_past_and_back_out_stays_open() {
    let mut dock = Dock::new(true, false);
    dock.hold_at_width(LEAST - WELL_PAST);
    dock.fixture.idle(1);
    assert!(dock.faded(), "held well past, the column is about to close");
    let back = dock.at_width(LEAST + 40.0);
    dock.fixture.frame(vec![pointer::moved(back)]).idle(1);
    assert!(!dock.faded(), "back out, it is no longer about to close");
    dock.fixture.release_at(back).settle();
    assert!(dock.kept_open(), "it stays open at least its least width: {:?}", dock.column());
}

/// Held well past, then moved back out and let go in one pass, the column stays open: where the pointer lets go
/// decides, not where the last drag left it.
#[trial]
fn a_column_moved_back_out_and_let_go_in_one_pass_stays_open() {
    let mut dock = Dock::new(true, false);
    dock.hold_at_width(LEAST - WELL_PAST);
    dock.fixture.idle(1);
    assert!(dock.faded(), "held well past, the column is about to close");
    let back = dock.at_width(LEAST + 40.0);
    dock.fixture.frame(vec![pointer::moved(back), pointer::release(back)]).settle();
    assert!(dock.kept_open(), "let go back out, it stays open: {:?}", dock.column());
}

/// The host turns the gesture off while the edge is held well past, which takes the hint away, and on again as the
/// pointer lets go there: the column was no longer about to close, so letting go closes nothing.
#[trial]
fn a_column_whose_gesture_went_off_while_held_does_not_close_when_it_comes_back() {
    let mut dock = Dock::new(true, false);
    let to = dock.hold_at_width(LEAST - WELL_PAST);
    dock.fixture.idle(1);
    assert!(dock.faded(), "held well past, the column is about to close");
    dock.set_rights(false, false);
    dock.fixture.idle(1);
    assert!(!dock.faded(), "with the gesture off, the hint goes");
    dock.set_rights(true, false);
    dock.fixture.release_at(to).settle();
    assert!(dock.open(), "letting go closes nothing the hint did not show");
}

/// A column whose shown panel collapses but whose hidden panel does not is never offered to collapse to icons, which
/// the hidden panel would refuse: held well past, it offers to close, and letting go closes its panels.
#[trial]
fn a_hidden_panel_that_does_not_collapse_keeps_the_column_from_offering_to_collapse() {
    let mut dock = Dock::with_hidden(Rights { drag_closes: true, collapses: true, hidden_drag_closes: true, hidden_closable: true });
    let to = dock.hold_at_width(LEAST - WELL_PAST);
    dock.fixture.idle(1);
    assert!(dock.fixture.by_label(COLLAPSE_HINT).is_none(), "the column is not offered to collapse");
    assert!(dock.faded(), "it is offered to close instead");
    dock.fixture.release_at(to).settle();
    assert!(!dock.open() && !dock.iconic(), "letting go closes the shown panel, as the hint said");
}

/// A column whose hidden panel does not ask for the gesture, or does not close, is never offered to close by its
/// edge, which the hidden panel would not follow: held well past, it shows no hint, and letting go keeps it open.
#[trial]
fn a_hidden_panel_that_does_not_opt_in_or_close_keeps_the_edge_from_closing_the_column() {
    let cases = [("does not ask for the gesture", false, true), ("does not close", true, false)];
    for (name, hidden_drag_closes, hidden_closable) in cases {
        let mut dock = Dock::with_hidden(Rights { drag_closes: true, collapses: false, hidden_drag_closes, hidden_closable });
        let to = dock.hold_at_width(LEAST - WELL_PAST);
        dock.fixture.idle(1);
        assert!(!dock.faded(), "{name}: no hint");
        dock.fixture.release_at(to).settle();
        assert!(dock.kept_open(), "{name}: the column stays open: {:?}", dock.column());
    }
}

/// Letting go of a column offered to close closes its hidden panels too, so none comes back alone when the host
/// shows it again.
#[trial]
fn closing_a_column_by_its_edge_closes_its_hidden_panels_too() {
    let mut dock = Dock::with_hidden(Rights { drag_closes: true, collapses: false, hidden_drag_closes: true, hidden_closable: true });
    let to = dock.hold_at_width(LEAST - WELL_PAST);
    dock.fixture.idle(1);
    assert!(dock.faded(), "held well past, the column is about to close");
    dock.fixture.release_at(to).settle();
    assert!(!dock.open(), "the shown panel closes");
    assert!(!dock.workspace.borrow().layout().contains(&HIDDEN), "the hidden panel closes with it");
}

/// The host changes what the edge does as the pointer lets go: a column whose hint said it collapses to icons does not
/// close instead, as letting go does nothing the hint did not say.
#[trial]
fn letting_go_does_only_what_the_hint_said() {
    let mut dock = Dock::new(true, true);
    let to = dock.hold_at_width(LEAST - WELL_PAST);
    dock.fixture.idle(1);
    assert!(dock.fixture.by_label(COLLAPSE_HINT).is_some(), "held well past, the column is about to collapse");
    dock.set_rights(true, false);
    dock.fixture.release_at(to).settle();
    assert!(dock.kept_open(), "its panel neither closes nor collapses: {:?}", dock.column());
}

/// The host changes what the edge does while it is held well past: the column shows and announces the new hint, and
/// letting go then does what it says.
#[trial]
fn a_held_column_announces_what_its_edge_does_when_the_host_changes_it() {
    let mut dock = Dock::new(true, true);
    let to = dock.hold_at_width(LEAST - WELL_PAST);
    dock.fixture.idle(1);
    assert!(dock.fixture.by_label(COLLAPSE_HINT).is_some(), "held well past, the column is about to collapse");
    let _ = take_output(dock.fixture.ctx());
    dock.set_rights(true, false);
    dock.fixture.idle(1);
    assert!(dock.faded(), "it shows the hint to close");
    assert!(take_output(dock.fixture.ctx()).announcements.iter().any(|said| said == HINT), "the new hint is announced");
    dock.fixture.release_at(to).settle();
    assert!(!dock.open(), "letting go closes the panel, as the hint now says");
}

/// A drag a little past the least width, as one to the narrowest the column goes, never makes it about to close.
#[trial]
fn a_small_overshoot_keeps_the_column_open() {
    let mut dock = Dock::new(true, false);
    let before = dock.column().expect("the column shows");
    let to = dock.hold_at_width(LEAST - OVERSHOOT);
    dock.fixture.idle(1);
    assert!(!dock.faded(), "a small overshoot is not about to close");
    dock.fixture.release_at(to).settle();
    assert!(dock.kept_open(), "it stays open: {:?}", dock.column());
    assert!(dock.column().is_some_and(|column| column.width() < before.width()), "and narrower than before");
}

/// A press that ends without a release (the window loses focus, Escape) clears the fade and keeps the column open,
/// and the release that follows closes nothing.
#[trial]
fn a_cancelled_press_leaves_the_column_open_and_unfaded() {
    let cancels: [Cancel; 2] = [
        ("focus loss", |fixture| {
            fixture.frame(vec![Event::WindowFocused(false)]).frame(vec![Event::WindowFocused(true)]);
        }),
        ("Escape", |fixture| {
            fixture.key(Key::Escape, Modifiers::NONE);
        }),
    ];
    for (name, cancel) in cancels {
        let mut dock = Dock::new(true, false);
        let to = dock.hold_at_width(LEAST - WELL_PAST);
        dock.fixture.idle(1);
        assert!(dock.faded(), "{name}: held well past, the column is about to close");
        cancel(&mut dock.fixture);
        dock.fixture.idle(2);
        assert!(!dock.faded(), "{name}: the cancelled press clears the fade");
        dock.fixture.release_at(to).settle();
        assert!(dock.kept_open(), "{name}: the column stays open: {:?}", dock.column());
        assert!(!dock.faded(), "{name}: and unfaded");
    }
}

/// A click on an opted-in column's edge, with no drag, closes it.
#[trial]
fn a_click_on_the_edge_closes_an_opted_in_column() {
    let mut dock = Dock::new(true, false);
    let edge = dock.edge();
    dock.fixture.click_at(edge).settle();
    assert!(!dock.open(), "the click closes the column's panel");
}

/// A column whose panels do not ask for it stops at its least width however far its edge is dragged, shows no hint,
/// and a click on its edge does nothing.
#[trial]
fn a_column_not_opted_in_keeps_its_edge_as_before() {
    let mut dock = Dock::new(false, false);
    let to = dock.hold_at_width(LEAST - WELL_PAST);
    dock.fixture.idle(1);
    assert!(!dock.faded(), "no hint");
    dock.fixture.release_at(to).settle();
    assert!(dock.kept_open(), "the column stays open at its least width: {:?}", dock.column());
    let edge = dock.edge();
    dock.fixture.click_at(edge).settle();
    assert!(dock.kept_open(), "a click on the edge does nothing");
}
