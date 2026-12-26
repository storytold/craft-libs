//! The Name field of New Workspace: Tab and Shift+Tab select its text, a click places the caret
//! (storytold/photocraft#29141).

use craft_behavior::dock::{NamedWorkspace, Workspace, WorkspaceSet};
use craft_ui::contract::Bind;
use craft_ui::patterns::dock::{NewWorkspace, NewWorkspaceDialog};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Pos2, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

/// The dialog with `abc` typed into Name.
fn dialog() -> (Fixture, Rc<RefCell<NewWorkspace>>) {
    let set: WorkspaceSet<u32> = WorkspaceSet::new(vec![NamedWorkspace::new("essentials", "Essentials", Workspace::default())]);
    let value: Rc<RefCell<NewWorkspace>> = Rc::default();
    let shown = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        NewWorkspaceDialog::new(&set).value(Bind::bound(&mut *shown.borrow_mut())).show(ui);
    });
    fixture.idle(30);
    let name = fixture.by_label("Name").expect("the dialog asks for a name");
    fixture.click(&name).idle(4);
    fixture.type_text("abc").idle(4);
    assert_eq!(value.borrow().name, "abc");
    (fixture, value)
}

#[trial]
fn reaching_the_name_by_key_selects_it() {
    // Once round the whole dialog, forward and backward.
    for tab in [Modifiers::NONE, Modifiers::SHIFT] {
        let (mut fixture, value) = dialog();
        let name = fixture.focused_stop();
        fixture.key(Key::Tab, tab).idle(4);
        assert_ne!(fixture.focused_stop(), name, "the key left Name");
        for _ in 0..10 {
            if fixture.focused_stop() == name {
                break;
            }
            fixture.key(Key::Tab, tab).idle(4);
        }
        assert_eq!(fixture.focused_stop(), name, "the focus is back on Name");
        fixture.type_text("Y").idle(4);
        assert_eq!(value.borrow().name, "Y", "typing replaces the name with {tab:?}");
    }
}

#[trial]
fn a_click_into_the_name_places_the_caret() {
    // In the room before the text, which focuses the field a pass later, also when the pointer has left the field by then;
    // between two letters; and on the text's own line after the name.
    for (place, leaves, typed) in [("room", false, "Yabc"), ("room", true, "Yabc"), ("letters", false, "aYbc"), ("after", false, "abcY")] {
        let (mut fixture, value) = dialog();
        fixture.key(Key::Tab, Modifiers::NONE).idle(4);
        // Well after the first click, so the two make no double click.
        fixture.advance(1.0);
        let field = fixture.by_label("Name").expect("the name field").rect;
        let text = fixture.texts().iter().find(|run| run.text == "abc").expect("the name is painted").rect;
        let x = match place {
            "room" => field.left() + 2.0,
            "letters" => text.left() + text.width() / 3.0,
            _ => field.center().x,
        };
        let at = Pos2::new(x, field.center().y);
        if leaves {
            fixture.drag_at(at, Vec2::new(0.0, -8.0 * field.height())).idle(4);
        } else {
            fixture.click_at(at).idle(4);
        }
        fixture.type_text("Y").idle(4);
        assert_eq!(value.borrow().name, typed, "{place}, leaves {leaves}: the caret is where the press landed");
    }
}
