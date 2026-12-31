//! The access keys of the classic window's Prev and Next buttons: Alt+N and Alt+P step through the pages on every
//! page and while the search field holds the keys, and macOS keeps typing the letter instead.

use craft_host::target::Os;
use craft_ui::contract::Bind;
use craft_ui::patterns::preferences::{
    GroupSpec, PageSpec, PrefValue, PreferencesDraft, PreferencesLayout, PreferencesModel, PreferencesState, PreferencesWindow, RowKind, RowSpec,
};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Ui};
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Default)]
struct Model {
    draft: bool,
    saved: bool,
}

impl PreferencesModel for Model {
    fn pages(&self) -> Vec<PageSpec<'_>> {
        vec![
            PageSpec::new("general", "General", vec![RowSpec::new("snap", "Snap", RowKind::Bool(self.draft))]),
            PageSpec::new("tools", "Tools", Vec::new())
                .group(GroupSpec::new(Some("Options"), vec![RowSpec::new("tips", "Show Tips", RowKind::Bool(true))])),
            PageSpec::new("type", "Type", vec![RowSpec::new("fonts", "Font Previews", RowKind::Bool(true))]),
        ]
    }
    fn set(&mut self, _: &str, value: PrefValue) {
        if let PrefValue::Bool(value) = value {
            self.draft = value;
        }
    }
    fn custom_row(&mut self, _: &mut Ui, _: &str) -> bool {
        false
    }
    fn custom_page(&mut self, _: &mut Ui, _: &str) -> bool {
        false
    }
    fn reset_page(&mut self, _: &str) {
        self.draft = false;
    }
}

impl PreferencesDraft for Model {
    fn differs(&self) -> bool {
        self.draft != self.saved
    }
    fn apply(&mut self) -> Result<(), String> {
        self.saved = self.draft;
        Ok(())
    }
    fn cancel(&mut self) {
        self.draft = self.saved;
    }
}

/// A classic window over a fresh model, opened on `page`, with the state it binds.
fn classic(page: &str, os: Os) -> (Fixture, Rc<RefCell<PreferencesState>>) {
    let model = Rc::new(RefCell::new(Model::default()));
    let state = Rc::new(RefCell::new(PreferencesState::default()));
    state.borrow_mut().selected = page.to_string();
    let (shown, bound) = (model.clone(), state.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut state = bound.borrow_mut();
        let _ = PreferencesWindow::new(Bind::bound(&mut *state)).layout(PreferencesLayout::Classic).embedded().show(ui, &mut *shown.borrow_mut());
    });
    fixture.os(os);
    fixture.settle();
    (fixture, state)
}

/// Clicks the search field, so the field is the stop that holds the keys, as it is when the window opens.
fn focus_search(fixture: &mut Fixture) {
    let field = fixture.by_label("Search settings").expect("the search field");
    fixture.click(&field).settle();
    assert!(fixture.focused().is_some(), "the search field holds focus");
}

/// The focused search field owns the plain letters, so a letter typed there is a filter, not a step.
#[trial]
fn alt_n_and_alt_p_step_pages_while_the_search_field_holds_the_keys() {
    let (mut fixture, state) = classic("general", Os::Windows);
    focus_search(&mut fixture);
    fixture.key(Key::N, Modifiers::ALT).settle();
    assert_eq!(state.borrow().selected, "tools", "Alt+N shows the next page");
    assert!(state.borrow().search.is_empty(), "Alt+N types nothing into the search field");
    fixture.key(Key::P, Modifiers::ALT).settle();
    assert_eq!(state.borrow().selected, "general", "Alt+P shows the previous page");
    assert!(state.borrow().search.is_empty(), "Alt+P types nothing into the search field");
    fixture.type_text("n").settle();
    assert_eq!(state.borrow().search, "n", "the field keeps taking plain letters after the steps");
}

/// Alt+P on the first listed page wraps to the last one, and the page list follows; the same on every page.
#[trial]
fn alt_p_wraps_to_the_last_page_and_the_page_list_follows() {
    let (mut fixture, state) = classic("general", Os::Linux);
    focus_search(&mut fixture);
    fixture.key(Key::P, Modifiers::ALT).settle();
    assert_eq!(state.borrow().selected, "type", "Alt+P on the first page shows the last");
    assert!(fixture.by_label("Font Previews").is_some(), "the page Alt+P picked is shown");
    assert!(fixture.by_label("Type").is_some(), "the page list still names the shown page");
}

/// A classic window on `page` whose search hides every page.
fn classic_listing_nothing(page: &str) -> (Fixture, Rc<RefCell<PreferencesState>>) {
    let (mut fixture, state) = classic(page, Os::Windows);
    state.borrow_mut().search = "zzz".to_string();
    fixture.settle();
    (fixture, state)
}

/// With the search hiding every page, Alt+N and Alt+P act as a Next and Prev press do: the search clears and the
/// window leaves the page it was on for the one the button picks. The letter reaches the button, never the field.
#[trial]
fn alt_letters_clear_the_search_and_step_like_prev_and_next_when_the_search_lists_no_page() {
    for (key, button) in [(Key::N, "Next"), (Key::P, "Prev")] {
        let (mut pressed, by_button) = classic_listing_nothing("type");
        let step = pressed.by_label(button).expect("the step button");
        pressed.click(&step).settle();

        let (mut fixture, state) = classic_listing_nothing("type");
        focus_search(&mut fixture);
        fixture.key(key, Modifiers::ALT).settle();
        assert!(state.borrow().search.is_empty(), "Alt+{key:?} clears the search and types nothing into it");
        assert_ne!(state.borrow().selected, "type", "Alt+{key:?} leaves the page the window was on");
        assert_eq!(state.borrow().selected, by_button.borrow().selected, "Alt+{key:?} picks the page {button} picks");
    }
}

/// macOS has no Alt access key: Option with a letter is a typed character there, so the page stays where it is.
/// Guard test, passes before and after the change.
#[trial]
fn on_macos_alt_with_a_letter_is_not_an_access_key() {
    let (mut fixture, state) = classic("general", Os::Mac);
    focus_search(&mut fixture);
    fixture.key(Key::N, Modifiers::ALT).settle();
    assert_eq!(state.borrow().selected, "general", "Alt+N leaves the page shown on macOS");
}

/// The underlined text of a frame's shapes, each with the text it is part of.
fn underlined(shapes: &[egui::Shape]) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for shape in shapes {
        if let egui::Shape::Text(text) = shape {
            let job = &text.galley.job;
            for section in job.sections.iter().filter(|section| !section.format.underline.is_empty()) {
                found.push((job.text[section.byte_range.start.0..section.byte_range.end.0].to_owned(), job.text.clone()));
            }
        }
    }
    found
}

/// Holding Alt underlines the N of Next and the P of Prev (storytold/photocraft#18246); releasing it, and on macOS
/// holding Option, shows no underline on them.
#[trial]
fn holding_alt_underlines_the_access_letters_of_next_and_prev() {
    let (mut fixture, _) = classic("general", Os::Windows);
    let on_steps = |shown: &[(String, String)]| shown.iter().filter(|(_, text)| text == "Next" || text == "Prev").cloned().collect::<Vec<_>>();
    assert!(on_steps(&underlined(&fixture.frame_shapes())).is_empty(), "no underline without Alt");
    fixture.hold(Modifiers::ALT);
    let shown = on_steps(&underlined(&fixture.frame_shapes()));
    assert!(shown.contains(&("N".to_owned(), "Next".to_owned())), "Next underlines its N: {shown:?}");
    assert!(shown.contains(&("P".to_owned(), "Prev".to_owned())), "Prev underlines its P: {shown:?}");
    fixture.hold(Modifiers::NONE);
    assert!(on_steps(&underlined(&fixture.frame_shapes())).is_empty(), "releasing Alt drops the underlines");

    let (mut mac, _) = classic("general", Os::Mac);
    mac.hold(Modifiers::ALT);
    assert!(on_steps(&underlined(&mac.frame_shapes())).is_empty(), "macOS underlines nothing while Option is held");
}
