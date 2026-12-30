//! The classic window's search field in its title bar (photocraft#18243): left of the close button, reading "Search
//! Preferences", focused on open and the first Tab stop, with the suggestion list as wide as the field. A paged
//! window keeps its field over the page list and its Tab order.

use craft_ui::contract::{Bind, Role};
use craft_ui::patterns::preferences::{
    PageSpec, PrefValue, PreferencesDraft, PreferencesLayout, PreferencesModel, PreferencesState, PreferencesWindow, RowKind, RowSpec,
};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Rect, Ui};
use std::cell::RefCell;
use std::rc::Rc;

/// A setting label longer than the field is wide.
const LONG: &str = "Snap Vector Tools and Transforms to the Pixel Grid While Moving Them Across the Canvas";

struct Model;

impl PreferencesModel for Model {
    fn pages(&self) -> Vec<PageSpec<'_>> {
        vec![
            PageSpec::new("general", "General", vec![RowSpec::new("tips", "Show Tips", RowKind::Bool(true))]),
            PageSpec::new("tools", "Tools", vec![RowSpec::new("snap", LONG, RowKind::Bool(true))]),
            PageSpec::new("guides", "Guides, Grid & Slices", vec![RowSpec::new("grid", "Grid", RowKind::Bool(true))]),
        ]
    }
    fn set(&mut self, _: &str, _: PrefValue) {}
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

/// A window laid out as `layout`, opened on General, with the state it binds.
fn window(layout: PreferencesLayout) -> (Fixture, Rc<RefCell<PreferencesState>>) {
    let state = Rc::new(RefCell::new(PreferencesState::default()));
    state.borrow_mut().selected = "general".to_owned();
    let bound = state.clone();
    let mut model = Model;
    let mut fixture = Fixture::new(move |ui| {
        let mut state = bound.borrow_mut();
        let _ = PreferencesWindow::new(Bind::bound(&mut *state)).layout(layout).embedded().show(ui, &mut model);
    });
    fixture.room(egui::vec2(1200.0, 800.0)).settle();
    (fixture, state)
}

fn rect_of(fixture: &Fixture, label: &str) -> Rect {
    fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown")).rect
}

/// The name of the node that has the focus.
fn focused_name(fixture: &Fixture) -> Option<String> {
    let tree = fixture.tree();
    tree.name_of(tree.focused_key()).map(str::to_owned)
}

/// Whether `text` is painted inside `within` and not clipped away.
fn painted_in(fixture: &Fixture, text: &str, within: Rect) -> bool {
    fixture.texts().iter().any(|run| run.text == text && within.contains(run.rect.center()) && run.clip.contains(run.rect.center()))
}

#[trial]
fn the_classic_search_field_stands_in_the_title_bar_left_of_close() {
    let (fixture, _) = window(PreferencesLayout::Classic);
    let field = rect_of(&fixture, "Search settings");
    let close = rect_of(&fixture, "Close");
    let pages = rect_of(&fixture, "Pages");
    assert!(field.right() <= close.left(), "the field stands left of Close: {field:?} vs {close:?}");
    assert!(close.y_range().contains(field.center().y), "on Close's line, the title bar: {field:?} vs {close:?}");
    assert!(field.bottom() <= pages.top(), "above the page list, not over it in the body: {field:?} vs {pages:?}");
    assert!(field.width() > 4.0 * close.width(), "a search field's width, not a button's: {field:?}");
    assert!(painted_in(&fixture, "Search Preferences", field), "the placeholder reads Search Preferences and shows");
}

#[trial]
fn the_title_bar_field_has_the_focus_on_open_and_is_the_first_tab_stop() {
    let (mut fixture, _) = window(PreferencesLayout::Classic);
    assert_eq!(focused_name(&fixture).as_deref(), Some("Search settings"), "the field has the focus when the window opens");
    fixture.key(Key::Tab, Modifiers::SHIFT).settle();
    assert_ne!(focused_name(&fixture).as_deref(), Some("Close"), "Shift+Tab from the field wraps past Close: the field comes first");
    assert_ne!(focused_name(&fixture).as_deref(), Some("Search settings"), "Shift+Tab leaves the field");

    let (mut fixture, _) = window(PreferencesLayout::Classic);
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(focused_name(&fixture).as_deref(), Some("Close"), "Close is the next stop after the field");
}

#[trial]
fn typing_in_the_title_bar_field_filters_the_pages_and_opens_the_suggestions() {
    let (mut fixture, state) = window(PreferencesLayout::Classic);
    let field = fixture.by_label("Search settings").expect("the field");
    fixture.click(&field).type_text("grid").settle();
    assert_eq!(state.borrow().search, "grid", "the field writes the search");
    assert!(fixture.by_label("General").is_none(), "the page list drops the pages with no match");
    assert!(fixture.by_label("grid - see all results").is_some(), "the suggestion list opens under the field");
}

#[trial]
fn the_suggestion_list_is_as_wide_as_the_field_and_cuts_a_long_label() {
    let (mut fixture, _) = window(PreferencesLayout::Classic);
    let field = fixture.by_label("Search settings").expect("the field");
    fixture.click(&field).type_text("pixel").settle();
    let field = rect_of(&fixture, "Search settings");
    let list = fixture.by_role(Role::LIST_BOX).into_iter().find(|list| fixture.tree().name_of(list.node) == Some("Suggested settings"));
    let list = list.expect("the suggestion list").rect;
    assert!(list.width() <= field.width() + 1.0, "the list is no wider than the field: {list:?} vs {field:?}");
    let run = fixture.texts().iter().find(|run| run.text == LONG && list.contains(run.rect.left_center())).expect("the long setting is offered");
    assert!(run.elided && run.rect.right() <= list.right() + 1.0, "a label longer than the list ends in an ellipsis: {run:?} in {list:?}");
}

#[trial]
fn a_paged_window_keeps_its_field_over_the_page_list_after_close() {
    let (mut fixture, _) = window(PreferencesLayout::Paged);
    let field = rect_of(&fixture, "Search settings");
    let close = rect_of(&fixture, "Close");
    assert!(field.top() >= close.bottom(), "the field stays under the title bar: {field:?} vs {close:?}");
    assert!(painted_in(&fixture, "Search", field), "with the short placeholder");
    assert_eq!(focused_name(&fixture).as_deref(), Some("Search settings"));
    fixture.key(Key::Tab, Modifiers::SHIFT).settle();
    assert_eq!(focused_name(&fixture).as_deref(), Some("Close"), "a dialog with no title room keeps Close before its body");
}
