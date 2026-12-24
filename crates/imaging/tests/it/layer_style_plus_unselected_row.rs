//! The "+" of an effect row copies that row while another page is shown (storytold/photocraft#29111).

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

/// An effect of `kind` with a size and an opacity off the factory ones.
fn effect(id: u32, kind: EffectKind, size: f64) -> EffectInstance {
    let mut params = EffectSpec::photoshop(kind).defaults;
    params.set("size", StyleValue::Number(size));
    params.set("opacity", StyleValue::Number(42.0));
    params.set("useGlobalLight", StyleValue::Bool(false));
    EffectInstance { id: EffectId(id), kind, on: true, params }
}

/// The dialog on `page`, over the factory tables; every change it reports is applied to the draft.
fn rig(effects: Vec<EffectInstance>, page: LayerStylePage) -> (Fixture, Rc<RefCell<LayerStyleDraft>>) {
    let mut draft = LayerStyleDraft::new(LayerStyle { effects, ..LayerStyle::default() });
    draft.page = page;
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
    fixture.room(Vec2::new(900.0, 1400.0)).settle();
    (fixture, draft)
}

/// Clicks the node of `role` named `label`.
fn click(fixture: &mut Fixture, role: Role, label: &str) {
    let target = fixture.by_role(role).into_iter().find(|target| name(fixture.tree(), target.node) == Some(label));
    let Some(target) = target else { panic!("a {role:?} named {label}") };
    fixture.click(&target);
    fixture.idle(2);
}

/// Shows the dialog on `page`, clicks the button named `plus` and returns the draft after the host applied the edit.
fn click_plus(effects: Vec<EffectInstance>, page: LayerStylePage, plus: &str) -> LayerStyleDraft {
    let (mut fixture, draft) = rig(effects, page);
    click(&mut fixture, Role::BUTTON, plus);
    let draft = draft.borrow();
    draft.clone()
}

/// The effects of `draft` without their ids, top to bottom.
fn values(effects: &[EffectInstance]) -> Vec<(EffectKind, bool, StyleParams)> {
    effects.iter().map(|effect| (effect.kind, effect.on, effect.params.clone())).collect()
}

#[trial]
fn the_plus_of_a_row_copies_it_while_blending_options_are_shown() {
    for kind in [EffectKind::Stroke, EffectKind::InnerShadow, EffectKind::DropShadow] {
        let source = effect(1, kind, 10.0);
        let label = match kind {
            EffectKind::Stroke => "Add another Stroke",
            EffectKind::InnerShadow => "Add another Inner Shadow",
            _ => "Add another Drop Shadow",
        };
        let draft = click_plus(vec![source.clone()], LayerStylePage::Blending, label);
        assert_eq!(values(&draft.style.effects), values(&[source.clone(), source.clone()]), "{kind:?}");
        let at = draft.style.effects.iter().position(|effect| effect.id != source.id);
        // A Stroke or Inner Shadow copy goes above its source, a Drop Shadow copy after it.
        assert_eq!(at, Some(usize::from(kind == EffectKind::DropShadow)), "the place of the {kind:?} copy");
        let copy = at.map(|at| draft.style.effects[at].id);
        assert_eq!(Some(draft.page), copy.map(LayerStylePage::Effect), "the copy of {kind:?} is selected");
    }
}

#[trial]
fn the_plus_of_the_first_stroke_copies_it_while_the_second_is_selected() {
    let first = effect(1, EffectKind::Stroke, 5.0);
    let second = effect(2, EffectKind::Stroke, 10.0);
    let draft = click_plus(vec![first.clone(), second.clone()], LayerStylePage::Effect(second.id), "Add another Stroke 1");
    let [copy, original, sibling] = draft.style.effects.as_slice() else { panic!("two originals and one copy") };
    assert_eq!(copy.params, first.params);
    assert_eq!(original, &first);
    assert_eq!(sibling, &second);
    assert_eq!(draft.page, LayerStylePage::Effect(copy.id));
}

/// The `+` key acts on the row that leads the list, which stays when the host shows another page.
#[trial]
fn the_plus_key_copies_the_lead_row_while_blending_options_are_shown() {
    let source = effect(1, EffectKind::Stroke, 10.0);
    let (mut fixture, draft) = rig(vec![source.clone()], LayerStylePage::Effect(source.id));
    click(&mut fixture, Role::LIST_ITEM, "Stroke");
    draft.borrow_mut().page = LayerStylePage::Blending;
    fixture.idle(2);
    fixture.key(Key::Plus, Modifiers::NONE).idle(2);
    let draft = draft.borrow();
    let [copy, original] = draft.style.effects.as_slice() else { panic!("the source and one copy") };
    assert_eq!(copy.params, source.params);
    assert_eq!(original, &source);
    assert_eq!(draft.page, LayerStylePage::Effect(copy.id));
}
