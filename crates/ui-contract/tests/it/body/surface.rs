//! The click on a container's own surface: it reports in the pass of its primary release.

use craft_behavior::Sense;
use craft_ui::contract::{
    Common, Component, Container, ContainerProps, Cx, Mount, Overlay, OverlayUi, Overlays as _, Props as _, Role, Show as _, ShowContainer as _,
    Sizing,
};
use craft_ui::style::{StyleCx, SurfaceKind};
use craft_ui::testing::input::key_press;
use craft_ui::testing::layout::Block;
use craft_ui::testing::{Fixture, Frames, pointer, trial};
use craft_ui_test_kit::contract::{Panel, PlainStyle, Probe, Seen};
use egui::{Key, Modifiers, Pos2, Rect, Response, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

const PROBE: Vec2 = Vec2::new(40.0, 40.0);
const BLOCK: Vec2 = Vec2::new(100.0, 60.0);

#[derive(Component)]
#[component(container, overlay)]
struct ClippedLayers {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    remaining: usize,
    clipped: bool,
    deep: bool,
    seen: Rc<RefCell<HashSet<egui::Id>>>,
}

const LIMIT: Rect = Rect::from_min_max(Pos2::new(80.0, 80.0), Pos2::new(280.0, 180.0));

impl ClippedLayers {
    fn new(remaining: usize, clipped: bool, deep: bool, seen: Rc<RefCell<HashSet<egui::Id>>>) -> Self {
        let overlay = Overlay::floating().placed(LIMIT).bounds(LIMIT).clip_to_bounds(clipped);
        Self {
            common: Common::new(),
            props: ContainerProps::new().mount(Mount::Layer(overlay)).sizing(Sizing::Content).surface(SurfaceKind::Popup),
            remaining,
            clipped,
            deep,
            seen,
        }
    }
}

impl Component for ClippedLayers {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: ClippedLayersStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        self.seen.borrow_mut().insert(cx.id);
        for child in 0..if self.deep { usize::from(self.remaining > 0) } else { self.remaining } {
            cx.popup("child").at(child).open(cx);
        }
    }

    fn overlay(&mut self, ui: &mut OverlayUi<'_>, cx: &mut Cx<'_, Self>) {
        for child in 0..if self.deep { usize::from(self.remaining > 0) } else { self.remaining } {
            let next = if self.deep { self.remaining - 1 } else { 0 };
            ui.show_container(cx.popup("child").at(child), Self::new(next, self.clipped, self.deep, self.seen.clone()), |ui, _| {
                Block::new(LIMIT.size()).show(ui);
            });
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for ClippedLayers {}

#[trial]
fn active_surface_limits_survive_recursive_overlays_and_clear_on_later_frames() {
    check_active_limits(false);
}

#[trial]
fn active_surface_limits_survive_deep_overlays_and_clear_on_later_frames() {
    check_active_limits(true);
}

fn check_active_limits(deep: bool) {
    let clipped = Rc::new(Cell::new(true));
    let showing = clipped.clone();
    let seen = Rc::new(RefCell::new(HashSet::new()));
    let showing_seen = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        showing_seen.borrow_mut().clear();
        ClippedLayers::new(32, showing.get(), deep, showing_seen.clone()).id_salt("layers").show(ui, |ui, _| {
            Block::new(LIMIT.size()).show(ui);
        });
    });
    fixture.room(Vec2::new(500.0, 400.0)).settle();
    if deep {
        for _ in 0..33 {
            fixture.frame(Vec::new());
        }
    }
    let visible = |fixture: &mut Fixture| {
        fixture
            .frame_clipped_shapes()
            .into_iter()
            .map(|(clip, shape)| shape.visual_bounding_rect().intersect(clip))
            .filter(|rect| rect.is_positive())
            .collect::<Vec<_>>()
    };
    let shown = visible(&mut fixture);
    assert_eq!(seen.borrow().len(), 33, "all layer hosts run before checking the painted surfaces");
    assert!(!shown.is_empty(), "the layers paint their surfaces");
    assert!(shown.iter().all(|rect| LIMIT.expand(0.5).contains_rect(*rect)), "every active layer stays inside its limit: {shown:?}");
    clipped.set(false);
    fixture.settle();
    assert!(
        visible(&mut fixture).iter().any(|rect| rect.bottom() > LIMIT.bottom() + 0.5),
        "unclipped layers cast their shadows outside the old limit"
    );
    clipped.set(true);
    fixture.settle();
    assert!(visible(&mut fixture).iter().all(|rect| LIMIT.expand(0.5).contains_rect(*rect)), "clipping applies again on later frames");
}

/// What the shown container leaves for the trial to read.
struct Shown {
    rect: Cell<Rect>,
    clicked: Cell<bool>,
    seen: RefCell<Seen>,
}

impl Default for Shown {
    fn default() -> Self {
        Shown { rect: Cell::new(Rect::ZERO), clicked: Cell::default(), seen: RefCell::default() }
    }
}

impl Shown {
    /// A panel that senses its surface, with a child that takes clicks above a block that senses nothing.
    fn show(&self, ui: &mut Ui) {
        let out = Panel::new().sense(Sense::SURFACE).show(ui, |ui, cx| {
            self.clicked.set(self.clicked.get() | cx.surface_clicked());
            Probe::new(&self.seen).size(PROBE).sense(Sense::CLICK).show(ui);
            Block::new(BLOCK).show(ui);
        });
        self.rect.set(out.output.rect);
    }
}

struct Rig {
    frames: Frames,
    shown: Shown,
}

impl Rig {
    fn new() -> Self {
        let mut rig = Rig { frames: Frames::new(), shown: Shown::default() };
        rig.frames.idle(3, |ui| rig.shown.show(ui));
        rig
    }

    /// Runs one frame with `events`; whether the container reported a click in it.
    fn frame(&mut self, events: Vec<egui::Event>) -> bool {
        self.shown.clicked.set(false);
        self.frames.frame(events, |ui| self.shown.show(ui));
        self.shown.clicked.get()
    }

    /// A point on the block, which senses nothing: the container's own surface.
    fn surface(&self) -> Pos2 {
        self.shown.rect.get().min + Vec2::new(20.0, PROBE.y + 30.0)
    }

    /// Moves to `at` and presses there; whether the press pass reported a click.
    fn press(&mut self, at: Pos2) -> bool {
        self.frame(vec![pointer::moved(at)]);
        self.frame(vec![pointer::press(at)])
    }
}

#[trial]
fn a_surface_click_reports_on_release_and_a_drag_a_cancel_or_a_release_elsewhere_report_none() {
    // A click reports in the release pass, not the press pass, and a click again reports again.
    let mut rig = Rig::new();
    let at = rig.surface();
    for _ in 0..2 {
        assert!(!rig.press(at), "the press pass reports no click");
        assert!(rig.frame(vec![pointer::release(at)]), "the release pass reports the click");
        assert!(!rig.frame(Vec::new()), "the next pass reports none");
        rig.frames.advance(1.0);
    }

    // A drag past the slop reports none.
    let mut rig = Rig::new();
    let at = rig.surface();
    rig.press(at);
    let far = at + Vec2::new(40.0, 0.0);
    rig.frame(vec![pointer::moved(far)]);
    assert!(!rig.frame(vec![pointer::release(far)]), "a drag is no click");

    // Escape cancels the press.
    let mut rig = Rig::new();
    let at = rig.surface();
    rig.press(at);
    rig.frame(vec![key_press(Key::Escape, Modifiers::NONE)]);
    assert!(!rig.frame(vec![pointer::release(at)]), "a cancelled press is no click");

    // With Cmd or Ctrl held too, as a tool borrowed with Cmd holds it through its drag.
    let mut rig = Rig::new();
    let at = rig.surface();
    rig.press(at);
    rig.frame(vec![key_press(Key::Escape, Modifiers::COMMAND)]);
    assert!(!rig.frame(vec![pointer::release(at)]), "a press cancelled by Cmd+Escape is no click");

    // A blur cancels it too.
    let mut rig = Rig::new();
    let at = rig.surface();
    rig.press(at);
    rig.frame(vec![pointer::window_blurred()]);
    assert!(!rig.frame(vec![pointer::release(at)]), "a blurred press is no click");

    // A release outside the rect, within the slop of the press, is no click.
    let mut rig = Rig::new();
    let corner = rig.shown.rect.get().max - Vec2::splat(0.5);
    rig.press(corner);
    let outside = corner + Vec2::splat(1.5);
    assert!(!rig.frame(vec![pointer::release(outside)]), "a release outside is no click");

    // A press a child takes is no surface click.
    let mut rig = Rig::new();
    let on_child = rig.shown.rect.get().min + Vec2::splat(20.0);
    rig.press(on_child);
    assert!(!rig.frame(vec![pointer::release(on_child)]), "a press the child took is no surface click");
}
