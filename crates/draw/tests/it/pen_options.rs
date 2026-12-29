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
    /// What one pass of the popover saw.
    struct Pass {
        fit: f32,
        clamped: Option<(f64, f64)>,
        restored: Option<f64>,
    }
    #[derive(Default)]
    struct State {
        settings: PathOptionsSettings,
        open: bool,
        fit: f32,
        clamped: Vec<(f64, f64)>,
        restored: Vec<f64>,
        passes: Vec<Pass>,
    }
    let state = Rc::new(RefCell::new(State { open: true, fit: 2.0, ..State::default() }));
    let shown = Rc::clone(&state);
    let mut fixture = Fixture::new(move |ui| {
        let state = &mut *shown.borrow_mut();
        let out = PathOptionsPopover::new("Path Options", Bind::bound(&mut state.settings))
            .rubber_band(false)
            .curve_fit(Bind::bound(&mut state.fit))
            .show(ui, &mut state.open);
        let clamped = out.curve_fit_out_of_range.map(|alert| (alert.typed, alert.kept));
        let restored = out.curve_fit_invalid_entry.map(|alert| alert.kept);
        state.clamped.extend(clamped);
        state.restored.extend(restored);
        state.passes.push(Pass { fit: state.fit, clamped, restored });
    });
    fixture.room(egui::vec2(900.0, 700.0)).settle();
    assert!(fixture.by_label("Thickness").is_some() && fixture.by_label("Rubber Band").is_none());
    // Types `text`, then commits it with `commit`, and returns the first pass `key` runs, the one that takes the press:
    // the alert of an entry is reported by that pass, not by the key's release or a later one that `settle` runs.
    let enter = |fixture: &mut Fixture, text: &str, commit: Key| {
        let field = fixture.by_label("Curve Fit").expect("the Curve Fit field");
        fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text(text);
        state.borrow_mut().passes.clear();
        fixture.key(commit, Modifiers::NONE).settle();
        let mut passes = std::mem::take(&mut state.borrow_mut().passes).into_iter();
        let committed = passes.next().expect("the pass of the commit key");
        assert!(passes.all(|later| later.clamped.is_none() && later.restored.is_none()), "typed {text}: the alert came after the commit pass");
        committed
    };
    for (text, fit, clamped, restored) in
        [("3.33", 3.3, None, false), ("abc", 3.3, None, true), ("11", 10.0, Some((11.0, 10.0)), false), ("0", 0.5, Some((0.0, 0.5)), false)]
    {
        let pass = enter(&mut fixture, text, Key::Enter);
        assert_eq!(state.borrow().fit, fit, "typed {text}");
        assert_eq!((pass.fit, pass.clamped, pass.restored.is_some()), (fit, clamped, restored), "typed {text}: the commit pass");
    }
    assert_eq!(state.borrow().clamped, [(11.0, 10.0), (0.0, 0.5)]);
    assert_eq!(state.borrow().restored.len(), 1, "only abc is no number");
    // Letting go of the field by moving focus on commits too, with its alert.
    let pass = enter(&mut fixture, "12.34", Key::Tab);
    assert_eq!(state.borrow().fit, 10.0, "typed 12.34, then moved focus away");
    assert_eq!((pass.fit, pass.clamped, pass.restored.is_some()), (10.0, Some((12.34, 10.0)), false), "typed 12.34: the commit pass");
    assert_eq!(state.borrow().clamped, [(11.0, 10.0), (0.0, 0.5), (12.34, 10.0)]);
}
