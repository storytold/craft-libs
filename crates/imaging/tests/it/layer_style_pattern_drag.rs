//! A drag on the image with the Pattern Overlay page shown moves the pattern (storytold/photocraft#14966): the phase
//! takes the drag's travel in document pixels, linked with the layer or not, and the other pages keep their own drags.

use craft_imaging::layer_style::{EffectId, EffectInstance, EffectKind, LayerStyle, LayerStyleDraft, LayerStylePage, StyleParams, StyleValue};
use craft_ui::testing::trial;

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
