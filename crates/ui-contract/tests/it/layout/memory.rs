//! `LayoutMemory`: the tolerance rule, size tweens and the check of a kept transcript.

use super::fill::{Held, scrolled_fixture};
use craft_behavior::ColumnWidth;
use craft_ui::contract::{ContainerProps, Props as _, Scroll, Show as _, ShowContainer as _, Sizing};
use craft_ui::layout::{BodyLayout, RowAlign};
use craft_ui::runtime::frame;
use craft_ui::testing::layout::{Block, body, measured_block};
use craft_ui::testing::{Frames, last_pass_measuring_runs, pointer, trial};
use craft_ui_test_kit::body::Slab;
use egui::{Pos2, Rect, Ui, Vec2};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

static COLUMNS: [ColumnWidth; 2] = [ColumnWidth::Content, ColumnWidth::Content];

/// Skeleton: `frames_state::end_aligned_readout_changing_every_frame_runs_one_pass`.
///
/// One rule covers every measured block: a first appearance and a change after a settled frame run one
/// discard pass, and a size that changes every frame is placed from last frame's value and runs none.
#[trial]
fn continuous_change_runs_no_discard_and_a_settled_change_runs_one() {
    const FIRST: f32 = 20.0;
    const STEP: f32 = 30.0;
    const SETTLED: f32 = 290.0;
    const LONGER: f32 = 400.0;
    const WITHIN_TOLERANCE: f32 = 400.4;
    let mut frames = Frames::new();
    let grid = BodyLayout::grid(&COLUMNS);
    let run = |frames: &mut Frames, width: f32| {
        frames.frame(vec![], |ui| {
            measured_block(ui, "readout", Vec2::new(width, FIRST));
            body(ui, "grid", &grid, &[Vec2::new(width, FIRST), Vec2::new(width, FIRST)]);
        })
    };
    let (once, twice) = (1, 2);
    assert_eq!(run(&mut frames, FIRST), twice, "the first appearance runs a discard pass");
    let growing: Vec<usize> = (1..10).map(|step| run(&mut frames, FIRST + STEP * step as f32)).collect();
    assert!(growing[1..].iter().all(|passes| *passes == once), "continuous change runs one pass per frame: {growing:?}");
    for _ in 0..3 {
        assert!(run(&mut frames, SETTLED) <= twice, "settling takes at most one extra pass");
    }
    assert_eq!(run(&mut frames, SETTLED), once, "a settled block runs one pass");
    assert_eq!(run(&mut frames, LONGER), twice, "a change after a settled frame runs a discard pass, for both blocks together");
    assert_eq!(run(&mut frames, WITHIN_TOLERANCE), once, "a change under half a point is the same size");
}

/// A real run under a kept transcript checks each leaf against the answer the leaf's own run just gave, when the
/// transcript's call is at the same proposal and room: a settled frame measures each leaf once, and a leaf that
/// changes under the same body inputs shows its new size in that frame.
#[trial]
fn a_settled_body_measures_each_leaf_once_and_a_changed_leaf_shows_in_its_frame() {
    const LEAVES: usize = 3;
    let measures = Arc::new(AtomicUsize::new(0));
    let size = Cell::new(Vec2::new(80.0, 20.0));
    let last = Cell::new(Rect::NOTHING);
    let show = |ui: &mut Ui| {
        let at = Rect::from_min_size(ui.cursor().min, Vec2::new(300.0, 200.0));
        let _ = Slab::new(ContainerProps::new().sizing(Sizing::Fill)).id_salt("slab").show_at(ui, at, |ui, _| {
            for _ in 0..LEAVES {
                Block::new(Vec2::new(60.0, 20.0)).counted(&measures).show(ui);
            }
            last.set(Block::new(size.get()).show(ui).rect);
        });
    };
    let mut frames = Frames::new();
    frames.idle(4, show);
    measures.store(0, Ordering::Relaxed);
    assert_eq!(frames.frame(vec![], show), 1, "a settled frame runs one pass");
    let runs = last_pass_measuring_runs(&frames.ctx);
    assert!(runs.is_empty(), "the body takes its kept transcript: {runs:?}");
    assert_eq!(measures.load(Ordering::Relaxed), LEAVES, "each leaf is measured once, in its own run");
    size.set(Vec2::new(140.0, 20.0));
    frames.frame(vec![], show);
    assert!((last.get().width() - 140.0).abs() < 0.5, "the changed leaf shows its new size in its frame: {:?}", last.get());
}

/// A container that fills a `Stack` body scrolling along y takes a share of the view through one draft run of its body.
/// A settled frame measures it from its kept record, and a hover or a wheel frame runs its body at most once more than
/// the same container in a `Stack` that does not scroll: the draft. With content shorter and longer than the view.
#[trial]
fn a_container_sharing_a_scrolled_view_runs_its_body_at_most_the_draft_more_than_in_a_plain_stack() {
    let counts = |fixed: f32, scrolls: bool| {
        let runs = Rc::new(Cell::new(0));
        let mut fixture = scrolled_fixture(fixed, Held::Probe, scrolls, Rc::new(Cell::new([Rect::NOTHING; 5])), Rc::clone(&runs));
        let mut counted = |events| {
            runs.set(0);
            fixture.frame(events);
            runs.get()
        };
        [counted(vec![]), counted(vec![pointer::moved(Pos2::new(100.0, 100.0))]), counted(vec![pointer::wheel(-30.0)])]
    };
    for fixed in [40.0, 400.0] {
        let ([settled, hover, wheel], [plain_settled, plain_hover, plain_wheel]) = (counts(fixed, true), counts(fixed, false));
        let case = format!("block {fixed}: scrolled {settled}/{hover}/{wheel}, plain {plain_settled}/{plain_hover}/{plain_wheel}");
        assert_eq!(settled, 0, "a settled frame takes the kept measurement: {case}");
        assert!(hover <= plain_hover + 1, "a hover frame runs the body at most the draft more: {case}");
        assert!(wheel <= plain_wheel + 1, "a wheel frame runs the body at most the draft more: {case}");
    }
}

/// A block whose size asks for the frame's discard pass shows in `frame::will_rerun` for the rest of the pass, a host
/// after it included, while egui's `will_discard` stays false until the end hook requests the discard.
#[trial]
fn a_discard_asked_by_a_block_shows_in_will_rerun_in_the_same_pass() {
    let mut frames = Frames::new();
    let seen = std::cell::RefCell::new(Vec::new());
    let mut run = |width: f32| {
        seen.borrow_mut().clear();
        let passes = frames.frame(vec![], |ui| {
            measured_block(ui, "readout", Vec2::new(width, 20.0));
            seen.borrow_mut().push((frame::will_rerun(ui.ctx()), ui.ctx().will_discard()));
        });
        (passes, seen.borrow().clone())
    };
    assert_eq!(run(20.0), (2, vec![(true, false), (false, false)]), "the first appearance asks, and the host after it reads the rerun");
    for _ in 0..3 {
        run(20.0);
    }
    assert_eq!(run(20.0), (1, vec![(false, false)]), "a settled block asks nothing");
    assert_eq!(run(300.0), (2, vec![(true, false), (false, false)]), "a change after a settled frame asks in its first pass");
}

/// Non-overflowing horizontal scroll bars and overlay scroll bars do not discard and re-run their measuring sweep.
#[trial]
fn fitting_horizontal_or_overlay_scroll_runs_no_duplicate_measure_sweep() {
    for scroll in [Scroll::horizontal(), Scroll::vertical().overlay(), Scroll::both().overlay()] {
        let mut frames = Frames::new();
        let runs = Arc::new(AtomicUsize::new(0));
        let counted = runs.clone();
        frames.frame(vec![], move |ui| {
            let at = Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 200.0));
            let props = ContainerProps::new().sizing(Sizing::FillWidth).scroll(scroll);
            ui.scope_builder(egui::UiBuilder::new().max_rect(at), |ui| {
                Slab::new(props).id_salt("scroller").show(ui, |ui, _| {
                    counted.fetch_add(1, Ordering::Relaxed);
                    Block::new(Vec2::new(120.0, 40.0)).show(ui);
                });
            });
        });
        assert_eq!(runs.load(Ordering::Relaxed), 2, "expected 1 measure + 1 real run without a discarded resweep for {scroll:?}");
    }
}

/// An outer body laid out by `layout` holding a block and a middle body (sized `middle`), which holds a block and an
/// inner body, which holds a fixed block and a block `leaf` wide. Counts the runs of the outer body's content and
/// returns every block's rect in the real run, in order.
fn nested_fixture(layout: &BodyLayout, middle: Sizing, leaf: f32, outer_runs: &Cell<u32>) -> impl Fn(&mut Ui) -> Vec<Rect> {
    let layout = layout.clone();
    move |ui: &mut Ui| {
        let rects = std::cell::RefCell::new(Vec::new());
        let block = |ui: &mut Ui, size: Vec2| {
            let rect = Block::new(size).show(ui).rect;
            if !ui.is_sizing_pass() {
                rects.borrow_mut().push(rect);
            }
        };
        let at = Rect::from_min_size(ui.cursor().min, Vec2::new(400.0, 300.0));
        let props = ContainerProps::new().sizing(Sizing::Fill).layout(layout.clone());
        let _ = Slab::new(props).id_salt("outer").show_at(ui, at, |ui, _| {
            outer_runs.set(outer_runs.get() + 1);
            block(ui, Vec2::new(60.0, 20.0));
            Slab::new(ContainerProps::new().sizing(middle)).id_salt("middle").show(ui, |ui, _| {
                block(ui, Vec2::new(50.0, 30.0));
                Slab::new(ContainerProps::new()).id_salt("inner").show(ui, |ui, _| {
                    block(ui, Vec2::new(80.0, 20.0));
                    block(ui, Vec2::new(leaf, 20.0));
                });
            });
            block(ui, Vec2::new(70.0, 25.0));
        });
        rects.into_inner()
    }
}

/// The outer layouts and middle sizings the trial covers, and whether the outer body keeps its measurement while the
/// inner body changes. A middle body that fills the outer stack takes its share whatever its content takes, so the
/// outer body's transcript does not hold it. A spread row and a grid measure their children in a wider room than the
/// real run offers them, and a run of the inner body in its own room does not show what it takes in the wider one. In
/// those cases a change inside drops the outer body's transcript as before.
fn nested_layouts() -> Vec<(&'static str, BodyLayout, Sizing, bool)> {
    vec![
        ("stack", BodyLayout::stack(), Sizing::Content, true),
        ("stack sharing", BodyLayout::stack(), Sizing::Fill, false),
        ("row shrinking", BodyLayout::row(), Sizing::FillWidth, true),
        ("row spread", BodyLayout::row().align(RowAlign::SpaceBetween), Sizing::Content, false),
        ("grid", BodyLayout::grid(&COLUMNS), Sizing::Content, false),
    ]
}

/// The blocks' rects once `leaf` has settled, measured by a context that never saw another width.
fn fresh_rects(layout: &BodyLayout, middle: Sizing, leaf: f32) -> Vec<Rect> {
    let runs = Cell::new(0);
    let show = nested_fixture(layout, middle, leaf, &runs);
    let mut frames = Frames::new();
    let last = std::cell::RefCell::new(Vec::new());
    frames.idle(4, |ui| *last.borrow_mut() = show(ui));
    last.into_inner()
}

/// A nested body whose content changes and still takes the size it took leaves the bodies around it their kept
/// measurements after the frame of the change: in the next frame, and while the content changes every frame, each
/// frame runs one pass and the outer body's content runs only in its real run. Whatever the change, every block lands
/// where a fresh measurement places it, in shrinking, sharing, spread and grid bodies, with the change two bodies deep.
#[trial]
fn a_nested_change_that_keeps_its_size_leaves_the_outer_bodies_their_kept_measurements() {
    let mut failures = Vec::new();
    for (name, layout, middle, keeps) in nested_layouts() {
        // 40 to 60 keeps the inner body 80 wide; 140 widens it, and every body around it measures again.
        for (from, to, kept) in [(40.0, 60.0, true), (40.0, 140.0, false), (140.0, 40.0, false)] {
            let runs = Cell::new(0);
            let leaf = Cell::new(from);
            let last = std::cell::RefCell::new(Vec::new());
            let show = |ui: &mut Ui| {
                *last.borrow_mut() = nested_fixture(&layout, middle, leaf.get(), &runs)(ui);
            };
            let mut frames = Frames::new();
            frames.idle(4, show);
            leaf.set(to);
            let case = format!("{name}, {from} to {to}");
            frames.frame(vec![], show);
            // A leaf that changes in every frame after the change and keeps the inner body's size, then a frame where it
            // stays.
            let steps = if kept { vec![50.0, 70.0, 45.0, to, to] } else { vec![to] };
            for (step, width) in steps.into_iter().enumerate() {
                leaf.set(width);
                runs.set(0);
                let passes = frames.frame(vec![], show);
                if kept && keeps && (runs.get() != 1 || passes != 1) {
                    failures.push(format!("{case}: the outer content ran {} times in {passes} passes in frame {step} after", runs.get()));
                }
            }
            frames.idle(3, show);
            let fresh = fresh_rects(&layout, middle, to);
            if *last.borrow() != fresh {
                failures.push(format!("{case}: the blocks land at {:?}, a fresh measurement places them at {fresh:?}", last.borrow()));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// A body in a row too narrow for its children, holding a nested body whose widest block is `leaf` wide, beside a
/// wide body. Returns every block's rect in the real run.
fn shrinking_row(leaf: f32) -> impl Fn(&mut Ui) -> Vec<Rect> {
    move |ui: &mut Ui| {
        let rects = std::cell::RefCell::new(Vec::new());
        let block = |ui: &mut Ui, size: Vec2| {
            let rect = Block::new(size).show(ui).rect;
            if !ui.is_sizing_pass() {
                rects.borrow_mut().push(rect);
            }
        };
        let at = Rect::from_min_size(ui.cursor().min, Vec2::new(300.0, 200.0));
        let props = ContainerProps::new().sizing(Sizing::Fill).layout(BodyLayout::row());
        let _ = Slab::new(props).id_salt("row").show_at(ui, at, |ui, _| {
            Slab::new(ContainerProps::new().layout(BodyLayout::row().wrap(true))).id_salt("left").show(ui, |ui, _| {
                Slab::new(ContainerProps::new()).id_salt("inner").show(ui, |ui, _| {
                    block(ui, Vec2::new(80.0, 20.0));
                    block(ui, Vec2::new(leaf, 20.0));
                });
                block(ui, Vec2::new(90.0, 20.0));
            });
            Slab::new(ContainerProps::new().layout(BodyLayout::row().wrap(true))).id_salt("right").show(ui, |ui, _| {
                for _ in 0..3 {
                    block(ui, Vec2::new(70.0, 20.0));
                }
            });
        });
        rects.into_inner()
    }
}

/// A nested body in a row that shrinks its children, whose ideal width changes while the bodies around it serve their
/// kept measurements with it as a hole, growing and then shrinking, leaves every block where a fresh measurement places
/// it in that frame.
#[trial]
fn a_hole_whose_ideal_width_changes_in_a_shrinking_row_places_every_block_in_its_frame() {
    let mut failures = Vec::new();
    for width in [150.0, 240.0] {
        let leaf = Cell::new(40.0);
        let last = std::cell::RefCell::new(Vec::new());
        let show = |ui: &mut Ui| *last.borrow_mut() = shrinking_row(leaf.get())(ui);
        let mut frames = Frames::new();
        frames.idle(4, show);
        // The last step shrinks the nested body back in one frame.
        for step in [60.0, width, 40.0] {
            leaf.set(step);
            frames.frame(vec![], show);
            let mut fresh_frames = Frames::new();
            let fresh = std::cell::RefCell::new(Vec::new());
            fresh_frames.idle(4, |ui| *fresh.borrow_mut() = shrinking_row(step)(ui));
            if *last.borrow() != *fresh.borrow() {
                failures.push(format!("to {step}: the blocks land at {:?}, a fresh measurement places them at {:?}", last.borrow(), fresh.borrow()));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// A nested body that changes size while the bodies around it serve their kept measurements with it as a hole shows
/// its new size in that frame: every block lands where a fresh measurement places it, with no frame of stale
/// placement, growing and shrinking, in each layout.
#[trial]
fn a_hole_that_changes_size_places_every_block_in_its_frame() {
    let mut failures = Vec::new();
    for (name, layout, middle, _) in nested_layouts() {
        for width in [140.0, 300.0] {
            let runs = Cell::new(0);
            let leaf = Cell::new(40.0);
            let last = std::cell::RefCell::new(Vec::new());
            let show = |ui: &mut Ui| {
                *last.borrow_mut() = nested_fixture(&layout, middle, leaf.get(), &runs)(ui);
            };
            let mut frames = Frames::new();
            frames.idle(4, show);
            // A size-preserving change leaves the inner body a hole that still changes in the next frame.
            for step in [60.0, width] {
                leaf.set(step);
                frames.frame(vec![], show);
            }
            let fresh = fresh_rects(&layout, middle, width);
            if *last.borrow() != fresh {
                failures.push(format!("{name}, to {width}: the blocks land at {:?}, a fresh measurement places them at {fresh:?}", last.borrow()));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}
