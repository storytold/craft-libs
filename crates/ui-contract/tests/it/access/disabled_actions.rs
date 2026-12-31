//! A disabled node offers no action that would act on it: no Expand or Collapse, no context menu, no value step and no
//! custom action, on a component's own node and on its sub-nodes, while it still reports its state. An enabled value that
//! is not a finite number offers both steps.

use craft_behavior::PartKey;
use craft_ui::contract::{Access, Common, Component, Cx, MeasureCx, Name, Numeric, Overlays as _, Props as _, Role, Show as _, Trigger};
use craft_ui::style::StyleCx;
use craft_ui::testing::access::Declared;
use craft_ui::testing::{Fixture, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Id, Vec2};
use std::cell::Cell;
use std::rc::Rc;

const SECTION: PartKey = PartKey::new("section");
const KNOB: PartKey = PartKey::new("knob");
const NUDGE: PartKey = PartKey::new("nudge");

/// A closed disclosure button with a custom action and a context menu, and three sub-nodes: an open heading, a stepped
/// knob and a part that steps something with no number and serves a custom action.
#[derive(craft_ui::contract::Component)]
struct Fold {
    #[common]
    common: Common,
}

impl Component for Fold {
    const ROLE: Role = Role::BUTTON;
    type Style = PlainStyle;
    type Output = egui::Response;

    fn style(_: &StyleCx<'_>, _: FoldStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(120.0, 30.0)
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        access.expanded(false).custom_action(1, "Reset".into());
        let section = access.node(SECTION, Role::HEADING).expanded(true);
        section.name = Name::Text("Section".to_owned());
        let knob = access.node(KNOB, Role::SLIDER);
        knob.name = Name::Text("Knob".to_owned());
        knob.numeric = Some(Numeric::new(3.0, 0.0..=10.0).step(1.0));
        let nudge = access.node(NUDGE, Role::BUTTON).steps().custom_action(2, "Center".into());
        nudge.name = Name::Text("Nudge".to_owned());
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        cx.popup("menu").trigger(Trigger::Context, cx);
    }

    fn finish(self, cx: Cx<'_, Self>) -> egui::Response {
        cx.response.clone()
    }
}

/// A stepped value from 0 to 10.
#[derive(craft_ui::contract::Component)]
struct Dial {
    #[common]
    common: Common,
    value: f64,
}

impl Component for Dial {
    const ROLE: Role = Role::SLIDER;
    type Style = PlainStyle;
    type Output = egui::Response;

    fn style(_: &StyleCx<'_>, _: DialStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(120.0, 30.0)
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        access.numeric(Numeric::new(self.value, 0.0..=10.0).step(1.0));
    }

    fn finish(self, cx: Cx<'_, Self>) -> egui::Response {
        cx.response.clone()
    }
}

/// NaN and infinity reach assistive technology as no value, and a node with no value offers a step either way.
#[trial]
fn a_value_that_is_no_finite_number_is_reported_as_none_and_steps_both_ways() {
    for (value, reported) in [(10.0, Some(10.0)), (f64::NAN, None), (f64::INFINITY, None), (f64::NEG_INFINITY, None)] {
        let mut fixture = Fixture::new(move |ui| {
            Dial { common: Common::new(), value }.label("Dial").show(ui);
        });
        fixture.settle();
        let dial = fixture.by_label("Dial").expect("the value").node;
        let tree = fixture.tree();
        assert_eq!(tree.numeric_of(dial).expect("the node has a range").value, reported, "{value}");
        assert_eq!(tree.declares_key(dial, Declared::Increment), reported.is_none(), "{value}: Increment, not at the end of the range");
        assert!(tree.declares_key(dial, Declared::Decrement), "{value}: Decrement");
    }
}

#[trial]
fn a_disabled_node_offers_no_action_and_keeps_its_state() {
    let enabled = Rc::new(Cell::new(true));
    let fold = Rc::new(Cell::new(Id::NULL));
    let (gate, shown) = (enabled.clone(), fold.clone());
    let mut fixture = Fixture::new(move |ui| {
        shown.set(Fold { common: Common::new() }.label("Fold").enabled(gate.get()).show(ui).id);
        Dial { common: Common::new(), value: 5.0 }.label("Dial").enabled(gate.get()).show(ui);
    });
    for on in [true, false] {
        enabled.set(on);
        fixture.settle();
        let tree = fixture.tree();
        let own = fixture.by_label("Fold").expect("the disclosure");
        let dial = fixture.by_label("Dial").expect("the value");
        let part = |key: PartKey| fixture.part(fold.get(), key).expect("the part's node");
        let (section, knob, nudge) = (part(SECTION), part(KNOB), part(NUDGE));
        assert_eq!(tree.expanded_of(own.node), Some(false), "the disclosure reports it is closed (enabled: {on})");
        assert_eq!(tree.expanded_of(section.node), Some(true), "the heading reports it is open (enabled: {on})");
        let offers = [
            (own.node, Declared::Expand, "the disclosure's Expand"),
            (own.node, Declared::Custom, "the disclosure's custom action"),
            (own.node, Declared::ContextMenu, "the disclosure's context menu"),
            (section.node, Declared::Collapse, "the heading's Collapse"),
            (knob.node, Declared::SetValue, "the knob's SetValue"),
            (knob.node, Declared::Increment, "the knob's Increment"),
            (knob.node, Declared::Decrement, "the knob's Decrement"),
            (nudge.node, Declared::Increment, "the nudge's Increment"),
            (nudge.node, Declared::Decrement, "the nudge's Decrement"),
            (nudge.node, Declared::Custom, "the nudge's custom action"),
            (dial.node, Declared::SetValue, "the dial's SetValue"),
            (dial.node, Declared::Increment, "the dial's Increment"),
            (dial.node, Declared::Decrement, "the dial's Decrement"),
        ];
        for (node, action, what) in offers {
            assert_eq!(tree.declares_key(node, action), on, "{what} is offered only while enabled (enabled: {on})");
        }
    }
}
