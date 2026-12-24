//! The "+" of the Layer Style dialog's effect list adds a ticked effect, also from a row that is switched off or that
//! the layer does not have (storytold/photocraft#29112).

use std::cell::RefCell;
use std::rc::Rc;

use craft_imaging::layer_style::{
    EffectId, EffectInstance, EffectKind, EffectSpec, LayerStyle, LayerStyleDraft, LayerStylePage, StyleParams, StyleValue,
};
use craft_imaging::ui::layer_style::LayerStyleDialog;
use craft_ui::contract::Role;
use craft_ui::testing::access::name;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Vec2};

/// The dialog over the factory tables; every change it reports is applied to the draft.
fn rig(draft: LayerStyleDraft) -> (Fixture, Rc<RefCell<LayerStyleDraft>>) {
    rig_with(draft, EffectKind::ALL.into_iter().map(EffectSpec::photoshop).collect())
}

/// [`rig`] over the given tables.
fn rig_with(draft: LayerStyleDraft, specs: Vec<EffectSpec>) -> (Fixture, Rc<RefCell<LayerStyleDraft>>) {
    let draft = Rc::new(RefCell::new(draft));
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

/// Clicks the button named `label`.
fn click_button(fixture: &mut Fixture, label: &str) {
    let target = fixture.by_role(Role::BUTTON).into_iter().find(|target| name(fixture.tree(), target.node) == Some(label));
    let Some(target) = target else { panic!("a button named {label}") };
    fixture.click(&target);
    fixture.idle(2);
}

fn effects(draft: &LayerStyleDraft, kind: EffectKind) -> Vec<EffectInstance> {
    draft.style.instances(kind).filter_map(|id| draft.style.effect(id).cloned()).collect()
}

/// Every effect that allows several has a "+" named after it on a layer with no effects; the others have none.
#[trial]
fn only_the_effects_that_allow_several_have_a_plus_when_unused() {
    let (fixture, _) = rig(LayerStyleDraft::new(LayerStyle::default()));
    let buttons = fixture.by_role(Role::BUTTON);
    let mut adders: Vec<&str> =
        buttons.iter().filter_map(|target| name(fixture.tree(), target.node)).filter(|label| label.starts_with("Add another")).collect();
    adders.sort_unstable();
    let expected =
        ["Add another Color Overlay", "Add another Drop Shadow", "Add another Gradient Overlay", "Add another Inner Shadow", "Add another Stroke"];
    assert_eq!(adders, expected);
}

/// The arrow key moves the lead from the Stroke to the unused Inner Shadow below it; the `+` key acts on that row.
#[trial]
fn the_plus_key_on_an_unused_effect_does_what_its_plus_does() {
    let stroke = EffectInstance { id: EffectId(1), kind: EffectKind::Stroke, on: true, params: EffectSpec::photoshop(EffectKind::Stroke).defaults };
    let (mut fixture, draft) = rig(LayerStyleDraft::new(LayerStyle { effects: vec![stroke], ..LayerStyle::default() }));
    let row = fixture.by_role(Role::LIST_ITEM).into_iter().find(|target| name(fixture.tree(), target.node) == Some("Stroke"));
    let Some(row) = row else { panic!("a Stroke row") };
    fixture.click(&row);
    fixture.idle(2);
    fixture.key(Key::ArrowDown, Modifiers::NONE).idle(2);
    fixture.key(Key::Plus, Modifiers::NONE).idle(2);
    let draft = draft.borrow();
    let shadows = effects(&draft, EffectKind::InnerShadow);
    let [upper, lower] = shadows.as_slice() else { panic!("two shadows: {shadows:?}") };
    assert!(upper.on);
    assert!(!lower.on);
    assert_eq!(draft.page, LayerStylePage::Effect(upper.id));
    assert_eq!(effects(&draft, EffectKind::Stroke).len(), 1);
}

#[trial]
fn the_plus_of_an_unused_effect_adds_a_ticked_one_above_an_unticked_one() {
    let (mut fixture, draft) = rig(LayerStyleDraft::new(LayerStyle::default()));
    click_button(&mut fixture, "Add another Color Overlay");
    let draft = draft.borrow();
    let overlays = effects(&draft, EffectKind::ColorOverlay);
    let [upper, lower] = overlays.as_slice() else { panic!("two overlays: {overlays:?}") };
    assert!(upper.on);
    assert!(!lower.on);
    assert_eq!(upper.params, lower.params);
    assert_eq!(draft.page, LayerStylePage::Effect(upper.id));
}

#[trial]
fn the_plus_of_an_unused_drop_shadow_adds_the_ticked_one_below() {
    let (mut fixture, draft) = rig(LayerStyleDraft::new(LayerStyle::default()));
    click_button(&mut fixture, "Add another Drop Shadow");
    let draft = draft.borrow();
    let shadows = effects(&draft, EffectKind::DropShadow);
    let [upper, lower] = shadows.as_slice() else { panic!("two shadows: {shadows:?}") };
    assert!(!upper.on);
    assert!(lower.on);
    assert_eq!(draft.page, LayerStylePage::Effect(lower.id));
}

#[trial]
fn the_plus_of_an_unused_effect_limited_to_one_adds_only_a_ticked_one() {
    let spec = EffectSpec { max_instances: Some(1), ..EffectSpec::photoshop(EffectKind::ColorOverlay) };
    let (mut fixture, draft) = rig_with(LayerStyleDraft::new(LayerStyle::default()), vec![spec]);
    click_button(&mut fixture, "Add another Color Overlay");
    let draft = draft.borrow();
    let overlays = effects(&draft, EffectKind::ColorOverlay);
    let [only] = overlays.as_slice() else { panic!("one overlay: {overlays:?}") };
    assert!(only.on);
    assert_eq!(draft.page, LayerStylePage::Effect(only.id));
}

#[trial]
fn the_plus_of_a_switched_off_effect_adds_a_ticked_copy() {
    for (kind, label) in [
        (EffectKind::Stroke, "Add another Stroke"),
        (EffectKind::InnerShadow, "Add another Inner Shadow"),
        (EffectKind::DropShadow, "Add another Drop Shadow"),
    ] {
        let mut params = StyleParams::default();
        params.set("size", StyleValue::Number(10.0));
        let source = EffectInstance { id: EffectId(1), kind, on: false, params };
        let mut start = LayerStyleDraft::new(LayerStyle { effects: vec![source.clone()], ..LayerStyle::default() });
        start.page = LayerStylePage::Effect(source.id);
        let (mut fixture, draft) = rig(start);
        click_button(&mut fixture, label);
        let draft = draft.borrow();
        let all = effects(&draft, kind);
        assert_eq!(all.len(), 2, "{kind:?}");
        assert!(all.contains(&source), "{kind:?}: the source stays off with its values");
        let Some(copy) = all.iter().find(|effect| effect.id != source.id) else { panic!("{kind:?}: a copy") };
        assert!(copy.on, "{kind:?}");
        assert_eq!(copy.params, source.params, "{kind:?}");
        assert_eq!(draft.page, LayerStylePage::Effect(copy.id), "{kind:?}");
    }
}
