//! `ContourField`: the thumbnail asks for the Contour Editor, the rest of the field opens the presets.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};

use craft_imaging::layer_style::{Contour, ContourPoint};
use craft_imaging::ui::layer_style::{ContourField, ContourKey, ContourRequest, contour_source};
use craft_ui::contract::{Bind, Role};
use craft_ui::patterns::presets::PresetState;
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, pos2};

/// A field over Linear, recording the editor requests it reports.
fn rig() -> (Fixture, Rc<RefCell<Vec<ContourRequest>>>) {
    let requests = Rc::new(RefCell::new(Vec::new()));
    let seen = requests.clone();
    let mut contour = Contour::linear();
    let mut state = PresetState::<ContourKey>::new();
    let mut fixture = Fixture::new(move |ui| {
        let presets = Contour::presets();
        let rows = contour_source(&presets, &[], None);
        let out = ContourField::new("Contour", Bind::bound(&mut contour), &rows, Bind::bound(&mut state)).show(ui);
        seen.borrow_mut().extend(out.edit_contour);
    });
    fixture.settle();
    (fixture, requests)
}

fn field(fixture: &Fixture) -> Rect {
    fixture.by_role(Role::COMBO_BOX).first().expect("the contour field").rect
}

/// The browser is open while its presets are in the tree; the closed field names only Linear.
fn browser_open(fixture: &Fixture) -> bool {
    fixture.by_label("Cone").is_some()
}

#[trial]
fn the_thumbnail_asks_for_the_editor_and_the_arrow_opens_the_presets() {
    let (mut fixture, requests) = rig();
    let rect = field(&fixture);
    fixture.click_at(pos2(rect.left() + rect.height() / 2.0, rect.center().y));
    fixture.settle();
    assert_eq!(requests.borrow().len(), 1, "a click on the thumbnail asks for the Contour Editor");
    assert_eq!(requests.borrow()[0].contour, Contour::linear());
    assert!(!browser_open(&fixture), "a click on the thumbnail opens no browser");

    fixture.click_at(pos2(rect.right() - rect.height() / 2.0, rect.center().y));
    fixture.settle();
    assert!(browser_open(&fixture), "a click on the arrow opens the presets");
    assert_eq!(requests.borrow().len(), 1, "the arrow asks for no editor");
}

/// How often the custom-contour test's sampler ran: the closed field draws its thumbnail through it.
static CUSTOM_DRAWS: AtomicUsize = AtomicUsize::new(0);

fn counting_sampler(points: &[[f32; 2]]) -> Vec<f32> {
    CUSTOM_DRAWS.fetch_add(1, Ordering::SeqCst);
    (0..256).map(|i| points.first().map_or(i as f32, |p| p[1])).collect()
}

#[trial]
fn a_contour_that_is_no_preset_shows_its_curve_in_the_closed_field() {
    let point = |input: f32, output: f32| ContourPoint { input, output, corner: false };
    let mut contour = Contour::from_points("Custom", vec![point(0.0, 0.2), point(0.4, 0.9), point(1.0, 0.1)]).expect("a three-point contour");
    assert!(!Contour::presets().contains(&contour), "the contour is no preset");
    let mut state = PresetState::<ContourKey>::new();
    let mut fixture = Fixture::new(move |ui| {
        let presets = Contour::presets();
        let rows = contour_source(&presets, &[], Some(counting_sampler));
        let _ = ContourField::new("Contour", Bind::bound(&mut contour), &rows, Bind::bound(&mut state)).sampler(Some(counting_sampler)).show(ui);
    });
    fixture.settle();
    assert!(!browser_open(&fixture), "the presets stay closed, so only the field's own thumbnail draws");
    assert!(CUSTOM_DRAWS.load(Ordering::SeqCst) > 0, "the closed field draws the custom contour's curve");
}
