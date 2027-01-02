//! The warp grid, its options-bar group and the mesh model.

use craft_behavior::kurbo::{Point, Rect as DocRect, Vec2 as DocVec};
use craft_behavior::{CancelReason, CanvasView, EditEvent};
use craft_host::{AppInfo, Host};
use craft_imaging::ui::warp::{
    CylinderValues, CylinderWarp, GUIDE_LINES_MAX, WarpEdit, WarpFieldValues, WarpFields, WarpFieldsEdit, WarpGrid, WarpGridChoice, WarpGuides,
    WarpGuidesShow, WarpMesh, WarpSplit, WarpStyleEntry,
};
use craft_ui::canvas::{Canvas, CanvasTool, NUDGE, ToolAction, ToolContext, ToolKey, ToolPath, ToolPointer, canvas_space};
use craft_ui::contract::{Bind, Entry, Role, Show as _, ShowContainer as _};
use craft_ui::menu::Menu;
use craft_ui::testing::{Fixture, Target, ToolFixture, pointer, trial};
use egui::{Id, Key, Modifiers, Pos2, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// A move of the pointer, in points.
fn shift(dx: f32, dy: f32) -> Vec2 {
    Vec2::new(dx, dy)
}

/// A move in document units.
fn doc_shift(dx: f64, dy: f64) -> DocVec {
    DocVec::new(dx, dy)
}

const RECT: DocRect = DocRect::new(100.0, 80.0, 280.0, 200.0);

/// What one pass reported about the edit.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Seen {
    Begin,
    Update,
    Commit,
    Cancel,
    Set,
}

struct Harness {
    fixture: Fixture,
    mesh: Rc<RefCell<WarpMesh>>,
    view: Rc<Cell<Option<CanvasView>>>,
    seen: Rc<RefCell<Vec<Seen>>>,
    edit: Rc<Cell<Option<WarpEdit>>>,
    /// The edits of the last pass that had one.
    edits: Rc<RefCell<Vec<WarpEdit>>>,
    picked: Rc<Cell<Option<usize>>>,
    by_keyboard: Rc<Cell<bool>>,
}

fn harness(mesh: WarpMesh) -> Harness {
    harness_in(mesh, 0.0, false, None)
}

fn harness_in(mesh: WarpMesh, rotation: f64, flip: bool, guides: Option<WarpGuides>) -> Harness {
    harness_of(mesh, rotation, flip, guides, false)
}

/// [`harness_in`], its points the keyboard's alone with `by_keyboard`.
fn harness_of(mesh: WarpMesh, rotation: f64, flip: bool, guides: Option<WarpGuides>, by_keyboard: bool) -> Harness {
    harness_with_rule(mesh, rotation, flip, guides, by_keyboard, None)
}

type GridRule = fn(&WarpMesh, &WarpEdit) -> WarpMesh;

fn harness_with_rule(mesh: WarpMesh, rotation: f64, flip: bool, guides: Option<WarpGuides>, by_keyboard: bool, rule: Option<GridRule>) -> Harness {
    let id = Rc::new(Cell::new(Id::NULL));
    let mesh = Rc::new(RefCell::new(mesh));
    let view = Rc::new(Cell::new(None));
    let seen = Rc::new(RefCell::new(Vec::new()));
    let edit = Rc::new(Cell::new(None));
    let edits = Rc::new(RefCell::new(Vec::new()));
    let picked = Rc::new(Cell::new(None));
    let by_keyboard = Rc::new(Cell::new(by_keyboard));
    let reported = (Rc::clone(&edit), Rc::clone(&edits), Rc::clone(&picked));
    let shown = (Rc::clone(&id), Rc::clone(&mesh), Rc::clone(&view), Rc::clone(&seen), Rc::clone(&by_keyboard));
    let mut fixture = Fixture::new(move |ui| {
        let (id, mesh, view, seen, by_keyboard) = &shown;
        let (edit, edits, picked) = &reported;
        let room = ui.available_rect_before_wrap();
        let centre = Point::new(f64::from(room.width()) / 2.0, f64::from(room.height()) / 2.0);
        let shown_view = CanvasView::new(room, centre, 1.0).rotation(rotation).flip_x(flip);
        view.set(Some(shown_view));
        let canvas = Canvas::new("Document").view(shown_view).show(ui, |ui, body| {
            let mut held = mesh.borrow_mut();
            let mut grid = WarpGrid::new("Warp", Bind::bound(&mut *held), RECT);
            if by_keyboard.get() {
                grid = grid.points_by_keyboard();
            }
            if let Some(guides) = guides {
                grid = grid.guides(guides);
            }
            if let Some(rule) = rule {
                grid = grid.rule(rule);
            }
            grid.show_at(ui, body.rect)
        });
        if let Some(output) = canvas.inner {
            id.set(output.mesh.response.id);
            if output.edit.is_some() {
                edit.set(output.edit);
                edits.replace(output.edits);
            }
            picked.set(output.picked);
            let phases = output.mesh.events.iter().map(|event| match event {
                EditEvent::Begin { .. } => Seen::Begin,
                EditEvent::Update { .. } => Seen::Update,
                EditEvent::Commit { .. } => Seen::Commit,
                EditEvent::Cancel { .. } => Seen::Cancel,
                _ => Seen::Set,
            });
            seen.borrow_mut().extend(phases);
        }
    });
    fixture.settle();
    Harness { fixture, mesh, view, seen, edit, edits, picked, by_keyboard }
}

/// Presses at `from`, moves to `to` in four steps and releases.
fn drag_frames(fixture: &mut Fixture, from: Pos2, to: Pos2) {
    fixture.frame(vec![pointer::moved(from)]);
    fixture.frame(vec![pointer::press(from)]);
    for step in 1..=4 {
        fixture.frame(vec![pointer::moved(from + (to - from) * (step as f32 / 4.0))]);
    }
    fixture.frame(vec![pointer::release(to)]);
    fixture.frame(Vec::new());
}

impl Harness {
    fn screen(&self, p: Point) -> Pos2 {
        self.view.get().expect("drawn").to_screen(p)
    }

    /// The pointer at fractions `(u, v)` across `RECT`.
    fn at_fraction(&self, u: f64, v: f64) -> Pos2 {
        self.screen(Point::new(RECT.x0 + u * RECT.width(), RECT.y0 + v * RECT.height()))
    }

    fn drag(&mut self, from: Pos2, to: Pos2) {
        drag_frames(&mut self.fixture, from, to);
    }

    fn click(&mut self, at: Pos2, modifiers: Modifiers) {
        self.fixture.hold(modifiers);
        self.fixture.click_at(at);
        self.fixture.hold(Modifiers::NONE);
    }

    fn mesh(&self) -> WarpMesh {
        self.mesh.borrow().clone()
    }

    fn size(&self) -> (usize, usize) {
        let mesh = self.mesh.borrow();
        (mesh.columns(), mesh.rows())
    }

    fn count(&self, phase: Seen) -> usize {
        self.seen.borrow().iter().filter(|seen| **seen == phase).count()
    }
}

#[trial]
fn selected_warp_anchors_move_together_by_drag_and_arrow() {
    let before = WarpMesh::identity(RECT, 3, 3);
    let mut h = harness(before.clone());
    let selected = [33, 36, 63, 66];
    for (i, index) in selected.into_iter().enumerate() {
        h.click(h.screen(before.points[index]), if i == 0 { Modifiers::NONE } else { Modifiers::SHIFT });
    }
    let start = h.screen(before.points[selected[0]]);
    h.drag(start, start + shift(20.0, 10.0));
    let dragged = h.mesh();
    for index in selected {
        assert_eq!(dragged.points[index] - before.points[index], doc_shift(20.0, 10.0));
    }
    assert_eq!(dragged.points[0], before.points[0]);
    h.fixture.key(egui::Key::ArrowRight, Modifiers::NONE);
    let nudged = h.mesh();
    let delta = nudged.points[selected[0]] - dragged.points[selected[0]];
    assert!(delta.x > 0.0 && delta.y == 0.0);
    for index in selected {
        assert_eq!(nudged.points[index] - dragged.points[index], delta);
    }
    assert_eq!(nudged.points[0], before.points[0]);
    // Three presses in one frame move them three times as far.
    let (press, release) = (craft_ui::testing::input::key_press, craft_ui::testing::focus::key_release);
    h.fixture.frame((0..3).flat_map(|_| [press(Key::ArrowRight, Modifiers::NONE), release(Key::ArrowRight, Modifiers::NONE)]).collect()).settle();
    let last = h.mesh();
    for index in selected {
        assert!((last.points[index] - nudged.points[index] - delta * 3.0).hypot() < 1e-6, "every press moves the group");
    }
}

#[trial]
fn warp_grid_applies_the_edge_rule_to_each_arrow_in_a_frame() {
    let before = WarpMesh::identity(RECT, 1, 1);
    let mut h = harness_with_rule(
        before.clone(),
        0.0,
        false,
        None,
        false,
        Some(|mesh, edit| {
            let next = mesh.edited(edit);
            if next.points[0].x > RECT.x0 { mesh.clone() } else { next }
        }),
    );
    h.click(h.screen(before.points[0]), Modifiers::NONE);
    assert_eq!(h.picked.get(), Some(0));
    let sets = h.count(Seen::Set);
    let (press, release) = (craft_ui::testing::input::key_press, craft_ui::testing::focus::key_release);
    let taps = |keys: [Key; 2]| keys.into_iter().flat_map(|key| [press(key, Modifiers::NONE), release(key, Modifiers::NONE)]).collect();
    h.fixture.frame(taps([Key::ArrowRight, Key::ArrowLeft])).settle();
    let left = h.mesh();
    assert_eq!(left.points[0], before.points[0] - doc_shift(NUDGE, 0.0));
    assert_eq!(h.count(Seen::Set), sets + 1);

    h.edit.set(None);
    h.fixture.frame(taps([Key::ArrowRight, Key::ArrowLeft])).settle();
    assert_eq!(h.mesh(), left);
    assert_eq!(h.count(Seen::Set), sets + 1);
    assert_eq!(h.edit.get(), None);
}

/// The rule stops the point half a step right of where it starts, so the sum of the arrows gives another mesh than the
/// arrows one after the other.
#[trial]
fn the_edits_of_a_frame_give_its_mesh_under_a_rule_that_limits_one_arrow() {
    fn stops_at_edge(mesh: &WarpMesh, edit: &WarpEdit) -> WarpMesh {
        let mut next = mesh.edited(edit);
        next.points[0].x = next.points[0].x.min(RECT.x0 + NUDGE / 2.0);
        next
    }
    let before = WarpMesh::identity(RECT, 1, 1);
    let mut h = harness_with_rule(before.clone(), 0.0, false, None, false, Some(stops_at_edge));
    h.click(h.screen(before.points[0]), Modifiers::NONE);
    let sets = h.count(Seen::Set);
    let keys = [Key::ArrowRight, Key::ArrowRight, Key::ArrowLeft];
    let (press, release) = (craft_ui::testing::input::key_press, craft_ui::testing::focus::key_release);
    h.fixture.frame(keys.into_iter().flat_map(|key| [press(key, Modifiers::NONE), release(key, Modifiers::NONE)]).collect()).settle();

    assert_eq!(h.count(Seen::Set), sets + 1);
    assert_eq!(h.mesh().points[0], before.points[0] - doc_shift(NUDGE / 2.0, 0.0));
    let steps: Vec<DocVec> = h
        .edits
        .borrow()
        .iter()
        .map(|edit| match edit {
            WarpEdit::Point { index: 0, by, .. } => *by,
            other => panic!("an arrow moves the picked point, not {other:?}"),
        })
        .collect();
    assert_eq!(steps, [doc_shift(NUDGE, 0.0), doc_shift(-NUDGE, 0.0)], "the second press changed nothing");
    let replayed = h.edits.borrow().iter().fold(before, |mesh, edit| stops_at_edge(&mesh, edit));
    assert_eq!(replayed, h.mesh());
}

#[trial]
fn shift_drag_keeps_the_group_when_enter_is_pressed() {
    let before = WarpMesh::identity(RECT, 3, 3);
    let mut h = harness(before.clone());
    let start = h.screen(before.points[33]);
    h.click(start, Modifiers::SHIFT);
    h.click(h.screen(before.points[36]), Modifiers::SHIFT);
    h.fixture.hold(Modifiers::SHIFT);
    h.fixture.frame(vec![pointer::moved(start)]);
    h.fixture.frame(vec![pointer::press(start)]);
    h.fixture.frame(vec![pointer::moved(start + shift(10.0, 5.0))]);
    h.fixture.hold(Modifiers::NONE);
    h.fixture.key(egui::Key::Enter, Modifiers::NONE);
    let end = start + shift(20.0, 10.0);
    h.fixture.frame(vec![pointer::moved(end)]);
    h.fixture.frame(vec![pointer::release(end)]);
    for index in [33, 36] {
        assert_eq!(h.mesh().points[index] - before.points[index], doc_shift(20.0, 10.0));
    }
}

#[trial]
fn enter_can_select_anchors_for_a_keyboard_group_move() {
    let before = WarpMesh::identity(RECT, 3, 3);
    let mut h = harness(before.clone());
    // The click picks anchor 0 and gives the grid focus. Enter is the canvas tool's then, so the anchor stays selected.
    h.click(h.screen(before.points[0]), Modifiers::NONE);
    h.fixture.key(egui::Key::Enter, Modifiers::NONE);
    for _ in 0..3 {
        h.fixture.key(egui::Key::PageDown, Modifiers::NONE);
    }
    assert_eq!(h.picked.get(), Some(3));
    h.fixture.key(egui::Key::Enter, Modifiers::NONE);
    h.fixture.key(egui::Key::ArrowRight, Modifiers::NONE);
    let moved = h.mesh();
    let delta = moved.points[0] - before.points[0];
    assert!(delta.x > 0.0 && delta.y == 0.0);
    assert_eq!(moved.points[3] - before.points[3], delta);
    assert_eq!(moved.points[6], before.points[6]);
}

#[trial]
fn arrows_move_the_focused_point_outside_the_selection() {
    let before = WarpMesh::identity(RECT, 3, 3);
    let mut h = harness(before.clone());
    h.click(h.screen(before.points[0]), Modifiers::NONE);
    h.fixture.key(egui::Key::PageDown, Modifiers::NONE);
    let handle = h.picked.get().expect("focused handle");
    assert_ne!(handle, 0);
    assert_eq!(before.anchor_of(handle), Some(0));
    h.fixture.key(egui::Key::ArrowRight, Modifiers::NONE);
    assert!(h.mesh().points[handle].x > before.points[handle].x);
    assert_eq!(h.mesh().points[0], before.points[0]);

    for _ in 0..2 {
        h.fixture.key(egui::Key::PageDown, Modifiers::NONE);
    }
    assert_eq!(h.picked.get(), Some(3));
    h.fixture.key(egui::Key::ArrowRight, Modifiers::NONE);
    assert!(h.mesh().points[3].x > before.points[3].x);
    assert_eq!(h.mesh().points[0], before.points[0]);
}

#[trial]
fn warp_marquee_selects_only_enclosed_anchors_without_editing_the_mesh() {
    let before = WarpMesh::identity(RECT, 3, 3);
    let mut h = harness(before.clone());
    let from = h.at_fraction(1.0 / 6.0, 1.0 / 6.0);
    let to = h.at_fraction(5.0 / 6.0, 5.0 / 6.0);
    h.fixture.hold(Modifiers::SHIFT);
    h.drag(to, from);
    h.fixture.hold(Modifiers::NONE);
    assert_eq!(h.mesh().points, before.points);
    assert_eq!(h.count(Seen::Begin), 0);

    h.fixture.key(egui::Key::ArrowRight, Modifiers::NONE);
    let nudged = h.mesh();
    let delta = nudged.points[33] - before.points[33];
    assert!(delta.x > 0.0 && delta.y == 0.0);
    let anchors = (0..before.points.len()).filter(|&index| before.anchor_of(index) == Some(index));
    for index in anchors {
        let expected = if [33, 36, 63, 66].contains(&index) { delta } else { doc_shift(0.0, 0.0) };
        assert_eq!(nudged.points[index] - before.points[index], expected, "anchor {index}");
    }

    let start = h.screen(nudged.points[33]);
    h.drag(start, start + shift(20.0, 10.0));
    let dragged = h.mesh();
    for index in [33, 36, 63, 66] {
        assert_eq!(dragged.points[index] - nudged.points[index], doc_shift(20.0, 10.0));
    }
}

#[trial]
fn the_nearest_point_within_reach_takes_the_press_in_a_turned_flipped_view() {
    let reach = craft_ui::testing::style::tokens(craft_theme::Mode::Light, craft_theme::Contrast::Standard).size.hit.target;
    for (offset, taken) in [(reach - 0.5, true), (reach + 0.5, false)] {
        let mut h = harness_in(WarpMesh::identity(RECT, 1, 1), 30.0, true, None);
        // Out of the mesh along the bottom right anchor's diagonal, as the view draws it.
        let anchor = h.screen(Point::new(RECT.x1, RECT.y1));
        let out = (anchor - h.screen(RECT.center())).normalized();
        let at = anchor + out * offset;
        let pull = 20.0_f32;
        h.drag(at, at + out * pull);
        match h.edit.get() {
            Some(WarpEdit::Point { index, by, .. }) => {
                assert!(taken, "{offset} pt");
                assert_eq!(index, 15);
                assert!((by.hypot() - f64::from(pull)).abs() < 1e-3, "{by:?}");
            }
            other => assert!(!taken && other.is_none(), "{offset} pt: {other:?}"),
        }
    }

    // On a small mesh a handle 3 pt away beats its anchor 5 pt away.
    let mut h = harness(WarpMesh::identity(DocRect::new(190.0, 140.0, 214.0, 158.0), 1, 1));
    let at = h.screen(Point::new(195.0, 140.0));
    h.drag(at, at + shift(0.0, -10.0));
    assert!(matches!(h.edit.get(), Some(WarpEdit::Point { index: 1, .. })), "{:?}", h.edit.get());
    assert_eq!(h.picked.get(), Some(1));
}

#[trial]
fn a_press_on_the_surface_pulls_it_at_its_parameters() {
    let mut h = harness(WarpMesh::identity(RECT, 1, 1));
    let from = h.screen(RECT.center());
    h.drag(from, from + shift(20.0, 10.0));
    assert_eq!(h.seen.borrow().first(), Some(&Seen::Begin));
    assert_eq!(h.count(Seen::Commit), 1, "one drag commits once");
    let Some(WarpEdit::Surface { s, t, by, .. }) = h.edit.get() else { panic!("{:?}", h.edit.get()) };
    assert!((s - 0.5).abs() < 1e-3 && (t - 0.5).abs() < 1e-3, "({s}, {t})");
    assert!((by - doc_shift(20.0, 10.0)).hypot() < 1e-3, "{by:?}");
    assert!(h.mesh().eval(0.5, 0.5).distance(RECT.center() + by) < 1e-6, "the pull follows the pointer");

    // Off the mesh and off the points, with no modifier and no armed split, the press does nothing.
    h.edit.set(None);
    let off = h.screen(Point::new(40.0, 40.0));
    h.drag(off, off + shift(10.0, 0.0));
    assert_eq!(h.edit.get(), None);
}

/// How many anchors and handles of the mesh have a square or a round point drawn on them.
fn points_drawn(h: &mut Harness) -> usize {
    let mesh = h.mesh();
    let points: Vec<Pos2> = (0..mesh.points.len())
        .filter(|&index| mesh.anchor_of(index) == Some(index))
        .flat_map(|anchor| std::iter::once(anchor).chain(mesh.handles(anchor).into_iter().map(|(index, _)| index)))
        .map(|index| h.screen(mesh.points[index]))
        .collect();
    let shapes = h.fixture.frame_shapes();
    let drawn = |at: Pos2| {
        shapes.iter().any(|shape| match shape {
            egui::Shape::Rect(square) => square.rect.width() < 20.0 && square.rect.center().distance(at) < 1.0,
            egui::Shape::Circle(circle) => circle.center.distance(at) < 1.0,
            _ => false,
        })
    };
    points.into_iter().filter(|&at| drawn(at)).count()
}

/// A preset style's grid drew its four corners beside the bend handle, and the pointer took them (storytold/photocraft#29157).
#[trial]
fn points_by_keyboard_neither_show_nor_drag_under_the_pointer() {
    // Outside the mesh and on it, both within the corner's reach.
    for (by_keyboard, off) in [(false, -3.0), (false, 3.0), (true, -3.0), (true, 3.0)] {
        let before = WarpMesh::identity(RECT, 1, 1);
        let mut h = harness_of(before.clone(), 0.0, false, None, by_keyboard);
        assert_eq!(points_drawn(&mut h) == 0, by_keyboard, "at rest");
        let at = h.screen(before.points[0]) + shift(off, off);
        h.fixture.frame(vec![pointer::moved(at)]);
        h.fixture.frame(Vec::new());
        assert_eq!(points_drawn(&mut h) == 0, by_keyboard, "under a hovering pointer");
        h.drag(at, at - shift(20.0, 20.0));
        assert_eq!(h.mesh() == before, by_keyboard, "a drag from the corner");
        let held = h.mesh();
        h.fixture.hold(Modifiers::SHIFT);
        h.drag(h.at_fraction(0.5, 0.5), h.at_fraction(0.6, 0.6));
        h.fixture.hold(Modifiers::NONE);
        assert!(h.mesh() == held, "a Shift-drag in the middle pulls nothing");
        h.drag(h.at_fraction(0.5, 0.5), h.at_fraction(0.6, 0.6));
        assert!(h.mesh() != before, "a drag in the middle pulls the surface");
    }
}

/// The host turned the points over to the keyboard while the pointer held a corner.
#[trial]
fn points_by_keyboard_ends_a_point_drag_the_pointer_already_owns() {
    let before = WarpMesh::identity(RECT, 1, 1);
    let mut h = harness_of(before.clone(), 0.0, false, None, false);
    let from = h.screen(before.points[0]);
    h.fixture.frame(vec![pointer::moved(from)]);
    h.fixture.frame(vec![pointer::press(from)]);
    h.fixture.frame(vec![pointer::moved(from + shift(10.0, 10.0))]);
    h.fixture.frame(vec![pointer::moved(from + shift(20.0, 20.0))]);
    h.by_keyboard.set(true);
    h.fixture.frame(vec![pointer::moved(from + shift(40.0, 40.0))]);
    h.fixture.frame(vec![pointer::release(from + shift(40.0, 40.0))]);
    h.fixture.frame(Vec::new());
    assert!(h.mesh() == before, "the corner does not follow the pointer once the keyboard has it");
    assert_eq!(h.count(Seen::Commit), 0, "and the drag is not committed");
}

/// A Shift press on the surface does nothing under `points_by_keyboard`, the keyboard's selection included.
#[trial]
fn points_by_keyboard_keeps_the_selection_on_a_shift_press() {
    let before = WarpMesh::identity(RECT, 1, 1);
    let mut h = harness_of(before.clone(), 0.0, false, None, false);
    let anchors: Vec<usize> = before.anchors().collect();
    h.click(h.screen(before.points[anchors[0]]), Modifiers::NONE);
    h.click(h.screen(before.points[anchors[3]]), Modifiers::SHIFT);
    h.by_keyboard.set(true);
    h.click(h.at_fraction(0.5, 0.5), Modifiers::SHIFT);
    h.fixture.key(Key::ArrowRight, Modifiers::NONE);
    let nudged = h.mesh();
    let moved: Vec<bool> = anchors.iter().map(|&anchor| nudged.points[anchor] != before.points[anchor]).collect();
    assert!(moved[0] && moved[3] && !moved[1] && !moved[2], "both selected corners move: {moved:?}");
}

#[trial]
fn points_by_keyboard_show_the_point_the_keyboard_is_on() {
    let before = WarpMesh::identity(RECT, 1, 1);
    let mut h = harness_of(before.clone(), 0.0, false, None, true);
    // The canvas is the first Tab stop, the grid in it the second.
    h.fixture.key(Key::Tab, Modifiers::NONE);
    h.fixture.key(Key::Tab, Modifiers::NONE);
    h.fixture.frame(Vec::new());
    assert_eq!(h.picked.get(), Some(0), "Tab from the canvas reaches the first corner");
    assert_eq!(points_drawn(&mut h), 3, "the corner and its two handles");
    h.fixture.key(Key::ArrowRight, Modifiers::NONE);
    assert!(h.mesh().points[0].x > before.points[0].x, "and the arrows move it");
}

#[trial]
fn alt_or_ctrl_with_no_tool_is_a_quick_split_chosen_by_the_pointer() {
    // In the open a cross.
    let mut h = harness(WarpMesh::identity(RECT, 2, 2));
    let open = h.at_fraction(0.25, 0.25);
    h.click(open, Modifiers::ALT);
    assert!(matches!(h.edit.get(), Some(WarpEdit::Split { split: WarpSplit::Cross, .. })), "{:?}", h.edit.get());
    assert_eq!(h.size(), (3, 3));

    // Close to an existing line of a direction, the perpendicular line.
    for (modifiers, u, v, want) in [(Modifiers::COMMAND, 0.51, 0.25, WarpSplit::Horizontal), (Modifiers::ALT, 0.25, 0.49, WarpSplit::Vertical)] {
        let mut h = harness(WarpMesh::identity(RECT, 2, 2));
        let at = h.at_fraction(u, v);
        h.click(at, modifiers);
        assert!(matches!(h.edit.get(), Some(WarpEdit::Split { split, .. }) if split == want), "{:?}", h.edit.get());
    }

    // Off the mesh, Alt or Cmd splits at the nearest point of the mesh.
    for modifiers in [Modifiers::ALT, Modifiers::COMMAND] {
        let mut h = harness(WarpMesh::identity(RECT, 2, 2));
        let above = h.screen(Point::new(RECT.x0 + 0.25 * RECT.width(), RECT.y0 - 30.0));
        h.click(above, modifiers);
        assert!(matches!(h.edit.get(), Some(WarpEdit::Split { .. })), "{modifiers:?}: {:?}", h.edit.get());
        assert_eq!(h.size().0, 3, "{modifiers:?}: the line is cut at the nearest point's column");
    }

    // A one-patch mesh's thirds lines count as existing lines.
    let mut h = harness(WarpMesh::identity(RECT, 1, 1));
    let at = h.at_fraction(1.0 / 3.0 + 0.01, 0.5);
    h.click(at, Modifiers::ALT);
    assert!(matches!(h.edit.get(), Some(WarpEdit::Split { split: WarpSplit::Horizontal, .. })), "{:?}", h.edit.get());

    // Without the key the press pulls the surface as ever.
    let mut h = harness(WarpMesh::identity(RECT, 1, 1));
    let from = h.at_fraction(0.5, 0.5);
    h.drag(from, from + shift(10.0, 0.0));
    assert!(matches!(h.edit.get(), Some(WarpEdit::Surface { .. })), "{:?}", h.edit.get());
}

fn warped(mesh: &mut WarpMesh) {
    for (k, p) in mesh.points.iter_mut().enumerate() {
        *p += doc_shift((k % 5) as f64 * 3.0, (k % 7) as f64 * 2.0);
    }
}

fn uneven() -> WarpMesh {
    WarpMesh::identity_with_knots(RECT, vec![0.0, 0.1, 0.2, 1.0], vec![0.0, 0.7, 1.0]).unwrap()
}

#[trial]
fn an_uneven_split_keeps_the_surface_where_it_was() {
    let mut mesh = uneven();
    warped(&mut mesh);
    let cut = mesh.split(WarpSplit::Cross, 2, 1, 0.3, 0.6);
    for (s, t) in [(0.05, 0.2), (0.15, 0.8), (0.4, 0.75), (0.9, 0.95), (0.5, 0.9)] {
        assert!(mesh.eval(s, t).distance(cut.eval(s, t)) < 1e-9, "({s}, {t})");
    }
}

#[trial]
fn a_knot_change_discards_a_pending_shift_click() {
    let mut h = harness(WarpMesh::identity(RECT, 3, 3));
    let at = h.screen(h.mesh().points[0]);
    h.fixture.hold(Modifiers::SHIFT);
    h.fixture.frame(vec![pointer::moved(at)]);
    h.fixture.frame(vec![pointer::press(at)]);
    h.mesh.borrow_mut().us[1] = 0.25;
    h.fixture.frame(Vec::new());
    h.fixture.frame(vec![pointer::release(at)]);
    h.fixture.hold(Modifiers::NONE);

    for _ in 0..3 {
        h.fixture.key(egui::Key::PageDown, Modifiers::NONE);
    }
    assert_eq!(h.picked.get(), Some(3));
    let before = h.mesh();
    h.fixture.key(egui::Key::ArrowRight, Modifiers::NONE);
    let after = h.mesh();
    assert_eq!(after.points[0], before.points[0]);
    assert!(after.points[3].x > before.points[3].x);
}

#[trial]
fn a_mesh_replaced_during_a_grid_press_cancels_the_press() {
    let mut h = harness(WarpMesh::identity(RECT, 1, 1));
    let from = h.screen(Point::new(RECT.x1, RECT.y1));
    h.fixture.frame(vec![pointer::moved(from)]);
    h.fixture.frame(vec![pointer::press(from)]);
    h.fixture.frame(vec![pointer::moved(from + shift(10.0, 6.0))]);
    h.fixture.frame(vec![pointer::moved(from + shift(14.0, 8.0))]);
    assert_eq!(h.seen.borrow().first(), Some(&Seen::Begin), "the anchor's drag began");
    assert_eq!(h.size(), (1, 1));

    // The host splits the mesh while the press runs; the press holds the old mesh's knots.
    let split = h.mesh().split(WarpSplit::Cross, 0, 0, 0.5, 0.5);
    *h.mesh.borrow_mut() = split.clone();
    for step in [shift(30.0, 20.0), shift(40.0, 30.0)] {
        h.fixture.frame(vec![pointer::moved(from + step)]);
    }
    h.fixture.frame(vec![pointer::release(from + shift(40.0, 30.0))]);
    h.fixture.frame(Vec::new());
    assert_eq!(h.count(Seen::Cancel), 1, "{:?}", h.seen.borrow());
    assert_eq!(h.count(Seen::Commit), 0, "the press does not commit over the split");
    assert_eq!(h.size(), (2, 2), "the moves after the split do not bring the old mesh back");
    assert_eq!(h.mesh().points, split.points, "and do not move its points");
}

/// The cylinder editor over `RECT`'s cylinder, with the edit phases it reported.
struct CylinderHarness {
    fixture: Fixture,
    values: Rc<RefCell<CylinderValues>>,
    view: Rc<Cell<Option<CanvasView>>>,
    seen: Rc<RefCell<Vec<Seen>>>,
}

fn cylinder_harness() -> CylinderHarness {
    let values = Rc::new(RefCell::new(CylinderValues::for_box([RECT.x0, RECT.y0, RECT.x1, RECT.y1])));
    let view = Rc::new(Cell::new(None));
    let seen = Rc::new(RefCell::new(Vec::new()));
    let shown = (Rc::clone(&values), Rc::clone(&view), Rc::clone(&seen));
    let mut fixture = Fixture::new(move |ui| {
        let (values, view, seen) = &shown;
        let room = ui.available_rect_before_wrap();
        let centre = Point::new(f64::from(room.width()) / 2.0, f64::from(room.height()) / 2.0);
        let shown_view = CanvasView::new(room, centre, 1.0);
        view.set(Some(shown_view));
        let mesh = WarpMesh::identity(RECT, 1, 1);
        let canvas = Canvas::new("Document").view(shown_view).show(ui, |ui, body| {
            let mut held = values.borrow_mut();
            CylinderWarp::new("Cylinder", Bind::bound(&mut *held), &mesh).show_at(ui, body.rect)
        });
        if let Some(output) = canvas.inner {
            let phases = output.values.events.iter().map(|event| match event {
                EditEvent::Begin { .. } => Seen::Begin,
                EditEvent::Update { .. } => Seen::Update,
                EditEvent::Commit { .. } => Seen::Commit,
                EditEvent::Cancel { .. } => Seen::Cancel,
                _ => Seen::Set,
            });
            seen.borrow_mut().extend(phases);
        }
    });
    fixture.settle();
    CylinderHarness { fixture, values, view, seen }
}

impl CylinderHarness {
    fn screen(&self, x: f64, y: f64) -> Pos2 {
        self.view.get().expect("drawn").to_screen(Point::new(x, y))
    }

    fn values(&self) -> [f64; 7] {
        self.values.borrow().to_array()
    }

    fn count(&self, phase: Seen) -> usize {
        self.seen.borrow().iter().filter(|seen| **seen == phase).count()
    }
}

/// `[left, bottom, right, top, top depth, bottom depth, wrap]` near each other.
fn near(got: [f64; 7], want: [f64; 7], what: &str) {
    assert!(got.iter().zip(&want).all(|(a, b)| (a - b).abs() < 1e-3), "{what}: {got:?} against {want:?}");
}

/// A handle case: the handle's place, the drag in document units, the values after and the name.
type HandleCase = ((f64, f64), (f32, f32), [f64; 7], &'static str);

#[trial]
fn cylinder_handles_drag_their_values_and_keep_them_sound() {
    // RECT is 180 wide: the half axis is 90, the centre 190. Depths 0.5, wrap 0.9 (its handle 0.1 of the half axis out).
    let start = [100.0, 200.0, 280.0, 80.0, 0.5, 0.5, 0.9];
    let (top_right, bottom_left, bend, bottom, wrap, surface) =
        ((280.0, 80.0), (100.0, 200.0), (190.0, 125.0), (190.0, 245.0), (199.0, 185.0), (130.0, 160.0));
    // A corner keeps the arcs' depth in document units: 45 units deep over a half axis of 75 is 0.6, over 85 it is 45 / 85.
    let narrower = 45.0 / 85.0;
    // (handle's place, the drag in document units, the values after)
    let cases: [HandleCase; 10] = [
        (top_right, (-30.0, 15.0), [100.0, 200.0, 250.0, 95.0, 0.6, 0.6, 0.9], "the top right corner takes its silhouette and its edge"),
        (
            bottom_left,
            (10.0, -20.0),
            [110.0, 180.0, 280.0, 80.0, narrower, narrower, 0.9],
            "the bottom left corner takes its silhouette and its edge",
        ),
        (bend, (0.0, 9.0), [100.0, 200.0, 280.0, 80.0, 0.6, 0.6, 0.9], "Bend moves both depths by the drag over the half axis"),
        (bend, (0.0, 150.0), [100.0, 200.0, 280.0, 80.0, 1.0, 1.0, 0.9], "a depth stays within the half axis"),
        (bottom, (0.0, 30.0), [100.0, 200.0, 280.0, 80.0, 0.5, 0.5 + 30.0 / 90.0, 0.9], "Bottom moves the lower arc's depth alone"),
        (bottom, (0.0, -150.0), [100.0, 200.0, 280.0, 80.0, 0.5, -1.0, 0.9], "the lower arc's depth stays within the half axis"),
        (wrap, (9.0, 0.0), [100.0, 200.0, 280.0, 80.0, 0.5, 0.5, 0.8], "Wrap follows the pointer along the axis"),
        (surface, (15.0, 5.0), [115.0, 205.0, 295.0, 85.0, 0.5, 0.5, 0.9], "the surface moves all four edges"),
        (top_right, (-190.0, 0.0), [100.0, 200.0, 101.0, 80.0, 1.0, 1.0, 0.9], "the right silhouette stops 1 short of the left"),
        (bottom_left, (190.0, 0.0), [279.0, 200.0, 280.0, 80.0, 1.0, 1.0, 0.9], "the left silhouette stops 1 short of the right"),
    ];
    for (at, (dx, dy), want, what) in cases {
        let mut h = cylinder_harness();
        near(h.values(), start, "the start");
        let from = h.screen(at.0, at.1);
        drag_frames(&mut h.fixture, from, from + shift(dx, dy));
        near(h.values(), want, what);
        assert_eq!(h.seen.borrow().first(), Some(&Seen::Begin), "{what}");
        assert_eq!(h.count(Seen::Commit), 1, "{what}: one drag commits once");
    }

    // A press that does not move changes nothing and begins no edit; one off the cylinder grabs nothing.
    let mut h = cylinder_harness();
    let at = h.screen(top_right.0, top_right.1);
    h.fixture.click_at(at);
    near(h.values(), start, "a click");
    assert_eq!(h.count(Seen::Begin), 0);
    let off = h.screen(40.0, 40.0);
    drag_frames(&mut h.fixture, off, off + shift(10.0, 10.0));
    near(h.values(), start, "a drag off the cylinder");

    // Escape puts the values back to what they were at the press.
    let from = h.screen(bend.0, bend.1);
    h.fixture.frame(vec![pointer::moved(from)]);
    h.fixture.frame(vec![pointer::press(from)]);
    h.fixture.frame(vec![pointer::moved(from + shift(0.0, 9.0))]);
    h.fixture.frame(vec![pointer::moved(from + shift(0.0, 18.0))]);
    assert!(h.values()[4] > 0.5, "the drag moved the depth: {:?}", h.values());
    h.fixture.key(egui::Key::Escape, Modifiers::NONE);
    h.fixture.frame(vec![pointer::release(from + shift(0.0, 18.0))]);
    h.fixture.frame(Vec::new());
    near(h.values(), start, "Escape");
    assert_eq!(h.count(Seen::Cancel), 1);
    assert_eq!(h.count(Seen::Commit), 0);

    // An arrow moves the picked handle one unit, Shift ten, each as one Set; a pass applies the nudge once.
    let mut h = cylinder_harness();
    let at = h.screen(top_right.0, top_right.1);
    h.fixture.click_at(at);
    h.fixture.key(egui::Key::ArrowRight, Modifiers::NONE);
    near(h.values(), [100.0, 200.0, 281.0, 80.0, 45.0 / 90.5, 45.0 / 90.5, 0.9], "an arrow");
    h.fixture.key(egui::Key::ArrowRight, Modifiers::SHIFT);
    near(h.values(), [100.0, 200.0, 291.0, 80.0, 45.0 / 95.5, 45.0 / 95.5, 0.9], "Shift and an arrow");
    assert_eq!(h.count(Seen::Set), 2);
}

/// The options-bar group over one preset style, keeping every edit each pass reported.
fn fields_fixture(values: WarpFieldValues) -> (Fixture, Rc<RefCell<Vec<WarpFieldsEdit>>>) {
    let edits = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&edits);
    let styles = [WarpStyleEntry::new("arc", "Arc").preset(true)];
    let mut fixture = Fixture::new(move |ui| {
        seen.borrow_mut().extend(WarpFields::new(&styles, values.clone()).show(ui).edits);
    });
    fixture.settle();
    (fixture, edits)
}

/// Opens the Grid select's list on the focused fixture.
fn open_grid(fixture: &mut Fixture) {
    let grid = fixture.by_label("Grid").expect("the Grid select");
    fixture.click(&grid);
    fixture.settle();
}

/// Clicks the open list's row named `label`.
fn pick_row(fixture: &mut Fixture, label: &str) {
    let row = fixture.by_label(label).unwrap_or_else(|| panic!("no {label:?} row in the open Grid list"));
    fixture.click(&row);
    fixture.settle();
}

/// The edits reported since the last call.
fn reported(edits: &Rc<RefCell<Vec<WarpFieldsEdit>>>) -> Vec<WarpFieldsEdit> {
    std::mem::take(&mut edits.borrow_mut())
}

#[trial]
fn picking_custom_reports_the_pick_and_nothing_else() {
    let (mut fixture, edits) = fields_fixture(WarpFieldValues::new("arc"));
    open_grid(&mut fixture);
    pick_row(&mut fixture, "Custom…");
    let seen = reported(&edits);
    let [edit] = seen.as_slice() else { panic!("one edit for the Custom pick, got {seen:?}") };
    assert_eq!(*edit, WarpFieldsEdit::CustomGrid, "the app is asked for its Custom Grid Size dialog");
}

#[trial]
fn custom_asks_again_while_the_grid_reads_custom() {
    let mut values = WarpFieldValues::new("arc");
    values.grid = WarpGridChoice::Custom;
    let (mut fixture, edits) = fields_fixture(values);
    open_grid(&mut fixture);
    pick_row(&mut fixture, "Custom…");
    assert_eq!(reported(&edits), vec![WarpFieldsEdit::CustomGrid], "every pick of Custom… asks for the dialog");
}

#[trial]
fn the_grid_list_reads_custom_then_a_rule_then_the_sizes() {
    let (mut fixture, _) = fields_fixture(WarpFieldValues::new("arc"));
    open_grid(&mut fixture);
    assert_eq!(fixture.by_role(Role::LIST_BOX_OPTION).len(), 5, "Custom… and the four sizes");
    let custom = fixture.by_label("Custom…").expect("Custom… leads the list").rect;
    let default = fixture.by_label("Default").expect("Default follows it").rect;
    assert!(custom.bottom() <= default.top(), "Custom… is above Default");
    let gap = default.top() - custom.bottom();
    assert!(gap > 0.0 && gap < custom.height(), "the rule's room is lower than a row: {gap}");
    let rule = fixture.shape_bounds().iter().any(|shape| {
        shape.top() >= custom.bottom() - 0.5 && shape.bottom() <= default.top() + 0.5 && shape.width() > custom.width() / 2.0 && shape.height() < gap
    });
    assert!(rule, "a rule across the list between Custom… and Default");
}

#[trial]
fn a_size_pick_still_reports_just_its_grid() {
    let (mut fixture, edits) = fields_fixture(WarpFieldValues::new("arc"));
    open_grid(&mut fixture);
    pick_row(&mut fixture, "4 x 4");
    assert_eq!(reported(&edits), vec![WarpFieldsEdit::Grid(4)], "the size entries still report their size");
}

#[trial]
fn picking_the_grid_it_already_reads_reports_nothing() {
    let (mut fixture, edits) = fields_fixture(WarpFieldValues::new("arc"));
    open_grid(&mut fixture);
    pick_row(&mut fixture, "Default");
    assert!(reported(&edits).is_empty(), "picking the shown Default reports no edit");
}

#[trial]
fn the_closed_select_steps_between_sizes_and_the_reported_rule_never_fires_for_custom() {
    let (mut fixture, edits) = fields_fixture(WarpFieldValues::new("arc"));
    let grid = fixture.by_label("Grid").expect("the Grid select");
    fixture.click(&grid);
    fixture.settle();
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.settle();
    assert!(reported(&edits).is_empty(), "opening the list and closing it with Escape picks nothing");
    fixture.key(Key::ArrowUp, Modifiers::NONE);
    fixture.settle();
    assert!(
        reported(&edits).is_empty(),
        "the step back from Default reports nothing to the app: the un-stepped entry and the committed-only rule together keep keys from ever picking Custom…"
    );
    fixture.key(Key::ArrowDown, Modifiers::NONE);
    fixture.settle();
    assert_eq!(reported(&edits), vec![WarpFieldsEdit::Grid(3)], "the steps between the sizes keep working");
}

#[trial]
fn the_open_list_keys_only_highlight_custom_and_enter_picks_it() {
    let (mut fixture, edits) = fields_fixture(WarpFieldValues::new("arc"));
    let grid = fixture.by_label("Grid").expect("the Grid select");
    fixture.click(&grid);
    fixture.settle();
    fixture.key(Key::ArrowUp, Modifiers::NONE);
    fixture.settle();
    assert!(!fixture.by_role(Role::LIST_BOX).is_empty(), "the list is still open");
    assert!(reported(&edits).is_empty(), "Up from Default only moves the lead onto Custom…: no pick");
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.settle();
    assert_eq!(reported(&edits), vec![WarpFieldsEdit::CustomGrid], "Enter picks the highlighted Custom… row");
}

#[trial]
fn the_listed_grids_keep_their_sizes_and_other_meshes_read_custom() {
    assert_eq!(WarpFieldValues::new("arc").grid, WarpGridChoice::Default, "a fresh warp reads Default");
    for (choice, size) in [
        (WarpGridChoice::Default, Some(1)),
        (WarpGridChoice::Three, Some(3)),
        (WarpGridChoice::Four, Some(4)),
        (WarpGridChoice::Five, Some(5)),
        (WarpGridChoice::Custom, None),
    ] {
        assert_eq!(choice.size(), size, "{choice:?}");
    }
    // Counts the menu does not list — a dialog's 4 x 2, an even 2 x 2, a huge 50 x 50 — read as
    // Custom, and a zero count stays one patch (the model clamps it), so no zero grid reads.
    for (columns, rows) in [(4, 2), (2, 4), (2, 2), (50, 50)] {
        assert_eq!(WarpGridChoice::of(&WarpMesh::identity(RECT, columns, rows)), WarpGridChoice::Custom, "{columns} x {rows}");
    }
    assert_eq!(WarpGridChoice::of(&WarpMesh::identity(RECT, 0, 0)), WarpGridChoice::Default, "0 x 0 reads as one patch");
    for (columns, rows, want) in
        [(1, 1, WarpGridChoice::Default), (3, 3, WarpGridChoice::Three), (4, 4, WarpGridChoice::Four), (5, 5, WarpGridChoice::Five)]
    {
        assert_eq!(WarpGridChoice::of(&WarpMesh::identity(RECT, columns, rows)), want, "{columns} x {rows}");
    }
    assert_eq!(WarpGridChoice::of(&uneven()), WarpGridChoice::Custom, "an uneven split stays Custom");
}

/// The open style list over `styles`: each row's name, whether a separator stands above it, and whether an icon stands
/// before its name. The select reads a style that no row has: the chosen row's check mark would stand before its name
/// like an icon and hide a missing one.
fn style_list(styles: Vec<WarpStyleEntry>, on_type: bool) -> Vec<(String, bool, bool)> {
    let mut fixture = Fixture::new(move |ui| {
        let fields = WarpFields::new(&styles, WarpFieldValues::new("unlisted"));
        let _ = if on_type { fields.on_type() } else { fields }.show(ui);
    });
    fixture.settle();
    let warp = fixture.by_label("Warp").expect("the style select");
    fixture.click(&warp);
    fixture.settle();
    let rows: Vec<(String, egui::Rect)> = fixture
        .by_role(Role::LIST_BOX_OPTION)
        .iter()
        .map(|row| (fixture.tree().name_of(row.node).unwrap_or_default().to_owned(), row.rect))
        .collect();
    let (texts, shapes) = (fixture.texts(), fixture.shape_bounds());
    let mut above = None;
    rows.into_iter()
        .map(|(name, row)| {
            let label = texts.iter().find(|run| run.text == name && row.contains_rect(run.rect)).expect("the row shows its name").rect;
            // No style is chosen (the fixture's style is in no row), so no check mark stands before a name: a shape there is an icon.
            let icon = shapes
                .iter()
                .any(|shape| row.contains_rect(*shape) && shape.right() <= label.left() && label.left() - shape.right() < label.height());
            let ruled = above.replace(row.bottom()).is_some_and(|bottom| row.top() - bottom > 1.0);
            (name, ruled, icon)
        })
        .collect()
}

/// The style list shows each style's icon and a separator before each group. A group whose first style is not offered
/// over type starts at its next one, and no separator opens the list (storytold/photocraft#29007).
#[trial]
fn the_style_list_shows_its_icons_and_groups() {
    let icon = craft_ui::primitives::IconSpec::disc;
    let styles = vec![
        WarpStyleEntry::new("none", "None").over_type(false),
        WarpStyleEntry::new("custom", "Custom").starts_group(true),
        WarpStyleEntry::new("arc", "Arc").preset(true).icon(icon()),
        WarpStyleEntry::new("cylinder", "Cylinder").starts_group(true).over_type(false).icon(icon()),
        WarpStyleEntry::new("flag", "Flag").preset(true).icon(icon()),
    ];
    let row = |name: &str, ruled: bool, icon: bool| (name.to_owned(), ruled, icon);
    assert_eq!(
        style_list(styles.clone(), false),
        [row("None", false, false), row("Custom", true, false), row("Arc", false, true), row("Cylinder", true, true), row("Flag", false, true)]
    );
    assert_eq!(style_list(styles, true), [row("Custom", false, false), row("Arc", false, true), row("Flag", true, true)]);
}

/// Over a type layer the Warp group shows no Split tools, greys Grid, and lists a style marked
/// greyed over type (Custom) disabled, with the styles not offered over type (None) left out
/// (PhotoCraft #12499).
#[trial]
fn over_type_the_group_hides_split_greys_grid_and_lists_custom_greyed() {
    let styles = vec![
        WarpStyleEntry::new("none", "None").over_type(false),
        WarpStyleEntry::new("arc", "Arc").preset(true),
        WarpStyleEntry::new("custom", "Custom").greyed_over_type(true),
    ];
    let mut fixture = Fixture::new(move |ui| {
        let _ = WarpFields::new(&styles, WarpFieldValues::new("arc")).on_type().show(ui);
    });
    fixture.settle();
    assert!(fixture.by_label("Split Warp Crosswise").is_none(), "no Split tools over type");
    let grid = fixture.by_label("Grid").expect("the Grid select is shown");
    assert!(fixture.tree().is_disabled_key(grid.node), "Grid is greyed over type");
    let warp = fixture.by_label("Warp").expect("the style select");
    fixture.click(&warp);
    fixture.settle();
    let tree = fixture.tree();
    let named = |name: &str| tree.keys().into_iter().filter(|key| tree.name_of(*key) == Some(name)).collect::<Vec<_>>();
    let custom = named("Custom");
    assert!(!custom.is_empty(), "Custom is listed over type");
    assert!(custom.iter().all(|key| tree.is_disabled_key(*key)), "and greyed");
    assert!(named("Arc").iter().any(|key| !tree.is_disabled_key(*key)), "a preset stays enabled");
    assert!(named("None").is_empty(), "None is not offered over type");
}

/// The group over an Arc at Bend 50 whose host keeps what lands, with numbers written as in `region`.
fn kept_fields(region: &str) -> (Fixture, Rc<RefCell<WarpFieldValues>>) {
    let (i18n, problems) = craft_i18n::I18n::from_owned(std::iter::empty(), &[]);
    assert!(problems.is_empty(), "{problems:?}");
    i18n.set_format(craft_i18n::Format::from_tag(region));
    let host = Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(Arc::new(i18n)).build();
    let mut start = WarpFieldValues::new("arc");
    start.bend = 50.0;
    let values = Rc::new(RefCell::new(start));
    let kept = Rc::clone(&values);
    let styles = [WarpStyleEntry::new("arc", "Arc").preset(true)];
    let mut fixture = Fixture::new(move |ui| {
        let mut values = kept.borrow_mut();
        for edit in WarpFields::new(&styles, values.clone()).show(ui).edits {
            match edit {
                WarpFieldsEdit::Bend(event) => values.bend = event.landed().copied().unwrap_or(values.bend),
                WarpFieldsEdit::Horizontal(event) => values.horizontal = event.landed().copied().unwrap_or(values.horizontal),
                WarpFieldsEdit::Vertical(event) => values.vertical_distortion = event.landed().copied().unwrap_or(values.vertical_distortion),
                _ => {}
            }
        }
    });
    // Wide enough for the whole row: the three number fields stand at its end.
    fixture.host(Arc::new(host)).room(Vec2::new(1200.0, 200.0)).settle();
    (fixture, values)
}

/// The number field named `label`, with the number it shows, its unit aside.
fn number_field(fixture: &Fixture, label: &str) -> (Target, String) {
    let tree = fixture.tree();
    let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().find(|field| tree.name_of(field.node) == Some(label));
    let field = field.unwrap_or_else(|| panic!("the {label} field"));
    let text = tree.value_of(field.node).unwrap_or_default().trim_end_matches('%').trim().to_owned();
    (field, text)
}

#[trial]
fn bend_and_the_distortions_keep_and_show_one_decimal() {
    for (region, mark) in [("en-US", "."), ("de-DE", ",")] {
        let (mut fixture, values) = kept_fields(region);
        let names = fixture
            .by_role(Role::SPIN_BUTTON)
            .iter()
            .map(|field| fixture.tree().name_of(field.node).unwrap_or_default().to_owned())
            .collect::<Vec<_>>();
        let [bend, horizontal, vertical] = names.as_slice() else { panic!("three number fields, got {names:?}") };
        for (name, start) in [(bend, "50.0"), (horizontal, "0.0"), (vertical, "0.0")] {
            assert_eq!(number_field(&fixture, name).1, start.replace('.', mark), "{region}: {name} at the start");
            let table = [
                ("12.5", 12.5),
                ("-20.5", -20.5),
                ("12.34", 12.3),
                ("12.36", 12.4),
                ("100.04", 100.0),
                ("-100.04", -100.0),
                ("150", 100.0),
                ("-150", -100.0),
                ("30", 30.0),
            ];
            for (typed, kept) in table {
                let (field, _) = number_field(&fixture, name);
                fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text(&typed.replace('.', mark)).key(Key::Enter, Modifiers::NONE).settle();
                let held = values.borrow();
                let got = if name == bend {
                    held.bend
                } else if name == horizontal {
                    held.horizontal
                } else {
                    held.vertical_distortion
                };
                assert_eq!(got, kept, "{region}: {typed} typed into {name}");
                assert_eq!(number_field(&fixture, name).1, format!("{kept:.1}").replace('.', mark), "{region}: {typed} typed into {name}");
            }
            // A typed number that Escape drops leaves the value kept before it (30 after the table) and what is shown.
            let (field, _) = number_field(&fixture, name);
            fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text(&"77.7".replace('.', mark)).key(Key::Escape, Modifiers::NONE).settle();
            let got = {
                let held = values.borrow();
                if name == bend {
                    held.bend
                } else if name == horizontal {
                    held.horizontal
                } else {
                    held.vertical_distortion
                }
            };
            assert_eq!(got, 30.0, "{region}: Escape after typing into {name} keeps the value");
            assert_eq!(number_field(&fixture, name).1, "30.0".replace('.', mark), "{region}: Escape after typing into {name} shows the value");
        }
    }
}

/// The bend handle over a bend that starts at 50: the handle sits 1.2 units above (190, 80) per unit of Bend, the
/// way a horizontal arch's lifts, and `rule` (when given) turns the dragged handle's place into a bend.
struct BendHarness {
    fixture: Fixture,
    bend: Rc<RefCell<f64>>,
    view: Rc<Cell<Option<CanvasView>>>,
    seen: Rc<RefCell<Vec<Seen>>>,
}

const BEND_BASE: Point = Point::new(190.0, 80.0);
const BEND_PER_UNIT: DocVec = DocVec::new(0.0, -1.2);

fn bend_handle_at(bend: f64) -> Point {
    BEND_BASE + BEND_PER_UNIT * bend
}

fn bend_harness(rule: Option<fn(f64, Point) -> f64>) -> BendHarness {
    let bend = Rc::new(RefCell::new(50.0));
    let view = Rc::new(Cell::new(None));
    let seen = Rc::new(RefCell::new(Vec::new()));
    let shown = (Rc::clone(&bend), Rc::clone(&view), Rc::clone(&seen));
    let mut fixture = Fixture::new(move |ui| {
        let (bend, view, seen) = &shown;
        let room = ui.available_rect_before_wrap();
        let shown_view = CanvasView::new(room, Point::new(f64::from(room.width()) / 2.0, f64::from(room.height()) / 2.0), 1.0);
        view.set(Some(shown_view));
        let canvas = Canvas::new("Document").view(shown_view).show(ui, |ui, body| {
            let mut held = bend.borrow_mut();
            let at = bend_handle_at(*held);
            let handle = craft_imaging::ui::warp::WarpBend::new("Bend", Bind::bound(&mut *held), at, BEND_PER_UNIT);
            match rule {
                Some(rule) => handle.rule(rule).show_at(ui, body.rect),
                None => handle.show_at(ui, body.rect),
            }
        });
        if let Some(output) = canvas.inner {
            seen.borrow_mut().extend(output.bend.events.iter().map(|event| match event {
                EditEvent::Begin { .. } => Seen::Begin,
                EditEvent::Update { .. } => Seen::Update,
                EditEvent::Commit { .. } => Seen::Commit,
                EditEvent::Cancel { .. } => Seen::Cancel,
                _ => Seen::Set,
            }));
        }
    });
    fixture.settle();
    BendHarness { fixture, bend, view, seen }
}

impl BendHarness {
    fn handle(&self) -> Pos2 {
        self.view.get().expect("drawn").to_screen(bend_handle_at(self.bend()))
    }

    fn bend(&self) -> f64 {
        *self.bend.borrow()
    }

    fn count(&self, phase: Seen) -> usize {
        self.seen.borrow().iter().filter(|seen| **seen == phase).count()
    }
}

#[trial]
fn the_bend_handle_follows_the_pointer_along_its_axis() {
    // Up 12 at 1.2 units per unit of Bend: 10 more, as one gesture.
    let mut h = bend_harness(None);
    let from = h.handle();
    drag_frames(&mut h.fixture, from, from + shift(0.0, -12.0));
    assert!((h.bend() - 60.0).abs() < 1e-6, "dragged up, Bend grows by the drag over the unit: {}", h.bend());
    assert_eq!(h.seen.borrow().first(), Some(&Seen::Begin));
    assert_eq!(h.count(Seen::Commit), 1, "one drag commits once");
    // Across the axis it does not move; far along it Bend stops at 100.
    let from = h.handle();
    drag_frames(&mut h.fixture, from, from + shift(30.0, 0.0));
    assert!((h.bend() - 60.0).abs() < 1e-6, "a drag across the axis keeps Bend: {}", h.bend());
    let from = h.handle();
    drag_frames(&mut h.fixture, from, from + shift(0.0, -200.0));
    assert_eq!(h.bend(), 100.0, "Bend stays within 100");

    // A host rule gets the dragged handle's place: here Bend is its depth below the base, so 15 down from 50 units up
    // gives -45.
    let mut h = bend_harness(Some(|_, at: Point| at.y - BEND_BASE.y));
    let from = h.handle();
    drag_frames(&mut h.fixture, from, from + shift(0.0, 15.0));
    assert!((h.bend() + 45.0).abs() < 1e-6, "the rule's bend for the dragged place: {}", h.bend());

    // Escape puts the bend back.
    let mut h = bend_harness(None);
    let from = h.handle();
    h.fixture.frame(vec![pointer::moved(from)]);
    h.fixture.frame(vec![pointer::press(from)]);
    h.fixture.frame(vec![pointer::moved(from + shift(0.0, -9.0))]);
    h.fixture.frame(vec![pointer::moved(from + shift(0.0, -18.0))]);
    assert!(h.bend() > 50.0, "the drag moved Bend: {}", h.bend());
    h.fixture.key(egui::Key::Escape, Modifiers::NONE);
    h.fixture.frame(vec![pointer::release(from + shift(0.0, -18.0))]);
    h.fixture.frame(Vec::new());
    assert_eq!(h.bend(), 50.0, "Escape");
    assert_eq!(h.count(Seen::Cancel), 1);

    // A rule with no answer for a place keeps the bend the drag reached: here none above the document's top edge.
    let mut h = bend_harness(Some(|_, at: Point| if at.y < 0.0 { f64::NAN } else { (BEND_BASE.y - at.y) / 1.2 }));
    let from = h.handle();
    h.fixture.frame(vec![pointer::moved(from)]);
    h.fixture.frame(vec![pointer::press(from)]);
    h.fixture.frame(vec![pointer::moved(from + shift(0.0, -6.0))]);
    h.fixture.frame(vec![pointer::moved(from + shift(0.0, -12.0))]);
    assert!((h.bend() - 60.0).abs() < 1e-6, "the drag reached 60: {}", h.bend());
    h.fixture.frame(vec![pointer::moved(from + shift(0.0, -40.0))]);
    h.fixture.frame(vec![pointer::release(from + shift(0.0, -40.0))]);
    h.fixture.frame(Vec::new());
    assert!((h.bend() - 60.0).abs() < 1e-6, "no answer keeps 60, not the press's 50: {}", h.bend());

    // An arrow during a drag changes nothing, and Escape still puts back the bend from before the drag.
    let mut h = bend_harness(None);
    let from = h.handle();
    h.fixture.frame(vec![pointer::moved(from)]);
    h.fixture.frame(vec![pointer::press(from)]);
    h.fixture.frame(vec![pointer::moved(from + shift(0.0, -6.0))]);
    h.fixture.frame(vec![pointer::moved(from + shift(0.0, -12.0))]);
    h.fixture.key(egui::Key::ArrowUp, Modifiers::SHIFT);
    assert!((h.bend() - 60.0).abs() < 1e-6, "an arrow mid-drag does not move Bend: {}", h.bend());
    h.fixture.key(egui::Key::Escape, Modifiers::NONE);
    h.fixture.frame(vec![pointer::release(from + shift(0.0, -12.0))]);
    h.fixture.frame(Vec::new());
    assert_eq!(h.bend(), 50.0, "Escape after the arrow");
    assert_eq!(h.count(Seen::Set), 0, "no Set during the drag");

    // With the handle focused, the arrow along the axis steps Bend by 1, Shift 10, each a Set; across it, nothing.
    let mut h = bend_harness(None);
    let at = h.handle();
    h.fixture.click_at(at);
    assert_eq!(h.bend(), 50.0, "a click changes nothing");
    h.fixture.key(egui::Key::ArrowUp, Modifiers::NONE);
    assert_eq!(h.bend(), 51.0, "an arrow along the axis");
    h.fixture.key(egui::Key::ArrowDown, Modifiers::SHIFT);
    assert_eq!(h.bend(), 41.0, "Shift and the arrow back");
    h.fixture.key(egui::Key::ArrowRight, Modifiers::NONE);
    assert_eq!(h.bend(), 41.0, "an arrow across the axis");
    assert_eq!(h.count(Seen::Set), 2);
}

// -- the thin guide lines inside the cells (photocraft #12501) --

/// One pass of a grid over `mesh` with the host's `guides`, as the open paths it stroked: the line
/// width, its colour and the points of the run. The anchor squares are rects and the arms are left out
/// ([`mesh_lines`]), so an open path is a patch boundary or a thin guide curve.
fn guide_shapes(mesh: WarpMesh, guides: Option<WarpGuides>) -> Vec<(f32, egui::Color32, Vec<Pos2>)> {
    let shown = mesh.clone();
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let centre = Point::new(f64::from(room.width()) / 2.0, f64::from(room.height()) / 2.0);
        let _ = Canvas::new("Document").view(CanvasView::new(room, centre, 1.0)).show(ui, |ui, body| {
            let mut grid = WarpGrid::new("Warp", Bind::given(mesh.clone()), RECT);
            if let Some(guides) = guides {
                grid = grid.guides(guides);
            }
            grid.show_at(ui, body.rect)
        });
    });
    fixture.settle();
    mesh_lines(&mut fixture, &shown)
}

/// The open paths of the last pass without the arms: the straight runs from an anchor of `mesh` to one
/// of its handles, in a view at scale 1.
fn mesh_lines(fixture: &mut Fixture, mesh: &WarpMesh) -> Vec<(f32, egui::Color32, Vec<Pos2>)> {
    let arms: Vec<Vec2> = mesh
        .anchors()
        .flat_map(|anchor| mesh.handles(anchor).into_iter().map(move |(index, _)| mesh.points[index] - mesh.points[anchor]))
        .map(|arm| shift(arm.x as f32, arm.y as f32))
        .collect();
    let is_arm = |points: &[Pos2]| matches!(points, [from, to] if arms.iter().any(|arm| (*to - *from - *arm).length() < 0.01));
    fixture
        .frame_shapes()
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Path(path) if !path.closed && !is_arm(&path.points) => match path.stroke.color {
                egui::epaint::ColorMode::Solid(color) => Some((path.stroke.width, color, path.points.clone())),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// The guide settings with only their `lines` per cell set.
fn density(lines: usize) -> Option<WarpGuides> {
    Some(WarpGuides { density: Some(lines), ..WarpGuides::default() })
}

/// The guide settings that ask for the thin lines to be hidden: what is left is the mesh's boundaries.
fn hidden() -> Option<WarpGuides> {
    Some(WarpGuides { show: WarpGuidesShow::Never, ..WarpGuides::default() })
}

/// The thin guide curves a pass drew: its open paths that the pass with the lines hidden does not have.
fn drawn_guides(mesh: &WarpMesh, guides: Option<WarpGuides>) -> Vec<(f32, egui::Color32, Vec<Pos2>)> {
    let edges = guide_shapes(mesh.clone(), hidden());
    guide_shapes(mesh.clone(), guides).into_iter().filter(|path| !edges.contains(path)).collect()
}

#[trial]
fn a_host_density_draws_that_many_guide_curves_in_every_cell_each_way() {
    let one = WarpMesh::identity(RECT, 1, 1);
    let cut = WarpMesh::identity(RECT, 2, 2);
    let edges = |mesh: &WarpMesh| guide_shapes(mesh.clone(), hidden()).len();
    assert_eq!(edges(&one), 4, "a one-patch mesh: its two rows and two columns of anchors");
    assert_eq!(edges(&cut), 6, "a cut mesh keeps every boundary of its four cells");
    assert_eq!(drawn_guides(&one, None).len(), 2 * 2, "the grid's own rule draws two curves each way in the single cell");
    assert!(drawn_guides(&cut, None).is_empty(), "the own rule draws nothing once the mesh is cut");
    for (lines, want) in [(1, 2), (3, 6), (10, 20)] {
        assert_eq!(drawn_guides(&one, density(lines)).len(), want, "{lines} curves each way in the single cell");
    }
    assert_eq!(drawn_guides(&cut, density(2)).len(), 4 * 2 * 2, "two curves each way in every one of four cells");
    // Asking for no lines at all still leaves one each way in every cell, and the boundaries whole.
    assert_eq!(drawn_guides(&one, density(0)), drawn_guides(&one, density(1)), "zero asks for the same lines as one");
    assert_eq!(drawn_guides(&cut, density(0)).len(), 4 * 2, "one curve each way in every one of four cells");
    let zero = guide_shapes(one.clone(), density(0));
    assert!(guide_shapes(one.clone(), hidden()).iter().all(|edge| zero.contains(edge)), "the boundaries are the same lines as ever");
    // Asking for more lines than the framework will draw still paints a mesh, and its boundaries.
    let wild = WarpGuides { density: Some(10_000), ..WarpGuides::default() };
    assert_eq!(guide_shapes(cut.clone(), Some(wild)).len() - edges(&cut), 2 * GUIDE_LINES_MAX * 4, "the work stays bounded");
}

#[trial]
fn two_lines_each_way_in_one_cell_are_the_curves_the_grid_drew_before() {
    let one = WarpMesh::identity(RECT, 1, 1);
    assert_eq!(
        guide_shapes(one.clone(), None),
        guide_shapes(one, density(2)),
        "the density that stands in for the grid's own rule paints the same pass, curve for curve"
    );
}

#[trial]
fn guides_the_host_hides_leave_the_boundaries_and_anchors() {
    let one = WarpMesh::identity(RECT, 1, 1);
    let shown = guide_shapes(one.clone(), None);
    let off = guide_shapes(one, hidden());
    assert_eq!(shown.len() - off.len(), 4, "the host's request hides the pair each way and nothing else");
    assert!(off.iter().all(|edge| shown.contains(edge)), "every boundary of the hidden pass is still drawn");
}

#[trial]
fn the_while_dragging_show_mode_draws_the_lines_only_while_a_press_drags() {
    // The Auto row of photocraft #12501: at rest, and with the pointer hovering the middle of the
    // mesh, no thin line shows; the grid's own press brings the lines up; its release puts them away.
    // One curve each way, so the pass counts stay plain.
    let guides = WarpGuides { show: WarpGuidesShow::WhileDragging, density: Some(1), ..WarpGuides::default() };
    let mut h = harness_in(WarpMesh::identity(RECT, 1, 1), 0.0, false, Some(guides));
    let open = |h: &mut Harness| {
        let mesh = h.mesh();
        mesh_lines(&mut h.fixture, &mesh)
    };
    let at = h.screen(RECT.center());
    h.fixture.frame(vec![pointer::moved(at)]);
    assert_eq!(open(&mut h).len(), 4, "at rest and under a hover: the boundaries only");
    let to = at + shift(10.0, 5.0);
    h.fixture.frame(vec![pointer::press(at)]);
    h.fixture.frame(vec![pointer::moved(at + shift(4.0, 2.0))]);
    h.fixture.frame(vec![pointer::moved(to)]);
    assert_eq!(open(&mut h).len(), 6, "mid-drag: one guide curve each way over the boundaries");
    h.fixture.frame(vec![pointer::release(to)]);
    h.fixture.frame(Vec::new());
    assert_eq!(open(&mut h).len(), 4, "the release hides them again, on the mesh the drag left behind");
}

#[trial]
fn a_host_colour_and_share_paint_the_guide_curves_alone() {
    let one = WarpMesh::identity(RECT, 1, 1);
    let edges = guide_shapes(one.clone(), hidden());
    let edge_color = edges.first().expect("a patch boundary").1;
    let want = egui::Color32::from_rgb(200, 20, 120).linear_multiply(0.5);
    let guides =
        WarpGuides { line: Some(craft_ui::style::DataColor::new(egui::Color32::from_rgb(200, 20, 120))), share: 0.5, ..WarpGuides::default() };
    let asked = drawn_guides(&one, Some(guides));
    assert_eq!(asked.len(), 4, "the pair each way, and nothing else, takes the host's look");
    assert!(
        asked.iter().all(|(_, color, _)| *color == want),
        "every guide curve takes the host's colour at its share: {:?}",
        asked.iter().map(|(_, color, _)| *color).collect::<Vec<_>>()
    );
    assert_eq!(guide_shapes(one.clone(), Some(guides)).len(), guide_shapes(one.clone(), None).len(), "the same paths are drawn");
    // A share with no colour of its own thins the theme's line; the boundaries keep it whole.
    let shared = WarpGuides { share: 0.25, ..WarpGuides::default() };
    let thinned = drawn_guides(&one, Some(shared));
    assert_eq!(thinned.len(), 4, "the same four curves");
    assert!(
        thinned.iter().all(|(_, color, _)| color.a() < edge_color.a()),
        "at a quarter of the alpha: {:?}",
        thinned.iter().map(|(_, color, _)| *color).collect::<Vec<_>>()
    );
    let kept = guide_shapes(one.clone(), Some(shared));
    assert!(kept.iter().filter(|path| !thinned.contains(path)).all(|(_, color, _)| *color == edge_color), "the boundaries are untouched");
    // A share of nothing leaves the guide curves drawn with no alpha, and the boundaries whole.
    let bare = WarpGuides { share: 0.0, ..WarpGuides::default() };
    let faded = drawn_guides(&one, Some(bare));
    assert_eq!(faded.len(), 4, "the same four curves");
    assert!(
        faded.iter().all(|(_, color, _)| color.a() == 0),
        "at no alpha at all: {:?}",
        faded.iter().map(|(_, color, _)| *color).collect::<Vec<_>>()
    );
    let after = guide_shapes(one, Some(bare));
    assert!(after.iter().filter(|path| !faded.contains(path)).all(|(_, color, _)| *color == edge_color), "the boundaries keep their colour whole");
}

#[trial]
fn a_grid_the_host_says_nothing_about_keeps_its_own_guides() {
    let one = WarpMesh::identity(RECT, 1, 1);
    let cut = WarpMesh::identity(RECT, 2, 2);
    // The default of every field is the look the grid has always painted, so a host that sets a
    // `WarpGuides` with nothing in it changes nothing.
    assert_eq!(guide_shapes(one.clone(), None), guide_shapes(one.clone(), Some(WarpGuides::default())), "an empty request paints as before");
    assert_eq!(guide_shapes(cut.clone(), None), guide_shapes(cut, Some(WarpGuides::default())), "on a cut mesh too");
}

/// How many of the handles of `mesh` have a round point drawn on them with no pointer over the canvas.
fn handles_at_rest(mesh: WarpMesh, near_pointer: bool) -> usize {
    let view = Rc::new(Cell::new(None));
    let (shown_mesh, shown_view) = (mesh.clone(), Rc::clone(&view));
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let canvas_view = CanvasView::new(room, RECT.center(), 1.0);
        shown_view.set(Some(canvas_view));
        let _ = Canvas::new("Document").view(canvas_view).show(ui, |ui, body| {
            // `preset` says how a split cuts the mesh, not which handles show.
            let grid = WarpGrid::new("Warp", Bind::given(shown_mesh.clone()), RECT).preset();
            if near_pointer { grid.handles_near_pointer() } else { grid }.show_at(ui, body.rect)
        });
    });
    fixture.settle();
    let view = view.get().expect("drawn");
    let shapes = fixture.frame_shapes();
    let round_at = |at: Pos2| shapes.iter().any(|shape| matches!(shape, egui::Shape::Circle(circle) if circle.center.distance(at) < 1.0));
    let handles = mesh.anchors().flat_map(|anchor| mesh.handles(anchor));
    handles.filter(|&(index, _)| round_at(view.to_screen(mesh.points[index]))).count()
}

/// The uncut mesh of a free warp showed only its corners until the pointer came near (storytold/photocraft#28591).
#[trial]
fn an_uncut_mesh_shows_its_edge_handles_without_a_pointer() {
    let one = WarpMesh::identity(RECT, 1, 1);
    assert_eq!(handles_at_rest(one.clone(), false), 8, "both handles of all four corners");
    assert_eq!(handles_at_rest(one, true), 0, "the host can keep them for a near pointer");
    assert_eq!(handles_at_rest(WarpMesh::identity(RECT, 3, 3), false), 0, "and so does a cut mesh");
}

/// A canvas tool that takes every key it is offered, so a test sees which ones reach it.
#[derive(Default)]
struct KeyTaker {
    seen: Vec<ToolKey>,
}

impl CanvasTool for KeyTaker {
    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        ToolAction::Ignored
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn key(&mut self, key: &ToolKey, _: &mut ToolContext<'_>) -> bool {
        self.seen.push(key.clone());
        true
    }

    fn paint(&self, _: &craft_ui::primitives::Draw<'_>, _: &ToolContext<'_>) {}

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the tool's form")
    }
}

/// How many Enters reach the canvas's tool after `act` on a 3 x 3 grid; `act` gets the fixture and the anchors' places.
fn enters_reaching_the_tool(act: impl FnOnce(&mut Fixture, &dyn Fn(usize) -> Pos2)) -> usize {
    let mesh = Rc::new(RefCell::new(WarpMesh::identity(RECT, 3, 3)));
    let view = Rc::new(Cell::new(None));
    let (shown_mesh, shown_view) = (Rc::clone(&mesh), Rc::clone(&view));
    let mut canvas = ToolFixture::with_view(
        "Document",
        KeyTaker::default(),
        |rect| CanvasView::new(rect, Point::new(190.0, 140.0), 1.0),
        move |ui, body| {
            if let Some(space) = canvas_space(&body.env) {
                shown_view.set(Some(space.view));
            }
            let shown = WarpGrid::new("Warp", Bind::bound(&mut *shown_mesh.borrow_mut()), RECT).show_at(ui, body.rect);
            let _ = Menu::context("Warp menu", &shown.mesh.response).pick(ui, &[Entry::new((), "A row")]);
        },
    );
    canvas.fixture().settle();
    let (view, start) = (view.get().expect("drawn"), mesh.borrow().clone());
    act(canvas.fixture(), &|index| view.to_screen(start.points[index]));
    assert!(canvas.fixture().focused_stop().is_some(), "the grid has the keyboard");
    canvas.fixture().key(Key::Enter, Modifiers::NONE).settle();
    canvas.tool().seen.iter().filter(|key| matches!(key, ToolKey::Submit)).count()
}

/// Enter applies a transform from its canvas tool, so an anchor the pointer picked leaves it there: the anchor took it to
/// toggle itself in the selection, and the warp could not be applied (storytold/photocraft#15605).
#[trial]
fn enter_after_a_pointer_pick_reaches_the_canvas_tool() {
    let drag = |index: usize| enters_reaching_the_tool(|fixture, at| drag_frames(fixture, at(index), at(index) + shift(20.0, 10.0)));
    assert_eq!(drag(0), 1, "after a corner drag");
    assert_eq!(drag(33), 1, "after an interior anchor's drag");
    let nudged = enters_reaching_the_tool(|fixture, at| {
        drag_frames(fixture, at(33), at(33) + shift(20.0, 10.0));
        fixture.key(Key::ArrowRight, Modifiers::NONE);
    });
    assert_eq!(nudged, 1, "after a drag and an arrow");
    let clicked = enters_reaching_the_tool(|fixture, at| {
        fixture.click_at(at(33));
        fixture.hold(Modifiers::SHIFT);
        fixture.click_at(at(36));
        fixture.hold(Modifiers::NONE);
    });
    assert_eq!(clicked, 1, "after a Shift-click");
    let marquee = enters_reaching_the_tool(|fixture, at| {
        let inset = shift(15.0, 10.0);
        fixture.hold(Modifiers::SHIFT);
        drag_frames(fixture, at(33) - inset, at(66) + inset);
        fixture.hold(Modifiers::NONE);
    });
    assert_eq!(marquee, 1, "after a selection rectangle");
    let menu = enters_reaching_the_tool(|fixture, at| {
        let to = at(33) + shift(20.0, 10.0);
        drag_frames(fixture, at(33), to);
        fixture.frame(vec![pointer::secondary(to, true)]);
        fixture.frame(vec![pointer::secondary(to, false)]).settle();
        assert!(fixture.by_label("A row").is_some(), "the menu is open");
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        assert!(fixture.by_label("A row").is_none(), "the menu is closed");
    });
    assert_eq!(menu, 1, "after a drag and a context menu closed with Escape");
}

/// An anchor reached by keyboard still takes Enter for the selection, also when the pointer picked the one before it.
#[trial]
fn enter_on_an_anchor_reached_by_keyboard_stays_with_the_grid() {
    let reached = enters_reaching_the_tool(|fixture, at| {
        fixture.click_at(at(0));
        for _ in 0..3 {
            fixture.key(Key::PageDown, Modifiers::NONE);
        }
    });
    assert_eq!(reached, 0);
    // The middle button picks no point, so a press of it changes nothing.
    let middle = enters_reaching_the_tool(|fixture, at| {
        fixture.click_at(at(0));
        for _ in 0..3 {
            fixture.key(Key::PageDown, Modifiers::NONE);
        }
        fixture.frame(vec![pointer::moved(at(3))]);
        fixture.frame(vec![pointer::middle(at(3), true)]);
        fixture.frame(vec![pointer::middle(at(3), false)]).settle();
    });
    assert_eq!(middle, 0, "after a middle press on it");
}
