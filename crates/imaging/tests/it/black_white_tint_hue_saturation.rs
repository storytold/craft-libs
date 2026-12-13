//! Tint rows are a view of the existing encoded-sRGB tint color; synthetic host values only.
use std::cell::RefCell;
use std::rc::Rc;

use craft_imaging::ui::adjust::{BlackWhite, BlackWhiteEditor};
use craft_theme::Srgba;
use craft_ui::contract::{Bind, Role};
use craft_ui::runtime::requests::ColorRequest;
use craft_ui::testing::access::name;
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Key, Modifiers, vec2};

struct TintHost {
    value: BlackWhite,
    requests: Vec<ColorRequest>,
}
fn editor(value: BlackWhite) -> (Fixture, Rc<RefCell<TintHost>>) {
    let host = Rc::new(RefCell::new(TintHost { value, requests: Vec::new() }));
    let held = host.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut host = held.borrow_mut();
        let out = BlackWhiteEditor::new("Black & White", Bind::bound(&mut host.value)).show(ui);
        if let Some(request) = out.pick_color {
            host.requests.push(request);
        }
    });
    fixture.room(vec2(500.0, 800.0)).settle();
    (fixture, host)
}
fn field(fixture: &Fixture, label: &str) -> Target {
    fixture
        .by_role(Role::SPIN_BUTTON)
        .into_iter()
        .find(|target| name(fixture.tree(), target.node) == Some(label))
        .unwrap_or_else(|| panic!("the {label} number field"))
}
fn shown(fixture: &Fixture, label: &str) -> f64 {
    let target = field(fixture, label);
    fixture
        .tree()
        .value_of(target.node)
        .unwrap()
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == '.' || *c == '-')
        .collect::<String>()
        .parse()
        .unwrap()
}
fn type_into(fixture: &mut Fixture, label: &str, text: &str) {
    fixture.click(&field(fixture, label)).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text(text);
    fixture.key(Key::Tab, Modifiers::NONE).settle();
}
fn click(fixture: &mut Fixture, label: &str) {
    fixture.click(&fixture.by_label(label).unwrap()).settle();
}

#[trial]
fn default_rows_are_disabled_and_toggling_retains_the_existing_tint() {
    let (mut fixture, host) = editor(BlackWhite::default());
    let color = host.borrow().value.tint_color;
    assert_eq!(color.to_rgba().0, [225, 211, 179, 255]);
    assert_eq!((shown(&fixture, "Hue"), shown(&fixture, "Saturation")), (42.0, 20.0));
    for label in ["Hue", "Saturation"] {
        assert!(fixture.tree().is_disabled_key(field(&fixture, label).node));
    }
    click(&mut fixture, "Tint");
    for label in ["Hue", "Saturation"] {
        assert!(!fixture.tree().is_disabled_key(field(&fixture, label).node));
    }
    click(&mut fixture, "Tint");
    click(&mut fixture, "Tint");
    assert_eq!(host.borrow().value.tint_color, color);
    assert_eq!((shown(&fixture, "Hue"), shown(&fixture, "Saturation")), (42.0, 20.0));
}

#[trial]
fn a_picker_answer_updates_both_rows_and_the_next_picker_request() {
    let default = BlackWhite::default();
    let value = BlackWhite::new(default.weights, true, default.tint_color);
    let (mut fixture, host) = editor(value);
    click(&mut fixture, "Tint Color");
    assert_eq!(host.borrow().requests.last().unwrap().key, "blackWhite.tint");
    // The host writes picker answers to the same tint_color field as before.
    let orange = Srgba::rgb(1.0, 128.0 / 255.0, 0.0);
    host.borrow_mut().value.tint_color = orange;
    fixture.settle();
    assert_eq!((shown(&fixture, "Hue"), shown(&fixture, "Saturation")), (30.0, 100.0));
    click(&mut fixture, "Tint Color");
    assert_eq!(host.borrow().requests.last().unwrap().color, Some(orange));
}

#[trial]
fn typed_components_clamp_on_tab_and_preserve_brightness_alpha_and_weights() {
    let value = BlackWhite::new([5.0; 6], true, Srgba::new(0.7, 0.5, 0.2, 0.4));
    let (mut fixture, host) = editor(value);
    for (input, expected) in [("999", 359.0), ("-999", 0.0)] {
        type_into(&mut fixture, "Hue", input);
        assert_eq!(shown(&fixture, "Hue"), expected);
        let color = host.borrow().value.tint_color;
        assert!((f64::from(color.to_hsb().h) - expected).abs() < 0.001);
        assert!((color.to_hsb().b - 0.7).abs() < 0.00001);
        assert_eq!(color.a, 0.4);
    }
    for (input, expected) in [("999", 100.0), ("-999", 0.0)] {
        type_into(&mut fixture, "Saturation", input);
        assert_eq!(shown(&fixture, "Saturation"), expected);
        let value = host.borrow().value;
        assert!((value.tint_color.to_hsb().b - 0.7).abs() < 0.00001);
        assert_eq!(value.tint_color.a, 0.4);
        assert_eq!(value.weights, [5.0; 6]);
        assert!(value.tint);
    }
    let gray = host.borrow().value.tint_color;
    assert_eq!((gray.r, gray.g, gray.b), (0.7, 0.7, 0.7));
}

#[trial]
fn slider_edits_change_the_bound_tint_and_reopening_uses_its_components() {
    let default = BlackWhite::default();
    let value = BlackWhite::new(default.weights, true, default.tint_color);
    let (mut fixture, host) = editor(value);
    let hue = fixture.by_role(Role::SLIDER).into_iter().find(|target| name(fixture.tree(), target.node) == Some("Hue")).unwrap();
    fixture.drag(&hue, vec2(hue.rect.width() * 0.2, 0.0)).settle();
    let after = host.borrow().value;
    assert_ne!(after.tint_color, value.tint_color);
    assert!((after.tint_color.to_hsb().b - value.tint_color.to_hsb().b).abs() < 0.00001);
    let (reopened, _) = editor(after);
    assert_eq!(shown(&reopened, "Hue"), shown(&fixture, "Hue"));
    assert_eq!(shown(&reopened, "Saturation"), shown(&fixture, "Saturation"));
}
