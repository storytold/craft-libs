//! `DockConfig::lock_holds_sizes`: a locked dock also holds the sizes of its groups, columns and windows, and its panels
//! keep working.

use super::Numbered;
use craft_behavior::Axis;
use craft_behavior::dock::{Column, DockEdge, Floating, Group, Layout, Node, SplitSize, StackEntry, Workspace};
use craft_ui::contract::{Bind, BodyCx, Role, Tracked};
use craft_ui::docking::{DockConfig, DockPanels, SourceKind};
use craft_ui::patterns::dock::DockArea;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Key, Modifiers, Pos2, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

const UPPER: usize = 1;
const LOWER: usize = 2;
const FIRST: usize = 3;
const BEHIND: usize = 4;
const ICONIC: usize = 5;
const SECTION: usize = 6;
const SECTION_TWO: usize = 7;
const FLOATING: usize = 8;

const ROOM: Vec2 = Vec2::new(1000.0, 640.0);

/// The bodies, which note where the iconic column's panel shows.
struct Bodies {
    flyout: Rc<Cell<Rect>>,
}

impl DockPanels<usize> for Bodies {
    fn body(&mut self, panel: &usize, ui: &mut Ui, _: &mut BodyCx<'_>) {
        if *panel == ICONIC {
            self.flyout.set(ui.max_rect());
        }
    }
}

/// Every kind of divider and window edge a dock shows: a start dock of a column with two groups, a tab group beside an
/// accordion, an end dock collapsed to icons, and a floating window over the top of the middle.
fn layout() -> Layout<usize> {
    let start = Node::dock(DockEdge::Start, vec![Column::new(vec![Group::new(vec![UPPER], 0), Group::new(vec![LOWER], 0)])]);
    let mut collapsed = Column::new(vec![Group::new(vec![ICONIC], 0)]);
    collapsed.iconic = true;
    let end = Node::dock(DockEdge::End, vec![collapsed]);
    let accordion = Node::stack(vec![StackEntry::new(SECTION), StackEntry::new(SECTION_TWO)]);
    let middle = Node::split(Axis::X, SplitSize::Ratio(0.5), Node::tabs(vec![FIRST, BEHIND], 0), accordion);
    let root = Node::split(Axis::X, SplitSize::Ratio(0.25), start, Node::split(Axis::X, SplitSize::Ratio(0.85), middle, end));
    let window = Floating::single(FLOATING as u64, vec![FLOATING], 0, Rect::from_min_size(Pos2::new(460.0, 60.0), Vec2::new(220.0, 160.0)));
    Layout::new(Some(root), vec![window])
}

/// A dock over [`layout`], and what the trials read of it.
struct Bed {
    fixture: Fixture,
    workspace: Rc<RefCell<Arc<Workspace<usize>>>>,
    /// The middles of the window's grips the area reported in its last pass.
    grips: Rc<RefCell<Vec<Pos2>>>,
    /// Where the iconic column's panel last showed.
    flyout: Rc<Cell<Rect>>,
}

fn bed(locked: bool, holds: bool) -> Bed {
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(layout()))));
    let grips: Rc<RefCell<Vec<Pos2>>> = Rc::default();
    let flyout = Rc::new(Cell::new(Rect::NOTHING));
    let (held, seen, shown_at) = (Rc::clone(&workspace), Rc::clone(&grips), Rc::clone(&flyout));
    let (specs, mut open) = (Tracked::new(Numbered), None);
    let mut fixture = Fixture::new(move |ui| {
        let mut shown = held.borrow().clone();
        let mut bodies = Bodies { flyout: Rc::clone(&shown_at) };
        let config = DockConfig::default().lock_holds_sizes(holds);
        let mut area = DockArea::new("Dock", Bind::bound(&mut shown), &specs, &mut bodies, config).flyout(Bind::bound(&mut open));
        if locked {
            area = area.locked();
        }
        let sources = area.show(ui).sources;
        let edges = sources.iter().filter(|source| matches!(source.kind, SourceKind::WindowResize(..)));
        *seen.borrow_mut() = edges.map(|source| source.rect.center()).collect();
        *held.borrow_mut() = shown;
    });
    fixture.room(ROOM).settle();
    Bed { fixture, workspace, grips, flyout }
}

impl Bed {
    /// Whether a drag from `from`, one way or the other, changes the layout.
    fn drags(&mut self, from: Pos2) -> bool {
        let before = self.workspace.borrow().layout().clone();
        [Vec2::splat(30.0), Vec2::splat(-30.0)].into_iter().any(|by| {
            self.fixture.drag_at(from, by).settle();
            *self.workspace.borrow().layout() != before
        })
    }

    fn dividers(&self) -> Vec<Target> {
        self.fixture.by_role(Role::SPLITTER)
    }
}

/// Lock Workspace alone still resizes, and so does an unlocked dock with the option on: only a locked dock with the option
/// on holds every divider and every edge of a floating window.
#[trial]
fn only_a_lock_that_holds_sizes_stops_the_dividers_and_the_window_edges() {
    let open = bed(true, false);
    let dividers: Vec<Pos2> = open.dividers().iter().map(Target::center).collect();
    let grips = open.grips.borrow().clone();
    assert!(dividers.len() >= 5, "the splits, the column's groups, its edge, the icons' edge and the accordion: {dividers:?}");
    assert!(!grips.is_empty(), "a locked window still resizes without the option");
    for at in dividers.into_iter().chain(grips) {
        assert!(bed(true, false).drags(at), "a drag at {at:?} resizes a locked dock without the option");
        assert!(bed(false, true).drags(at), "a drag at {at:?} resizes an unlocked dock");
        assert!(!bed(true, true).drags(at), "a drag at {at:?} resizes nothing while the lock holds the sizes");
    }
    assert!(bed(true, true).grips.borrow().is_empty(), "a held window has no grips");
}

/// Neither Tab and the arrow keys nor assistive technology move a held divider: it is no Tab stop, and its node is
/// disabled.
#[trial]
fn a_held_divider_takes_no_keys_and_no_value() {
    let mut free = bed(true, false);
    let mut held = bed(true, true);
    let start = held.workspace.borrow().layout().clone();
    let on_divider = |bed: &Bed| {
        let focused = craft_ui::testing::access::focused_key(bed.fixture.tree());
        bed.dividers().iter().any(|divider| divider.node == focused)
    };
    let mut reached = [false; 2];
    for _ in 0..40 {
        for (bed, reached) in [&mut free, &mut held].into_iter().zip(&mut reached) {
            bed.fixture.key(Key::Tab, Modifiers::NONE).idle(2);
            *reached |= on_divider(bed);
        }
    }
    assert_eq!(reached, [true, false], "Tab reaches a divider of the dock that resizes, and none of the held one");

    let dividers = held.dividers();
    assert!(!dividers.is_empty(), "the held dividers keep their nodes");
    for divider in dividers {
        assert!(held.fixture.tree().is_disabled_key(divider.node), "the node of a held divider is disabled");
        let value = held.fixture.tree().numeric_of(divider.node).and_then(|number| number.value).expect("a divider has a value");
        for asked in [value - 30.0, value + 30.0] {
            held.fixture.access(AccessActionKind::SetValue(asked), &divider).settle();
        }
    }
    assert_eq!(*held.workspace.borrow().layout(), start, "no value moves a held divider");
}

/// A lock that holds the sizes leaves the panels working: a click shows a tab behind, and an icon opens its flyout, whose
/// edge then holds its width.
#[trial]
fn the_panels_work_while_the_lock_holds_the_sizes() {
    let widths = [false, true].map(|holds| {
        let mut bed = bed(true, holds);
        let tab = bed.fixture.by_label(&format!("Panel {BEHIND}")).expect("the tab behind");
        bed.fixture.click(&tab).settle();
        let shown = bed.workspace.borrow().layout().place(&BEHIND).and_then(|place| bed.workspace.borrow().layout().node_of(&place).cloned());
        assert!(matches!(shown, Some(Node::Tabs { active: 1, .. })), "holds {holds}: the click shows the tab: {shown:?}");

        let icon = bed.fixture.by_label(&format!("Panel {ICONIC}")).expect("the icon");
        bed.fixture.click(&icon).settle();
        let before = bed.flyout.get();
        assert!(before.is_positive(), "holds {holds}: the icon opens the flyout");
        // The flyout opens to the left of the end dock, so its free edge is at the left of its body.
        bed.fixture.drag_at(Pos2::new(before.left(), before.center().y), Vec2::new(-60.0, 0.0)).settle();
        (before.width(), bed.flyout.get().width())
    });
    let [(free, dragged), (held, kept)] = widths;
    assert!(dragged > free + 20.0, "the flyout's edge resizes it without the option: {free} to {dragged}");
    assert!((held - kept).abs() < 0.5, "the held flyout keeps its width: {held} to {kept}");
}

/// A dock that locks while a divider is under a drag moves it no further, and the release changes nothing.
#[trial]
fn a_lock_in_the_middle_of_a_drag_stops_the_divider() {
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(layout()))));
    let locked = Rc::new(Cell::new(false));
    let (held, locks, specs) = (Rc::clone(&workspace), Rc::clone(&locked), Tracked::new(Numbered));
    let mut fixture = Fixture::new(move |ui| {
        let mut shown = held.borrow().clone();
        let mut bodies = Bodies { flyout: Rc::default() };
        let area = DockArea::new("Dock", Bind::bound(&mut shown), &specs, &mut bodies, DockConfig::default().lock_holds_sizes(true));
        let area = if locks.get() { area.locked() } else { area };
        area.show(ui);
        *held.borrow_mut() = shown;
    });
    fixture.room(ROOM).settle();
    let tall = |divider: &Target| divider.rect.height() > divider.rect.width();
    // The divider of the middle split, between the tab group and the accordion.
    let near = |divider: &Target| (divider.center().x - ROOM.x * 0.57).abs();
    let middle = fixture.by_role(Role::SPLITTER).into_iter().filter(tall).min_by(|a, b| near(a).total_cmp(&near(b))).expect("the middle divider");
    let at = Pos2::new(middle.center().x, ROOM.y - 60.0);
    fixture.drag_hold_at(at, Vec2::new(30.0, 0.0));
    locked.set(true);
    fixture.idle(2);
    let stopped = workspace.borrow().layout().clone();
    fixture.frame(vec![craft_ui::testing::pointer::moved(at + Vec2::new(90.0, 0.0))]);
    fixture.release_at(at + Vec2::new(90.0, 0.0)).settle();
    assert_eq!(*workspace.borrow().layout(), stopped, "neither the move nor the release under the lock resizes");
}
