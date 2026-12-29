//! The synced pair: the caption band over each half and the room left to its view.

use craft_i18n::Direction;
use craft_pages::layout::{Fit, PageDisplay};
use craft_pages::ui::fixtures::{DemoPages, PAPER};
use craft_pages::ui::{Lead, PageSource, PageView, PageViewState, SyncedViews, SyncedViewsState};
use craft_ui::primitives::textures::{Revision, ThumbRender, ThumbRequest, ThumbSource};
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The view rects each half's closure got, left then right.
type Views = Rc<RefCell<[Option<Rect>; 2]>>;

/// A captioned pair over two demo documents in `direction`, settled.
fn captioned_pair(direction: Direction) -> (Fixture, Views) {
    let views: Views = Rc::default();
    let seen = Rc::clone(&views);
    let pages = DemoPages::new(3);
    let mut pair = SyncedViewsState::default();
    let (mut left, mut right) = (PageViewState::default(), PageViewState::default());
    let mut fixture = Fixture::new(move |ui| {
        let mut rects = [None; 2];
        SyncedViews::new("Compare", &mut pair).captions("Old", "New").halves(ui, (&mut left, &mut right), |ui, rect, state, half| {
            rects[usize::from(half == Lead::Right)] = Some(rect);
            let label = if half == Lead::Left { "Old pages" } else { "New pages" };
            Some(PageView::new(label, &pages, state, PAPER).show_at(ui, rect, |_, _| ()))
        });
        *seen.borrow_mut() = rects;
    });
    fixture.room(vec2(900.0, 600.0)).direction(direction).settle();
    (fixture, views)
}

#[trial]
fn captions_sit_over_each_half_and_the_view_takes_the_rest() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        let rtl = matches!(direction, Direction::Rtl);
        let (fixture, views) = captioned_pair(direction);
        let room = fixture.shown();
        let shown = *views.borrow();
        let (Some(old_view), Some(new_view)) = (shown[0], shown[1]) else { panic!("both halves drew ({direction:?})") };
        let old = fixture.by_label("Old").expect("the left half's caption").rect;
        let new = fixture.by_label("New").expect("the right half's caption").rect;

        // The left half reads first: on the left, or on the right in a right-to-left interface.
        let ((first, first_view), (second, second_view)) = if rtl { ((new, new_view), (old, old_view)) } else { ((old, old_view), (new, new_view)) };
        assert!(
            (first_view.max.x - second_view.min.x).abs() < 0.5,
            "the divider sits at the boundary of the two contiguous views ({direction:?}): {first_view:?} {second_view:?}"
        );
        assert!(first.max.x <= second_view.min.x && second.min.x >= first_view.max.x, "the captions lie either side of the divider ({direction:?})");

        for (name, caption, view) in [("Old", old, old_view), ("New", new, new_view)] {
            assert!(caption.min.x >= view.min.x - 0.5 && caption.max.x <= view.max.x + 0.5, "{name}'s caption stays over its half ({direction:?})");
            assert!(caption.min.y >= room.min.y && caption.max.y <= view.min.y, "{name}'s caption sits above its view, clear of it ({direction:?})");
            let band = view.min.y - room.min.y;
            assert!(band > caption.height(), "{name}'s band pads its caption ({direction:?}): band {band}, caption {caption:?}");
            assert!(
                (band + view.height() - room.height()).abs() < 0.5,
                "{name}'s band and view share the room ({direction:?}): {view:?} in {room:?}"
            );
        }
    }
}

/// The follower lays out its spreads in the leader's reading order, so the two halves of a compare view show the same
/// spread order and their offsets line up.
#[trial]
fn the_follower_takes_the_leaders_right_to_left_spreads() {
    let layouts: Rc<RefCell<[Vec<kurbo::Rect>; 2]>> = Rc::default();
    let seen = Rc::clone(&layouts);
    let pages = DemoPages::new(3);
    let mut pair = SyncedViewsState::default();
    let leader = PageViewState { display: PageDisplay::TwoUp, rtl: true, ..PageViewState::default() };
    let (mut left, mut right) = (PageViewState::default(), leader);
    let mut fixture = Fixture::new(move |ui| {
        let mut rects: [Vec<kurbo::Rect>; 2] = Default::default();
        SyncedViews::new("Compare", &mut pair).halves(ui, (&mut left, &mut right), |ui, rect, state, half| {
            let label = if half == Lead::Left { "Old pages" } else { "New pages" };
            let out = PageView::new(label, &pages, state, PAPER).show_at(ui, rect, |_, _| ());
            rects[usize::from(half == Lead::Right)] = out.layout.rects.clone();
            Some(out)
        });
        *seen.borrow_mut() = rects;
    });
    fixture.room(vec2(900.0, 600.0)).settle();
    let [follower, leader] = &*layouts.borrow();
    assert!(leader[0].x0 >= leader[1].x1, "precondition: the leader's first page sits right of its second: {leader:?}");
    assert!(follower[0].x0 >= follower[1].x1, "the follower's first page sits right of its second too: {follower:?}");
}

/// A follower that had no view yet opens where the leader is, also when the leader is at offset 0, where a new
/// right-to-left view would not start by itself.
#[trial]
fn a_follower_drawn_later_keeps_the_offset_zero_of_a_right_to_left_leader() {
    let offsets: Rc<RefCell<[f64; 2]>> = Rc::default();
    let (seen, open) = (Rc::clone(&offsets), Rc::new(Cell::new(false)));
    let opened = Rc::clone(&open);
    let pan = Rc::new(Cell::new(false));
    let panned = Rc::clone(&pan);
    let pages = DemoPages::new(3);
    let mut pair = SyncedViewsState::default();
    let mut leader = PageViewState::default();
    (leader.display, leader.rtl, leader.fit, leader.zoom) = (PageDisplay::TwoUp, true, Fit::None, 2.0);
    let (mut left, mut right) = (PageViewState::default(), leader);
    let mut fixture = Fixture::new(move |ui| {
        if panned.replace(false) {
            right.offset.0 = 0.0;
        }
        SyncedViews::new("Compare", &mut pair).halves(ui, (&mut left, &mut right), |ui, rect, state, half| {
            if half == Lead::Left && !opened.get() {
                return None;
            }
            let label = if half == Lead::Left { "Old pages" } else { "New pages" };
            Some(PageView::new(label, &pages, state, PAPER).show_at(ui, rect, |_, _| ()))
        });
        *seen.borrow_mut() = [left.offset.0, right.offset.0];
    });
    fixture.room(vec2(900.0, 600.0)).settle();
    assert!(offsets.borrow()[1] > 0.0, "precondition: the leader opens past offset 0: {offsets:?}");
    pan.set(true);
    fixture.settle();
    open.set(true);
    fixture.settle();
    let [follower, leader] = *offsets.borrow();
    assert!(follower <= leader, "the follower shows what the leader shows: {follower} and {leader}");
}

/// The reading order copied from the leader does not send the follower back to the top of its own page: it stays
/// where the leader's go-to put the leader.
#[trial]
fn a_follower_keeps_the_leaders_place_when_the_reading_order_turns_with_a_go_to() {
    let offsets: Rc<RefCell<[(f64, f64); 2]>> = Rc::default();
    let seen = Rc::clone(&offsets);
    let turn = Rc::new(Cell::new(false));
    let turned = Rc::clone(&turn);
    let pages = DemoPages::new(3);
    let mut pair = SyncedViewsState::default();
    let mut leader = PageViewState::default();
    (leader.display, leader.fit, leader.zoom) = (PageDisplay::TwoUp, Fit::None, 2.0);
    let (mut left, mut right) = (PageViewState::default(), leader);
    let mut fixture = Fixture::new(move |ui| {
        if turned.replace(false) {
            right.rtl = true;
            right.go_to_fraction(0, 0.3);
        }
        SyncedViews::new("Compare", &mut pair).halves(ui, (&mut left, &mut right), |ui, rect, state, half| {
            let label = if half == Lead::Left { "Old pages" } else { "New pages" };
            Some(PageView::new(label, &pages, state, PAPER).show_at(ui, rect, |_, _| ()))
        });
        *seen.borrow_mut() = [left.offset, right.offset];
    });
    fixture.room(vec2(900.0, 600.0)).settle();
    let top = offsets.borrow()[1].1;
    turn.set(true);
    fixture.settle();
    let [follower, leader] = *offsets.borrow();
    assert!(leader.1 > top + 1.0, "precondition: the go-to moved the leader down its page: {top} to {leader:?}");
    assert!((follower.1 - leader.1).abs() < 1.0, "the follower shows what the leader shows: {follower:?} and {leader:?}");
}

/// Demo pages that are not there until `0` is raised, as a document still loading.
struct LaterPages(Rc<Cell<usize>>, DemoPages);

impl ThumbSource<usize> for LaterPages {
    fn revision(&self, key: &usize, request: &ThumbRequest) -> Revision {
        self.1.revision(key, request)
    }

    fn render(&self, key: &usize, request: &ThumbRequest) -> ThumbRender {
        self.1.render(key, request)
    }
}

impl PageSource for LaterPages {
    fn page_count(&self) -> usize {
        self.0.get()
    }

    fn page_size(&self, page: usize) -> kurbo::Size {
        self.1.page_size(page)
    }
}

/// The same for a follower that drew a view with no pages while its document loaded.
#[trial]
fn a_follower_that_drew_no_pages_keeps_the_offset_zero_of_a_right_to_left_leader() {
    let offsets: Rc<RefCell<[f64; 2]>> = Rc::default();
    let seen = Rc::clone(&offsets);
    let count = Rc::new(Cell::new(0));
    let loaded = Rc::clone(&count);
    let pan = Rc::new(Cell::new(false));
    let panned = Rc::clone(&pan);
    let (pages, later) = (DemoPages::new(3), LaterPages(count, DemoPages::new(3)));
    let mut pair = SyncedViewsState::default();
    let mut leader = PageViewState::default();
    (leader.display, leader.rtl, leader.fit, leader.zoom) = (PageDisplay::TwoUp, true, Fit::None, 2.0);
    let (mut left, mut right) = (PageViewState::default(), leader);
    let mut fixture = Fixture::new(move |ui| {
        if panned.replace(false) {
            right.offset.0 = 0.0;
        }
        SyncedViews::new("Compare", &mut pair).halves(ui, (&mut left, &mut right), |ui, rect, state, half| {
            Some(if half == Lead::Left {
                PageView::new("Old pages", &later, state, PAPER).show_at(ui, rect, |_, _| ())
            } else {
                PageView::new("New pages", &pages, state, PAPER).show_at(ui, rect, |_, _| ())
            })
        });
        *seen.borrow_mut() = [left.offset.0, right.offset.0];
    });
    fixture.room(vec2(900.0, 600.0)).settle();
    assert!(offsets.borrow()[1] > 0.0, "precondition: the leader opens past offset 0: {offsets:?}");
    pan.set(true);
    fixture.settle();
    loaded.set(3);
    fixture.settle();
    let [follower, leader] = *offsets.borrow();
    assert!(follower <= leader, "the follower shows what the leader shows: {follower} and {leader}");
}
