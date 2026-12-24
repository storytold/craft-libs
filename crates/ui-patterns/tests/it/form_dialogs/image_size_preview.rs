//! The Image Size preview is an optional, bounded host picture beside the existing fields.

use craft_behavior::PixelSize;
use craft_ui::dialog::{DialogHost, DialogResult, dialog_id};
use craft_ui::patterns::form_dialogs::{HostedImageSize, ImageSize, ImageSizeResult, ImageSizeValues, PreviewState, Resample};
use craft_ui::runtime::env::RootEnv;
use craft_ui::runtime::focus::{DialogFocus, Initial};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, vec2};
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

#[trial]
fn image_size_preview_keeps_the_width_as_the_first_focus_stop() {
    for (initial, dialog_focus) in
        [(Initial::Keep, DialogFocus::FirstField), (Initial::FirstField, DialogFocus::FirstField), (Initial::FirstField, DialogFocus::Unfocused)]
    {
        let mut host = DialogHost::new();
        host.open(HostedImageSize::new(ImageSizeValues::new(PixelSize::new(400, 300)), move |values| {
            ImageSize::new(values).initial_focus(initial).preview(|_, _, _| PreviewState::Pending(None))
        }));
        let host = Rc::new(RefCell::new(host));
        let mut fixture = Fixture::new(move |ui| host.borrow_mut().run(ui));
        let mut root = RootEnv::default();
        root.dialog_focus = dialog_focus;
        fixture.root(root).room(vec2(1400.0, 1000.0)).settle();

        if initial == Initial::Keep || dialog_focus == DialogFocus::Unfocused {
            assert!(fixture.focused_stop().is_none(), "the unfocused policy opens without focus even with a preview");
            fixture.key(Key::Tab, Modifiers::NONE).idle(1);
        }
        let tree = fixture.tree();
        assert_eq!(tree.name_of(tree.focused_key()), Some("Width"), "the size fields take focus first");

        let preview = fixture.by_label("Preview").expect("the accessible preview");
        let width = fixture.by_label("Width").expect("the width field");
        let height = fixture.by_label("Height").expect("the height field");
        let resolution = fixture.by_label("Resolution").expect("the resolution field");
        let gear = fixture.by_label("Image Size options").expect("the options menu");

        fixture.key(Key::Tab, Modifiers::SHIFT).idle(1);
        assert_ne!(fixture.tree().focused_key(), width.node, "Shift+Tab wraps away from Width");
        fixture.key(Key::Tab, Modifiers::NONE).idle(1);
        assert_eq!(fixture.tree().focused_key(), width.node, "forward Tab returns to Width");

        let mut order = Vec::new();
        let mut wrapped = false;
        for _ in 0..32 {
            fixture.key(Key::Tab, Modifiers::NONE).idle(1);
            let focused = fixture.tree().focused_key();
            if focused == width.node {
                wrapped = true;
                break;
            }
            if [height.node, resolution.node, preview.node, gear.node].contains(&focused) {
                order.push(focused);
            }
        }
        assert!(wrapped, "the Tab cycle returns to Width");
        assert_eq!(order, [height.node, resolution.node, preview.node, gear.node], "dimensions precede the preview and options");
    }
}
