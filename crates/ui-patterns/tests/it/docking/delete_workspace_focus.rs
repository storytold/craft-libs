//! Delete Workspace opens with the keyboard on its list: the arrow keys and Home pick, and Enter answers.

use craft_behavior::dock::{Workspace, WorkspaceChrome, WorkspaceKeeps, WorkspaceSet};
use craft_ui::contract::Role;
use craft_ui::patterns::dock::DeleteWorkspaceDialog;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers};
use std::cell::RefCell;
use std::rc::Rc;

/// The dialog over three saved workspaces, the middle one current, and what it has answered.
fn dialog() -> (Fixture, Rc<RefCell<Vec<String>>>) {
    let mut set = WorkspaceSet::<u32>::new(Vec::new());
    for name in ["Alpha", "Mine", "Zulu"] {
        set.save(name, Workspace::default(), WorkspaceChrome::default(), WorkspaceKeeps::NONE).unwrap();
    }
    set.current = "mine".to_string();
    let answers: Rc<RefCell<Vec<String>>> = Rc::default();
    let seen = answers.clone();
    let mut fixture = Fixture::new(move |ui| seen.borrow_mut().extend(DeleteWorkspaceDialog::new(&set).show(ui).accepted));
    fixture.idle(30);
    (fixture, answers)
}

fn focused(fixture: &Fixture) -> Option<String> {
    fixture.tree().name_of(fixture.tree().focused_key()).map(str::to_owned)
}

fn press(fixture: &mut Fixture, key: Key) {
    fixture.key(key, Modifiers::NONE).idle(10);
}

#[trial]
fn delete_workspace_opens_on_its_list_and_enter_answers_the_arrowed_pick() {
    let (mut fixture, answers) = dialog();
    assert_eq!(focused(&fixture).as_deref(), Some("Workspace"), "the list has the keyboard");
    press(&mut fixture, Key::ArrowDown);
    assert!(fixture.by_role(Role::LIST_BOX).is_empty(), "an arrow key picks without opening the list");
    press(&mut fixture, Key::Enter);
    assert_eq!(*answers.borrow(), ["zulu"], "Down skips the current workspace, and Enter is Delete");
}

#[trial]
fn delete_workspace_home_picks_the_first_and_enter_in_the_open_list_only_picks() {
    let (mut fixture, answers) = dialog();
    press(&mut fixture, Key::ArrowDown);
    press(&mut fixture, Key::Home);
    press(&mut fixture, Key::Space);
    assert!(!fixture.by_role(Role::LIST_BOX).is_empty(), "Space opens the list");
    press(&mut fixture, Key::Enter);
    assert!(fixture.by_role(Role::LIST_BOX).is_empty(), "Enter picks the row");
    assert!(answers.borrow().is_empty(), "and leaves the dialog open");
    press(&mut fixture, Key::Enter);
    assert_eq!(*answers.borrow(), ["alpha"]);
}

#[trial]
fn delete_workspace_enter_on_cancel_deletes_nothing() {
    let (mut fixture, answers) = dialog();
    for _ in 0..4 {
        if focused(&fixture).as_deref() == Some("Cancel") {
            break;
        }
        press(&mut fixture, Key::Tab);
    }
    assert_eq!(focused(&fixture).as_deref(), Some("Cancel"), "Tab reaches Cancel");
    press(&mut fixture, Key::Enter);
    assert!(fixture.by_label("Cancel").is_none(), "the dialog closed");
    assert!(answers.borrow().is_empty());
}
