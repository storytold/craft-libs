//! The Blur Gallery's blur paths: the model's cleaning, the overlay's pointer and keys, and the commands.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::CanvasView;
use craft_behavior::kurbo::Point;
use craft_imaging::ui::blur_paths::{BlurPath, BlurPaths, BlurPathsCommand, BlurPathsOverlay, MAX_PATHS, MAX_POINTS, MAX_SPEED};
use craft_ui::canvas::Canvas;
use craft_ui::contract::{Bind, Role, Show as _, ShowContainer as _};
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Key, Modifiers, Pos2, Vec2};

/// The canvas shows one screen point per document pixel, so a drag of `n` points moves `n` pixels.
const CANVAS: [f64; 4] = [0.0, 0.0, 400.0, 300.0];

/// One straight path from (80, 150) to (320, 150), selected.
fn straight() -> BlurPaths {
    BlurPaths::new(CANVAS, BlurPath::straight())
}

struct Overlay {
    fixture: Fixture,
    paths: Rc<RefCell<BlurPaths>>,
    /// How many edit events the overlay reported.
    edits: Rc<Cell<usize>>,
    view: Rc<Cell<Option<CanvasView>>>,
    /// The presses the overlay left to the host.
    ignored: Rc<RefCell<Vec<Pos2>>>,
}

fn overlay(paths: BlurPaths) -> Overlay {
    let paths = Rc::new(RefCell::new(paths));
    let view = Rc::new(Cell::new(None));
    let ignored = Rc::new(RefCell::new(Vec::new()));
    let edits = Rc::new(Cell::new(0));
    let count = Rc::clone(&edits);
    let (shown_paths, shown_view, seen) = (Rc::clone(&paths), Rc::clone(&view), Rc::clone(&ignored));
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let canvas_view = CanvasView::new(room, Point::new(200.0, 150.0), 1.0);
        shown_view.set(Some(canvas_view));
        let shown = Canvas::new("Document").view(canvas_view).show(ui, |ui, body| {
            let mut held = shown_paths.borrow_mut();
            BlurPathsOverlay::new("Blur paths", Bind::bound(&mut *held)).show_at(ui, body.rect)
        });
        count.set(count.get() + shown.inner.as_ref().map_or(0, |output| output.edit.events.len()));
        if let Some(press) = shown.inner.and_then(|output| output.ignored_press) {
            seen.borrow_mut().push(press.pos);
        }
    });
    fixture.settle();
    Overlay { fixture, paths, edits, view, ignored }
}

impl Overlay {
    fn at(&self, x: f64, y: f64) -> Pos2 {
        self.view.get().expect("shown").to_screen(Point::new(x, y))
    }

    fn press(&mut self, at: Pos2) {
        self.fixture.frame(vec![pointer::moved(at)]);
        self.fixture.frame(vec![pointer::press(at)]);
    }

    fn move_to(&mut self, at: Pos2) {
        self.fixture.frame(vec![pointer::moved(at)]);
    }

    fn release(&mut self, at: Pos2) {
        self.fixture.frame(vec![pointer::release(at)]);
        self.fixture.frame(Vec::new());
    }

    fn click(&mut self, at: Pos2) {
        self.press(at);
        self.release(at);
    }

    fn drag(&mut self, from: Pos2, to: Pos2) {
        self.press(from);
        self.move_to(from + (to - from) / 2.0);
        self.move_to(to);
        self.release(to);
    }

    /// The points of path `index` in document pixels, rounded.
    fn points(&self, index: usize) -> Vec<(i64, i64)> {
        let paths = self.paths.borrow();
        paths.paths[index].points.iter().map(|point| paths.to_document(*point)).map(|at| (at.x.round() as i64, at.y.round() as i64)).collect()
    }
}

/// Hostile paths are cleaned without losing the selected one: points that are no numbers go, a path left with one
/// point goes, values are held to their ranges, and the selection follows its path past the dropped ones.
#[trial]
fn blur_paths_clean_keeps_the_selected_path_past_dropped_ones() {
    let mut paths = BlurPaths::empty(CANVAS);
    paths.paths = vec![
        BlurPath::new(vec![[0.5, 0.5]], 10.0, 0.0),
        BlurPath::new(vec![[f64::NAN, 0.1], [0.2, f64::INFINITY], [0.3, 0.3]], 10.0, 0.0),
        BlurPath::new(vec![[-4.0, 0.5], [0.5, f64::NAN], [9.0, 0.25]], 1e20, -3.0),
        BlurPath::new(vec![[0.1, 0.1], [0.9, 0.9]], f64::NAN, f64::NAN),
    ];
    (paths.selected, paths.point) = (Some(2), Some(2));
    paths.clean();
    assert_eq!(paths.paths.len(), 2, "the two paths with fewer than two usable points are dropped");
    assert_eq!(paths.paths[0], BlurPath::new(vec![[0.0, 0.5], [1.0, 0.25]], MAX_SPEED, 0.0));
    assert_eq!((paths.paths[1].speed, paths.paths[1].taper), (BlurPath::straight().speed, 0.0));
    assert_eq!((paths.selected, paths.point), (Some(0), None), "the selection follows its path; its third point is gone");

    let mut many = BlurPaths::empty(CANVAS);
    many.paths = vec![BlurPath::new(vec![[0.5, 0.5]; MAX_POINTS + 9], 10.0, 0.0); MAX_PATHS + 5];
    many.selected = Some(MAX_PATHS + 2);
    many.clean();
    assert_eq!((many.paths.len(), many.paths[0].points.len(), many.selected), (MAX_PATHS, MAX_POINTS, None));
}

/// A drag on the canvas draws a straight path from the press to the release, selected, with the selected path's speed
/// and taper; a click there draws none. Past the most paths a drag draws none.
#[trial]
fn blur_paths_drag_draws_a_path_and_a_click_draws_none() {
    let mut start = straight();
    (start.paths[0].speed, start.paths[0].taper) = (120.0, 30.0);
    let mut o = overlay(start);
    let empty = o.at(100.0, 60.0);
    o.click(empty);
    assert_eq!(o.paths.borrow().paths.len(), 1, "a click draws no path");
    assert_eq!(o.edits.get(), 0, "and edits nothing");

    o.drag(empty, o.at(300.0, 90.0));
    assert_eq!(o.points(1), [(100, 60), (300, 90)]);
    let held = o.paths.borrow().clone();
    assert_eq!((held.paths.len(), held.selected), (2, Some(1)));
    assert_eq!((held.paths[1].speed, held.paths[1].taper), (120.0, 30.0), "the new path takes the selected path's values");
    assert_eq!(o.points(0), [(80, 150), (320, 150)], "the first path is as it was");
    drop(held);

    let mut full = straight();
    full.paths = vec![BlurPath::straight(); MAX_PATHS];
    let mut o = overlay(full);
    o.drag(o.at(100.0, 60.0), o.at(300.0, 90.0));
    assert_eq!(o.paths.borrow().paths.len(), MAX_PATHS);
}

/// A drag on a point moves that point alone, by the pointer's travel. A press on the selected path's line adds a point
/// there, which a drag moves on. A press with Alt on a point removes it, and a path keeps its last two.
#[trial]
fn blur_paths_points_are_moved_added_and_removed() {
    let mut o = overlay(straight());
    // Two points off the end's middle: the point moves by the drag, it does not jump to the pointer.
    let end = o.at(320.0, 150.0) + Vec2::new(2.0, 1.0);
    o.drag(end, end + Vec2::new(-20.0, 60.0));
    assert_eq!(o.points(0), [(80, 150), (300, 210)]);

    // The line's middle is (190, 180): a click adds a point there.
    let middle = o.at(190.0, 180.0);
    o.click(middle);
    assert_eq!(o.points(0), [(80, 150), (190, 180), (300, 210)]);
    assert_eq!(o.paths.borrow().point, Some(1), "the new point is selected");

    // A press on the line that moves adds the point and takes it along: one gesture.
    o.edits.set(0);
    let on_line = o.at(135.0, 165.0);
    o.drag(on_line, on_line + Vec2::new(0.0, -40.0));
    assert_eq!(o.points(0), [(80, 150), (135, 125), (190, 180), (300, 210)]);

    o.fixture.hold(Modifiers::ALT);
    o.click(o.at(135.0, 125.0));
    assert_eq!(o.points(0), [(80, 150), (190, 180), (300, 210)], "Alt-click removes the point");
    o.click(o.at(190.0, 180.0));
    o.click(o.at(80.0, 150.0));
    o.fixture.hold(Modifiers::NONE);
    assert_eq!(o.points(0), [(80, 150), (300, 210)], "a path keeps two points");
}

/// A press on another path selects it and moves nothing; Delete removes the selected path, and the last one too.
/// Escape during a drag puts the point back.
#[trial]
fn blur_paths_select_delete_and_cancel() {
    let mut start = straight();
    start.paths.push(BlurPath::new(vec![[0.2, 0.2], [0.8, 0.2]], 20.0, 0.0));
    let mut o = overlay(start);
    assert_eq!(o.paths.borrow().selected, Some(0));
    // The other path's line: selecting it adds no point to it.
    o.click(o.at(200.0, 60.0));
    assert_eq!(o.paths.borrow().selected, Some(1));
    assert_eq!(o.points(1), [(80, 60), (320, 60)]);

    let end = o.at(320.0, 60.0);
    o.press(end);
    o.move_to(end + Vec2::new(0.0, 50.0));
    assert_eq!(o.points(1), [(80, 60), (320, 110)], "the drag shows");
    o.fixture.key(Key::Escape, Modifiers::NONE);
    o.release(end + Vec2::new(0.0, 50.0));
    assert_eq!(o.points(1), [(80, 60), (320, 60)], "Escape puts the point back");

    // A click on a point focuses it; Delete removes its path, then the last one.
    o.click(end);
    o.fixture.key(Key::Delete, Modifiers::NONE).settle();
    assert_eq!((o.paths.borrow().paths.len(), o.paths.borrow().selected), (1, Some(0)));
    assert_eq!(o.points(0), [(80, 150), (320, 150)], "the other path stays");
    o.fixture.key(Key::Backspace, Modifiers::NONE).settle();
    assert_eq!((o.paths.borrow().paths.len(), o.paths.borrow().selected), (0, None), "no path is left");
    // With none left a drag draws one again.
    o.drag(o.at(50.0, 50.0), o.at(150.0, 80.0));
    assert_eq!(o.points(0), [(50, 50), (150, 80)]);
}

/// The points are keyboard parts named by path and number: Page Down goes on to the next point, also into the next
/// path, which selects it; the arrows move it a pixel, ten with Shift. A press with Cmd (Ctrl) held is the host's.
#[trial]
fn blur_paths_keys_reach_and_move_every_point() {
    let mut start = straight();
    start.paths.push(BlurPath::new(vec![[0.2, 0.2], [0.8, 0.2]], 20.0, 0.0));
    let mut o = overlay(start);
    let nodes = o.fixture.by_role(Role::GRAPHICS_OBJECT);
    assert_eq!(nodes.len(), 4, "a node for each point");
    assert!(o.fixture.by_label("Path 2, point 1 of 2").is_some(), "a point is named by its path and its number");

    o.click(o.at(320.0, 150.0));
    o.fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    o.fixture.key(Key::ArrowLeft, Modifiers::SHIFT).settle();
    assert_eq!(o.points(0), [(80, 150), (310, 151)]);
    o.fixture.key(Key::PageDown, Modifiers::NONE).settle();
    assert_eq!((o.paths.borrow().selected, o.paths.borrow().point), (Some(1), Some(0)), "the focus selects the next path's first point");
    o.fixture.key(Key::ArrowUp, Modifiers::SHIFT).settle();
    assert_eq!(o.points(1), [(80, 50), (320, 60)]);

    let empty = o.at(200.0, 250.0);
    o.fixture.hold(Modifiers::COMMAND);
    o.drag(empty, empty + Vec2::new(60.0, 0.0));
    o.fixture.hold(Modifiers::NONE);
    assert_eq!(o.paths.borrow().paths.len(), 2, "no path drawn");
    assert_eq!(*o.ignored.borrow(), [empty], "the press is reported for the host");
}

/// The commands are the keyboard path to what the pointer does: a path across the middle, a point in the middle of the
/// line after the selected point, and the selected point removed while the path has more than two.
#[trial]
fn blur_paths_commands_add_and_remove() {
    let mut paths = BlurPaths::empty(CANVAS);
    assert!(
        !BlurPathsCommand::AddPoint.apply(&mut paths)
            && !BlurPathsCommand::DeletePoint.apply(&mut paths)
            && !BlurPathsCommand::DeletePath.apply(&mut paths)
    );
    assert!(BlurPathsCommand::AddPath.apply(&mut paths));
    assert_eq!((paths.paths[0].points.clone(), paths.selected, paths.point), (vec![[0.2, 0.5], [0.8, 0.5]], Some(0), Some(1)));
    // After the end point there is no line: the point goes into the last one.
    assert!(BlurPathsCommand::AddPoint.apply(&mut paths));
    assert_eq!((paths.paths[0].points.clone(), paths.point), (vec![[0.2, 0.5], [0.5, 0.5], [0.8, 0.5]], Some(1)));
    assert!(BlurPathsCommand::DeletePoint.apply(&mut paths));
    assert_eq!(paths.paths[0].points, [[0.2, 0.5], [0.8, 0.5]]);
    paths.point = Some(0);
    assert!(!BlurPathsCommand::DeletePoint.apply(&mut paths), "a path keeps two points");
    assert!(BlurPathsCommand::DeletePath.apply(&mut paths) && paths.paths.is_empty());
}
