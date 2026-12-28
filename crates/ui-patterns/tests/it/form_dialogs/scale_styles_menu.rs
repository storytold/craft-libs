use craft_behavior::PixelSize;
use craft_ui::contract::{PopupKind, Role};
use craft_ui::dialog::{DialogHost, DialogResult, StackDialog as _};
use craft_ui::patterns::form_dialogs::{HostedImageSize, ImageSize, ImageSizeValues};
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, trial};
use serde_json::json;
use std::{cell::RefCell, rc::Rc};

#[trial]
fn image_size_options_toggle_scale_styles_with_dimensions_unlinked() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let id = host
        .borrow_mut()
        .open(HostedImageSize::new(ImageSizeValues::new(PixelSize::new(640, 480)), |values| ImageSize::new(values).bytes_per_pixel(3.0)));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(egui::vec2(900.0, 700.0)).idle(6);
    let ctx = fixture.ctx().clone();
    host.borrow_mut().set_json_field(&ctx, id, "constrain", json!(false)).unwrap();
    fixture.idle(2);
    assert!(fixture.by_label("Scale Styles").is_none(), "Scale Styles is in the options menu");
    let gear = fixture.by_label("Image Size options").expect("the Image Size options button");
    assert_eq!(fixture.tree().has_popup_of(gear.node), Some(PopupKind::Menu), "the options gear announces its menu");
    fixture.click(&gear).idle(3);
    let item = fixture.by_label("Scale Styles").expect("the checked menu row");
    assert!(fixture.by_role(Role::MENU_ITEM_CHECK_BOX).iter().any(|target| target.node == item.node));
    let fields = || host.borrow().get_by_id::<HostedImageSize>(id).unwrap().json_fields().unwrap();
    assert_eq!(fields()["scaleStyles"], json!(true));
    fixture.click(&item).idle(3);
    assert_eq!(fields()["scaleStyles"], json!(false), "the pointer turns Scale Styles off");
    let gear = fixture.by_label("Image Size options").expect("the Image Size options button");
    fixture.access(AccessActionKind::Focus, &gear).idle(2);
    fixture.key(egui::Key::Space, egui::Modifiers::NONE).idle(3);
    let item = fixture.by_label("Scale Styles").expect("the unchecked menu row");
    assert!(fixture.by_role(Role::MENU_ITEM_CHECK_BOX).iter().any(|target| target.node == item.node));
    assert_eq!(fields()["scaleStyles"], json!(false), "opening the menu does not toggle the row");
    fixture.key(egui::Key::ArrowDown, egui::Modifiers::NONE).idle(2);
    assert_eq!(fixture.tree().focused_key(), item.node, "Scale Styles has keyboard focus");
    fixture.key(egui::Key::Enter, egui::Modifiers::NONE).idle(3);
    assert_eq!(fields()["scaleStyles"], json!(true), "Enter toggles the focused row");
    assert_eq!(fields()["constrain"], json!(false), "the dimensions remain unlinked");
    let ok = fixture.by_label("OK").expect("the Image Size dialog is still open");
    fixture.click(&ok).idle(4);
    let result = host.borrow_mut().take::<HostedImageSize>().and_then(DialogResult::ok).expect("Image Size accepted the choice");
    assert!(result.scale_styles);
}
