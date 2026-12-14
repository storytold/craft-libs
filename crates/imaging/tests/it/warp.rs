//! The warp grid, its options-bar group and the mesh model.

use craft_behavior::kurbo::{Point, Rect as DocRect, Vec2 as DocVec};
use craft_behavior::{CanvasView, EditEvent};
use craft_imaging::ui::warp::{
    CylinderValues, CylinderWarp, WarpEdit, WarpFieldValues, WarpFields, WarpFieldsEdit, WarpGrid, WarpGridChoice, WarpMesh, WarpSplit,
    WarpStyleEntry,
};
use craft_ui::canvas::Canvas;
use craft_ui::contract::{Bind, Role, Show as _, ShowContainer as _};
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Id, Key, Modifiers, Pos2, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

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
    picked: Rc<Cell<Option<usize>>>,
}

fn harness(mesh: WarpMesh) -> Harness {
    harness_in(mesh, 0.0, false)
}

fn harness_in(mesh: WarpMesh, rotation: f64, flip: bool) -> Harness {
    let id = Rc::new(Cell::new(Id::NULL));
    let mesh = Rc::new(RefCell::new(mesh));
    let view = Rc::new(Cell::new(None));
    let seen = Rc::new(RefCell::new(Vec::new()));
    let edit = Rc::new(Cell::new(None));
    let picked = Rc::new(Cell::new(None));
    let shown = (Rc::clone(&id), Rc::clone(&mesh), Rc::clone(&view), Rc::clone(&seen), Rc::clone(&edit), Rc::clone(&picked));
    let mut fixture = Fixture::new(move |ui| {
        let (id, mesh, view, seen, edit, picked) = &shown;
        let room = ui.available_rect_before_wrap();
        let centre = Point::new(f64::from(room.width()) / 2.0, f64::from(room.height()) / 2.0);
        let shown_view = CanvasView::new(room, centre, 1.0).rotation(rotation).flip_x(flip);
        view.set(Some(shown_view));
        let canvas = Canvas::new("Document").view(shown_view).show(ui, |ui, body| {
            let mut held = mesh.borrow_mut();
            WarpGrid::new("Warp", Bind::bound(&mut *held), RECT).show_at(ui, body.rect)
        });
        if let Some(output) = canvas.inner {
            id.set(output.mesh.response.id);
            if output.edit.is_some() {
                edit.set(output.edit);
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
    Harness { fixture, mesh, view, seen, edit, picked }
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
    // Give the grid focus and use Enter to remove and then re-add its initial anchor.
    h.click(h.screen(before.points[0]), Modifiers::NONE);
    h.fixture.key(egui::Key::Enter, Modifiers::NONE);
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
        let mut h = harness_in(WarpMesh::identity(RECT, 1, 1), 30.0, true);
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
