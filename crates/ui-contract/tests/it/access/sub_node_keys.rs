//! A sub-node declares its own keys and numbers: the access tree lists its shortcut, and the owner serves the
//! Increment, Decrement and SetValue requests aimed at it.

use craft_behavior::{Input, PartKey, Sense};
use craft_ui::contract::{Access, Common, Component, Cx, Focus as _, MeasureCx, Numeric, PartsCx, Props as _, Role, Show as _};
use craft_ui::runtime::focus::KeyUse;
use craft_ui::style::StyleCx;
use craft_ui::testing::access::Declared;
use craft_ui::testing::focus::{AccessActionKind, access_request_on};
use craft_ui::testing::{Fixture, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Id, Key, Modifiers, Rect, Vec2, pos2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const HEAD: PartKey = PartKey::new("head");
const KNOB: PartKey = PartKey::new("knob");
const SHORTCUT: &str = "Alt+Down";
const START: [f64; 2] = [3.0, 7.0];
const STEP: f64 = 2.0;
const TYPED: f64 = 9.0;

/// What the owner saw this run.
struct Seen {
    opened: Cell<usize>,
    selected: RefCell<Vec<craft_keymap::Mods>>,
    knobs: RefCell<[f64; 2]>,
    root: Cell<Id>,
}

/// A header part that declares Alt+Down and two numeric knobs, each a focus stop with a sub-node.
#[derive(craft_ui::contract::Component)]
struct Pair {
    #[common]
    common: Common,
    seen: Rc<Seen>,
    selection: bool,
}

impl Component for Pair {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = egui::Response;

    fn keys(&self) -> KeyUse {
        KeyUse::of(Input::Pointer).with_moves()
    }

    fn style(_: &StyleCx<'_>, _: PairStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(150.0, 30.0)
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let third = rect.width() / 3.0;
        let cell = |at: f32| Rect::from_min_max(pos2(rect.min.x + third * at, rect.min.y), pos2(rect.min.x + third * (at + 1.0), rect.max.y));
        cx.part(HEAD, cell(0.0)).sense(Sense::CLICK | Sense::FOCUS | Sense::TAKE_FOCUS).focusable();
        cx.part(KNOB.at(0), cell(1.0)).focusable();
        cx.part(KNOB.at(1), cell(2.0)).focusable();
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        access.node(HEAD, Role::BUTTON).shortcut(SHORTCUT);
        let knobs = *self.seen.knobs.borrow();
        for (at, value) in knobs.into_iter().enumerate() {
            let node = access.node(KNOB.at(at as u64), Role::SLIDER);
            node.numeric = Some(Numeric::new(value, 0.0..=10.0).step(STEP));
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if self.selection {
            assert!(cx.take_part_key_activation(PartKey::new("missing")).is_none(), "undeclared parts cannot take selection input");
            assert!(cx.take_part_key_activation(KNOB.at(1)).is_none(), "an inactive part cannot steal the header's input");
            if let Some(activation) = cx.take_part_key_activation(HEAD) {
                self.seen.selected.borrow_mut().push(activation.mods);
            }
            assert!(cx.take_part_key_activation(HEAD).is_none(), "selection input is consumed once");
        }
        if cx.part_activated(HEAD).is_some() {
            self.seen.opened.set(self.seen.opened.get() + 1);
        }
        if cx.intents().take(craft_behavior::Intent::Open) {
            self.seen.opened.set(self.seen.opened.get() + 1);
        }
        let active = cx.active_part().filter(|part| part.key == KNOB).and_then(|part| part.index);
        while let Some((mv, _)) = cx.intents().take_move() {
            let Some(at) = active else { continue };
            let by = match mv {
                craft_behavior::NavMove::Forward => STEP,
                craft_behavior::NavMove::Back => -STEP,
                _ => continue,
            };
            self.seen.knobs.borrow_mut()[at as usize] += by;
        }
        for at in 0..2 {
            if let Some(value) = cx.intents().take_set_value_at(KNOB.at(at)) {
                self.seen.knobs.borrow_mut()[at as usize] = value;
            }
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> egui::Response {
        cx.response.clone()
    }
}

fn pair() -> (Fixture, Rc<Seen>) {
    pair_with_selection(false)
}

fn pair_with_selection(selection: bool) -> (Fixture, Rc<Seen>) {
    let seen = Rc::new(Seen { opened: Cell::new(0), selected: RefCell::new(Vec::new()), knobs: RefCell::new(START), root: Cell::new(Id::NULL) });
    let shown = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let response = Pair { common: Common::new(), seen: shown.clone(), selection }.label("Pair").read_only(selection).show(ui);
        shown.root.set(response.id);
    });
    fixture.settle();
    (fixture, seen)
}

/// Selection consumes only the active part's key, preserves its modifiers, and leaves edit activation empty.
#[trial]
fn a_read_only_part_consumes_selection_input_once_without_activating() {
    let (mut fixture, seen) = pair_with_selection(true);
    for _ in 0..4 {
        fixture.key(Key::Tab, Modifiers::NONE);
        if fixture.focused_stop().is_some_and(|(_, part)| part == Some(HEAD.into())) {
            break;
        }
    }
    assert_eq!(fixture.focused_stop().and_then(|(_, part)| part), Some(HEAD.into()));
    fixture.key(Key::Enter, Modifiers::SHIFT).settle();
    assert_eq!(seen.selected.borrow().as_slice(), [craft_keymap::Mods::SHIFT]);
    assert_eq!(seen.opened.get(), 0, "selection is separate from edit activation");
    fixture.key(Key::Tab, Modifiers::NONE).key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(seen.selected.borrow().len(), 1, "input on a different part cannot select the header");
}

#[trial]
fn a_numeric_sub_node_serves_increment_decrement_and_set_value() {
    let (mut fixture, seen) = pair();
    let root = seen.root.get();
    let knob = fixture.part(root, KNOB.at(1)).expect("the second knob sub-node");
    let tree = fixture.tree();
    for action in [Declared::Increment, Declared::Decrement, Declared::SetValue] {
        assert!(tree.declares_key(knob.node, action), "the knob declares {action:?}");
    }
    fixture.access(AccessActionKind::Increment, &knob);
    fixture.settle();
    assert_eq!(*seen.knobs.borrow(), [START[0], START[1] + STEP], "Increment steps the knob it targets");
    let knob = fixture.part(root, KNOB.at(1)).expect("the second knob sub-node");
    fixture.access(AccessActionKind::Decrement, &knob);
    fixture.settle();
    assert_eq!(*seen.knobs.borrow(), START, "Decrement steps it back");
    let first = fixture.part(root, KNOB.at(0)).expect("the first knob sub-node");
    fixture.access(AccessActionKind::SetValue(TYPED), &first);
    fixture.settle();
    assert_eq!(*seen.knobs.borrow(), [TYPED, START[1]], "SetValue sets the knob it targets");
}

/// NaN and infinity set nothing, move no focus and leave a number sent in the same frame in place.
#[trial]
fn a_set_value_request_with_nan_or_infinity_never_reaches_the_component() {
    for refused in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let (mut fixture, seen) = pair();
        let first = fixture.part(seen.root.get(), KNOB.at(0)).expect("the first knob sub-node");
        fixture.access(AccessActionKind::SetValue(refused), &first).settle();
        assert_eq!(*seen.knobs.borrow(), START, "{refused}");
        assert_eq!(fixture.focused_stop(), None, "{refused}: no focus");
        let requests = [TYPED, refused].map(|value| access_request_on(AccessActionKind::SetValue(value), &first));
        fixture.frame(requests.into()).settle();
        assert_eq!(*seen.knobs.borrow(), [TYPED, START[1]], "{refused} after a number");
        assert_eq!(fixture.focused_stop().and_then(|(_, part)| part), Some(KNOB.at(0)), "a number moves the focus");
    }
}

/// A focused part of a group accepts Enter with the command modifier as well as plain Enter.
#[trial]
fn a_focused_group_part_activates_on_plain_and_modified_enter() {
    let (mut fixture, seen) = pair();
    for _ in 0..4 {
        fixture.key(Key::Tab, Modifiers::NONE);
        if fixture.focused_stop().is_some_and(|(_, part)| part == Some(HEAD.into())) {
            break;
        }
    }
    let focused = fixture.focused_stop().expect("a part is focused");
    assert_eq!(focused.1, Some(HEAD.into()), "Tab enters the header part");
    let before = seen.opened.get();
    fixture.key(Key::Enter, Modifiers::NONE);
    assert_eq!(seen.opened.get(), before + 1, "plain Enter activates the focused part");
    fixture.key(Key::Enter, Modifiers::CTRL | Modifiers::COMMAND);
    assert_eq!(seen.opened.get(), before + 2, "modified Enter activates the same part");
}
