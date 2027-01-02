//! photocraft#19862: Image Size's Width, Height and Resolution refuse a typed letter that no unit spells, as the
//! reference application does, and keep taking digits and unit text. Canvas Size keeps taking every character. An Image
//! Size field that is left empty keeps its size.

use craft_behavior::PixelSize;
use craft_ui::dialog::{DialogHost, DialogResult};
use craft_ui::patterns::form_dialogs::{
    CanvasSize, CanvasSizeValues, HostedCanvasSize, HostedImageSize, ImageSize, ImageSizeResult, ImageSizeValues,
};
use craft_ui::runtime::env::UnitKind;
use craft_ui::testing::focus::{AccessActionKind, access_request_on};
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, vec2};
use std::cell::RefCell;
use std::rc::Rc;

const SIZE: PixelSize = PixelSize::new(1200, 900);

fn open_fixture(host: &Rc<RefCell<DialogHost>>) -> Fixture {
    let host = Rc::clone(host);
    let mut fixture = Fixture::new(move |ui| host.borrow_mut().run(ui));
    fixture.room(vec2(1400.0, 1000.0)).idle(10);
    fixture
}

fn image_host() -> Rc<RefCell<DialogHost>> {
    let mut host = DialogHost::new();
    #[allow(clippy::redundant_closure, reason = "the builder must be generic over the bind's lifetime")]
    let dialog = HostedImageSize::new(ImageSizeValues::new(SIZE).pixels_per_inch(100.0).unit(UnitKind::Pixels), |values| ImageSize::new(values));
    host.open(dialog);
    Rc::new(RefCell::new(host))
}

/// Clicks into the field named `name`, selects its text and types `typed`.
fn type_over(fixture: &mut Fixture, name: &str, typed: &str) {
    let field = fixture.by_label(name).expect("the number field");
    fixture.click(&field).idle(2);
    fixture.key(Key::A, Modifiers::COMMAND).type_text(typed).idle(2);
}

fn painted(fixture: &Fixture, c: char) -> bool {
    fixture.texts().iter().any(|run| run.text.contains(c))
}

fn confirm(fixture: &mut Fixture, host: &Rc<RefCell<DialogHost>>) -> ImageSizeResult {
    fixture.key(Key::Tab, Modifiers::NONE).idle(3);
    let ok = fixture.by_label("OK").expect("the confirmation");
    fixture.access(AccessActionKind::Click, &ok).idle(4);
    host.borrow_mut().take::<HostedImageSize>().and_then(DialogResult::ok).expect("Image Size answers")
}

#[trial]
fn image_size_fields_refuse_a_letter_no_unit_spells() {
    for name in ["Width", "Height", "Resolution"] {
        let host = image_host();
        let mut fixture = open_fixture(&host);
        type_over(&mut fixture, name, "q");
        assert!(!painted(&fixture, 'q'), "no q in {name}");
    }

    let host = image_host();
    let mut fixture = open_fixture(&host);
    type_over(&mut fixture, "Width", "6q00");
    assert_eq!(confirm(&mut fixture, &host).size.width, 600, "6q00 in Width reads 600");

    let host = image_host();
    let mut fixture = open_fixture(&host);
    type_over(&mut fixture, "Resolution", "1q50");
    assert_eq!(confirm(&mut fixture, &host).pixels_per_inch, 150.0, "1q50 in Resolution reads 150");

    // Unit text the field reads still types.
    let host = image_host();
    let mut fixture = open_fixture(&host);
    type_over(&mut fixture, "Width", "600 px");
    assert!(fixture.texts().iter().any(|run| run.text.contains("600 px")), "the unit text stays in the field");
    assert_eq!(confirm(&mut fixture, &host).size.width, 600, "600 px in Width reads 600");
}

/// A linked Width whose text is deleted puts back both sides from before the typing, when the sides were not in the
/// opening proportions.
#[trial]
fn a_linked_width_left_empty_puts_both_sides_back() {
    let host = image_host();
    let mut fixture = open_fixture(&host);
    let link = fixture.by_label("Maintain aspect ratio").expect("the link between the sides");
    fixture.click(&link).idle(2);
    type_over(&mut fixture, "Height", "100");
    fixture.key(Key::Tab, Modifiers::NONE).idle(3);
    let link = fixture.by_label("Maintain aspect ratio").expect("the link between the sides");
    fixture.click(&link).idle(2);
    type_over(&mut fixture, "Width", "600");
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.frame([Key::Backspace, Key::Tab].map(|key| key_press(key, Modifiers::NONE)).to_vec()).idle(3);
    let result = confirm(&mut fixture, &host);
    assert!(result.linked, "the sides are linked again");
    assert_eq!(result.size, PixelSize::new(1200, 100), "the sides from before the typing are back");
}

/// A linked Width that is set in the frame in which Height is left empty keeps its height, also where that height is the
/// typed one.
#[trial]
fn a_linked_width_set_while_the_height_ends_empty_keeps_its_height() {
    let host = image_host();
    let mut fixture = open_fixture(&host);
    // 452 pixels of height make a width of 603, and a width of 602 makes the same height.
    type_over(&mut fixture, "Height", "452");
    fixture.key(Key::A, Modifiers::COMMAND);
    let [width, height] = ["Width", "Height"].map(|label| fixture.by_label(label).expect("the number field"));
    let mut events = vec![access_request_on(AccessActionKind::SetValue(602.0), &width), access_request_on(AccessActionKind::Focus, &height)];
    events.extend([Key::Backspace, Key::Tab].map(|key| key_press(key, Modifiers::NONE)));
    fixture.frame(events).idle(3);
    assert_eq!(confirm(&mut fixture, &host).size, PixelSize::new(602, 452));
}

/// Resample turned off while a typed width is open keeps the pixels of the document when the width is left empty, also
/// after an earlier edit had changed them.
#[trial]
fn a_width_left_empty_after_resample_is_turned_off_keeps_the_pixels_of_the_document() {
    let mut host = DialogHost::new();
    #[allow(clippy::redundant_closure, reason = "the builder must be generic over the bind's lifetime")]
    let dialog = HostedImageSize::new(ImageSizeValues::new(SIZE).pixels_per_inch(100.0).unit(UnitKind::Inches), |values| ImageSize::new(values));
    host.open(dialog);
    let host = Rc::new(RefCell::new(host));
    let mut fixture = open_fixture(&host);
    type_over(&mut fixture, "Width", "6");
    fixture.key(Key::Tab, Modifiers::NONE).idle(3);
    // 12 inches make the 1200 pixels of the document again.
    type_over(&mut fixture, "Width", "12");
    let [resample, width] = ["Resample", "Width"].map(|label| fixture.by_label(label).expect("the control"));
    fixture.frame(vec![access_request_on(AccessActionKind::Click, &resample), access_request_on(AccessActionKind::Focus, &width)]).idle(3);
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.frame([Key::Backspace, Key::Tab].map(|key| key_press(key, Modifiers::NONE)).to_vec()).idle(3);
    let result = confirm(&mut fixture, &host);
    assert_eq!((result.resample, result.size), (None, SIZE));
}

/// Canvas Size was not measured: it keeps taking every character.
#[trial]
fn canvas_size_keeps_taking_letters() {
    let mut host = DialogHost::new();
    #[allow(clippy::redundant_closure, reason = "the builder must be generic over the bind's lifetime")]
    let dialog = HostedCanvasSize::new(CanvasSizeValues::new(SIZE), |values| CanvasSize::new(values));
    host.open(dialog);
    let host = Rc::new(RefCell::new(host));
    let mut fixture = open_fixture(&host);
    type_over(&mut fixture, "Width", "q");
    assert!(painted(&fixture, 'q'), "Canvas Size Width still shows a typed q");
}
