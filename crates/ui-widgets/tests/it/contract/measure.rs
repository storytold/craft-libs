//! A container's measure: its body's children measured under its layout, plus its pad, from this pass's content.

use craft_behavior::Proposal;
use craft_ui::contract::{Gap, Pad, Props as _, Show, ShowContainer};
use craft_ui::layout_components::Stack;
use craft_ui::testing::layout::Block;
use craft_ui::testing::{Frames, trial};
use egui::{Rect, Ui, Vec2};
use std::cell::Cell;

const BLOCK: Vec2 = Vec2::new(40.0, 20.0);

fn stack() -> Stack<'static> {
    Stack::new().gap(Gap::Section).pad(Pad::Regular).id_salt("measured")
}

fn blocks(ui: &mut Ui, count: usize) {
    for salt in 0..count {
        Block::new(BLOCK).id_salt(salt).show(ui);
    }
}

/// A stack of three fixed-size children measures what `show` takes for it: their sum and gaps plus the pad on the
/// main axis, the widest plus the pad across it.
#[trial]
fn a_stack_measures_what_it_shows() {
    let mut frames = Frames::new();
    let (measured, shown, span) = (Cell::new(Vec2::ZERO), Cell::new(Rect::NOTHING), Cell::new(Rect::NOTHING));
    frames.frame(vec![], |ui| {
        measured.set(stack().measure_in(ui, Proposal::Ideal, |ui, _| blocks(ui, 3)));
        let mut placed = Rect::NOTHING;
        let output = stack().show(ui, |ui, _| {
            for salt in 0..3 {
                placed = placed.union(Block::new(BLOCK).id_salt(salt).show(ui).rect);
            }
        });
        shown.set(output.output.rect);
        span.set(placed);
    });
    let (measured, shown, span) = (measured.get(), shown.get(), span.get());
    assert!(shown.contains_rect(span) && shown.height() > span.height(), "the stack pads its children: {shown:?} {span:?}");
    assert_eq!(measured, shown.size(), "the measure is the size the stack shows at");
}

/// A host with no parent Ui can measure current content with its supplied environment, without allocating or
/// inheriting the viewport's different direction. Both entries must keep using the container sizing pipeline.
#[trial]
fn a_container_measures_from_context_with_the_supplied_environment() {
    use craft_ui::runtime::env::{Direction, Env, with_env};
    let mut frames = Frames::new();
    frames.frame(vec![], |ui| {
        let env = with_env(ui, |o| o.direction = Some(Direction::Rtl), |ui| Env::of(ui));
        let proposal = Proposal::Size(Vec2::new(240.0, 180.0));
        let expected = with_env(ui, |o| o.direction = Some(Direction::Rtl), |ui| stack().measure_in(ui, proposal, |ui, _| blocks(ui, 3)));
        let before = ui.min_rect();
        let mut calls = 0;
        let actual = stack().measure_with_env(ui.ctx(), &env, proposal, |ui, _| {
            calls += 1;
            assert_eq!(Env::of(ui).direction, env.direction, "the body inherits the supplied environment");
            blocks(ui, 3);
        });
        assert_eq!(actual, expected, "both entries measure the same content, gaps and padding");
        assert_eq!(ui.min_rect(), before, "measurement allocates no room in the host");
        assert_eq!(calls, 1, "the sizing pipeline runs the body once");
    });
}
