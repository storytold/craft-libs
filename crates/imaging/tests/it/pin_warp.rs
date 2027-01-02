//! Puppet Warp: the session on a recording solver, the pins on a canvas and the options bar.

use craft_behavior::kurbo::{Point, Size};
use craft_behavior::{CancelReason, CanvasView, Cursor, CursorIcon, EditEvent, GestureId, Mixed};
use craft_imaging::ui::warp::pin::{
    Pin, PinDensity, PinEdit, PinMeshView, PinMode, PinSolver, PinWarp, PinWarpBar, PinWarpOptions, PinWarpSession, PinWarpSettings,
};
use craft_ui::canvas::Canvas;
use craft_ui::contract::{Bind, Role, Show as _, ShowContainer as _};
use craft_ui::testing::focus::{AccessActionKind, access_request_on};
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Key, Modifiers, Pos2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[derive(Debug, PartialEq)]
enum Call {
    Rebind(Vec<Pin>),
    Solve(Vec<Pin>),
    Remesh(PinWarpOptions),
}

/// A solver that records its calls over a mesh of two triangles.
#[derive(Default)]
struct Fake {
    calls: Vec<Call>,
    rest: Vec<Point>,
    deformed: Vec<Point>,
    triangles: Vec<[u32; 3]>,
    order: Vec<u32>,
}

impl PinSolver for Fake {
    fn rebind(&mut self, pins: &[Pin], _: &PinWarpOptions) {
        self.calls.push(Call::Rebind(pins.to_vec()));
    }
    fn solve(&mut self, pins: &[Pin], _: &PinWarpOptions) {
        self.calls.push(Call::Solve(pins.to_vec()));
    }
    fn remesh(&mut self, options: &PinWarpOptions) -> Result<(), String> {
        self.calls.push(Call::Remesh(*options));
        Ok(())
    }
    fn mesh(&self) -> PinMeshView<'_> {
        PinMeshView::new(&self.rest, &self.deformed, &self.triangles, &self.order)
    }
}

impl Fake {
    /// A rectangle mesh of two triangles from (40, 40) to (360, 260), undeformed.
    fn flat() -> Self {
        let rest = vec![Point::new(40.0, 40.0), Point::new(360.0, 40.0), Point::new(360.0, 260.0), Point::new(40.0, 260.0)];
        Fake { deformed: rest.clone(), rest, triangles: vec![[0, 1, 2], [0, 2, 3]], order: vec![0, 1], ..Fake::default() }
    }
}

fn pin(x: f64, y: f64) -> Pin {
    Pin::new(Point::new(x, y), Point::new(x, y))
}

fn session() -> PinWarpSession {
    PinWarpSession::new(&PinWarpSettings::default())
}

/// The app shows another pin in the bar: it selects the second pin, or it puts the pin `new` in the place of the first.
fn show_another_pin(held: &RefCell<PinWarpSession>, new: Option<Pin>) {
    let edit = match new {
        Some(new) => PinEdit::replace(held.borrow().pins(), vec![new, held.borrow().pins()[1]], "Pins"),
        None => PinEdit::Select(vec![1]),
    };
    held.borrow_mut().apply(edit, &mut Fake::flat()).expect("the session takes the other pin");
}

/// The app selects another pin while the Rotate list of the bar is open, or replaces the pin. Escape leaves the rotation of
/// the other pin alone.
#[trial]
fn escape_after_the_app_shows_another_pin_leaves_its_rotation() {
    for new in [None, Some(pin(300.0, 200.0))] {
        another_pin_keeps_its_rotation(new);
    }
}

fn another_pin_keeps_its_rotation(new: Option<Pin>) {
    let mut turned = pin(50.0, 50.0);
    turned.angle = Some(30.0);
    let mut start = PinWarpSession::from_pins(vec![turned, pin(200.0, 100.0)], &PinWarpSettings::default());
    start.apply(PinEdit::Select(vec![0]), &mut Fake::flat()).expect("the session selects the first pin");
    let held = Rc::new(RefCell::new(start));
    let shown = Rc::clone(&held);
    let mut fixture = Fixture::new(move |ui| {
        let out = PinWarpBar::new(&shown.borrow()).show(ui);
        for edit in out.edits {
            shown.borrow_mut().apply(edit, &mut Fake::flat()).expect("the session takes the edit");
        }
    });
    fixture.room(egui::Vec2::new(1600.0, 300.0));
    fixture.settle();
    let lists = fixture.by_role(Role::COMBO_BOX);
    let list = lists.into_iter().find(|list| fixture.tree().name_of(list.node).is_some_and(|name| name.starts_with("Rotate")));
    fixture.click(&list.expect("the Rotate list")).settle();
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    let angles = || held.borrow().pins().iter().map(|pin| pin.angle).collect::<Vec<_>>();
    assert_eq!(angles(), [None, None], "the arrow key applies Auto");
    show_another_pin(&held, new);
    fixture.settle();
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(angles(), [None, None], "the app replaces the pin with {new:?}");
}

/// The app selects another pin while the rotation of one is typed, or puts a pin with the typed rotation in its place. The
/// edit ends there, and the other pin keeps its rotation.
#[trial]
fn a_typed_rotation_ends_when_the_app_shows_another_pin() {
    let mut new = pin(300.0, 200.0);
    new.angle = Some(45.0);
    for new in [None, Some(new)] {
        typed_rotation_ends(new);
    }
}

fn typed_rotation_ends(new: Option<Pin>) {
    let (mut first, mut second) = (pin(50.0, 50.0), pin(200.0, 100.0));
    (first.angle, second.angle) = (Some(30.0), Some(90.0));
    let mut start = PinWarpSession::from_pins(vec![first, second], &PinWarpSettings::default());
    start.apply(PinEdit::Select(vec![0]), &mut Fake::flat()).expect("the session selects the first pin");
    let held = Rc::new(RefCell::new(start));
    let shown = Rc::clone(&held);
    let mut fixture = Fixture::new(move |ui| {
        let out = PinWarpBar::new(&shown.borrow()).show(ui);
        for edit in out.edits {
            shown.borrow_mut().apply(edit, &mut Fake::flat()).expect("the session takes the edit");
        }
    });
    fixture.room(egui::Vec2::new(1600.0, 300.0));
    fixture.settle();
    let fields = fixture.by_role(Role::SPIN_BUTTON);
    let field = fields.into_iter().find(|field| fixture.tree().name_of(field.node).is_some_and(|name| name.starts_with("Rotation")));
    fixture.click(&field.expect("the Rotation field")).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("45").settle();
    assert_eq!(held.borrow().pins()[0].angle, Some(45.0), "the typed rotation shows at once");
    show_another_pin(&held, new);
    fixture.settle();
    assert!(!held.borrow().dragging(), "the edit has ended");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    let angles = held.borrow().pins().iter().map(|pin| pin.angle).collect::<Vec<_>>();
    assert_eq!(angles, [Some(45.0), Some(90.0)], "the app replaces the pin with {new:?}");
}

/// Two controls of the bar change something in the same pass: one by a request of assistive technology, and the open list by
/// Escape. Both changes stay, for the options and for the selected pin.
#[trial]
fn two_controls_of_the_bar_used_in_one_pass_both_apply() {
    let mut turned = pin(50.0, 50.0);
    turned.angle = Some(30.0);
    let (normal, more, angle) = (PinDensity::Normal, PinDensity::More, Some(30.0));
    let (mode, forward) = ((Role::COMBO_BOX, "Mode"), (Role::BUTTON, "Bring the selected pin forward"));
    for (list, key, applied, other, request, end) in [
        ("Density", Key::ArrowDown, (PinMode::Normal, more, 0, angle), mode, AccessActionKind::Decrement, (PinMode::Rigid, normal, 0, angle)),
        ("Rotate", Key::ArrowUp, (PinMode::Normal, normal, 0, None), forward, AccessActionKind::Click, (PinMode::Normal, normal, 1, angle)),
    ] {
        let mut start = PinWarpSession::from_pins(vec![turned], &PinWarpSettings::default());
        start.apply(PinEdit::Select(vec![0]), &mut Fake::flat()).expect("the session selects the pin");
        let held = Rc::new(RefCell::new(start));
        let shown = Rc::clone(&held);
        let mut fixture = Fixture::new(move |ui| {
            let out = PinWarpBar::new(&shown.borrow()).show(ui);
            for edit in out.edits {
                shown.borrow_mut().apply(edit, &mut Fake::flat()).expect("the session takes the edit");
            }
        });
        fixture.room(egui::Vec2::new(1600.0, 300.0));
        fixture.settle();
        let named = |fixture: &Fixture, (role, name): (Role, &str)| {
            let mut controls = fixture.by_role(role).into_iter();
            let found = controls.find(|control| fixture.tree().name_of(control.node).is_some_and(|text| text.starts_with(name)));
            found.unwrap_or_else(|| panic!("a control named {name}"))
        };
        let state = || {
            let session = held.borrow();
            (session.options().mode, session.options().density, session.pins()[0].depth, session.pins()[0].angle)
        };
        assert_eq!(state(), (PinMode::Normal, normal, 0, angle), "{list}: the start");
        let open = named(&fixture, (Role::COMBO_BOX, list));
        fixture.click(&open).settle();
        fixture.key(key, Modifiers::NONE).settle();
        assert_eq!(state(), applied, "{list}: the arrow key applies an entry");
        let control = named(&fixture, other);
        fixture.frame(vec![access_request_on(request, &control), key_press(Key::Escape, Modifiers::NONE)]).settle();
        assert_eq!(state(), end, "{} with Escape in the {list} list", other.1);
    }
}

/// A canceled gesture leaves the pins only when the app changed them since. An Undo that ends the gesture, which gives no
/// value from before either, puts back the pins that the gesture began on. A cancel that gives pins puts those back: they
/// hold what the app changed beside the edited number.
#[trial]
fn a_canceled_gesture_keeps_the_pins_only_after_a_change_by_the_app() {
    let (start, dragged) = (vec![pin(50.0, 50.0)], vec![pin(80.0, 60.0)]);
    let newer = vec![pin(50.0, 50.0), pin(200.0, 100.0)];
    let cases = [
        (CancelReason::HostChanged, None, &dragged),
        (CancelReason::UndoDuringGesture, None, &start),
        (CancelReason::Escape, Some(Mixed::Same(start.clone())), &start),
        (CancelReason::Escape, Some(Mixed::Same(newer.clone())), &newer),
    ];
    for (reason, before, left) in cases {
        let case = format!("{reason:?} to {before:?}");
        let (mut solver, id) = (Fake::flat(), GestureId::new(1));
        let mut session = PinWarpSession::from_pins(start.clone(), &PinWarpSettings::default());
        let events = [
            EditEvent::begin(id, Mixed::Same(start.clone()), "Move Pin".into(), None),
            EditEvent::update(id, dragged.clone()),
            EditEvent::cancel(id, reason, before),
        ];
        for event in events {
            session.apply(PinEdit::Pins(event), &mut solver).expect("the session takes the event");
        }
        assert_eq!(session.pins(), left.as_slice(), "{case}");
    }
}

fn set(s: &mut PinWarpSession, f: &mut Fake, pins: Vec<Pin>) {
    let edit = PinEdit::replace(s.pins(), pins, "Pins");
    s.apply(edit, f).unwrap();
}

#[trial]
fn a_click_on_the_mesh_places_a_pin_at_the_rest_position_under_it() {
    let rest = [Point::new(0.0, 0.0), Point::new(10.0, 0.0), Point::new(0.0, 10.0)];
    // The deformed triangle is the rest one shifted by (100, 0) and drawn twice: the later entry of the order is on
    // top and wins.
    let deformed = [Point::new(100.0, 0.0), Point::new(110.0, 0.0), Point::new(100.0, 10.0)];
    let rest2 = [Point::new(50.0, 50.0), Point::new(60.0, 50.0), Point::new(50.0, 60.0)];
    let rest_all = [rest, rest2].concat();
    let deformed_all = [deformed, deformed].concat();
    let triangles = [[0, 1, 2], [3, 4, 5]];
    let view = |order: &'static [u32]| PinMeshView::new(&rest_all, &deformed_all, &triangles, order);
    let under = Point::new(102.0, 3.0);
    let top_last = view(&[0, 1]).rest_of(under).unwrap();
    assert!((top_last.x - 52.0).abs() < 1e-9 && (top_last.y - 53.0).abs() < 1e-9);
    let top_first = view(&[1, 0]).rest_of(under).unwrap();
    assert!((top_first.x - 2.0).abs() < 1e-9 && (top_first.y - 3.0).abs() < 1e-9);
    assert_eq!(view(&[0, 1]).rest_of(Point::new(0.0, 0.0)), None, "off the mesh");
}

#[trial]
fn alt_click_deletes_a_pin_as_one_step() {
    let (mut s, mut f) = (session(), Fake::default());
    let pins = vec![pin(1.0, 1.0), pin(2.0, 2.0), pin(3.0, 3.0)];
    set(&mut s, &mut f, pins.clone());
    s.apply(PinEdit::Select(vec![0, 2, 9]), &mut f).unwrap();
    assert_eq!(s.selected(), &[0, 2], "out-of-range indices are dropped");
    f.calls.clear();
    set(&mut s, &mut f, vec![pins[0], pins[2]]);
    assert_eq!(f.calls.len(), 1);
    assert!(matches!(f.calls[0], Call::Rebind(_)));
    assert_eq!(s.selected(), &[0, 1]);
    set(&mut s, &mut f, vec![pins[2]]);
    assert_eq!(s.selected(), &[0], "pin 0 was deleted and pin 2 slid down");
    assert!(s.undo(&mut f));
    assert_eq!(s.pins().len(), 2);
}

#[trial]
fn turn_at_reads_the_rotation_of_the_triangle_under_a_rest_point() {
    let rest = vec![Point::new(0.0, 0.0), Point::new(100.0, 0.0), Point::new(0.0, 100.0)];
    let (sin, cos) = 25f64.to_radians().sin_cos();
    // Stretched 2 x along x, then rotated 25 degrees.
    let deformed: Vec<Point> = rest.iter().map(|p| Point::new(2.0 * p.x * cos - p.y * sin, 2.0 * p.x * sin + p.y * cos)).collect();
    let fake = Fake { rest, deformed, triangles: vec![[0, 1, 2]], order: vec![0], ..Fake::default() };
    let turn = fake.mesh().turn_at(Point::new(20.0, 20.0)).expect("on the mesh");
    assert!((turn - 25.0).abs() < 1e-9, "{turn}");
    assert!(fake.mesh().turn_at(Point::new(90.0, 90.0)).is_none());
}

/// What one pass reported about the pin edit.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Seen {
    Begin,
    Commit,
    Cancel,
    Set,
}

struct State {
    session: PinWarpSession,
    solver: Fake,
    seen: Vec<Seen>,
}

struct Harness {
    fixture: Fixture,
    state: Rc<RefCell<State>>,
    view: Rc<Cell<Option<CanvasView>>>,
}

fn harness(pins: Vec<Pin>, selected: Vec<usize>) -> Harness {
    build(pins, selected, false)
}

/// A harness whose canvas shows a document and keeps the view it reports, so page keys and reveals move it.
fn panning_harness(pins: Vec<Pin>) -> Harness {
    build(pins, Vec::new(), true)
}

fn build(pins: Vec<Pin>, selected: Vec<usize>, pans: bool) -> Harness {
    let mut solver = Fake::flat();
    let mut session = PinWarpSession::from_pins(pins, &PinWarpSettings::default());
    session.apply(PinEdit::Select(selected), &mut solver).expect("selects");
    let state = Rc::new(RefCell::new(State { session, solver, seen: Vec::new() }));
    let view = Rc::new(Cell::new(None));
    let (shown_state, shown_view) = (Rc::clone(&state), Rc::clone(&view));
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let canvas_view = match shown_view.get().filter(|_: &CanvasView| pans) {
            Some(mut panned) => {
                panned.rect = room;
                panned
            }
            None => CanvasView::new(room, Point::new(f64::from(room.width()) / 2.0, f64::from(room.height()) / 2.0), 1.0),
        };
        shown_view.set(Some(canvas_view));
        let output = {
            let held = shown_state.borrow();
            let canvas = Canvas::new("Document").view(canvas_view);
            let canvas = if pans { canvas.document(Size::new(4000.0, 4000.0)) } else { canvas };
            let shown = canvas.show(ui, |ui, body| {
                PinWarp::new("Pins", Bind::given(held.session.pins().to_vec()), held.solver.mesh())
                    .selected_pins(held.session.selected())
                    .show_mesh(true)
                    .show_at(ui, body.rect)
            });
            if pans {
                shown_view.set(Some(shown.output.view.unwrap_or(canvas_view)));
            }
            shown.inner
        };
        let Some(output) = output else { return };
        let mut held = shown_state.borrow_mut();
        let State { session, solver, seen } = &mut *held;
        for edit in output.edits() {
            if let PinEdit::Pins(event) = &edit {
                match event {
                    EditEvent::Begin { .. } => seen.push(Seen::Begin),
                    EditEvent::Commit { .. } => seen.push(Seen::Commit),
                    EditEvent::Cancel { .. } => seen.push(Seen::Cancel),
                    EditEvent::Set { .. } => seen.push(Seen::Set),
                    _ => {}
                }
            }
            session.apply(edit, solver).expect("applies");
        }
    });
    fixture.settle();
    Harness { fixture, state, view }
}

impl Harness {
    fn at(&self, x: f64, y: f64) -> Pos2 {
        self.view.get().expect("shown").to_screen(Point::new(x, y))
    }

    /// Presses at `from`, moves to `to` in two steps and releases, with `mods` held.
    fn drag(&mut self, from: (f64, f64), to: (f64, f64), mods: Modifiers) {
        let (a, b) = (self.at(from.0, from.1), self.at(to.0, to.1));
        self.fixture.hold(mods);
        self.fixture.frame(vec![pointer::moved(a)]);
        self.fixture.frame(vec![pointer::press(a)]);
        self.fixture.frame(vec![pointer::moved(a.lerp(b, 0.5))]);
        self.fixture.frame(vec![pointer::moved(b)]);
        self.fixture.frame(vec![pointer::release(b)]);
        self.fixture.frame(Vec::new());
        self.fixture.hold(Modifiers::NONE);
    }

    fn seen(&self) -> Vec<Seen> {
        self.state.borrow().seen.clone()
    }
}

/// The radius of the ring a pin's fixed rotation is set on, from the tokens.
fn turn_ring() -> f64 {
    f64::from(craft_ui::testing::style::tokens(craft_theme::Mode::Light, craft_theme::Contrast::Standard).size.handle.ring)
}

/// How far inside or outside the turn ring a press is placed.
const RING_MARGIN: f64 = 1.0;

#[trial]
fn alt_drag_near_a_selected_pin_turns_it_and_fixes_its_rotation() {
    let ring = turn_ring();
    let (centre, release) = (Point::new(200.0, 150.0), Point::new(200.0, 190.0));
    let press = Point::new(centre.x + ring - RING_MARGIN, centre.y);
    // The turn is the angle the drag sweeps around the pin, from the press to the release.
    let swept = ((release.y - centre.y).atan2(release.x - centre.x) - (press.y - centre.y).atan2(press.x - centre.x)).to_degrees();
    let mut h = harness(vec![pin(centre.x, centre.y)], vec![0]);
    h.drag((press.x, press.y), (release.x, release.y), Modifiers::ALT);
    let turned = h.state.borrow().session.pins()[0];
    assert!((turned.angle.expect("fixed") - swept).abs() < 1e-9, "{:?} vs {swept}", turned.angle);
    assert_eq!(turned.at, centre, "the pin stays where it is");
    assert_eq!(h.seen(), [Seen::Begin, Seen::Commit]);

    h.state.borrow_mut().seen.clear();
    h.drag((centre.x + ring + RING_MARGIN, centre.y), (release.x, release.y), Modifiers::ALT);
    assert!(h.seen().is_empty(), "just outside the turn ring the press turns nothing: {:?}", h.seen());

    h.drag((300.0, 150.0), (300.0, 190.0), Modifiers::ALT);
    assert!(h.seen().is_empty(), "far from the pin the press turns nothing: {:?}", h.seen());
}

#[trial]
fn alt_held_over_a_pin_shows_the_not_allowed_cursor_its_press_deletes() {
    let mut h = harness(vec![pin(200.0, 150.0)], Vec::new());
    let cursor = |h: &Harness| craft_ui::runtime::cursor::current(h.fixture.ctx());
    let over = h.at(200.0, 150.0);
    h.fixture.frame(vec![pointer::moved(over)]);
    h.fixture.frame(Vec::new());
    assert_eq!(cursor(&h), Some(Cursor::System(CursorIcon::Move)));
    h.fixture.hold(Modifiers::ALT);
    h.fixture.frame(Vec::new());
    h.fixture.frame(Vec::new());
    assert_eq!(cursor(&h), Some(Cursor::System(CursorIcon::NotAllowed)), "Alt pressed with the pointer still");
    h.fixture.hold(Modifiers::NONE);
    h.fixture.frame(Vec::new());
    h.fixture.frame(Vec::new());
    assert_eq!(cursor(&h), Some(Cursor::System(CursorIcon::Move)));
}

#[trial]
fn page_down_steps_to_the_next_pin_and_with_cmd_or_ctrl_leaves_it_to_the_canvas() {
    let mut h = panning_harness(vec![pin(150.0, 150.0), pin(250.0, 150.0)]);
    let first = h.at(150.0, 150.0);
    h.fixture.frame(vec![pointer::moved(first)]);
    h.fixture.frame(vec![pointer::press(first)]);
    h.fixture.frame(vec![pointer::release(first)]);
    h.fixture.frame(Vec::new());
    let on_first = h.fixture.focused_stop();
    assert!(on_first.is_some_and(|(_, part)| part.is_some()), "a click focuses the pin");
    let before = h.view.get().expect("shown");
    h.fixture.key(egui::Key::PageDown, Modifiers::COMMAND).settle();
    assert_eq!(h.fixture.focused_stop(), on_first, "Cmd or Ctrl with Page Down is no step");
    let sideways = h.view.get().expect("shown");
    assert!(sideways.center.x > before.center.x && sideways.center.y == before.center.y, "the canvas scrolls sideways");
    let second = Point::new(250.0, 150.0);
    assert!(!sideways.rect.contains(sideways.to_screen(second)), "the page moved the pins out of view");
    h.fixture.key(egui::Key::PageDown, Modifiers::NONE).settle();
    assert_ne!(h.fixture.focused_stop(), on_first, "Page Down steps to the next pin");
    let back = h.view.get().expect("shown");
    assert!(back.rect.contains(back.to_screen(second)), "the pin focus arrived at shows");
}

#[trial]
fn a_delete_during_a_pin_drag_ends_the_drag_as_one_step_and_the_next_press_starts_a_fresh_drag() {
    let original = vec![pin(100.0, 100.0), pin(200.0, 100.0)];
    let mut h = harness(original.clone(), Vec::new());
    let (a, b) = (h.at(100.0, 100.0), h.at(100.0, 130.0));
    h.fixture.frame(vec![pointer::moved(a)]);
    h.fixture.frame(vec![pointer::press(a)]);
    h.fixture.frame(vec![pointer::moved(a.lerp(b, 0.5))]);
    h.fixture.frame(vec![pointer::moved(b)]);
    h.fixture.key(egui::Key::Delete, Modifiers::NONE);
    // The pointer keeps moving and releases after the delete: neither is the pin's drag any more.
    let away = h.at(300.0, 200.0);
    h.fixture.frame(vec![pointer::moved(away)]);
    h.fixture.frame(vec![pointer::release(away)]);
    h.fixture.frame(Vec::new());
    assert_eq!(h.seen(), [Seen::Begin, Seen::Commit, Seen::Set], "the drag commits, then the delete is its own edit");
    {
        let mut held = h.state.borrow_mut();
        let State { session, solver, .. } = &mut *held;
        assert_eq!(session.pins(), &original[1..], "the dragged pin is the one deleted");
        assert!(session.undo(solver));
        assert_eq!(session.pins(), &[Pin::new(Point::new(100.0, 100.0), Point::new(100.0, 130.0)), original[1]], "the delete keeps the drag's move");
        assert!(session.undo(solver));
        assert_eq!(session.pins(), &original[..], "the drag is one step");
        assert!(!session.can_undo());
        assert!(session.redo(solver) && session.redo(solver));
    }

    // The next press drags only the pin under it.
    h.state.borrow_mut().seen.clear();
    h.drag((200.0, 100.0), (200.0, 125.0), Modifiers::NONE);
    let moved = h.state.borrow().session.pins()[0];
    assert!(moved.at.distance(Point::new(200.0, 125.0)) < 1e-3, "{:?}", moved.at);
    assert_eq!(h.seen(), [Seen::Begin, Seen::Commit]);
}
