//! Room past the end of a scrolling body (`Scroll::past_end`): the last `Lazy` child can reach the view's start.

use craft_ui::contract::{ContainerProps, Lazy, PastEnd, Props as _, Scroll, Show as _, ShowContainer as _, scroll_extent};
use craft_ui::testing::layout::{Block, in_region, scroll_area};
use craft_ui::testing::{Frames, pointer, trial};
use craft_ui_test_kit::body::Slab;
use egui::{Pos2, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

const VIEW: Vec2 = Vec2::new(300.0, 200.0);
const ORIGIN: Pos2 = Pos2::new(10.0, 10.0);
const WIDTH: f32 = 100.0;
/// A child well under the view's height.
const SHORT: f32 = 50.0;
/// A child taller than the view.
const TALL: f32 = 2.0 * VIEW.y;
/// Positions that should coincide.
const SAME: f32 = 0.5;
/// One wheel step down, more than the whole content of any column here.
const WHEEL_DOWN: f32 = -4.0 * VIEW.y;
/// Frames a glide may take: two seconds at 60 Hz.
const GLIDE_FRAMES: usize = 120;

/// A vertical scroll body of `Lazy` children of `heights`, with `past_end`, that keeps where each child started in
/// the last real run that ran it.
struct Column {
    heights: Vec<f32>,
    past_end: PastEnd,
    /// The child the next frame asks to reveal.
    reveal: Cell<Option<usize>>,
    starts: RefCell<BTreeMap<usize, f32>>,
    view: Cell<Rect>,
    /// The height the body scrolls over, the room past its end with it.
    extent: Cell<f32>,
}

impl Column {
    fn new(heights: Vec<f32>, past_end: PastEnd) -> Self {
        Column {
            heights,
            past_end,
            reveal: Cell::new(None),
            starts: RefCell::new(BTreeMap::new()),
            view: Cell::new(Rect::NOTHING),
            extent: Cell::new(0.0),
        }
    }

    fn show(&self, ui: &mut Ui) {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            Slab::new(ContainerProps::new().scroll(Scroll::vertical().past_end(self.past_end))).id_salt("column").show(ui, |ui, cx| {
                self.view.set(cx.rect);
                let area = scroll_area(ui).expect("the body scrolls");
                self.extent.set(scroll_extent(ui.ctx(), area).y);
                for (at, &height) in self.heights.iter().enumerate() {
                    Lazy::new(at, height).reveal(self.reveal.get() == Some(at)).show(ui, |ui| {
                        let start = ui.max_rect().min.y;
                        Block::new(Vec2::new(WIDTH, height)).show(ui);
                        if !ui.is_sizing_pass() && !craft_ui::testing::is_measuring(ui.ctx()) {
                            self.starts.borrow_mut().insert(at, start);
                        }
                    });
                }
            });
        });
    }

    /// The last child, where it started in the last real run, and where it ends.
    fn last(&self) -> (f32, f32) {
        let at = self.heights.len() - 1;
        let start = *self.starts.borrow().get(&at).expect("the last child ran");
        (start, start + self.heights[at])
    }

    /// Shows the column until it settles.
    fn settle(&self, frames: &mut Frames) {
        frames.idle(3, |ui| self.show(ui));
    }

    /// Asks the column to reveal its last child and lets the glide run.
    fn reveal_last(&self, frames: &mut Frames) {
        self.reveal.set(Some(self.heights.len() - 1));
        frames.frame(vec![], |ui| self.show(ui));
        self.reveal.set(None);
        frames.idle(GLIDE_FRAMES, |ui| self.show(ui));
    }

    /// Wheels the column as far down as it goes.
    fn wheel_to_end(&self, frames: &mut Frames) {
        let at = self.view.get().center();
        frames.frame(vec![pointer::moved(at)], |ui| self.show(ui));
        for _ in 0..3 {
            frames.frame(vec![pointer::wheel(WHEEL_DOWN)], |ui| self.show(ui));
        }
        self.settle(frames);
    }
}

/// The room past the end follows from where the last child starts in the content, which a scroll does not move: at
/// offsets between two pixels, where the content is placed on the pixel beside, the extent stays what it was at rest.
#[trial]
fn the_room_past_the_end_is_the_same_at_an_offset_between_pixels() {
    let column = Column::new(vec![SHORT; 6], PastEnd::Always);
    let mut frames = Frames::new();
    frames.pixels_per_point(1.0);
    column.settle(&mut frames);
    let rest = column.extent.get();
    assert!(rest > VIEW.y + SAME, "the column overflows its view: {rest}");
    frames.frame(vec![pointer::moved(column.view.get().center())], |ui| column.show(ui));
    for step in [10.4, 0.4] {
        frames.frame(vec![pointer::wheel(-step)], |ui| column.show(ui));
        column.settle(&mut frames);
        let extent = column.extent.get();
        assert!((extent - rest).abs() < 0.01, "after a step of {step} the extent is {extent}, at rest {rest}");
    }
}

/// With `Always`, content that fits still leaves room for a reveal of its last child to bring that child to the view's
/// start, and overflowing short children let the wheel take the last one there; a last child taller than the view
/// needs no room, so the offset stops where the content really ends. `None` leaves the extent alone: the wheel stops
/// with the last child's end at the view's end. `WhenScrolling` adds nothing while the content fits: a reveal moves
/// nothing. Moved from the app's property sheet trials.
#[trial]
fn room_past_the_end_lets_the_last_child_reach_the_view_start_and_none_past_a_tall_one() {
    // Always, content that fits: the reveal glides the last child to the view's start.
    let fits = Column::new(vec![SHORT; 3], PastEnd::Always);
    let mut frames = Frames::new();
    fits.settle(&mut frames);
    let view = fits.view.get();
    let (rest, _) = fits.last();
    assert!(rest > view.min.y + SAME, "the last child starts below the view's start at rest: {rest} in {view:?}");
    fits.reveal_last(&mut frames);
    let (start, _) = fits.last();
    assert!((start - view.min.y).abs() <= SAME, "the revealed last child starts at the view's start: {start} in {view:?}");

    // Always, overflowing short children: the wheel takes the last one to the view's start.
    let always = Column::new(vec![SHORT; 6], PastEnd::Always);
    let mut frames = Frames::new();
    always.settle(&mut frames);
    always.wheel_to_end(&mut frames);
    let view = always.view.get();
    let (start, _) = always.last();
    assert!((start - view.min.y).abs() <= SAME, "at the end the last child starts at the view's start: {start} in {view:?}");

    // None, the same children: the offset stops at the content's end, short of the last child's start.
    let none = Column::new(vec![SHORT; 6], PastEnd::None);
    let mut frames = Frames::new();
    none.settle(&mut frames);
    none.wheel_to_end(&mut frames);
    let view = none.view.get();
    let (start, end) = none.last();
    assert!((end - view.max.y).abs() <= SAME, "without room the last child ends at the view's end: {end} in {view:?}");
    assert!(start > view.min.y + SAME, "and starts below the view's start: {start} in {view:?}");

    // Always, a last child taller than the view: no room past it.
    let tall = Column::new(vec![SHORT, SHORT, TALL], PastEnd::Always);
    let mut frames = Frames::new();
    tall.settle(&mut frames);
    tall.wheel_to_end(&mut frames);
    let view = tall.view.get();
    let (_, end) = tall.last();
    assert!((end - view.max.y).abs() <= SAME, "the offset stops where the tall child ends: {end} in {view:?}");

    // WhenScrolling, content that fits: no room, so a reveal of the last child leaves it where it was.
    let quiet = Column::new(vec![SHORT; 3], PastEnd::WhenScrolling);
    let mut frames = Frames::new();
    quiet.settle(&mut frames);
    let (rest, _) = quiet.last();
    quiet.reveal_last(&mut frames);
    let (start, _) = quiet.last();
    assert!((start - rest).abs() <= SAME, "content that fits does not scroll: {start}, at rest {rest}");
}
