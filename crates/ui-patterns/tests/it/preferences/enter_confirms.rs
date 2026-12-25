//! Enter as the preferences window's OK: after a click on a checkbox and after a pick from a list it applies and closes,
//! though the window opens with the focus in the search field. An open list and the search field keep their own Enter.

use craft_ui::contract::{Bind, Entry, Role};
use craft_ui::patterns::preferences::{
    Closed, PageSpec, PrefValue, PreferencesDraft, PreferencesLayout, PreferencesModel, PreferencesState, PreferencesWindow, RowKind, RowSpec,
};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Ui};
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
struct Values {
    snap: bool,
    method: String,
}

struct Model {
    draft: Values,
    saved: Values,
}

impl PreferencesModel for Model {
    fn pages(&self) -> Vec<PageSpec<'_>> {
        let methods = vec![Entry::new("bicubic", "Bicubic"), Entry::new("nearest", "Nearest Neighbor")];
        vec![PageSpec::new(
            "general",
            "General",
            vec![
                RowSpec::new("snap", "Snap", RowKind::Bool(self.draft.snap)),
                RowSpec::new("method", "Method", RowKind::choice(&self.draft.method, methods)).pills(false),
            ],
        )]
    }
    fn set(&mut self, _: &str, value: PrefValue) {
        match value {
            PrefValue::Bool(on) => self.draft.snap = on,
            PrefValue::Choice(id) => self.draft.method = id,
            _ => {}
        }
    }
    fn custom_row(&mut self, _: &mut Ui, _: &str) -> bool {
        false
    }
    fn custom_page(&mut self, _: &mut Ui, _: &str) -> bool {
        false
    }
    fn reset_page(&mut self, _: &str) {}
}

impl PreferencesDraft for Model {
    fn differs(&self) -> bool {
        self.draft != self.saved
    }
    fn apply(&mut self) -> Result<(), String> {
        self.saved = self.draft.clone();
        Ok(())
    }
    fn cancel(&mut self) {
        self.draft = self.saved.clone();
    }
}

struct Rig {
    fixture: Fixture,
    model: Rc<RefCell<Model>>,
    closed: Rc<RefCell<Option<Closed>>>,
}

impl Rig {
    /// A classic window, shown until it closes. It opens with the focus in the search field.
    fn new() -> Self {
        let values = Values { snap: false, method: "bicubic".to_owned() };
        let model = Rc::new(RefCell::new(Model { draft: values.clone(), saved: values }));
        let closed = Rc::new(RefCell::new(None));
        let (shown, answer) = (model.clone(), closed.clone());
        let mut state = PreferencesState::default();
        let mut fixture = Fixture::new(move |ui| {
            if answer.borrow().is_none() {
                let window = PreferencesWindow::new(Bind::bound(&mut state)).layout(PreferencesLayout::Classic).embedded();
                *answer.borrow_mut() = window.show(ui, &mut *shown.borrow_mut()).closed;
            }
        });
        fixture.settle();
        let search = fixture.by_label("Search settings").expect("the search field");
        fixture.click(&search).settle();
        Rig { fixture, model, closed }
    }

    fn click(&mut self, label: &str) {
        let target = self.fixture.by_label(label).unwrap_or_else(|| panic!("{label}"));
        self.fixture.click(&target).settle();
    }

    fn key(&mut self, key: Key) {
        self.fixture.key(key, Modifiers::NONE).settle();
    }

    /// Whether the Method list is open.
    fn listing(&self) -> bool {
        self.fixture.by_role(Role::LIST_BOX_OPTION).iter().any(|option| self.fixture.tree().name_of(option.node) == Some("Nearest Neighbor"))
    }

    fn confirmed(&self) -> bool {
        matches!(*self.closed.borrow(), Some(Closed::Ok))
    }
}

#[trial]
fn enter_after_a_click_on_a_checkbox_applies_and_closes() {
    let mut rig = Rig::new();
    rig.click("Snap");
    rig.key(Key::Enter);
    assert!(rig.confirmed(), "Enter is OK");
    assert!(rig.model.borrow().saved.snap, "the tick is applied");
}

#[trial]
fn space_after_a_click_on_a_checkbox_toggles_it_and_escape_discards() {
    let mut rig = Rig::new();
    rig.click("Snap");
    rig.key(Key::Space);
    assert!(!rig.model.borrow().draft.snap, "the clicked checkbox has the keys");
    rig.key(Key::Space);
    assert!(rig.model.borrow().draft.snap);
    rig.key(Key::Escape);
    assert!(rig.closed.borrow().is_some() && !rig.confirmed(), "Escape cancels");
    assert!(!rig.model.borrow().saved.snap, "nothing is applied");
}

#[trial]
fn enter_picks_in_the_open_list_and_then_confirms_from_the_closed_one() {
    let mut rig = Rig::new();
    rig.click("Method");
    assert!(rig.listing(), "a click opens the list");
    rig.key(Key::ArrowDown);
    rig.key(Key::Enter);
    assert!(rig.closed.borrow().is_none(), "Enter in the open list only picks");
    assert_eq!(rig.model.borrow().draft.method, "nearest");
    rig.key(Key::Enter);
    assert!(rig.confirmed(), "Enter on the closed list is OK");
    assert_eq!(rig.model.borrow().saved.method, "nearest");
}

#[trial]
fn space_still_opens_a_closed_list() {
    let mut rig = Rig::new();
    rig.click("Method");
    rig.key(Key::Escape);
    assert!(!rig.listing() && rig.closed.borrow().is_none(), "Escape closes the list only");
    rig.key(Key::Space);
    assert!(rig.listing(), "Space opens the list");
}

#[trial]
fn enter_in_the_search_field_does_not_confirm() {
    let mut rig = Rig::new();
    rig.key(Key::Enter);
    assert!(rig.closed.borrow().is_none(), "the search field keeps Enter");
}
