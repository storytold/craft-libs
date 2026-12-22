//! A `Stack` too short for its children, those that fill it at their least, leaves its ranked children out
//! (`ContainerProps::fit_rank`): the lowest rank first, until the rest fit; with room again they come back.

use craft_ui::contract::{Common, Component, Cx, MeasureCx, Props as _, Role, Show as _, ShowContainer as _, Sizing};
use craft_ui::layout::BodyLayout;
use craft_ui::style::StyleCx;
use craft_ui::testing::{Fixture, is_measuring, trial};
use craft_ui_test_kit::contract::{Panel, PlainStyle};
use egui::{Rect, Response, Vec2};
use std::cell::Cell;
use std::rc::Rc;

/// A ranked child's height.
const TALL: f32 = 40.0;
/// The least height of the child that fills the stack.
const LEAST: f32 = 100.0;

/// A leaf `height` high, at least: one that fills the stack takes at least that. It records its rect in real runs and
/// counts the measures it answers.
#[derive(Component)]
struct Block<'a> {
    #[common]
    common: Common,
    height: f32,
    rect: &'a Cell<Rect>,
    measures: &'a Cell<usize>,
}

impl Component for Block<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: BlockStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        self.measures.set(self.measures.get() + 1);
        Vec2::new(TALL, self.height)
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if !is_measuring(&cx.response.ctx) {
            self.rect.set(cx.rect);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// What the stack's children took in the last real run, and how often each block was measured.
struct Seen {
    body: Cell<Rect>,
    blocks: [Cell<Rect>; 2],
    fill: Cell<Rect>,
    measures: [Cell<usize>; 3],
}

impl Default for Seen {
    fn default() -> Self {
        let nothing = || Cell::new(Rect::NOTHING);
        Seen { body: nothing(), blocks: [nothing(), nothing()], fill: nothing(), measures: Default::default() }
    }
}

/// A stack that fills its room: two blocks `TALL` high, each in a panel ranked as `ranks` says (`None`: unranked), then
/// a block that fills the rest, at least `LEAST` high.
fn stack(seen: &Rc<Seen>, ranks: [Option<u8>; 2]) -> Fixture {
    let seen = Rc::clone(seen);
    Fixture::new(move |ui| {
        let shown = Panel::new().layout(BodyLayout::stack()).sizing(Sizing::Fill).id_salt("stack").show(ui, |ui, _| {
            for (at, rank) in ranks.into_iter().enumerate() {
                let panel = Panel::new().layout(BodyLayout::stack()).id_salt(if at == 0 { "first" } else { "second" });
                let panel = match rank {
                    Some(rank) => panel.fit_rank(rank),
                    None => panel,
                };
                panel.show(ui, |ui, _| {
                    Block { common: Common::new(), height: TALL, rect: &seen.blocks[at], measures: &seen.measures[at] }.id_salt("block").show(ui);
                });
            }
            Block { common: Common::new(), height: LEAST, rect: &seen.fill, measures: &seen.measures[2] }
                .sizing(Sizing::Fill)
                .id_salt("fill")
                .show(ui);
        });
        if !is_measuring(ui.ctx()) {
            seen.body.set(shown.output.rect);
        }
    })
}

/// The room's height for the filling block at its least and `kept` ranked blocks with half another, the blocks `gap`
/// apart, in a stack that starts at `top`.
fn room_for(top: f32, gap: f32, kept: f32) -> Vec2 {
    Vec2::new(200.0, top + LEAST + (kept + 0.5) * (TALL + gap))
}

/// A row's ranked units leave it whole when it is too narrow; a stack had no such rule, so a strip too short for its
/// fader pushed the fader under its least instead of leaving its optional dial out (L-229). The first block ranks
/// lower than the second, so it leaves first though it stands first.
#[trial]
fn a_short_stack_leaves_its_lowest_ranked_child_out_first_and_takes_it_back_with_room() {
    let seen = Rc::new(Seen::default());
    let mut fixture = stack(&seen, [Some(1), Some(2)]);
    fixture.room(Vec2::new(200.0, 600.0)).settle();
    let (body, first, second) = (seen.body.get(), seen.blocks[0].get(), seen.blocks[1].get());
    assert!(second.min.y >= first.max.y - 0.5, "with room both ranked blocks stand, in order: {first:?} then {second:?}");
    let gap = second.min.y - first.max.y;

    let one = room_for(body.min.y, gap, 1.0);
    fixture.room(one).settle();
    let (second, fill) = (seen.blocks[1].get(), seen.fill.get());
    assert!((second.min.y - body.min.y).abs() < 0.5, "the lower ranked first block left; the second stands at the top: {second:?} in {body:?}");
    assert!(fill.min.y >= second.max.y - 0.5, "the filling block follows the kept block: {fill:?} after {second:?}");
    assert!(fill.height() + 0.5 >= LEAST && fill.max.y <= one.y + 0.5, "the filling block keeps its least, inside the room: {fill:?} in {one:?}");

    let none = room_for(body.min.y, gap, 0.0);
    fixture.room(none).settle();
    let fill = seen.fill.get();
    assert!((fill.min.y - body.min.y).abs() < 0.5, "too short for either, both ranked blocks left: {fill:?} in {body:?}");
    assert!(fill.height() + 0.5 >= LEAST, "the filling block keeps its least: {fill:?}");

    fixture.room(Vec2::new(200.0, 600.0)).settle();
    let (first, second) = (seen.blocks[0].get(), seen.blocks[1].get());
    assert!((first.min.y - body.min.y).abs() < 0.5 && second.min.y >= first.max.y - 0.5, "with room again both come back: {first:?} {second:?}");
}

/// Count trial: a rank costs a stack with room no measure an unranked sibling does not take, and a short stack, once it
/// left its ranked child out, runs one pass a frame like any settled body.
#[trial]
fn a_ranked_stack_measures_no_more_with_room_and_settles_to_one_pass_once_short() {
    let seen = Rc::new(Seen::default());
    let mut fixture = stack(&seen, [Some(1), None]);
    fixture.room(Vec2::new(200.0, 600.0)).settle();
    fixture.room(Vec2::new(200.0, 590.0)).settle();
    let (ranked, unranked) = (seen.measures[0].get(), seen.measures[1].get());
    assert!(ranked <= unranked, "with room the ranked block is measured no more often than its unranked sibling: {ranked} against {unranked}");

    let (body, first, second) = (seen.body.get(), seen.blocks[0].get(), seen.blocks[1].get());
    fixture.room(room_for(body.min.y, second.min.y - first.max.y, 1.0)).settle();
    assert!((seen.blocks[1].get().min.y - body.min.y).abs() < 0.5, "the short stack left its ranked block out");
    fixture.idle(1);
    assert_eq!(fixture.passes(), 1, "a settled short stack runs one pass a frame");
}
