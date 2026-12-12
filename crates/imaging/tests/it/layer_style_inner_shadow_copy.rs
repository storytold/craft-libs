//! The "+" of a selected Inner Shadow (storytold/photocraft#14938): it adds a copy of that shadow above it and selects
//! the copy. Adding an Inner Shadow to a layer that has none keeps the kind's fresh values.

use std::cell::RefCell;
use std::rc::Rc;

use craft_imaging::layer_style::{
    EffectId, EffectInstance, EffectKind, EffectSpec, LayerStyle, LayerStyleDraft, LayerStylePage, StyleParams, StyleValue,
};
use craft_imaging::ui::layer_style::LayerStyleDialog;
use craft_theme::Srgba;
use craft_ui::contract::Role;
use craft_ui::testing::access::name;
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Key, Modifiers, Vec2};

/// The room the dialog is shown in: tall enough for the Inner Shadow page.
const ROOM: Vec2 = Vec2::new(900.0, 1400.0);

/// A rig over the factory tables that applies every change the dialog reports to `draft`.
fn rig(effects: Vec<EffectInstance>, selected: EffectId) -> (Fixture, Rc<RefCell<LayerStyleDraft>>) {
    let mut draft = LayerStyleDraft::new(LayerStyle { effects, ..LayerStyle::default() });
    draft.page = LayerStylePage::Effect(selected);
    let draft = Rc::new(RefCell::new(draft));
    let shown = draft.clone();
    let specs: Vec<EffectSpec> = EffectKind::ALL.into_iter().map(EffectSpec::photoshop).collect();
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
    fixture.room(ROOM).settle();
    (fixture, draft)
}

/// The nodes of `role` named `label`, top to bottom.
fn named(fixture: &Fixture, role: Role, label: &str) -> Vec<Target> {
    let mut found: Vec<Target> = fixture.by_role(role).into_iter().filter(|target| name(fixture.tree(), target.node) == Some(label)).collect();
    found.sort_by(|a, b| a.rect.top().total_cmp(&b.rect.top()));
    found
}

/// An Inner Shadow with every value off the factory one, in `color` at `distance`.
fn shadow(id: u32, color: &str, distance: f64) -> EffectInstance {
    let mut params = StyleParams::default();
    params.set("blend", StyleValue::Text("Screen".to_owned()));
    params.set("color", StyleValue::Color(Srgba::from_hex(color).unwrap_or(Srgba::BLACK)));
    params.set("opacity", StyleValue::Number(40.0));
    params.set("angle", StyleValue::Number(90.0));
    params.set("useGlobalLight", StyleValue::Bool(false));
    params.set("distance", StyleValue::Number(distance));
    params.set("choke", StyleValue::Number(12.0));
    params.set("size", StyleValue::Number(0.0));
    params.set("antiAlias", StyleValue::Bool(true));
    params.set("noise", StyleValue::Number(8.0));
    EffectInstance { id: EffectId(id), kind: EffectKind::InnerShadow, on: true, params }
}

/// Every effect of `draft` without its id, top to bottom.
fn effects(draft: &LayerStyleDraft) -> Vec<(EffectKind, bool, StyleParams)> {
    draft.style.effects.iter().map(|effect| (effect.kind, effect.on, effect.params.clone())).collect()
}

fn values(effect: &EffectInstance) -> (EffectKind, bool, StyleParams) {
    (effect.kind, effect.on, effect.params.clone())
}

#[trial]
fn the_plus_of_the_only_inner_shadow_adds_a_copy_above_it() {
    let blue = shadow(1, "#0000ff", 9.0);
    let (mut fixture, draft) = rig(vec![blue.clone()], blue.id);
    let plus = named(&fixture, Role::BUTTON, "Add another Inner Shadow");
    fixture.click(plus.first().expect("the Inner Shadow row has a plus"));
    fixture.idle(2);
    let draft = draft.borrow();
    assert_eq!(effects(&draft), [values(&blue), values(&blue)], "a copy with every value of its source, beside it");
    let copy = draft.style.effects[0].id;
    assert_ne!(copy, blue.id, "the copy has its own id");
    assert_eq!(draft.style.effects[1], blue, "the source stays below, unchanged");
    assert_eq!(draft.page, LayerStylePage::Effect(copy), "the copy is selected");
}

#[trial]
fn the_plus_of_the_selected_lower_shadow_copies_it_above_itself_and_the_copy_is_independent() {
    let blue = shadow(1, "#0000ff", 5.0);
    let red = shadow(2, "#ff0000", 10.0);
    let (mut fixture, draft) = rig(vec![blue.clone(), red.clone()], red.id);
    let plus = named(&fixture, Role::BUTTON, "Add another Inner Shadow 2");
    fixture.click(plus.first().expect("the second Inner Shadow row has a plus"));
    fixture.idle(2);
    let mut draft = draft.borrow_mut();
    assert_eq!(effects(&draft), [values(&blue), values(&red), values(&red)], "the copy of red goes between blue and red");
    let copy = draft.style.effects[1].id;
    assert!(copy != blue.id && copy != red.id, "the copy has its own id");
    assert_eq!(draft.page, LayerStylePage::Effect(copy), "the copy is selected");
    draft.set_param(copy, "distance", StyleValue::Number(30.0));
    assert_eq!(draft.style.effect(red.id), Some(&red), "changing the copy leaves its source alone");
}

#[trial]
fn the_add_key_on_the_selected_inner_shadow_copies_it() {
    let blue = shadow(1, "#0000ff", 9.0);
    let (mut fixture, draft) = rig(vec![blue.clone()], blue.id);
    let row = named(&fixture, Role::LIST_ITEM, "Inner Shadow");
    fixture.click(row.first().expect("an Inner Shadow row"));
    fixture.idle(2);
    fixture.key(Key::Plus, Modifiers::NONE).idle(2);
    let draft = draft.borrow();
    assert_eq!(effects(&draft), [values(&blue), values(&blue)], "the key adds a copy, as the plus does");
    assert_eq!(draft.style.effects[1], blue, "above its source");
}

#[trial]
fn an_inner_shadow_added_to_a_layer_without_one_takes_the_fresh_values() {
    let mut stroke = EffectSpec::photoshop(EffectKind::Stroke).defaults;
    stroke.set("size", StyleValue::Number(7.0));
    let other = EffectInstance { id: EffectId(1), kind: EffectKind::Stroke, on: true, params: stroke };
    let (mut fixture, draft) = rig(vec![other], EffectId(1));
    let row = named(&fixture, Role::LIST_ITEM, "Inner Shadow");
    fixture.click(row.first().expect("an absent Inner Shadow row"));
    fixture.idle(2);
    let draft = draft.borrow();
    let added: Vec<&EffectInstance> = draft.style.instances(EffectKind::InnerShadow).filter_map(|id| draft.style.effect(id)).collect();
    let [added] = added.as_slice() else { panic!("one Inner Shadow added, found {}", added.len()) };
    let mut fresh = EffectSpec::photoshop(EffectKind::InnerShadow).defaults;
    fresh.set("angle", StyleValue::Number(f64::from(draft.style.global_light)));
    assert_eq!(added.params, fresh, "the kind's fresh values, not a copy of another effect");
}
