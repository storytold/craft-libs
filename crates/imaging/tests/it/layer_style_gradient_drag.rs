//! A Gradient Overlay offset drag ends with its instance and with its page, as the Pattern Overlay phase drag does: an
//! instance that reuses the id, or a return to the page mid-press, starts a drag of its own.

use std::cell::RefCell;
use std::rc::Rc;

use craft_imaging::layer_style::{
    EffectId, EffectInstance, EffectKind, EffectSpec, LayerStyle, LayerStyleDraft, LayerStylePage, StyleParams, StyleValue,
};
use craft_imaging::ui::layer_style::LayerStyleDialog;
use craft_ui::testing::{Fixture, trial};
use egui::Vec2;

const LAYER: [f64; 2] = [100.0, 100.0];

/// A draft with a Gradient Overlay (`fx1`, at offset 0, 0) and a Drop Shadow (`fx2`), showing the Gradient Overlay page.
fn draft() -> LayerStyleDraft {
    let mut params = StyleParams::default();
    params.set("offset", StyleValue::Point([0.0, 0.0]));
    let effects = vec![
        EffectInstance { id: EffectId(1), kind: EffectKind::GradientOverlay, on: true, params },
        EffectInstance { id: EffectId(2), kind: EffectKind::DropShadow, on: true, params: StyleParams::default() },
    ];
    let mut draft = LayerStyleDraft::new(LayerStyle { effects, ..LayerStyle::default() });
    draft.page = LayerStylePage::Effect(EffectId(1));
    draft
}

fn offset(draft: &LayerStyleDraft, id: EffectId) -> Option<StyleValue> {
    draft.style.effect(id).and_then(|e| e.params.get("offset").cloned())
}

/// Gradient Overlay parameters at `offset`.
fn at(offset: [f64; 2]) -> StyleParams {
    let mut params = EffectSpec::photoshop(EffectKind::GradientOverlay).defaults;
    params.set("offset", StyleValue::Point(offset));
    params
}

#[trial]
fn removing_the_dragged_instance_ends_its_drag() {
    let mut draft = draft();
    draft.remove_instance(EffectId(2));
    draft.drag_gradient(true, [0.0, 0.0], LAYER);
    draft.drag_gradient(false, [30.0, 20.0], LAYER);
    // Mid-press, the dragged instance goes and a new one takes its id.
    draft.remove_instance(EffectId(1));
    let id = draft.add_instance(EffectKind::GradientOverlay, &at([-0.5, 0.2]));
    assert_eq!(id, EffectId(1));
    // The next pass starts a drag from the new instance's own offset, counting the travel so far as its zero.
    draft.drag_gradient(false, [40.0, 25.0], LAYER);
    draft.drag_gradient(false, [50.0, 30.0], LAYER);
    assert_eq!(offset(&draft, id), Some(StyleValue::Point([-0.4, 0.25])));
}

#[trial]
fn deleting_the_dragged_instance_in_the_dialog_ends_its_drag() {
    let shown = Rc::new(RefCell::new(draft()));
    let host = shown.clone();
    let channels = ["R", "G", "B"].map(String::from).to_vec();
    let mut fixture = Fixture::new(move |ui| {
        let mut draft = host.borrow_mut();
        let out = LayerStyleDialog::new("Layer Style", &draft, &channels).show(ui);
        out.apply_view(&mut draft);
        if let Some(style) = out.edit.value() {
            draft.style = style.clone();
        }
    });
    fixture.room(Vec2::new(900.0, 1400.0)).settle();
    {
        let mut draft = shown.borrow_mut();
        draft.drag_gradient(true, [0.0, 0.0], LAYER);
        assert!(draft.drag_gradient(false, [30.0, 20.0], LAYER));
    }
    fixture.click(&fixture.by_label("Delete effect").expect("Delete effect"));
    fixture.idle(2);
    // The dialog removes on its copy of the draft, so the host's draft must end the drag itself.
    let draft = shown.borrow();
    assert!(draft.style.effect(EffectId(1)).is_none());
    assert!(draft.gradient_drag.is_none());
}

#[trial]
fn a_return_to_the_page_does_not_add_the_travel_made_elsewhere() {
    let mut draft = draft();
    draft.drag_gradient(true, [0.0, 0.0], LAYER);
    draft.drag_gradient(false, [10.0, 0.0], LAYER);
    draft.page = LayerStylePage::Effect(EffectId(2));
    draft.drag_shadow(&StyleParams::default(), false, [110.0, 0.0]);
    draft.page = LayerStylePage::Effect(EffectId(1));
    draft.drag_gradient(false, [111.0, 0.0], LAYER);
    assert_eq!(offset(&draft, EffectId(1)), Some(StyleValue::Point([0.1, 0.0])));
    draft.drag_gradient(false, [121.0, 0.0], LAYER);
    assert_eq!(offset(&draft, EffectId(1)), Some(StyleValue::Point([0.2, 0.0])));
}

#[trial]
fn a_return_through_the_draft_page_changes_does_not_add_the_travel_made_elsewhere() {
    let mut draft = draft();
    draft.drag_gradient(true, [0.0, 0.0], LAYER);
    draft.drag_gradient(false, [10.0, 0.0], LAYER);
    draft.open_on(EffectKind::DropShadow);
    draft.open_on(EffectKind::GradientOverlay);
    draft.drag_gradient(false, [111.0, 0.0], LAYER);
    draft.drag_gradient(false, [121.0, 0.0], LAYER);
    assert_eq!(offset(&draft, EffectId(1)), Some(StyleValue::Point([0.2, 0.0])));
}

#[trial]
fn a_preset_ends_the_drag_on_the_instance_it_replaces() {
    let mut draft = draft();
    draft.drag_gradient(true, [0.0, 0.0], LAYER);
    draft.drag_gradient(false, [30.0, 20.0], LAYER);
    draft.apply_preset(vec![(EffectKind::GradientOverlay, true, at([-0.5, 0.2]))]);
    draft.drag_gradient(false, [31.0, 21.0], LAYER);
    assert_eq!(offset(&draft, EffectId(1)), Some(StyleValue::Point([-0.5, 0.2])));
}
