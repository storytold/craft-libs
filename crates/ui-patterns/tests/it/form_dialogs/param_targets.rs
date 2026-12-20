//! Semantic targets for shared range controls. Fixtures and gestures are authored here; clocks are controlled.
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_ui::contract::{Bind, Role};
use craft_ui::form::SliderFieldLayout;
use craft_ui::patterns::form_dialogs::{DialogFields, Param, ParamDialog, ParamKind, ParamRows};
use craft_ui::testing::{Fixture, Target, trial};
use craft_ui::value_drag::SliderScale;
use egui::{Event, Key, Modifiers, PointerButton, vec2};

struct Ranges {
    fixture: Fixture,
    values: Rc<RefCell<DialogFields>>,
    target: Rc<Cell<u64>>,
    popup: bool,
}

impl Ranges {
    fn new(layout: SliderFieldLayout, popup: bool, opted_in: bool) -> Self {
        let values = Rc::new(RefCell::new(DialogFields::from_pairs([("amount", 50.0)])));
        let target = Rc::new(Cell::new(1));
        let (shown, shown_target) = (values.clone(), target.clone());
        let mut fixture = Fixture::new(move |ui| {
            let row = Param::new("amount", "Amount", ParamKind::range(0.0, 100.0, 50.0, SliderScale::Linear)).decimals(2);
            let row = if opted_in { row.range_edit_target(shown_target.get()) } else { row };
            let row = if popup { row.popup_slider() } else { row };
            ParamRows::new("Targets", &[row], Bind::bound(&mut *shown.borrow_mut())).sliders(layout).show(ui);
        });
        fixture.settle();
        Self { fixture, values, target, popup }
    }

    fn value(&self) -> f64 {
        self.values.borrow().number("amount").expect("the range holds its value")
    }

    fn field(&self) -> Target {
        self.fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the actual range editor")
    }

    fn slider(&mut self) -> Target {
        if self.popup && self.fixture.by_role(Role::SLIDER).is_empty() {
            let arrow = self.fixture.by_label("Slider").expect("the popup arrow");
            self.fixture.click(&arrow).settle();
        }
        self.fixture.by_role(Role::SLIDER).into_iter().next().expect("the actual range slider")
    }
}

// Whole inputs satisfy every layout's existing numeric policy; only target lifetime is under test.
fn pending_text(layout: SliderFieldLayout, popup: bool) {
    let mut h = Ranges::new(layout, popup, true);
    let field = h.field();
    h.fixture.click(&field).settle();
    h.fixture.key(Key::A, Modifiers::COMMAND).type_text("63").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(h.value(), 63.0, "an unchanged target commits ordinary typing");
    h.values.borrow_mut().set("amount", 50.0);
    h.fixture.settle();
    let field = h.field();
    h.fixture.click(&field).settle();
    h.fixture.key(Key::A, Modifiers::COMMAND).type_text("72").settle();
    assert_eq!(h.value(), 50.0, "the draft is genuinely pending");
    assert!(h.fixture.tree().value_of(field.node).unwrap_or_default().contains("72"));
    h.target.set(2);
    h.fixture.settle();
    assert_eq!(h.field().node, field.node, "semantic targets preserve control identity");
    h.fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(h.value(), 50.0, "the previous target's pending text cannot commit into an equal-valued new target");
    let field = h.field();
    h.fixture.click(&field).settle();
    h.fixture.key(Key::A, Modifiers::COMMAND).type_text("81").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(h.value(), 81.0, "a fresh edit of the new target still commits");
}

fn held_slider(layout: SliderFieldLayout, popup: bool) {
    let mut h = Ranges::new(layout, popup, true);
    let slider = h.slider();
    let from = slider.center();
    let by = vec2(slider.rect.width() / 10.0, 0.0);
    h.fixture.drag_hold_at(from, by).settle();
    let first = h.value();
    assert!(first > 50.0, "the real held slider changes its original target");
    h.fixture.frame(vec![Event::PointerMoved(from + by * 1.5)]).settle();
    let before_switch = h.value();
    assert!(before_switch > first, "the unchanged target continues the same held gesture");
    h.target.set(2);
    h.fixture.frame(vec![Event::PointerMoved(from + by * 2.0)]).settle();
    assert_eq!(h.value(), before_switch, "the previous target's held slider cannot edit the equal-valued new target");
    h.fixture
        .frame(vec![Event::PointerButton { pos: from + by * 2.0, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }])
        .settle();
    assert_eq!(h.value(), before_switch, "releasing the previous target's press cannot edit the new target");
    let slider = h.slider();
    h.fixture.drag(&slider, vec2(-slider.rect.width() / 10.0, 0.0)).settle();
    assert_ne!(h.value(), before_switch, "a fresh press can edit the new target");
}

#[trial]
fn inline_range_retires_pending_text_on_an_equal_value_target_change() {
    pending_text(SliderFieldLayout::Inline, false);
}

#[trial]
fn stacked_range_retires_pending_text_on_an_equal_value_target_change() {
    pending_text(SliderFieldLayout::Stacked, false);
}

#[trial]
fn popup_range_retires_pending_text_on_an_equal_value_target_change() {
    pending_text(SliderFieldLayout::Inline, true);
}

#[trial]
fn inline_range_retires_a_held_slider_on_an_equal_value_target_change() {
    held_slider(SliderFieldLayout::Inline, false);
}

#[trial]
fn stacked_range_retires_a_held_slider_on_an_equal_value_target_change() {
    held_slider(SliderFieldLayout::Stacked, false);
}

#[trial]
fn popup_range_retires_a_held_slider_on_an_equal_value_target_change() {
    held_slider(SliderFieldLayout::Inline, true);
}

#[trial]
fn ordinary_ranges_keep_their_existing_pending_text_contract() {
    for (layout, popup) in [(SliderFieldLayout::Inline, false), (SliderFieldLayout::Stacked, false), (SliderFieldLayout::Inline, true)] {
        let mut h = Ranges::new(layout, popup, false);
        let field = h.field();
        h.fixture.click(&field).settle();
        h.fixture.key(Key::A, Modifiers::COMMAND).type_text("63").settle();
        h.target.set(2);
        h.fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(h.value(), 63.0, "rows that do not opt in keep their original typing contract");
    }
}

#[trial]
fn range_semantic_targets_preserve_the_dialog_history_revision() {
    for popup in [false, true] {
        let values = Rc::new(RefCell::new(DialogFields::new()));
        let shown = values.clone();
        let mut fixture = Fixture::new(move |ui| {
            let amount = Param::new("amount", "Amount", ParamKind::range(0.0, 100.0, 50.0, SliderScale::Linear)).range_edit_target(1);
            let amount = if popup { amount.popup_slider() } else { amount };
            let other = Param::new("other", "Other", ParamKind::range(0.0, 100.0, 50.0, SliderScale::Linear));
            ParamDialog::new("target-history", "History", vec![amount, other]).values(Bind::bound(&mut *shown.borrow_mut())).history(true).show(ui);
        });
        fixture.settle();
        let field = |fixture: &Fixture| {
            let tree = fixture.tree();
            fixture.by_role(Role::SPIN_BUTTON).into_iter().find(|target| tree.name_of(target.node) == Some("Amount")).unwrap()
        };
        let initial = values.borrow().number("amount");
        fixture.click(&field(&fixture)).key(Key::A, Modifiers::COMMAND).type_text("3+3").settle();
        fixture.advance(2.0).settle();
        fixture.type_text("+1").advance(2.0).key(Key::Tab, Modifiers::NONE).settle();
        assert_ne!(values.borrow().number("amount"), initial, "the initial commit creates a real history step");
        let tree = fixture.tree();
        let slider = fixture.by_role(Role::SLIDER).into_iter().find(|target| tree.name_of(target.node) == Some("Other")).unwrap();
        let before = values.borrow().number("other");
        fixture.drag(&slider, vec2(30.0, 0.0)).settle();
        assert_ne!(values.borrow().number("other"), before);
        fixture.key(Key::Z, Modifiers::COMMAND).settle();
        assert_eq!(values.borrow().number("other"), before, "dialog Undo restores the unrelated slider");
        fixture.click(&field(&fixture)).key(Key::Z, Modifiers::COMMAND).settle();
        assert_eq!(values.borrow().number("amount"), initial, "semantic target does not mask the dialog's new history revision");
    }
}

#[trial]
fn a_range_target_change_keeps_focus_and_fresh_typing_reaches_the_new_target() {
    for (layout, popup) in [(SliderFieldLayout::Inline, false), (SliderFieldLayout::Stacked, false), (SliderFieldLayout::Inline, true)] {
        let mut h = Ranges::new(layout, popup, true);
        let field = h.field();
        h.fixture.click(&field).settle();
        h.fixture.key(Key::A, Modifiers::COMMAND).type_text("72").settle();
        let focus = h.fixture.focused().expect("the real range editor is focused");
        h.target.set(2);
        h.fixture.settle();
        assert_eq!(h.fixture.focused(), Some(focus), "a row's semantic target update retains keyboard focus");
        h.fixture.key(Key::A, Modifiers::COMMAND).type_text("81").key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(h.value(), 81.0, "typing without refocusing reaches the new target");
    }
}
