//! The suite finds a control that offers Decrement or `SetValue` and does not serve it, and a node that offers a value
//! action in a read-only component; the nodes of a component's parts offer none while the component is read-only.

use craft_behavior::{AccessAction, Input, Intent, PartKey, PartRef, Sense};
use craft_ui::contract::{Access, Common, Component, Cx, Focus as _, MeasureCx, Name, Numeric, PartsCx, Props as _, Role, Show as _};
use craft_ui::runtime::access::{SubDecl, SubNode, report_sub};
use craft_ui::runtime::focus::{ActivateKeys, KeyUse};
use craft_ui::style::StyleCx;
use craft_ui::testing::access::Declared;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, Registered, Registry, Story, StoryData, StoryOutput, StoryRegistration, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Id, Rect, Ui, Vec2};
use std::cell::Cell;
use std::ops::RangeInclusive;
use std::rc::Rc;
use std::sync::Mutex;

/// The package the probe stories name as their own.
const PROBES: &str = "craft-ui-value-probes";

/// A focusable part with a number.
const LEVEL: PartKey = PartKey::new("level");
/// A pointer-only part that steps something with no number.
const TURN: PartKey = PartKey::new("turn");
/// A node a story reports beside the component.
const STRAY: PartKey = PartKey::new("stray");

/// What a [`Level`] does with the requests on its parts.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Serves {
    All,
    /// Takes every request and changes nothing, as a component does that reports an event for its app to act on.
    AsEvents,
    AllButDecrement,
    AllButSetValue,
}

/// How the number of a [`Level`] shows.
enum Presentation<'a> {
    Number,
    /// The node has no value until the part has the focus.
    MixedUntilFocused,
    /// A Decrement sets the flag, and the story then shows nothing.
    Expires(&'a mut bool),
}

/// A group with a part that has a number and a part that only steps.
#[derive(craft_ui::contract::Component)]
struct Level<'a> {
    #[common]
    common: Common,
    value: &'a mut f64,
    numeric: Numeric,
    serves: Serves,
    presentation: Presentation<'a>,
    /// Where the numbers that `SetValue` asked for go.
    asked: Option<&'static Mutex<Vec<f64>>>,
    /// The parts offer no value action, and a slider node that stays editable appears while the component is read-only.
    stray: bool,
}

impl Component for Level<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = egui::Response;

    fn keys(&self) -> KeyUse {
        KeyUse::of(Input::Pointer).with_activate(ActivateKeys::Neither)
    }

    /// The parts cover the root, so a click never reaches it.
    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn style(_: &StyleCx<'_>, _: LevelStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(100.0, 40.0)
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let (left, right) = rect.split_left_right_at_fraction(0.5);
        cx.part(LEVEL, left).sense(Sense::FOCUS).focusable();
        cx.part(TURN, right).sense(Sense::DRAG).pointer_only("the level has the keys");
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if let Presentation::Expires(expired) = &mut self.presentation
            && matches!(cx.intents().peek(), Some(Intent::Access(request)) if request.action == AccessAction::Decrement && request.target == Some(LEVEL.into()))
        {
            **expired = true;
        }
        let writes = self.serves != Serves::AsEvents;
        for part in [LEVEL, TURN] {
            for (action, by) in [(AccessAction::Increment, 0.1), (AccessAction::Decrement, -0.1)] {
                if self.serves == Serves::AllButDecrement && action == AccessAction::Decrement && part == LEVEL {
                    continue;
                }
                let wanted = |request: &craft_behavior::AccessRequest| request.target == Some(part.into()) && request.action == action;
                if cx.intents().take_access_where(wanted).is_some() && writes {
                    *self.value += by;
                }
            }
        }
        if self.serves == Serves::AllButSetValue {
            return;
        }
        if let Some(value) = cx.take_part_value(LEVEL) {
            if let Some(asked) = self.asked {
                asked.lock().expect("the record").push(value);
            }
            if writes {
                *self.value = value;
            }
        }
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let level = access.node(LEVEL, Role::SPIN_BUTTON);
        level.name = Name::Text("Level".to_owned());
        // The focus alone changes this state of the part.
        let focused = cx.active_part().is_some_and(|part| part.key == LEVEL);
        level.selected = Some(focused);
        if self.stray {
            return;
        }
        let mut numeric = self.numeric.clone();
        if matches!(self.presentation, Presentation::MixedUntilFocused) && !focused {
            numeric.value = None;
        }
        level.numeric = Some(numeric);
        let turn = access.node(TURN, Role::GRAPHICS_OBJECT);
        turn.name = Name::Text("Turn".to_owned());
        turn.steps();
    }

    fn finish(self, cx: Cx<'_, Self>) -> egui::Response {
        if self.stray && cx.resolved.read_only {
            report_stray(&cx.response);
        }
        cx.response.clone()
    }
}

/// Reports a slider node beside the component of `shown` that is not read-only.
fn report_stray(shown: &egui::Response) {
    let mut node = SubNode::new(PartRef::from(STRAY), Role::SLIDER);
    node.name = Name::Text("Stray".to_owned());
    node.numeric = Some(Numeric::new(0.5, 0.0..=1.0));
    report_sub(
        &shown.ctx,
        &SubDecl {
            owner: shown.id,
            component: "",
            node: &node,
            rect: shown.rect,
            clip: Rect::EVERYTHING,
            enabled: true,
            focusable: false,
            clickable: false,
            context_menu: false,
            active: false,
            face: None,
            label: "",
            parent: shown.id,
        },
    );
}

fn level(ui: &mut Ui, data: &mut StoryData, serves: Serves, stray: bool) -> StoryOutput {
    let value = data.value("level", 0.5);
    let numeric = Numeric::new(*value, 0.0..=1.0).step(0.1);
    Level { common: Common::new(), value, numeric, serves, presentation: Presentation::Number, asked: None, stray }.label("Levels").show(ui).into()
}

/// How many trials of the suite's activation cases, which send the actions a node offers, fail for the one story `show`
/// of [`Level`]: 0 or 1, as the cases of a type run in one trial.
fn failures(show: fn(&mut Ui, &mut StoryData) -> StoryOutput) -> u64 {
    let mut registry = Registry::of(&[]);
    registry.add_story(StoryRegistration::new(
        PROBES,
        "craft_ui_value_probes",
        std::any::type_name::<Level<'static>>,
        <Level<'static> as Registered>::registration,
        Story::new("level", show),
    ));
    let trials: Vec<_> =
        craft_ui::testing::suite::trials(PROBES, &registry).into_iter().filter(|trial| trial.name().ends_with("::activation")).collect();
    assert_eq!(trials.len(), 1, "the suite runs the activation cases on the probe");
    let arguments = libtest_mimic::Arguments { test_threads: Some(1), quiet: true, ..libtest_mimic::Arguments::default() };
    libtest_mimic::run(&arguments, trials).num_failed
}

#[trial]
fn the_suite_finds_a_decrement_or_set_value_that_no_component_serves() {
    assert_eq!(failures(|ui, data| level(ui, data, Serves::All, false)), 0, "a control that serves every action passes");
    assert_eq!(failures(|ui, data| level(ui, data, Serves::AsEvents, false)), 0, "a control that reports events passes");
    // The request focuses the part, and the focused part reports itself selected: neither is an answer to it.
    assert_eq!(failures(|ui, data| level(ui, data, Serves::AllButDecrement, false)), 1, "an unserved Decrement fails");
    assert_eq!(failures(|ui, data| level(ui, data, Serves::AllButSetValue, false)), 1, "an unserved SetValue fails");
}

#[trial]
fn the_suite_rejects_a_number_revealed_only_by_focus() {
    let show = |ui: &mut Ui, _: &mut StoryData| {
        let mut value = 0.5;
        let numeric = Numeric::new(value, 0.0..=1.0).step(0.1);
        Level {
            common: Common::new(),
            value: &mut value,
            numeric,
            serves: Serves::AllButDecrement,
            presentation: Presentation::MixedUntilFocused,
            asked: None,
            stray: false,
        }
        .label("Levels")
        .show(ui)
        .into()
    };
    let mut fixture = Fixture::story(&Story::new("mixed", show));
    fixture.settle();
    let target = fixture.part(fixture.root_id().expect("the level"), LEVEL).expect("the numeric part");
    assert!(fixture.tree().numeric_of(target.node).expect("the numeric part").value.is_none());
    fixture.access(AccessActionKind::Focus, &target).settle();
    assert!(fixture.tree().numeric_of(target.node).expect("the focused part").value.is_some());
    assert_eq!(failures(show), 1, "focusing the part alone reveals the same number as the ignored Decrement");
}

fn expiring_level(ui: &mut Ui, data: &mut StoryData, serves: Serves) -> StoryOutput {
    let expired = data.note("expired", false);
    if *expired {
        return StoryOutput::default();
    }
    let mut value = 0.5;
    let numeric = Numeric::new(value, 0.0..=1.0).step(0.1);
    Level { common: Common::new(), value: &mut value, numeric, serves, presentation: Presentation::Expires(expired), asked: None, stray: false }
        .label("Levels")
        .show(ui)
        .into()
}

#[trial]
fn the_suite_rejects_an_ignored_decrement_when_the_target_disappears() {
    let ignored = |ui: &mut Ui, data: &mut StoryData| expiring_level(ui, data, Serves::AllButDecrement);
    let mut fixture = Fixture::story(&Story::new("transient", ignored));
    fixture.settle();
    let target = fixture.part(fixture.root_id().expect("the level"), LEVEL).expect("the numeric part");
    fixture.access(AccessActionKind::Decrement, &target).settle();
    assert!(fixture.target(target.node).is_none(), "the part disappears after the request");
    assert_eq!(failures(ignored), 1, "the target's disappearance gives no evidence of a value change");
    assert_eq!(failures(|ui, data| expiring_level(ui, data, Serves::All)), 0, "taking the request counts even if the target disappears");
}

/// The numbers the `SetValue` requests of [`set_value_asks_for_a_number_the_node_does_not_show`] asked for.
static ASKED: Mutex<Vec<f64>> = Mutex::new(Vec::new());

/// A level at `value` of `range` that records what it is asked for and changes nothing.
fn ranged(ui: &mut Ui, data: &mut StoryData, value: Option<f64>, range: RangeInclusive<f64>, step: Option<f64>) -> StoryOutput {
    let numeric = match value {
        Some(value) => Numeric::new(value, range),
        None => Numeric::empty(range),
    };
    let numeric = match step {
        Some(step) => numeric.step(step),
        None => numeric,
    };
    let value = data.value("level", 0.0);
    Level { common: Common::new(), value, numeric, serves: Serves::AsEvents, presentation: Presentation::Number, asked: Some(&ASKED), stray: false }
        .label("Levels")
        .show(ui)
        .into()
}

#[trial]
fn set_value_asks_for_a_number_the_node_does_not_show() {
    type Show = fn(&mut Ui, &mut StoryData) -> StoryOutput;
    let rows: [(&str, Show, &[f64]); 13] = [
        ("inside the range", |ui, data| ranged(ui, data, Some(0.25), 0.0..=1.0, None), &[1.0]),
        ("at the end", |ui, data| ranged(ui, data, Some(1.0), 0.0..=1.0, None), &[0.0]),
        ("at the start", |ui, data| ranged(ui, data, Some(0.0), 0.0..=1.0, None), &[0.5]),
        ("at the start of a stepped range", |ui, data| ranged(ui, data, Some(-3.0), -3.0..=0.0, Some(1.0)), &[-1.0]),
        ("a range narrower than its step", |ui, data| ranged(ui, data, Some(0.0), 0.0..=0.25, Some(1.0)), &[0.25]),
        ("no value", |ui, data| ranged(ui, data, None, 0.0..=1.0, None), &[1.0]),
        ("an open end", |ui, data| ranged(ui, data, Some(3.0), 0.0..=f64::MAX, Some(2.0)), &[5.0]),
        ("an open start", |ui, data| ranged(ui, data, Some(4.0), f64::MIN..=4.0, Some(2.0)), &[2.0]),
        ("one number only", |ui, data| ranged(ui, data, Some(2.0), 2.0..=2.0, None), &[]),
        ("one number only and no value", |ui, data| ranged(ui, data, None, 2.0..=2.0, None), &[2.0]),
        ("no value and two far ends", |ui, data| ranged(ui, data, None, 1e40..=2e40, None), &[2e40]),
        ("a far value in an open range", |ui, data| ranged(ui, data, Some(1e40), f64::MIN..=f64::MAX, Some(1.0)), &[0.0]),
        ("two neighboring numbers", |ui, data| ranged(ui, data, Some(1.0), 1.0..=1.0 + f64::EPSILON, None), &[1.0 + f64::EPSILON]),
    ];
    for (name, show, expected) in rows {
        ASKED.lock().expect("the record").clear();
        assert_eq!(failures(show), 0, "{name}: a control that takes its requests passes");
        assert_eq!(*ASKED.lock().expect("the record"), expected, "{name}");
    }
}

#[trial]
fn the_suite_probes_set_value_when_a_step_rounds_away_in_a_one_sided_range() {
    fn show(ui: &mut Ui, mut value: f64, range: RangeInclusive<f64>) -> StoryOutput {
        let numeric = Numeric::new(value, range).step(1.0);
        Level {
            common: Common::new(),
            value: &mut value,
            numeric,
            serves: Serves::AllButSetValue,
            presentation: Presentation::Number,
            asked: None,
            stray: false,
        }
        .label("Levels")
        .show(ui)
        .into()
    }
    assert_eq!(failures(|ui, _| show(ui, 1e40, 1e40..=f64::INFINITY)), 1, "the suite sends SetValue above the lower bound");
    assert_eq!(failures(|ui, _| show(ui, -1e40, f64::NEG_INFINITY..=-1e40)), 1, "the suite sends SetValue below the upper bound");
}

#[trial]
fn part_nodes_offer_no_value_action_while_their_component_is_read_only() {
    const ACTIONS: [Declared; 3] = [Declared::Increment, Declared::Decrement, Declared::SetValue];
    let read_only = Rc::new(Cell::new(false));
    let root = Rc::new(Cell::new(Id::NULL));
    let (gate, shown) = (read_only.clone(), root.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut value = 0.5;
        let numeric = Numeric::new(value, 0.0..=1.0).step(0.1);
        let probe = Level {
            common: Common::new(),
            value: &mut value,
            numeric,
            serves: Serves::All,
            presentation: Presentation::Number,
            asked: None,
            stray: false,
        };
        shown.set(probe.label("Levels").read_only(gate.get()).show(ui).id);
    });
    for on in [false, true, false] {
        read_only.set(on);
        fixture.settle();
        let tree = fixture.tree();
        for (part, offered) in [(LEVEL, [true, true, true]), (TURN, [true, true, false])] {
            let node = fixture.part(root.get(), part).expect("the part's node").node;
            let declared = ACTIONS.map(|action| tree.declares_key(node, action));
            assert_eq!(declared, if on { [false; 3] } else { offered }, "{part:?} (read-only: {on})");
            let data = &tree.update().nodes.iter().find(|(id, _)| id.0 == node.raw()).expect("the node").1;
            assert_eq!(data.is_read_only(), on, "{part:?} reports its component's state (read-only: {on})");
        }
    }
}

#[trial]
fn the_suite_finds_a_value_action_that_only_a_read_only_component_offers() {
    assert_eq!(failures(|ui, data| level(ui, data, Serves::All, false)), 0, "a component's own parts offer none");
    assert_eq!(failures(|ui, data| level(ui, data, Serves::All, true)), 1, "a node that appears and stays editable fails");
}
