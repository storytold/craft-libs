//! Star's gear stays independent of box constraints and accepts only its two size fields.

use craft_draw::ui::shape::{StarGearOptions, StarGearPopover};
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
    assert_eq!((state.borrow().0.outer_radius, state.borrow().0.inner_radius), (Some(100.0), Some(40.0)));
    let unconstrained = fixture.by_label("Unconstrained").expect("the unconstrained radio");
    fixture.click(&unconstrained).idle(3);
    assert!(!state.borrow().0.fixed_size);
    assert_eq!((state.borrow().0.outer_radius, state.borrow().0.inner_radius), (Some(100.0), Some(40.0)));
    assert!(fixture.tree().is_disabled_key(fixture.by_label("Outer Radius").unwrap().node));
}
