//! New Workspace, Delete Workspace and Edit Workspaces answer what `WorkspaceAsk` asks, with the set's refusals; the
//! workspace switcher in both its kinds.

use craft_behavior::dock::{NamedWorkspace, Workspace, WorkspaceChrome, WorkspaceDeletes, WorkspaceKeeps, WorkspaceSet};
use craft_host::{AppInfo, Host};
use craft_ui::contract::Bind;
use craft_ui::dialog::{DialogHost, DialogResult, HoldsOk, StackDialog};
use craft_ui::docking::WorkspaceCommands;
use craft_ui::patterns::dock::{
    DeleteWorkspaceDialog, EditWorkspaces, EditWorkspacesAction, EditWorkspacesDialog, HostedDeleteWorkspace, HostedEditWorkspaces,
    HostedNewWorkspace, NewWorkspace, NewWorkspaceDialog, SwitcherActions, SwitcherKind, WorkspaceDialogWords, WorkspaceSwitcher,
};
use craft_ui::runtime::commands::CommandRef;
use craft_ui::testing::{Fixture, trial};
use egui::{Event, ImeEvent, Key, Modifiers, Vec2};
use serde_json::json;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// Essentials built in; Review and Mine saved, Mine current.
fn workspaces() -> WorkspaceSet<u32> {
    let mut set = WorkspaceSet::new(vec![NamedWorkspace::new("essentials", "Essentials", Workspace::default())]);
    for name in ["Review", "Mine"] {
        set.save(name, Workspace::default(), WorkspaceChrome::default(), WorkspaceKeeps::NONE).unwrap();
    }
    set
}

fn shows(fixture: &Fixture, text: &str) -> bool {
    fixture.texts().iter().any(|painted| painted.text == text)
}

fn disabled(fixture: &Fixture, label: &str) -> bool {
    let target = fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown"));
    fixture.tree().is_disabled_key(target.node)
}

#[trial]
fn new_workspace_refuses_a_built_in_name_and_answers_a_new_one_with_its_captures() {
    let answers: Rc<RefCell<Vec<NewWorkspace>>> = Rc::default();
    let seen = answers.clone();
    let set = workspaces();
    let mut fixture = Fixture::new(move |ui| seen.borrow_mut().extend(NewWorkspaceDialog::new(&set).show(ui).accepted));
    fixture.idle(30);
    assert!(disabled(&fixture, "OK"), "OK waits for a name");
    let name = fixture.by_label("Name").expect("the dialog asks for a name");
    fixture.click(&name).idle(4);
    fixture.type_text("essentials").idle(4);
    assert!(shows(&fixture, "A built-in workspace has this name."), "a built-in's name says why it is refused");
    assert!(disabled(&fixture, "OK"), "and OK refuses it");
    fixture.type_text(" 2").idle(4);
    let toolbar = fixture.by_label("Toolbar").expect("the Capture group offers Toolbar");
    fixture.click(&toolbar).idle(4);
    let ok = fixture.by_label("OK").unwrap();
    fixture.click(&ok).idle(10);
    let answers = answers.borrow();
    assert_eq!(answers.len(), 1, "OK answers once");
    assert_eq!(answers[0].name, "essentials 2");
    assert_eq!(answers[0].keeps, WorkspaceKeeps::new(false, false, true), "the boxes that were on are the captures");
}

#[trial]
fn delete_workspace_answers_the_picked_saved_workspace_and_refuses_the_current_one() {
    let answers: Rc<RefCell<Vec<String>>> = Rc::default();
    let seen = answers.clone();
    let set = workspaces();
    let mut fixture = Fixture::new(move |ui| seen.borrow_mut().extend(DeleteWorkspaceDialog::new(&set).show(ui).accepted));
    fixture.idle(30);
    let list = fixture.by_label("Workspace").expect("the dialog lists the saved workspaces");
    fixture.click(&list).idle(10);
    assert!(disabled(&fixture, "Mine (Active)"), "the current workspace is listed disabled");
    assert!(!disabled(&fixture, "Review"), "the others can be picked");
    let review = fixture.by_label("Review").unwrap();
    fixture.click(&review).idle(10);
    let delete = fixture.by_label("Delete").unwrap();
    fixture.click(&delete).idle(10);
    assert_eq!(*answers.borrow(), ["review"], "the pick starts on the first saved workspace that is not current");
}

// Saved out of order: the list goes by name, ignoring case, the current row says it is active, and the pick starts on
// the first row that can be deleted.
#[trial]
fn delete_workspace_lists_by_name_and_marks_the_active_one() {
    use craft_ui::contract::Role;
    let mut set: WorkspaceSet<u32> = WorkspaceSet::new(vec![NamedWorkspace::new("essentials", "Essentials", Workspace::default())]);
    for name in ["Review B", "review c", "Audit", "Zed"] {
        set.save(name, Workspace::default(), WorkspaceChrome::default(), WorkspaceKeeps::NONE).unwrap();
    }
    let first = set.saved.iter().find(|saved| saved.name == "Audit").map(|saved| saved.id.clone()).unwrap();
    let answers: Rc<RefCell<Vec<String>>> = Rc::default();
    let seen = answers.clone();
    let opened = set.clone();
    let mut fixture = Fixture::new(move |ui| seen.borrow_mut().extend(DeleteWorkspaceDialog::new(&opened).show(ui).accepted));
    fixture.idle(30);
    let delete = fixture.by_label("Delete").unwrap();
    fixture.click(&delete).idle(10);
    assert_eq!(*answers.borrow(), [first], "the pick starts on the first row that can be deleted");

    let mut fixture = Fixture::new(move |ui| {
        let _ = DeleteWorkspaceDialog::new(&set).show(ui);
    });
    fixture.idle(30);
    let list = fixture.by_label("Workspace").expect("the dialog lists the saved workspaces");
    fixture.click(&list).idle(10);
    let tree = fixture.tree();
    let mut rows: Vec<(f32, String)> = fixture
        .by_role(Role::LIST_BOX_OPTION)
        .into_iter()
        .filter_map(|row| tree.name_of(row.node).map(|name| (row.rect.top(), name.to_owned())))
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    let names: Vec<&str> = rows.iter().map(|(_, name)| name.as_str()).collect();
    assert_eq!(names, ["Audit", "Review B", "review c", "Zed (Active)"]);
}

/// What Delete Workspace over a set that deletes its current workspace answers when `pick` is picked and Delete pressed.
fn delete_answers(pick: &str) -> Vec<String> {
    let answers: Rc<RefCell<Vec<String>>> = Rc::default();
    let seen = answers.clone();
    let set = workspaces().deletes(WorkspaceDeletes::Current);
    let mut fixture = Fixture::new(move |ui| seen.borrow_mut().extend(DeleteWorkspaceDialog::new(&set).show(ui).accepted));
    fixture.idle(30);
    let list = fixture.by_label("Workspace").expect("the dialog lists the saved workspaces");
    fixture.click(&list).idle(10);
    assert!(!disabled(&fixture, pick), "{pick} can be picked");
    let row = fixture.by_label(pick).unwrap_or_else(|| panic!("{pick} is listed"));
    fixture.click(&row).idle(10);
    let delete = fixture.by_label("Delete").unwrap();
    fixture.click(&delete).idle(10);
    answers.take()
}

// Under `WorkspaceDeletes::Current` Delete answers the id of the picked saved workspace, the current one too:
// `WorkspaceSet::delete_live` switches away from it.
#[trial]
fn delete_workspace_answers_the_current_one_where_the_set_deletes_it() {
    assert_eq!(delete_answers("Review"), ["review"], "a saved workspace");
    assert_eq!(delete_answers("Mine (Active)"), ["mine"], "the current workspace");
}

#[trial]
fn the_hosted_new_workspace_refuses_a_built_in_name_and_answers_through_the_host() {
    type Hosted = HostedNewWorkspace<u32>;
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    let id = host.borrow_mut().open(HostedNewWorkspace::new(&workspaces()));
    fixture.idle(10);
    let ctx = fixture.ctx().clone();

    let fields = host.borrow().get::<Hosted>().and_then(|dialog| dialog.json_fields()).expect("the dialog lists its fields");
    let mut names: Vec<&str> = fields.as_object().expect("an object").keys().map(String::as_str).collect();
    names.sort();
    assert_eq!(names, ["keyboardShortcuts", "menus", "name", "toolbar"]);

    host.borrow_mut().set_json_field(&ctx, id, "name", json!("essentials")).expect("the name field takes text");
    assert!(!host.borrow_mut().confirm::<Hosted>(&ctx), "a built-in's name is refused as the drawn OK refuses it");
    assert!(host.borrow().is_open::<Hosted>(), "a refused confirm keeps the dialog open");

    host.borrow_mut().set_json_field(&ctx, id, "name", json!("Mine 2")).expect("the name field takes text");
    host.borrow_mut().set_json_field(&ctx, id, "toolbar", json!(true)).expect("the toolbar box is offered");
    assert!(host.borrow_mut().set_json_field(&ctx, id, "menus", json!("yes")).is_err(), "a box takes a bool");
    assert!(host.borrow_mut().confirm::<Hosted>(&ctx), "a new name is accepted");
    let answer = host.borrow_mut().take::<Hosted>().and_then(DialogResult::ok).expect("the answer reaches the app");
    assert_eq!(answer.name, "Mine 2");
    assert_eq!(answer.keeps, WorkspaceKeeps::new(false, false, true), "the boxes set through the fields are the captures");
}

// storytold/photocraft#29131: with a held OK the app judges the name, so OK is enabled for a name the set refuses, and
// the refusal keeps the dialog open with the name selected: typing replaces it.
#[trial]
fn a_held_new_workspace_takes_ok_for_any_name_and_selects_a_refused_one() {
    type Hosted = HostedNewWorkspace<u32>;
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    host.borrow_mut().open(HostedNewWorkspace::new(&workspaces()).held_ok());
    fixture.idle(30);
    assert!(!disabled(&fixture, "OK"), "an empty name keeps OK enabled");
    let name = fixture.by_label("Name").unwrap();
    fixture.click(&name).idle(4);
    fixture.type_text("essentials").idle(4);
    // OK takes the focus from the name.
    let ok = fixture.by_label("OK").unwrap();
    fixture.click(&ok).idle(4);
    let filed = host.borrow_mut().get_mut::<Hosted>().and_then(HoldsOk::take_ok).expect("OK files the refused name");
    assert_eq!(filed.name, "essentials");
    host.borrow_mut().get_mut::<Hosted>().unwrap().answer_ok(Err("taken".into()));
    fixture.idle(10);
    assert!(shows(&fixture, "taken") && !shows(&fixture, "A built-in workspace has this name."), "the app's reason shows, not the dialog's");
    fixture.type_text("Mine 2").idle(4);
    let ok = fixture.by_label("OK").unwrap();
    fixture.click(&ok).idle(4);
    let filed = host.borrow_mut().get_mut::<Hosted>().and_then(HoldsOk::take_ok).expect("OK files again");
    assert_eq!(filed.name, "Mine 2", "typing replaced the refused name");
    host.borrow_mut().get_mut::<Hosted>().unwrap().answer_ok(Ok(()));
    fixture.idle(4);
    let answer = host.borrow_mut().take::<Hosted>().and_then(DialogResult::ok).expect("the accepted answer closes the dialog");
    assert_eq!(answer.name, "Mine 2");
}

// A refusal that arrives while the name is composing selects the name once the composition ended with nothing entered.
#[trial]
fn a_refusal_during_a_composition_selects_the_name_after_it() {
    type Hosted = HostedNewWorkspace<u32>;
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    let ctx = fixture.ctx().clone();
    host.borrow_mut().open(HostedNewWorkspace::new(&workspaces()).held_ok());
    fixture.idle(30);
    let name = fixture.by_label("Name").unwrap();
    fixture.click(&name).idle(4);
    fixture.type_text("essentials").idle(4);
    // Automation's OK leaves the focus in the name.
    host.borrow_mut().confirm::<Hosted>(&ctx);
    assert!(host.borrow_mut().get_mut::<Hosted>().and_then(HoldsOk::take_ok).is_some(), "OK files the name");
    fixture.frame(vec![Event::Ime(ImeEvent::Preedit { text: "k".to_owned(), active_range_chars: None })]);
    host.borrow_mut().get_mut::<Hosted>().unwrap().answer_ok(Err("taken".into()));
    fixture.idle(4);
    fixture.frame(vec![Event::Ime(ImeEvent::Preedit { text: String::new(), active_range_chars: None })]);
    fixture.idle(6);
    fixture.type_text("Mine 2").idle(4);
    let typed = host.borrow().get::<Hosted>().and_then(|dialog| dialog.json_fields()).unwrap();
    assert_eq!(typed["name"], "Mine 2", "typing replaced the refused name");
}

/// Whether the switcher's header menu shows Reset Workspace and New Workspace…: the default workspace commands, or the
/// rows the app gives in their place.
fn switcher_rows(commands: Option<Vec<CommandRef>>) -> (bool, bool) {
    let set = workspaces();
    let mut fixture = Fixture::new(move |ui| {
        let switcher = WorkspaceSwitcher::new(&set);
        let _ = match commands.clone() {
            Some(rows) => switcher.commands(rows),
            None => switcher,
        }
        .show(ui);
    });
    fixture.settle();
    let select = fixture.by_label("Choose a workspace").expect("the switcher");
    fixture.click(&select).settle();
    let more = fixture.by_label("More options").expect("the list's header menu button");
    fixture.click(&more).settle();
    (shows(&fixture, "Reset Workspace"), shows(&fixture, "New Workspace…"))
}

// The switcher's list has the default workspace commands, and only the app's rows when it gives its own.
#[trial]
fn the_switcher_lists_the_apps_command_rows_in_place_of_the_default_ones() {
    assert_eq!(switcher_rows(None), (true, true), "the default rows");
    assert_eq!(switcher_rows(Some(vec![WorkspaceCommands::New.into()])), (false, true), "only the app's rows");
}

// With inline actions the open list shows the command rows under the names, with no More options button, and running
// one closes the list as a pick does.
#[trial]
fn inline_switcher_actions_sit_under_the_names_and_close_the_list_when_run() {
    let set = workspaces();
    let mut fixture = Fixture::new(move |ui| {
        let _ = WorkspaceSwitcher::new(&set).actions(SwitcherActions::Inline).show(ui);
    });
    fixture.settle();
    let select = fixture.by_label("Choose a workspace").expect("the switcher");
    fixture.click(&select).settle();
    assert!(fixture.by_label("More options").is_none(), "no header menu button");
    let reset = fixture.by_label("Reset Workspace").expect("the rows are in the list");
    let name = fixture.by_label("Review").expect("the list shows the names");
    assert!(reset.rect.top() > name.rect.top(), "the rows sit under the names");
    fixture.click(&reset).settle();
    assert!(fixture.by_label("Review").is_none(), "running a row closes the list");
}

// With inline actions wider than the names, each name's row spans the list as the command rows do, so the current
// workspace's pick fills its row.
#[trial]
fn inline_switcher_names_span_the_list_as_its_command_rows_do() {
    let set = workspaces();
    let mut fixture = Fixture::new(move |ui| {
        let _ = WorkspaceSwitcher::new(&set).actions(SwitcherActions::Inline).show(ui);
    });
    fixture.settle();
    let select = fixture.by_label("Choose a workspace").expect("the switcher");
    fixture.click(&select).settle();
    let reset = fixture.by_label("Reset Workspace").expect("the command rows").rect;
    let current = fixture.by_label("Mine").expect("the current workspace's row").rect;
    assert!(
        (current.left() - reset.left()).abs() <= 1.0 && (current.right() - reset.right()).abs() <= 1.0,
        "the name's row spans the list: {current:?} against {reset:?}"
    );
}

/// Whether the buttons Rename, Delete and Restore Original are enabled.
fn offered(fixture: &Fixture) -> [bool; 3] {
    ["Rename", "Delete", "Restore Original"].map(|label| !disabled(fixture, label))
}

// Edit Workspaces: a saved row offers Rename and Delete, the current one too; a built-in row offers neither, and
// Restore Original only with an override. Each action is reported and the dialog stays open.
#[trial]
fn edit_workspaces_stays_open_and_reports_rename_delete_and_restore() {
    let mut set = workspaces().deletes(WorkspaceDeletes::Current);
    set.builtin.push(NamedWorkspace::new("painting", "Painting", Workspace::default()));
    set.overrides.insert("painting".to_owned(), Workspace::default());
    let actions: Rc<RefCell<Vec<EditWorkspacesAction>>> = Rc::default();
    let open = Rc::new(RefCell::new(true));
    let (seen, shown_open) = (Rc::clone(&actions), Rc::clone(&open));
    let mut fixture = Fixture::new(move |ui| {
        let mut open = shown_open.borrow_mut();
        let shown = EditWorkspacesDialog::new(&set).opened(Bind::bound(&mut *open)).show(ui);
        seen.borrow_mut().extend(shown.action);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    let pick = |fixture: &mut Fixture, label: &str| {
        let target = fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown"));
        fixture.click(&target).idle(6);
    };

    pick(&mut fixture, "Essentials");
    assert_eq!(offered(&fixture), [false, false, false], "a built-in without an override offers no action");

    pick(&mut fixture, "Painting");
    assert_eq!(offered(&fixture), [false, false, true], "a built-in with an override offers Restore Original only");
    pick(&mut fixture, "Restore Original");

    pick(&mut fixture, "Review");
    assert_eq!(offered(&fixture), [true, true, false], "a saved workspace offers Rename and Delete");
    pick(&mut fixture, "Delete");

    pick(&mut fixture, "Mine");
    assert_eq!(offered(&fixture), [true, true, false], "the current saved workspace too");
    pick(&mut fixture, "Delete");
    assert!(*open.borrow(), "the dialog stays open after each action");

    // The name box still names Mine: Delete leaves it.
    pick(&mut fixture, "Rename");
    assert_eq!(actions.borrow().len(), 3, "the Rename press reports nothing until its commit");
    fixture.key(Key::A, Modifiers::COMMAND).idle(2);
    fixture.type_text("Mine 2").idle(2);
    fixture.key(Key::Enter, Modifiers::NONE).idle(6);
    assert!(*open.borrow(), "the dialog stays open after the rename");

    let expected = [
        EditWorkspacesAction::RestoreOriginal("painting".to_owned()),
        EditWorkspacesAction::Delete("review".to_owned()),
        EditWorkspacesAction::Delete("mine".to_owned()),
        EditWorkspacesAction::rename("mine", "Mine 2"),
    ];
    assert_eq!(*actions.borrow(), expected, "each action is reported once, with its workspace");
}

// Names the set keeps apart (spaces around them, accents): the actions run on the picked workspace, and a rename to a
// name that differs from another one only so is taken as typed.
#[trial]
fn edit_workspaces_tells_apart_the_names_the_set_does() {
    for (other, picked, renamed) in [("Mine", " Mine ", " Review "), (" Mine ", "\u{a0}Mine\u{a0}", "Review "), ("Strasse", "Straße", "Réview")] {
        let mut set = workspaces();
        set.saved.retain(|w| w.name == "Review");
        set.saved.push(NamedWorkspace::new("other", other, Workspace::default()));
        set.saved.push(NamedWorkspace::new("picked", picked, Workspace::default()));
        let actions: Rc<RefCell<Vec<EditWorkspacesAction>>> = Rc::default();
        let seen = Rc::clone(&actions);
        let mut value = EditWorkspaces::new(picked);
        let mut fixture = Fixture::new(move |ui| {
            let shown = EditWorkspacesDialog::new(&set).opened(Bind::given(true)).value(Bind::bound(&mut value)).show(ui);
            seen.borrow_mut().extend(shown.action);
        });
        fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
        let press = |fixture: &mut Fixture, label: &str| {
            let target = fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown"));
            fixture.click(&target).idle(6);
        };
        press(&mut fixture, "Delete");
        press(&mut fixture, "Rename");
        fixture.key(Key::A, Modifiers::COMMAND).idle(2);
        fixture.type_text(renamed).idle(2);
        fixture.key(Key::Enter, Modifiers::NONE).idle(6);
        let expected = [EditWorkspacesAction::Delete("picked".to_owned()), EditWorkspacesAction::rename("picked", renamed)];
        assert_eq!(*actions.borrow(), expected, "{picked:?} beside {other:?}");
    }
}

// A rename to a built-in's name with spaces around it is refused in the dialog, as the set refuses it, and not handed to
// the app; a rename to another saved workspace's name with spaces around it is.
#[trial]
fn edit_workspaces_refuses_a_rename_to_a_built_ins_name_with_spaces() {
    let set = workspaces();
    let actions: Rc<RefCell<Vec<EditWorkspacesAction>>> = Rc::default();
    let seen = Rc::clone(&actions);
    let mut value = EditWorkspaces::new("Mine");
    let mut fixture = Fixture::new(move |ui| {
        let shown = EditWorkspacesDialog::new(&set).opened(Bind::given(true)).value(Bind::bound(&mut value)).show(ui);
        seen.borrow_mut().extend(shown.action);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    let rename_to = |fixture: &mut Fixture, name: &str| {
        let target = fixture.by_label("Rename").expect("Rename is shown");
        fixture.click(&target).idle(6);
        fixture.key(Key::A, Modifiers::COMMAND).idle(2);
        fixture.type_text(name).idle(2);
        fixture.key(Key::Enter, Modifiers::NONE).idle(6);
    };
    rename_to(&mut fixture, " Essentials ");
    assert!(actions.borrow().is_empty(), "the built-in's name is taken whatever spaces are around it");
    assert!(shows(&fixture, "Another entry already has this name"), "the dialog says so");
    rename_to(&mut fixture, " Review ");
    assert_eq!(*actions.borrow(), [EditWorkspacesAction::rename("mine", " Review ")], "a saved workspace's name with spaces is another name");
}

// A rename to a name the set does not take (a special character, a period, a name the app reserves) is refused in the
// dialog with New Workspace's reason and not handed to the app, in the app's own dialog and in the hosted one. The reason
// goes at the next edit, and a name the set takes renames.
#[trial]
fn edit_workspaces_refuses_a_rename_to_a_name_the_set_does_not_take() {
    let words = WorkspaceDialogWords::default();
    let refused = [("Mine/2", &words.special_characters), ("Mine 2.0", &words.period), ("Color", &words.built_in)];
    for hosted in [false, true] {
        let set = workspaces().reserved(["Color"]);
        let actions: Rc<RefCell<Vec<EditWorkspacesAction>>> = Rc::default();
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let mut fixture = if hosted {
            host.borrow_mut().open(HostedEditWorkspaces::new(&set));
            let (shown, seen) = (Rc::clone(&host), Rc::clone(&actions));
            Fixture::new(move |ui| {
                let mut host = shown.borrow_mut();
                host.run(ui);
                seen.borrow_mut().extend(host.get_mut::<HostedEditWorkspaces<u32>>().and_then(HostedEditWorkspaces::take_action));
            })
        } else {
            let seen = Rc::clone(&actions);
            Fixture::new(move |ui| seen.borrow_mut().extend(EditWorkspacesDialog::new(&set).opened(Bind::given(true)).show(ui).action))
        };
        fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
        let edit = |fixture: &mut Fixture, name: &str| {
            let mine = fixture.by_label("Mine").expect("Mine is shown");
            fixture.click(&mine).idle(6);
            let rename = fixture.by_label("Rename").expect("Rename is shown");
            fixture.click(&rename).idle(6);
            fixture.key(Key::A, Modifiers::COMMAND).idle(2);
            fixture.type_text(name).idle(2);
        };
        for (name, reason) in refused {
            edit(&mut fixture, name);
            assert!(!shows(&fixture, reason.as_str()), "no reason while {name:?} is typed, hosted: {hosted}");
            fixture.key(Key::Enter, Modifiers::NONE).idle(6);
            assert!(actions.borrow().is_empty(), "{name:?} is not handed to the app, hosted: {hosted}");
            assert!(shows(&fixture, reason.as_str()), "the dialog says why it refuses {name:?}, hosted: {hosted}");
        }
        edit(&mut fixture, "Mine 2");
        assert!(refused.iter().all(|(_, reason)| !shows(&fixture, reason.as_str())), "the next edit takes the reason away, hosted: {hosted}");
        fixture.key(Key::Enter, Modifiers::NONE).idle(6);
        assert_eq!(*actions.borrow(), [EditWorkspacesAction::rename("mine", "Mine 2")], "a name the set takes renames, hosted: {hosted}");
    }
}

// Automation's `name` of the hosted dialogs takes the workspace with exactly that name before the one with that id: " Mine "
// holds the id "mine" beside a workspace named "mine".
#[trial]
fn the_hosted_dialogs_name_field_takes_an_exact_name_before_an_id() {
    let mut set: WorkspaceSet<u32> =
        WorkspaceSet::new(vec![NamedWorkspace::new("essentials", "Essentials", Workspace::default())]).deletes(WorkspaceDeletes::Current);
    for name in [" Mine ", "mine"] {
        set.save(name, Workspace::default(), WorkspaceChrome::default(), WorkspaceKeeps::NONE).unwrap();
    }
    let padded = set.saved.iter().find(|w| w.name == " Mine ").map(|w| w.id.clone()).unwrap();
    let plain = set.saved.iter().find(|w| w.name == "mine").map(|w| w.id.clone()).unwrap();
    assert_eq!(padded, "mine", "the padded name holds the id the plain name is spelled as");
    assert_ne!(plain, padded);

    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    let ctx = fixture.ctx().clone();

    let edit = host.borrow_mut().open(HostedEditWorkspaces::new(&set));
    fixture.idle(10);
    host.borrow_mut().set_json_field(&ctx, edit, "name", json!("mine")).expect("the name field takes a name");
    let fields = host.borrow().get::<HostedEditWorkspaces<u32>>().and_then(|dialog| dialog.json_fields()).expect("the dialog lists its fields");
    assert_eq!(fields["name"], "mine", "the workspace named so is picked, not the one whose id it is");
    host.borrow_mut().set_json_field(&ctx, edit, "name", json!(" Mine ")).expect("the name field takes a name");
    let fields = host.borrow().get::<HostedEditWorkspaces<u32>>().and_then(|dialog| dialog.json_fields()).expect("the dialog lists its fields");
    assert_eq!(fields["name"], " Mine ");
    host.borrow_mut().take::<HostedEditWorkspaces<u32>>();

    let delete = host.borrow_mut().open(HostedDeleteWorkspace::new(&set));
    fixture.idle(10);
    host.borrow_mut().set_json_field(&ctx, delete, "name", json!("mine")).expect("the name field takes a name");
    assert!(host.borrow_mut().confirm::<HostedDeleteWorkspace<u32>>(&ctx), "the pick is deletable");
    let answer = host.borrow_mut().take::<HostedDeleteWorkspace<u32>>().and_then(DialogResult::ok).expect("the answer reaches the app");
    assert_eq!(answer, plain, "the workspace named \"mine\" is the one to delete");
}

// FilmCraft's Edit Workspaces (`WorkspaceRemoval::Switching`): one button that reads Restore Original on a changed
// built-in workspace and Delete otherwise, and runs the action it names; the two never stand side by side.
#[trial]
fn a_switching_removal_button_names_and_runs_restore_or_delete_by_the_picked_workspace() {
    use craft_ui::patterns::dock::WorkspaceRemoval;
    let mut set = workspaces();
    set.builtin.push(NamedWorkspace::new("painting", "Painting", Workspace::default()));
    set.overrides.insert("painting".to_owned(), Workspace::default());
    let actions: Rc<RefCell<Vec<EditWorkspacesAction>>> = Rc::default();
    let seen = Rc::clone(&actions);
    let mut fixture = Fixture::new(move |ui| {
        let shown = EditWorkspacesDialog::new(&set).opened(Bind::given(true)).removal(WorkspaceRemoval::Switching).show(ui);
        seen.borrow_mut().extend(shown.action);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    let pick = |fixture: &mut Fixture, label: &str| {
        let target = fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown"));
        fixture.click(&target).idle(6);
    };

    pick(&mut fixture, "Essentials");
    assert!(fixture.by_label("Restore Original").is_none(), "a built-in without an override shows Delete alone");
    assert!(disabled(&fixture, "Delete"), "and Delete waits");

    pick(&mut fixture, "Painting");
    assert!(fixture.by_label("Delete").is_none(), "a changed built-in shows Restore Original in Delete's place");
    assert!(!disabled(&fixture, "Restore Original"), "and offers it");
    pick(&mut fixture, "Restore Original");

    pick(&mut fixture, "Review");
    assert!(fixture.by_label("Restore Original").is_none(), "a saved workspace shows Delete alone");
    pick(&mut fixture, "Delete");

    let expected = [EditWorkspacesAction::RestoreOriginal("painting".to_owned()), EditWorkspacesAction::Delete("review".to_owned())];
    assert_eq!(*actions.borrow(), expected, "the button runs the action it names");
}

// The caps switcher shows the current name upper-cased for the interface language (a Turkish i keeps its dot), and a
// click opens the same list as the select: the names as they are, the header rows, and a pick reported as switched.
#[trial]
fn the_caps_switcher_shows_the_current_name_in_capitals_and_opens_the_same_list() {
    let (i18n, _) = craft_i18n::I18n::from_owned([("tr".to_owned(), String::new(), String::new())], &["tr"]);
    let lang = i18n.from_code("tr").expect("tr is offered");
    let host = Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(Arc::new(i18n)).lang(lang).build());
    let set = WorkspaceSet::new(vec![
        NamedWorkspace::new("editing", "Editing", Workspace::<u32>::default()),
        NamedWorkspace::new("color", "Color", Workspace::default()),
    ]);
    let switched: Rc<RefCell<Vec<String>>> = Rc::default();
    let seen = Rc::clone(&switched);
    let mut fixture = Fixture::new(move |ui| {
        seen.borrow_mut().extend(WorkspaceSwitcher::new(&set).kind(SwitcherKind::Caps).show(ui).switched);
    });
    fixture.host(host);
    fixture.settle();
    let upper = craft_i18n::Folder::new("tr").to_upper("Editing");
    assert!(shows(&fixture, &upper), "the face shows the current name upper-cased by the interface language's folder");

    let switcher = fixture.by_label("Choose a workspace").expect("the switcher");
    fixture.click(&switcher).settle();
    assert!(shows(&fixture, "Editing"), "the open list shows the current name as it is");
    let color = fixture.by_label("Color").expect("the list offers Color");
    fixture.click(&color).settle();
    assert_eq!(*switched.borrow(), ["color"], "the pick is reported as switched");

    let switcher = fixture.by_label("Choose a workspace").expect("the switcher");
    fixture.click(&switcher).settle();
    let more = fixture.by_label("More options").expect("the list's header menu button");
    fixture.click(&more).settle();
    assert!(shows(&fixture, "Reset Workspace"), "the header menu has the workspace commands");
}

/// A titled built-in (its name in the interface language) shows its title on the face and in the list, and a pick of it
/// is reported by its id; a saved workspace shows its name.
#[trial]
fn the_switcher_shows_a_built_ins_title_and_reports_its_id() {
    let set = WorkspaceSet::new(vec![
        NamedWorkspace::new("editing", "Editing", Workspace::<u32>::default()).titled("編集"),
        NamedWorkspace::new("color", "Color", Workspace::default()).titled("カラー"),
    ]);
    let switched: Rc<RefCell<Vec<String>>> = Rc::default();
    let seen = Rc::clone(&switched);
    let mut fixture = Fixture::new(move |ui| {
        seen.borrow_mut().extend(WorkspaceSwitcher::new(&set).kind(SwitcherKind::Caps).show(ui).switched);
    });
    fixture.settle();
    assert!(shows(&fixture, "編集") && !shows(&fixture, "EDITING"), "the face shows the current workspace's title");
    let switcher = fixture.by_label("Choose a workspace").expect("the switcher");
    fixture.click(&switcher).settle();
    assert!(fixture.by_label("Color").is_none(), "the list shows titles, not names");
    let color = fixture.by_label("カラー").expect("the list offers Color by its title");
    fixture.click(&color).settle();
    assert_eq!(*switched.borrow(), ["color"], "the pick is reported by its id");
}

/// A switcher over more workspaces than its list has room for ends its list on a whole row and scrolls the rest,
/// and its header menu button still opens the workspace commands.
/// A set ordered by name (`WorkspaceOrder::ByName`) lists its workspaces by name in the switcher too, saved and built-in
/// together, as its other lists do.
#[trial]
fn the_switcher_lists_the_workspaces_in_the_sets_order() {
    use craft_behavior::dock::WorkspaceOrder;
    use craft_ui::contract::Role;
    let set = workspaces().order(WorkspaceOrder::ByName);
    let mut fixture = Fixture::new(move |ui| {
        let _ = WorkspaceSwitcher::new(&set).show(ui);
    });
    fixture.room(Vec2::new(900.0, 700.0)).settle();
    let select = fixture.by_label("Choose a workspace").expect("the switcher");
    fixture.click(&select).settle();
    let tree = fixture.tree();
    let mut rows: Vec<(f32, String)> = fixture
        .by_role(Role::LIST_BOX_OPTION)
        .into_iter()
        .filter_map(|row| tree.name_of(row.node).map(|name| (row.rect.top(), name.to_owned())))
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    let names: Vec<&str> = rows.iter().map(|(_, name)| name.as_str()).collect();
    assert_eq!(names, ["Essentials", "Mine", "Review"], "the list takes the set's order by name");
}

#[trial]
fn a_long_switcher_list_ends_on_a_whole_row_and_keeps_its_commands() {
    use craft_ui::contract::Role;
    for height in [640.0, 700.0, 733.0, 811.0] {
        let mut set: WorkspaceSet<u32> = WorkspaceSet::new(vec![NamedWorkspace::new("essentials", "Essentials", Workspace::default())]);
        for at in 0..40 {
            set.save(&format!("Workspace {at}"), Workspace::default(), WorkspaceChrome::default(), WorkspaceKeeps::NONE).unwrap();
        }
        let mut fixture = Fixture::new(move |ui| {
            let _ = WorkspaceSwitcher::new(&set).show(ui);
        });
        fixture.room(Vec2::new(900.0, height)).settle();
        let select = fixture.by_label("Choose a workspace").expect("the switcher");
        fixture.click(&select).settle();
        let list = fixture.by_role(Role::LIST_BOX).first().expect("the switcher's list opens").rect;
        let rows: Vec<_> = fixture.by_role(Role::LIST_BOX_OPTION).into_iter().map(|row| row.rect).collect();
        assert!(rows.len() < 41, "the list {list:?} scrolls at {height}");
        // A row cut off by an end of the list reaches past it, or reports only its shown part. The list opens
        // scrolled to the current workspace, the last one.
        let full = rows.iter().map(|row| row.height()).fold(0.0, f32::max);
        for row in rows.iter().filter(|row| row.top() < list.bottom() - 0.5 && row.bottom() > list.top() + 0.5) {
            let whole = row.top() >= list.top() - 0.5 && row.bottom() <= list.bottom() + 0.5 && row.height() >= full - 0.5;
            assert!(whole, "a row {row:?} is cut off by an end of the list {list:?} in a window {height} high");
        }
        let more = fixture.by_label("More options").expect("the list's header menu button");
        fixture.click(&more).settle();
        assert!(shows(&fixture, "New Workspace…"), "the header menu opens the workspace commands at {height}");
    }
}
