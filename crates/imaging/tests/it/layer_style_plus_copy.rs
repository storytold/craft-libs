//! The `+` of a Drop Shadow in the Layer Style dialog's effect list (storytold/photocraft#14889): on a shadow's row it
//! adds a copy of that shadow; adding one to a layer that has none takes the spec's defaults.

use std::cell::RefCell;
use std::rc::Rc;

use craft_imaging::layer_style::{
    Contour, EffectId, EffectInstance, EffectKind, EffectSpec, LayerStyle, LayerStyleDraft, LayerStylePage, StyleParams, StyleValue,
};
use craft_imaging::ui::layer_style::LayerStyleDialog;
use craft_theme::Srgba;
use craft_ui::contract::Role;
use craft_ui::testing::access::name;
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Key, Modifiers, Vec2};

/// Applies every edit the dialog reports, as a host does.
fn rig(draft: LayerStyleDraft) -> (Fixture, Rc<RefCell<LayerStyleDraft>>) {
    let draft = Rc::new(RefCell::new(draft));
    let shown = draft.clone();
    let specs = vec![EffectSpec::photoshop(EffectKind::DropShadow)];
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

/// A red Drop Shadow at Distance 10 with every other value away from the factory defaults.
fn red_shadow(id: u32) -> EffectInstance {
    let defaults = EffectSpec::photoshop(EffectKind::DropShadow).defaults;
    let mut params = defaults.clone();
    params.set("blend", StyleValue::Text("Screen".into()));
    params.set("color", StyleValue::Color(Srgba::from_hex("#ff0000").unwrap_or(Srgba::BLACK)));
    params.set("opacity", StyleValue::Number(40.0));
    params.set("angle", StyleValue::Number(-30.0));
    params.set("useGlobalLight", StyleValue::Bool(false));
    params.set("distance", StyleValue::Number(10.0));
    params.set("spread", StyleValue::Number(20.0));
    params.set("size", StyleValue::Number(12.0));
    let cone =
        Contour::presets().into_iter().find(|contour| contour != &Contour::linear()).unwrap_or_else(|| panic!("a contour preset besides Linear"));
    params.set("contour", StyleValue::Contour(cone));
    params.set("antiAlias", StyleValue::Bool(true));
    params.set("noise", StyleValue::Number(15.0));
    params.set("knocksOut", StyleValue::Bool(false));
    for (key, value) in defaults.0.iter() {
        assert_ne!(params.get(key), Some(value), "{key} differs from the default, so a fresh shadow cannot pass as a copy");
    }
    EffectInstance { id: EffectId(id), kind: EffectKind::DropShadow, on: true, params }
}

fn selected(effects: Vec<EffectInstance>, page: EffectId) -> LayerStyleDraft {
    let mut draft = LayerStyleDraft::new(LayerStyle { effects, ..LayerStyle::default() });
    draft.page = LayerStylePage::Effect(page);
    draft
}

/// The copy carries every value of its source, has its own id, is selected, and changing it leaves the source alone.
fn assert_selected_copy_of(draft: &mut LayerStyleDraft, source: &EffectInstance) {
    let copies: Vec<EffectInstance> = draft.style.instances(EffectKind::DropShadow).filter_map(|id| draft.style.effect(id).cloned()).collect();
    let [original, copy] = copies.as_slice() else { panic!("the source and one copy: {copies:?}") };
    assert_eq!(original, source);
    assert_ne!(copy.id, source.id);
    assert_eq!(copy.params, source.params);
    assert_eq!(draft.page, LayerStylePage::Effect(copy.id));
    draft.set_param(copy.id, "distance", StyleValue::Number(3.0));
    assert_eq!(draft.style.effect(source.id), Some(source));
}

#[trial]
fn the_selected_drop_shadow_plus_adds_a_copy_of_it() {
    let red = red_shadow(1);
    let (mut fixture, draft) = rig(selected(vec![red.clone()], red.id));
    fixture.click(&one(&fixture, Role::BUTTON, "Add another Drop Shadow"));
    fixture.idle(2);
    assert_selected_copy_of(&mut draft.borrow_mut(), &red);
}

#[trial]
fn the_plus_key_on_the_selected_drop_shadow_adds_a_copy_of_it() {
    let red = red_shadow(1);
    let (mut fixture, draft) = rig(selected(vec![red.clone()], red.id));
    fixture.click(&one(&fixture, Role::LIST_ITEM, "Drop Shadow"));
    fixture.idle(2);
    fixture.key(Key::Plus, Modifiers::NONE);
    fixture.idle(2);
    assert_selected_copy_of(&mut draft.borrow_mut(), &red);
}

#[trial]
fn a_drop_shadow_added_where_there_is_none_takes_the_defaults() {
    let (mut fixture, draft) = rig(LayerStyleDraft::new(LayerStyle::default()));
    fixture.click(&one(&fixture, Role::LIST_ITEM, "Drop Shadow"));
    fixture.idle(2);
    let draft = draft.borrow();
    let added: Vec<&StyleParams> = draft.style.instances(EffectKind::DropShadow).filter_map(|id| draft.style.effect(id)).map(|e| &e.params).collect();
    // A shadow also keeps its own angle apart from the shared light (photocraft#15895): the defaults' angle as `localAngle`.
    let mut expected = EffectSpec::photoshop(EffectKind::DropShadow).defaults;
    let own = expected.get("angle").cloned().expect("the defaults hold an angle");
    expected.set("localAngle", own);
    assert_eq!(added, [&expected]);
}
