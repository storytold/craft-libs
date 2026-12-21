//! The Image Size preview is an optional, bounded host picture beside the existing fields.

use craft_behavior::PixelSize;
use craft_ui::dialog::{DialogHost, DialogResult, dialog_id};
use craft_ui::patterns::form_dialogs::{HostedImageSize, ImageSize, ImageSizeResult, ImageSizeValues, PreviewState, Resample};
use craft_ui::testing::{Fixture, trial};
use egui::vec2;
use serde_json::json;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

#[trial]
fn image_size_requests_a_bounded_preview_for_the_current_settings() {
    let opening = PixelSize::new(400, 300);
    let request = Arc::new(Mutex::new(None::<(ImageSizeResult, PixelSize)>));
    let recorded = Arc::clone(&request);
    let mut host = DialogHost::new();
    host.open(HostedImageSize::new(ImageSizeValues::new(opening), move |values| {
        let recorded = Arc::clone(&recorded);
        ImageSize::new(values).preview(move |_, current, limit| {
            *recorded.lock().expect("test callback lock") = Some((current.clone(), limit));
            PreviewState::Pending(None)
        })
    }));
    let host = Rc::new(RefCell::new(host));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(vec2(1400.0, 1000.0)).settle();

    let preview = fixture.by_label("Preview").expect("the picture well is accessible");
    let width = fixture.by_label("Width").expect("the existing width field");
    assert!(preview.rect.right() <= width.rect.left(), "the preview sits left of the fields: {:?} vs {:?}", preview.rect, width.rect);
    assert!(fixture.by_label("Zoom").is_none(), "the zoom controls are not shown away from the preview");
    let width_before_hover = width.rect;
    let at = preview.center();
    fixture.frame(vec![egui::Event::PointerMoved(at)]).settle();
    assert!(fixture.by_label("Zoom out").is_some(), "hover reveals the zoom controls");
    assert!(fixture.by_label("Zoom in").is_some(), "hover reveals the zoom controls");
    assert_eq!(fixture.by_label("Width").unwrap().rect, width_before_hover, "revealing zoom leaves the fields in place");

    let request = || request.lock().expect("test request lock").clone().expect("visible dialog has requested a picture");
    let (initial, limit) = request();
    assert_eq!(initial.size, opening);
    assert!(limit.width > 0 && limit.height > 0 && limit.width < opening.width && limit.height <= opening.height);

    let id = dialog_id(HostedImageSize::KEY);
    let ctx = fixture.ctx().clone();
    let field = |name, value| host.borrow_mut().set_json_field(&ctx, id, name, value).expect("valid dialog edit");
    field("constrain", json!(false));
    field("resolution", json!(144.0));
    field("width", json!(300_000.0));
    field("height", json!(150.0));
    field("resample", json!(Resample::NearestNeighbor));
    fixture.settle();
    let (edited, same_limit) = request();
    assert_eq!(edited.resample, Some(Resample::NearestNeighbor));
    assert_eq!(edited.size, PixelSize::new(300_000, 150));
    assert_eq!(edited.pixels_per_inch, 144.0);
    assert_eq!(same_limit, limit, "the render request does not grow with the output");

    let cancel = fixture.by_label("Cancel").expect("the existing Cancel button");
    fixture.click(&cancel).settle();
    assert!(matches!(host.borrow_mut().take::<HostedImageSize>(), Some(DialogResult::Cancel)));
}
