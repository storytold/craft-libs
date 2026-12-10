//! The edit menu of a text row in a modal form dialog follows that row: Cut, Copy and Delete with its selection, Select
//! All unless all its text is selected, Paste and, after typing, Undo.

use craft_ui::contract::Bind;
use craft_ui::dialog::DialogHost;
use craft_ui::patterns::form_dialogs::{DialogFields, HostedParamDialog, Param, ParamDialog, ParamKind};
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Key, Modifiers};
use std::cell::RefCell;
use std::rc::Rc;

/// A dialog with two text rows, Find holding "cat" and Change holding "dog", with the focus in Find.
struct Rig {
    fixture: Fixture,
}

fn rig() -> Rig {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = host.clone();
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "find", DialogFields::new(), |fields| {
        let params = vec![Param::new("find", "Find", ParamKind::text("cat")), Param::new("change", "Change", ParamKind::text("dog"))];
        ParamDialog::new("find", "Find and Change", params).values(Bind::bound(fields))
    }));
    fixture.idle(10);
    let find = fixture.by_label("Find").expect("the Find row");
    fixture.click(&find).settle();
    Rig { fixture }
}

impl Rig {
    fn right_click_in(&mut self, label: &str) {
        self.fixture.advance(1.0);
        let at = self.fixture.by_label(label).expect("the row's field").center();
        self.fixture.frame(vec![pointer::moved(at), pointer::secondary(at, true)]);
        self.fixture.frame(vec![pointer::secondary(at, false)]);
        self.fixture.settle();
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) {
        self.fixture.key(key, modifiers);
        self.fixture.settle();
    }

    fn enabled(&mut self, row: &str) -> bool {
        let target = self.fixture.by_label(row).unwrap_or_else(|| panic!("the edit menu has {row}"));
        !self.fixture.tree().is_disabled_key(target.node)
    }

    fn rows(&mut self) -> Vec<(&'static str, bool)> {
        ["Cut", "Copy", "Paste", "Delete", "Select All"].into_iter().map(|row| (row, self.enabled(row))).collect()
    }
}

#[trial]
fn the_edit_menu_of_a_dialog_text_row_follows_that_rows_selection() {
    let mut rig = rig();
    rig.key(Key::A, Modifiers::COMMAND);
    rig.right_click_in("Find");
    let rows = rig.rows();
    assert_eq!(rows, [("Cut", true), ("Copy", true), ("Paste", true), ("Delete", true), ("Select All", false)], "Find, all selected");
    rig.key(Key::Escape, Modifiers::NONE);
    rig.right_click_in("Change");
    let rows = rig.rows();
    assert_eq!(rows, [("Cut", false), ("Copy", false), ("Paste", true), ("Delete", false), ("Select All", true)], "Change, a caret");
    rig.key(Key::Escape, Modifiers::NONE);
    rig.fixture.type_text("s");
    rig.fixture.settle();
    rig.right_click_in("Change");
    assert!(rig.enabled("Undo"), "Undo is offered after typing in Change");
}
