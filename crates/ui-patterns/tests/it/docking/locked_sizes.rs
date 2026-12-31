//! `DockConfig::lock_holds_sizes`: a locked dock also holds the sizes of its groups, columns and windows, and its panels
//! keep working.

use super::Numbered;
use craft_behavior::dock::{Action, Column, DockEdge, Floating, Group, Layout, Node, Permissions, SplitSize, StackEntry, Workspace};
use craft_behavior::{Axis, EditEvent, EditPolicy, Mixed};
use craft_ui::contract::{Bind, BodyCx, Role, Tracked};
use craft_ui::docking::{DockConfig, DockEvent, DockPanels, SourceKind};
use craft_ui::patterns::dock::DockArea;
use craft_ui::runtime::windows::ResizeEdge;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::pointer;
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

type Edits = Rc<RefCell<Vec<EditEvent<Arc<Workspace<usize>>>>>>;

/// A dock over [`layout`], and what the trials read of it.
struct Bed {
    fixture: Fixture,
    workspace: Rc<RefCell<Arc<Workspace<usize>>>>,
    /// The middles of the window's grips the area reported in its last pass.
    grips: Rc<RefCell<Vec<Pos2>>>,
    right_grip: Rc<Cell<Option<Pos2>>>,
    move_band: Rc<Cell<Option<Pos2>>>,
    edits: Edits,
    placed: Rc<Cell<bool>>,
    /// Where the iconic column's panel last showed.
    flyout: Rc<Cell<Rect>>,
}

fn bed(locked: bool, holds: bool) -> Bed {
    bed_with_lock(Rc::new(Cell::new(locked)), holds, EditPolicy::WriteThrough)
}

fn bed_with_lock(locked: Rc<Cell<bool>>, holds: bool, policy: EditPolicy) -> Bed {
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(layout()))));
    let grips: Rc<RefCell<Vec<Pos2>>> = Rc::default();
    let flyout = Rc::new(Cell::new(Rect::NOTHING));
    let (held, seen, shown_at) = (Rc::clone(&workspace), Rc::clone(&grips), Rc::clone(&flyout));
    let right_grip = Rc::new(Cell::new(None));
    let move_band = Rc::new(Cell::new(None));
    let edits = Edits::default();
    let placed = Rc::new(Cell::new(false));
    let (right, band, recorded, reported) = (Rc::clone(&right_grip), Rc::clone(&move_band), Rc::clone(&edits), Rc::clone(&placed));
    let (specs, mut open) = (Tracked::new(Numbered), None);
    let mut fixture = Fixture::new(move |ui| {
        let mut shown = held.borrow().clone();
        let mut bodies = Bodies { flyout: Rc::clone(&shown_at) };
        let config = DockConfig::default().lock_holds_sizes(holds).native_windows(false);
        let mut area = DockArea::new("Dock", Bind::bound(&mut shown).policy(policy), &specs, &mut bodies, config).flyout(Bind::bound(&mut open));
        if locked.get() {
            area = area.locked();
        }
        let out = area.show(ui);
        let sources = out.sources;
        let edges = sources.iter().filter(|source| matches!(source.kind, SourceKind::WindowResize(..)));
        *seen.borrow_mut() = edges.map(|source| source.rect.center()).collect();
        right
            .set(sources.iter().find(|source| matches!(source.kind, SourceKind::WindowResize(FLOATING, ResizeEdge::Right))).map(|s| s.rect.center()));
        band.set(sources.iter().find(|source| matches!(source.kind, SourceKind::WindowGrip(FLOATING))).map(|s| s.rect.center()));
        recorded.borrow_mut().extend(out.edit);
        reported.set(reported.get() || out.events.iter().any(|event| matches!(event, DockEvent::FloatPlaced { .. })));
        *held.borrow_mut() = shown;
    });
    fixture.room(ROOM).settle();
    Bed { fixture, workspace, grips, right_grip, move_band, edits, placed, flyout }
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
    let heights = [false, true].map(|holds| {
        let mut bed = bed(true, holds);
        let tab = bed.fixture.by_label(&format!("Panel {BEHIND}")).expect("the tab behind");
        bed.fixture.click(&tab).settle();
        let shown = bed.workspace.borrow().layout().place(&BEHIND).and_then(|place| bed.workspace.borrow().layout().node_of(&place).cloned());
        assert!(matches!(shown, Some(Node::Tabs { active: 1, .. })), "holds {holds}: the click shows the tab: {shown:?}");

        let icon = bed.fixture.by_label(&format!("Panel {ICONIC}")).expect("the icon");
        bed.fixture.click(&icon).settle();
        let before = bed.flyout.get();
        assert!(before.is_positive(), "holds {holds}: the icon opens the flyout");
        let group = |bed: &Bed| {
            let body = bed.flyout.get().center();
            bed.fixture.by_role(Role::TAB_PANEL).into_iter().map(|group| group.rect).find(|rect| rect.contains(body)).expect("the flyout's group")
        };
        let before = group(&bed);
        bed.fixture.drag_at(Pos2::new(before.center().x, before.bottom()), Vec2::new(0.0, 60.0)).settle();
        (before.height(), group(&bed).height())
    });
    let [(free, dragged), (held, kept)] = heights;
    assert!(dragged > free + 20.0, "the flyout's edge resizes it without the option: {free} to {dragged}");
    assert!((held - kept).abs() < 0.5, "the held flyout keeps its height: {held} to {kept}");
}

fn middle_divider(fixture: &Fixture) -> Target {
    let tall = |divider: &Target| divider.rect.height() > divider.rect.width();
    let near = |divider: &Target| (divider.center().x - ROOM.x * 0.57).abs();
    fixture.by_role(Role::SPLITTER).into_iter().filter(tall).min_by(|a, b| near(a).total_cmp(&near(b))).expect("the middle divider")
}

/// A dock that locks while a divider is under a drag moves it no further, and the release changes nothing.
#[trial]
fn a_lock_in_the_middle_of_a_drag_stops_the_divider() {
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(layout()))));
    let locked = Rc::new(Cell::new(false));
    let (held, locks, specs) = (Rc::clone(&workspace), Rc::clone(&locked), Tracked::new(Numbered));
    let mut fixture = Fixture::new(move |ui| {
        let mut shown = held.borrow().clone();
        let mut bodies = Bodies { flyout: Rc::new(Cell::new(Rect::NOTHING)) };
        let area = DockArea::new("Dock", Bind::bound(&mut shown), &specs, &mut bodies, DockConfig::default().lock_holds_sizes(true));
        let area = if locks.get() { area.locked() } else { area };
        area.show(ui);
        *held.borrow_mut() = shown;
    });
    fixture.room(ROOM).settle();
    let middle = middle_divider(&fixture);
    let at = Pos2::new(middle.center().x, ROOM.y - 60.0);
    fixture.drag_hold_at(at, Vec2::new(30.0, 0.0));
    locked.set(true);
    fixture.idle(2);
    let stopped = workspace.borrow().layout().clone();
    fixture.frame(vec![craft_ui::testing::pointer::moved(at + Vec2::new(90.0, 0.0))]);
    fixture.release_at(at + Vec2::new(90.0, 0.0)).settle();
    assert_eq!(*workspace.borrow().layout(), stopped, "neither the move nor the release under the lock resizes");
}

#[trial]
fn a_lock_that_holds_sizes_commits_a_floating_resize() {
    let locked = Rc::new(Cell::new(false));
    let mut bed = bed_with_lock(Rc::clone(&locked), true, EditPolicy::OnCommit);
    bed.edits.borrow_mut().clear();
    let start = bed.workspace.borrow().clone();
    let grip = bed.right_grip.get().expect("the right window grip");
    let by = Vec2::new(70.0, 0.0);
    bed.fixture.drag_hold_at(grip, by);
    let (id, reached) = bed
        .edits
        .borrow()
        .iter()
        .rev()
        .find_map(|event| match event {
            EditEvent::Update { id, value, .. } => Some((*id, value.clone())),
            _ => None,
        })
        .expect("the drag resized the window");
    assert!(reached.layout().floating[0].rect.width() > start.layout().floating[0].rect.width());
    assert_eq!(*bed.workspace.borrow(), start, "the binding waits for the commit");

    let further = grip + by * 2.0;
    locked.set(true);
    bed.fixture.frame(vec![pointer::moved(further)]).settle();
    assert!(matches!(bed.edits.borrow().last(), Some(EditEvent::Commit { id: ended, before: Mixed::Same(before), after, .. })
        if *ended == id && *before == start && after.layout() == reached.layout()));
    assert_eq!(bed.workspace.borrow().layout(), reached.layout(), "the commit keeps the size reached");
    bed.edits.borrow_mut().clear();

    // The grip under the press stays until the release.
    bed.fixture.release_at(further).settle();
    assert!(bed.grips.borrow().is_empty(), "the lock removes the grips");
    assert!(bed.edits.borrow().is_empty(), "the release adds no edit");
    assert_eq!(bed.workspace.borrow().layout(), reached.layout(), "the size stays committed");
}

#[trial]
fn a_window_move_released_under_a_lock_leaves_its_position() {
    for holds in [false, true] {
        let locked = Rc::new(Cell::new(false));
        let mut bed = bed_with_lock(Rc::clone(&locked), holds, EditPolicy::OnCommit);
        let start = bed.workspace.borrow().layout().clone();
        let band = bed.move_band.get().expect("the floating window's move band");
        let by = Vec2::new(80.0, 40.0);
        bed.fixture.drag_hold_at(band, by);
        assert!(bed.move_band.get().is_some_and(|at| at.distance(band) > 20.0), "the window is moving");
        locked.set(true);
        bed.fixture.idle(2);
        bed.fixture.release_at(band + by).settle();
        assert_eq!(*bed.workspace.borrow().layout(), start, "the lock keeps the window's position with holds={holds}");
        assert!(bed.move_band.get().is_some_and(|at| at.distance(band) < 1.0), "the window shows at its saved position");
        assert!(!bed.placed.get(), "the dock reports no placement with holds={holds}");
    }
}

#[trial]
fn a_lock_holding_sizes_keeps_a_keyboard_resize_and_refuses_a_keyboard_move() {
    use craft_ui::runtime::commands::{FireSource, WindowCommand, fire};

    for command in [WindowCommand::Size, WindowCommand::Move] {
        let locked = Rc::new(Cell::new(false));
        let mut bed = bed_with_lock(Rc::clone(&locked), true, EditPolicy::OnCommit);
        let tab = bed.fixture.by_label(&format!("Panel {FLOATING}")).expect("the floating window's tab");
        bed.fixture.access(AccessActionKind::Focus, &tab).settle();
        let start = bed.workspace.borrow().layout().floating[0].rect;
        bed.edits.borrow_mut().clear();
        assert!(fire(bed.fixture.ctx(), command, FireSource::Menu), "the window accepts {command:?}");
        bed.fixture.idle(2).key(Key::ArrowRight, Modifiers::SHIFT).settle();
        let reached = bed
            .edits
            .borrow()
            .iter()
            .rev()
            .find_map(|event| match event {
                EditEvent::Update { value, .. } => Some(value.layout().floating[0].rect),
                _ => None,
            })
            .expect("the arrow changes the window's rect");
        assert_ne!(reached, start);
        assert_eq!(bed.workspace.borrow().layout().floating[0].rect, start, "the binding waits for the commit");

        locked.set(true);
        bed.fixture.settle();
        if command == WindowCommand::Size {
            assert!(reached.width() > start.width());
            assert!(matches!(bed.edits.borrow().last(), Some(EditEvent::Commit { .. })));
            assert_eq!(bed.workspace.borrow().layout().floating[0].rect, reached);
        } else {
            assert_eq!(reached.size(), start.size());
            bed.fixture.key(Key::Enter, Modifiers::NONE).settle();
            assert!(matches!(bed.edits.borrow().last(), Some(EditEvent::Cancel { .. })));
            assert_eq!(bed.workspace.borrow().layout().floating[0].rect, start);
        }
    }
}

/// A keyboard Move stays a move where the host changes the window's width during it: a lock that arrives with the new width
/// refuses it.
#[trial]
fn a_lock_refuses_a_keyboard_move_of_a_window_whose_width_changed() {
    use craft_ui::runtime::commands::{FireSource, WindowCommand, fire};

    for (locks, holds) in [(false, false), (true, false), (true, true)] {
        let locked = Rc::new(Cell::new(false));
        let mut bed = bed_with_lock(Rc::clone(&locked), holds, EditPolicy::OnCommit);
        let tab = bed.fixture.by_label(&format!("Panel {FLOATING}")).expect("the floating window's tab");
        bed.fixture.access(AccessActionKind::Focus, &tab).settle();
        assert!(fire(bed.fixture.ctx(), WindowCommand::Move, FireSource::Menu), "the window accepts Move");
        bed.fixture.idle(2).key(Key::ArrowRight, Modifiers::SHIFT).settle();
        let start = bed.workspace.borrow().layout().floating[0].rect;
        let wider = Rect::from_min_size(start.min, start.size() + Vec2::new(60.0, 0.0));
        let widen = Action::move_floating(FLOATING, wider);
        Arc::make_mut(&mut *bed.workspace.borrow_mut()).apply(widen, false, |_| Permissions::ALL).unwrap();
        locked.set(locks);
        bed.fixture.settle();
        bed.fixture.key(Key::ArrowRight, Modifiers::SHIFT).settle();
        bed.fixture.key(Key::Enter, Modifiers::NONE).settle();
        let ended = bed.workspace.borrow().layout().floating[0].rect;
        assert_eq!(ended.min != start.min, !locks, "only an unlocked window moves, locks={locks}, holds={holds}");
    }
}

/// Size mode of a collapsed window that ends without a new width leaves the window's place and edge alone, also where its
/// strip is nearer the other edge than the one it keeps to.
#[trial]
fn size_mode_leaves_the_place_and_the_edge_of_a_collapsed_window() {
    use craft_ui::runtime::commands::{FireSource, WindowCommand, fire};

    for edge in [Some(DockEdge::End), None] {
        let mut bed = bed_with_lock(Rc::new(Cell::new(true)), false, EditPolicy::OnCommit);
        let mut layout = layout();
        let window = &mut layout.floating[0];
        window.column.iconic = true;
        window.rect = Rect::from_min_size(Pos2::new(60.0, 60.0), Vec2::new(220.0, 160.0));
        window.edge = edge;
        *bed.workspace.borrow_mut() = Arc::new(Workspace::new(layout));
        bed.fixture.settle();
        let start = bed.workspace.borrow().layout().clone();
        let icon = bed.fixture.by_label(&format!("Panel {FLOATING}")).expect("the floating window's icon");
        bed.fixture.access(AccessActionKind::Focus, &icon).settle();
        assert!(fire(bed.fixture.ctx(), WindowCommand::Size, FireSource::Menu), "the window accepts Size");
        bed.fixture.idle(2);
        bed.placed.set(false);
        bed.fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert!(bed.placed.get(), "Enter ends the mode");
        assert_eq!(*bed.workspace.borrow().layout(), start, "the window keeps its rect and its edge, {edge:?}");
    }
}

#[trial]
fn a_divider_that_already_has_focus_ignores_arrows_under_the_lock() {
    let locked = Rc::new(Cell::new(false));
    let mut bed = bed_with_lock(Rc::clone(&locked), true, EditPolicy::WriteThrough);
    let divider = middle_divider(&bed.fixture);
    bed.fixture.access(AccessActionKind::Focus, &divider).settle();
    assert_eq!(bed.fixture.tree().focused_key(), divider.node, "the divider has focus before locking");
    let start = bed.workspace.borrow().layout().clone();
    bed.fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    let resized = bed.workspace.borrow().layout().clone();
    assert_ne!(resized, start, "the focused divider takes arrows before locking");

    locked.set(true);
    bed.fixture.key(Key::ArrowLeft, Modifiers::NONE).settle();
    assert_eq!(*bed.workspace.borrow().layout(), resized, "the arrow on the first locked frame leaves the size alone");
    bed.fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    assert_eq!(*bed.workspace.borrow().layout(), resized, "the next arrow leaves the size alone");
}
