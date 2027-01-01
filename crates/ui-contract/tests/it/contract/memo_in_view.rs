//! A memoized view in a scroll area that no pass has sized yet: only its place along the axes the area scrolls decides
//! whether it runs, so where layout rounds it across those axes never keeps it from running and being measured.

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
