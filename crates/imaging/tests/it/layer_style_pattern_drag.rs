//! A drag on the image with the Pattern Overlay page shown moves the pattern (storytold/photocraft#14966): the phase
//! takes the drag's travel in document pixels, linked with the layer or not, and the other pages keep their own drags.

use std::cell::RefCell;
use std::rc::Rc;

use craft_imaging::layer_style::{
    EffectId, EffectInstance, EffectKind, EffectSpec, LayerStyle, LayerStyleDraft, LayerStylePage, StyleParams, StyleValue,
};
use craft_imaging::ui::layer_style::LayerStyleDialog;
use craft_ui::testing::{Fixture, trial};
use egui::Vec2;

/// A draft with a Pattern Overlay (`fx1`, Link with Layer `link`, at `phase` when given) and a Drop Shadow (`fx2`),
/// showing the Pattern Overlay page.
fn draft(link: bool, phase: Option<[f64; 2]>) -> LayerStyleDraft {
    let mut params = StyleParams::default();
    params.set("link", StyleValue::Bool(link));
    if let Some([x, y]) = phase {
        params.set("phaseX", StyleValue::Number(x));
        params.set("phaseY", StyleValue::Number(y));
    }
    let effects = vec![
        EffectInstance { id: EffectId(1), kind: EffectKind::PatternOverlay, on: true, params },
        EffectInstance { id: EffectId(2), kind: EffectKind::DropShadow, on: true, params: StyleParams::default() },
    ];
    let mut draft = LayerStyleDraft::new(LayerStyle { effects, ..LayerStyle::default() });
    draft.page = LayerStylePage::Effect(EffectId(1));
    draft
}

fn phase(draft: &LayerStyleDraft, id: EffectId) -> [Option<f64>; 2] {
    let params = draft.style.effect(id).map(|e| e.params.clone()).unwrap_or_default();
    [params.number("phaseX"), params.number("phaseY")]
}

/// A press, moves along the way to `to` and the release.
fn drag(draft: &mut LayerStyleDraft, to: [f64; 2]) {
    draft.drag_pattern(true, [0.0, 0.0]);
    for step in 1..=4 {
        let t = f64::from(step) / 4.0;
        draft.drag_pattern(false, [to[0] * t, to[1] * t]);
    }
    draft.end_drag();
}

#[trial]
fn a_drag_adds_its_travel_to_the_phase_linked_or_not() {
    let mut linked = draft(true, Some([5.0, 3.0]));
    assert!(linked.drags_on_canvas());
    drag(&mut linked, [30.0, 20.0]);
    assert_eq!(phase(&linked, EffectId(1)), [Some(35.0), Some(23.0)]);

    let mut unlinked = draft(false, Some([0.0, 0.0]));
    assert!(unlinked.drags_on_canvas());
    drag(&mut unlinked, [30.0, 20.0]);
    assert_eq!(phase(&unlinked, EffectId(1)), [Some(30.0), Some(20.0)]);
}

#[trial]
fn a_second_drag_starts_where_the_first_left_the_phase() {
    let mut draft = draft(true, Some([5.0, 3.0]));
    drag(&mut draft, [30.0, 20.0]);
    drag(&mut draft, [-10.0, 4.0]);
    assert_eq!(phase(&draft, EffectId(1)), [Some(25.0), Some(27.0)]);
}

#[trial]
fn a_press_without_travel_writes_no_phase() {
    let mut draft = draft(true, None);
    let before = draft.style.clone();
    assert!(!draft.drag_pattern(true, [0.0, 0.0]));
    draft.end_drag();
    assert_eq!(draft.style, before);
}

#[trial]
fn the_other_pages_keep_their_own_drags() {
    let mut on_shadow = draft(true, Some([5.0, 3.0]));
    on_shadow.page = LayerStylePage::Effect(EffectId(2));
    assert!(!on_shadow.drags_pattern());
    assert!(on_shadow.drags_on_canvas());
    assert!(!on_shadow.drag_pattern(true, [0.0, 0.0]));
    assert!(!on_shadow.drag_pattern(false, [30.0, 20.0]));
    assert_eq!(phase(&on_shadow, EffectId(1)), [Some(5.0), Some(3.0)]);

    let mut on_blending = draft(true, Some([5.0, 3.0]));
    on_blending.page = LayerStylePage::Blending;
    assert!(!on_blending.drags_on_canvas());
    assert!(!on_blending.drag_pattern(false, [30.0, 20.0]));

    // A shadow drag does not move the pattern on its page.
    let mut on_pattern = draft(true, Some([5.0, 3.0]));
    let before = on_pattern.style.clone();
    assert!(!on_pattern.drag_shadow(&StyleParams::default(), true, [30.0, 20.0]));
    assert_eq!(on_pattern.style, before);
}

#[trial]
fn removing_the_dragged_instance_ends_its_drag() {
    let mut draft = draft(true, Some([5.0, 3.0]));
    draft.remove_instance(EffectId(2));
    draft.drag_pattern(true, [0.0, 0.0]);
    draft.drag_pattern(false, [30.0, 20.0]);
    // Mid-press, the dragged instance goes and a new one takes its id.
    draft.remove_instance(EffectId(1));
    let mut params = StyleParams::default();
    params.set("phaseX", StyleValue::Number(-7.0));
    params.set("phaseY", StyleValue::Number(2.0));
    let id = draft.add_instance(EffectKind::PatternOverlay, &params);
    assert_eq!(id, EffectId(1));
    // The next pass starts a drag from the new instance's own phase, counting the travel so far as its zero.
    draft.drag_pattern(false, [40.0, 25.0]);
    draft.drag_pattern(false, [50.0, 30.0]);
    assert_eq!(phase(&draft, id), [Some(3.0), Some(7.0)]);
}

#[trial]
fn deleting_the_dragged_instance_in_the_dialog_ends_its_drag() {
    let shown = Rc::new(RefCell::new(draft(true, Some([5.0, 3.0]))));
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
        draft.drag_pattern(true, [0.0, 0.0]);
        assert!(draft.drag_pattern(false, [30.0, 20.0]));
    }
    fixture.click(&fixture.by_label("Delete effect").expect("Delete effect"));
    fixture.idle(2);
    // The dialog removes on its copy of the draft, so the host's draft must end the drag itself.
    let mut draft = shown.borrow_mut();
    assert!(draft.style.effect(EffectId(1)).is_none());
    assert!(draft.pattern_drag.is_none());
    draft.remove_instance(EffectId(2));
    let mut params = EffectSpec::photoshop(EffectKind::PatternOverlay).defaults;
    params.set("phaseX", StyleValue::Number(-7.0));
    params.set("phaseY", StyleValue::Number(2.0));
    let id = draft.add_instance(EffectKind::PatternOverlay, &params);
    assert_eq!(id, EffectId(1));
    draft.drag_pattern(false, [40.0, 25.0]);
    draft.drag_pattern(false, [50.0, 30.0]);
    assert_eq!(phase(&draft, id), [Some(3.0), Some(7.0)]);
}

#[trial]
fn a_return_to_the_page_does_not_add_the_travel_made_elsewhere() {
    let mut draft = draft(true, Some([5.0, 3.0]));
    draft.drag_pattern(true, [0.0, 0.0]);
    draft.drag_pattern(false, [10.0, 0.0]);
    draft.page = LayerStylePage::Effect(EffectId(2));
    draft.drag_shadow(&StyleParams::default(), false, [110.0, 0.0]);
    draft.page = LayerStylePage::Effect(EffectId(1));
    draft.drag_pattern(false, [111.0, 0.0]);
    assert_eq!(phase(&draft, EffectId(1)), [Some(15.0), Some(3.0)]);
    draft.drag_pattern(false, [121.0, 0.0]);
    assert_eq!(phase(&draft, EffectId(1)), [Some(25.0), Some(3.0)]);
}

#[trial]
fn a_preset_ends_the_drag_on_the_instance_it_replaces() {
    let mut draft = draft(true, Some([5.0, 3.0]));
    draft.drag_pattern(true, [0.0, 0.0]);
    draft.drag_pattern(false, [30.0, 20.0]);
    let mut params = StyleParams::default();
    params.set("phaseX", StyleValue::Number(-7.0));
    params.set("phaseY", StyleValue::Number(2.0));
    draft.apply_preset(vec![(EffectKind::PatternOverlay, true, params)]);
    draft.drag_pattern(false, [31.0, 21.0]);
    assert_eq!(phase(&draft, EffectId(1)), [Some(-7.0), Some(2.0)]);
}

#[trial]
fn a_travel_that_is_not_finite_does_not_freeze_the_drag() {
    let mut pressed = draft(true, Some([5.0, 3.0]));
    pressed.drag_pattern(true, [f64::NAN, 0.0]);
    pressed.drag_pattern(false, [30.0, 20.0]);
    assert_eq!(phase(&pressed, EffectId(1)), [Some(35.0), Some(23.0)]);

    let mut mid_press = draft(true, Some([5.0, 3.0]));
    mid_press.drag_pattern(false, [f64::INFINITY, 0.0]);
    assert!(mid_press.pattern_drag.is_none());
    mid_press.drag_pattern(false, [30.0, 20.0]);
    mid_press.drag_pattern(false, [60.0, 40.0]);
    assert_eq!(phase(&mid_press, EffectId(1)), [Some(35.0), Some(23.0)]);
}

#[trial]
fn a_return_through_the_draft_page_changes_does_not_add_the_travel_made_elsewhere() {
    // Opening another kind's page and coming back between two passes.
    let mut opened = draft(true, Some([5.0, 3.0]));
    opened.drag_pattern(true, [0.0, 0.0]);
    opened.drag_pattern(false, [10.0, 0.0]);
    opened.open_on(EffectKind::DropShadow);
    opened.open_on(EffectKind::PatternOverlay);
    opened.drag_pattern(false, [111.0, 0.0]);
    assert_eq!(phase(&opened, EffectId(1)), [Some(15.0), Some(3.0)]);
    opened.drag_pattern(false, [121.0, 0.0]);
    assert_eq!(phase(&opened, EffectId(1)), [Some(25.0), Some(3.0)]);

    // Checking the Drop Shadow, then the Pattern Overlay again.
    let mut toggled = draft(true, Some([5.0, 3.0]));
    toggled.drag_pattern(true, [0.0, 0.0]);
    toggled.drag_pattern(false, [10.0, 0.0]);
    toggled.toggle(EffectId(2));
    toggled.toggle(EffectId(1));
    toggled.drag_pattern(false, [111.0, 0.0]);
    assert_eq!(phase(&toggled, EffectId(1)), [Some(15.0), Some(3.0)]);

    // Adding an instance of another kind, which selects its page, then showing the Pattern Overlay page again.
    let mut added = draft(true, Some([5.0, 3.0]));
    added.drag_pattern(true, [0.0, 0.0]);
    added.drag_pattern(false, [10.0, 0.0]);
    added.add_instance(EffectKind::Stroke, &StyleParams::default());
    added.page = LayerStylePage::Effect(EffectId(1));
    added.drag_pattern(false, [111.0, 0.0]);
    assert_eq!(phase(&added, EffectId(1)), [Some(15.0), Some(3.0)]);
}

#[trial]
fn a_page_change_that_keeps_the_page_keeps_the_drag() {
    let mut draft = draft(true, Some([5.0, 3.0]));
    draft.drag_pattern(true, [0.0, 0.0]);
    draft.drag_pattern(false, [10.0, 0.0]);
    // The Pattern Overlay's own check box and opening its own page leave it selected.
    draft.toggle(EffectId(1));
    draft.open_on(EffectKind::PatternOverlay);
    assert!(draft.pattern_drag.is_some());
    draft.drag_pattern(false, [20.0, 0.0]);
    assert_eq!(phase(&draft, EffectId(1)), [Some(25.0), Some(3.0)]);
}
