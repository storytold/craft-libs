//! A layer kept above another (`Overlay::above`): egui keeps it right after its parent, under a window shown over that
//! parent, moving with the parent when it is raised, and a replayed frame keeps it there.

use craft_ui::contract::{ContainerProps, MemoView, Mount, Overlay, Props as _, ShowContainer as _, Sizing};
use craft_ui::testing::{Frames, in_audit_run, trial};
use craft_ui_test_kit::body::Slab;
use egui::{LayerId, Pos2, Rect, Sense, Ui, Vec2};
use std::cell::Cell;

/// The runs of the view (not the audit's), and the layers of the two windows and the mark, as its last run showed them.
type Seen = (u32, Option<LayerId>, Option<LayerId>, Option<LayerId>);

thread_local! {
    static SEEN: Cell<Seen> = const { Cell::new((0, None, None, None)) };
}

/// A window at `rect` named `salt`, holding a block; the layer it shows on.
fn window(ui: &mut Ui, salt: &str, overlay: Overlay) -> Option<LayerId> {
    let mut layer = None;
    Slab::new(ContainerProps::new().mount(Mount::Layer(overlay)).sizing(Sizing::Content)).id_salt(salt).show(ui, |ui, _| {
        let _ = ui.allocate_exact_size(Vec2::new(80.0, 40.0), Sense::hover());
        layer = Some(ui.layer_id());
    });
    layer
}

/// Window A, the mark kept above it, then window B over A.
fn floats(_: &mut u32, ui: &mut Ui) {
    let a = window(ui, "a", Overlay::floating().placed(Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::new(200.0, 150.0))));
    let mark =
        a.and_then(|a| window(ui, "mark", Overlay::tooltip().above(a).placed(Rect::from_min_size(Pos2::new(30.0, 30.0), Vec2::new(60.0, 30.0)))));
    let b = window(ui, "b", Overlay::floating().placed(Rect::from_min_size(Pos2::new(120.0, 60.0), Vec2::new(200.0, 150.0))));
    // A run of the replay audit is no run of the view's own: it counts none, as the framework's counters do.
    let run = u32::from(!in_audit_run(ui.ctx()));
    SEEN.with(|seen| seen.set((seen.get().0 + run, a, mark, b)));
}

/// The place of each of `layers` in egui's order, bottom first.
fn places(frames: &Frames, layers: [LayerId; 3]) -> [usize; 3] {
    let order: Vec<LayerId> = frames.ctx.memory(|memory| memory.layer_ids().collect());
    layers.map(|layer| order.iter().position(|at| *at == layer).expect("the layer is in egui's order"))
}

#[trial]
fn a_layer_kept_above_a_window_stays_right_above_it_on_replayed_frames() {
    let raise = Cell::new(false);
    let mut show = |ui: &mut Ui| {
        let _ = MemoView::new("floats", 0u32, floats).show(ui);
        if raise.replace(false) {
            ui.ctx().move_to_top(SEEN.with(Cell::get).1.expect("window A shows"));
        }
    };
    let mut frames = Frames::new();
    frames.idle(4, &mut show);
    let (runs, a, mark, b) = SEEN.with(Cell::get);
    let [a, mark, b] = [a, mark, b].map(|layer| layer.expect("each layer shows"));
    assert_eq!(mark.order, a.order, "the mark shows in its window's order");
    let [at_a, at_mark, at_b] = places(&frames, [a, mark, b]);
    assert_eq!((at_mark, at_b), (at_a + 1, at_a + 2), "the mark is right above A and under B, shown over A");

    frames.idle(3, &mut show);
    assert_eq!(SEEN.with(Cell::get).0, runs, "idle frames replay the view");
    let [at_a, at_mark, at_b] = places(&frames, [a, mark, b]);
    assert_eq!((at_mark, at_b), (at_a + 1, at_a + 2), "a replayed frame keeps the mark right above A");

    raise.set(true);
    frames.idle(2, &mut show);
    let [at_a, at_mark, at_b] = places(&frames, [a, mark, b]);
    assert_eq!((at_a, at_mark), (at_b + 1, at_b + 2), "raising A over B takes the mark with it");
}
