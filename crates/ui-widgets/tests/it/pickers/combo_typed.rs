//! What the field shows and commits around a pick, and keys that arrive together (review of #11178 by MaxFairwinds).

use craft_behavior::EditPolicy;
use craft_ui::contract::{Bind, Entry, Role, Show as _};
use craft_ui::pickers::ComboBox;
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, input::key_press, trial};
use egui::{Event, Key, Modifiers, Pos2};
use std::{cell::RefCell, rc::Rc};

/// A focused font size field over `value`; the app stores `app` of each committed text.
fn sizes(value: &Rc<RefCell<String>>, policy: EditPolicy, app: fn(String) -> String) -> Fixture {
    let bound = value.clone();
    let options = ["48", "12", "10"].map(|size| Entry::new(size.to_owned(), size));
    let mut fixture = Fixture::new(move |ui| {
        let mut text = bound.borrow().clone();
        ComboBox::new("Font Size", Bind::bound(&mut text).policy(policy), &options).show(ui);
        if text != *bound.borrow() {
            *bound.borrow_mut() = app(text);
        }
    });
    fixture.settle().key(Key::Tab, Modifiers::NONE).key(Key::A, Modifiers::COMMAND);
    fixture
}

fn shown(fixture: &Fixture) -> String {
    let field = fixture.by_label("Font Size").expect("the field");
    fixture.tree().value_of(field.node).unwrap_or_default().to_owned()
}

#[trial]
fn a_pick_shows_what_the_app_made_of_it() {
    let value = Rc::new(RefCell::new("48 pt".to_owned()));
    let mut fixture = sizes(&value, EditPolicy::OnCommit, |text| format!("{text} pt"));
    fixture.type_text("1").settle().key(Key::ArrowDown, Modifiers::NONE).settle().key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!((value.borrow().as_str(), shown(&fixture).as_str()), ("12 pt", "12 pt"));
}

#[trial]
fn a_pick_the_app_refuses_shows_the_value() {
    let value = Rc::new(RefCell::new("48".to_owned()));
    let mut fixture = sizes(&value, EditPolicy::OnCommit, |_| "48".to_owned());
    fixture.type_text("1").settle().key(Key::ArrowDown, Modifiers::NONE).settle().key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!((value.borrow().as_str(), shown(&fixture).as_str()), ("48", "48"));
}

#[trial]
fn escape_after_a_pick_keeps_the_pick() {
    let value = Rc::new(RefCell::new("48".to_owned()));
    let mut fixture = sizes(&value, EditPolicy::WriteThrough, |text| text);
    fixture.type_text("1").settle().key(Key::ArrowDown, Modifiers::NONE).settle().key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(value.borrow().as_str(), "12");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!((value.borrow().as_str(), shown(&fixture).as_str()), ("12", "12"));
}

#[trial]
fn text_and_enter_in_one_frame_commit_in_an_open_list() {
    let value = Rc::new(RefCell::new("12".to_owned()));
    let mut fixture = sizes(&value, EditPolicy::OnCommit, |text| text);
    fixture.key(Key::ArrowDown, Modifiers::ALT).settle();
    fixture.frame(vec![Event::Text("4".to_owned()), key_press(Key::Enter, Modifiers::NONE)]).settle();
    assert_eq!((value.borrow().as_str(), shown(&fixture).as_str()), ("4", "4"));
}

#[trial]
fn ctrl_tab_leaves_the_typed_text() {
    let value = Rc::new(RefCell::new("12".to_owned()));
    let mut fixture = sizes(&value, EditPolicy::OnCommit, |text| text);
    fixture.type_text("4").settle().key(Key::Tab, Modifiers::CTRL).settle();
    assert_eq!(shown(&fixture), "4");
}

#[trial]
fn a_row_left_again_is_not_active() {
    let value = Rc::new(RefCell::new("48".to_owned()));
    let mut fixture = sizes(&value, EditPolicy::OnCommit, |text| text);
    fixture.type_text("1").settle().key(Key::ArrowDown, Modifiers::NONE).settle().key(Key::Backspace, Modifiers::NONE).settle();
    assert_eq!(shown(&fixture), "1");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(value.borrow().as_str(), "1", "the text typed over the row");

    let value = Rc::new(RefCell::new("48".to_owned()));
    let mut fixture = sizes(&value, EditPolicy::OnCommit, |text| text);
    fixture.type_text("1").settle();
    let row = fixture.by_label("12").expect("the row").center();
    let list = fixture.by_role(Role::LIST_BOX)[0].rect;
    fixture.frame(vec![moved(row)]).settle();
    fixture.frame(vec![moved(Pos2::new(list.max.x + 60.0, list.max.y + 60.0))]).settle();
    assert_eq!(shown(&fixture), "1");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(value.borrow().as_str(), "1", "the text, with the pointer off the list");
}
