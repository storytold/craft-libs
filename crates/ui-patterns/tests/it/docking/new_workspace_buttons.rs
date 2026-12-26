//! New Workspace Save button and side placement (storytold/photocraft#29134): Save and Cancel stand in a column at
//! the right with Save on top, Enter saves, Escape/Cancel/Close cancel, and Tab walks Name -> Keyboard Shortcuts ->
//! Menus -> Toolbar -> Save -> Cancel.

use craft_behavior::dock::{NamedWorkspace, Workspace, WorkspaceChrome, WorkspaceKeeps, WorkspaceSet};
use craft_ui::contract::Bind;
use craft_ui::patterns::dock::{NewWorkspace, NewWorkspaceDialog};
use craft_ui::runtime::overlay::CloseReason;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

fn workspaces() -> WorkspaceSet<u32> {
    let mut set = WorkspaceSet::new(vec![NamedWorkspace::new("essentials", "Essentials", Workspace::default())]);
    set.save("Review", Workspace::default(), WorkspaceChrome::default(), WorkspaceKeeps::NONE).unwrap();
    set
}

fn focused_name(fixture: &Fixture) -> Option<String> {
    fixture.tree().name_of(fixture.tree().focused_key()).map(str::to_owned)
}

#[trial]
fn save_and_cancel_stand_in_a_column_at_the_right_with_save_on_top() {
    let set = workspaces();
    let mut fixture = Fixture::new(move |ui| {
        let _ = NewWorkspaceDialog::new(&set).show(ui);
    });
    fixture.room(Vec2::new(1200.0, 800.0)).idle(30);

    assert!(fixture.by_label("OK").is_none(), "confirm button is labelled Save, not OK");
    let name = fixture.by_label("Name").expect("Name field");
    let save = fixture.by_label("Save").expect("Save button");
    let cancel = fixture.by_label("Cancel").expect("Cancel button");

    assert!(save.rect.left() >= name.rect.right(), "Save stands to the right of the body: save={:?} name={:?}", save.rect, name.rect);
    assert!(cancel.rect.left() >= name.rect.right(), "Cancel stands to the right of the body: cancel={:?} name={:?}", cancel.rect, name.rect);
    assert!((save.rect.left() - cancel.rect.left()).abs() <= 2.0, "Save and Cancel share a column: save={:?} cancel={:?}", save.rect, cancel.rect);
    assert!(save.rect.bottom() <= cancel.rect.top() + 1.0, "Save stands above Cancel: save={:?} cancel={:?}", save.rect, cancel.rect);

    fixture.click(&name).idle(4);
    fixture.type_text("Review").idle(4);
    assert!(fixture.texts().iter().any(|t| t.text == "A saved workspace has this name. Save replaces it."), "replace hint names Save");
}

#[trial]
fn enter_saves_and_escape_cancel_and_close_cancel() {
    // Enter saves.
    {
        let answers: Rc<RefCell<Vec<NewWorkspace>>> = Rc::default();
        let closed: Rc<RefCell<Vec<CloseReason>>> = Rc::default();
        let (seen_answers, seen_closed) = (Rc::clone(&answers), Rc::clone(&closed));
        let set = workspaces();
        let mut fixture = Fixture::new(move |ui| {
            let out = NewWorkspaceDialog::new(&set).show(ui);
            seen_answers.borrow_mut().extend(out.accepted);
            seen_closed.borrow_mut().extend(out.closed);
        });
        fixture.room(Vec2::new(1200.0, 800.0)).idle(30);
        let name = fixture.by_label("Name").expect("Name field");
        fixture.click(&name).idle(4);
        fixture.type_text("Studio").idle(4);
        fixture.key(Key::Enter, Modifiers::NONE).idle(10);
        let answers = answers.borrow();
        assert_eq!(answers.len(), 1, "Enter saves once");
        assert_eq!(answers[0].name, "Studio");
        assert_eq!(closed.borrow().len(), 1, "Enter closes the dialog");
    }

    // Escape, Cancel button, and title-bar Close button all cancel without saving.
    enum Dismiss {
        Escape,
        CancelButton,
        CloseButton,
    }
    for how in [Dismiss::Escape, Dismiss::CancelButton, Dismiss::CloseButton] {
        let answers: Rc<RefCell<Vec<NewWorkspace>>> = Rc::default();
        let closed: Rc<RefCell<Vec<CloseReason>>> = Rc::default();
        let open = Rc::new(RefCell::new(true));
        let (seen_answers, seen_closed, shown_open) = (Rc::clone(&answers), Rc::clone(&closed), Rc::clone(&open));
        let set = workspaces();
        let mut fixture = Fixture::new(move |ui| {
            let mut open = shown_open.borrow_mut();
            let out = NewWorkspaceDialog::new(&set).opened(Bind::bound(&mut *open)).show(ui);
            seen_answers.borrow_mut().extend(out.accepted);
            seen_closed.borrow_mut().extend(out.closed);
        });
        fixture.room(Vec2::new(1200.0, 800.0)).idle(30);
        let name = fixture.by_label("Name").expect("Name field");
        fixture.click(&name).idle(4);
        fixture.type_text("Draft").idle(4);
        match how {
            Dismiss::Escape => {
                fixture.key(Key::Escape, Modifiers::NONE).idle(10);
            }
            Dismiss::CancelButton => {
                let cancel = fixture.by_label("Cancel").expect("Cancel button");
                fixture.click(&cancel).idle(10);
            }
            Dismiss::CloseButton => {
                let close = fixture.by_label("Close").expect("Close button");
                fixture.click(&close).idle(10);
            }
        }
        assert!(answers.borrow().is_empty(), "dismissing does not save");
        assert!(!*open.borrow(), "dismissing closes the dialog");
        assert_eq!(closed.borrow().len(), 1, "dismissing reports close once");
    }
}

#[trial]
fn tab_order_goes_from_name_through_captures_to_save_and_cancel() {
    let set = workspaces();
    let mut fixture = Fixture::new(move |ui| {
        let _ = NewWorkspaceDialog::new(&set).show(ui);
    });
    fixture.room(Vec2::new(1200.0, 800.0)).idle(30);

    let name = fixture.by_label("Name").expect("Name field");
    fixture.click(&name).idle(4);
    fixture.type_text("My Layout").idle(4);
    assert_eq!(focused_name(&fixture).as_deref(), Some("Name"));

    let expected = ["Keyboard Shortcuts", "Menus", "Toolbar", "Save", "Cancel"];
    for target in expected {
        fixture.key(Key::Tab, Modifiers::NONE).idle(2);
        assert_eq!(focused_name(&fixture).as_deref(), Some(target), "Tab reaches {target}");
    }
}
