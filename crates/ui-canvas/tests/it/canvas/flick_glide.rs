//! Flick panning's glide after a Hand drag released while moving (photocraft#16007), against the reference application
//! measured with its GPU canvas and Enable Flick Panning on (its default): the view glides on in the drag's direction
//! and slows down, its speed halving about every 0.33 s; a 200 px flick in 40 ms (about 5000 px/s) glided about
//! 1823 px more and stopped after about 1.85 s, slower releases glide less (a release at about 625 px/s glided about
//! 251 px more). A rest before the release takes most of the glide away (0.1 s: about an eighth left; 0.3 s: none).
//! The Space Hand glides as far as the Hand tool; a Shift drag of the Hand tool (Scroll All Windows) does not glide.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::CanvasView;
use craft_behavior::kurbo::{Point, Size};
use craft_ui::canvas::{Canvas, CanvasTool, HandTool, Momentary, NavigationOptions, NoTool, ToolHost, ViewTarget, tool_pass};
use craft_ui::contract::ShowContainer as _;
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Key, Modifiers, Pos2, Rect, vec2};

/// A document far larger than any glide here, so no scroll limit ends one.
const DOCUMENT: Size = Size::new(200_000.0, 200_000.0);

/// The image area the reference application was measured in: about 1475 by 924 screen points.
const VIEW: Rect = Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1475.0, 924.0));

/// The step of one pass, in seconds: the clock step `Fixture::frame` takes on its own.
const FRAME: f64 = 1.0 / 60.0;

/// Passes the drag of a flick lasts.
const DRAG_FRAMES: usize = 12;

/// A canvas over [`DOCUMENT`] shown at [`VIEW`] at 100 %, its tool `tool`, and the momentary set `momentary` when the
/// Hand is the Space Hand.
struct Rig {
    fixture: Fixture,
    view: Rc<Cell<CanvasView>>,
}

impl Rig {
    fn new<T: CanvasTool + 'static>(tool: T, navigation: NavigationOptions, momentary: Option<Momentary>) -> Self {
        let tool = Rc::new(RefCell::new(tool));
        let set = Rc::new(RefCell::new(momentary));
        let start = CanvasView::new(VIEW, Point::new(DOCUMENT.width / 2.0, DOCUMENT.height / 2.0), 1.0);
        let view = Rc::new(Cell::new(start));
        let (shown_tool, shown_set, shown_view) = (Rc::clone(&tool), Rc::clone(&set), Rc::clone(&view));
        let mut fixture = Fixture::new(move |ui| {
            let current = shown_view.get();
            let mut reply = None;
            let target = ViewTarget::new(DOCUMENT);
            let shown = Canvas::new("Document").document(target).navigation(navigation).view(current).show_at(ui, VIEW, |ui, body| {
                if let Some(pass) = tool_pass(&body.env) {
                    let mut held = shown_set.borrow_mut();
                    let mut host = ToolHost::new();
                    if let Some(set) = held.as_mut() {
                        host = host.momentary(set);
                    }
                    reply = Some(host.run(ui, &pass, &mut *shown_tool.borrow_mut()));
                }
            });
            shown_view.set(reply.as_ref().and_then(|reply| reply.view).or(shown.output.view).unwrap_or(current));
        });
        fixture.room(VIEW.size()).settle();
        Rig { fixture, view }
    }

    /// The Hand tool with Flick Panning on.
    fn hand() -> Self {
        Self::new(HandTool::new(flick_on()), flick_on(), None)
    }

    /// The Space Hand over a tool that does nothing, with Flick Panning on.
    fn space_hand() -> Self {
        let mut rig = Self::new(NoTool, flick_on(), Some(Momentary::new(flick_on())));
        rig.fixture.frame(vec![pointer::moved(START)]);
        rig.fixture.frame(vec![key_press(Key::Space, Modifiers::NONE)]);
        rig
    }

    fn x(&self) -> f64 {
        self.view.get().center.x
    }

    /// A drag to the right at `speed` points per second for [`DRAG_FRAMES`] passes, a rest of `rest` passes with the
    /// button still down, and the release, all with `mods` held; then idle passes until the view stops. Returns the
    /// glide past the drag's end in screen points, and how long the view kept moving after the release in seconds.
    fn flick(&mut self, speed: f32, rest: usize, mods: Modifiers) -> (f64, f64) {
        self.fixture.hold(mods);
        self.fixture.frame(vec![pointer::moved(START)]);
        self.fixture.frame_held(vec![pointer::press(START)]);
        let step = speed * FRAME as f32;
        let mut at = START;
        for _ in 0..DRAG_FRAMES {
            at += vec2(step, 0.0);
            self.fixture.frame(vec![pointer::moved(at)]);
        }
        self.fixture.idle(rest);
        let dragged = self.x();
        self.fixture.frame_held(vec![pointer::release(at)]);
        self.fixture.hold(Modifiers::NONE);
        let (mut last, mut moved_for, mut frames) = (self.x(), 0.0, 0);
        while frames < 600 {
            frames += 1;
            self.fixture.frame(Vec::new());
            if self.x() != last {
                moved_for = frames as f64 * FRAME;
                last = self.x();
            } else if frames as f64 * FRAME > moved_for + 0.25 {
                break;
            }
        }
        // Dragging right moves the centre left.
        (dragged - self.x(), moved_for)
    }

    /// The glide's distance in each of two following spans of `span` seconds after a flick at `speed`.
    fn halves(&mut self, speed: f32, span: f64) -> (f64, f64) {
        self.fixture.frame(vec![pointer::moved(START)]);
        self.fixture.frame_held(vec![pointer::press(START)]);
        let mut at = START;
        for _ in 0..DRAG_FRAMES {
            at += vec2(speed * FRAME as f32, 0.0);
            self.fixture.frame(vec![pointer::moved(at)]);
        }
        self.fixture.frame(vec![pointer::release(at)]);
        let frames = (span / FRAME).round() as usize;
        let start = self.x();
        self.fixture.idle(frames);
        let middle = self.x();
        self.fixture.idle(frames);
        (start - middle, middle - self.x())
    }
}

/// Where each flick starts: the left of the image area, so a drag stays inside it.
const START: Pos2 = Pos2::new(60.0, 460.0);

/// The default navigation options, Flick Panning on as the reference application's default.
fn flick_on() -> NavigationOptions {
    let options = NavigationOptions::default();
    assert!(options.flick_panning, "Enable Flick Panning is on by default");
    options
}

/// A fast flick glides about as far and as long as the reference application's: about 1823 px past a 5000 px/s
/// release, the glide about the release speed times 0.35 to 0.5 s, stopping after about 1.85 s.
#[trial]
fn a_fast_flick_glides_about_as_far_and_as_long_as_the_reference() {
    let (glide, seconds) = Rig::hand().flick(5000.0, 0, Modifiers::NONE);
    assert!((0.35 * 5000.0..=0.5 * 5000.0).contains(&glide), "a 5000 pt/s release glides 0.35 to 0.5 s of its speed: {glide}");
    assert!((1.5..=2.2).contains(&seconds), "the glide stops after about 1.85 s: {seconds}");
}

/// The glide's speed halves about every 0.33 s: what it covers in one third of a second is about twice what it covers
/// in the next.
#[trial]
fn the_glide_s_speed_halves_about_every_third_of_a_second() {
    let (first, second) = Rig::hand().halves(5000.0, 0.33);
    assert!(second > 0.0, "the glide still runs after 0.33 s");
    let ratio = first / second;
    assert!((1.6..=2.5).contains(&ratio), "the speed halves about every 0.33 s: {first} then {second}, ratio {ratio}");
}

/// Slower releases glide less, and a slow one about as far as the reference application's: about 251 px past a
/// 625 px/s release.
#[trial]
fn a_slower_release_glides_less() {
    let glides: Vec<f64> = [625.0, 1250.0, 2500.0, 5000.0].map(|speed| Rig::hand().flick(speed, 0, Modifiers::NONE).0).to_vec();
    assert!(glides.windows(2).all(|pair| pair[0] < pair[1]), "a faster release glides further: {glides:?}");
    assert!((0.7 * 251.0..=1.3 * 251.0).contains(&glides[0]), "a 625 pt/s release glides about 251 points: {}", glides[0]);
}

/// A rest before the release takes most of the glide away: after 0.1 s some of it is left, after 0.3 s none.
#[trial]
fn a_rest_before_the_release_takes_the_glide_away() {
    let (moving, _) = Rig::hand().flick(5000.0, 0, Modifiers::NONE);
    let (short_rest, _) = Rig::hand().flick(5000.0, 6, Modifiers::NONE);
    let (long_rest, _) = Rig::hand().flick(5000.0, 18, Modifiers::NONE);
    assert!(short_rest > 0.0, "a 0.1 s rest still glides: {short_rest}");
    assert!(short_rest < moving / 4.0, "but much less than a release while moving: {short_rest} against {moving}");
    assert_eq!(long_rest, 0.0, "a 0.3 s rest does not glide");
}

/// The Space Hand glides as far as the Hand tool.
#[trial]
fn the_space_hand_glides_as_far_as_the_hand_tool() {
    let (hand, _) = Rig::hand().flick(2500.0, 0, Modifiers::NONE);
    let (space, _) = Rig::space_hand().flick(2500.0, 0, Modifiers::NONE);
    assert!(hand > 0.0, "the Hand tool glides: {hand}");
    assert!((space - hand).abs() <= hand * 0.05, "the Space Hand glides as far: {space} against {hand}");
}

/// A Shift drag of the Hand tool (Scroll All Windows) stops where it ended; without Shift the same drag glides.
#[trial]
fn a_shift_flick_of_the_hand_tool_does_not_glide() {
    let (plain, _) = Rig::hand().flick(5000.0, 0, Modifiers::NONE);
    let (shift, _) = Rig::hand().flick(5000.0, 0, Modifiers::SHIFT);
    assert!(plain > 0.0, "the same drag without Shift glides: {plain}");
    assert_eq!(shift, 0.0, "a Shift flick stops where the drag ended");
}

/// A press during the glide stops it where it is.
#[trial]
fn a_press_during_the_glide_stops_it() {
    let mut rig = Rig::hand();
    rig.fixture.frame(vec![pointer::moved(START)]);
    rig.fixture.frame(vec![pointer::press(START)]);
    let mut at = START;
    for _ in 0..DRAG_FRAMES {
        at += vec2(5000.0 * FRAME as f32, 0.0);
        rig.fixture.frame(vec![pointer::moved(at)]);
    }
    rig.fixture.frame(vec![pointer::release(at)]);
    rig.fixture.idle(9);
    let before = rig.x();
    rig.fixture.frame(vec![pointer::press(at)]);
    let pressed = rig.x();
    assert!(pressed < before, "precondition: the glide still ran 0.15 s after the release: {before} -> {pressed}");
    rig.fixture.idle(30);
    assert_eq!(rig.x(), pressed, "the press stopped the glide where it was");
}
