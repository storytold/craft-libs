//! Opt-in Reduce Noise stays local to Preserve Details in the hosted Image Size form.

use craft_behavior::PixelSize;
use craft_ui::contract::{Bind, Role};
use craft_ui::dialog::{DialogHost, DialogId, DialogResult};
use craft_ui::patterns::form_dialogs::{CanvasSize, CanvasSizeValues, HostedCanvasSize, HostedImageSize, ImageSize, ImageSizeValues, Resample};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, vec2};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::rc::Rc;

fn build_image(values: Bind<'_, ImageSizeValues>) -> ImageSize<'_> {
    ImageSize::new(values)
}

fn build_canvas(values: Bind<'_, CanvasSizeValues>) -> CanvasSize<'_> {
    CanvasSize::new(values)
}

fn host(values: ImageSizeValues) -> (Rc<RefCell<DialogHost>>, DialogId, Fixture) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let id = host.borrow_mut().open(HostedImageSize::new(values, build_image));
    let shown = host.clone();
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(vec2(1400.0, 1000.0)).settle();
    (host, id, fixture)
}

fn fields(host: &Rc<RefCell<DialogHost>>, id: DialogId) -> Value {
    host.borrow().open_dialogs().into_iter().find(|open| open.id == id).and_then(|open| open.fields).expect("the dialog's fields")
}

#[trial]
fn reduce_noise_is_opt_in_and_follows_resample_and_method() {
    let values = ImageSizeValues::new(PixelSize::new(160, 100)).method(Resample::PreserveDetails).noise_reduction(0);
    let (host, id, mut fixture) = host(values);
    assert_eq!(fields(&host, id)["noise"], 0);
    for method in Resample::ALL {
        host.borrow_mut().set_json_field(fixture.ctx(), id, "resample", json!(method)).unwrap();
        fixture.settle();
        let applicable = method == Resample::PreserveDetails;
        assert_eq!(fixture.by_label("Reduce Noise").is_some(), applicable, "{method:?}");
        assert_eq!(fields(&host, id).get("noise").is_some(), applicable, "{method:?}");
        if !applicable {
            let before = fields(&host, id);
            assert!(host.borrow_mut().set_json_field(fixture.ctx(), id, "noise", json!(3)).is_err());
            assert_eq!(fields(&host, id), before, "an inactive method refuses without changing the form");
        }
    }
    host.borrow_mut().set_json_field(fixture.ctx(), id, "resample", json!(Resample::PreserveDetails)).unwrap();
    host.borrow_mut().set_json_field(fixture.ctx(), id, "noise", json!(67.0)).unwrap();
    for refused in [json!(67.5), json!(101), json!(-1)] {
        assert!(host.borrow_mut().set_json_field(fixture.ctx(), id, "noise", refused).is_err());
    }
    host.borrow_mut().set_json_field(fixture.ctx(), id, "resample", Value::Null).unwrap();
    fixture.settle();
    assert!(fixture.by_label("Reduce Noise").is_none());
    assert!(fields(&host, id).get("noise").is_none());
    assert!(host.borrow_mut().set_json_field(fixture.ctx(), id, "noise", json!(3)).is_err());
    host.borrow_mut().set_json_field(fixture.ctx(), id, "resample", json!(Resample::PreserveDetails)).unwrap();
    fixture.settle();
    assert_eq!(fields(&host, id)["noise"], 67, "hiding the row retains its draft");
}

#[trial]
fn existing_image_and_canvas_callers_do_not_acquire_a_noise_field() {
    let values = ImageSizeValues::new(PixelSize::new(160, 100)).method(Resample::PreserveDetails);
    let (host, id, mut fixture) = host(values);
    let before = fields(&host, id);
    assert!(before.get("noise").is_none());
    assert!(fixture.by_label("Reduce Noise").is_none());
    assert!(host.borrow_mut().set_json_field(fixture.ctx(), id, "noise", json!(0)).is_err());
    assert_eq!(fields(&host, id), before);
    assert!(host.borrow_mut().confirm::<HostedImageSize>(fixture.ctx()));
    assert_eq!(host.borrow_mut().take::<HostedImageSize>().and_then(DialogResult::ok).unwrap().noise, None);
    let canvas = host.borrow_mut().open(HostedCanvasSize::new(CanvasSizeValues::new(PixelSize::new(160, 100)), build_canvas));
    fixture.settle();
    assert!(fields(&host, canvas).get("noise").is_none());
    assert!(fixture.by_label("Reduce Noise").is_none());
    assert!(host.borrow_mut().set_json_field(fixture.ctx(), canvas, "noise", json!(0)).is_err());
}

#[trial]
fn noise_automation_validates_integers_atomically_and_returns_only_applicable_values() {
    for method in [Some(Resample::PreserveDetails), Some(Resample::Bilinear), None] {
        let values = ImageSizeValues::new(PixelSize::new(160, 100)).method(Resample::PreserveDetails).noise_reduction(0);
        let (host, id, fixture) = host(values);
        for invalid in [json!(-1), json!(101), json!(3.5), json!("50"), Value::Null, json!(true)] {
            let before = fields(&host, id);
            assert!(host.borrow_mut().set_json_field(fixture.ctx(), id, "noise", invalid).is_err());
            assert_eq!(fields(&host, id), before);
        }
        for valid in [0, 50, 100] {
            host.borrow_mut().set_json_field(fixture.ctx(), id, "noise", json!(valid)).unwrap();
            assert_eq!(fields(&host, id)["noise"], valid);
        }
        host.borrow_mut().set_json_field(fixture.ctx(), id, "resample", json!(method)).unwrap();
        assert!(host.borrow_mut().confirm::<HostedImageSize>(fixture.ctx()));
        let result = host.borrow_mut().take::<HostedImageSize>().and_then(DialogResult::ok).unwrap();
        assert_eq!(result.noise, (method == Some(Resample::PreserveDetails)).then_some(100));
    }
}

#[trial]
fn typed_noise_clamps_to_whole_percent_ends() {
    let values = ImageSizeValues::new(PixelSize::new(160, 100)).method(Resample::PreserveDetails).noise_reduction(0);
    let (host, id, mut fixture) = host(values);
    for (typed, expected) in [("101", 100), ("-1", 0), ("53", 53)] {
        let field = fixture
            .by_role(Role::SPIN_BUTTON)
            .into_iter()
            .find(|field| fixture.tree().name_of(field.node) == Some("Reduce Noise"))
            .expect("the numeric child");
        fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text(typed).key(Key::Tab, Modifiers::NONE).settle();
        assert_eq!(fields(&host, id)["noise"], expected);
    }
}

#[trial]
fn noise_zero_default_and_typed_percent_reach_the_real_ok_action() {
    for percent in [None, Some("0"), Some("53"), Some("100")] {
        let values = ImageSizeValues::new(PixelSize::new(160, 100)).method(Resample::PreserveDetails).noise_reduction(0);
        let (host, id, mut fixture) = host(values);
        if let Some(typed) = percent {
            let field = fixture
                .by_role(Role::SPIN_BUTTON)
                .into_iter()
                .find(|field| fixture.tree().name_of(field.node) == Some("Reduce Noise"))
                .expect("the numeric child");
            fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text(typed).key(Key::Tab, Modifiers::NONE).settle();
        }
        let expected = percent.map_or(0, |typed| typed.parse::<u8>().unwrap());
        assert_eq!(fields(&host, id)["noise"], expected);
        let ok = fixture.by_label("OK").expect("the normal dialog action");
        fixture.click(&ok).settle();
        let result = host.borrow_mut().take::<HostedImageSize>().and_then(DialogResult::ok).expect("the actual OK action returns its current values");
        assert_eq!(result.noise, Some(expected));
        assert_eq!(result.resample, Some(Resample::PreserveDetails));
        assert!(!host.borrow().is_open::<HostedImageSize>());
    }
}

#[trial]
fn refused_host_batch_restores_the_whole_form_including_hidden_noise() {
    for original_method in [Some(Resample::Automatic), None] {
        let values = ImageSizeValues::new(PixelSize::new(160, 100)).noise_reduction(10);
        let (host, id, mut fixture) = host(values);
        host.borrow_mut().set_json_field(fixture.ctx(), id, "resample", json!(original_method)).unwrap();
        let before = fields(&host, id);
        assert!(before.get("noise").is_none(), "the opening draft is deliberately absent from JSON");
        let changes = [
            ("resample".to_owned(), json!(Resample::PreserveDetails)),
            ("noise".to_owned(), json!(50)),
            ("width".to_owned(), json!(320)),
            ("unit".to_owned(), json!("centimetres")),
            ("unknown".to_owned(), json!(true)),
        ];
        assert!(host.borrow_mut().set_json_fields(fixture.ctx(), id, &changes).is_err());
        fixture.settle();
        assert_eq!(fields(&host, id), before, "all visible sizing and method fields roll back");
        host.borrow_mut().set_json_field(fixture.ctx(), id, "resample", json!(Resample::PreserveDetails)).unwrap();
        fixture.settle();
        assert_eq!(fields(&host, id)["noise"], 10, "the inactive pre-batch draft also rolls back");
        let resample = fixture.by_label("Resample").expect("the Resample checkbox");
        fixture.click(&resample).settle();
        assert_eq!(fields(&host, id)["unit"], "inches", "the refused unit must not become the last physical unit");
    }
}

#[trial]
fn accepted_host_batch_retains_noise_and_inactive_json_stays_omitted() {
    let values = ImageSizeValues::new(PixelSize::new(160, 100)).noise_reduction(10);
    let (host, id, mut fixture) = host(values);
    let changes = [("resample".to_owned(), json!(Resample::PreserveDetails)), ("noise".to_owned(), json!(50))];
    host.borrow_mut().set_json_fields(fixture.ctx(), id, &changes).unwrap();
    fixture.settle();
    assert_eq!(fields(&host, id)["noise"], 50);
    host.borrow_mut().set_json_field(fixture.ctx(), id, "resample", Value::Null).unwrap();
    fixture.settle();
    assert!(fields(&host, id).get("noise").is_none());
    host.borrow_mut().set_json_field(fixture.ctx(), id, "resample", json!(Resample::PreserveDetails)).unwrap();
    fixture.settle();
    assert_eq!(fields(&host, id)["noise"], 50, "the successful draft is retained across Resample off");
    assert!(host.borrow_mut().confirm::<HostedImageSize>(fixture.ctx()));
    assert_eq!(host.borrow_mut().take::<HostedImageSize>().and_then(DialogResult::ok).unwrap().noise, Some(50));
}

fn batch_with_independent_unit_change(first: &str, second: &str, update_at: usize, expected: &str) {
    use craft_ui::runtime::env::UnitKind;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let values = ImageSizeValues::new(PixelSize::new(160, 100));
    let independent = values.clone();
    let update = Arc::new(AtomicUsize::new(0));
    let pending = update.clone();
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let id = host.borrow_mut().open(HostedImageSize::new(values, move |bind| {
        // The setter builds the dialog before applying each field. Select which callback
        // changes the shared preference, without depending on frame timing.
        if pending.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1)) == Ok(1) {
            let _ = independent.clone().physical_unit(UnitKind::Points);
        }
        ImageSize::new(bind)
    }));
    let shown = host.clone();
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(vec2(1400.0, 1000.0)).settle();
    update.store(update_at, Ordering::Relaxed);
    let changes = [("unit".to_owned(), json!(first)), (second.to_owned(), json!("pixels"))];
    let result = host.borrow_mut().set_json_fields(fixture.ctx(), id, &changes);
    assert_eq!(result.is_ok(), second == "unit", "{result:?}");
    assert_eq!(update.load(Ordering::Relaxed), 0);
    fixture.settle();
    let resample = fixture.by_label("Resample").expect("the Resample checkbox");
    fixture.click(&resample).settle();
    assert_eq!(fields(&host, id)["unit"], expected);
}

#[trial]
fn refused_batch_preserves_a_physical_unit_set_by_an_independent_clone() {
    batch_with_independent_unit_change("centimetres", "unknown", 1, "points");
}

#[trial]
fn accepted_batch_keeps_a_newer_independent_physical_unit() {
    batch_with_independent_unit_change("centimetres", "unit", 2, "points");
}

#[trial]
fn accepted_batch_can_reselect_the_opening_physical_unit() {
    batch_with_independent_unit_change("inches", "unit", 1, "inches");
}
