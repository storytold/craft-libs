//! #17652: size availability belongs to the row, not the preset browser around it.
use craft_draw::ui::brush_presets::{BrushCardParts, BrushPick, BrushRowPaint, BrushesPanel, brush_row};
use craft_draw::ui::brush_settings::BrushSizeField;
use craft_ui::contract::{Bind, Role};
use craft_ui::patterns::presets::{PresetFns, PresetRow, PresetSource, PresetState};
use craft_ui::primitives::FacePaint;
use craft_ui::runtime::env::Env;
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Key, Modifiers, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

struct Host {
    diameter: f64,
    available: Option<bool>,
    state: PresetState<u32>,
    picks: Vec<BrushPick<u32>>,
    size_edits: usize,
}

fn rows(parts: &BrushCardParts, env: &Env) -> Vec<PresetRow<u32>> {
    let paint = BrushRowPaint::new(FacePaint::new(1, |_, _| {}), FacePaint::new(2, |_, _| {}));
    vec![brush_row(1, "Original Soft", 0, 45.0, *parts, env, &paint), brush_row(2, "Original Hard", 0, 12.0, *parts, env, &paint)]
}

fn fixture(available: Option<bool>) -> (Fixture, Rc<RefCell<Host>>) {
    let host = Rc::new(RefCell::new(Host { diameter: 45.0, available, state: PresetState::default(), picks: Vec::new(), size_edits: 0 }));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut host = shown.borrow_mut();
        let Host { diameter, available, state, picks, size_edits } = &mut *host;
        let source = PresetSource::new(BrushCardParts::default(), PresetFns::new(rows));
        let mut panel = BrushesPanel::new("Brushes", &source, Bind::bound(state), Bind::bound(diameter), 500.0);
        if let Some(on) = *available {
            panel = panel.size_available(on);
        }
        let out = panel.show(ui);
        *size_edits += out.diameter.events.len();
        picks.extend(out.picks);
    });
    fixture.room(Vec2::new(480.0, 560.0)).settle();
    (fixture, host)
}

fn named(fixture: &Fixture, role: Role, name: &str) -> Target {
    fixture.by_role(role).into_iter().find(|target| fixture.tree().name_of(target.node) == Some(name)).unwrap_or_else(|| panic!("{name} is present"))
}

fn preset_named(fixture: &Fixture, name: &str) -> Target {
    // Brush cards expose "{name}, {size}"; the painted title alone is not the option's name.
    let prefix = format!("{name}, ");
    let mut pending: Vec<_> = fixture.tree().root_key().into_iter().collect();
    while let Some(key) = pending.pop() {
        if fixture.tree().name_of(key).is_some_and(|label| label.starts_with(&prefix)) {
            return fixture.target(key).expect("preset target");
        }
        pending.extend(fixture.tree().children_of(key));
    }
    panic!("matching preset {name}")
}

fn access_size(fixture: &Fixture, expected: Option<f64>) {
    // Inspect the real AccessKit payload: a blank editor alone must not leave the slider announcing a stale size.
    let nodes: Vec<_> = fixture
        .tree()
        .update()
        .nodes
        .iter()
        .map(|(_, node)| node)
        .filter(|node| node.label() == Some("Size") && matches!(node.role(), egui::accesskit::Role::Slider | egui::accesskit::Role::SpinButton))
        .collect();
    assert_eq!(nodes.len(), 2, "the Size editor and slider both expose an AccessKit node");
    for node in nodes {
        assert_eq!(node.numeric_value(), expected, "{:?} must not expose an unavailable diameter", node.role());
        assert_eq!(node.is_disabled(), expected.is_none());
        if expected.is_none() {
            assert!(node.value().is_none_or(str::is_empty), "{:?} must not speak a stale value", node.role());
        }
    }
}

#[trial]
fn brushes_size_unavailable_is_disabled_and_truly_empty_without_losing_the_diameter() {
    let (mut fixture, host) = fixture(Some(false));
    let field = named(&fixture, Role::SPIN_BUTTON, "Size");
    let slider = named(&fixture, Role::SLIDER, "Size");
    assert!(fixture.tree().is_disabled_key(field.node));
    assert!(fixture.tree().is_disabled_key(slider.node));
    assert!(fixture.tree().value_of(field.node).unwrap_or("").is_empty());
    assert!(fixture.tree().numeric_of(field.node).and_then(|numeric| numeric.value).is_none());
    access_size(&fixture, None);
    assert!(!fixture.texts().iter().any(|text| field.rect.contains(text.rect.center()) && (text.text.contains("45") || text.text == "—")));
    fixture.click(&field).type_text("123").key(Key::Enter, Modifiers::NONE).settle();
    fixture.click_at(slider.rect.center()).settle();
    assert_eq!(host.borrow().diameter, 45.0);
    assert_eq!(host.borrow().size_edits, 0);
}

#[trial]
fn brushes_size_unavailable_keeps_search_and_preset_selection_usable() {
    for available in [true, false] {
        let (mut fixture, host) = fixture(Some(available));
        let search = fixture.by_label("Search").expect("search field");
        assert!(!fixture.tree().is_disabled_key(search.node));
        fixture.click(&search).type_text("Hard").settle();
        assert_eq!(host.borrow().state.filter, "Hard");
        let preset = preset_named(&fixture, "Original Hard");
        assert!(!fixture.tree().is_disabled_key(preset.node));
        fixture.click(&preset).settle();
        assert!(host.borrow().picks.iter().any(|pick| matches!(pick, BrushPick::Select(2))), "size available: {available}");
        assert_eq!(host.borrow().diameter, 45.0);
    }
}

#[trial]
fn brushes_size_default_and_restored_availability_show_the_current_value() {
    let (mut fixture, host) = fixture(None);
    let field = named(&fixture, Role::SPIN_BUTTON, "Size");
    assert!(!fixture.tree().is_disabled_key(field.node));
    assert_eq!(fixture.tree().numeric_of(field.node).and_then(|numeric| numeric.value), Some(45.0));
    access_size(&fixture, Some(45.0));
    host.borrow_mut().available = Some(false);
    fixture.settle();
    access_size(&fixture, None);
    assert_eq!(host.borrow().diameter, 45.0);
    host.borrow_mut().diameter = 73.0;
    fixture.settle();
    let field = named(&fixture, Role::SPIN_BUTTON, "Size");
    assert!(fixture.tree().value_of(field.node).unwrap_or("").is_empty());
    access_size(&fixture, None);
    host.borrow_mut().available = Some(true);
    fixture.settle();
    let field = named(&fixture, Role::SPIN_BUTTON, "Size");
    assert!(!fixture.tree().is_disabled_key(field.node));
    assert_eq!(fixture.tree().numeric_of(field.node).and_then(|numeric| numeric.value), Some(73.0));
    access_size(&fixture, Some(73.0));
    assert_eq!(host.borrow().size_edits, 0);
}

#[trial]
fn brushes_size_available_at_its_only_size_keeps_the_disabled_value() {
    let diameter = Rc::new(RefCell::new(1.0));
    let shown = Rc::clone(&diameter);
    let mut fixture = Fixture::new(move |ui| {
        let _ = BrushSizeField::new("Size", Bind::bound(&mut *shown.borrow_mut()), 1.0).show(ui);
    });
    fixture.settle();
    for role in [Role::SPIN_BUTTON, Role::SLIDER] {
        let control = named(&fixture, role, "Size");
        assert!(fixture.tree().is_disabled_key(control.node));
        assert_eq!(fixture.tree().numeric_of(control.node).and_then(|numeric| numeric.value), Some(1.0));
    }
    let field = named(&fixture, Role::SPIN_BUTTON, "Size");
    assert!(!fixture.tree().value_of(field.node).unwrap_or("").is_empty());
    assert_eq!(*diameter.borrow(), 1.0);
}
