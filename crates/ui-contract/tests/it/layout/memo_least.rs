use craft_behavior::{Proposal, Sense};
use craft_ui::contract::{
    Common, Component, ContainerProps, Cx, MeasureCx, MemoProps, MemoView, Props as _, Role, Show as _, ShowContainer as _, Sizing,
};
use craft_ui::layout::BodyLayout;
use craft_ui::style::StyleCx;
use craft_ui::testing::layout::Block;
use craft_ui::testing::{Frames, trial};
use craft_ui_test_kit::body::Slab;
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Rect, Response, Ui, Vec2};
use std::cell::{Cell, RefCell};

/// A filling leaf whose `Proposal::Min` answer is `least` plus `share` of the column around it.
#[derive(Component)]
struct Floor {
    #[common]
    common: Common,
    least: f32,
    share: f32,
}

impl Component for Floor {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: FloorStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        if cx.proposal == Proposal::Min {
            let column = cx.column_room().unwrap_or(0.0);
            return Vec2::new(self.least + self.share * column, 20.0);
        }
        Vec2::new(cx.room.unwrap_or(180.0).min(180.0), 20.0)
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn update(&mut self, _: &mut Cx<'_, Self>) {}

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

#[derive(MemoProps)]
struct FloorView {
    least: u32,
    /// The share of the column the least takes, in percent.
    share: u32,
    /// A prop the leaf does not read: a new value gives the view new props and leaves its least as it was.
    tag: u32,
}

fn floor_view(props: &mut FloorView, ui: &mut Ui) -> Rect {
    Floor { common: Common::new(), least: props.least as f32, share: props.share as f32 / 100.0 }
        .sizing(Sizing::FillWidth)
        .id_salt("floor")
        .show(ui)
        .rect
}

fn row_with_floor(leaf: f32, least: u32) -> impl Fn(&mut Ui) -> Vec<Rect> {
    row_with_share(leaf, FloorView { least, share: 0, tag: 0 })
}

fn row_with_share(leaf: f32, props: FloorView) -> impl Fn(&mut Ui) -> Vec<Rect> {
    let FloorView { least, share, tag } = props;
    move |ui: &mut Ui| {
        let rects = RefCell::new(Vec::new());
        let block = |ui: &mut Ui, size: Vec2| {
            let rect = Block::new(size).show(ui).rect;
            if !ui.is_sizing_pass() {
                rects.borrow_mut().push(rect);
            }
        };
        let at = Rect::from_min_size(ui.cursor().min, Vec2::new(300.0, 200.0));
        let _ = Slab::new(ContainerProps::new().sizing(Sizing::Fill)).id_salt("outer").show_at(ui, at, |ui, _| {
            block(ui, Vec2::new(60.0, 20.0));
            Slab::new(ContainerProps::new().sizing(Sizing::FillWidth).layout(BodyLayout::row())).id_salt("inner").show(ui, |ui, _| {
                Slab::new(ContainerProps::new()).id_salt("pair").show(ui, |ui, _| {
                    block(ui, Vec2::new(80.0, 20.0));
                    block(ui, Vec2::new(leaf, 20.0));
                });
                let floor = MemoView::new("floor", FloorView { least, share, tag }, floor_view).show(ui);
                let after =
                    Floor { common: Common::new(), least: 0.0, share: 0.0 }.sizing(Sizing::FillWidth).fill_weight(39.0).id_salt("after").show(ui);
                if !ui.is_sizing_pass() {
                    rects.borrow_mut().extend(floor.into_iter().chain([after.rect]));
                }
            });
            block(ui, Vec2::new(70.0, 25.0));
        });
        rects.into_inner()
    }
}

/// A filling leaf in a memoized view whose least reads the column around it takes a new least in the frame its view
/// gets the new props, and lays out as a fresh context does; the frame after it with the same props runs one pass.
/// A least changed again in the very next frame is a repeat change like any other: gated, it lays out fresh on
/// the repaint pass after it instead of asking for its own discard pass.
#[trial]
fn a_filling_leaf_in_a_memoized_view_takes_a_new_least_by_the_next_frame() {
    let mut failures = Vec::new();
    let state = Cell::new((40.0, 10));
    let last = RefCell::new(Vec::new());
    let show = |ui: &mut Ui| {
        let (leaf, least) = state.get();
        *last.borrow_mut() = row_with_floor(leaf, least)(ui);
    };
    let mut frames = Frames::new();
    frames.idle(4, show);
    for (i, (leaf, least)) in [(60.0, 10), (60.0, 160), (60.0, 10)].into_iter().enumerate() {
        state.set((leaf, least));
        let changed_passes = frames.frame(vec![], show);
        if changed_passes > 2 {
            failures.push(format!("least {least}: the frame with the change ran {changed_passes} passes"));
        }
        let mut fresh_frames = Frames::new();
        let fresh = RefCell::new(Vec::new());
        fresh_frames.idle(4, |ui| *fresh.borrow_mut() = row_with_floor(leaf, least)(ui));
        if i == 0 && *last.borrow() != *fresh.borrow() {
            failures.push(format!("least {least}: the first change did not place fresh in its own frame"));
        }
        let passes = frames.frame(vec![], show);
        if passes != 1 {
            failures.push(format!("least {least}: the settled frame after it ran {passes} passes"));
        }
        if *last.borrow() != *fresh.borrow() {
            failures.push(format!("least {least}: {:?} vs fresh {:?}", last.borrow(), fresh.borrow()));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// A least that changes on every frame behind its memoized view's boundary asks for its discard pass when it
/// first changes and for none while it keeps changing — least mismatches are gated like any other change, so
/// the ungated ask cannot repaint forever behind the boundary. A gated change still asks egui for one repaint
/// pass, and once settled the leaf lands where a fresh measurement places it.
#[trial]
fn a_least_changing_every_frame_asks_once_and_settles_by_a_repaint_pass() {
    let state = Cell::new((60.0, 10));
    let last = RefCell::new(Vec::new());
    let show = |ui: &mut Ui| {
        let (leaf, least) = state.get();
        *last.borrow_mut() = row_with_floor(leaf, least)(ui);
    };
    let mut frames = Frames::new();
    frames.idle(4, show);

    let mut alternating = Vec::new();
    for least in [160, 10, 160, 10] {
        state.set((60.0, least));
        alternating.push(frames.frame(vec![], show));
    }
    assert!(alternating[0] <= 2, "the first change asks at most its discard pass: {alternating:?}");
    assert!(alternating[1..].iter().all(|passes| *passes == 1), "consecutive changes ask for none: {alternating:?}");
    assert!(frames.repaint_delay().is_some(), "a gated least change asks egui for one repaint pass");

    frames.frame(vec![], show);
    let mut fresh_frames = Frames::new();
    let fresh = RefCell::new(Vec::new());
    fresh_frames.idle(4, |ui| *fresh.borrow_mut() = row_with_floor(60.0, 10)(ui));
    assert_eq!(*last.borrow(), *fresh.borrow(), "the pass after the last gated change already places fresh");
    for _ in 0..2 {
        if frames.repaint_delay().is_none() {
            break;
        }
        frames.frame(vec![], show);
    }
    assert_eq!(frames.repaint_delay(), None, "settled: no further repaint is requested");
}

/// Two memoized views whose leasts both change on the same frames: the first change of each asks,
/// later changes gate — for both views in the same pass. Each gated change notes its own run record,
/// so on the pass after its gated change neither view replays its stale rect.
#[trial]
fn two_leasts_changing_every_frame_each_ask_once_and_settle_fresh() {
    let state = Cell::new((10_u32, 10_u32));
    let render = |ui: &mut Ui| -> Vec<Rect> {
        let (a, b) = state.get();
        let rects = RefCell::new(Vec::new());
        let block = |ui: &mut Ui, size: Vec2| {
            let rect = Block::new(size).show(ui).rect;
            if !ui.is_sizing_pass() {
                rects.borrow_mut().push(rect);
            }
        };
        let at = Rect::from_min_size(ui.cursor().min, Vec2::new(300.0, 200.0));
        let _ = Slab::new(ContainerProps::new().sizing(Sizing::Fill)).id_salt("outer").show_at(ui, at, |ui, _| {
            block(ui, Vec2::new(60.0, 20.0));
            Slab::new(ContainerProps::new().sizing(Sizing::FillWidth).layout(BodyLayout::row())).id_salt("inner").show(ui, |ui, _| {
                Slab::new(ContainerProps::new()).id_salt("pair").show(ui, |ui, _| {
                    block(ui, Vec2::new(80.0, 20.0));
                    block(ui, Vec2::new(60.0, 20.0));
                });
                let fa = MemoView::new("floor_a", FloorView { least: a, share: 0, tag: 0 }, floor_view).show(ui);
                let fb = MemoView::new("floor_b", FloorView { least: b, share: 0, tag: 0 }, floor_view).show(ui);
                let after =
                    Floor { common: Common::new(), least: 0.0, share: 0.0 }.sizing(Sizing::FillWidth).fill_weight(39.0).id_salt("after").show(ui);
                if !ui.is_sizing_pass() {
                    rects.borrow_mut().extend(fa.into_iter().chain(fb).chain([after.rect]));
                }
            });
            block(ui, Vec2::new(70.0, 25.0));
        });
        rects.into_inner()
    };
    let last = RefCell::new(Vec::new());
    let show = |ui: &mut Ui| *last.borrow_mut() = render(ui);
    let mut frames = Frames::new();
    frames.idle(4, show);

    let mut alternating = Vec::new();
    for both in [160_u32, 10, 160, 10] {
        state.set((both, both));
        alternating.push(frames.frame(vec![], show));
    }
    assert!(alternating[0] <= 2, "the first change asks at most its discard pass: {alternating:?}");
    assert!(alternating[1..].iter().all(|passes| *passes == 1), "consecutive changes ask for none: {alternating:?}");
    assert!(frames.repaint_delay().is_some(), "a gated least change asks egui for one repaint pass");

    frames.frame(vec![], show);
    let mut fresh_frames = Frames::new();
    let fresh = RefCell::new(Vec::new());
    fresh_frames.idle(4, |ui| *fresh.borrow_mut() = render(ui));
    assert_eq!(*last.borrow(), *fresh.borrow(), "both views place fresh on the pass after their gated changes");
    for _ in 0..2 {
        if frames.repaint_delay().is_none() {
            break;
        }
        frames.frame(vec![], show);
    }
    assert_eq!(frames.repaint_delay(), None, "settled: no further repaint is requested");
}

/// A filling leaf in a memoized view whose least is a share of the column around it, where the column the real run
/// sees differs from the one its kept least was taken under: when the view gets new props that leave the least as it
/// was, the leaf is asked for its least again under the column it read then, so the frame runs one pass and lays out
/// as a fresh context does.
#[trial]
fn a_least_that_reads_the_column_is_asked_again_under_the_column_it_read() {
    let mut failures = Vec::new();
    let tag = Cell::new(0);
    let last = RefCell::new(Vec::new());
    let props = |tag| FloorView { least: 10, share: 25, tag };
    let show = |ui: &mut Ui| *last.borrow_mut() = row_with_share(60.0, props(tag.get()))(ui);
    let mut frames = Frames::new();
    frames.idle(4, show);
    let mut fresh_frames = Frames::new();
    let fresh = RefCell::new(Vec::new());
    fresh_frames.idle(4, |ui| *fresh.borrow_mut() = row_with_share(60.0, props(0))(ui));
    for next in 1..4 {
        tag.set(next);
        let passes = frames.frame(vec![], show);
        if passes != 1 {
            failures.push(format!("tag {next}: the frame with the new props ran {passes} passes"));
        }
        if *last.borrow() != *fresh.borrow() {
            failures.push(format!("tag {next}: {:?} vs fresh {:?}", last.borrow(), fresh.borrow()));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}
