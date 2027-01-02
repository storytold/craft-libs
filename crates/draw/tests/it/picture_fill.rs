//! `PictureFillEditor`: what two rows report in one pass.

use std::cell::RefCell;
use std::rc::Rc;

use craft_draw::ui::picture_fill::{PictureFill, PictureFillEditor, PictureMode, TileAlignment, TileMirror};
use craft_ui::contract::{Bind, Role};
use craft_ui::testing::focus::{AccessActionKind, access_request_on};
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, trial};
use egui::{Event, Key, Modifiers};

/// Shows the editor over `start` and types 7 into the field named `offset`.
fn typed_offset(start: &PictureFill, offset: &str) -> (Fixture, Rc<RefCell<PictureFill>>) {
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
    let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().find(|field| fixture.tree().name_of(field.node) == Some(offset));
    fixture.click(&field.expect("the offset field")).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("7").settle();
    assert_ne!(*held.borrow(), *start, "the typed offset applies");
    (fixture, held)
}

/// A click on the check box named `name`.
fn click_on(fixture: &Fixture, name: &str) -> Event {
    let check = fixture.by_role(Role::CHECK_BOX).into_iter().find(|check| fixture.tree().name_of(check.node) == Some(name));
    access_request_on(AccessActionKind::Click, &check.expect("the check box"))
}

/// A check box clicked in the pass in which a typed offset is canceled stays, and the offset is the one from before the
/// typing.
#[trial]
fn a_check_box_clicked_while_an_offset_is_canceled_stays() {
    let mut start = PictureFill::new("Picture 1");
    start.mode = PictureMode::tile([1.234_56, 0.0], [100.0; 2], TileAlignment::TopLeft, TileMirror::None);
    let (mut fixture, held) = typed_offset(&start, "Offset X");
    let click = click_on(&fixture, "Rotate with shape");
    fixture.frame(vec![click, key_press(Key::Escape, Modifiers::NONE)]).settle();
    start.rotate_with_shape = false;
    assert_eq!(*held.borrow(), start, "the offset is back and the check box is off");
}

/// A picture that is tiled in the pass in which a typed offset is canceled has the offset from before the typing when
/// it is stretched again.
#[trial]
fn a_mode_switched_while_an_offset_is_canceled_keeps_the_offset_from_before() {
    let mut start = PictureFill::new("Picture 1");
    start.mode = PictureMode::stretch([1.234_56, 0.0, 0.0, 0.0]);
    let (mut fixture, held) = typed_offset(&start, "Offset left");
    let click = click_on(&fixture, "Tile picture as texture");
    fixture.frame(vec![click, key_press(Key::Escape, Modifiers::NONE)]).settle();
    let tiled = PictureMode::tile([0.0; 2], [100.0; 2], TileAlignment::default(), TileMirror::default());
    assert_eq!(held.borrow().mode, tiled, "the picture is tiled");
    let click = click_on(&fixture, "Tile picture as texture");
    fixture.frame(vec![click]).settle();
    assert_eq!(*held.borrow(), start);
}
