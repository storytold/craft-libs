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

// photocraft#14944, #14917: both glow pages draw Noise right under Opacity, ahead of the Color
// and Technique rows, so a host shows the reference order without reordering the spec.
#[trial]
fn the_glow_pages_put_noise_right_under_opacity() {
    for kind in [EffectKind::OuterGlow, EffectKind::InnerGlow] {
        let rows: Vec<String> = EffectSpec::photoshop(kind).fields.iter().map(|f| f.key.to_string()).collect();
        let at = |key: &str| rows.iter().position(|k| k == key);
        let (opacity, noise) = (at("opacity"), at("noise"));
        assert!(opacity.is_some() && noise == opacity.map(|o| o + 1), "{}: Noise follows Opacity in {rows:?}", kind.key());
        assert!(noise < at("color") && noise < at("technique"), "{}: Noise comes before Color and Technique in {rows:?}", kind.key());
    }
}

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

/// A `kind` shadow at `angle` / `distance` on its selected page, with Use Global Light on.
fn shadow_draft(kind: EffectKind, angle: f64, distance: f64) -> LayerStyleDraft {
    let mut draft = LayerStyleDraft::new(style_with(&[(1, kind)]));
    draft.page = LayerStylePage::Effect(EffectId(1));
    draft.set_param(EffectId(1), "useGlobalLight", StyleValue::Bool(true));
    draft.set_param(EffectId(1), "angle", StyleValue::Number(angle));
    draft.set_param(EffectId(1), "distance", StyleValue::Number(distance));
    draft
}

/// One press, drag and release of `total` document pixels on the selected shadow page; returns the
/// angle and distance the shadow shows after it.
fn shadow_drag(draft: &mut LayerStyleDraft, kind: EffectKind, total: [f64; 2]) -> (Option<f64>, Option<f64>) {
    let defaults = EffectSpec::photoshop(kind).defaults;
    draft.drag_shadow(&defaults, true, [0.0, 0.0]);
    draft.drag_shadow(&defaults, false, total);
    draft.end_drag();
    let params = &draft.style.effect(EffectId(1)).expect("the shadow").params;
    (params.number("angle"), params.number("distance"))
}

// photocraft#14894: measured in the reference application, from 120° / 3 px a drag of (+20, +20)
// gives 133° / 31 px (133.57° loses its fraction), and a following drag of (−20, 0) gives
// 92° / 23 px (92.88°). Inner Shadow drags follow the same rule, and with Use Global Light on the
// shared angle follows the drag.
#[trial]
fn shadow_drag_cuts_the_fraction_off_the_angle() {
    for kind in [EffectKind::DropShadow, EffectKind::InnerShadow] {
        let mut draft = shadow_draft(kind, 120.0, 3.0);
        assert!(draft.drags_shadow(), "{}", kind.key());
        assert_eq!(shadow_drag(&mut draft, kind, [20.0, 20.0]), (Some(133.0), Some(31.0)), "{}: first drag", kind.key());
        assert_eq!(draft.style.global_light, 133.0, "{}: the shared angle follows", kind.key());
        assert_eq!(shadow_drag(&mut draft, kind, [-20.0, 0.0]), (Some(92.0), Some(23.0)), "{}: second drag", kind.key());
        assert_eq!(draft.style.global_light, 92.0, "{}: the shared angle follows", kind.key());
    }
}

// A press without travel keeps a whole start angle, also where the start offset's round trip
// through cos, sin and atan2 lands a hair under it (1° at 3 px gives 0.999…°).
#[trial]
fn shadow_press_keeps_a_whole_angle() {
    let kind = EffectKind::DropShadow;
    let defaults = EffectSpec::photoshop(kind).defaults;
    for angle in -180..=180 {
        for distance in 1..=40 {
            let mut draft = shadow_draft(kind, f64::from(angle), f64::from(distance));
            draft.drag_shadow(&defaults, true, [0.0, 0.0]);
            let params = &draft.style.effect(EffectId(1)).expect("the shadow").params;
            let shown = params.number("angle").map(|a| a.rem_euclid(360.0));
            assert_eq!(shown, Some(f64::from(angle).rem_euclid(360.0)), "{angle}° at {distance} px");
            assert_eq!(params.number("distance"), Some(f64::from(distance)), "{angle}° at {distance} px");
        }
    }
}

// Angles below 0° were not measured and keep today's rounding: −133.82° gives −134° (not −133),
// −131.38° gives −131° (not −132).
#[trial]
fn shadow_drag_rounds_an_angle_below_zero() {
    let kind = EffectKind::DropShadow;
    let mut draft = shadow_draft(kind, 120.0, 3.0);
    assert_eq!(shadow_drag(&mut draft, kind, [20.0, -25.0]), (Some(-134.0), Some(31.0)));
    let mut draft = shadow_draft(kind, 120.0, 3.0);
    assert_eq!(shadow_drag(&mut draft, kind, [20.0, -27.0]), (Some(-131.0), Some(33.0)));
}

/// A Satin at `angle` / `distance` on its selected page, with a Drop Shadow beside it.
fn satin_draft(angle: f64, distance: f64) -> LayerStyleDraft {
    let mut draft = LayerStyleDraft::new(style_with(&[(1, EffectKind::Satin), (2, EffectKind::DropShadow)]));
    draft.page = LayerStylePage::Effect(EffectId(1));
    draft.set_param(EffectId(1), "angle", StyleValue::Number(angle));
    draft.set_param(EffectId(1), "distance", StyleValue::Number(distance));
    draft
}

fn satin_shown(draft: &LayerStyleDraft) -> (Option<f64>, Option<f64>) {
    let params = &draft.style.effect(EffectId(1)).expect("the Satin").params;
    (params.number("angle"), params.number("distance"))
}

// From Angle 90 / Distance 20, each drag gives the angle and distance measured in the reference
// application: both truncated (not rounded), negative angles toward zero.
#[trial]
fn satin_drag_truncates_the_angle_and_distance() {
    let defaults = EffectSpec::photoshop(EffectKind::Satin).defaults;
    for (total, want) in [
        ([30.0, 0.0], (146.0, 36.0)),
        ([0.0, -30.0], (-90.0, 10.0)),
        ([0.0, 30.0], (90.0, 50.0)),
        ([-30.0, 0.0], (33.0, 36.0)),
        ([20.0, -20.0], (180.0, 20.0)),
        ([5.0, 0.0], (104.0, 20.0)),
        ([5.0, -30.0], (-116.0, 11.0)),
        ([-5.0, -30.0], (-63.0, 11.0)),
        ([30.0, 10.0], (135.0, 42.0)),
    ] {
        let mut draft = satin_draft(90.0, 20.0);
        assert!(draft.drags_satin() && draft.drags_on_canvas());
        draft.drag_satin(&defaults, true, [0.0, 0.0]);
        draft.drag_satin(&defaults, false, total);
        assert_eq!(satin_shown(&draft), (Some(want.0), Some(want.1)), "drag {total:?}");
    }
}

// The zero offset gives Distance 1 and keeps the angle shown, also when one drag passes through it;
// a quarter pixel still has a direction; Distance stays within 1..=250; a non-finite drag and a
// press change nothing, fractions included; a drag back to the press restores the start values.
#[trial]
fn satin_drag_keeps_the_angle_at_zero_and_the_values_without_travel() {
    let defaults = EffectSpec::photoshop(EffectKind::Satin).defaults;
    let mut draft = satin_draft(90.0, 20.0);
    draft.drag_satin(&defaults, true, [0.0, 0.0]);
    draft.drag_satin(&defaults, false, [0.0, -20.0]);
    assert_eq!(satin_shown(&draft), (Some(90.0), Some(1.0)));

    let mut draft = satin_draft(90.0, 20.0);
    draft.drag_satin(&defaults, true, [0.0, 0.0]);
    draft.drag_satin(&defaults, false, [30.0, 0.0]);
    draft.drag_satin(&defaults, false, [0.0, -20.0]);
    assert_eq!(satin_shown(&draft), (Some(146.0), Some(1.0)), "the angle shown, not the press's");

    let mut draft = satin_draft(90.0, 20.0);
    draft.drag_satin(&defaults, true, [0.0, 0.0]);
    draft.drag_satin(&defaults, false, [0.25, -20.0]);
    assert_eq!(satin_shown(&draft), (Some(180.0), Some(1.0)));

    let mut draft = satin_draft(90.0, 20.0);
    draft.drag_satin(&defaults, true, [0.0, 0.0]);
    draft.drag_satin(&defaults, false, [0.0, 380.0]);
    assert_eq!(satin_shown(&draft).1, Some(250.0));
    assert!(!draft.drag_satin(&defaults, true, [f64::NAN, 0.0]));

    let mut draft = satin_draft(90.5, 20.75);
    assert!(!draft.drag_satin(&defaults, true, [0.0, 0.0]), "a press writes nothing");
    assert!(draft.shadow_drag.is_some());
    draft.drag_satin(&defaults, false, [30.0, 0.0]);
    assert_eq!(satin_shown(&draft), (Some(145.0), Some(36.0)));
    draft.drag_satin(&defaults, false, [0.0, 0.0]);
    assert_eq!(satin_shown(&draft), (Some(90.5), Some(20.75)));
    draft.end_drag();
    assert!(draft.shadow_drag.is_none());
}

// A press and release on a Satin whose angle and distance are not stored (they come from the spec
// defaults) leaves its parameters empty; a drag that leaves and comes back does store them.
#[trial]
fn satin_press_without_travel_keeps_a_sparse_instance_sparse() {
    let defaults = EffectSpec::photoshop(EffectKind::Satin).defaults;
    let mut draft = LayerStyleDraft::new(style_with(&[(1, EffectKind::Satin)]));
    draft.page = LayerStylePage::Effect(EffectId(1));
    draft.style.effect_mut(EffectId(1)).expect("the Satin").params = StyleParams::default();
    let before = draft.style.clone();
    assert!(!draft.drag_satin(&defaults, true, [0.0, 0.0]));
    assert!(!draft.drag_satin(&defaults, false, [0.0, 0.0]));
    draft.end_drag();
    assert_eq!(draft.style, before, "the parameter map is unchanged");
    assert_eq!(satin_shown(&draft), (None, None));

    draft.drag_satin(&defaults, true, [0.0, 0.0]);
    assert!(draft.drag_satin(&defaults, false, [30.0, 0.0]));
    assert!(draft.drag_satin(&defaults, false, [0.0, 0.0]), "back to the start values");
}

// Only the Satin page takes the Satin drag; it leaves Global Light and the shadow alone, and the
// shadow drag does not take a Satin page. Shadow, Satin and Gradient Overlay pages take canvas drags.
#[trial]
fn satin_drag_is_the_satin_pages_alone() {
    let satin = EffectSpec::photoshop(EffectKind::Satin).defaults;
    let shadow = EffectSpec::photoshop(EffectKind::DropShadow).defaults;
    let mut draft = satin_draft(90.0, 20.0);
    let light = draft.style.global_light;
    let before = draft.style.effect(EffectId(2)).cloned();
    assert!(!draft.drags_shadow());
    assert!(!draft.drag_shadow(&shadow, true, [30.0, 0.0]));
    assert_eq!(satin_shown(&draft), (Some(90.0), Some(20.0)));
    draft.drag_satin(&satin, true, [0.0, 0.0]);
    assert!(draft.drag_satin(&satin, false, [30.0, 0.0]));
    assert_eq!(draft.style.global_light, light);
    assert_eq!(draft.style.effect(EffectId(2)).cloned(), before);

    draft.end_drag();
    draft.page = LayerStylePage::Effect(EffectId(2));
    assert!(!draft.drags_satin() && draft.drags_on_canvas());
    assert!(!draft.drag_satin(&satin, true, [30.0, 0.0]));
    assert_eq!(draft.style.effect(EffectId(2)).cloned(), before);
    draft.page = LayerStylePage::Blending;
    assert!(!draft.drags_on_canvas());
    let mut gradient = LayerStyleDraft::new(style_with(&[(1, EffectKind::GradientOverlay), (2, EffectKind::ColorOverlay)]));
    gradient.page = LayerStylePage::Effect(EffectId(1));
    assert!(gradient.drags_on_canvas());
    gradient.page = LayerStylePage::Effect(EffectId(2));
    assert!(!gradient.drags_on_canvas());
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

fn drop_shadows(draft: &LayerStyleDraft) -> usize {
    draft.style.instances(EffectKind::DropShadow).count()
}

/// A draft with `n` Drop Shadows, numbered `fx1`..
fn drop_shadow_draft(n: u32) -> LayerStyleDraft {
    LayerStyleDraft::new(style_with(&(1..=n).map(|id| (id, EffectKind::DropShadow)).collect::<Vec<_>>()))
}

// photocraft#14891: eleven adds from one Drop Shadow stop at the spec's limit; an add at the limit returns `None` and
// leaves the selection alone, and Layer › Layer Style › Drop Shadow (`open_on`) adds none either.
#[trial]
fn adding_stops_at_the_specs_limit() {
    let spec = EffectSpec::photoshop(EffectKind::DropShadow);
    let max = spec.max_instances.expect("Drop Shadow has a limit");
    let mut draft = drop_shadow_draft(1);
    for _ in 0..=max {
        draft.try_add_instance(&spec);
    }
    assert_eq!(drop_shadows(&draft), max);
    assert!(!draft.can_add(&spec));
    let page = draft.page;
    assert_eq!(draft.try_add_instance(&spec), None);
    assert_eq!(draft.page, page, "a refused add keeps the page");
    draft.open_on(EffectKind::DropShadow);
    assert_eq!(drop_shadows(&draft), max);
}

// Removing one at the limit lets one more in, and only one.
#[trial]
fn removing_one_at_the_limit_lets_one_more_in() {
    let spec = EffectSpec::photoshop(EffectKind::DropShadow);
    let max = spec.max_instances.expect("Drop Shadow has a limit");
    let mut draft = drop_shadow_draft(max as u32);
    draft.remove_instance(EffectId(1));
    assert!(draft.can_add(&spec));
    assert!(draft.try_add_instance(&spec).is_some());
    assert_eq!(draft.try_add_instance(&spec), None);
    assert_eq!(drop_shadows(&draft), max);
}

// A style over the limit (from a file) keeps every instance; only adding stops.
#[trial]
fn a_style_over_the_limit_keeps_every_instance() {
    let spec = EffectSpec::photoshop(EffectKind::DropShadow);
    let max = spec.max_instances.expect("Drop Shadow has a limit");
    let mut draft = drop_shadow_draft(max as u32 + 2);
    assert_eq!(draft.try_add_instance(&spec), None);
    draft.open_on(EffectKind::DropShadow);
    assert_eq!(drop_shadows(&draft), max + 2);
}

// The limit is the spec's: the other kinds that allow several take more than ten, and a spec without a limit adds a
// Drop Shadow past ten.
#[trial]
fn kinds_without_a_limit_keep_adding() {
    let mut draft = drop_shadow_draft(10);
    for kind in [EffectKind::Stroke, EffectKind::InnerShadow, EffectKind::ColorOverlay, EffectKind::GradientOverlay] {
        let spec = EffectSpec::photoshop(kind);
        for _ in 0..12 {
            assert!(draft.try_add_instance(&spec).is_some(), "{kind:?} is not limited");
        }
        assert_eq!(draft.style.instances(kind).count(), 12);
    }
    let unlimited = EffectSpec { max_instances: None, ..EffectSpec::photoshop(EffectKind::DropShadow) };
    assert!(draft.try_add_instance(&unlimited).is_some());
    assert_eq!(drop_shadows(&draft), 11);
}

/// Drop Shadows with a `size` of their own, so a move that rewrote an effect's values shows up. An odd id starts turned
/// off, so a move that also touched a check shows up.
fn shadows(sizes: &[(u32, f64)]) -> LayerStyle {
    let effects = sizes
        .iter()
        .map(|&(n, size)| {
            let mut params = StyleParams::default();
            params.set("size", StyleValue::Number(size));
            EffectInstance { id: EffectId(n), kind: EffectKind::DropShadow, on: n % 2 == 0, params }
        })
        .collect();
    LayerStyle { effects, ..LayerStyle::default() }
}

/// The instance ids of `draft` in the style's order.
fn order(draft: &LayerStyleDraft) -> Vec<u32> {
    draft.style.effects.iter().map(|effect| effect.id.0).collect()
}

/// Each instance's own size and check, by id: what a move must leave exactly as it was, whatever order the instances
/// end up in.
fn values(draft: &LayerStyleDraft) -> Vec<(u32, Option<f64>, bool)> {
    let mut values: Vec<(u32, Option<f64>, bool)> =
        draft.style.effects.iter().map(|effect| (effect.id.0, effect.params.number("size"), effect.on)).collect();
    values.sort_by_key(|value| value.0);
    values
}

#[trial]
fn moving_an_effect_swaps_it_with_the_sibling_of_its_kind() {
    let mut draft = LayerStyleDraft::new(shadows(&[(1, 5.0), (2, 15.0), (3, 25.0)]));
    let (before_values, before_style) = (values(&draft), draft.style.clone());
    assert!(draft.move_instance(EffectId(2), -1));
    assert_eq!(order(&draft), [2, 1, 3], "the second Drop Shadow took the first one's place");
    assert_eq!(values(&draft), before_values, "every instance kept its own size and its own check");
    assert!(draft.move_instance(EffectId(2), 1));
    assert_eq!(order(&draft), [1, 2, 3], "and it came back down");
    assert_eq!(draft.style, before_style, "the style is the one it started from");
}

#[trial]
fn moving_an_effect_stays_among_the_effects_of_its_kind() {
    let mut style = shadows(&[(1, 5.0), (3, 25.0)]);
    style.effects.insert(1, EffectInstance { id: EffectId(2), kind: EffectKind::Satin, on: true, params: StyleParams::default() });
    let mut draft = LayerStyleDraft::new(style);
    let satin_at = draft.style.effects.iter().position(|effect| effect.kind == EffectKind::Satin);
    assert!(draft.move_instance(EffectId(3), -1));
    assert_eq!(order(&draft), [3, 2, 1], "the two Drop Shadows swapped across the Satin");
    assert_eq!(draft.style.effects.iter().position(|effect| effect.kind == EffectKind::Satin), satin_at, "the Satin stayed where it was");
    assert!(!draft.move_instance(EffectId(2), -1), "Satin takes one effect, so it has no sibling to swap with");
}

#[trial]
fn moving_at_the_end_of_a_kind_or_an_unknown_effect_changes_nothing() {
    let mut draft = LayerStyleDraft::new(shadows(&[(1, 5.0), (2, 15.0)]));
    let before = draft.style.clone();
    assert!(!draft.move_instance(EffectId(1), -1), "the first of its kind has nowhere to move up to");
    assert!(!draft.move_instance(EffectId(2), 1), "the last of its kind has nowhere to move down to");
    assert!(!draft.move_instance(EffectId(7), -1), "an instance the style does not have moves nothing");
    assert_eq!(draft.style, before, "and the style is byte for byte what it was");
    let mut lone = LayerStyleDraft::new(shadows(&[(1, 5.0)]));
    let before = lone.style.clone();
    assert!(!lone.move_instance(EffectId(1), -1) && !lone.move_instance(EffectId(1), 1));
    assert_eq!(lone.style, before, "an only effect of its kind moves nowhere");
}
