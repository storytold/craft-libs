//! New Workspace, Delete Workspace and Edit Workspaces answer what `WorkspaceAsk` asks, with the set's refusals; the
//! workspace switcher in both its kinds.

use craft_behavior::dock::{NamedWorkspace, Workspace, WorkspaceChrome, WorkspaceDeletes, WorkspaceKeeps, WorkspaceSet};
use craft_host::{AppInfo, Host};
use craft_ui::contract::{Bind, Role};
use craft_ui::dialog::{DialogHost, DialogResult, StackDialog};
use craft_ui::docking::WorkspaceCommands;
use craft_ui::patterns::dock::{
    ALL_SAVED_WORKSPACES, DeleteWorkspaceDialog, EditWorkspacesAction, EditWorkspacesDialog, HostedDeleteWorkspace, HostedNewWorkspace, NewWorkspace,
    NewWorkspaceDialog, SwitcherActions, SwitcherKind, WorkspaceSwitcher,
};
use craft_ui::runtime::commands::CommandRef;
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Key, Modifiers, Vec2};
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
    assert!(disabled(&fixture, "Mine"), "the current workspace is listed disabled");
    assert!(!disabled(&fixture, "Review"), "the others can be picked");
    let review = fixture.by_label("Review").unwrap();
    fixture.click(&review).idle(10);
    let ok = fixture.by_label("OK").unwrap();
    fixture.click(&ok).idle(10);
    assert_eq!(*answers.borrow(), ["review"], "the pick starts on the first saved workspace that is not current");
}

/// What Delete Workspace over a set that deletes its current workspace answers when `pick` is picked and OK pressed.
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
    let ok = fixture.by_label("OK").unwrap();
    fixture.click(&ok).idle(10);
    answers.take()
}

// Under `WorkspaceDeletes::Current` OK answers the id of the picked saved workspace, the current one too:
// `WorkspaceSet::delete_live` switches away from it.
#[trial]
fn delete_workspace_answers_the_current_one_where_the_set_deletes_it() {
    assert_eq!(delete_answers("Review"), ["review"], "a saved workspace");
    assert_eq!(delete_answers("Mine"), ["mine"], "the current workspace");
}

/// Delete Workspace over a saved workspace named like the All Saved Workspaces entry, with its list open.
fn delete_list(all_saved: Option<bool>, answers: &Rc<RefCell<Vec<String>>>) -> Fixture {
    let mut set = workspaces();
    set.save("All Saved Workspaces", Workspace::default(), WorkspaceChrome::default(), WorkspaceKeeps::NONE).unwrap();
    set.select("mine", &mut Workspace::default()).unwrap();
    let seen = Rc::clone(answers);
    let mut fixture = Fixture::new(move |ui| {
        let mut dialog = DeleteWorkspaceDialog::new(&set);
        if let Some(enabled) = all_saved {
            dialog = dialog.all_saved(enabled);
        }
        seen.borrow_mut().extend(dialog.show(ui).accepted);
    });
    fixture.idle(30);
    let list = fixture.by_label("Workspace").expect("the dialog lists the saved workspaces");
    fixture.click(&list).idle(10);
    fixture
}

/// The list's rows with this label, from the top.
fn rows(fixture: &Fixture, label: &str) -> Vec<Target> {
    let tree = fixture.tree();
    let mut rows = fixture.by_role(Role::LIST_BOX_OPTION);
    rows.retain(|row| tree.name_of(row.node) == Some(label));
    rows.sort_by(|a, b| a.rect.top().total_cmp(&b.rect.top()));
    rows
}

// All Saved Workspaces comes after the workspaces, and a workspace with the same name still answers its own id.
#[trial]
fn delete_workspace_offers_all_saved_workspaces_last_where_the_host_asks_for_it() {
    let answers: Rc<RefCell<Vec<String>>> = Rc::default();
    assert_eq!(rows(&delete_list(None, &answers), "All Saved Workspaces").len(), 1, "without it only the workspace is listed");
    for (row, answer) in [(0, "all-saved-workspaces"), (1, ALL_SAVED_WORKSPACES)] {
        let mut fixture = delete_list(Some(true), &answers);
        let named = rows(&fixture, "All Saved Workspaces");
        assert_eq!(named.len(), 2);
        fixture.click(&named[row]).idle(10);
        let ok = fixture.by_label("OK").unwrap();
        fixture.click(&ok).idle(10);
        assert_eq!(answers.take(), [answer]);
    }
    let fixture = delete_list(Some(false), &answers);
    let named = rows(&fixture, "All Saved Workspaces");
    assert!(!fixture.tree().is_disabled_key(named[0].node) && fixture.tree().is_disabled_key(named[1].node));
}

#[trial]
fn the_hosted_delete_workspace_has_the_all_field_only_where_the_entry_is_offered() {
    let ctx = egui::Context::default();
    let mut plain = HostedDeleteWorkspace::new(&workspaces());
    assert_eq!(plain.json_fields(), Some(json!({"name": "Review"})));
    assert!(plain.set_json_field(&ctx, "all", json!(true)).is_err());
    let mut greyed = HostedDeleteWorkspace::new(&workspaces()).all_saved(false);
    assert!(greyed.set_json_field(&ctx, "all", json!(true)).is_err());
    let mut dialog = HostedDeleteWorkspace::new(&workspaces()).all_saved(true);
    dialog.set_json_field(&ctx, "all", json!(true)).unwrap();
    assert_eq!(dialog.json_fields(), Some(json!({"name": "", "all": true})));
    assert_eq!(dialog.confirm(&ctx).as_deref(), Some(ALL_SAVED_WORKSPACES));
    dialog.set_json_field(&ctx, "all", json!(false)).unwrap();
    assert_eq!(dialog.confirm(&ctx).as_deref(), Some("review"), "off again picks a workspace");
}

// storytold/photocraft#30181. The focus starts on OK, so Enter with Alt held presses the button too.
#[trial]
fn the_hosted_delete_workspace_tells_a_click_with_alt_from_enter() {
    type Hosted = HostedDeleteWorkspace<u32>;
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    for (held, click, alt_click) in [(Modifiers::ALT, true, true), (Modifiers::NONE, true, false), (Modifiers::ALT, false, false)] {
        host.borrow_mut().open(HostedDeleteWorkspace::new(&workspaces()));
        fixture.idle(10).hold(held);
        if click {
            let ok = fixture.by_label("OK").unwrap();
            fixture.click(&ok);
        } else {
            fixture.key(Key::Enter, Modifiers::NONE);
        }
        fixture.hold(Modifiers::NONE).idle(10);
        let mut closed = host.borrow_mut();
        let answer = (Hosted::take_alt_click(&mut closed), closed.take::<Hosted>().and_then(DialogResult::ok));
        drop(closed);
        assert_eq!(answer, (alt_click, Some("review".to_owned())), "{held:?}, click: {click}");
    }
}

/// A host with Delete Workspace open, and the fixture that shows it.
fn hosted_delete() -> (Rc<RefCell<DialogHost>>, Fixture) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    host.borrow_mut().open(HostedDeleteWorkspace::new(&workspaces()));
    fixture.idle(10);
    (host, fixture)
}

/// Whether OK was an Alt-click, and the answer, taken as an app takes them.
fn taken(host: &RefCell<DialogHost>) -> (bool, Option<String>) {
    type Hosted = HostedDeleteWorkspace<u32>;
    let mut host = host.borrow_mut();
    (Hosted::take_alt_click(&mut host), host.take::<Hosted>().and_then(DialogResult::ok))
}

// The first answer is never taken: opening the dialog again drops it, and its Alt-click with it.
#[trial]
fn an_alt_click_does_not_count_for_the_answer_of_the_next_delete_workspace() {
    for confirmed in [false, true] {
        let (host, mut fixture) = hosted_delete();
        fixture.hold(Modifiers::ALT);
        let ok = fixture.by_label("OK").unwrap();
        fixture.click(&ok).hold(Modifiers::NONE).idle(10);
        host.borrow_mut().open(HostedDeleteWorkspace::new(&workspaces()));
        fixture.idle(10);
        if confirmed {
            let ctx = fixture.ctx().clone();
            assert!(host.borrow_mut().confirm::<HostedDeleteWorkspace<u32>>(&ctx));
        } else {
            let ok = fixture.by_label("OK").unwrap();
            fixture.click(&ok);
        }
        fixture.idle(10);
        assert_eq!(taken(&host), (false, Some("review".to_owned())), "confirmed: {confirmed}");
    }
}

// The untaken Alt-click of the first dialog does not reach the Cancel the host gives the next one.
#[trial]
fn an_alt_click_does_not_count_for_the_cancel_of_the_next_delete_workspace() {
    let (host, mut fixture) = hosted_delete();
    fixture.hold(Modifiers::ALT);
    let ok = fixture.by_label("OK").unwrap();
    fixture.click(&ok).hold(Modifiers::NONE).idle(10);
    host.borrow_mut().open(HostedDeleteWorkspace::new(&workspaces()));
    fixture.idle(10);
    let ctx = fixture.ctx().clone();
    assert!(host.borrow_mut().cancel::<HostedDeleteWorkspace<u32>>(&ctx));
    fixture.idle(10);
    let mut host = host.borrow_mut();
    assert!(!HostedDeleteWorkspace::<u32>::take_alt_click(&mut host));
    assert!(matches!(host.take::<HostedDeleteWorkspace<u32>>(), Some(DialogResult::Cancel)));
}

// The Cancel of a dialog another one replaced is stored before the replaced dialog's `cancelled` runs at the next pass.
#[trial]
fn an_alt_click_does_not_count_for_the_cancel_of_a_replaced_delete_workspace() {
    let (host, mut fixture) = hosted_delete();
    fixture.hold(Modifiers::ALT);
    let ok = fixture.by_label("OK").unwrap();
    fixture.click(&ok).hold(Modifiers::NONE).idle(10);
    host.borrow_mut().open(HostedDeleteWorkspace::new(&workspaces()));
    fixture.idle(10);
    host.borrow_mut().open(HostedDeleteWorkspace::new(&workspaces()));
    let mut host = host.borrow_mut();
    assert!(!HostedDeleteWorkspace::<u32>::take_alt_click(&mut host));
    assert!(matches!(host.take::<HostedDeleteWorkspace<u32>>(), Some(DialogResult::Cancel)));
}

// An app that never reads the Alt-click holds only the newest closing's action, however the dialogs close.
#[trial]
fn the_host_keeps_one_alt_click_action_of_the_delete_workspaces_nobody_read() {
    type Hosted = HostedDeleteWorkspace<u32>;
    let (host, mut fixture) = hosted_delete();
    let ctx = fixture.ctx().clone();
    for _ in 0..3 {
        assert!(host.borrow_mut().confirm::<Hosted>(&ctx));
        host.borrow_mut().open(Hosted::new(&workspaces()));
        fixture.idle(10);
        host.borrow_mut().open(Hosted::new(&workspaces()));
        fixture.idle(10);
        assert!(host.borrow_mut().cancel::<Hosted>(&ctx));
        host.borrow_mut().open(Hosted::new(&workspaces()));
        fixture.idle(10);
    }
    let id = craft_ui::dialog::dialog_id("workspace.delete");
    let kept = host.borrow_mut().take_actions(id);
    assert_eq!(kept.len(), 2, "the newest closing's action, and the open dialog's: {kept:?}");
    assert!(host.borrow_mut().take_actions(id).len() <= 1, "each is delivered once");
}

// Two payload types share the dialog's id in one host, each with its own answer waiting.
#[trial]
fn an_alt_click_is_read_only_by_the_payload_type_of_its_delete_workspace() {
    type Alt = HostedDeleteWorkspace<u32>;
    type Plain = HostedDeleteWorkspace<u64>;
    let (host, mut fixture) = hosted_delete();
    fixture.hold(Modifiers::ALT);
    let ok = fixture.by_label("OK").unwrap();
    fixture.click(&ok).hold(Modifiers::NONE).idle(10);
    let ctx = fixture.ctx().clone();
    let mut other = WorkspaceSet::<u64>::new(vec![NamedWorkspace::new("essentials", "Essentials", Workspace::default())]);
    for name in ["Review", "Mine"] {
        other.save(name, Workspace::default(), WorkspaceChrome::default(), WorkspaceKeeps::NONE).unwrap();
    }
    host.borrow_mut().open(Plain::new(&other));
    fixture.idle(10);
    assert!(host.borrow_mut().confirm::<Plain>(&ctx));
    fixture.idle(10);
    let mut host = host.borrow_mut();
    assert!(!Plain::take_alt_click(&mut host), "the plain answer was not clicked with Alt");
    assert_eq!(host.take::<Plain>().and_then(DialogResult::ok), Some("review".to_owned()));
    assert!(Alt::take_alt_click(&mut host), "the other type keeps its own");
    assert_eq!(host.take::<Alt>().and_then(DialogResult::ok), Some("review".to_owned()));
}

#[trial]
fn enter_with_an_alt_release_elsewhere_in_the_same_pass_is_no_alt_click() {
    let (host, mut fixture) = hosted_delete();
    let away = egui::pos2(5.0, 5.0);
    let modifiers = Modifiers::ALT;
    let button = |pressed| egui::Event::PointerButton { pos: away, button: egui::PointerButton::Primary, pressed, modifiers };
    let enter = egui::Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers };
    fixture.hold(modifiers).frame(vec![egui::Event::PointerMoved(away)]);
    fixture.frame(vec![button(true)]).frame(vec![enter, button(false)]);
    fixture.hold(Modifiers::NONE).idle(10);
    assert_eq!(taken(&host), (false, Some("review".to_owned())));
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
