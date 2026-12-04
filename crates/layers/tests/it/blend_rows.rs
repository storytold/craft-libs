//! `BlendRows`: a percent field keeps its side label while the field's tooltip shows.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::EditEvent;
use craft_layers::ui::mock::FakeLayers;
use craft_layers::ui::rows::{BlendRows, LayerPropertyEdit};
use craft_layers::ui::tree::{LayerProperties, LayerTree as _};
use craft_ui::contract::Role;
use craft_ui::contract::tooltip::DELAY;
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Rect, vec2};

/// The rect of the run whose text starts with `start`, if the last frame painted one.
fn run(fixture: &Fixture, start: &str) -> Option<Rect> {
    fixture.texts().iter().find(|run| run.text.starts_with(start)).map(|run| run.rect)
}

#[trial]
fn a_field_keeps_its_side_label_while_its_tooltip_shows() {
    let modes = FakeLayers::sample().blend_modes(false, "normal");
    let mut properties = LayerProperties::new("normal");
    properties.opacity = 80.0;
    properties.editable = true;
    let mut fixture = Fixture::new(move |ui| {
        ui.set_width(320.0);
        let _ = BlendRows::new(Some(&properties), &modes).show(ui);
    });
    fixture.settle();
    let label = run(&fixture, "Opacity").expect("the Opacity label shows");
    let value = run(&fixture, "80").expect("the Opacity value shows");
    fixture.frame(vec![moved(value.center())]);
    fixture.advance(DELAY);
    fixture.settle();
    let texts: Vec<_> = fixture.texts().iter().map(|run| (run.text.clone(), run.rect)).collect();
    let shown: Vec<Rect> = fixture.texts().iter().filter(|run| run.text.starts_with("Opacity")).map(|run| run.rect).collect();
    assert!(shown.len() >= 2, "the tooltip shows beside the label: {texts:?}");
    assert!(shown.contains(&label), "the label stays where it was while the tooltip shows: {label:?} in {texts:?}");
}

#[trial]
fn opacity_and_fill_commit_text_once_and_keep_scrub_preview() {
    let modes = FakeLayers::sample().blend_modes(false, "normal");
    let mut properties = LayerProperties::new("normal");
    properties.opacity = 80.0;
    properties.fill = 65.0;
    properties.editable = true;
    let seen = Rc::new(RefCell::new(Vec::new()));
    let events = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        ui.set_width(320.0);
        events.borrow_mut().extend(BlendRows::new(Some(&properties), &modes).show(ui).events);
    });
    fixture.settle();

    for (value, finish) in [("80", Key::Escape), ("80", Key::Enter), ("65", Key::Tab)] {
        let at = run(&fixture, value).expect("the numeric value is visible").center();
        fixture.click_at(at).key(Key::A, Modifiers::COMMAND).type_text("30");
        assert!(seen.borrow().is_empty(), "typing {value} does not edit the layer");
        fixture.key(finish, Modifiers::NONE).settle();
        let edits = std::mem::take(&mut *seen.borrow_mut());
        match finish {
            Key::Escape => assert!(edits.is_empty()),
            Key::Enter => assert!(matches!(edits.as_slice(), [LayerPropertyEdit::Opacity(EditEvent::Set { after, .. })] if *after == 30.0)),
            Key::Tab => assert!(matches!(edits.as_slice(), [LayerPropertyEdit::Fill(EditEvent::Set { after, .. })] if *after == 30.0)),
            _ => unreachable!(),
        }
    }

    for (value, key) in [("80", Key::ArrowUp), ("65", Key::ArrowDown)] {
        let at = run(&fixture, value).expect("the numeric value is visible").center();
        fixture.click_at(at).key(Key::A, Modifiers::COMMAND).type_text("40");
        assert!(seen.borrow().is_empty(), "typing in {value} still leaves the layer unchanged");
        fixture.key(key, Modifiers::NONE).settle();
        let edits = std::mem::take(&mut *seen.borrow_mut());
        match key {
            Key::ArrowUp => assert!(matches!(edits.last(), Some(LayerPropertyEdit::Opacity(EditEvent::Set { after, .. })) if *after == 41.0)),
            Key::ArrowDown => assert!(matches!(edits.last(), Some(LayerPropertyEdit::Fill(EditEvent::Set { after, .. })) if *after == 39.0)),
            _ => unreachable!(),
        }
    }

    assert!(fixture.by_role(Role::SLIDER).is_empty());
    fixture.key(Key::ArrowDown, Modifiers::ALT).settle();
    assert!(!fixture.by_role(Role::SLIDER).is_empty(), "Alt+Down still opens the popup slider");
    assert!(seen.borrow().is_empty(), "opening the slider does not step the value");
    fixture.key(Key::Escape, Modifiers::NONE).settle();

    let label = run(&fixture, "Opacity").expect("the Opacity scrub label is visible").center();
    fixture.drag_at_pausing(label, vec2(-24.0, 0.0), |_| {
        assert!(seen.borrow().iter().any(|event| matches!(event, LayerPropertyEdit::Opacity(EditEvent::Update { value, .. }) if *value < 80.0)));
    });
    assert!(seen.borrow().iter().any(|event| matches!(event, LayerPropertyEdit::Opacity(EditEvent::Commit { after, .. }) if *after < 80.0)));
}
