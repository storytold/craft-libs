//! The Gradient Overlay page's Method list (storytold/photocraft#14903): the methods in the reference order, and the
//! Custom entry only for a value that names none of them, such as an imported overlay without a method.

use craft_imaging::layer_style::{EffectId, EffectInstance, EffectKind, EffectSpec, LayerStyle, LayerStyleDraft, StyleParams, StyleValue};
use craft_imaging::ui::layer_style::LayerStyleDialog;
use craft_ui::contract::Role;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Vec2};

/// A Gradient Overlay page over the spec's defaults, with `method` set when given.
fn rig(method: Option<&str>) -> Fixture {
    let spec = EffectSpec::photoshop(EffectKind::GradientOverlay);
    let mut params = spec.defaults.clone();
    if let Some(method) = method {
        params.set("method", StyleValue::Text(method.to_owned()));
    }
    rig_with(spec, params)
}

/// A Gradient Overlay page over `spec` whose instance holds `params`.
fn rig_with(spec: EffectSpec, params: StyleParams) -> Fixture {
    let effects = vec![EffectInstance { id: EffectId(1), kind: EffectKind::GradientOverlay, on: true, params }];
    let draft = LayerStyleDraft::new(LayerStyle { effects, ..LayerStyle::default() });
    let specs = vec![spec];
    let channels: Vec<String> = ["R", "G", "B"].map(String::from).to_vec();
    let mut fixture = Fixture::new(move |ui| {
        let _ = LayerStyleDialog::new("Layer Style", &draft, &channels).specs(&specs).show(ui);
    });
    fixture.room(Vec2::new(900.0, 1400.0)).settle();
    fixture
}

/// The value the Method field shows and its list's entries top to bottom, read by opening the list.
fn method_list(fixture: &mut Fixture) -> (String, Vec<String>) {
    let field = fixture.by_role(Role::COMBO_BOX).into_iter().find(|t| fixture.tree().name_of(t.node) == Some("Method")).expect("the Method field");
    let shown = fixture.tree().value_of(field.node).unwrap_or_default().to_owned();
    fixture.access(AccessActionKind::Focus, &field).idle(2);
    fixture.key(Key::Space, Modifiers::NONE).idle(3);
    let mut options = fixture.by_role(Role::LIST_BOX_OPTION);
    options.sort_by(|a, b| a.center().y.total_cmp(&b.center().y));
    let names = options.iter().map(|option| fixture.tree().name_of(option.node).unwrap_or_default().to_owned()).collect();
    (shown, names)
}

#[trial]
fn a_new_overlay_lists_the_methods_in_the_reference_order_without_custom() {
    let mut fixture = rig(None);
    let (shown, names) = method_list(&mut fixture);
    assert_eq!(names, ["Perceptual", "Linear", "Classic", "Smooth"]);
    assert!(names.contains(&shown), "a new overlay shows one of the methods, not {shown:?}");
}

#[trial]
fn a_known_method_lists_no_custom_entry() {
    let mut fixture = rig(Some("classic"));
    let (shown, names) = method_list(&mut fixture);
    assert_eq!(names, ["Perceptual", "Linear", "Classic", "Smooth"]);
    assert_eq!(shown, "Classic");
}

/// An overlay whose value names no method (imported without one) keeps Custom, first, so the gradient stays as it is
/// until a method is picked.
#[trial]
fn an_unknown_method_shows_custom_first() {
    for method in ["custom", "", "unknown"] {
        let mut fixture = rig(Some(method));
        let (shown, names) = method_list(&mut fixture);
        assert_eq!(names, ["Custom", "Perceptual", "Linear", "Classic", "Smooth"], "method {method:?}");
        assert_eq!(shown, "Custom", "method {method:?}");
    }
}

/// An overlay that holds no method at all (imported without one) shows Custom too, not the spec's default method the
/// page shows under it.
#[trial]
fn an_overlay_without_a_method_shows_custom() {
    let spec = EffectSpec::photoshop(EffectKind::GradientOverlay);
    let mut params = spec.defaults.clone();
    params.0.remove("method");
    let mut fixture = rig_with(spec, params);
    let (shown, names) = method_list(&mut fixture);
    assert_eq!(names, ["Custom", "Perceptual", "Linear", "Classic", "Smooth"]);
    assert_eq!(shown, "Custom");
}

/// Make Default on an overlay that holds no method saves the Custom the page shows, not the spec's default method
/// under it, so a new overlay started from the saved default does not take Smooth unseen.
#[trial]
fn make_default_on_an_overlay_without_a_method_saves_custom() {
    use std::cell::RefCell;
    use std::rc::Rc;

    let spec = EffectSpec::photoshop(EffectKind::GradientOverlay);
    let mut params = spec.defaults.clone();
    params.0.remove("method");
    let effects = vec![EffectInstance { id: EffectId(1), kind: EffectKind::GradientOverlay, on: true, params }];
    let draft = LayerStyleDraft::new(LayerStyle { effects, ..LayerStyle::default() });
    let specs = vec![spec];
    let channels: Vec<String> = ["R", "G", "B"].map(String::from).to_vec();
    let made: Rc<RefCell<Vec<StyleParams>>> = Rc::default();
    let sink = made.clone();
    let mut fixture = Fixture::new(move |ui| {
        let out = LayerStyleDialog::new("Layer Style", &draft, &channels).specs(&specs).show(ui);
        sink.borrow_mut().extend(out.make_default.map(|(_, params)| params));
    });
    fixture.room(Vec2::new(900.0, 1400.0)).settle();
    let make = fixture.by_label("Make Default").expect("Make Default");
    fixture.click(&make);
    fixture.idle(2);
    let made = made.borrow();
    let saved = made.first().expect("Make Default reports the page's values");
    assert_eq!(saved.get("method"), Some(&StyleValue::Text("custom".to_owned())), "the saved method is the Custom the page shows");
}
