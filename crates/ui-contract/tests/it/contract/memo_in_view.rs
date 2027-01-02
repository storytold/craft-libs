//! Which memoized views run as their room and the visible part of it change.

use craft_ui::contract::{ContainerProps, MemoProps, MemoView, Props as _, Scroll, Show as _, ShowContainer as _};
use craft_ui::layout::BodyLayout;
use craft_ui::testing::layout::in_region;
use craft_ui::testing::{Frames, MemoRun, last_frame_memo_runs, trial};
use craft_ui_test_kit::body::Slab;
use craft_ui_test_kit::contract::{Panel, Probe, Seen};
use egui::{Pos2, Rect, Ui, Vec2};
use std::cell::RefCell;

const VIEW: Vec2 = Vec2::new(200.0, 100.0);

/// A view that shows one probe.
#[derive(MemoProps)]
struct Fresh {
    width: f32,
}

fn fresh(props: &mut Fresh, ui: &mut Ui) {
    let seen = RefCell::new(Seen::default());
    Probe::new(&seen).size(Vec2::new(props.width, 20.0)).id_salt("content").show(ui);
}

/// A vertical list whose row puts the view `lead` points from the view's start edge, at a fractional origin.
fn list(ui: &mut Ui, lead: f32) {
    in_region(ui, Rect::from_min_size(Pos2::new(10.25, 10.0), VIEW), |ui| {
        Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id_salt("list").show(ui, |ui, _| {
            Panel::new().layout(BodyLayout::row()).id_salt("row").show(ui, |ui, _| {
                let seen = RefCell::new(Seen::default());
                Probe::new(&seen).size(Vec2::new(lead, 20.0)).id_salt("lead").show(ui);
                let _ = MemoView::new("view", Fresh { width: 40.0 }, fresh).show(ui);
            });
        });
    });
}

/// The view runs in the first frame wherever its start lies across the scrolled axis: at the view's start edge, and
/// past its end edge, where no extent of its own could meet the view yet.
#[trial]
fn a_never_sized_view_runs_whatever_its_place_across_the_scrolled_axis() {
    for lead in [0.0, VIEW.x + 3.0] {
        let mut frames = Frames::new();
        frames.frame(vec![], |ui| list(ui, lead));
        let runs: Vec<MemoRun> =
            last_frame_memo_runs(&frames.ctx).into_iter().filter(|(name, _, _)| name.contains("Fresh")).map(|(_, _, run)| run).collect();
        assert!(runs.contains(&MemoRun::Ran), "lead {lead}: the view ran: {runs:?}");
    }
}

/// The window narrows while a fixed-width panel follows its right edge. The top of a button stays
/// above the clip, so its drawing, bounds and pointer target can all move by the same distance.
#[trial]
fn a_partly_visible_button_follows_its_panel_without_rebuilding() {
    use craft_ui::contract::{Outbox, Role};
    use craft_ui::testing::{audit_replays, pointer};
    use egui::{Color32, pos2, vec2};
    use std::cell::Cell;

    fn button(clicked: &mut Outbox<'_, ()>, ui: &mut Ui) -> Rect {
        let seen = RefCell::new(Seen::default());
        let rect = Probe::new(&seen).size(vec2(48.0, 40.0)).id_salt("button").show(ui).rect;
        ui.painter().rect_filled(rect, 0.0, Color32::WHITE);
        if seen.borrow().activations > 0 {
            clicked.send(());
        }
        rect
    }

    for audit in [false, true] {
        let mut frames = Frames::new();
        audit_replays(&frames.ctx, audit);
        let clip_top = Cell::new(0.0);
        let shown = Cell::new(Rect::NOTHING);
        let clicks = Cell::new(0);
        let mut show = |ui: &mut Ui| {
            let mut clip = ui.ctx().content_rect();
            clip.min.y = clip_top.get();
            let panel = Rect::from_min_size(pos2(clip.right() - 140.0, -8.0), vec2(120.0, 64.0));
            in_region(ui, panel, |ui| {
                ui.set_clip_rect(clip);
                let mut sent = Vec::new();
                let rect = MemoView::new("row", Outbox::new(&mut sent), button).show(ui).expect("the button took its place");
                shown.set(rect);
                clicks.set(clicks.get() + sent.len());
            });
        };
        frames.window(vec2(640.0, 400.0));
        frames.idle(4, &mut show);
        let before = shown.get();
        assert!(before.top() < clip_top.get() && before.bottom() > clip_top.get());

        frames.window(vec2(540.0, 400.0));
        frames.frame(vec![], &mut show);
        let runs: Vec<_> = last_frame_memo_runs(&frames.ctx).into_iter().map(|(_, _, run)| run).collect();
        assert_eq!(runs, [MemoRun::Replayed], "the cut across the button stayed in place");
        let moved = shown.get();
        assert_eq!(moved, before.translate(vec2(-100.0, 0.0)));
        let visible = moved.intersect(frames.ctx.content_rect());
        let tree = frames.platform_tree();
        let key = tree.with_role(Role::BUTTON)[0];
        assert_eq!(tree.bounds_of(key), Some(visible), "the platform hit-tests only the visible part");
        assert!(frames.shape_bounds().contains(&visible), "paint follows the same clipped bounds");

        clip_top.set(visible.center().y);
        frames.frame(vec![], &mut show);
        assert!(last_frame_memo_runs(&frames.ctx).iter().any(|(_, _, run)| *run == MemoRun::Ran), "a different cut runs the view");
        let cut = frames.platform_tree().bounds_of(key).expect("part remains visible");
        assert!(cut.height() < visible.height());
        pointer::click(&mut frames, cut.center(), &mut show);
        assert_eq!(clicks.get(), 1, "the moved button activates once");
    }
}
