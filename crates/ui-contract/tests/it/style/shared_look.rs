//! An adjustment of a look that components share may read that look, and others that read it in turn.

use craft_ui::contract::{ContainerStyle, LabelStyle};
use craft_ui::runtime::env::{Env, with_env};
use craft_ui::style::{Adjust, ScrollStyle, StyleCx};
use craft_ui::testing::{Fixture, trial};
use std::cell::Cell;
use std::rc::Rc;

/// Twice as thick a bar, and the room over a container's rule on top.
static BAR: Adjust<ScrollStyle> = Adjust::new("test.bar-of-itself", |style, cx| {
    style.floating.thickness = 2.0 * cx.scroll_style().floating.thickness + cx.container_style::<LabelStyle>().rule_lead;
});
/// As much room over a container's rule as a bar is thick.
static RULE: Adjust<ContainerStyle> = Adjust::new("test.rule-of-the-bar", |style, cx| style.rule_lead = cx.scroll_style().floating.thickness);

/// The thickness of a bar and the room over a rule in a scope with both adjustments, the bar asked for first or last, after
/// the shared ones.
fn looks(bar_first: bool) -> [(f32, f32); 2] {
    let seen = Rc::new(Cell::new([(0.0, 0.0); 2]));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let read = |ui: &mut egui::Ui| {
            let env = Env::of(ui);
            let cx = StyleCx::of_env(ui.ctx(), &env);
            let bar = || cx.scroll_style().floating.thickness;
            let rule = || cx.container_style::<LabelStyle>().rule_lead;
            if bar_first {
                let bar = bar();
                (bar, rule())
            } else {
                let rule = rule();
                (bar(), rule)
            }
        };
        let shared = read(ui);
        let adjusted = with_env(ui, |scope| _ = scope.adjust(&BAR).adjust(&RULE), read);
        seen.set([shared, adjusted]);
    });
    fixture.settle();
    out.get()
}

/// Inside its own adjustment a look is the shared one, so the two end though each asks for the other, and the answer does
/// not depend on which was asked for first.
#[trial]
fn an_adjustment_that_asks_for_its_own_look_gets_the_shared_one() {
    let [(bar, rule), adjusted] = looks(true);
    // The rule inside the bar's adjustment reads the shared bar; the bar inside the rule's reads the shared rule.
    assert_eq!(adjusted, (3.0 * bar, 2.0 * bar + rule));
    assert_eq!(looks(false)[1], adjusted);
}
