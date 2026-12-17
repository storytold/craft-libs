//! `LayoutMemory`: the tolerance rule, size tweens and the check of a kept transcript.

use super::fill::{Held, scrolled_fixture};
use craft_behavior::ColumnWidth;
use craft_ui::contract::{
    Bind, BindMut, Common, Component, ContainerProps, Cx, Edit as _, EditResponse, MeasureCx, Pages, PlainData, Props as _, Role, Scroll, Show as _,
    ShowContainer as _, Sizing, Tracked, bind_tracked,
};
use craft_ui::layout::{BodyLayout, RowAlign};
use craft_ui::runtime::{frame, inspect};
use craft_ui::style::StyleCx;
use craft_ui::testing::layout::{Block, body, in_region, measured_block};
use craft_ui::testing::{Frames, last_pass_measuring_runs, pointer, trial};
use craft_ui_test_kit::body::Slab;
use craft_ui_test_kit::contract::{Panel, PlainStyle, Probe, Seen};
use egui::{Pos2, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};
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

/// A leaf whose size changes on every frame (a ticking readout) asks for its discard pass when it first
/// changes and for none while it keeps changing — the repeat-change rule the placement path already
/// follows — so the app can idle instead of discarding and repainting forever. A gated change still
/// asks egui for one repaint pass, so the fresh run it forces shows next frame even when nothing else
/// schedules a pass. A settled frame re-arms the ask: a later one-off change discards in its own frame
/// and shows its new size there.
#[trial]
fn a_leaf_changing_every_frame_asks_once_and_a_settled_change_asks_in_its_frame() {
    let size = Cell::new(Vec2::new(80.0, 20.0));
    let last = Cell::new(Rect::NOTHING);
    let show = |ui: &mut Ui| {
        let at = Rect::from_min_size(ui.cursor().min, Vec2::new(300.0, 200.0));
        let _ = Slab::new(ContainerProps::new().sizing(Sizing::Fill)).id_salt("slab").show_at(ui, at, |ui, _| {
            for _ in 0..3 {
                Block::new(Vec2::new(60.0, 20.0)).show(ui);
            }
            last.set(Block::new(size.get()).show(ui).rect);
        });
    };
    let mut frames = Frames::new();
    frames.idle(4, show);
    assert_eq!(frames.frame(vec![], show), 1, "a settled frame runs one pass");

    let mut alternating = Vec::new();
    for width in [140.0, 80.0, 140.0, 80.0, 140.0, 80.0] {
        size.set(Vec2::new(width, 20.0));
        alternating.push(frames.frame(vec![], show));
    }
    assert_eq!(alternating[0], 2, "the first change asks for its discard pass: {alternating:?}");
    assert!(alternating[1..].iter().all(|passes| *passes == 1), "consecutive changes ask for none: {alternating:?}");
    assert!(frames.repaint_delay().is_some(), "a gated change asks egui for one repaint pass");
    assert_eq!(frames.frame(vec![], show), 1, "the repaint pass runs one pass, with no input");
    assert!((last.get().width() - 80.0).abs() < 0.5, "the gated change shows fresh on the repaint pass: {:?}", last.get());
    assert_eq!(frames.repaint_delay(), None, "settled: no further repaint is requested");

    frames.idle(14, show);
    assert_eq!(frames.frame(vec![], show), 1, "settled");
    size.set(Vec2::new(200.0, 20.0));
    assert_eq!(frames.frame(vec![], show), 2, "a change after settled frames asks in its frame");
    assert!((last.get().width() - 200.0).abs() < 0.5, "the changed leaf shows its new size in its frame: {:?}", last.get());
    frames.idle(14, show);
    assert_eq!(frames.frame(vec![], show), 1, "settled again");
    size.set(Vec2::new(80.0, 20.0));
    assert_eq!(frames.frame(vec![], show), 2, "the next settled change asks again");
}

/// A hole whose leaf changes every frame asks for its discard pass once and for none while it keeps
/// changing — each nesting level the change is found at is stamped, so no level asks in turn — and
/// places fresh once settled.
#[trial]
fn a_hole_changing_every_frame_asks_once_and_places_fresh_once_settled() {
    let (_, layout, middle, _) = nested_layouts().into_iter().next().unwrap();
    let runs = Cell::new(0);
    let leaf = Cell::new(40.0);
    let last = RefCell::new(Vec::new());
    let show = |ui: &mut Ui| {
        *last.borrow_mut() = nested_fixture(&layout, middle, leaf.get(), &runs)(ui);
    };
    let mut frames = Frames::new();
    frames.idle(4, show);
    let settled = (0..30).any(|_| frames.frame(vec![], show) == 1);
    assert!(settled, "the nested fixture settles to one pass");

    let mut alternating = Vec::new();
    for width in [140.0, 40.0, 140.0, 40.0, 140.0, 40.0] {
        leaf.set(width);
        alternating.push(frames.frame(vec![], show));
    }
    assert!(alternating[0] <= 2, "the first change asks at most its discard pass: {alternating:?}");
    assert!(alternating[1..].iter().all(|passes| *passes == 1), "consecutive changes ask for none: {alternating:?}");
    assert!(frames.repaint_delay().is_some(), "a gated change asks egui for one repaint pass");

    let mut settled_fresh = false;
    for _ in 0..10 {
        frames.frame(vec![], show);
        if *last.borrow() == fresh_rects(&layout, middle, 40.0) {
            settled_fresh = true;
            break;
        }
    }
    assert!(settled_fresh, "once settled, every block lands where a fresh measurement places it: {:?}", last.borrow());
    assert_eq!(frames.repaint_delay(), None, "settled: no further repaint is requested");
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

/// A hosted body is absent from the parent's measuring run, so its real-only leaf measurements must not invalidate
/// the parent's kept transcript on every other frame.
#[trial]
fn hosted_measurements_do_not_invalidate_the_enclosing_transcript() {
    use craft_behavior::Proposal;
    use craft_ui::primitives::HostStyle;
    use egui::Id;

    let mut frames = Frames::new();
    let show = |ui: &mut Ui| {
        let at = Rect::from_min_size(ui.cursor().min, Vec2::new(300.0, 200.0));
        let _ = Slab::new(ContainerProps::new().sizing(Sizing::Fill)).id_salt("host container").show_at(ui, at, |ui, _| {
            HostStyle::of(ui).show(ui, Id::unique("host body"), |ui| {
                let size = Block::new(Vec2::new(80.0, 20.0)).id_salt("host leaf").measure_in(ui, Proposal::Ideal);
                ui.allocate_space(size);
            });
        });
    };
    frames.idle(6, show);
    let passes: Vec<_> = (0..6).map(|_| frames.frame(vec![], show)).collect();
    assert!(passes.iter().all(|passes| *passes == 1), "a settled hosted body takes one pass: {passes:?}");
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
                let fresh = fresh_rects(&layout, middle, width);
                if *last.borrow() != fresh {
                    failures.push(format!(
                        "{case}: in frame {step} after, the blocks land at {:?}, a fresh measurement places them at {fresh:?}",
                        last.borrow()
                    ));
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
/// kept measurements with it as a hole, growing and then shrinking, leaves every block where a fresh measurement
/// places it by the next frame (a repeat change inside the gate asks for no discard pass in its own frame).
#[trial]
fn a_hole_whose_ideal_width_changes_in_a_shrinking_row_places_every_block_in_the_next_frame() {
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
/// its new size by the next frame: a repeat change inside the gate asks for no discard pass in its own frame, and
/// every block lands where a fresh measurement places it by the following one, growing and shrinking, in each layout.
#[trial]
fn a_hole_that_changes_size_places_every_block_in_the_next_frame() {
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
            // The repeat change asks for no discard pass in its frame; the next frame places fresh.
            frames.frame(vec![], show);
            let fresh = fresh_rects(&layout, middle, width);
            if *last.borrow() != fresh {
                failures.push(format!("{name}, to {width}: the blocks land at {:?}, a fresh measurement places them at {fresh:?}", last.borrow()));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// A leaf `width` wide that takes no more than the room it is offered, and no width as its least.
#[derive(Component)]
struct Clamped {
    #[common]
    common: Common,
    width: f32,
}

impl Component for Clamped {
    const ROLE: Role = Role::None;
    type Style = PlainStyle;
    type Output = egui::Response;

    fn style(_: &StyleCx<'_>, _: ClampedStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        if cx.proposal == craft_behavior::Proposal::Min {
            return Vec2::new(0.0, 20.0);
        }
        Vec2::new(cx.room.map_or(self.width, |room| room.min(self.width)), 20.0)
    }

    fn update(&mut self, _: &mut Cx<'_, Self>) {}

    fn finish(self, cx: Cx<'_, Self>) -> egui::Response {
        cx.response.clone()
    }
}

/// A stack holding a row whose filling leaf gives a nested body its ideal width; the nested body holds a fixed block
/// and a [`Clamped`] leaf `leaf` wide. Returns every leaf's rect in the real run.
fn clamped_row(leaf: f32) -> impl Fn(&mut Ui) -> Vec<Rect> {
    move |ui: &mut Ui| {
        let rects = RefCell::new(Vec::new());
        let keep = |ui: &Ui, rect: Rect| {
            if !ui.is_sizing_pass() {
                rects.borrow_mut().push(rect);
            }
        };
        let at = Rect::from_min_size(ui.cursor().min, Vec2::new(300.0, 200.0));
        let _ = Slab::new(ContainerProps::new().sizing(Sizing::Fill)).id_salt("outer").show_at(ui, at, |ui, _| {
            Slab::new(ContainerProps::new().sizing(Sizing::FillWidth).layout(BodyLayout::row())).id_salt("row").show(ui, |ui, _| {
                Slab::new(ContainerProps::new()).id_salt("inner").show(ui, |ui, _| {
                    let rect = Block::new(Vec2::new(80.0, 20.0)).show(ui).rect;
                    keep(ui, rect);
                    let rect = Clamped { common: Common::new(), width: leaf }.id_salt("clamped").show(ui).rect;
                    keep(ui, rect);
                });
                let rect = Clamped { common: Common::new(), width: 0.0 }.sizing(Sizing::FillWidth).id_salt("filler").show(ui).rect;
                keep(ui, rect);
            });
        });
        rects.into_inner()
    }
}

/// A nested body that the row around it places at its ideal width, whose content changes without changing its size
/// and then grows past that width in the next frame, while the bodies around it serve their kept measurements with it
/// as a hole: its run in the placed width takes all of it, and the frame still places every leaf where a fresh
/// measurement does, in the next frame and after the nested body settled. The frame after a change that keeps the size
/// runs one pass.
#[trial]
fn a_hole_that_takes_all_of_a_narrower_room_places_every_leaf_where_a_fresh_measurement_does() {
    let mut failures = Vec::new();
    for settle in [0, 3] {
        let leaf = Cell::new(40.0);
        let last = RefCell::new(Vec::new());
        let show = |ui: &mut Ui| *last.borrow_mut() = clamped_row(leaf.get())(ui);
        let mut frames = Frames::new();
        frames.idle(4, show);
        leaf.set(60.0);
        frames.frame(vec![], show);
        let passes = frames.frame(vec![], show);
        if passes != 1 {
            failures.push(format!("settled {settle}: the frame after a change that keeps the size ran {passes} passes"));
        }
        for step in [70.0, 120.0] {
            // The nested body keeps 70 for `settle` frames before it grows.
            if step > 80.0 {
                frames.idle(settle, show);
            }
            leaf.set(step);
            frames.frame(vec![], show);
            let mut fresh_frames = Frames::new();
            let fresh = RefCell::new(Vec::new());
            fresh_frames.idle(4, |ui| *fresh.borrow_mut() = clamped_row(step)(ui));
            if *last.borrow() != *fresh.borrow() {
                failures.push(format!(
                    "settled {settle}, to {step}: the leaves land at {:?}, a fresh measurement places them at {:?}",
                    last.borrow(),
                    fresh.borrow()
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// The leaves of [`nested_scene`], one record each.
const SCENE_LEAVES: usize = 11;

/// A stack holding a row short of room (shrink), a row whose last leaf fills it (share), a spread row and a grid,
/// with the grid nested in the spread row and a sharing row nested in the shrinking one. Each leaf's rect goes to its
/// record.
fn nested_scene(ui: &mut Ui, seen: &[RefCell<Seen>; SCENE_LEAVES]) {
    static COLUMNS: [ColumnWidth; 2] = [ColumnWidth::Content, ColumnWidth::Content];
    in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 400.0)), |ui| {
        Panel::new().layout(BodyLayout::stack()).sizing(Sizing::FillWidth).id_salt("stack").show(ui, |ui, _| {
            Panel::new().layout(BodyLayout::row()).sizing(Sizing::FillWidth).id_salt("shrink").show(ui, |ui, _| {
                Probe::new(&seen[0]).size(Vec2::new(160.0, 20.0)).id_salt("a").show(ui);
                Probe::new(&seen[1]).size(Vec2::new(160.0, 20.0)).id_salt("b").show(ui);
                Panel::new().layout(BodyLayout::row()).id_salt("inner share").show(ui, |ui, _| {
                    Probe::new(&seen[2]).size(Vec2::new(40.0, 20.0)).id_salt("c").show(ui);
                    Probe::new(&seen[3]).size(Vec2::new(20.0, 20.0)).sizing(Sizing::FillWidth).id_salt("d").show(ui);
                });
            });
            Panel::new().layout(BodyLayout::row()).sizing(Sizing::FillWidth).id_salt("share").show(ui, |ui, _| {
                Probe::new(&seen[4]).size(Vec2::new(50.0, 24.0)).id_salt("e").show(ui);
                Probe::new(&seen[5]).size(Vec2::new(30.0, 24.0)).sizing(Sizing::FillWidth).id_salt("f").show(ui);
            });
            Panel::new().layout(BodyLayout::row().align(RowAlign::SpaceBetween)).sizing(Sizing::FillWidth).id_salt("spread").show(ui, |ui, _| {
                Probe::new(&seen[6]).size(Vec2::new(40.0, 18.0)).id_salt("g").show(ui);
                Panel::new().layout(BodyLayout::grid(&COLUMNS)).id_salt("grid").show(ui, |ui, _| {
                    Probe::new(&seen[7]).size(Vec2::new(30.0, 16.0)).id_salt("h").show(ui);
                    Probe::new(&seen[8]).size(Vec2::new(50.0, 22.0)).id_salt("i").show(ui);
                    Probe::new(&seen[9]).size(Vec2::new(45.0, 16.0)).id_salt("j").show(ui);
                    Probe::new(&seen[10]).size(Vec2::new(20.0, 16.0)).id_salt("k").show(ui);
                });
            });
        });
    });
}

fn scene_rects(seen: &[RefCell<Seen>; SCENE_LEAVES]) -> Vec<Rect> {
    seen.iter().map(|seen| seen.borrow().rect).collect()
}

/// What asks for the rerun in [`rerun_frame`].
#[derive(Clone, Copy)]
enum Asker {
    /// Code outside every body reads an inspection record, then points it elsewhere (`inspect::point_at`).
    Edit,
    /// A leaf outside every body reads a bound place (`Bind::bound`), then an editor writes it.
    PlaceEdit,
    /// The same, through a tracked field (`bind_tracked!`).
    TrackedEdit,
    /// The app (`frame::discard_pass`).
    App,
}

/// The inspection record [`Asker::Edit`] reads and points elsewhere.
fn outside_record() -> egui::Id {
    egui::Id::unique("outside record")
}

/// A leaf outside every body that reads `pair.first`, then a fixed-width editor of it that sets it to `set_to`;
/// through a bound place when `place`, else through the tracked field.
fn reader_and_editor(ui: &mut Ui, pair: &RefCell<Tracked<Pair>>, place: bool, set_to: Option<f32>) {
    let mut pair = pair.borrow_mut();
    if place {
        let mut value = pair.first;
        Width { common: Common::new(), value: Bind::bound(&mut value), fixed: None, set_to: None }.id_salt("outside reader").show(ui);
        Width { common: Common::new(), value: Bind::bound(&mut value), fixed: Some(20.0), set_to }.id_salt("outside editor").show(ui);
        return;
    }
    Width { common: Common::new(), value: bind_tracked!(pair => first), fixed: None, set_to: None }.id_salt("outside reader").show(ui);
    Width { common: Common::new(), value: bind_tracked!(pair => first), fixed: Some(20.0), set_to }.id_salt("outside editor").show(ui);
}

/// A settled frame of `show` whose first pass asks for a rerun through `asker`, carrying `events`: its passes and
/// the measuring runs of its last pass.
fn rerun_frame(frames: &mut Frames, asker: Asker, events: Vec<egui::Event>, show: impl Fn(&mut Ui)) -> (usize, Vec<(egui::Id, u32)>) {
    let pair = RefCell::new(Tracked::new(Pair { first: 10.0 }));
    let first = Cell::new(true);
    let passes = frames.frame(events, |ui| {
        show(ui);
        let first = first.replace(false);
        let set_to = first.then(|| pair.borrow().first + 1.0);
        match asker {
            Asker::Edit => {
                let pointed = inspect::pointed(ui.ctx(), outside_record());
                if first {
                    inspect::point_at(ui.ctx(), outside_record(), Some(pointed.map_or(0, |at| at + 1)));
                }
            }
            Asker::PlaceEdit => reader_and_editor(ui, &pair, true, set_to),
            Asker::TrackedEdit => reader_and_editor(ui, &pair, false, set_to),
            Asker::App if first => frame::discard_pass(ui.ctx(), "the test runs the pass again"),
            Asker::App => {}
        }
    });
    (passes, last_pass_measuring_runs(&frames.ctx))
}

/// An edit of a value no body read reruns the pass, and the rerun takes every body's kept transcript: it runs no
/// measuring sweep, and every leaf of the shrinking, sharing, spread and grid bodies, nested, sits where a fresh
/// measurement of the same content puts it.
#[trial]
fn an_edit_rerun_takes_the_kept_transcripts_of_bodies_that_read_nothing_edited() {
    let seen: [RefCell<Seen>; SCENE_LEAVES] = Default::default();
    let mut frames = Frames::new();
    frames.idle(6, |ui| nested_scene(ui, &seen));
    let (passes, runs) = rerun_frame(&mut frames, Asker::Edit, vec![], |ui| nested_scene(ui, &seen));
    let rects = scene_rects(&seen);
    assert_eq!(passes, 2, "the edit reruns the pass");
    assert!(runs.is_empty(), "the rerun pass takes every kept transcript instead of measuring: {runs:?}");
    let fresh_seen: [RefCell<Seen>; SCENE_LEAVES] = Default::default();
    let mut fresh = Frames::new();
    fresh.idle(6, |ui| nested_scene(ui, &fresh_seen));
    assert_eq!(rects, scene_rects(&fresh_seen), "the reused layout equals a fresh measurement");
    assert!(rects[5].width() > 30.0, "the sharing row gave its filling leaf the rest: {:?}", rects[5]);
}

/// A rerun an app asks for, or one after an edit of a bound place or a tracked field, which content can read without
/// a binding, can show state no read record holds, so it measures every body again.
#[trial]
fn an_app_rerun_or_a_rerun_after_an_unmediated_edit_measures_every_body_again() {
    let cases =
        [(Asker::App, "the app's rerun"), (Asker::PlaceEdit, "the rerun after a place edit"), (Asker::TrackedEdit, "the rerun after a tracked edit")];
    for (asker, case) in cases {
        let seen: [RefCell<Seen>; SCENE_LEAVES] = Default::default();
        let mut frames = Frames::new();
        frames.idle(6, |ui| nested_scene(ui, &seen));
        let (passes, runs) = rerun_frame(&mut frames, asker, vec![], |ui| nested_scene(ui, &seen));
        assert_eq!(passes, 2, "{case} runs a second pass");
        assert!(runs.len() >= 6, "{case} measures every body: {runs:?}");
    }
}

/// An egui plugin that asks for a discard in its end hook, once, after the runtime's end hook has run.
struct LateDiscard(Arc<AtomicUsize>);

impl egui::Plugin for LateDiscard {
    fn debug_name(&self) -> &'static str {
        "late discard"
    }

    fn on_end_pass(&mut self, ui: &mut Ui) {
        if self.0.fetch_add(1, Ordering::Relaxed) == 0 {
            ui.ctx().request_discard("a plugin changed state");
        }
    }
}

/// A plugin registered after the runtime that asks for a discard in the same pass as an edit can show state no read
/// record holds, so the rerun measures every body again.
#[trial]
fn an_edit_rerun_with_a_late_plugin_discard_measures_every_body_again() {
    let seen: [RefCell<Seen>; SCENE_LEAVES] = Default::default();
    let mut frames = Frames::new();
    frames.idle(6, |ui| nested_scene(ui, &seen));
    frames.ctx.add_plugin(LateDiscard(Arc::new(AtomicUsize::new(0))));
    let (passes, runs) = rerun_frame(&mut frames, Asker::Edit, vec![], |ui| nested_scene(ui, &seen));
    assert_eq!(passes, 2, "the edit and the plugin rerun the pass");
    assert!(runs.len() >= 6, "the rerun after the plugin's discard measures every body: {runs:?}");
}

/// An edit rerun in frames that carry pointer input keeps the layout a fresh measurement gives, wherever the pointer
/// is.
#[trial]
fn an_edit_rerun_after_input_keeps_the_layout_a_fresh_measurement_gives() {
    let seen: [RefCell<Seen>; SCENE_LEAVES] = Default::default();
    let mut frames = Frames::new();
    frames.idle(6, |ui| nested_scene(ui, &seen));
    let fresh_seen: [RefCell<Seen>; SCENE_LEAVES] = Default::default();
    let mut fresh = Frames::new();
    fresh.idle(6, |ui| nested_scene(ui, &fresh_seen));
    for at in [Pos2::new(20.0, 10.0), Pos2::new(250.0, 60.0), Pos2::new(5.0, 390.0)] {
        rerun_frame(&mut frames, Asker::Edit, vec![pointer::moved(at)], |ui| nested_scene(ui, &seen));
        assert_eq!(scene_rects(&seen), scene_rects(&fresh_seen), "the layout after a rerun with the pointer at {at:?} equals a fresh measurement");
    }
}

#[derive(PlainData)]
struct Pair {
    first: f32,
}

/// A block 40 points wide plus 10 for each step the inspection record `key` points at.
fn pointed_block(ui: &mut Ui, key: egui::Id) {
    let steps = inspect::pointed(ui.ctx(), key).unwrap_or(0) as f32;
    Block::new(Vec2::new(40.0 + 10.0 * steps, 12.0)).show(ui);
}

/// A body whose content starts to read another value of the same size keeps its kept transcript, which records the
/// first value only. An edit of the new value later in that pass still measures the body again in the rerun, which
/// shows the edited size in the frame.
#[trial]
fn an_edit_of_a_value_the_real_run_read_measures_the_body_again() {
    let (first, second) = (egui::Id::unique("first record"), egui::Id::unique("second record"));
    let body_seen = RefCell::new(Seen::default());
    let rect = Cell::new(Rect::NOTHING);
    let show = |ui: &mut Ui, reads_second: bool, point_to: Option<usize>| {
        in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 300.0)), |ui| {
            let shown = Panel::new().layout(BodyLayout::row()).seen(&body_seen).id_salt("switching").show(ui, |ui, _| {
                pointed_block(ui, if reads_second { second } else { first });
            });
            rect.set(shown.rect);
            if let Some(at) = point_to {
                inspect::point_at(ui.ctx(), second, Some(at));
            }
        });
    };
    let mut frames = Frames::new();
    frames.idle(6, |ui| show(ui, false, None));
    let mut point_to = Some(9);
    let passes = frames.frame(vec![], |ui| show(ui, true, point_to.take()));
    let runs = last_pass_measuring_runs(&frames.ctx);
    assert_eq!(passes, 2, "the edit reruns the pass");
    assert!(measured(&runs, &body_seen), "the rerun measures the body whose real run read the edited value: {runs:?}");
    assert!((rect.get().width() - 130.0).abs() < 0.5, "the body shows the edited width in the frame: {:?}", rect.get());
}

/// Whether `runs` holds a measuring run of the body whose record is `body`.
fn measured(runs: &[(egui::Id, u32)], body: &RefCell<Seen>) -> bool {
    let id = body.borrow().id;
    assert!(id.is_some(), "the body showed");
    runs.iter().any(|(run, _)| Some(*run) == id)
}

/// A rerun measures again a body whose content read a framework input (the focus), which can differ between passes,
/// and lets a sibling body that read none take its kept transcript.
#[trial]
fn a_rerun_that_may_deliver_input_measures_the_bodies_that_read_input() {
    let (sensing, plain) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()));
    let (sensing_body, plain_body) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()));
    let show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 300.0)), |ui| {
            Panel::new().layout(BodyLayout::row()).seen(&sensing_body).id_salt("sensing").show(ui, |ui, _| {
                let width = if craft_ui::runtime::focus::has_any(ui.ctx()) { 90.0 } else { 40.0 };
                Probe::new(&sensing).size(Vec2::new(width, 12.0)).id_salt("focus probe").show(ui);
            });
            Panel::new().layout(BodyLayout::row()).seen(&plain_body).id_salt("plain").show(ui, |ui, _| {
                Probe::new(&plain).size(Vec2::new(70.0, 12.0)).id_salt("probe").show(ui);
            });
        });
    };
    let mut frames = Frames::new();
    frames.idle(6, show);
    let (passes, runs) = rerun_frame(&mut frames, Asker::Edit, vec![], show);
    assert_eq!(passes, 2, "the edit reruns the pass");
    assert!(measured(&runs, &sensing_body), "the body that read the focus measures again: {runs:?}");
    assert!(!measured(&runs, &plain_body), "the body that read no input takes its kept transcript: {runs:?}");
    assert!((sensing.borrow().rect.width() - 40.0).abs() < 0.5, "nothing holds focus: {:?}", sensing.borrow().rect);
}

/// A leaf as wide as its bound value, or as `fixed` when given; it sets its value to `set_to` when given.
#[derive(Component)]
struct Width<'a> {
    #[common]
    common: Common,
    value: Bind<'a, f32>,
    fixed: Option<f32>,
    set_to: Option<f32>,
}

impl Component for Width<'_> {
    const ROLE: Role = Role::None;
    type Style = PlainStyle;
    type Output = EditResponse<f32>;

    fn style(_: &StyleCx<'_>, _: WidthStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(self.fixed.unwrap_or_else(|| cx.value().copied().unwrap_or(0.0)), 10.0)
    }

    fn bind(&mut self) -> Option<BindMut<'_, f32>> {
        Some(self.value.reborrow())
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if let Some(to) = self.set_to.take() {
            cx.set(to);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<f32> {
        cx.edit_response()
    }
}

/// An edit of a value one body's measuring run read, made after that body ran, reruns the pass: the rerun measures
/// that body again and shows the new value in the same frame, in two passes, while a sibling body beside it that read
/// nothing edited takes its kept transcript. The layout equals a fresh measurement of the edited content.
#[trial]
fn an_edit_rerun_measures_only_the_bodies_that_read_the_edited_value() {
    let record = egui::Id::unique("read record");
    let sibling = RefCell::new(Seen::default());
    let (reader_body, sibling_body) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()));
    let reader_rect = Cell::new(Rect::NOTHING);
    // `before` points the record before anything reads it, `after` once the reader body ran.
    let show = |ui: &mut Ui, before: Option<usize>, after: Option<usize>| {
        in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 300.0)), |ui| {
            if let Some(at) = before {
                inspect::point_at(ui.ctx(), record, Some(at));
            }
            let shown = Panel::new().layout(BodyLayout::row()).seen(&reader_body).id_salt("reader").show(ui, |ui, _| {
                pointed_block(ui, record);
            });
            reader_rect.set(shown.rect);
            Panel::new().layout(BodyLayout::row()).seen(&sibling_body).id_salt("sibling").show(ui, |ui, _| {
                Probe::new(&sibling).size(Vec2::new(70.0, 12.0)).id_salt("probe").show(ui);
            });
            if let Some(at) = after {
                inspect::point_at(ui.ctx(), record, Some(at));
            }
        });
    };
    let mut frames = Frames::new();
    frames.idle(6, |ui| show(ui, None, None));
    let mut after = Some(11);
    let passes = frames.frame(vec![], |ui| show(ui, None, after.take()));
    let runs = last_pass_measuring_runs(&frames.ctx);
    assert_eq!(passes, 2, "the edit reruns the pass once, which shows the new value");
    assert!(measured(&runs, &reader_body), "the rerun measures the body that read the edited value: {runs:?}");
    assert!(!measured(&runs, &sibling_body), "the sibling that read nothing edited takes its kept transcript: {runs:?}");
    assert!((reader_rect.get().width() - 150.0).abs() < 0.5, "the reader shows the edited width in the frame: {:?}", reader_rect.get());
    let edited = (reader_rect.get(), sibling.borrow().rect);
    let mut fresh = Frames::new();
    fresh.idle(6, |ui| show(ui, Some(11), None));
    assert_eq!((reader_rect.get(), sibling.borrow().rect), edited, "the layout after the rerun equals a fresh measurement");
}

/// An edit of a value read only inside a measurement nested in an enclosing body's real run (a hidden page's body)
/// reruns the pass, and the rerun measures the enclosing body again: its layout equals a fresh measurement of the
/// edited content.
#[trial]
fn an_edit_of_a_value_a_nested_measurement_read_measures_the_enclosing_body_again() {
    let record = egui::Id::unique("nested record");
    let outer_body = RefCell::new(Seen::default());
    let outer_rect = Cell::new(Rect::NOTHING);
    // The hidden page's body reads the record when `reads`, which starts in the frame of the edit.
    let show = |ui: &mut Ui, reads: bool, before: Option<usize>, after: Option<usize>| {
        in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 300.0)), |ui| {
            if let Some(at) = before {
                inspect::point_at(ui.ctx(), record, Some(at));
            }
            let outer = Panel::new().layout(BodyLayout::row()).seen(&outer_body).id_salt("outer").show(ui, |ui, _| {
                Pages::new("pages", &[0, 1], &0).show(ui, |ui, page| {
                    if *page == 0 {
                        Block::new(Vec2::new(40.0, 12.0)).show(ui);
                        return;
                    }
                    Panel::new().layout(BodyLayout::row()).id_salt("hidden").show(ui, |ui, _| {
                        let steps = if reads { inspect::pointed(ui.ctx(), record).unwrap_or(0) } else { 0 };
                        Block::new(Vec2::new(40.0 + 10.0 * steps as f32, 12.0)).show(ui);
                    });
                });
            });
            outer_rect.set(outer.rect);
            if let Some(at) = after {
                inspect::point_at(ui.ctx(), record, Some(at));
            }
        });
    };
    let mut frames = Frames::new();
    frames.idle(6, |ui| show(ui, false, None, None));
    let mut after = Some(11);
    let passes = frames.frame(vec![], |ui| show(ui, true, None, after.take()));
    let runs = last_pass_measuring_runs(&frames.ctx);
    let edited = outer_rect.get();
    assert_eq!(passes, 2, "the edit reruns the pass");
    assert!(measured(&runs, &outer_body), "the rerun measures the enclosing body: {runs:?}");
    assert!((edited.width() - 150.0).abs() < 0.5, "the enclosing body takes the edited width of the hidden page in the frame: {edited:?}");
    let mut fresh = Frames::new();
    fresh.idle(6, |ui| show(ui, true, Some(11), None));
    assert_eq!(outer_rect.get(), edited, "the layout after the rerun equals a fresh measurement");
}

/// Changing whether a row fills its room invalidates its same-pass measurement, in either order.
#[trial]
fn width_proposals_do_not_reuse_content_width_measurements() {
    use craft_behavior::Proposal;

    for proposals in [[Proposal::Ideal, Proposal::Width(480.0)], [Proposal::Width(480.0), Proposal::Ideal]] {
        let mut frames = Frames::new();
        frames.frame(vec![], |ui| {
            let room = Rect::from_min_size(ui.cursor().min, Vec2::new(480.0, f32::INFINITY));
            ui.scope_builder(egui::UiBuilder::new().max_rect(room), |ui| {
                Panel::new().layout(BodyLayout::row()).id_salt("content parent").show(ui, |ui, _| {
                    let runs = Cell::new(0);
                    let measure = |salt: &str, proposal| {
                        let mut row = Panel::new().id_salt(salt).layout(BodyLayout::row()).sizing(Sizing::FillWidth);
                        row.measure_in(ui, proposal, |ui, _| {
                            runs.set(runs.get() + 1);
                            Block::new(Vec2::new(10.0, 20.0)).sizing(Sizing::FillWidth).show(ui);
                            Block::new(Vec2::new(100.0, 20.0)).show(ui);
                        })
                    };
                    let expected = measure("fresh", proposals[1]);
                    let before = runs.get();
                    assert_eq!(measure("fresh", proposals[1]), expected);
                    let compatible_runs = runs.get() - before;
                    measure("reused", proposals[0]);
                    let actual = measure("reused", proposals[1]);
                    assert_eq!(actual, expected, "a prior {:?} must not change {:?}", proposals[0], proposals[1]);
                    let before = runs.get();
                    assert_eq!(measure("reused", proposals[1]), expected, "matching width states still serve the same size");
                    assert_eq!(runs.get() - before, compatible_runs, "repeated proposals retain the fresh row's reuse behavior");
                    let ideal = measure("ideal", Proposal::Ideal);
                    assert_eq!(measure("unbounded", Proposal::Width(f32::INFINITY)), ideal, "an infinite proposal does not give a width");
                    let wide = measure("wide", Proposal::Width(480.0));
                    assert!(wide.x > ideal.x * 2.0, "the width proposal gives filling content more room: {wide:?}, {ideal:?}");
                    // Measurements allocate nothing. Keep the content-sized parent at the same width in its real run.
                    Block::new(Vec2::new(480.0, 10.0)).show(ui);
                });
            });
        });
    }
}
