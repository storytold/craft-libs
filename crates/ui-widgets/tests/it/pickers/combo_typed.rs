//! What the field shows and commits around a pick, and keys that arrive together (review of #11178 by MaxFairwinds).

use craft_behavior::EditPolicy;
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, Entry, Role, Show as _};
use craft_ui::pickers::ComboBox;
use craft_ui::runtime::focus::{self, FocusTarget};
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::{Fixture, input::key_press, trial};
use egui::{Event, Key, Modifiers, Pos2};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

/// A focused font size field over `value`; the app stores `app` of each committed text.
fn sizes(value: &Rc<RefCell<String>>, policy: EditPolicy, app: fn(String) -> String) -> Fixture {
    let bound = value.clone();
    let options = ["48", "12", "10"].map(|size| Entry::new(size.to_owned(), size));
    let mut fixture = Fixture::new(move |ui| {
        let mut text = bound.borrow().clone();
        ComboBox::new("Font Size", Bind::bound(&mut text).policy(policy), &options).show(ui);
        Button::new("After").show(ui);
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

/// An edit of the text filters the list again, so an Enter or a Tab with it in one frame does what it does a frame later:
/// Enter commits the text the edit leaves, or picks the value's row when that is nothing, and Tab picks the first match.
#[trial]
fn an_edit_and_enter_or_tab_in_one_frame_act_as_in_two() {
    let command = |key| vec![key_press(key, Modifiers::COMMAND)];
    let picked = |size: &'static str| (size, size);
    // The edit, and the value and the shown text after Enter and after Tab.
    let edits = [
        ("Backspace", vec![key_press(Key::Backspace, Modifiers::NONE)], picked("1"), picked("12")),
        ("Delete", [command(Key::A), vec![key_press(Key::Delete, Modifiers::NONE)]].concat(), picked("48"), picked("48")),
        ("Ctrl+U", vec![key_press(Key::U, Modifiers::CTRL)], picked("48"), picked("48")),
        ("Cut", [command(Key::A), vec![Event::Cut]].concat(), picked("48"), picked("48")),
        // No row matches: the list closes, and Tab leaves the field, which commits its text.
        ("Paste", [command(Key::A), vec![Event::Paste("7".to_owned())]].concat(), picked("7"), picked("7")),
        ("Undo", command(Key::Z), picked("48"), picked("48")),
        ("Input method", vec![Event::Ime(egui::ImeEvent::Commit("7".to_owned()))], picked("127"), picked("127")),
    ];
    for (name, edit, entered, tabbed) in edits {
        for (key, left) in [(Key::Enter, entered), (Key::Tab, tabbed)] {
            for together in [true, false] {
                let value = Rc::new(RefCell::new("48".to_owned()));
                let mut fixture = sizes(&value, EditPolicy::OnCommit, |text| text);
                fixture.type_text("1").settle().key(Key::ArrowDown, Modifiers::NONE).settle();
                assert_eq!(shown(&fixture), "12", "{name}");
                let press = vec![key_press(key, Modifiers::NONE)];
                if together {
                    fixture.frame([edit.clone(), press].concat()).settle();
                } else {
                    fixture.frame(edit.clone()).settle().frame(press).settle();
                }
                let case = format!("{name}, {key:?}, in one frame: {together}");
                assert_eq!((value.borrow().as_str(), shown(&fixture).as_str()), left, "{case}");
                assert!(fixture.by_role(Role::LIST_BOX).is_empty(), "{case}: the list closes");
            }
        }
    }
}

/// An Enter or a Tab that waits for the list is for the field and the edit target it was pressed in: when the app shows
/// another object in the field, or moves the focus, before the key is read, it accepts nothing there.
#[trial]
fn a_waiting_enter_or_tab_does_not_cross_to_another_target() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Switch {
        /// The app shows the second object in the frame of the keys.
        TargetInFrame,
        /// The app shows the second object in the next frame.
        TargetAfter,
        /// The app moves the focus to the second field after the frame of the keys.
        Focus,
        /// A click on the second field follows the keys in their frame.
        Click,
    }
    // The typed text, with a row made active before the keys or not, and the key before the Enter or the Tab.
    let starts = [("9", false, Key::ArrowDown), ("1", true, Key::Backspace)];
    let accepts: [&[(Key, Modifiers)]; 4] = [
        &[(Key::Enter, Modifiers::NONE)],
        &[(Key::Tab, Modifiers::NONE)],
        &[(Key::Enter, Modifiers::NONE), (Key::Enter, Modifiers::NONE)],
        &[(Key::Enter, Modifiers::COMMAND)],
    ];
    for (typed, led, before) in starts {
        // With Cmd, Enter is no key of the list: it waits after a list key and not after an edit.
        for keys in accepts.into_iter().filter(|keys| !led || keys[0].1.is_none()) {
            for switch in [Switch::TargetInFrame, Switch::TargetAfter, Switch::Focus, Switch::Click] {
                let case = format!("{typed:?}, {before:?} and {keys:?}, {switch:?}");
                let target = Rc::new(Cell::new(0));
                // The value of each object, and the commits and submits of the second one.
                let seen = Rc::new(RefCell::new((["48".to_owned(), "10".to_owned()], 0)));
                let other = Rc::new(Cell::new(egui::Id::NULL));
                let (shown_target, app, other_id) = (target.clone(), seen.clone(), other.clone());
                let options = ["48", "12", "10", "96"].map(|size| Entry::new(size.to_owned(), size).enabled(size != "96"));
                let mut fixture = Fixture::new(move |ui| {
                    let mut seen = app.borrow_mut();
                    for (name, object) in [("Other", 1), ("Font Size", shown_target.get())] {
                        let field = ComboBox::new(name, Bind::given(seen.0[object].clone()), &options).edit_target(object);
                        let out = ui.push_id(name, |ui| field.show(ui)).inner;
                        if name == "Other" {
                            other_id.set(out.edit.response.id);
                        }
                        let committed = out.edit.events.committed().cloned();
                        if object == 1 {
                            seen.1 += u32::from(committed.is_some() || out.edit.submitted);
                        }
                        if let Some(value) = committed {
                            seen.0[object] = value;
                        }
                    }
                });
                fixture.settle();
                let (field, second) = (fixture.by_label("Font Size").expect("the field"), fixture.by_label("Other").expect("the second"));
                fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text(typed).settle();
                if led {
                    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
                }
                if switch == Switch::TargetInFrame {
                    target.set(1);
                }
                let mut events = vec![key_press(before, Modifiers::NONE)];
                events.extend(keys.iter().map(|(key, modifiers)| key_press(*key, *modifiers)));
                if switch == Switch::Click {
                    events.extend([moved(second.center()), press(second.center()), release(second.center())]);
                }
                fixture.frame(events);
                match switch {
                    Switch::TargetInFrame | Switch::Click => {}
                    Switch::TargetAfter => target.set(1),
                    Switch::Focus => assert!(focus::request(fixture.ctx(), FocusTarget::Id(other.get())), "{case}"),
                }
                fixture.settle();
                // The first field commits its text as the focus leaves it.
                let moves = matches!(switch, Switch::Focus | Switch::Click);
                let first = if moves { typed } else { "48" };
                assert_eq!(*seen.borrow(), ([first.to_owned(), "10".to_owned()], 0), "{case}");
                if moves {
                    assert_eq!(fixture.focused_stop().map(|(id, _)| id), Some(other.get()), "{case}: the key moves no focus");
                }
            }
        }
    }
}

/// The pointer leaving a row takes effect before an Enter in the very next frame.
#[trial]
fn enter_right_after_the_pointer_left_commits_the_text() {
    let value = Rc::new(RefCell::new("48".to_owned()));
    let mut fixture = sizes(&value, EditPolicy::OnCommit, |text| text);
    fixture.type_text("1").settle();
    let row = fixture.by_label("12").expect("the row").center();
    let list = fixture.by_role(Role::LIST_BOX)[0].rect;
    fixture.frame(vec![moved(row)]).settle();
    fixture.frame(vec![moved(Pos2::new(list.max.x + 60.0, list.max.y + 60.0))]);
    fixture.frame(vec![key_press(Key::Enter, Modifiers::NONE)]).settle();
    assert_eq!((value.borrow().as_str(), shown(&fixture).as_str()), ("1", "1"));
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
