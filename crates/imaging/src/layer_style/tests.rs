//! Tests of the Layer Style model.

use super::*;
use craft_ui::testing::trial;

fn style_with(kinds: &[(u32, EffectKind)]) -> LayerStyle {
    let effects =
        kinds.iter().map(|&(n, kind)| EffectInstance { id: EffectId(n), kind, on: true, params: EffectSpec::photoshop(kind).defaults }).collect();
    LayerStyle { effects, ..LayerStyle::default() }
}

fn set_offset(draft: &mut LayerStyleDraft, n: u32, offset: [f64; 2]) {
    if let Some(e) = draft.style.effect_mut(EffectId(n)) {
        e.params.set("offset", StyleValue::Point(offset));
    }
}

// Per effect, the field keys in order with their kinds and ranges match the table in
// `EffectSpec::photoshop`'s doc (Outer Glow: Technique before Spread, Range after Contour).

// The ten tables' defaults equal PhotoCraft's engine `effect_defaults` (Drop Shadow Multiply,
// black, 75, 120°, global light, 5, 0, 5; Satin Multiply, 50, 19°, 11, 14, anti-aliased, inverted).

// Removing the selected of two Drop Shadows selects the other; removing the only one selects the
// Styles page; removing an unselected one keeps the page.

// `allows_several` is true for exactly Stroke, Drop Shadow, Inner Shadow, Color Overlay and
// Gradient Overlay.

// Setting a globally lit Drop Shadow's angle sets `global_light` and the angle of every globally
// lit instance, a disabled Bevel too; turning Use Global Light on adopts the shared angle.
#[trial]
fn global_light_angle_is_shared_by_effects_that_use_it() {
    let mut draft = LayerStyleDraft::new(style_with(&[(1, EffectKind::DropShadow), (2, EffectKind::BevelEmboss), (3, EffectKind::Satin)]));
    draft.toggle(EffectId(2));
    assert!(draft.style.effect(EffectId(2)).is_some_and(|e| !e.on));

    draft.set_param(EffectId(1), "angle", StyleValue::Number(45.0));
    assert_eq!(draft.style.global_light, 45.0);
    assert_eq!(draft.style.effect(EffectId(2)).and_then(|e| e.params.number("angle")), Some(45.0));
    // Satin has no Use Global Light.
    assert_eq!(draft.style.effect(EffectId(3)).and_then(|e| e.params.number("angle")), Some(19.0));

    // With Use Global Light off the angle is the instance's own.
    draft.set_param(EffectId(1), "useGlobalLight", StyleValue::Bool(false));
    draft.set_param(EffectId(1), "angle", StyleValue::Number(10.0));
    assert_eq!(draft.style.global_light, 45.0);
    assert_eq!(draft.style.effect(EffectId(2)).and_then(|e| e.params.number("angle")), Some(45.0));

    draft.set_param(EffectId(1), "useGlobalLight", StyleValue::Bool(true));
    assert_eq!(draft.style.effect(EffectId(1)).and_then(|e| e.params.number("angle")), Some(45.0));
}

// From 120° and 5 px, a drag of (4.5, −2.2) lands on whole degrees and pixels by the offset rule;
// with Use Global Light the shared angle follows; a drag back under 0.5 px keeps the angle.
#[trial]
fn shadow_drag_uses_whole_degrees_and_pixels_and_moves_the_global_angle() {
    let mut draft = LayerStyleDraft::new(style_with(&[(1, EffectKind::DropShadow)]));
    assert!(draft.drags_shadow());
    let defaults = EffectSpec::photoshop(EffectKind::DropShadow).defaults;
    assert!(draft.drag_shadow(&defaults, true, [0.0, 0.0]) || draft.shadow_drag.is_some());

    assert!(draft.drag_shadow(&defaults, false, [4.5, -2.2]));
    let params = &draft.style.effects[0].params;
    assert_eq!((params.number("angle"), params.number("distance")), (Some(163.0), Some(7.0)));
    assert_eq!(draft.style.global_light, 163.0);

    // Back to the press point: the offset is under 0.5 px, so the start angle returns.
    assert!(draft.drag_shadow(&defaults, false, [-2.5, -4.330_127]));
    let params = &draft.style.effects[0].params;
    assert_eq!((params.number("angle"), params.number("distance")), (Some(120.0), Some(0.0)));
    assert_eq!(draft.style.global_light, 120.0);

    // Other pages are not dragged.
    draft.page = LayerStylePage::Blending;
    assert!(!draft.drag_shadow(&defaults, true, [10.0, 10.0]));
}

// From 120° and 3 px, a drag of (+20, +20) gives 133° / 31 px, and a second drag of (−20, 0) 92° / 23 px, as
// measured in the reference application (photocraft#14894): the angle's fraction is cut off (133.6°, 92.9°), the
// distance rounds. Drop Shadow and Inner Shadow drag alike, and the shared angle follows. An angle below 0° was not
// measured and still rounds.
#[trial]
fn shadow_drag_cuts_the_angle_fraction_off() {
    for kind in [EffectKind::DropShadow, EffectKind::InnerShadow] {
        let mut draft = LayerStyleDraft::new(style_with(&[(1, kind)]));
        let defaults = EffectSpec::photoshop(kind).defaults;
        draft.set_param(EffectId(1), "angle", StyleValue::Number(120.0));
        draft.set_param(EffectId(1), "distance", StyleValue::Number(3.0));
        let shown = |draft: &LayerStyleDraft| {
            let params = &draft.style.effects[0].params;
            (params.number("angle"), params.number("distance"))
        };
        for (total, want) in [([20.0, 20.0], (133.0, 31.0)), ([-20.0, 0.0], (92.0, 23.0))] {
            // Each drag is its own press, from what the one before left.
            draft.shadow_drag = None;
            let _ = draft.drag_shadow(&defaults, true, [0.0, 0.0]);
            assert!(draft.drag_shadow(&defaults, false, total), "{kind:?} {total:?}");
            assert_eq!(shown(&draft), (Some(want.0), Some(want.1)), "{kind:?} {total:?}");
            assert_eq!(f64::from(draft.style.global_light), want.0, "{kind:?} {total:?}");
        }
    }
    assert_eq!(ShadowDrag::begin(120.0, 0.0).moved([21.5, -22.6]).map(|(angle, _)| angle), Some(-134.0));
    // A drag that lands exactly on a whole angle keeps it, though sin/cos noise puts the raw angle just under.
    for (angle, distance, total, want) in
        [(90.0, 4.0, [0.0, -3.0], 90.0), (45.0, 4.0, [1.0, -1.0], 45.0), (180.0, 5.0, [-4.0, 0.0], 180.0), (120.0, 10.0, [-10.0, 0.0], 60.0)]
    {
        assert_eq!(ShadowDrag::begin(angle, distance).moved(total).map(|(a, _)| a), Some(want), "{angle} {distance} {total:?}");
    }
}

// A press without movement keeps the angle it started from, though the offset's round trip through
// sin/cos and atan2 lands a hair under some whole angles.
#[trial]
fn shadow_press_without_movement_keeps_the_angle() {
    for angle in (0..=180).map(f64::from) {
        for distance in (1..=40).map(f64::from) {
            let moved = ShadowDrag::begin(angle, distance).moved([0.0, 0.0]).map(|(a, _)| a);
            assert_eq!(moved, Some(angle), "{angle}° {distance} px");
        }
    }
}

// An instance without angle and distance starts the drag from the spec's defaults, not from 120°
// and 0.

// The blend defaults of a spec become the host's keys; unknown names stay. Bevel & Emboss has two
// Blend fields: only the one defaulting to Multiply is renamed.

// A press writes nothing; a drag moves the offset by travel over the layer size from the shown
// offset; an out-of-range or non-finite stored offset starts from the clamp or the default;
// selecting the other instance mid-press rebases on the travel so far; the result is clamped to
// ±4 and rounded to 0.001; `end_drag` clears the drag.
#[trial]
fn a_gradient_offset_drag_starts_from_the_shown_offset_and_rebases_on_another_instance() {
    let offset = |draft: &LayerStyleDraft, n: u32| draft.style.effect(EffectId(n)).and_then(|e| e.params.get("offset").cloned());
    let size = [200.0, 100.0];
    let mut draft = LayerStyleDraft::new(style_with(&[(1, EffectKind::GradientOverlay), (2, EffectKind::GradientOverlay)]));
    draft.page = LayerStylePage::Effect(EffectId(1));
    assert!(draft.drags_gradient());

    // A press writes nothing; the default offset is shown.
    assert!(!draft.drag_gradient(true, [0.0, 0.0], size));
    assert!(draft.gradient_drag.is_some());
    assert_eq!(offset(&draft, 1), Some(StyleValue::Point([0.0, 0.0])));

    // 50 px over 200 and 10 px over 100.
    assert!(draft.drag_gradient(false, [50.0, 10.0], size));
    assert_eq!(offset(&draft, 1), Some(StyleValue::Point([0.25, 0.1])));

    // Another instance, selected mid-press, starts from its own shown offset at the travel so far.
    set_offset(&mut draft, 2, [1.0, -1.0]);
    draft.page = LayerStylePage::Effect(EffectId(2));
    assert!(!draft.drag_gradient(false, [50.0, 10.0], size));
    assert_eq!(draft.gradient_drag.map(|d| d.instance()), Some(EffectId(2)));
    assert!(draft.drag_gradient(false, [70.0, 10.0], size));
    assert_eq!(offset(&draft, 2), Some(StyleValue::Point([1.1, -1.0])));
    assert_eq!(offset(&draft, 1), Some(StyleValue::Point([0.25, 0.1])));

    // Clamped to ±4 and rounded to 0.001.
    assert!(draft.drag_gradient(false, [100_000.0, -1.0 / 3.0 * 100.0 + 10.0], size));
    assert_eq!(offset(&draft, 2), Some(StyleValue::Point([4.0, -1.333])));

    draft.end_drag();
    assert!(draft.gradient_drag.is_none());

    // A stored offset beyond ±4 starts from the clamp; one that is not finite from the default.
    set_offset(&mut draft, 2, [9.0, 0.0]);
    assert!(!draft.drag_gradient(true, [0.0, 0.0], size));
    assert!(draft.drag_gradient(false, [-20.0, 0.0], size));
    assert_eq!(offset(&draft, 2), Some(StyleValue::Point([3.9, 0.0])));
    draft.end_drag();
    set_offset(&mut draft, 2, [f64::NAN, 0.0]);
    assert!(!draft.drag_gradient(true, [0.0, 0.0], size));
    assert!(matches!(offset(&draft, 2), Some(StyleValue::Point([x, _])) if x.is_nan()));
    assert!(draft.drag_gradient(false, [20.0, 0.0], size));
    assert_eq!(offset(&draft, 2), Some(StyleValue::Point([0.1, 0.0])));

    // Other pages are not dragged.
    draft.page = LayerStylePage::Blending;
    assert!(!draft.drag_gradient(true, [10.0, 10.0], size));
}

// A `StyleValue::Other` key no field shows survives `set_param`, `toggle` and
// `StyleParams::over` unchanged.
