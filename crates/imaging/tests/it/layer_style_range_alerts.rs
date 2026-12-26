//! PhotoCraft #14842: clamped Bevel & Emboss fields alert and regain keyboard focus.

use std::cell::RefCell;
use std::rc::Rc;

use craft_imaging::layer_style::{EffectId, EffectInstance, EffectKind, LayerStyle, LayerStyleDraft, LayerStylePage, StyleParams, StyleValue};
use craft_imaging::ui::layer_style::HostedLayerStyle;
use craft_ui::contract::Role;
use craft_ui::dialog::DialogHost;
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Key, Modifiers, Vec2};

fn rig() -> (Fixture, Rc<RefCell<DialogHost>>) {
    let mut params = StyleParams::default();
    params.set("useGlobalLight", StyleValue::Bool(false));
    let instance = EffectInstance { id: EffectId(1), kind: EffectKind::BevelEmboss, on: true, params };
    let style = LayerStyle { effects: vec![instance], ..LayerStyle::default() };
    let mut draft = LayerStyleDraft::new(style);
    draft.page = LayerStylePage::Effect(EffectId(1));

    let host = Rc::new(RefCell::new(DialogHost::new()));
    host.borrow_mut().open(HostedLayerStyle::new("Layer Style", draft, ["R", "G", "B"].map(String::from).to_vec()));
    let shown = host.clone();
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1300.0)).idle(8);
    (fixture, host)
}

fn commit(fixture: &mut Fixture, label: &str, text: &str, key: Key) -> Target {
    let field = fixture
        .by_role(Role::SPIN_BUTTON)
        .into_iter()
        .find(|node| fixture.tree().name_of(node.node) == Some(label))
        .unwrap_or_else(|| panic!("{label} field"));
    fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text(text).key(key, Modifiers::NONE).idle(4);
    field
}

fn number(host: &RefCell<DialogHost>, key: &str) -> Option<f64> {
    let host = host.borrow();
    host.get::<HostedLayerStyle>()?.draft().style.effect(EffectId(1))?.params.number(key)
}

#[trial]
fn bevel_range_alert_reports_current_bounds_and_returns_to_the_number_field() {
    for (label, key, text, low, high, kept) in [
        ("Depth", "depth", "5000", 1, 1000, 1000.0),
        ("Depth", "depth", "0", 1, 1000, 1.0),
        ("Size", "size", "300", 0, 250, 250.0),
        ("Size", "size", "-3", 0, 250, 0.0),
        ("Soften", "soften", "20", 0, 16, 16.0),
        ("Angle", "angle", "200", -180, 180, 180.0),
        ("Angle", "angle", "-200", -180, 180, -180.0),
        ("Altitude", "altitude", "95", 0, 90, 90.0),
        ("Altitude", "altitude", "-5", 0, 90, 0.0),
        ("Highlight Opacity", "highlightOpacity", "150", 0, 100, 100.0),
        ("Shadow Opacity", "shadowOpacity", "-10", 0, 100, 0.0),
        ("Range", "contourRange", "150", 1, 100, 100.0),
    ] {
        let (mut fixture, host) = rig();
        let field = commit(&mut fixture, label, text, Key::Tab);
        assert_eq!(number(&host, key), Some(kept), "{label} has the clamped value");
        let alerts = fixture.by_role(Role::ALERT_DIALOG);
        let [alert] = alerts.as_slice() else { panic!("{label} has exactly one range alert") };
        assert_eq!(fixture.tree().name_of(alert.node), Some("Layer Style"));
        let message = fixture.tree().description_of(alert.node).unwrap_or_default().replace(',', "").replace('−', "-");
        assert!(message.contains(&format!("An integer between {low} and {high} is required. Closest value inserted.")), "{label}: {message}");

        fixture.key(Key::Enter, Modifiers::NONE).idle(4);
        assert!(fixture.by_role(Role::ALERT_DIALOG).is_empty(), "{label}'s alert closed");
        assert!(host.borrow().get::<HostedLayerStyle>().is_some(), "the style dialog stays open");
        assert_eq!(fixture.tree().focused_key(), field.node, "focus returned to the {label} number field");
    }
}

#[trial]
fn bevel_value_inside_its_range_has_no_alert() {
    let (mut fixture, host) = rig();
    commit(&mut fixture, "Depth", "42", Key::Tab);
    assert_eq!(number(&host, "depth"), Some(42.0));
    assert!(fixture.by_role(Role::ALERT_DIALOG).is_empty());
}

#[trial]
fn bevel_out_of_range_enter_waits_for_the_alert() {
    let (mut fixture, host) = rig();
    let field = commit(&mut fixture, "Angle", "200", Key::Enter);
    assert_eq!(number(&host, "angle"), Some(180.0));
    assert_eq!(fixture.by_role(Role::ALERT_DIALOG).len(), 1);
    assert!(host.borrow_mut().take::<HostedLayerStyle>().is_none());

    fixture.key(Key::Enter, Modifiers::NONE).idle(4);
    assert!(fixture.by_role(Role::ALERT_DIALOG).is_empty());
    assert!(host.borrow().get::<HostedLayerStyle>().is_some());
    assert_eq!(fixture.tree().focused_key(), field.node);
}

#[trial]
fn bevel_in_range_enter_accepts_the_style() {
    let (mut fixture, host) = rig();
    commit(&mut fixture, "Angle", "42", Key::Enter);
    assert!(fixture.by_role(Role::ALERT_DIALOG).is_empty());
    let answer = host.borrow_mut().take::<HostedLayerStyle>().and_then(|result| result.ok()).expect("Enter accepts an in-range Angle");
    assert_eq!(answer.style.effect(EffectId(1)).and_then(|effect| effect.params.number("angle")), Some(42.0));
}
