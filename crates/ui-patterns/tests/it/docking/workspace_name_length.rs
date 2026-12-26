//! New Workspace name length limit (storytold/photocraft#29133): typing or pasting into the Name field stops at 80
//! characters without a message, counting characters rather than bytes, while already-saved workspaces with longer
//! names still load, select and delete.

use craft_behavior::dock::{NamedWorkspace, Workspace, WorkspaceChrome, WorkspaceKeeps, WorkspaceSet};
use craft_ui::patterns::dock::{DeleteWorkspaceDialog, NewWorkspace, NewWorkspaceDialog};
use craft_ui::testing::{Fixture, trial};
use egui::Event;
use std::cell::RefCell;
use std::rc::Rc;

const LIMIT: usize = 80;

fn workspaces() -> WorkspaceSet<u32> {
    WorkspaceSet::new(vec![NamedWorkspace::new("essentials", "Essentials", Workspace::default())])
}

#[trial]
fn new_workspace_name_stops_at_80_typed_characters_without_a_message() {
    let answers: Rc<RefCell<Vec<NewWorkspace>>> = Rc::default();
    let seen = answers.clone();
    let set = workspaces();
    let mut fixture = Fixture::new(move |ui| seen.borrow_mut().extend(NewWorkspaceDialog::new(&set).show(ui).accepted));
    fixture.idle(30);

    let baseline_texts: Vec<String> = fixture.texts().iter().map(|t| t.text.clone()).collect();
    let name = fixture.by_label("Name").expect("the dialog asks for a name");
    fixture.click(&name).idle(4);

    let long_input: String = (0..127).map(|i| char::from(b'a' + (i % 26) as u8)).collect();
    fixture.type_text(&long_input).idle(4);

    let expected: String = long_input.chars().take(LIMIT).collect();
    assert!(
        fixture.texts().iter().all(|t| baseline_texts.contains(&t.text) || t.text == expected),
        "exceeding 80 typed characters shows no extra help or error message"
    );

    let ok = fixture.by_label("OK").expect("OK button");
    fixture.click(&ok).idle(10);
    let answers = answers.borrow();
    assert_eq!(answers.len(), 1, "OK answers once");
    assert_eq!(answers[0].name.chars().count(), LIMIT);
    assert_eq!(answers[0].name, expected);
}

#[trial]
fn new_workspace_name_truncates_longer_paste_to_80_characters_without_a_message() {
    let answers: Rc<RefCell<Vec<NewWorkspace>>> = Rc::default();
    let seen = answers.clone();
    let set = workspaces();
    let mut fixture = Fixture::new(move |ui| seen.borrow_mut().extend(NewWorkspaceDialog::new(&set).show(ui).accepted));
    fixture.idle(30);

    let baseline_texts: Vec<String> = fixture.texts().iter().map(|t| t.text.clone()).collect();
    let name = fixture.by_label("Name").expect("the dialog asks for a name");
    fixture.click(&name).idle(4);

    let pasted: String = (0..100).map(|i| char::from(b'A' + (i % 26) as u8)).collect();
    fixture.frame(vec![Event::Paste(pasted.clone())]).idle(4);

    let expected: String = pasted.chars().take(LIMIT).collect();
    assert!(
        fixture.texts().iter().all(|t| baseline_texts.contains(&t.text) || t.text == expected),
        "pasting past 80 characters shows no extra help or error message"
    );

    let ok = fixture.by_label("OK").expect("OK button");
    fixture.click(&ok).idle(10);
    let answers = answers.borrow();
    assert_eq!(answers.len(), 1, "OK answers once");
    assert_eq!(answers[0].name.chars().count(), LIMIT);
    assert_eq!(answers[0].name, expected);
}

#[trial]
fn new_workspace_name_counts_characters_not_bytes() {
    let answers: Rc<RefCell<Vec<NewWorkspace>>> = Rc::default();
    let seen = answers.clone();
    let set = workspaces();
    let mut fixture = Fixture::new(move |ui| seen.borrow_mut().extend(NewWorkspaceDialog::new(&set).show(ui).accepted));
    fixture.idle(30);

    let name = fixture.by_label("Name").expect("the dialog asks for a name");
    fixture.click(&name).idle(4);

    // 80 multibyte non-ASCII characters (240 UTF-8 bytes) all fit; extras past 80 are dropped.
    let non_ascii: String = "漢".repeat(90);
    fixture.frame(vec![Event::Paste(non_ascii)]).idle(4);

    let ok = fixture.by_label("OK").expect("OK button");
    fixture.click(&ok).idle(10);
    let answers = answers.borrow();
    assert_eq!(answers.len(), 1, "OK answers once");
    assert_eq!(answers[0].name.chars().count(), LIMIT);
    assert!(answers[0].name.len() > LIMIT, "multi-byte UTF-8 name exceeds 80 bytes while staying at 80 chars");
    assert_eq!(answers[0].name, "漢".repeat(LIMIT));
}

#[trial]
fn saved_workspace_with_longer_name_still_loads_selects_and_deletes() {
    let long_name = "L".repeat(120);
    let mut set = workspaces();
    let id = set
        .save(&long_name, Workspace::default(), WorkspaceChrome::default(), WorkspaceKeeps::NONE)
        .expect("saving a legacy long name still succeeds");

    // Round-trip through JSON as persisted workspace storage does, then re-attach built-ins on start.
    let serialized = serde_json::to_string(&set).expect("serialize WorkspaceSet");
    let mut loaded: WorkspaceSet<u32> = serde_json::from_str(&serialized).expect("deserialize WorkspaceSet");
    loaded.builtin = vec![NamedWorkspace::new("essentials", "Essentials", Workspace::default())];
    assert_eq!(loaded.find(&id).map(|w| w.name.as_str()), Some(long_name.as_str()));

    // Choosing the long-named workspace works.
    let mut live = Workspace::default();
    loaded.select("essentials", &mut live).expect("select built-in");
    loaded.select(&id, &mut live).expect("select long-named workspace");
    assert_eq!(loaded.current().map(|w| w.id.as_str()), Some(id.as_str()));

    // Switch back to built-in so the saved long-named workspace can be picked in DeleteWorkspaceDialog and deleted.
    loaded.select("essentials", &mut live).expect("select built-in before delete");
    let picked: Rc<RefCell<Vec<String>>> = Rc::default();
    let seen = picked.clone();
    let snapshot = loaded.clone();
    let mut fixture = Fixture::new(move |ui| seen.borrow_mut().extend(DeleteWorkspaceDialog::new(&snapshot).show(ui).accepted));
    fixture.idle(30);

    let ok = fixture.by_label("OK").expect("OK button");
    fixture.click(&ok).idle(10);
    let picked = picked.borrow();
    assert_eq!(picked.as_slice(), std::slice::from_ref(&id), "DeleteWorkspaceDialog selects and confirms the long-named workspace");

    loaded.delete(&id).expect("delete long-named workspace");
    assert!(loaded.find(&id).is_none());
}
