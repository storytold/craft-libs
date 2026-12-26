//! F4 opens the focused list of Delete Workspace on Windows and Linux (storytold/photocraft#30182).

use craft_behavior::dock::{Workspace, WorkspaceChrome, WorkspaceKeeps, WorkspaceSet};
use craft_host::target::Os;
use craft_ui::contract::{Bind, Entry, Role, Show as _};
use craft_ui::patterns::dock::DeleteWorkspaceDialog;
use craft_ui::pickers::Select;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers};

/// The dialog on `os` over three saved workspaces, the last of them current and the second picked.
fn dialog(os: Os) -> Fixture {
    let mut set = WorkspaceSet::<u32>::new(Vec::new());
    for name in ["Alpha", "Review", "Mine"] {
        set.save(name, Workspace::default(), WorkspaceChrome::default(), WorkspaceKeeps::NONE).unwrap();
    }
    let mut picked = "review".to_owned();
    let mut fixture = Fixture::new(move |ui| {
        DeleteWorkspaceDialog::new(&set).value(Bind::bound(&mut picked)).show(ui);
    });
    fixture.os(os);
    fixture.idle(30);
    fixture
}

fn focus(fixture: &mut Fixture, name: &str) {
    for _ in 0..5 {
        if fixture.tree().name_of(fixture.tree().focused_key()) == Some(name) {
            return;
        }
        fixture.key(Key::Tab, Modifiers::NONE).idle(10);
    }
    panic!("Tab reaches {name}");
}

/// Whether F4 with the control `name` focused leaves the list open.
fn f4_opens(fixture: &mut Fixture, name: &str) -> bool {
    focus(fixture, name);
    fixture.key(Key::F4, Modifiers::NONE).idle(10);
    !fixture.by_role(Role::LIST_BOX).is_empty()
}

#[trial]
fn f4_opens_the_focused_list_at_its_pick() {
    for os in [Os::Windows, Os::Linux] {
        let mut fixture = dialog(os);
        assert!(!f4_opens(&mut fixture, "Cancel"), "{os:?}: another control has the focus");
        assert!(f4_opens(&mut fixture, "Workspace"), "{os:?}");
        let tree = fixture.tree();
        let selected = |name: &str| {
            let row = fixture.by_role(Role::LIST_BOX_OPTION).into_iter().find(|row| tree.name_of(row.node) == Some(name));
            tree.selected_of(row.expect("the row is listed").node)
        };
        assert_eq!(selected("Review"), Some(true), "{os:?}: the picked workspace is highlighted");
        assert_ne!(selected("Alpha"), Some(true), "{os:?}: and no other");
    }
    assert!(!f4_opens(&mut dialog(Os::Mac), "Workspace"), "macOS has no such key");
}

// F4 is an app's Paste there.
#[trial]
fn f4_opens_no_list_outside_the_dialog() {
    let mut fixture = Fixture::new(|ui| {
        Select::new("Mode", Bind::given(1u8), &[Entry::new(1u8, "One"), Entry::new(2u8, "Two")]).show(ui);
    });
    fixture.os(Os::Windows);
    fixture.idle(10);
    assert!(!f4_opens(&mut fixture, "Mode"));
}
