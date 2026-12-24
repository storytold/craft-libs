//! Star's gear stays independent of box constraints and accepts only its two size fields.

use craft_draw::ui::{STAR_PATH_OPTIONS_COLOR_KEY, StarGearOptions, StarGearPopover};
use craft_ui::contract::Bind;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers};
use std::cell::RefCell;
use std::rc::Rc;

#[trial]
fn star_fixed_fields_start_empty_enable_and_keep_their_choices_when_disabled_again() {
    let state = Rc::new(RefCell::new((StarGearOptions::default(), false)));
    let shown = Rc::clone(&state);
    let mut fixture = Fixture::new(move |ui| {
        let mut state = shown.borrow_mut();
        let (value, open) = &mut *state;
        StarGearPopover::new(Bind::bound(value), Bind::bound(open), 72.0).show(ui);
    });
    fixture.room(egui::vec2(900.0, 700.0)).settle();
    let gear = fixture.by_label("Set additional shape and path options").expect("the Star gear");
    fixture.click(&gear).idle(3);
    assert_eq!(state.borrow().0, StarGearOptions::default());
    for label in ["Outer Radius", "Inner Radius"] {
        let field = fixture.by_label(label).expect("the radius field");
        assert!(fixture.tree().is_disabled_key(field.node));
    }
    for label in ["Square", "Symmetric", "Proportional", "Freeform", "From Center", "Rubber Band"] {
        assert!(fixture.by_label(label).is_none(), "the Star gear has no {label}");
    }
    let fixed = fixture.by_label("Fixed Size").expect("the fixed radio");
    fixture.click(&fixed).idle(3);
    for (label, text) in [("Outer Radius", "100"), ("Inner Radius", "40")] {
        let field = fixture.by_label(label).expect("the enabled radius");
        assert!(!fixture.tree().is_disabled_key(field.node));
        fixture.click(&field);
        fixture.key(Key::A, Modifiers::COMMAND);
        fixture.type_text(text);
        fixture.key(Key::Enter, Modifiers::NONE);
        fixture.settle();
    }
    let radii = (state.borrow().0.outer_radius, state.borrow().0.inner_radius);
    assert_eq!(radii, (Some(100.0), Some(40.0)));
    let unconstrained = fixture.by_label("Unconstrained").expect("the unconstrained radio");
    fixture.click(&unconstrained).idle(3);
    assert!(!state.borrow().0.fixed_size);
    assert_eq!((state.borrow().0.outer_radius, state.borrow().0.inner_radius), radii);
    assert!(fixture.tree().is_disabled_key(fixture.by_label("Outer Radius").unwrap().node));
}

#[trial]
fn opted_in_preview_fields_edit_thickness_request_color_and_restore_default() {
    let paths = craft_draw::ui::PathOptionsSettings { thickness: Some(1.0), color: Some([19, 47, 83]), ..Default::default() };
    let value = StarGearOptions { path_options: Some(paths), ..Default::default() };
    let state = Rc::new(RefCell::new((value, false, None)));
    let shown = Rc::clone(&state);
    let mut fixture = Fixture::new(move |ui| {
        let mut state = shown.borrow_mut();
        let (value, open, key) = &mut *state;
        let out = StarGearPopover::new(Bind::bound(value), Bind::bound(open), 72.0).show(ui);
        if let Some(request) = out.pick_color {
            *key = Some(request.key);
        }
    });
    fixture.room(egui::vec2(900.0, 700.0)).settle();
    let gear = fixture.by_label("Set additional shape and path options").unwrap();
    fixture.click(&gear).idle(3);
    let width = fixture.by_label("Thickness").unwrap();
    assert!(!fixture.tree().is_disabled_key(width.node));
    fixture.click(&width).key(Key::A, Modifiers::COMMAND).type_text("4").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(state.borrow().0.path_options.unwrap().thickness, Some(4.0));
    let color = fixture.by_label("Color").unwrap();
    fixture.click(&color).settle();
    assert_eq!(state.borrow().2.as_deref(), Some(STAR_PATH_OPTIONS_COLOR_KEY));
    let default = fixture.by_label("Default").unwrap();
    fixture.click(&default).settle();
    assert_eq!(state.borrow().0.path_options.unwrap().color, None);
    assert!(fixture.by_label("Rubber Band").is_none());
}

/// Corrupt stored preview widths must not turn idle popup passes into preference writes.
#[trial]
fn star_gear_idle_nan_preview_does_not_emit_edits_but_real_controls_still_do() {
    let paths = craft_draw::ui::PathOptionsSettings { thickness: Some(f32::NAN), ..Default::default() };
    let value = StarGearOptions { path_options: Some(paths), ..Default::default() };
    let state = Rc::new(RefCell::new((value, false, 0usize)));
    let shown = Rc::clone(&state);
    let mut fixture = Fixture::new(move |ui| {
        let mut state = shown.borrow_mut();
        let (value, open, edits) = &mut *state;
        let out = StarGearPopover::new(Bind::bound(value), Bind::bound(open), 72.0).show(ui);
        *edits += usize::from(out.edit.is_some());
    });
    fixture.room(egui::vec2(900.0, 700.0)).settle().idle(3);
    assert_eq!(state.borrow().2, 0, "the closed popup does not write an idle NaN");
    let gear = fixture.by_label("Set additional shape and path options").unwrap();
    fixture.click(&gear).settle().idle(3);
    assert_eq!(state.borrow().2, 0, "opening and idling the popup does not write an idle NaN");
    assert!(state.borrow().0.path_options.unwrap().thickness.unwrap().is_nan());
    let fixed = fixture.by_label("Fixed Size").unwrap();
    fixture.click(&fixed).settle();
    assert!(state.borrow().0.fixed_size);
    assert!(state.borrow().2 > 0, "a real radio edit is emitted even with a stored NaN");
    let edits = state.borrow().2;
    fixture.idle(3);
    assert_eq!(state.borrow().2, edits, "idle passes after a real edit remain quiet");
}

#[trial]
fn disabled_preview_thickness_is_empty_and_typed_clamps_report_an_alert() {
    let state = Rc::new(RefCell::new((StarGearOptions::default(), true, false)));
    let shown = Rc::clone(&state);
    let mut fixture = Fixture::new(move |ui| {
        let mut state = shown.borrow_mut();
        let (value, open, clamped) = &mut *state;
        let out = StarGearPopover::new(Bind::bound(value), Bind::bound(open), 72.0).show(ui);
        if let Some(alert) = out.out_of_range {
            *clamped = alert.typed > alert.kept;
        }
    });
    fixture.room(egui::vec2(900.0, 700.0)).settle();
    let width = fixture.by_label("Thickness").unwrap();
    assert!(fixture.tree().is_disabled_key(width.node));
    assert!(fixture.tree().numeric_of(width.node).is_none_or(|number| number.value.is_none()), "unavailable preview has no made-up width");
    let options = craft_draw::ui::PathOptionsSettings { thickness: Some(2.0), ..Default::default() };
    state.borrow_mut().0.path_options = Some(options);
    fixture.settle();
    let width = fixture.by_label("Thickness").unwrap();
    fixture.click(&width).key(Key::A, Modifiers::COMMAND).type_text("100").key(Key::Enter, Modifiers::NONE).settle();
    assert!(state.borrow().2, "a typed preview clamp reports its range alert to the host");
}

#[trial]
fn default_preview_color_is_not_mixed_and_host_color_seeds_the_picker() {
    let value = StarGearOptions { path_options: Some(craft_draw::ui::PathOptionsSettings::default()), ..Default::default() };
    let expected = craft_theme::Srgba::from(craft_theme::Rgba::rgb(29, 71, 113));
    let state = Rc::new(RefCell::new((value, true, None)));
    let shown = Rc::clone(&state);
    let mut fixture = Fixture::new(move |ui| {
        let mut state = shown.borrow_mut();
        let (value, open, request) = &mut *state;
        let out = StarGearPopover::new(Bind::bound(value), Bind::bound(open), 72.0).default_color(expected).show(ui);
        if out.pick_color.is_some() {
            *request = out.pick_color;
        }
    });
    fixture.room(egui::vec2(900.0, 700.0)).settle();
    let color = fixture.by_label("Color").unwrap();
    assert_ne!(fixture.tree().value_of(color.node), Some("Mixed"));
    fixture.click(&color).settle();
    let state = state.borrow();
    let request = state.2.as_ref().unwrap();
    assert_eq!(request.key, STAR_PATH_OPTIONS_COLOR_KEY);
    assert_eq!(request.color, Some(expected));
    assert!(state.0.path_options.unwrap().color.is_none(), "showing a themed default must not store a custom colour");
}

#[trial]
fn cancelling_a_preview_thickness_scrub_restores_the_saved_value() {
    let paths = craft_draw::ui::PathOptionsSettings { thickness: Some(2.0), ..Default::default() };
    let value = StarGearOptions { path_options: Some(paths), ..Default::default() };
    let state = Rc::new(RefCell::new((value, true)));
    let shown = Rc::clone(&state);
    let mut fixture = Fixture::new(move |ui| {
        let mut state = shown.borrow_mut();
        let (value, open) = &mut *state;
        StarGearPopover::new(Bind::bound(value), Bind::bound(open), 72.0).show(ui);
    });
    fixture.room(egui::vec2(900.0, 700.0)).settle();
    let width = fixture.by_label("Thickness").expect("the preview width");
    // The popup focuses its first field. A drag in text edit selects text instead of scrubbing the body.
    // Explicitly enter and leave text edit so this gesture tests the field's non-editing scrub route.
    fixture.click(&width).key(Key::Tab, Modifiers::NONE).settle();
    let width = fixture.by_label("Thickness").expect("the preview width stays open");
    assert_ne!(fixture.tree().focused_key(), width.node, "Tab leaves the width's text editor before the body scrub");
    let (from, by) = (width.center(), egui::vec2(30.0, 0.0));
    fixture.drag_hold_at(from, by).settle();
    assert_ne!(state.borrow().0.path_options.unwrap().thickness, Some(2.0), "the scrub really previews another width");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(state.borrow().0.path_options.unwrap().thickness, Some(2.0), "Escape restores the saved width");
    fixture.release_at(from + by).settle();
    assert_eq!(state.borrow().0.path_options.unwrap().thickness, Some(2.0), "releasing a cancelled scrub cannot recommit it");
}
