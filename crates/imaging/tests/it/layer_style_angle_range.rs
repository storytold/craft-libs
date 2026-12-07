//! The Angle field of the Layer Style pages: Drop Shadow, Inner Shadow and Gradient Overlay take a typed angle in
//! −360..=360 and pass it on as typed (photocraft#14893, #14940, #14913); the other pages keep −180..=180.

use std::cell::RefCell;
use std::rc::Rc;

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

/// The pages whose Angle field takes up to a turn either way, and those that keep the dial's one turn.
const TURN_EITHER_WAY: [EffectKind; 3] = [EffectKind::DropShadow, EffectKind::InnerShadow, EffectKind::GradientOverlay];
const ONE_TURN: [EffectKind; 3] = [EffectKind::PatternOverlay, EffectKind::BevelEmboss, EffectKind::Satin];

#[trial]
fn the_photoshop_tables_give_each_angle_field_its_typed_range() {
    let range = |kind| EffectSpec::photoshop(kind).field("angle").map(|field| field.kind.clone());
    for kind in TURN_EITHER_WAY {
        let reset_alignment = (kind == EffectKind::GradientOverlay).then_some("offset".into());
        assert_eq!(range(kind), Some(FieldKind::Angle { min: -360.0, max: 360.0, reset_alignment }), "{kind:?}");
    }
    for kind in ONE_TURN {
        assert_eq!(range(kind), Some(FieldKind::Angle { min: -180.0, max: 180.0, reset_alignment: None }), "{kind:?}");
    }
}

/// Drop Shadow, with Use Global Light on: 200 and −200 are written as typed, to the instance and to the shared light
/// angle, for the host to wrap; 400 and −400 stop at the range's ends.
#[trial]
fn a_drop_shadow_angle_past_half_a_turn_is_written_as_typed() {
    let (mut fixture, draft) = rig(EffectKind::DropShadow);
    assert_eq!(type_angle(&mut fixture, &draft, "200"), Some(200.0));
    assert_eq!(draft.borrow().style.global_light, 200.0, "with Use Global Light on the shared angle takes it too");
    assert_eq!(type_angle(&mut fixture, &draft, "-200"), Some(-200.0));
    assert_eq!(type_angle(&mut fixture, &draft, "400"), Some(360.0));
    assert_eq!(type_angle(&mut fixture, &draft, "-400"), Some(-360.0));
}

#[trial]
fn an_inner_shadow_angle_past_half_a_turn_is_written_as_typed() {
    let (mut fixture, draft) = rig(EffectKind::InnerShadow);
    assert_eq!(type_angle(&mut fixture, &draft, "200"), Some(200.0));
    assert_eq!(type_angle(&mut fixture, &draft, "400"), Some(360.0));
}

/// Gradient Overlay keeps the typed sign: −270 and −90 stay as typed, and 360 reaches the host, which stores it as 0.
#[trial]
fn a_gradient_overlay_angle_keeps_its_typed_sign() {
    let (mut fixture, draft) = rig(EffectKind::GradientOverlay);
    for (typed, written) in [("270", 270.0), ("-270", -270.0), ("-90", -90.0), ("360", 360.0), ("400", 360.0)] {
        assert_eq!(type_angle(&mut fixture, &draft, typed), Some(written), "typed {typed}");
    }
}

/// The other pages keep −180..=180 until their own items measure a range.
#[trial]
fn the_other_angle_fields_keep_one_turn() {
    for kind in ONE_TURN {
        let (mut fixture, draft) = rig(kind);
        assert_eq!(type_angle(&mut fixture, &draft, "200"), Some(180.0), "{kind:?}");
        assert_eq!(type_angle(&mut fixture, &draft, "-200"), Some(-180.0), "{kind:?}");
    }
}

/// A shared light angle past Bevel & Emboss's −180..=180 (200, typed on Drop Shadow) shows there as the same angle
/// inside the range (−160) and is not written back; one step up moves the shared angle one degree, to −159, rather
/// than settling it at the range's end (180).
#[trial]
fn bevel_and_emboss_shows_a_shared_angle_past_its_range_as_the_same_angle_and_steps_one_degree() {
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
    let shown = draft.clone();
    let channels = ["R", "G", "B"].map(String::from).to_vec();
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
    let angles = |draft: &LayerStyleDraft| {
        let angle = |id| draft.style.effect(EffectId(id)).and_then(|effect| effect.params.number("angle"));
        (draft.style.global_light, angle(1), angle(2))
    };
    assert_eq!(angles(&draft.borrow()), (200.0, Some(200.0), Some(200.0)), "showing the page writes nothing");
    let field = fixture
        .by_role(Role::SPIN_BUTTON)
        .into_iter()
        .find(|target| name(fixture.tree(), target.node) == Some("Angle"))
        .unwrap_or_else(|| panic!("an Angle field"));
    let shows = fixture.tree().numeric_of(field.node).and_then(|numeric| numeric.value);
    fixture.click(&field).settle();
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    assert_eq!(angles(&draft.borrow()), (-159.0, Some(-159.0), Some(-159.0)), "one step moves the shared angle one degree");
    assert_eq!(shows, Some(-160.0), "200 shows as the same angle inside −180..=180");
}
