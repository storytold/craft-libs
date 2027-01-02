//! photocraft#16780: with `clamp_out_of_range` on, a zoom typed outside the range, zero and negative ones included,
//! applies the nearest end and reports the range for the "A number between ... is required" alert. Off, the field keeps
//! its rule: zero and negative entries keep the view, and only a cut entry is reported.

use craft_behavior::CanvasView;
use craft_behavior::canvas::zoom;
use craft_behavior::kurbo::{Point, Size};
use craft_ui::buttons::Button;
use craft_ui::contract::{Show as _, ShowContainer as _};
use craft_ui::layout_components::Row;
use craft_ui::runtime::env::Env;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::{InvalidZoom, ZoomField};
use egui::{Key, Modifiers, Pos2, Rect, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// A document whose zoom range runs from below 1 % to 12800 %.
const LARGE: Size = Size::new(2000.0, 1500.0);

/// The field's label.
const ZOOM: &str = "Zoom";

/// The label of the button beside the field.
const OTHER: &str = "Other";

/// What an entry left: the zoom in percent after Enter, the range reported and its message.
#[derive(Debug)]
struct After {
    zoom: f64,
    invalid: Option<InvalidZoom>,
    message: Option<String>,
}

/// How a typed entry commits.
#[derive(Clone, Copy)]
enum Commit {
    Enter,
    /// A press on the button beside the field, which takes the focus.
    FocusLoss,
    /// Tab, which rewrites the draft and applies nothing, then Enter.
    TabThenEnter,
}

/// Types `entry` into a focused zoom field at 100 % over `document` and presses Enter.
fn enter(document: Size, clamp: bool, entry: &str) -> After {
    enter_from(document, 1.0, clamp, entry)
}

/// Types `entry` into a focused zoom field at the zoom `start` (1.0 is 100 %) over `document` and presses Enter.
fn enter_from(document: Size, start: f64, clamp: bool, entry: &str) -> After {
    commit_from(document, start, clamp, entry, Commit::Enter)
}

/// Types `entry` into a focused zoom field at the zoom `start` over `document` and commits it as `commit` says.
fn commit_from(document: Size, start: f64, clamp: bool, entry: &str, commit: Commit) -> After {
    let canvas = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
    let view = Rc::new(Cell::new(CanvasView::new(canvas, Point::new(document.width / 2.0, document.height / 2.0), start)));
    let pixels_per_point = Rc::new(Cell::new(1.0f32));
    let reported = Rc::new(RefCell::new(None));
    let (app, scale, seen) = (view.clone(), pixels_per_point.clone(), reported.clone());
    let mut fixture = Fixture::new(move |ui| {
        scale.set(Env::of(ui).scale.0);
        Row::new().show(ui, |ui, _| {
            let out = ZoomField::new(ZOOM, Some(app.get()), document).clamp_out_of_range(clamp).show(ui);
            if let Some(landed) = out.view.landed() {
                app.set(*landed);
            }
            if let Some(invalid) = out.invalid_zoom {
                let message = invalid.message(&Env::of(ui));
                *seen.borrow_mut() = Some((invalid, message));
            }
            let _ = Button::new(OTHER).show(ui);
        });
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.type_text(entry);
    match commit {
        Commit::Enter => {
            fixture.key(Key::Enter, Modifiers::NONE);
        }
        Commit::FocusLoss => {
            let other = fixture.by_label(OTHER).expect("the button beside the field");
            fixture.click(&other);
        }
        Commit::TabThenEnter => {
            fixture.key(Key::Tab, Modifiers::NONE);
            fixture.settle();
            fixture.key(Key::Enter, Modifiers::NONE);
        }
    }
    fixture.settle();
    let (invalid, message) = reported.borrow_mut().take().unzip();
    After { zoom: zoom::device(&view.get(), pixels_per_point.get()) * 100.0, invalid, message }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

/// Past the top, the zoom is the top and the range is reported with the number message.
#[trial]
fn an_entry_past_the_top_applies_the_top_and_reports_the_range() {
    for entry in ["99999", "13000"] {
        let after = enter(LARGE, true, entry);
        assert!(close(after.zoom, 12800.0), "{entry}: {after:?}");
        let invalid = after.invalid.unwrap_or_else(|| panic!("{entry}: the range is reported"));
        assert!(invalid.low < 1.0 && close(invalid.high, 12800.0), "{entry}: {invalid:?}");
        let message = after.message.unwrap_or_default();
        assert!(message.starts_with("A number between ") && message.ends_with(" is required. Closest value inserted."), "{entry}: {message}");
    }
}

/// Below the bottom, zero and negative entries apply the bottom and report the range. The entries carry no decimal
/// separator, so they read the same in every locale.
#[trial]
fn zero_negative_and_tiny_entries_apply_the_bottom_and_report_the_range() {
    for entry in ["0", "1/1000", "-50"] {
        let after = enter(LARGE, true, entry);
        let invalid = after.invalid.clone().unwrap_or_else(|| panic!("{entry}: the range is reported: {after:?}"));
        assert!(close(after.zoom, invalid.low) && invalid.low < 1.0, "{entry}: {after:?}");
    }
    // A 10 x 10 document's range starts at 20 %.
    let small = enter(Size::new(10.0, 10.0), true, "1");
    let invalid = small.invalid.clone().unwrap_or_else(|| panic!("the range is reported: {small:?}"));
    assert!(close(small.zoom, 20.0) && close(invalid.low, 20.0), "{small:?}");
}

/// A view left below the document's range (10 % on a 10 x 10 document, whose range starts at 20 %) widens the field's
/// own range, but an entry still applies within the document's range: one that lands on its low end alerts and names
/// that end, not the current zoom.
#[trial]
fn below_the_range_the_alert_names_the_end_the_zoom_applies() {
    let small = Size::new(10.0, 10.0);
    for entry in ["15", "0"] {
        let after = enter_from(small, 0.1, true, entry);
        let invalid = after.invalid.clone().unwrap_or_else(|| panic!("{entry}: the range is reported: {after:?}"));
        assert!(close(invalid.low, after.zoom) && after.zoom > 15.0, "{entry}: the alert names the low end applied: {after:?}");
    }
    let inside = enter_from(small, 0.1, true, "50");
    assert!(close(inside.zoom, 50.0) && inside.invalid.is_none(), "{inside:?}");
}

/// An entry committed by leaving the field alerts as one committed with Enter does.
#[trial]
fn an_entry_committed_by_focus_loss_alerts_as_with_enter() {
    let small = Size::new(10.0, 10.0);
    for (start, entry) in [(0.1, "15"), (1.0, "99999")] {
        let left = commit_from(small, start, true, entry, Commit::FocusLoss);
        let entered = enter_from(small, start, true, entry);
        assert!(close(left.zoom, entered.zoom), "{entry}: the same zoom applies: {left:?} {entered:?}");
        assert!(left.invalid.is_some() && left.invalid == entered.invalid, "{entry}: the same alert: {left:?} {entered:?}");
    }
}

/// A Tab before the commit keeps an entry outside the range as typed, so Enter still applies the nearest end and alerts,
/// while an entry inside the range commits as it would without the Tab.
#[trial]
fn a_tab_before_the_commit_keeps_the_entry_outside_the_range() {
    for entry in ["13000", "0"] {
        let tabbed = commit_from(LARGE, 1.0, true, entry, Commit::TabThenEnter);
        let entered = enter(LARGE, true, entry);
        assert!(close(tabbed.zoom, entered.zoom), "{entry}: the same zoom applies: {tabbed:?} {entered:?}");
        assert!(tabbed.invalid.is_some() && tabbed.invalid == entered.invalid, "{entry}: the same alert: {tabbed:?} {entered:?}");
    }
    let inside = commit_from(LARGE, 1.0, true, "250", Commit::TabThenEnter);
    assert!(close(inside.zoom, 250.0) && inside.invalid.is_none(), "{inside:?}");
}

/// An entry at an end or inside the range is no alert.
#[trial]
fn an_entry_in_the_range_reports_nothing() {
    for (entry, zoom) in [("12800", 12800.0), ("250", 250.0), ("1/2", 50.0)] {
        let after = enter(LARGE, true, entry);
        assert!(close(after.zoom, zoom) && after.invalid.is_none(), "{entry}: {after:?}");
    }
}

/// Off (the default), the field keeps its rule: no report past the range, and zero or a negative keeps the view.
#[trial]
fn off_the_field_keeps_its_rule() {
    let top = enter(LARGE, false, "99999");
    assert!(close(top.zoom, 12800.0) && top.invalid.is_none(), "{top:?}");
    for entry in ["0", "-50"] {
        let after = enter(LARGE, false, entry);
        assert!(close(after.zoom, 100.0) && after.invalid.is_none(), "{entry}: {after:?}");
    }
}

/// Types `steps` one after another into a focused clamping zoom field at 100 % over [`LARGE`], settling after each, and
/// returns the zoom in percent after every step, then after Enter.
fn zooms_while_typing(steps: &[&str]) -> Vec<f64> {
    let canvas = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
    let view = Rc::new(Cell::new(CanvasView::new(canvas, Point::new(LARGE.width / 2.0, LARGE.height / 2.0), 1.0)));
    let pixels_per_point = Rc::new(Cell::new(1.0f32));
    let (app, scale) = (view.clone(), pixels_per_point.clone());
    let mut fixture = Fixture::new(move |ui| {
        scale.set(Env::of(ui).scale.0);
        let out = ZoomField::new(ZOOM, Some(app.get()), LARGE).clamp_out_of_range(true).show(ui);
        if let Some(landed) = out.view.landed() {
            app.set(*landed);
        }
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::A, Modifiers::COMMAND);
    let percent = || zoom::device(&view.get(), pixels_per_point.get()) * 100.0;
    let mut zooms = Vec::new();
    for step in steps {
        fixture.type_text(step);
        fixture.settle();
        zooms.push(percent());
    }
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.settle();
    zooms.push(percent());
    zooms
}

/// An entry outside the range waits for the commit while it is typed: the `0` that starts `0.25` keeps the view, and
/// the last digit of `13000` keeps the `1300` % already applied. Enter then applies the nearest end.
#[trial]
fn an_entry_outside_the_range_waits_for_the_commit() {
    let zooms = zooms_while_typing(&["0"]);
    assert!(close(zooms[0], 100.0), "the typed 0 keeps the view: {zooms:?}");
    assert!(zooms[1] < 1.0, "Enter applies the bottom: {zooms:?}");

    let zooms = zooms_while_typing(&["1300", "0"]);
    assert!(close(zooms[0], 1300.0), "an entry inside the range applies as typed: {zooms:?}");
    assert!(close(zooms[1], 1300.0), "the entry past the top waits: {zooms:?}");
    assert!(close(zooms[2], 12800.0), "Enter applies the top: {zooms:?}");
}

/// A Tab on an entry outside the range keeps it as typed but still selects it, so the next keys replace it: `13000`,
/// Tab, `250`, Enter applies 250 %, not the top that `13000250` would clamp to.
#[trial]
fn a_tab_on_an_entry_outside_the_range_still_selects_it() {
    let zooms = zooms_while_typing_with_tab(&["13000"], "250");
    assert!(close(zooms, 250.0), "the typed 250 replaced the selected entry: {zooms}");
}

/// Types `steps` into a focused clamping zoom field at 100 % over [`LARGE`], presses Tab, types `after` and presses
/// Enter; the zoom in percent after it.
fn zooms_while_typing_with_tab(steps: &[&str], after: &str) -> f64 {
    let canvas = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
    let view = Rc::new(Cell::new(CanvasView::new(canvas, Point::new(LARGE.width / 2.0, LARGE.height / 2.0), 1.0)));
    let pixels_per_point = Rc::new(Cell::new(1.0f32));
    let (app, scale) = (view.clone(), pixels_per_point.clone());
    let mut fixture = Fixture::new(move |ui| {
        scale.set(Env::of(ui).scale.0);
        let out = ZoomField::new(ZOOM, Some(app.get()), LARGE).clamp_out_of_range(true).show(ui);
        if let Some(landed) = out.view.landed() {
            app.set(*landed);
        }
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::A, Modifiers::COMMAND);
    for step in steps {
        fixture.type_text(step);
        fixture.settle();
    }
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.settle();
    fixture.type_text(after);
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.settle();
    zoom::device(&view.get(), pixels_per_point.get()) * 100.0
}

/// A second decimal separator is reported even after Tab rewrites the draft.
#[trial]
fn a_second_separator_is_reported_after_tab() {
    for clamp in [false, true] {
        let direct = commit_from(LARGE, 1.0, clamp, "1.2.3", Commit::Enter);
        let tabbed = commit_from(LARGE, 1.0, clamp, "1.2.3", Commit::TabThenEnter);
        assert!(direct.invalid.is_some(), "{direct:?}");
        assert!(close(direct.zoom, tabbed.zoom), "{direct:?} {tabbed:?}");
        assert_eq!(direct.message, tabbed.message);
        assert!(tabbed.invalid.is_some(), "{tabbed:?}");
        let clean = commit_from(LARGE, 1.0, clamp, "1.2", Commit::TabThenEnter);
        assert!(clean.invalid.is_none(), "{clean:?}");
    }
}
