//! `PictureFillEditor`: what two rows report in one pass.

use std::cell::RefCell;
use std::rc::Rc;

use craft_draw::ui::picture_fill::{PictureFill, PictureFillEditor, PictureMode, TileAlignment, TileMirror};
use craft_ui::contract::{Bind, Role};
use craft_ui::testing::focus::{AccessActionKind, access_request_on};
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers};

/// A check box clicked in the pass in which a typed offset is canceled stays, and the offset is the one from before the
/// typing.
#[trial]
fn a_check_box_clicked_while_an_offset_is_canceled_stays() {
    let mut start = PictureFill::new("Picture 1");
    start.mode = PictureMode::tile([1.234_56, 0.0], [100.0; 2], TileAlignment::TopLeft, TileMirror::None);
    let held = Rc::new(RefCell::new(start.clone()));
    let value = Rc::clone(&held);
    let mut fixture = Fixture::new(move |ui| {
        let given = value.borrow().clone();
        let out = PictureFillEditor::new("Picture", Bind::given(given)).show(ui);
        for event in out.events.iter() {
            event.apply(&mut *value.borrow_mut());
        }
    });
    fixture.settle();
    let offset = fixture.by_role(Role::SPIN_BUTTON).into_iter().find(|field| fixture.tree().name_of(field.node) == Some("Offset X"));
    fixture.click(&offset.expect("the Offset X field")).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("7").settle();
    assert_ne!(*held.borrow(), start, "the typed offset applies");

    let rotate = fixture.by_role(Role::CHECK_BOX).into_iter().find(|check| fixture.tree().name_of(check.node) == Some("Rotate with shape"));
    let click = access_request_on(AccessActionKind::Click, &rotate.expect("the Rotate with shape check box"));
    fixture.frame(vec![click, key_press(Key::Escape, Modifiers::NONE)]).settle();
    start.rotate_with_shape = false;
    assert_eq!(*held.borrow(), start, "the offset is back and the check box is off");
}
