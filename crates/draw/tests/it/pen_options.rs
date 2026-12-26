//! The Path Options gear of a tool that fits a path to a freehand trace: Curve Fit in, Rubber Band out.

use craft_draw::ui::pen::{PathOptionsPopover, PathOptionsSettings};
use craft_ui::contract::Bind;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers};
use std::cell::RefCell;
use std::rc::Rc;

/// storytold/photocraft#12828: the field keeps one decimal, takes the closest value of a typed one out of range, keeps
/// its value for text that is no number, and reports each of the last two once.
#[trial]
fn curve_fit_keeps_one_decimal_and_reports_a_clamped_and_an_unreadable_entry() {
    #[derive(Default)]
    struct State {
        settings: PathOptionsSettings,
        open: bool,
        fit: f32,
        clamped: Vec<(f64, f64)>,
        restored: Vec<f64>,
    }
    let state = Rc::new(RefCell::new(State { open: true, fit: 2.0, ..State::default() }));
    let shown = Rc::clone(&state);
    let mut fixture = Fixture::new(move |ui| {
        let state = &mut *shown.borrow_mut();
        let out = PathOptionsPopover::new("Path Options", Bind::bound(&mut state.settings))
            .rubber_band(false)
            .curve_fit(Bind::bound(&mut state.fit))
            .show(ui, &mut state.open);
        state.clamped.extend(out.curve_fit_out_of_range.map(|alert| (alert.typed, alert.kept)));
        state.restored.extend(out.curve_fit_invalid_entry.map(|alert| alert.kept));
    });
    fixture.room(egui::vec2(900.0, 700.0)).settle();
    assert!(fixture.by_label("Thickness").is_some() && fixture.by_label("Rubber Band").is_none());
    for (text, fit) in [("3.33", 3.3), ("abc", 3.3), ("11", 10.0), ("0", 0.5)] {
        let field = fixture.by_label("Curve Fit").expect("the Curve Fit field");
        fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text(text).key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(state.borrow().fit, fit, "typed {text}");
    }
    assert_eq!(state.borrow().clamped, [(11.0, 10.0), (0.0, 0.5)]);
    assert_eq!(state.borrow().restored.len(), 1, "only abc is no number");
}
