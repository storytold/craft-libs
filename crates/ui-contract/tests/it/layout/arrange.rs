//! `arrange` with output slots (vp.C8): a child's typed output, or a container body's result, reaches the caller
//! after `arrange` returns.

use craft_behavior::Arrangement;
use craft_ui::contract::{BodyCx, ContainerProps, Scroll, Show as _, Sizing};
use craft_ui::layout::{Placed, arrange};
use craft_ui::testing::layout::{Block, in_region};
use craft_ui::testing::pointer::click;
use craft_ui::testing::{Frames, trial};
use craft_ui_test_kit::body::Slab;
use craft_ui_test_kit::contract::{Panel, Probe, Seen};
use egui::{Rect, Response, Ui, Vec2, pos2, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const ROOM: Rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(400.0, 200.0));

/// Children left to right at their measured sizes, a few points apart.
struct Row;

impl Arrangement for Row {
    fn place(&self, room: Rect, sizes: &[Vec2], out: &mut Vec<Rect>) -> Vec2 {
        let mut x = room.min.x;
        let mut height = 0.0_f32;
        for size in sizes {
            out.push(Rect::from_min_size(pos2(x, room.min.y), *size));
            x += size.x + 8.0;
            height = height.max(size.y);
        }
        vec2((x - room.min.x).max(0.0), height)
    }
}

/// Children one under another from the room's top, each as wide as the room; a child taller than the room left takes
/// what it takes shown in that room when that fits, and is not shown otherwise.
struct Column;

impl Arrangement for Column {
    fn place(&self, room: Rect, sizes: &[Vec2], out: &mut Vec<Rect>) -> Vec2 {
        self.place_fitting(room, sizes, &mut |at: usize, _: Vec2| sizes[at], out)
    }

    fn place_fitting(&self, room: Rect, sizes: &[Vec2], fit: &mut dyn FnMut(usize, Vec2) -> Vec2, out: &mut Vec<Rect>) -> Vec2 {
        let mut y = room.min.y;
        for (at, size) in sizes.iter().enumerate() {
            let left = room.max.y - y;
            let size = if size.y <= left { *size } else { fit(at, vec2(room.width(), left)) };
            if size.y > left {
                out.push(Rect::from_min_size(pos2(room.min.x, y), Vec2::ZERO));
                continue;
            }
            out.push(Rect::from_min_size(pos2(room.min.x, y), vec2(room.width(), size.y)));
            y += size.y;
        }
        room.size()
    }
}

/// A container that fills and scrolls, taller than the room an arrangement has left for it, takes that room and
/// scrolls its content there, where a container of the same content that does not scroll is too tall to show.
#[trial]
fn a_scrolling_child_taller_than_the_room_left_takes_that_room_and_scrolls() {
    let (first, last) = (Rc::new(RefCell::new(Seen::default())), Rc::new(RefCell::new(Seen::default())));
    let rects = RefCell::new(Vec::<Rect>::new());
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, ROOM, |ui| {
            // Content three times the room's height between two probes.
            let tall = |first: Rc<RefCell<Seen>>, last: Rc<RefCell<Seen>>| {
                move |ui: &mut Ui, _: &mut BodyCx<'_>| {
                    let _ = Probe::new(&first).show(ui);
                    let _ = Block::new(vec2(100.0, ROOM.height() * 3.0)).show(ui);
                    let _ = Probe::new(&last).show(ui);
                }
            };
            let scrolling = Slab::new(ContainerProps::new().sizing(Sizing::Fill).scroll(Scroll::vertical()));
            let plain = Slab::new(ContainerProps::new());
            let mut children = [
                Placed::new("above", Block::new(vec2(100.0, 40.0))),
                Placed::container("plain", plain, tall(Rc::new(RefCell::default()), Rc::new(RefCell::default()))),
                Placed::container("scrolling", scrolling, tall(Rc::clone(&first), Rc::clone(&last))),
            ];
            arrange(ui, &Column, &mut children);
            *rects.borrow_mut() = children.iter().map(|child| child.response().map_or(Rect::NOTHING, |response| response.rect)).collect();
        });
    };
    frames.idle(3, &mut show);
    let rects = rects.borrow();
    let (above, plain, scrolling) = (rects[0], rects[1], rects[2]);
    assert!(scrolling.height() > 0.0 && ROOM.contains_rect(scrolling), "the scrolling child shows inside the room: {scrolling:?}");
    assert!(scrolling.top() >= above.bottom(), "it takes the room under the child above: {scrolling:?} under {above:?}");
    assert!(first.borrow().rect.top() >= scrolling.top(), "its content starts in it: {:?} in {scrolling:?}", first.borrow().rect);
    assert!(last.borrow().rect.top() > scrolling.bottom(), "the rest of its content lies past its view, to scroll to: {:?}", last.borrow().rect);
    assert!(!plain.is_positive(), "a child too tall that does not scroll is not shown: {plain:?}");
}

#[trial]
fn a_child_placed_with_an_output_reports_it_after_arrange_and_a_plain_child_keeps_only_its_response() {
    let (button, neighbour) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()));
    // Passes whose slot held the button's response, those whose response clicked, and those with an empty slot.
    let (filled, clicked, empty) = (Cell::new(0_u32), Cell::new(0_u32), Cell::new(0_u32));
    let neighbour_rect = Cell::new(None::<Rect>);
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, ROOM, |ui| {
            let mut out: Option<Response> = None;
            let mut children = [Placed::with_output("button", Probe::new(&button), &mut out), Placed::new("neighbour", Probe::new(&neighbour))];
            arrange(ui, &Row, &mut children);
            neighbour_rect.set(children[1].response().map(|response| response.rect));
            drop(children);
            match out {
                Some(response) => {
                    filled.set(filled.get() + 1);
                    clicked.set(clicked.get() + u32::from(response.clicked()));
                }
                None => empty.set(empty.get() + 1),
            }
        });
    };
    frames.idle(3, &mut show);
    assert!(filled.get() > 0 && empty.get() == 0, "every arrange fills the slot of a shown child");
    assert_eq!(clicked.get(), 0, "no click before the press");
    let before = neighbour_rect.get().expect("the plain neighbour reports its response");

    let at = button.borrow().rect.center();
    click(&mut frames, at, &mut show);
    let activations = button.borrow().activations;
    assert!(activations > 0, "the click activates the button");
    assert_eq!(clicked.get(), activations, "each pass that activated the button reports the click through the slot");
    assert_eq!(empty.get(), 0, "the slot is filled in every pass");

    assert_eq!(neighbour.borrow().activations, 0, "the neighbour is not clicked");
    let after = neighbour_rect.get().expect("the plain neighbour reports its response");
    assert_eq!(before, after, "the neighbour keeps its place");
    assert!(after.min.x >= button.borrow().rect.max.x, "the neighbour sits after the button");
}

#[trial]
fn a_container_placed_with_an_output_reports_its_bodys_result_from_the_real_run_only() {
    let inner = Rc::new(RefCell::new(Seen::default()));
    let neighbour = RefCell::new(Seen::default());
    // The slot after each pass's `arrange`.
    let reports = RefCell::new(Vec::<Option<u32>>::new());
    let (panel_rect, neighbour_rect) = (Cell::new(Rect::NOTHING), Cell::new(Rect::NOTHING));
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, ROOM, |ui| {
            let mut out: Option<u32> = None;
            let seen = Rc::clone(&inner);
            // The body owns its copy of the record; it reports the click count in the pass of a click only.
            let panel = Placed::container_with_output(
                "panel",
                Panel::new(),
                move |ui: &mut Ui, _: &mut BodyCx<'_>| {
                    let clicked = Probe::new(&seen).show(ui).clicked();
                    clicked.then(|| seen.borrow().activations)
                },
                &mut out,
            );
            let mut children = [panel, Placed::new("neighbour", Probe::new(&neighbour))];
            arrange(ui, &Row, &mut children);
            panel_rect.set(children[0].response().map_or(Rect::NOTHING, |response| response.rect));
            neighbour_rect.set(children[1].response().map_or(Rect::NOTHING, |response| response.rect));
            drop(children);
            reports.borrow_mut().push(out);
        });
    };
    frames.idle(3, &mut show);
    assert!(reports.borrow().iter().all(Option::is_none), "no result before a click");
    let probe = inner.borrow().rect;
    let panel = panel_rect.get();
    assert!(panel.contains_rect(probe), "the panel's measured size holds its body: {panel:?} around {probe:?}");
    assert!(panel.width() < ROOM.width(), "the panel takes its measured width, not the room: {panel:?}");
    let neighbour_before = neighbour_rect.get();
    assert!(neighbour_before.min.x >= panel.max.x, "the neighbour sits after the panel");

    reports.borrow_mut().clear();
    click(&mut frames, probe.center(), &mut show);
    let activations = inner.borrow().activations;
    assert_eq!(activations, 1, "one click activates the panel's button once");
    let reported: Vec<u32> = reports.borrow().iter().flatten().copied().collect();
    assert_eq!(reported, vec![activations], "the slot holds the real run's result in the pass of the click only");
    assert_eq!(reports.borrow().last(), Some(&None), "a later pass without a click reports nothing");
    assert_eq!(neighbour_rect.get(), neighbour_before, "the plain neighbour keeps its place");
    assert_eq!(neighbour.borrow().activations, 0, "the neighbour is not clicked");
}
