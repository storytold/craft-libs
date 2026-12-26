//! The "+" of a selected Color Overlay or Gradient Overlay (storytold/photocraft#29105): it adds a copy of that overlay
//! above it and selects the copy.

use std::cell::RefCell;
use std::rc::Rc;

use craft_color_ui::gradient::{ColorStop, GradientStops};
use craft_imaging::layer_style::{
    EffectId, EffectInstance, EffectKind, EffectSpec, LayerStyle, LayerStyleDraft, LayerStylePage, StyleParams, StyleValue,
};
use craft_imaging::ui::layer_style::LayerStyleDialog;
use craft_theme::Srgba;
use craft_ui::contract::Role;
use craft_ui::testing::access::name;
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Key, Modifiers, Vec2};

/// The room the dialog is shown in: tall enough for the overlay pages.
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

/// An overlay of `kind` with values off the factory ones.
fn overlay(id: u32, kind: EffectKind, opacity: f64) -> EffectInstance {
    let mut params = EffectSpec::photoshop(kind).defaults;
    params.set("blend", StyleValue::Text("Screen".to_owned()));
    params.set("opacity", StyleValue::Number(opacity));
    if kind == EffectKind::ColorOverlay {
        params.set("color", StyleValue::Color(Srgba::from_hex("#0000ff").unwrap_or(Srgba::BLACK)));
    } else {
        let stop = |at, hex: &str| ColorStop::new(at, Srgba::from_hex(hex).unwrap_or(Srgba::BLACK));
        params.set("stops", StyleValue::Gradient(GradientStops::new(vec![stop(0.0, "#ff0000"), stop(1.0, "#0000ff")])));
        params.set("angle", StyleValue::Number(33.0));
        params.set("scale", StyleValue::Number(70.0));
        params.set("reverse", StyleValue::Bool(true));
    }
    EffectInstance { id: EffectId(id), kind, on: true, params }
}

/// Every effect of `draft` without its id, top to bottom.
fn effects(draft: &LayerStyleDraft) -> Vec<(EffectKind, bool, StyleParams)> {
    draft.style.effects.iter().map(|effect| (effect.kind, effect.on, effect.params.clone())).collect()
}

fn values(effect: &EffectInstance) -> (EffectKind, bool, StyleParams) {
    (effect.kind, effect.on, effect.params.clone())
}

#[trial]
fn the_plus_of_a_selected_overlay_adds_a_copy_above_it() {
    for (kind, label) in [(EffectKind::ColorOverlay, "Color Overlay"), (EffectKind::GradientOverlay, "Gradient Overlay")] {
        let source = overlay(1, kind, 42.0);
        let (mut fixture, draft) = rig(vec![source.clone()], source.id);
        let plus = named(&fixture, Role::BUTTON, &format!("Add another {label}"));
        fixture.click(plus.first().expect("the overlay row has a plus"));
        fixture.idle(2);
        let draft = draft.borrow();
        assert_eq!(effects(&draft), [values(&source), values(&source)], "{label}: a copy with every value of its source");
        let copy = draft.style.effects[0].id;
        assert_ne!(copy, source.id, "{label}: the copy has its own id");
        assert_eq!(draft.style.effects[1], source, "{label}: the source stays below, unchanged");
        assert_eq!(draft.page, LayerStylePage::Effect(copy), "{label}: the copy is selected");
    }
}

#[trial]
fn the_plus_of_the_selected_lower_overlay_puts_the_copy_between_the_two() {
    for (kind, label) in [(EffectKind::ColorOverlay, "Color Overlay"), (EffectKind::GradientOverlay, "Gradient Overlay")] {
        let upper = overlay(1, kind, 80.0);
        let lower = overlay(2, kind, 42.0);
        let (mut fixture, draft) = rig(vec![upper.clone(), lower.clone()], lower.id);
        let plus = named(&fixture, Role::BUTTON, &format!("Add another {label} 2"));
        fixture.click(plus.first().expect("the lower overlay row has a plus"));
        fixture.idle(2);
        let draft = draft.borrow();
        assert_eq!(effects(&draft), [values(&upper), values(&lower), values(&lower)], "{label}: the copy goes between them");
        assert_eq!(draft.page, LayerStylePage::Effect(draft.style.effects[1].id), "{label}: the copy is selected");
        assert_eq!(draft.style.effects[2], lower, "{label}: the source stays below, unchanged");
    }
}

#[trial]
fn the_add_key_on_a_selected_overlay_copies_it() {
    for (kind, label) in [(EffectKind::ColorOverlay, "Color Overlay"), (EffectKind::GradientOverlay, "Gradient Overlay")] {
        let source = overlay(1, kind, 42.0);
        let (mut fixture, draft) = rig(vec![source.clone()], source.id);
        let row = named(&fixture, Role::LIST_ITEM, label);
        fixture.click(row.first().expect("an overlay row"));
        fixture.idle(2);
        fixture.key(Key::Plus, Modifiers::NONE).idle(2);
        let draft = draft.borrow();
        assert_eq!(effects(&draft), [values(&source), values(&source)], "{label}: the key adds a copy, as the plus does");
        assert_eq!(draft.style.effects[1], source, "{label}: above its source");
    }
}
