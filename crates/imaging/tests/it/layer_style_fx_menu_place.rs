//! Where the fx menu of the Layer Style dialog puts another instance of an effect (storytold/photocraft#29104): right
//! above the selected instance of that effect, else after the last one.

use std::cell::RefCell;
use std::rc::Rc;

use craft_imaging::layer_style::{
    EffectId, EffectInstance, EffectKind, EffectSpec, LayerStyle, LayerStyleDraft, LayerStylePage, StyleParams, StyleValue,
};
use craft_imaging::ui::layer_style::LayerStyleDialog;
use craft_ui::contract::Role;
use craft_ui::testing::access::name;
use craft_ui::testing::{Fixture, trial};
use egui::Vec2;

/// An effect of `kind` with a size off the factory one.
fn effect(id: u32, kind: EffectKind) -> EffectInstance {
    let mut params = EffectSpec::photoshop(kind).defaults;
    params.set("size", StyleValue::Number(10.0));
    EffectInstance { id: EffectId(id), kind, on: true, params }
}

/// Clicks the node of `role` named `label`.
fn click(fixture: &mut Fixture, role: Role, label: &str) {
    let target = fixture.by_role(role).into_iter().find(|target| name(fixture.tree(), target.node) == Some(label));
    let Some(target) = target else { panic!("a {role:?} named {label}") };
    fixture.click(&target);
    fixture.idle(2);
}

/// Shows the dialog on `page`, picks `entry` in the fx menu and returns the draft after the host applied the edit.
fn pick(effects: Vec<EffectInstance>, page: LayerStylePage, entry: &str) -> LayerStyleDraft {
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
    click(&mut fixture, Role::BUTTON, "Add a layer style");
    click(&mut fixture, Role::MENU_ITEM, entry);
    let draft = draft.borrow();
    draft.clone()
}

fn ids(draft: &LayerStyleDraft) -> Vec<u32> {
    draft.style.effects.iter().map(|effect| effect.id.0).collect()
}

/// The values a new instance of `kind` starts with.
fn fresh(kind: EffectKind) -> Option<StyleParams> {
    let mut draft = LayerStyleDraft::new(LayerStyle::default());
    let id = draft.add_instance(kind, &EffectSpec::photoshop(kind).defaults);
    draft.style.effect(id).map(|effect| effect.params.clone())
}

#[trial]
fn the_fx_menu_puts_a_new_instance_above_the_selected_one() {
    for (kind, entry) in [
        (EffectKind::Stroke, "Stroke"),
        (EffectKind::InnerShadow, "Inner Shadow"),
        (EffectKind::ColorOverlay, "Color Overlay"),
        (EffectKind::GradientOverlay, "Gradient Overlay"),
        (EffectKind::DropShadow, "Drop Shadow"),
    ] {
        let draft = pick(vec![effect(1, kind), effect(2, kind)], LayerStylePage::Effect(EffectId(2)), entry);
        assert_eq!(ids(&draft), [1, 3, 2], "{kind:?}");
        assert_eq!(draft.page, LayerStylePage::Effect(EffectId(3)), "the new {kind:?} is selected");
        let added = draft.style.effect(EffectId(3)).map(|effect| (effect.on, effect.params.clone()));
        assert_eq!(added, fresh(kind).map(|params| (true, params)), "the new {kind:?} has the default values");
    }
}

#[trial]
fn the_fx_menu_adds_after_the_last_instance_while_another_page_is_selected() {
    for page in [LayerStylePage::Effect(EffectId(3)), LayerStylePage::Styles, LayerStylePage::Blending] {
        let effects = vec![effect(1, EffectKind::Stroke), effect(2, EffectKind::Stroke), effect(3, EffectKind::DropShadow)];
        let draft = pick(effects, page, "Stroke");
        assert_eq!(ids(&draft), [1, 2, 4, 3], "{page:?}");
    }
}
