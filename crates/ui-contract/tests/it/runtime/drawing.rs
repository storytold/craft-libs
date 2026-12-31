//! What a thread that runs no pass reads of the passes (`WindowHost::drawing`).

use craft_ui_contract::runtime::windows::WindowHost;
use craft_ui_contract::testing::{Frames, trial};
use egui::{Context, ViewportBuilder, ViewportId};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};

/// Whether a pass runs, and how many root passes have ended, as another thread reads them now.
fn read(ctx: &Context) -> (bool, u64) {
    let host = WindowHost::of(ctx);
    let drawing = std::thread::spawn(move || host.drawing()).join().expect("another thread may ask");
    (drawing.in_pass, drawing.root_passes)
}

#[trial]
fn another_thread_reads_whether_a_pass_runs_and_how_many_ended() {
    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    assert_eq!(read(&ctx), (false, 0));
    let mut inside = Vec::new();
    let passes = frames.frame(vec![], |ui| {
        inside.push(read(ui.ctx()));
        ui.ctx().show_viewport_immediate(ViewportId::from_hash_of("child"), ViewportBuilder::default(), |ui, _| inside.push(read(ui.ctx())));
        inside.push(read(ui.ctx()));
    });
    assert!(inside[..3].iter().all(|seen| *seen == (true, 0)), "a nested pass that ends leaves the root's running: {inside:?}");
    assert_eq!(read(&ctx), (false, passes as u64), "a child's passes are not counted");
}

/// A child's pass that a caught panic left open ends with the root's.
#[trial]
fn a_caught_panic_leaves_no_pass_running_for_good() {
    let mut frames = Frames::new();
    frames.frame(vec![], |ui| {
        let ctx = ui.ctx().clone();
        // Unwinds as a panic does, without a message in the test's output.
        let child = || {
            ctx.show_viewport_immediate(ViewportId::from_hash_of("child"), ViewportBuilder::default(), |_, _| -> () {
                resume_unwind(Box::new("fails"))
            })
        };
        assert!(catch_unwind(AssertUnwindSafe(child)).is_err());
    });
    assert!(!read(&frames.ctx).0, "no pass runs");
}
