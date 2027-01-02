//! A popover hung centred under its opener that resizes from its start edge: widened by its end edge, closed and
//! opened again at once, while its close fade still runs, it opens centred under its opener at the new width.

use craft_behavior::overlay::{Align, Side};
use craft_ui::buttons::Button;
use craft_ui::contract::overlay::Place;
use craft_ui::contract::{Bind, SaveKey, Show as _, ShowContainer as _};
use craft_ui::popover::Popover;
use craft_ui::testing::contract::clicked;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Rect, Vec2};
use std::cell::Cell;
use std::rc::Rc;

const OPENER: &str = "Brush";
const POPOVER: &str = "Brush presets";

fn rig() -> Fixture {
    rig_with_minimum(None, true)
}

fn rig_with_minimum(minimum: Option<Rc<Cell<Vec2>>>, resize_from_start: bool) -> Fixture {
    let open = Rc::new(Cell::new(false));
    let mut fixture = Fixture::new(move |ui| {
        ui.horizontal(|ui| {
            ui.add_space(300.0);
            let opener = Button::new(OPENER).show(ui);
            let mut is_open = open.get();
            if clicked(&opener) {
                is_open = !is_open;
            }
            Popover::new(POPOVER, Bind::bound(&mut is_open))
                .opened_by(&opener)
                .overlay(|overlay| {
                    let overlay = match overlay.place.clone() {
                        Place::Anchored { anchor, .. } => overlay
                            .place(Place::anchored(anchor, Side::Below, if resize_from_start { Align::Center } else { Align::Start }))
                            .opening_size(Vec2::new(200.0, 160.0))
                            .resize_from_start(resize_from_start),
                        _ => overlay,
                    };
                    if let Some(minimum) = &minimum { overlay.min_size(minimum.get()).fit_saved_layer_size_to_room(true) } else { overlay }
                })
                .resizable(true)
                .remember(SaveKey::new("craft_ui_tests.resize_from_start"))
                .show(ui, |ui, _| {
                    ui.label("Presets");
                });
            open.set(is_open);
        });
    });
    fixture.window(Vec2::new(900.0, 700.0));
    fixture.settle();
    fixture
}

fn rect_of(fixture: &Fixture, label: &str) -> Rect {
    fixture.by_label(label).unwrap_or_else(|| panic!("{label} shows")).rect
}

fn open(fixture: &mut Fixture) {
    let opener = fixture.by_label(OPENER).expect("the opener");
    fixture.click(&opener);
    fixture.idle(3);
}

#[trial]
fn a_widened_popover_opened_again_during_its_close_fade_centres_under_its_opener() {
    let mut fixture = rig();
    open(&mut fixture);
    let opener = rect_of(&fixture, OPENER);
    let start = rect_of(&fixture, POPOVER);
    assert!((start.center().x - opener.center().x).abs() < 1.5, "it opens centred: {start:?} under {opener:?}");

    fixture.drag_at(start.right_center() - Vec2::new(1.0, 0.0), Vec2::new(120.0, 0.0));
    fixture.idle(3);
    let wider = rect_of(&fixture, POPOVER);
    assert!(wider.width() > start.width() + 80.0, "the right edge widens it: {start:?} -> {wider:?}");
    assert!((wider.left() - start.left()).abs() < 1.5, "the left edge stays: {start:?} -> {wider:?}");

    // Escape closes it; the opener's click right after opens it again while the close fade runs.
    fixture.key(Key::Escape, Modifiers::NONE);
    open(&mut fixture);
    let again = rect_of(&fixture, POPOVER);
    assert!((again.width() - wider.width()).abs() < 1.5, "it opens again at the new width: {wider:?} -> {again:?}");
    assert!((again.center().x - opener.center().x).abs() < 1.5, "it opens again centred: {again:?} under {opener:?}");
}

/// The first inward drag after reopening in a smaller window starts at the visible edge.
#[trial]
fn a_clipped_popover_resizes_inward_from_its_displayed_edge() {
    let mut fixture = rig();
    open(&mut fixture);
    let start = rect_of(&fixture, POPOVER);
    fixture.drag_at(start.right_center() - Vec2::new(1.0, 0.0), Vec2::new(300.0, 0.0));
    fixture.idle(3);
    let saved = rect_of(&fixture, POPOVER);
    assert!(saved.width() > 440.0, "the first size really exceeds the smaller window");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    fixture.window(Vec2::new(430.0, 700.0)).settle();
    open(&mut fixture);
    let clipped = rect_of(&fixture, POPOVER);
    assert!(clipped.width() + 30.0 < saved.width(), "the remembered size is clipped");
    fixture.drag_at(clipped.right_center() - Vec2::new(1.0, 0.0), Vec2::new(-24.0, 0.0));
    fixture.idle(3);
    let narrower = rect_of(&fixture, POPOVER);
    assert!(narrower.width() < clipped.width() - 10.0, "the first inward drag changes the visible width");
}

/// Opt-in fitting raises a remembered anchored popup to its current content minimum, then restores the
/// original user size when the content becomes smaller again.
#[trial]
fn a_remembered_anchored_popup_fits_a_new_minimum_without_overwriting_its_size() {
    let minimum = Rc::new(Cell::new(Vec2::new(100.0, 100.0)));
    let mut fixture = rig_with_minimum(Some(minimum.clone()), true);
    open(&mut fixture);
    let start = rect_of(&fixture, POPOVER);
    fixture.drag_at(start.right_center() - Vec2::new(1.0, 0.0), Vec2::new(60.0, 0.0));
    fixture.idle(3);
    let saved = rect_of(&fixture, POPOVER);
    assert!(saved.width() > start.width() + 30.0);
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    minimum.set(Vec2::new(saved.width() + 50.0, saved.height() + 40.0));
    open(&mut fixture);
    let fitted = rect_of(&fixture, POPOVER);
    assert!(fitted.width() >= saved.width() + 48.0 && fitted.height() >= saved.height() + 38.0, "the raised minimum fits: {saved:?} -> {fitted:?}");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    minimum.set(Vec2::new(100.0, 100.0));
    open(&mut fixture);
    let restored = rect_of(&fixture, POPOVER);
    assert!((restored.size() - saved.size()).length() < 2.0, "the remembered user size returns: {saved:?} -> {restored:?}");
}

/// A fitted anchored popup that keeps following its anchor still resizes from the visible edge,
/// even without the resize-from-start option.
#[trial]
fn a_fitted_anchored_popup_resizes_from_its_visible_width() {
    let minimum = Rc::new(Cell::new(Vec2::new(100.0, 100.0)));
    let mut fixture = rig_with_minimum(Some(minimum.clone()), false);
    open(&mut fixture);
    let start = rect_of(&fixture, POPOVER);
    fixture.drag_at(start.right_center() - Vec2::new(1.0, 0.0), Vec2::new(40.0, 0.0));
    fixture.idle(3);
    let saved = rect_of(&fixture, POPOVER);
    assert!(saved.width() > start.width() + 20.0);
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    minimum.set(Vec2::new(saved.width() + 80.0, saved.height()));
    open(&mut fixture);
    let fitted = rect_of(&fixture, POPOVER);
    assert!(fitted.width() > saved.width() + 60.0);
    fixture.drag_at(fitted.right_center() - Vec2::new(1.0, 0.0), Vec2::new(24.0, 0.0));
    fixture.idle(3);
    let wider = rect_of(&fixture, POPOVER);
    assert!(wider.width() > fitted.width() + 12.0, "the first outward drag widens the visible width: {fitted:?} -> {wider:?}");
}
