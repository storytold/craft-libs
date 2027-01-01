//! Delete Workspace names its default button for what it does.

use craft_behavior::dock::{NamedWorkspace, Workspace, WorkspaceChrome, WorkspaceKeeps, WorkspaceSet};
use craft_ui::patterns::dock::DeleteWorkspaceDialog;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers};
use std::cell::RefCell;
use std::rc::Rc;

/// Essentials built in; `saved` saved in order, the last of them current.
fn workspaces(saved: &[&str]) -> WorkspaceSet<u32> {
    let mut set = WorkspaceSet::new(vec![NamedWorkspace::new("essentials", "Essentials", Workspace::default())]);
    for name in saved {
        set.save(name, Workspace::default(), WorkspaceChrome::default(), WorkspaceKeeps::NONE).unwrap();
    }
    set
}

/// The dialog over `set`, and what it has answered.
fn dialog(set: WorkspaceSet<u32>) -> (Fixture, Rc<RefCell<Vec<String>>>) {
    let answers: Rc<RefCell<Vec<String>>> = Rc::default();
    let seen = answers.clone();
    let mut fixture = Fixture::new(move |ui| seen.borrow_mut().extend(DeleteWorkspaceDialog::new(&set).show(ui).accepted));
    fixture.idle(30);
    (fixture, answers)
}

#[trial]
fn delete_workspace_names_its_default_button_delete() {
    let (mut fixture, answers) = dialog(workspaces(&["Review", "Mine"]));
    assert!(fixture.by_label("Delete").is_some(), "the button says what it does");
    assert!(fixture.by_label("OK").is_none(), "and no longer OK");
    fixture.key(Key::Enter, Modifiers::NONE).idle(10);
    assert_eq!(*answers.borrow(), ["review"], "Delete is still the default button");
}

#[trial]
fn the_delete_button_is_greyed_while_nothing_can_be_deleted() {
    let (mut fixture, answers) = dialog(workspaces(&["Mine"]));
    let delete = fixture.by_label("Delete").expect("the button is shown");
    assert!(fixture.tree().is_disabled_key(delete.node), "only the current workspace is saved");
    fixture.key(Key::Enter, Modifiers::NONE).idle(10);
    assert!(answers.borrow().is_empty(), "and Enter answers nothing");
}
