//! The edit menu's rows follow the field it was opened on: a right click in a field without the focus moves the focus
//! there first, so Cut, Copy, Delete and Select All read that field's selection, and the pick or Escape gives the focus
//! back to it.

use craft_ui::contract::{Bind, Show as _};
use craft_ui::testing::{Fixture, pointer, trial};
use craft_ui::text::TextField;
use egui::{Id, Key, Modifiers};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Two fields, Find holding "cat" and Change holding "dog", with the focus in Find.
struct Rig {
    fixture: Fixture,
    find: Rc<RefCell<String>>,
    change: Rc<RefCell<String>>,
    change_id: Rc<Cell<Id>>,
}

fn rig() -> Rig {
    let find = Rc::new(RefCell::new("cat".to_owned()));
    let change = Rc::new(RefCell::new("dog".to_owned()));
    let change_id = Rc::new(Cell::new(Id::NULL));
    let (find_held, change_held, id) = (find.clone(), change.clone(), change_id.clone());
    let mut fixture = Fixture::new(move |ui| {
        TextField::new("Find", Bind::bound(&mut *find_held.borrow_mut())).show(ui);
        id.set(TextField::new("Change", Bind::bound(&mut *change_held.borrow_mut())).show(ui).response.id);
    });
    fixture.settle();
    let at = fixture.by_label("Find").expect("the Find field");
    fixture.click(&at);
    fixture.settle();
    Rig { fixture, find, change, change_id }
}

impl Rig {
    /// A right click in the field labelled `label`, well after any other click (egui counts presses of any button into
    /// one click run).
    fn right_click_in(&mut self, label: &str) {
        self.fixture.advance(1.0);
        let at = self.fixture.by_label(label).expect("the field").center();
        self.fixture.frame(vec![pointer::moved(at), pointer::secondary(at, true)]);
        self.fixture.frame(vec![pointer::secondary(at, false)]);
        self.fixture.settle();
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) {
        self.fixture.key(key, modifiers);
        self.fixture.settle();
    }

    fn menu_open(&self) -> bool {
        self.fixture.by_label("Select All").is_some()
    }

    fn disabled(&mut self, row: &str) -> bool {
        let target = self.fixture.by_label(row).unwrap_or_else(|| panic!("the edit menu has {row}"));
        self.fixture.tree().is_disabled_key(target.node)
    }
}

#[trial]
fn a_right_click_in_a_field_without_the_focus_focuses_it_and_the_menu_reads_its_selection() {
    let mut rig = rig();
    rig.key(Key::A, Modifiers::COMMAND);
    rig.right_click_in("Change");
    assert!(rig.menu_open(), "a right click in Change opens its edit menu");
    for row in ["Cut", "Copy", "Delete"] {
        assert!(rig.disabled(row), "{row} follows Change, which has nothing selected, not Find's selection");
    }
    assert!(!rig.disabled("Select All"), "Select All is offered for Change's text");
    rig.key(Key::Escape, Modifiers::NONE);
    assert!(!rig.menu_open(), "Escape closes the menu");
    assert_eq!(rig.fixture.focused_stop().map(|(id, _)| id), Some(rig.change_id.get()), "the focus is in Change");
    rig.fixture.type_text("x");
    rig.fixture.settle();
    assert_eq!(*rig.find.borrow(), "cat", "the typing no longer goes to Find");
    assert!(rig.change.borrow().contains('x') && rig.change.borrow().len() == 4, "it goes into Change: {}", rig.change.borrow());
}

#[trial]
fn select_all_is_offered_only_while_not_all_the_text_is_selected() {
    let mut rig = rig();
    rig.key(Key::A, Modifiers::COMMAND);
    rig.right_click_in("Find");
    assert!(rig.menu_open(), "the edit menu is open");
    assert!(rig.disabled("Select All"), "all the text is selected already");
    assert!(!rig.disabled("Copy"), "and Copy acts on it");
    rig.key(Key::Escape, Modifiers::NONE);
    rig.key(Key::End, Modifiers::NONE);
    rig.right_click_in("Find");
    assert!(!rig.disabled("Select All"), "with only a caret, Select All is offered again");
}
