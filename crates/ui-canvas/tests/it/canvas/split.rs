//! `SplitViews`: the panes of the arrangements in reading order, the divider lists that do not fit, the dividers'
//! bounds and spans as the pointer drags them, and the document tabs dropped on the views.

use craft_behavior::dock::{DocumentGroup, DocumentWindows};
use craft_behavior::kurbo::{Point, Size};
use craft_behavior::{CancelReason, CanvasView, EditEvent, GesturePhase, PartKey, PointerButton};
use craft_keymap::Mods;
use craft_ui::canvas::{
    Canvas, CanvasTool, PanePress, SplitAt, SplitLayout, SplitViews, TabDrop, TabDropTarget, ToolAction, ToolContext, ToolHost, ToolPath,
    ToolPointer, tool_pass,
};
use craft_ui::contract::{Bind, Role, Show as _, ShowContainer as _};
use craft_ui::primitives::Draw;
use craft_ui::runtime::env::Direction;
use craft_ui::tabs::{DocumentTab, DocumentTabs, DocumentTabsEvent};
use craft_ui::testing::focus::{AccessActionKind, access_request_on};
use craft_ui::testing::{Fixture, Story, StoryData, StoryOutput, pointer, trial};
use egui::{Pos2, Rect, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The area the geometry rows lay out in, in points.
const FULL: Rect = Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(600.0, 400.0));

/// The room the drag rows show the split views in: wide enough that a Tile of five keeps `least_pane` on both sides
/// of each column line.
const ROOM: Vec2 = Vec2::new(600.0, 400.0);

/// The slack of a coordinate comparison after f32 maths, in points.
const TOLERANCE: f32 = 0.5;

const PANE: PartKey = PartKey::new("pane");
const DIVIDER: PartKey = PartKey::new("divider");

#[trial]
fn clicking_a_control_in_an_inactive_pane_activates_both() {
    use craft_ui::buttons::Button;
    let seen = Rc::new(RefCell::new((Vec::new(), 0)));
    let held = seen.clone();
    let mut at = SplitAt::default();
    let mut active = 0;
    let mut fixture = Fixture::new(move |ui| {
        let views = SplitViews::new("Views", SplitLayout::TwoUpVertical, Bind::bound(&mut at))
            .active(active)
            .pane_press(PanePress::Interact)
            .show_panes(ui, |ui, _, pane| {
                if pane.index == 1 && Button::new("Pane action").show(ui).clicked() {
                    held.borrow_mut().1 += 1;
                }
            });
        if let Some(pane) = views.output.activated {
            active = pane;
            held.borrow_mut().0.push(pane);
        }
    });
    fixture.room(ROOM).settle();
    let button = fixture.by_label("Pane action").unwrap_or_else(|| panic!("the pane action is shown"));
    fixture.click(&button).settle();
    let seen = seen.borrow();
    assert_eq!(seen.0, [1], "the inactive pane becomes active");
    assert_eq!(seen.1, 1, "the same click operates the control");
}

/// A tool that counts the presses it takes, of every button: one that takes the secondary button (a 3D view's
/// right-drag orbit) would act on a secondary press the divider let through.
struct Counter(Rc<Cell<usize>>);

impl CanvasTool for Counter {
    fn takes(&self, _: PointerButton, _: Mods) -> bool {
        true
    }

    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        self.0.set(self.0.get() + 1);
        ToolAction::Claimed
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the counter's form")
    }
}

/// L-160d: the divider between two pane canvases, one with a view (its body on a layer of its own) and one without,
/// takes a press on either side of the line between them: its drag moves the divider and no canvas tool takes it.
/// L-164c: a secondary press on it, clicked or dragged, stays with it too, as it does on the nav column.
#[trial]
fn a_divider_between_pane_canvases_takes_the_press_over_both() {
    let presses = Rc::new(Cell::new(0));
    let seen = Rc::new(RefCell::new((SplitAt::default(), None::<egui::Id>)));
    let (counted, held) = (Rc::clone(&presses), Rc::clone(&seen));
    let mut at = SplitAt::default();
    let mut fixture = Fixture::new(move |ui| {
        let views = SplitViews::new("Views", SplitLayout::TwoUpVertical, Bind::bound(&mut at)).count(2).pane_press(PanePress::Interact).show_panes(
            ui,
            |ui, _, pane| {
                let canvas = Canvas::new(if pane.index == 0 { "Scene" } else { "Flat" }).document(Size::new(600.0, 400.0));
                let canvas = if pane.index == 1 { canvas.view(CanvasView::new(pane.rect, Point::new(300.0, 200.0), 1.0)) } else { canvas };
                let _ = canvas.show_at(ui, pane.rect, |ui, body| {
                    if let Some(pass) = tool_pass(&body.env) {
                        let _ = ToolHost::new().run(ui, &pass, &mut Counter(Rc::clone(&counted)));
                    }
                });
            },
        );
        *held.borrow_mut() = (at.clone(), Some(views.output.edit.response.id));
    });
    fixture.room(ROOM).settle();
    let id = seen.borrow().1.unwrap_or_else(|| panic!("the split views were shown"));
    for side in [-1.0, 1.0] {
        let divider = fixture.part(id, DIVIDER.at(0)).unwrap_or_else(|| panic!("the divider is shown")).rect;
        let before = seen.borrow().0.clone();
        fixture.drag_at(divider.center() + Vec2::new(side, 0.0), Vec2::new(40.0, 0.0)).settle();
        assert_ne!(seen.borrow().0, before, "a drag {side} pt off the divider's middle moves it");
    }
    assert_eq!(presses.get(), 0, "neither canvas's tool took a press on the divider");

    // The tool counts a secondary press beside the divider, so its silence below means something.
    let divider = fixture.part(id, DIVIDER.at(0)).unwrap_or_else(|| panic!("the divider is shown")).rect;
    let beside = divider.center() + Vec2::new(divider.width() + 40.0, 0.0);
    fixture.frame(vec![pointer::moved(beside)]).frame(vec![pointer::secondary(beside, true)]).frame(vec![pointer::secondary(beside, false)]).settle();
    let reached = presses.get();
    assert!(reached > 0, "a secondary press beside the divider reaches the canvas's tool");
    let before = seen.borrow().0.clone();
    for side in [-1.0, 1.0] {
        let at = divider.center() + Vec2::new(side, 0.0);
        let to = at + Vec2::new(40.0, 0.0);
        fixture.frame(vec![pointer::moved(at)]).frame(vec![pointer::secondary(at, true)]).frame(vec![pointer::secondary(at, false)]).settle();
        fixture.frame(vec![pointer::moved(at)]).frame(vec![pointer::secondary(at, true)]).frame(vec![pointer::moved(to)]);
        fixture.frame(vec![pointer::secondary(to, false)]).settle();
    }
    assert_eq!(presses.get(), reached, "no secondary press on the divider reached a canvas's tool");
    assert_eq!(seen.borrow().0, before, "a secondary drag across the divider moves nothing");
}

/// Guards the no-edge option losing its meaning: two panes with `ActiveMark::None` paint less than the same panes with
/// the default edge, which outlines the active pane.
#[trial]
fn views_without_an_active_mark_paint_no_edge() {
    use craft_ui::canvas::ActiveMark;
    let painted = |mark: ActiveMark| {
        let mut at = SplitAt::default();
        let mut fixture = Fixture::new(move |ui| {
            let _ =
                SplitViews::new("Views", SplitLayout::TwoUpVertical, Bind::bound(&mut at)).active(1).active_mark(mark).show_panes(ui, |_, _, _| {});
        });
        fixture.room(ROOM).settle();
        fixture.frame_shapes().len()
    };
    assert!(painted(ActiveMark::None) < painted(ActiveMark::Edge), "the default edge is a shape the no-edge views leave out");
}

/// While the active view shows outside the panes (a floating document window), no pane has the active edge and a press
/// on any pane, the first one included, activates it.
#[trial]
fn an_active_view_elsewhere_leaves_every_pane_to_activate() {
    let shown = |elsewhere: bool| {
        let pressed = Rc::new(RefCell::new(Vec::new()));
        let held = pressed.clone();
        let rects = Rc::new(RefCell::new(Vec::new()));
        let laid = rects.clone();
        let mut at = SplitAt::default();
        let mut fixture = Fixture::new(move |ui| {
            let views = SplitViews::new("Views", SplitLayout::TwoUpVertical, Bind::bound(&mut at)).active_elsewhere(elsewhere);
            let views = views.show_panes(ui, |_, _, pane| pane.rect);
            held.borrow_mut().extend(views.output.activated);
            *laid.borrow_mut() = views.inner.unwrap_or_default();
        });
        fixture.room(ROOM).settle();
        let shapes = fixture.frame_shapes().len();
        let panes = rects.borrow().clone();
        for pane in panes {
            fixture.click_at(pane.center()).settle();
        }
        // The press and its release may each report the pane.
        let mut pressed = pressed.take();
        pressed.dedup();
        (shapes, pressed)
    };
    let (inside, elsewhere) = (shown(false), shown(true));
    assert_eq!(inside.1, [1], "a press on the active pane reports nothing");
    assert_eq!(elsewhere.1, [0, 1], "every pane activates");
    assert!(elsewhere.0 < inside.0, "no pane has the active edge");
}

/// The Tab stop of a pane that is not active acts from the keyboard as from a press.
#[trial]
fn enter_and_space_activate_a_focused_pane() {
    use egui::{Key, Modifiers};
    let activated = Rc::new(RefCell::new(Vec::new()));
    let held = activated.clone();
    let mut at = SplitAt::default();
    let mut fixture = Fixture::new(move |ui| {
        let views = SplitViews::new("Views", SplitLayout::TwoUpVertical, Bind::bound(&mut at)).active_elsewhere(true);
        held.borrow_mut().extend(views.show_panes(ui, |_, _, _| {}).output.activated);
    });
    fixture.room(ROOM).settle();
    for key in [Key::Enter, Key::Space] {
        fixture.key(Key::Tab, Modifiers::NONE);
        fixture.key(key, Modifiers::NONE).settle();
    }
    assert_eq!(*activated.borrow(), [0, 1], "Enter activates the first pane and Space the second");
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() <= TOLERANCE
}

/// The panes follow reading order (row by row, then along the row) and no two overlap.
fn in_reading_order_without_overlap(panes: &[Rect], what: &str) {
    for (i, a) in panes.iter().enumerate() {
        for (j, b) in panes.iter().enumerate().skip(i + 1) {
            let overlap = a.intersect(*b);
            assert!(overlap.width() <= TOLERANCE || overlap.height() <= TOLERANCE, "{what}: panes {i} and {j} overlap: {a:?} {b:?}");
            let later = b.center().y > a.bottom() - TOLERANCE || (near(a.top(), b.top()) && b.center().x > a.center().x);
            assert!(later, "{what}: pane {j} comes after pane {i} in reading order: {a:?} {b:?}");
        }
    }
}

/// Tile's order: each pane after the one before it down its column, or in a later column.
fn in_column_order_without_overlap(panes: &[Rect], what: &str) {
    for (i, a) in panes.iter().enumerate() {
        for (j, b) in panes.iter().enumerate().skip(i + 1) {
            let overlap = a.intersect(*b);
            assert!(overlap.width() <= TOLERANCE || overlap.height() <= TOLERANCE, "{what}: panes {i} and {j} overlap: {a:?} {b:?}");
            let later = b.center().x > a.right() - TOLERANCE || (near(a.left(), b.left()) && b.center().y > a.center().y);
            assert!(later, "{what}: pane {j} comes after pane {i} column by column: {a:?} {b:?}");
        }
    }
}

fn widths(panes: &[Rect]) -> Vec<f32> {
    panes.iter().map(|pane| pane.width()).collect()
}

fn show(ui: &mut egui::Ui, data: &mut StoryData, layout: SplitLayout, count: usize) -> StoryOutput {
    let (at, at_at) = data.value_at("split", SplitAt::default());
    SplitViews::new("Views", layout, at_at.bind(at)).count(count).show(ui, |_, _| ()).output.into()
}

fn tiled(ui: &mut egui::Ui, data: &mut StoryData) -> StoryOutput {
    show(ui, data, SplitLayout::Tile, 5)
}

fn three_stacked(ui: &mut egui::Ui, data: &mut StoryData) -> StoryOutput {
    show(ui, data, SplitLayout::ThreeUpStacked, 3)
}

fn rect_of(fixture: &Fixture, part: PartKey, index: u64) -> Rect {
    let id = fixture.root_id().unwrap_or_else(|| panic!("the split views were shown"));
    fixture.part(id, part.at(index)).unwrap_or_else(|| panic!("part {index} is shown")).rect
}

fn drag_divider(fixture: &mut Fixture, index: u64, by: Vec2) {
    let id = fixture.root_id().unwrap_or_else(|| panic!("the split views were shown"));
    let grip = fixture.part(id, DIVIDER.at(index)).unwrap_or_else(|| panic!("divider {index} is shown"));
    fixture.drag(&grip, by);
}

/// What the tab-drop host reported since the last drag.
struct Seen {
    drops: Vec<TabDrop<usize>>,
    torn: usize,
    views: Rect,
}

// `egui::Rect` has no `Default`; nothing is shown before the first frame.
impl Default for Seen {
    fn default() -> Self {
        Seen { drops: Vec::new(), torn: 0, views: Rect::NOTHING }
    }
}

/// A document strip above split views in `layout` with `count` documents that take every drop but at `refused`.
fn tab_host(layout: SplitLayout, count: usize, refused: Option<TabDropTarget>, direction: Direction) -> (Fixture, Rc<RefCell<Seen>>) {
    let seen = Rc::new(RefCell::new(Seen::default()));
    let held = seen.clone();
    let mut at = SplitAt::default();
    let mut fixture = Fixture::new(move |ui| {
        let tabs = [DocumentTab::new(0_usize, "One"), DocumentTab::new(1, "Two")];
        let strip = DocumentTabs::new("Documents", &tabs).selected(0).reorderable(true).tear_off(true).show(ui);
        let views = SplitViews::new("Views", layout, Bind::bound(&mut at))
            .count(count)
            .takes_tabs(move |_: &[usize], target| Some(target) != refused)
            .show(ui, |_, _| ());
        let mut seen = held.borrow_mut();
        seen.torn += strip.events.iter().filter(|event| matches!(event, DocumentTabsEvent::TornOff { .. })).count();
        seen.drops.extend(views.output.tab_drop);
        seen.views = views.output.edit.response.rect;
    });
    fixture.direction(direction).room(ROOM).settle();
    (fixture, seen)
}

/// Drags the tab "One" to the point `across` of the views' width at their middle height and lets it go there: the
/// drops the views reported, as documents and target, and how many tear-offs the strip reported.
fn drop_tab(fixture: &mut Fixture, seen: &RefCell<Seen>, across: f32) -> (Vec<(Vec<usize>, TabDropTarget)>, usize) {
    let tab = fixture.by_label("One").unwrap_or_else(|| panic!("the tab is shown"));
    let views = seen.borrow().views;
    let to = Pos2::new(views.left() + views.width() * across, views.center().y);
    {
        let mut seen = seen.borrow_mut();
        seen.drops.clear();
        seen.torn = 0;
    }
    fixture.drag_at(tab.center(), to - tab.center()).settle();
    let seen = seen.borrow();
    (seen.drops.iter().map(|drop| (drop.documents.clone(), drop.target)).collect(), seen.torn)
}

#[trial]
fn a_tab_dropped_on_the_views_splits_or_moves_to_the_other_pane() {
    // An unsplit view takes the tab on its reading-end half, and the strip does not tear it off there.
    let (mut fixture, seen) = tab_host(SplitLayout::Tile, 1, None, Direction::Ltr);
    let (drops, torn) = drop_tab(&mut fixture, &seen, 0.75);
    assert_eq!(drops, vec![(vec![0], TabDropTarget::SplitEnd)], "a drop on the right half splits the view");
    assert_eq!(torn, 0, "over the views the drop is theirs, not a tear-off");
    let (drops, _) = drop_tab(&mut fixture, &seen, 0.25);
    assert!(drops.is_empty(), "the reading-start half takes nothing: {drops:?}");

    // Under right-to-left the reading end is the left half.
    let (mut fixture, seen) = tab_host(SplitLayout::Tile, 1, None, Direction::Rtl);
    let (drops, torn) = drop_tab(&mut fixture, &seen, 0.25);
    assert_eq!(drops, vec![(vec![0], TabDropTarget::SplitEnd)], "under right-to-left the left half splits the view");
    assert_eq!(torn, 0, "over the views the drop is theirs, not a tear-off");
    let (drops, _) = drop_tab(&mut fixture, &seen, 0.75);
    assert!(drops.is_empty(), "under right-to-left the right half takes nothing: {drops:?}");

    // A split view reports the pane under the pointer, in reading order.
    let (mut fixture, seen) = tab_host(SplitLayout::TwoUpVertical, 2, None, Direction::Ltr);
    let (drops, torn) = drop_tab(&mut fixture, &seen, 0.75);
    assert_eq!(drops, vec![(vec![0], TabDropTarget::Pane(1))], "a drop on the right pane moves the tab there");
    assert_eq!(torn, 0, "over the views the drop is theirs, not a tear-off");
    let (drops, _) = drop_tab(&mut fixture, &seen, 0.25);
    assert_eq!(drops, vec![(vec![0], TabDropTarget::Pane(0))], "a drop on the left pane moves the tab there");

    // A pane the caller's rule refuses takes nothing; the others still do.
    let (mut fixture, seen) = tab_host(SplitLayout::TwoUpVertical, 2, Some(TabDropTarget::Pane(0)), Direction::Ltr);
    let (drops, _) = drop_tab(&mut fixture, &seen, 0.25);
    assert!(drops.is_empty(), "a refused pane takes nothing: {drops:?}");
    let (drops, _) = drop_tab(&mut fixture, &seen, 0.75);
    assert_eq!(drops, vec![(vec![0], TabDropTarget::Pane(1))], "the pane the rule takes still reports the drop");
}

/// Each pane's body shows at its pane as the views lay it out in the pass: mid-drag, the bodies sit where the value the
/// drag gives in that same pass puts the panes, pane 0 at the start edge under either direction.
#[trial]
fn each_pane_body_shows_at_its_pane_in_the_pass_a_divider_moves() {
    use craft_ui::testing::pointer;
    for rtl in [false, true] {
        let seen = Rc::new(RefCell::new((Vec::<(usize, Rect)>::new(), Rect::NOTHING, SplitAt::default(), None::<egui::Id>)));
        let held = seen.clone();
        let mut at = SplitAt::default();
        let mut fixture = Fixture::new(move |ui| {
            let mut bodies = Vec::new();
            let views = SplitViews::new("Views", SplitLayout::TwoUpVertical, Bind::bound(&mut at)).count(2).show_panes(ui, |ui, _, pane| {
                // A body has a measuring run before its real run: keep the last run's panes.
                if pane.index == 0 {
                    bodies.clear();
                }
                bodies.push((pane.index, ui.max_rect()));
            });
            *held.borrow_mut() = (bodies, views.output.edit.response.rect, at.clone(), Some(views.output.edit.response.id));
        });
        fixture.direction(if rtl { Direction::Rtl } else { Direction::Ltr }).room(ROOM).settle();
        let id = seen.borrow().3.unwrap_or_else(|| panic!("the split views were shown"));
        let from = fixture.part(id, DIVIDER.at(0)).unwrap_or_else(|| panic!("the divider is shown")).center();
        fixture.frame(vec![pointer::moved(from)]);
        fixture.frame(vec![pointer::press(from)]);
        for step in 1..=4 {
            fixture.frame(vec![pointer::moved(from + Vec2::new(15.0 * step as f32, 0.0))]);
        }
        let (bodies, full, at, _) = seen.borrow().clone();
        assert_ne!(at, SplitAt::default(), "the drag moved the divider (rtl {rtl})");
        let panes = at.placed(SplitLayout::TwoUpVertical, 2, full, rtl);
        assert_eq!(bodies.iter().map(|(index, _)| *index).collect::<Vec<_>>(), [0, 1], "one body per pane, in reading order");
        for (index, rect) in &bodies {
            let pane = panes[*index];
            assert!(near(rect.left(), pane.left()) && near(rect.right(), pane.right()), "body {index} is its pane this pass: {rect:?} {pane:?}");
        }
        assert_eq!(bodies[0].1.center().x > bodies[1].1.center().x, rtl, "pane 0's body sits at the start edge (rtl {rtl})");
        fixture.frame(vec![pointer::release(from + Vec2::new(60.0, 0.0))]);
    }
}

/// The views fill the room they are given whatever their bodies hold: a pane's body, and `show`'s plain body, are the
/// room's full height pass after pass, not the height of content shorter than it.
#[trial]
fn bodies_shorter_than_the_room_keep_the_full_height_pass_after_pass() {
    use craft_ui::display::Text;
    let seen = Rc::new(RefCell::new((Vec::<Rect>::new(), Rect::NOTHING)));
    let held = seen.clone();
    let mut at = SplitAt::default();
    let mut fixture = Fixture::new(move |ui| {
        let mut bodies = Vec::new();
        let views = SplitViews::new("Views", SplitLayout::TwoUpVertical, Bind::bound(&mut at)).count(2).show_panes(ui, |ui, _, pane| {
            // A body has a measuring run before its real run: keep the last run's panes.
            if pane.index == 0 {
                bodies.clear();
            }
            Text::new("Page").show(ui);
            bodies.push(ui.max_rect());
        });
        *held.borrow_mut() = (bodies, views.output.edit.response.rect);
    });
    fixture.room(ROOM).settle();
    for pass in 0..4 {
        fixture.frame(Vec::new());
        let (bodies, views) = seen.borrow().clone();
        assert!(near(views.height(), ROOM.y), "pass {pass}: the views fill the room's height: {views:?}");
        assert_eq!(bodies.len(), 2, "pass {pass}: one body per pane");
        for (index, body) in bodies.iter().enumerate() {
            assert!(
                near(body.top(), views.top()) && near(body.bottom(), views.bottom()),
                "pass {pass}: body {index} is the full height: {body:?} in {views:?}"
            );
        }
    }

    // A pane holding a view that fills (as a canvas does) gives it the whole pane.
    let seen = Rc::new(RefCell::new((Vec::<Rect>::new(), Vec::<Rect>::new(), Rect::NOTHING)));
    let held = seen.clone();
    let mut at = SplitAt::default();
    let mut inner_at = [SplitAt::default(), SplitAt::default()];
    let mut fixture = Fixture::new(move |ui| {
        let (mut panes, mut inner) = (Vec::new(), Vec::new());
        let views = SplitViews::new("Views", SplitLayout::TwoUpVertical, Bind::bound(&mut at)).count(2).show_panes(ui, |ui, _, pane| {
            if pane.index == 0 {
                panes.clear();
                inner.clear();
            }
            let label = if pane.index == 0 { "Inner 0" } else { "Inner 1" };
            let shown = SplitViews::new(label, SplitLayout::Tile, Bind::bound(&mut inner_at[pane.index])).count(1).show(ui, |ui, _| {
                Text::new("Page").show(ui);
            });
            panes.push(pane.rect);
            inner.push(shown.output.edit.response.rect);
        });
        *held.borrow_mut() = (panes, inner, views.output.edit.response.rect);
    });
    fixture.room(ROOM).settle();
    for pass in 0..4 {
        fixture.frame(Vec::new());
        let (panes, inner, views) = seen.borrow().clone();
        assert!(near(views.height(), ROOM.y), "pass {pass}: the views around filling panes fill the room's height: {views:?}");
        assert_eq!(inner.len(), 2, "pass {pass}: one inner view per pane");
        for (index, (shown, pane)) in inner.iter().zip(&panes).enumerate() {
            assert!(near(pane.height(), views.height()), "pass {pass}: pane {index} is the views' height: {pane:?} in {views:?}");
            assert!(
                near(shown.top(), pane.top()) && near(shown.bottom(), pane.bottom()),
                "pass {pass}: inner view {index} fills its pane: {shown:?} in {pane:?}"
            );
        }
    }

    let seen = Rc::new(RefCell::new((Rect::NOTHING, Rect::NOTHING)));
    let held = seen.clone();
    let mut at = SplitAt::default();
    let mut fixture = Fixture::new(move |ui| {
        let mut body = Rect::NOTHING;
        let views = SplitViews::new("Views", SplitLayout::Tile, Bind::bound(&mut at)).count(1).show(ui, |ui, _| {
            Text::new("Page").show(ui);
            body = ui.max_rect();
        });
        *held.borrow_mut() = (body, views.output.edit.response.rect);
    });
    fixture.room(ROOM).settle();
    for pass in 0..4 {
        fixture.frame(Vec::new());
        let (body, views) = *seen.borrow();
        assert!(near(views.height(), ROOM.y), "pass {pass}: the plain views fill the room's height: {views:?}");
        assert!(near(body.height(), views.height()), "pass {pass}: the plain body is the full height: {body:?} in {views:?}");
    }
}

/// The last move of a quick drag can come in the frame of its release: the line goes to where the button went up.
#[trial]
fn a_divider_takes_the_move_that_comes_with_the_release() {
    let mut fixture = Fixture::story(&Story::new("tiled", tiled));
    fixture.room(ROOM).settle();
    let (from, by) = (rect_of(&fixture, DIVIDER, 0).center(), Vec2::new(-40.0, 0.0));
    fixture.drag_hold_at(from, by / 2.0);
    let held = rect_of(&fixture, DIVIDER, 0).center().x;
    assert!((held - from.x + 20.0).abs() <= 1.0, "the drag is half way: {held} from {from:?}");
    fixture.frame(vec![pointer::moved(from + by), pointer::release(from + by), pointer::moved(from)]).settle();
    let landed = rect_of(&fixture, DIVIDER, 0).center().x;
    assert!((landed - from.x + 40.0).abs() <= 1.0, "the line is where the button went up: {landed} from {from:?}");
}

#[trial]
fn set_value_moves_the_addressed_view_divider() {
    let mut fixture = Fixture::story(&Story::new("tiled", tiled));
    fixture.room(ROOM).settle();
    let owner = fixture.root_id().expect("the split views were shown");
    let target = fixture.part(owner, DIVIDER.at(1)).expect("the second column divider is shown");
    let other = fixture.part(owner, DIVIDER.at(0)).expect("the first column divider is shown");
    let number = fixture.tree().numeric_of(target.node).expect("the divider has a range");
    let start = number.value.expect("the divider has a position");
    let requested = start.midpoint(*number.range.start());
    let position = |fixture: &Fixture, node| fixture.tree().numeric_of(node).and_then(|number| number.value).expect("the divider has a position");
    let stationary: Vec<_> = fixture
        .by_role(Role::SPLITTER)
        .into_iter()
        .filter(|divider| divider.node != target.node)
        .map(|divider| (divider.node, position(&fixture, divider.node)))
        .collect();
    fixture
        .frame(vec![access_request_on(AccessActionKind::SetValue(requested), &target), access_request_on(AccessActionKind::Focus, &other)])
        .settle();
    assert_eq!(fixture.focused_stop(), Some((owner, Some(DIVIDER.at(0)))), "focus goes to the first column divider");
    let moved = position(&fixture, target.node);
    assert!(moved < start && (moved - requested).abs() < f64::from(TOLERANCE));
    for (node, before) in stationary {
        assert!((position(&fixture, node) - before).abs() < f64::from(TOLERANCE), "divider {node:?} stays in place");
    }
}

#[trial]
fn grid_and_stacked_splits_lay_out_and_drag_their_dividers() {
    // Tile with five documents: three columns, two rows, filled column by column, the last column one cell.
    let even = SplitAt::lines(Vec::new(), Vec::new()).rects(SplitLayout::Tile, 5, FULL);
    assert_eq!(even.len(), 5, "five documents tile into five panes");
    in_column_order_without_overlap(&even, "Tile of 5");
    assert!(even.iter().all(|pane| near(pane.width(), 200.0) && near(pane.height(), 200.0)), "even cells: {even:?}");
    let moved = SplitAt::lines(vec![0.2, 0.7], vec![0.4]).rects(SplitLayout::Tile, 5, FULL);
    in_column_order_without_overlap(&moved, "Tile of 5, moved lines");
    assert!(near(moved[0].width(), 120.0) && near(moved[2].width(), 300.0) && near(moved[4].width(), 180.0), "{moved:?}");
    assert!(near(moved[1].width(), 120.0) && near(moved[1].height(), 240.0), "the second row follows the lines: {moved:?}");

    // A column list of the wrong length, out of order or outside 0–1 lays out even columns; the row list still applies.
    for columns in [vec![0.2], vec![0.7, 0.2], vec![0.2, 1.5], vec![0.2, f32::NAN]] {
        let panes = SplitAt::lines(columns.clone(), vec![0.4]).rects(SplitLayout::Tile, 5, FULL);
        assert!(widths(&panes).iter().all(|&width| near(width, 200.0)), "{columns:?} lays out even columns: {panes:?}");
        assert!(near(panes[0].height(), 160.0), "{columns:?} keeps the fitting row list: {panes:?}");
    }

    // Stacked documents: one row each, the full width.
    let stacked = SplitAt::lines(Vec::new(), vec![0.2, 0.5]).rects(SplitLayout::TileAllHorizontally, 3, FULL);
    in_reading_order_without_overlap(&stacked, "stacked");
    let heights: Vec<f32> = stacked.iter().map(|pane| pane.height()).collect();
    assert!(near(heights[0], 80.0) && near(heights[1], 120.0) && near(heights[2], 200.0), "{heights:?}");
    assert!(stacked.iter().all(|pane| near(pane.width(), FULL.width())), "{stacked:?}");

    // Two side by side: pane 0 at the start edge, mirrored under right-to-left.
    let two = SplitAt::lines(vec![0.3], Vec::new());
    let ltr = two.placed(SplitLayout::TwoUpVertical, 2, FULL, false);
    in_reading_order_without_overlap(&ltr, "two");
    assert!(near(ltr[0].left(), FULL.left()) && near(ltr[0].width(), 180.0), "{ltr:?}");
    let rtl = two.placed(SplitLayout::TwoUpVertical, 2, FULL, true);
    assert!(near(rtl[0].right(), FULL.right()) && near(rtl[0].width(), 180.0), "pane 0 sits at the right under RTL: {rtl:?}");
    assert!(near(rtl[1].left(), FULL.left()) && near(rtl[1].width(), 420.0), "{rtl:?}");

    // One document shows one pane over the whole area.
    assert_eq!(SplitAt::default().rects(SplitLayout::Tile, 1, FULL), vec![FULL]);

    // A dragged column line stops `least_pane` short of the area's edge and of the next line: the same gap both ways.
    let mut fixture = Fixture::story(&Story::new("tiled", tiled));
    fixture.room(ROOM).settle();
    drag_divider(&mut fixture, 0, Vec2::new(-1000.0, 0.0));
    let gap = rect_of(&fixture, PANE, 0).width();
    assert!(gap > 1.0, "the first pane keeps the least width: {gap}");
    drag_divider(&mut fixture, 0, Vec2::new(1000.0, 0.0));
    // Tile fills column by column: pane 2 heads the second column.
    let second = rect_of(&fixture, PANE, 2).width();
    assert!(near(second, gap), "the line stops as far short of its neighbour as of the edge: {second} against {gap}");
    let kept = fixture.data().present::<SplitAt>("split").cloned();
    assert_eq!(kept.map(|at| at.columns.len()), Some(2), "a drag writes the whole column list");

    // 3-up Stacked: the row line spans only the second column.
    let mut fixture = Fixture::story(&Story::new("three stacked", three_stacked));
    fixture.room(ROOM).settle();
    let (tall, top) = (rect_of(&fixture, PANE, 0), rect_of(&fixture, PANE, 1));
    let row = rect_of(&fixture, DIVIDER, 1);
    assert!(row.left() >= tall.right() - TOLERANCE, "the row line starts at the second column: {row:?} beside {tall:?}");
    assert!(near(row.right(), top.right()), "the row line reaches the area's end: {row:?} {top:?}");
    drag_divider(&mut fixture, 1, Vec2::new(0.0, 40.0));
    let (tall_after, top_after) = (rect_of(&fixture, PANE, 0), rect_of(&fixture, PANE, 1));
    assert!(top_after.height() > top.height() + 1.0, "dragging the row line down grows the top cell: {top:?} to {top_after:?}");
    assert!(near(tall_after.height(), tall.height()), "the tall pane keeps its height: {tall:?} to {tall_after:?}");
}

/// The document windows of `arrangement` with one document in each of `count` panes, numbered as the panes are.
fn arranged(arrangement: SplitLayout, count: usize) -> DocumentWindows<usize> {
    let mut windows = DocumentWindows::default();
    windows.docked = (0..count).map(|document| DocumentGroup::new(document as u64, vec![document])).collect();
    windows.arrangement = Some(arrangement);
    windows
}

fn close(at: &mut SplitAt, windows: &mut DocumentWindows<usize>, document: usize) {
    windows.docked.iter_mut().for_each(|group| group.documents.retain(|held| *held != document));
    at.close_empty_panes(windows);
}

/// Each document left with the rect of its pane.
fn shown(at: &SplitAt, windows: &DocumentWindows<usize>) -> Vec<(usize, Rect)> {
    let panes = at.window_panes(windows, FULL, false).unwrap_or_else(|| vec![FULL]);
    assert_eq!(panes.len(), windows.docked.len(), "a pane per group");
    windows.docked.iter().map(|group| group.documents[0]).zip(panes).collect()
}

fn pane_of(shown: &[(usize, Rect)], document: usize) -> Rect {
    shown.iter().find(|(held, _)| *held == document).unwrap_or_else(|| panic!("{document} is shown")).1
}

/// storytold/photocraft#28409: the panes left after a close fill the area, in every arrangement and whichever closes.
#[trial]
fn the_panes_left_after_a_close_fill_the_area() {
    let layouts = [
        (SplitLayout::ThreeUpVertical, 3),
        (SplitLayout::ThreeUpHorizontal, 3),
        (SplitLayout::ThreeUpStacked, 3),
        (SplitLayout::FourUp, 4),
        // Fewer documents than cells.
        (SplitLayout::FourUp, 3),
        (SplitLayout::SixUp, 6),
        (SplitLayout::Tile, 5),
        (SplitLayout::Tile, 6),
        (SplitLayout::TileAllVertically, 4),
        (SplitLayout::TileAllHorizontally, 4),
    ];
    for (layout, count) in layouts {
        for first in 0..count {
            let (mut at, mut windows) = (SplitAt::default(), arranged(layout, count));
            assert_eq!(shown(&at, &windows).len(), count, "{layout:?}: a pane per document before a close");
            // One pane after the other, from `first` on, until a single one is left.
            for step in 0..count - 1 {
                close(&mut at, &mut windows, (first + step) % count);
                let shown = shown(&at, &windows);
                let panes: Vec<Rect> = shown.iter().map(|(_, pane)| *pane).collect();
                in_column_order_without_overlap(&panes, "after a close");
                let covered: f32 = panes.iter().map(|pane| pane.area()).sum();
                assert!((covered - FULL.area()).abs() <= FULL.area() * 1e-3, "{layout:?} from {first}, step {step}: {shown:?}");
            }
        }
    }
}

/// A restored 6-up can hold more groups than it has cells: once a pane closes, the group without a cell has a pane too.
#[trial]
fn a_group_without_a_cell_gets_a_pane_when_one_closes() {
    let (mut at, mut windows) = (SplitAt::default(), arranged(SplitLayout::SixUp, 7));
    close(&mut at, &mut windows, 1);
    let shown = shown(&at, &windows);
    let panes: Vec<Rect> = shown.iter().map(|(_, pane)| *pane).collect();
    in_column_order_without_overlap(&panes, "after a close");
    assert!(near(pane_of(&shown, 0).left(), pane_of(&shown, 3).left()), "the first column stays together: {shown:?}");
    assert!(near(pane_of(&shown, 2).left(), pane_of(&shown, 5).left()), "the last column stays together: {shown:?}");
}

#[trial]
fn a_closed_pane_gives_its_room_to_its_column_and_an_empty_column_to_the_others() {
    // 4-up with moved dividers, the top left pane closed: the one below takes the column, the right one stays.
    let (mut at, mut windows) = (SplitAt::new(0.3, 0.4), arranged(SplitLayout::FourUp, 4));
    let before = shown(&at, &windows);
    close(&mut at, &mut windows, 0);
    let after = shown(&at, &windows);
    assert!(near(pane_of(&after, 2).height(), FULL.height()) && near(pane_of(&after, 2).width(), pane_of(&before, 2).width()), "{after:?}");
    for right in [1, 3] {
        let (was, is) = (pane_of(&before, right), pane_of(&after, right));
        assert!(near(was.left(), is.left()) && near(was.top(), is.top()) && near(was.bottom(), is.bottom()), "{right}: {was:?} to {is:?}");
    }
    // Three even columns: the two left are even again.
    let (mut at, mut windows) = (SplitAt::default(), arranged(SplitLayout::ThreeUpVertical, 3));
    close(&mut at, &mut windows, 1);
    let panes = shown(&at, &windows);
    assert!(near(panes[0].1.width(), panes[1].1.width()), "{panes:?}");
}

fn uneven_columns(ui: &mut egui::Ui, data: &mut StoryData) -> StoryOutput {
    let (at, at_at) = data.value_at("split", SplitAt::default());
    SplitViews::new("Views", SplitLayout::SixUp, at_at.bind(at)).count(5).columns(vec![2, 1, 2]).show(ui, |_, _| ()).output.into()
}

/// 6-up without its middle column's top pane: the row lines belong to their columns, so none crosses the pane that
/// fills the middle one, and a drag moves only the column it is in.
#[trial]
fn each_column_has_row_dividers_of_its_own() {
    let mut fixture = Fixture::story(&Story::new("uneven columns", uneven_columns));
    fixture.room(ROOM).settle();
    let middle = rect_of(&fixture, PANE, 2);
    let rows = [2, 3].map(|line| rect_of(&fixture, DIVIDER, line));
    assert!(rows.iter().all(|row| row.intersect(middle).width() <= TOLERANCE), "no row line crosses {middle:?}: {rows:?}");
    let (left, right) = (rect_of(&fixture, PANE, 0), rect_of(&fixture, PANE, 3));
    drag_divider(&mut fixture, 3, Vec2::new(0.0, 40.0));
    assert!(near(rect_of(&fixture, PANE, 0).height(), left.height()), "the first column keeps its rows");
    assert!(rect_of(&fixture, PANE, 3).height() > right.height() + 1.0, "the last column's row line moved");
}

/// A close that takes away the divider under a drag ends the drag's gesture, though the bound lines did not change.
#[trial]
fn a_drag_whose_divider_closes_away_is_cancelled() {
    let columns = Rc::new(Cell::new(3));
    let phases = Rc::new(RefCell::new(Vec::new()));
    let body = Rc::new(Cell::new(Rect::NOTHING));
    let (shown, seen, laid) = (columns.clone(), phases.clone(), body.clone());
    let mut at = SplitAt::default();
    let mut fixture = Fixture::new(move |ui| {
        let views = SplitViews::new("Views", SplitLayout::ThreeUpVertical, Bind::bound(&mut at))
            .count(shown.get())
            .columns(vec![1; shown.get()])
            .show(ui, |_, _| ());
        seen.borrow_mut().extend(views.output.edit.events.iter().filter_map(EditEvent::phase));
        laid.set(views.output.edit.response.rect);
    });
    fixture.room(ROOM).settle();
    // The second of the two column lines of three even columns.
    let body = body.get();
    let from = Pos2::new(body.left() + body.width() * 2.0 / 3.0, body.center().y);
    let to = from + Vec2::new(40.0, 0.0);
    fixture.frame(vec![pointer::moved(from)]).frame(vec![pointer::press(from)]).frame(vec![pointer::moved(to)]).idle(2);
    let ends = |phases: &[GesturePhase]| -> Vec<GesturePhase> {
        phases.iter().copied().filter(|phase| matches!(phase, GesturePhase::Commit | GesturePhase::Cancel)).collect()
    };
    assert!(phases.borrow().contains(&GesturePhase::Begin), "the drag runs: {:?}", phases.borrow());
    assert_eq!(ends(&phases.borrow()), [], "a held drag stays open");
    columns.set(2);
    fixture.idle(2).frame(vec![pointer::release(to)]).settle();
    assert_eq!(ends(&phases.borrow()), [GesturePhase::Cancel]);
}

fn overflowing_columns(ui: &mut egui::Ui, data: &mut StoryData) -> StoryOutput {
    let (at, at_at) = data.value_at("split", SplitAt::default());
    SplitViews::new("Views", SplitLayout::FourUp, at_at.bind(at)).count(4).columns(vec![usize::MAX, 5]).show(ui, |_, _| ()).output.into()
}

/// Column counts whose total overflows are not column counts: the named arrangement keeps its own cells.
#[trial]
fn column_counts_that_overflow_leave_the_arrangement_its_own_cells() {
    let mut fixture = Fixture::story(&Story::new("overflowing columns", overflowing_columns));
    fixture.room(ROOM).settle();
    let panes: Vec<Rect> = (0..4).map(|pane| rect_of(&fixture, PANE, pane)).collect();
    assert!(near(panes[0].width(), panes[1].width()) && near(panes[0].height(), panes[2].height()), "4-up's own cells: {panes:?}");
    let id = fixture.root_id().expect("the split views were shown");
    assert!(fixture.part(id, PANE.at(4)).is_none(), "no pane beyond the four");
}
