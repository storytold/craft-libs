//! `scrolled_down_around`: how far down the scroll area around a child is scrolled, as the pass lays the content out.

use craft_ui::contract::{
    ContainerProps, MemoProps, MemoView, Props as _, Scroll, Show as _, ShowContainer as _, scroll_position, scrolled_down_around,
};
use craft_ui::testing::layout::{Block, in_region, scroll_area};
use craft_ui::testing::{Frames, is_measuring, pointer, trial};
use craft_ui_test_kit::body::Slab;
use egui::{Id, Pos2, Rect, Ui, Vec2};
use std::cell::Cell;

const ORIGIN: Pos2 = Pos2::new(10.0, 10.0);
const WIDTH: f32 = 300.0;
/// Positions that should coincide.
const SAME: f32 = 0.5;

thread_local! {
    /// What the memoized view last read.
    static READ: Cell<Option<f32>> = const { Cell::new(None) };
}

/// A view that reads the offset.
#[derive(MemoProps)]
struct Reads {
    height: f32,
}

fn reads(props: &mut Reads, ui: &mut Ui) {
    if !is_measuring(ui.ctx()) {
        READ.set(scrolled_down_around(ui));
    }
    Block::new(Vec2::new(40.0, props.height)).show(ui);
}

/// A memoized view that stays whole in view while the area scrolls under its clip reads the new offset.
#[trial]
fn a_memoized_view_in_full_view_reads_each_new_offset() {
    let area = Cell::new(None::<Id>);
    let mut frames = Frames::new();
    let show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, Vec2::new(WIDTH, 200.0)), |ui| {
            Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id_salt("area").show(ui, |ui, _| {
                area.set(scroll_area(ui));
                Block::new(Vec2::new(40.0, 80.0)).show(ui);
                let _ = MemoView::new("reads", Reads { height: 20.0 }, reads).show(ui);
                Block::new(Vec2::new(40.0, 600.0)).show(ui);
            });
        });
    };
    frames.idle(3, show);
    assert_eq!(READ.get(), Some(0.0), "the area starts at its top");
    frames.frame(vec![pointer::moved(ORIGIN + Vec2::new(20.0, 180.0))], show);
    frames.frame(vec![pointer::wheel(-30.0)], show);
    frames.idle(30, show);
    let at = scroll_position(&frames.ctx, area.get().expect("the body scrolls")).y as f32;
    assert!(at > 10.0 && at < 80.0, "the area scrolled and the view is still whole in it: {at}");
    let read = READ.get().expect("the view is in a scroll area");
    assert!((read - at).abs() <= SAME, "the view read {read}, the area is at {at}");
}

/// An area at its end that grows is scrolled back by what it grew: every pass reads the offset it lays its content out at,
/// the one that grows the area included.
#[trial]
fn each_pass_reads_the_offset_its_content_lies_at() {
    let height = Cell::new(100.0_f32);
    let seen = Cell::new((0.0_f32, 0.0_f32));
    let mut frames = Frames::new();
    let show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, Vec2::new(WIDTH, height.get())), |ui| {
            Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id_salt("area").show(ui, |ui, cx| {
                if !is_measuring(ui.ctx()) {
                    seen.set((scrolled_down_around(ui).expect("the body scrolls"), cx.rect.min.y - ui.cursor().min.y));
                }
                Block::new(Vec2::new(40.0, 500.0)).show(ui);
            });
        });
    };
    frames.idle(3, show);
    frames.frame(vec![pointer::moved(ORIGIN + Vec2::new(20.0, 50.0))], show);
    frames.frame(vec![pointer::wheel(-4000.0)], show);
    frames.idle(3, show);
    let end = seen.get().0;
    assert!(end > 350.0, "the area is at its end: {end}");
    height.set(300.0);
    frames.frame(vec![], show);
    let (read, lies) = seen.get();
    assert!(lies < end - 100.0, "the pass that grows the area scrolls it back: {lies} from {end}");
    assert!((read - lies).abs() <= SAME, "the pass read {read}, its content lies at {lies}");
}

/// Outside every scroll area there is no offset.
#[trial]
fn no_offset_outside_a_scroll_area() {
    let mut frames = Frames::new();
    let read = Cell::new(Some(0.0));
    frames.frame(vec![], |ui| read.set(scrolled_down_around(ui)));
    assert_eq!(read.get(), None);
}
