//! A click on the name of a switched-off effect in the Layer Style dialog's effect list turns it on
//! (storytold/photocraft#29100); the keyboard only selects.

use std::cell::RefCell;
use std::rc::Rc;

use craft_imaging::layer_style::{EffectId, EffectInstance, EffectKind, EffectSpec, LayerStyle, LayerStyleDraft, LayerStylePage, StyleValue};
use craft_imaging::ui::layer_style::LayerStyleDialog;
use craft_ui::contract::Role;
use craft_ui::testing::access::name;
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Key, Modifiers, Vec2};

/// A Drop Shadow that is on, shown, above a Stroke of size 7 that is off. Applies every edit, as a host does.
fn rig() -> (Fixture, Rc<RefCell<LayerStyleDraft>>) {
    let specs = vec![EffectSpec::photoshop(EffectKind::DropShadow), EffectSpec::photoshop(EffectKind::Stroke)];
    let effects = specs
        .iter()
        .zip(1..)
        .map(|(spec, id)| EffectInstance { id: EffectId(id), kind: spec.kind, on: spec.kind != EffectKind::Stroke, params: spec.defaults.clone() })
        .collect();
    let mut start = LayerStyleDraft::new(LayerStyle { effects, ..LayerStyle::default() });
    start.set_param(EffectId(2), "size", StyleValue::Number(7.0));
    start.page = LayerStylePage::Effect(EffectId(1));
    let draft = Rc::new(RefCell::new(start));
    let shown = draft.clone();
    let channels = ["R", "G", "B"].map(String::from).to_vec();
    let mut fixture = Fixture::new(move |ui| {
        let mut draft = shown.borrow_mut();
        let out = LayerStyleDialog::new("Layer Style", &draft, &channels).specs(&specs).show(ui);
        out.apply_view(&mut draft);
        for event in out.edit {
            if let Some(value) = event.value() {
                draft.style = value.clone();
            }
        }
    });
    fixture.room(Vec2::new(900.0, 1400.0)).settle();
    (fixture, draft)
}

fn one(fixture: &Fixture, role: Role, label: &str) -> Target {
    fixture
        .by_role(role)
        .into_iter()
        .find(|target| name(fixture.tree(), target.node) == Some(label))
        .unwrap_or_else(|| panic!("a {role:?} named {label}"))
}

fn stroke_on(draft: &Rc<RefCell<LayerStyleDraft>>) -> bool {
    draft.borrow().style.effect(EffectId(2)).is_some_and(|stroke| stroke.on)
}

#[trial]
fn a_click_on_the_name_of_an_off_effect_turns_it_on() {
    let (mut fixture, draft) = rig();
    fixture.click(&one(&fixture, Role::LIST_ITEM, "Stroke"));
    fixture.idle(2);
    assert!(stroke_on(&draft));
    assert_eq!(draft.borrow().page, LayerStylePage::Effect(EffectId(2)));
    assert_eq!(draft.borrow().style.effect(EffectId(2)).and_then(|stroke| stroke.params.number("size")), Some(7.0));

    // A second click on the name leaves it on; the check box still turns it off.
    fixture.idle(60);
    fixture.click(&one(&fixture, Role::LIST_ITEM, "Stroke"));
    fixture.idle(2);
    assert!(stroke_on(&draft));
    fixture.click(&one(&fixture, Role::CHECK_BOX, "Stroke"));
    fixture.idle(2);
    assert!(!stroke_on(&draft));
}

#[trial]
fn the_keyboard_selects_an_off_effect_without_turning_it_on() {
    let (mut fixture, draft) = rig();
    fixture.click(&one(&fixture, Role::LIST_ITEM, "Drop Shadow"));
    fixture.idle(2);
    fixture.key(Key::ArrowDown, Modifiers::NONE);
    fixture.idle(2);
    assert_eq!(draft.borrow().page, LayerStylePage::Effect(EffectId(2)));
    assert!(!stroke_on(&draft));
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.idle(2);
    assert!(!stroke_on(&draft));
}
