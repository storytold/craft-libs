//! Deep nesting: a component's run keeps only what it reads after its children on the stack.

use craft_ui::contract::{Props as _, Show as _, ShowContainer as _};
use craft_ui::layout::BodyLayout;
use craft_ui::testing::layout::Block;
use craft_ui::testing::{Frames, trial};
use craft_ui_test_kit::contract::Panel;
use egui::{Ui, Vec2};
use std::cell::Cell;

/// Containers sixteen deep, rows inside stacks, show on a thread with a 448 KiB stack: their measuring runs and their
/// real runs both stay within it. In this crate's debug test build they take about 384 KiB, some 23 KiB a level; a
/// level that keeps more on the stack while its children run overflows it. Windows frames take about a tenth more
/// (see the Linux trial below), which puts sixteen levels past 448 KiB there, so Windows keeps the 512 KiB trial.
#[cfg(not(target_os = "windows"))]
#[trial]
fn sixteen_nested_containers_show_on_a_448_kib_stack() {
    show_sixteen_deep_on(448);
}

#[trial]
fn sixteen_nested_containers_show_on_a_512_kib_stack() {
    show_sixteen_deep_on(512);
}

/// In an unoptimized build the containers take about a tenth more stack on Windows than on Linux, so the 440 KiB they
/// show in here leave Windows its 512 KiB.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[trial]
fn sixteen_nested_containers_show_on_a_440_kib_stack_on_linux() {
    show_sixteen_deep_on(440);
}

/// Shows sixteen nested containers for two frames on a thread with a stack of `kib` KiB.
fn show_sixteen_deep_on(kib: usize) {
    let reached = std::thread::Builder::new()
        .stack_size(kib * 1024)
        .spawn(|| {
            let reached = Cell::new(0);
            let mut frames = Frames::new();
            frames.idle(2, |ui| nest(ui, 16, &reached));
            reached.get()
        })
        .expect("the thread starts")
        .join()
        .expect("the frames run");
    assert!(reached > 0, "the innermost body ran");
}

fn nest(ui: &mut Ui, depth: usize, reached: &Cell<usize>) {
    let layout = if depth.is_multiple_of(2) { BodyLayout::Stack } else { BodyLayout::row() };
    Panel::new().layout(layout).id_salt(depth).show(ui, |ui, _| {
        if depth == 1 {
            Block::new(Vec2::splat(10.0)).show(ui);
            reached.set(reached.get() + 1);
        } else {
            nest(ui, depth - 1, reached);
        }
    });
}
