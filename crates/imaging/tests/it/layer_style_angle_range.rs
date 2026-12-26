//! The Angle field of the Layer Style pages: Drop Shadow, Inner Shadow and Gradient Overlay take a typed angle in
//! −360..=360 and pass it on as typed, a full turn either way stored as 0 (photocraft#14893, #14940, #14913), as
//! Pattern Overlay's does (photocraft#14973); Bevel & Emboss and Satin keep −180..=180.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::{EditEvent, Mixed};
use craft_imaging::layer_style::{EffectId, EffectInstance, EffectKind, EffectSpec, FieldKind, LayerStyle, LayerStyleDraft};
use craft_imaging::ui::layer_style::LayerStyleDialog;
use craft_ui::contract::Role;
use craft_ui::testing::access::name;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Vec2};

/// The room the dialog is shown in: tall enough for the longest effect page.
const ROOM: Vec2 = Vec2::new(900.0, 1400.0);

/// A dialog over one instance of `kind` with Photoshop's table and defaults, whose host applies every edit.
fn rig(kind: EffectKind) -> (Fixture, Rc<RefCell<LayerStyleDraft>>) {
    let spec = EffectSpec::photoshop(kind);
    let effects = vec![EffectInstance { id: EffectId(1), kind, on: true, params: spec.defaults.clone() }];
    let draft = Rc::new(RefCell::new(LayerStyleDraft::new(LayerStyle { effects, ..LayerStyle::default() })));
    let shown = draft.clone();
    let (specs, channels) = (vec![spec], ["R", "G", "B"].map(String::from).to_vec());
    let mut fixture = Fixture::new(move |ui| {
        let mut draft = shown.borrow_mut();
        let out = LayerStyleDialog::new("Layer Style", &draft, &channels).specs(&specs).show(ui);
        out.apply_view(&mut draft);
        for event in out.edit {
            if let Some(style) = event.value() {
                draft.style = style.clone();
            }
        }
    });
    fixture.room(ROOM).settle();
    (fixture, draft)
}

/// Types `text` over the Angle field's value and commits it with Enter; the instance's angle after.
fn type_angle(fixture: &mut Fixture, draft: &Rc<RefCell<LayerStyleDraft>>, text: &str) -> Option<f64> {
    let field = fixture
        .by_role(Role::SPIN_BUTTON)
        .into_iter()
        .find(|target| name(fixture.tree(), target.node) == Some("Angle"))
        .unwrap_or_else(|| panic!("an Angle field"));
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text(text);
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    draft.borrow().style.effect(EffectId(1)).and_then(|effect| effect.params.number("angle"))
}

/// The pages whose Angle field takes up to a turn either way as an `AngleRange`, and those that keep the dial's one
/// turn.
const TURN_EITHER_WAY: [EffectKind; 2] = [EffectKind::DropShadow, EffectKind::InnerShadow];
const ONE_TURN: [EffectKind; 2] = [EffectKind::BevelEmboss, EffectKind::Satin];

#[trial]
fn the_photoshop_tables_give_each_angle_field_its_typed_range() {
    let range = |kind| EffectSpec::photoshop(kind).field("angle").map(|field| field.kind.clone());
    for kind in TURN_EITHER_WAY {
        assert_eq!(range(kind), Some(FieldKind::angle_range(-360.0, 360.0)), "{kind:?}");
    }
    for kind in ONE_TURN {
        assert_eq!(range(kind), Some(FieldKind::Angle), "{kind:?}");
    }
    assert!(matches!(range(EffectKind::GradientOverlay), Some(FieldKind::GradientAngle { .. })), "Gradient Overlay keeps its Reset Alignment row");
}

/// Drop Shadow, with Use Global Light on: 200 and −200 are written as typed, to the instance and to the shared light
/// angle, for the host to wrap; a full turn either way is stored as 0, and 400 and −400 stop at the range's ends, a
/// full turn, so 0 as well.
#[trial]
fn a_drop_shadow_angle_past_half_a_turn_is_written_as_typed() {
    let (mut fixture, draft) = rig(EffectKind::DropShadow);
    assert_eq!(type_angle(&mut fixture, &draft, "200"), Some(200.0));
    assert_eq!(draft.borrow().style.global_light, 200.0, "with Use Global Light on the shared angle takes it too");
    assert_eq!(type_angle(&mut fixture, &draft, "-200"), Some(-200.0));
    assert_eq!(draft.borrow().style.global_light, -200.0, "with Use Global Light on the shared angle takes it too");
    for typed in ["360", "-360", "400", "-400"] {
        assert_eq!(type_angle(&mut fixture, &draft, "45"), Some(45.0));
        assert_eq!(type_angle(&mut fixture, &draft, typed), Some(0.0), "typed {typed}");
    }
}

#[trial]
fn an_inner_shadow_angle_past_half_a_turn_is_written_as_typed() {
    let (mut fixture, draft) = rig(EffectKind::InnerShadow);
    assert_eq!(type_angle(&mut fixture, &draft, "200"), Some(200.0));
    assert_eq!(type_angle(&mut fixture, &draft, "-270"), Some(-270.0));
    assert_eq!(type_angle(&mut fixture, &draft, "400"), Some(0.0));
}

/// Gradient Overlay keeps the typed sign: −270 and −90 stay as typed, and a full turn is stored as 0.
#[trial]
fn a_gradient_overlay_angle_keeps_its_typed_sign() {
    let (mut fixture, draft) = rig(EffectKind::GradientOverlay);
    for (typed, written) in [("270", 270.0), ("-270", -270.0), ("-90", -90.0), ("360", 0.0), ("45", 45.0), ("400", 0.0)] {
        assert_eq!(type_angle(&mut fixture, &draft, typed), Some(written), "typed {typed}");
    }
}

/// Bevel & Emboss and Satin keep −180..=180 until their own items measure a range.
#[trial]
fn the_other_angle_fields_keep_one_turn() {
    for kind in ONE_TURN {
        let (mut fixture, draft) = rig(kind);
        assert_eq!(type_angle(&mut fixture, &draft, "200"), Some(180.0), "{kind:?}");
        assert_eq!(type_angle(&mut fixture, &draft, "-200"), Some(-180.0), "{kind:?}");
    }
}

/// A dialog on Bevel & Emboss over a Drop Shadow and a Bevel & Emboss whose angles, and the shared light angle, are
/// 200 (typed on Drop Shadow, past Bevel & Emboss's −180..=180); its host applies every edit and keeps them.
#[allow(clippy::type_complexity)]
fn shared_angle_past_the_range() -> (Fixture, Rc<RefCell<LayerStyleDraft>>, Rc<RefCell<Vec<EditEvent<LayerStyle>>>>) {
    use craft_imaging::layer_style::LayerStylePage;
    let kinds = [EffectKind::DropShadow, EffectKind::BevelEmboss];
    let specs: Vec<EffectSpec> = kinds.iter().map(|kind| EffectSpec::photoshop(*kind)).collect();
    let effects = (1..)
        .map(EffectId)
        .zip(&specs)
        .map(|(id, spec)| {
            let mut params = spec.defaults.clone();
            params.set("angle", craft_imaging::layer_style::StyleValue::Number(200.0));
            EffectInstance { id, kind: spec.kind, on: true, params }
        })
        .collect();
    let mut draft = LayerStyleDraft::new(LayerStyle { effects, global_light: 200.0, ..LayerStyle::default() });
    draft.page = LayerStylePage::Effect(EffectId(2));
    let draft = Rc::new(RefCell::new(draft));
    let edits = Rc::new(RefCell::new(Vec::new()));
    let (shown, kept) = (draft.clone(), edits.clone());
    let channels = ["R", "G", "B"].map(String::from).to_vec();
    let mut fixture = Fixture::new(move |ui| {
        let mut draft = shown.borrow_mut();
        let out = LayerStyleDialog::new("Layer Style", &draft, &channels).specs(&specs).show(ui);
        out.apply_view(&mut draft);
        for event in out.edit {
            if let Some(style) = event.value() {
                draft.style = style.clone();
            }
            kept.borrow_mut().push(event);
        }
    });
    fixture.room(ROOM).settle();
    (fixture, draft, edits)
}

/// The shared light angle, Drop Shadow's angle and Bevel & Emboss's angle.
fn angles(style: &LayerStyle) -> (f32, Option<f64>, Option<f64>) {
    let angle = |id| style.effect(EffectId(id)).and_then(|effect| effect.params.number("angle"));
    (style.global_light, angle(1), angle(2))
}

/// Clicks the Angle field and presses ArrowUp; what the field showed before.
fn step_angle_up(fixture: &mut Fixture) -> Option<f64> {
    let field = fixture
        .by_role(Role::SPIN_BUTTON)
        .into_iter()
        .find(|target| name(fixture.tree(), target.node) == Some("Angle"))
        .unwrap_or_else(|| panic!("an Angle field"));
    let shows = fixture.tree().numeric_of(field.node).and_then(|numeric| numeric.value);
    fixture.click(&field).settle();
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    shows
}

/// A shared light angle past Bevel & Emboss's −180..=180 (200, typed on Drop Shadow) shows there as the same angle
/// inside the range (−160) and is not written back; one step up moves the shared angle one degree, to −159, rather
/// than settling it at the range's end (180).
#[trial]
fn bevel_and_emboss_shows_a_shared_angle_past_its_range_as_the_same_angle_and_steps_one_degree() {
    let (mut fixture, draft, _) = shared_angle_past_the_range();
    assert_eq!(angles(&draft.borrow().style), (200.0, Some(200.0), Some(200.0)), "showing the page writes nothing");
    let shows = step_angle_up(&mut fixture);
    assert_eq!(angles(&draft.borrow().style), (-159.0, Some(-159.0), Some(-159.0)), "one step moves the shared angle one degree");
    assert_eq!(shows, Some(-160.0), "200 shows as the same angle inside −180..=180");
}

/// The step's edit keeps the stored angles as its value before (200, not the −160 the field shows), so undo and a
/// cancel put back what the style held.
#[trial]
fn a_step_on_a_shown_wrapped_angle_keeps_the_stored_angle_as_its_before() {
    let (mut fixture, _, edits) = shared_angle_past_the_range();
    step_angle_up(&mut fixture);
    let befores: Vec<_> = edits
        .borrow()
        .iter()
        .filter_map(|event| match event {
            EditEvent::Set { before: Mixed::Same(before), .. } | EditEvent::Begin { before: Mixed::Same(before), .. } => Some(angles(before)),
            _ => None,
        })
        .collect();
    assert!(!befores.is_empty(), "the step reports its value before");
    for before in befores {
        assert_eq!(before, (200.0, Some(200.0), Some(200.0)), "the value before is the stored style");
    }
}

/// Presses on Bevel & Emboss's angle dial and drags its needle over several passes (the host applies each preview),
/// holding the button; the release (or `halt`'s Escape) ends it.
fn drag_the_dial(fixture: &mut Fixture, halt: impl FnOnce(&mut Fixture)) {
    let dial = fixture
        .by_role(Role::SLIDER)
        .into_iter()
        .find(|target| name(fixture.tree(), target.node) == Some("Angle"))
        .unwrap_or_else(|| panic!("an Angle dial"));
    let (center, reach) = (dial.center(), dial.rect.width().min(dial.rect.height()) / 3.0);
    // From 3 o'clock (0) up towards 12 o'clock: a needle that moves over several passes.
    let from = center + Vec2::new(reach, 0.0);
    fixture.drag_at_pausing(from, Vec2::new(0.0, -reach), halt);
}

/// The value before of every edit event that carries one, as the angles of its style.
fn befores(edits: &[EditEvent<LayerStyle>]) -> Vec<(f32, Option<f64>, Option<f64>)> {
    edits
        .iter()
        .filter_map(|event| match event {
            EditEvent::Begin { before: Mixed::Same(before), .. }
            | EditEvent::Set { before: Mixed::Same(before), .. }
            | EditEvent::Commit { before: Mixed::Same(before), .. }
            | EditEvent::Cancel { before: Some(Mixed::Same(before)), .. } => Some(angles(before)),
            _ => None,
        })
        .collect()
}

/// A drag of the dial over several passes, whose previews the host applies, keeps the stored angles (200) as its
/// commit's value before, so undo puts back 200, not the −160 the dial showed when the drag began.
#[trial]
fn a_multi_pass_drag_on_a_shown_wrapped_angle_commits_with_the_stored_angle_as_its_before() {
    let (mut fixture, draft, edits) = shared_angle_past_the_range();
    drag_the_dial(&mut fixture, |_| {});
    let edits = edits.borrow();
    assert!(edits.iter().any(|event| matches!(event, EditEvent::Commit { .. })), "the drag runs over several passes and commits: {edits:?}");
    assert_ne!(angles(&draft.borrow().style).0, 200.0, "the drag moved the angle");
    let befores = befores(&edits);
    assert!(!befores.is_empty(), "the drag reports its value before");
    for before in befores {
        assert_eq!(before, (200.0, Some(200.0), Some(200.0)), "the value before is the stored style");
    }
}

/// Escape during such a drag cancels it back to the stored angles (200), not the −160 the dial showed.
#[trial]
fn escape_during_a_multi_pass_drag_on_a_shown_wrapped_angle_puts_back_the_stored_angle() {
    let (mut fixture, _, edits) = shared_angle_past_the_range();
    drag_the_dial(&mut fixture, |fixture| {
        fixture.key(Key::Escape, Modifiers::NONE);
    });
    let edits = edits.borrow();
    assert!(edits.iter().any(|event| matches!(event, EditEvent::Cancel { .. })), "Escape cancels the drag: {edits:?}");
    for before in befores(&edits) {
        assert_eq!(before, (200.0, Some(200.0), Some(200.0)), "the value before is the stored style");
    }
    let cancelled = edits.iter().rev().find(|event| matches!(event, EditEvent::Cancel { .. })).and_then(EditEvent::landed).map(angles);
    assert_eq!(cancelled, Some((200.0, Some(200.0), Some(200.0))), "the cancel puts back the stored style");
}

/// A dial drag on an Angle field with a custom range of one turn from 0 (0..=360), from 270 (straight down) towards
/// 4 o'clock: each preview the host applies comes back as the direction the dial proposed, and the drag runs to its
/// commit instead of cancelling itself after its first preview. The dial keeps its own one turn, so the committed
/// angle may be the same direction within −180..=180.
#[trial]
fn a_dial_drag_on_a_custom_zero_to_a_turn_range_commits_inside_that_range() {
    let mut spec = EffectSpec::photoshop(EffectKind::Satin);
    for field in spec.fields.iter_mut().filter(|field| field.key == "angle") {
        field.kind = FieldKind::angle_range(0.0, 360.0);
    }
    let mut params = spec.defaults.clone();
    params.set("angle", craft_imaging::layer_style::StyleValue::Number(270.0));
    let effects = vec![EffectInstance { id: EffectId(1), kind: EffectKind::Satin, on: true, params }];
    let draft = Rc::new(RefCell::new(LayerStyleDraft::new(LayerStyle { effects, ..LayerStyle::default() })));
    let edits = Rc::new(RefCell::new(Vec::new()));
    let (shown, kept) = (draft.clone(), edits.clone());
    let (specs, channels) = (vec![spec], ["R", "G", "B"].map(String::from).to_vec());
    let mut fixture = Fixture::new(move |ui| {
        let mut draft = shown.borrow_mut();
        let out = LayerStyleDialog::new("Layer Style", &draft, &channels).specs(&specs).show(ui);
        out.apply_view(&mut draft);
        for event in out.edit {
            if let Some(style) = event.value() {
                draft.style = style.clone();
            }
            kept.borrow_mut().push(event);
        }
    });
    fixture.room(ROOM).settle();
    let dial = fixture
        .by_role(Role::SLIDER)
        .into_iter()
        .find(|target| name(fixture.tree(), target.node) == Some("Angle"))
        .unwrap_or_else(|| panic!("an Angle dial"));
    let (center, reach) = (dial.center(), dial.rect.width().min(dial.rect.height()) / 3.0);
    // From 6 o'clock (270) round towards 4 o'clock: angles the default −180..=180 dial would propose as negatives.
    fixture.drag_at_pausing(center + Vec2::new(0.0, reach), Vec2::new(reach, -reach / 2.0), |_| {});
    let edits = edits.borrow();
    assert!(!edits.iter().any(|event| matches!(event, EditEvent::Cancel { .. })), "the drag does not cancel itself: {edits:?}");
    assert!(edits.iter().any(|event| matches!(event, EditEvent::Commit { .. })), "the drag commits: {edits:?}");
    let angle = draft.borrow().style.effect(EffectId(1)).and_then(|effect| effect.params.number("angle"));
    assert!(
        angle.is_some_and(|angle| (300.0..=360.0).contains(&angle.rem_euclid(360.0))),
        "the committed angle is a direction in 300..=360: {angle:?}"
    );
}
