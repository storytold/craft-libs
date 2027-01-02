//! The classic window's suggestion list under the search field: Up and Down move its highlight, Enter or a click on a
//! setting shows the setting's page and keeps the typed text, and the field keeps the key focus with no trap.

use craft_ui::contract::{Bind, Role};
use craft_ui::patterns::preferences::{
    GroupSpec, PageSpec, PrefValue, PreferencesDraft, PreferencesLayout, PreferencesModel, PreferencesState, PreferencesWindow, RowKind, RowSpec,
};
use craft_ui::runtime::frame::take_output;
use craft_ui::testing::{Fixture, input, trial};
use egui::{Event, Key, Modifiers, Ui};
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Default)]
struct Model {
    edits: usize,
}

impl PreferencesModel for Model {
    fn pages(&self) -> Vec<PageSpec<'_>> {
        vec![
            PageSpec::new("general", "General", vec![RowSpec::new("tips", "Show Tips", RowKind::Bool(true)).keywords("Balloon help")]),
            PageSpec::new("tools", "Tools", vec![RowSpec::new("snap", "Snap Vector Tools to Pixel Grid", RowKind::Bool(true))]),
            PageSpec::new("transparency", "Transparency & Gamut", Vec::new()).group(GroupSpec::new(
                Some("Transparency"),
                vec![RowSpec::new("grid_size", "Grid Size", RowKind::Bool(true)), RowSpec::new("grid_colors", "Grid Colors", RowKind::Bool(true))],
            )),
            PageSpec::new(
                "guides",
                "Guides, Grid & Slices",
                vec![RowSpec::new("gridline", "Gridline Every", RowKind::Bool(true)), RowSpec::new("grid", "Grid", RowKind::Bool(true))],
            ),
        ]
    }
    fn set(&mut self, _: &str, _: PrefValue) {
        self.edits += 1;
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
        false
    }
    fn apply(&mut self) -> Result<(), String> {
        Ok(())
    }
    fn cancel(&mut self) {}
}

/// A window in `layout` over a fresh model, opened on General, with the state it binds and the model.
fn window(layout: PreferencesLayout) -> (Fixture, Rc<RefCell<PreferencesState>>, Rc<RefCell<Model>>) {
    let model = Rc::new(RefCell::new(Model::default()));
    let state = Rc::new(RefCell::new(PreferencesState::default()));
    state.borrow_mut().selected = "general".to_owned();
    let (shown, bound) = (model.clone(), state.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut state = bound.borrow_mut();
        let _ = PreferencesWindow::new(Bind::bound(&mut *state)).layout(layout).embedded().show(ui, &mut *shown.borrow_mut());
    });
    fixture.settle();
    (fixture, state, model)
}

/// Types `text` into the search field.
pub(super) fn search(fixture: &mut Fixture, text: &str) {
    let field = fixture.by_label("Search settings").expect("the search field");
    fixture.click(&field).type_text(text).settle();
}

pub(super) fn key(fixture: &mut Fixture, key: Key) {
    fixture.key(key, Modifiers::NONE).settle();
}

/// The names of the suggestion list's options, in order, and the one reported selected.
fn options(fixture: &Fixture) -> (Vec<String>, Option<String>) {
    let tree = fixture.tree();
    let mut names = Vec::new();
    let mut selected = None;
    for option in fixture.by_role(Role::LIST_BOX_OPTION) {
        let Some(name) = tree.name_of(option.node).map(str::to_owned) else { continue };
        if tree.selected_of(option.node) == Some(true) {
            selected = Some(name.clone());
        }
        names.push(name);
    }
    (names, selected)
}

/// Whether the suggestion list shows.
pub(super) fn listing(fixture: &Fixture) -> bool {
    fixture.by_label("grid - see all results").is_some()
}

#[trial]
fn down_and_up_move_the_highlight_and_stop_at_the_ends() {
    let (mut fixture, _, _) = window(PreferencesLayout::Classic);
    search(&mut fixture, "grid");
    let field = fixture.focused();
    let (names, selected) = options(&fixture);
    assert_eq!(names, ["grid - see all results", "Grid", "Grid Colors", "Grid Size", "Gridline Every", "Snap Vector Tools to Pixel Grid"]);
    assert_eq!(selected.as_deref(), Some("grid - see all results"), "the see-all row is highlighted when the list opens");
    key(&mut fixture, Key::ArrowDown);
    key(&mut fixture, Key::ArrowDown);
    assert_eq!(options(&fixture).1.as_deref(), Some("Grid Colors"), "Down moves the highlight one row at a time");
    assert_eq!(fixture.focused(), field, "the key focus stays in the search field, so typing goes on there");
    for _ in 0..6 {
        key(&mut fixture, Key::ArrowDown);
    }
    assert_eq!(options(&fixture).1.as_deref(), Some("Snap Vector Tools to Pixel Grid"), "the highlight stops at the last row");
    for _ in 0..8 {
        key(&mut fixture, Key::ArrowUp);
    }
    assert_eq!(options(&fixture).1.as_deref(), Some("grid - see all results"), "the highlight stops at the first row");
}

#[trial]
fn enter_on_a_setting_shows_its_page_and_keeps_the_typed_text() {
    let (mut fixture, state, model) = window(PreferencesLayout::Classic);
    search(&mut fixture, "grid");
    let _ = take_output(fixture.ctx());
    key(&mut fixture, Key::ArrowDown);
    key(&mut fixture, Key::ArrowDown);
    fixture.key(Key::Enter, Modifiers::NONE);
    let announced = take_output(fixture.ctx()).announcements;
    fixture.settle();
    assert_eq!(state.borrow().selected, "transparency", "the pick shows the setting's page");
    assert_eq!(state.borrow().search, "grid", "the typed text stays");
    assert!(!listing(&fixture), "the pick closes the list");
    assert_eq!(model.borrow().edits, 0, "the pick changes no value");
    let tree = fixture.tree();
    let page = fixture.by_label("Transparency & Gamut").expect("the page-list row");
    assert_eq!(tree.selected_of(page.node), Some(true), "the page-list row of the setting's page is selected");
    assert!(announced.iter().any(|said| said.contains("Transparency & Gamut")), "the page change is announced: {announced:?}");
}

#[trial]
fn a_click_on_a_setting_shows_its_page_and_keeps_the_typed_text() {
    let (mut fixture, state, model) = window(PreferencesLayout::Classic);
    search(&mut fixture, "grid");
    let row = fixture.by_role(Role::LIST_BOX_OPTION).into_iter().find(|option| fixture.tree().name_of(option.node) == Some("Gridline Every"));
    fixture.click(&row.expect("the Gridline Every suggestion")).settle();
    assert_eq!(state.borrow().selected, "guides", "the click shows the setting's page");
    assert_eq!(state.borrow().search, "grid", "the typed text stays");
    assert!(!listing(&fixture), "the click closes the list");
    assert_eq!(model.borrow().edits, 0, "the click changes no value");
}

#[trial]
fn a_setting_found_by_its_keywords_is_offered_and_listed() {
    let (mut fixture, _, _) = window(PreferencesLayout::Classic);
    search(&mut fixture, "balloon");
    assert_eq!(options(&fixture).0, ["balloon - see all results", "Show Tips"]);
    key(&mut fixture, Key::Enter);
    assert!(fixture.by_label("Results for \"balloon\"").is_some(), "the see-all row opens the results panel");
    let rows = fixture.by_role(Role::LIST_ITEM);
    assert!(rows.iter().any(|row| fixture.tree().name_of(row.node) == Some("Show Tips")), "the panel lists the setting");
}

#[trial]
fn enter_on_the_no_results_row_changes_nothing() {
    let (mut fixture, state, model) = window(PreferencesLayout::Classic);
    search(&mut fixture, "zzqx");
    assert!(fixture.by_label("No results found for \"zzqx\"").is_some(), "the list says nothing matches");
    let before = state.borrow().clone();
    key(&mut fixture, Key::Enter);
    assert_eq!(*state.borrow(), before, "Enter on the no-results row changes nothing");
    assert!(fixture.by_label("No results found for \"zzqx\"").is_some(), "the list stays");
    assert_eq!(model.borrow().edits, 0);
}

#[trial]
fn tab_and_escape_leave_the_list() {
    let (mut fixture, state, _) = window(PreferencesLayout::Classic);
    search(&mut fixture, "grid");
    let field = fixture.focused();
    key(&mut fixture, Key::ArrowDown);
    key(&mut fixture, Key::Tab);
    assert_ne!(fixture.focused(), field, "Tab moves the focus on from the field");
    assert!(!listing(&fixture), "Tab closes the list");
    assert_eq!(state.borrow().selected, "general", "leaving the list picks nothing");

    let (mut fixture, state, _) = window(PreferencesLayout::Classic);
    search(&mut fixture, "grid");
    key(&mut fixture, Key::ArrowDown);
    key(&mut fixture, Key::Escape);
    assert!(
        !listing(&fixture),
        "Escape leaves the list (and cancels the window: `classic::escape_from_search_cancels_the_window_and_discards_the_draft`)"
    );
    assert_eq!(state.borrow().selected, "general", "Escape picks nothing");
}

#[trial]
fn typing_again_after_a_pick_opens_the_list_again() {
    let (mut fixture, _, _) = window(PreferencesLayout::Classic);
    search(&mut fixture, "grid");
    key(&mut fixture, Key::ArrowDown);
    key(&mut fixture, Key::Enter);
    assert!(!listing(&fixture));
    fixture.type_text(" ").settle();
    assert!(fixture.by_label("grid - see all results").is_some(), "a changed text opens the list again");
}

#[trial]
fn the_paged_layout_keeps_the_page_list_keys() {
    let (mut fixture, state, _) = window(PreferencesLayout::Paged);
    search(&mut fixture, "grid");
    assert!(!listing(&fixture), "only the classic layout has the suggestion list");
    key(&mut fixture, Key::ArrowDown);
    assert_eq!(state.borrow().selected, "transparency", "Down in the field moves through the page list as before");
}

/// A step of a [`QueryCase`]: typing, a key, or idle passes with no input.
#[derive(Clone, Copy)]
enum Step {
    Type(&'static str),
    Press(Key),
    Idle,
}

/// A run of steps from the focused, empty search field, and what the suggestion list shows after it.
struct QueryCase {
    name: &'static str,
    steps: &'static [Step],
    open: bool,
    /// The highlighted option once the steps ran, when the list is open.
    highlight: Option<&'static str>,
}

#[trial]
fn the_search_text_alone_decides_the_dismissal_and_the_highlight() {
    use Step::{Idle, Press, Type};
    const PICK: [Step; 2] = [Press(Key::ArrowDown), Press(Key::Enter)];
    let cases = [
        QueryCase {
            name: "dismiss, edit, then return to the same text",
            steps: &[Type("grid"), PICK[0], PICK[1], Press(Key::Backspace), Press(Key::Backspace), Type("id")],
            open: true,
            highlight: Some("grid - see all results"),
        },
        QueryCase {
            name: "dismiss, clear the field, then retype",
            steps: &[
                Type("grid"),
                PICK[0],
                PICK[1],
                Press(Key::Backspace),
                Press(Key::Backspace),
                Press(Key::Backspace),
                Press(Key::Backspace),
                Type("grid"),
            ],
            open: true,
            highlight: Some("grid - see all results"),
        },
        QueryCase {
            name: "pick Grid Colors, add a space, then Enter on the see-all row",
            steps: &[Type("grid"), Press(Key::ArrowDown), Press(Key::ArrowDown), Press(Key::Enter), Type(" "), Press(Key::Enter)],
            open: false,
            highlight: None,
        },
        QueryCase {
            name: "Down twice with no edit",
            steps: &[Type("grid"), Press(Key::ArrowDown), Press(Key::ArrowDown), Idle, Idle],
            open: true,
            highlight: Some("Grid Colors"),
        },
        QueryCase { name: "a dismissal with no edit", steps: &[Type("grid"), PICK[0], PICK[1], Idle, Idle], open: false, highlight: None },
    ];
    let mut wrong = Vec::new();
    for case in cases {
        let (mut fixture, _, _) = window(PreferencesLayout::Classic);
        let field = fixture.by_label("Search settings").expect("the search field");
        fixture.click(&field).settle();
        for step in case.steps {
            match *step {
                Type(text) => {
                    fixture.type_text(text).settle();
                }
                Press(pressed) => key(&mut fixture, pressed),
                Idle => {
                    fixture.frame(Vec::new()).settle();
                }
            }
        }
        let open = listing(&fixture);
        if open != case.open {
            wrong.push(format!("{}: the list is open: {open}", case.name));
        }
        let highlight = options(&fixture).1;
        if case.highlight.is_some() && highlight.as_deref() != case.highlight {
            wrong.push(format!("{}: the highlighted option: {highlight:?}", case.name));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A run of steps from the focused, empty search field that ends with an edit and a key in the same pass, and what
/// follows: the key acts on the rows of the edited text, never on the rows of the text before it.
struct SamePassCase {
    name: &'static str,
    steps: &'static [Step],
    /// The typed text, or `None` for a Backspace, then the key, all in one pass.
    edit: Option<&'static str>,
    pressed: Key,
    /// The highlighted option once the pass ran; `None` when Enter took the see-all row to the results panel.
    highlight: Option<&'static str>,
}

#[trial]
fn a_key_in_the_same_pass_as_an_edit_acts_on_the_edited_text() {
    use Step::{Press, Type};
    let cases = [
        SamePassCase {
            name: "Grid Colors highlighted, then a space and Enter in one pass",
            steps: &[Type("grid"), Press(Key::ArrowDown), Press(Key::ArrowDown)],
            edit: Some(" "),
            pressed: Key::Enter,
            highlight: None,
        },
        SamePassCase {
            name: "Gridline Every highlighted, then Backspace and Down in one pass",
            steps: &[Type("gridl"), Press(Key::ArrowDown)],
            edit: None,
            pressed: Key::ArrowDown,
            highlight: Some("Grid"),
        },
        SamePassCase {
            name: "no results, then Backspace and Down in one pass",
            steps: &[Type("gridz")],
            edit: None,
            pressed: Key::ArrowDown,
            highlight: Some("Grid"),
        },
        SamePassCase {
            name: "no results, then Backspace and Enter in one pass",
            steps: &[Type("gridz")],
            edit: None,
            pressed: Key::Enter,
            highlight: None,
        },
    ];
    let mut wrong = Vec::new();
    for case in cases {
        let (mut fixture, state, model) = window(PreferencesLayout::Classic);
        let field = fixture.by_label("Search settings").expect("the search field");
        fixture.click(&field).settle();
        for step in case.steps {
            match *step {
                Type(text) => {
                    fixture.type_text(text).settle();
                }
                Press(pressed) => key(&mut fixture, pressed),
                Step::Idle => {
                    fixture.frame(Vec::new()).settle();
                }
            }
        }
        let mut pass = vec![match case.edit {
            Some(text) => input::text(text),
            None => input::key_press(Key::Backspace, Modifiers::NONE),
        }];
        pass.push(input::key_press(case.pressed, Modifiers::NONE));
        let before = state.borrow().search.clone();
        fixture.frame(pass);
        if state.borrow().search == before {
            wrong.push(format!("{}: the edit did not reach the field", case.name));
        }
        let released = |key| Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE };
        fixture.frame(vec![released(Key::Backspace), released(case.pressed)]).settle();
        if state.borrow().selected != "general" {
            wrong.push(format!("{}: the shown page: {}", case.name, state.borrow().selected));
        }
        if model.borrow().edits != 0 {
            wrong.push(format!("{}: values changed: {}", case.name, model.borrow().edits));
        }
        let highlight = options(&fixture).1;
        if highlight.as_deref() != case.highlight {
            wrong.push(format!("{}: the highlighted option: {highlight:?}", case.name));
        }
        let results = fixture.by_label("Results for \"grid\"").is_some();
        if results != case.highlight.is_none() {
            wrong.push(format!("{}: the results panel shows: {results}", case.name));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A host's automation picks a page as the list does: the page shows with its page-list row selected, the typed
/// text stays and the list closes, and no value changes.
#[trial]
fn a_host_pick_shows_the_page_and_closes_the_list_as_a_pick_does() {
    let (mut fixture, state, model) = window(PreferencesLayout::Classic);
    search(&mut fixture, "grid");
    assert!(listing(&fixture));
    state.borrow_mut().pick_page("guides");
    fixture.settle();
    assert_eq!(state.borrow().selected, "guides", "the pick shows the page");
    assert_eq!(state.borrow().search, "grid", "the typed text stays");
    assert!(!listing(&fixture), "the pick closes the list");
    assert_eq!(model.borrow().edits, 0, "the pick changes no value");
    let page = fixture.by_label("Guides, Grid & Slices").expect("the page-list row");
    assert_eq!(fixture.tree().selected_of(page.node), Some(true), "the page's page-list row is selected");
}
