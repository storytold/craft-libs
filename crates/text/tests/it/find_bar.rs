//! The find bar over a test-held query: asking for the bar again selects its query, so typing replaces it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_text::find::{FindMatches, FindOptions};
use craft_text::ui::find::{FindBar, FindBarState};
use craft_ui::testing::{Fixture, trial};
use egui::{Event, ImeEvent, Key, Modifiers};

struct Bar {
    fixture: Fixture,
    query: Rc<RefCell<String>>,
    state: Rc<RefCell<FindBarState>>,
    /// The next frame runs a second pass.
    discard: Rc<Cell<bool>>,
}

impl Bar {
    fn new() -> Self {
        let query = Rc::new(RefCell::new(String::new()));
        let state = Rc::new(RefCell::new(FindBarState::default()));
        let discard = Rc::new(Cell::new(false));
        let (shown_query, shown_state, shown_discard) = (Rc::clone(&query), Rc::clone(&state), Rc::clone(&discard));
        let mut options = FindOptions::default();
        let mut matches = FindMatches::new(0);
        let fixture = Fixture::new(move |ui| {
            if shown_discard.take() {
                ui.ctx().request_discard("the trial reruns the pass");
            }
            FindBar::new(&mut shown_query.borrow_mut(), &mut options, &mut matches).state(&mut shown_state.borrow_mut()).show(ui);
        });
        Bar { fixture, query, state, discard }
    }

    /// Cmd+F: the app asks for the bar.
    fn ask(&mut self) {
        self.ask_in(false);
    }

    /// Cmd+F, in a frame that runs a second pass when `rerun`.
    fn ask_in(&mut self, rerun: bool) {
        self.discard.set(rerun);
        self.state.borrow_mut().open();
        self.fixture.frame(Vec::new()).settle();
        assert!(!self.state.borrow().is_opening(), "the query field took the focus request");
    }

    fn query(&self) -> String {
        self.query.borrow().clone()
    }
}

/// An unchanged query must not request another search and discard a user's selected match.
#[trial]
fn settling_a_typed_query_does_not_request_the_same_search_again() {
    let query = Rc::new(RefCell::new(String::new()));
    let replacement = Rc::new(RefCell::new(String::new()));
    let searches = Rc::new(Cell::new(0));
    let (shown_query, shown_replacement, shown_searches) = (Rc::clone(&query), Rc::clone(&replacement), Rc::clone(&searches));
    let mut options = FindOptions::default();
    let mut matches = FindMatches::new(0);
    let mut state = FindBarState::default();
    state.open_replace();
    let mut open = true;
    let mut fixture = Fixture::new(move |ui| {
        let before = shown_query.borrow().clone();
        let previous_options = options;
        let out = FindBar::new(&mut shown_query.borrow_mut(), &mut options, &mut matches)
            .state(&mut state)
            .replace(&mut shown_replacement.borrow_mut(), &mut open)
            .show(ui);
        if out.search && *shown_query.borrow() == before && options == previous_options {
            shown_searches.set(shown_searches.get() + 1);
        }
    });
    fixture.frame(Vec::new()).settle();
    fixture.type_text("cat");
    *replacement.borrow_mut() = "dog".into();
    fixture.key(Key::Tab, Modifiers::NONE);
    for _ in 0..8 {
        fixture.frame(Vec::new());
    }
    assert_eq!(&*query.borrow(), "cat");
    assert_eq!(searches.get(), 0, "the unchanged query did not ask for another search");
}

#[trial]
fn asking_for_the_bar_again_selects_its_query_unless_a_composition_runs() {
    let mut bar = Bar::new();
    bar.ask();
    bar.fixture.type_text("cat").settle();
    assert_eq!(bar.query(), "cat");

    bar.ask();
    bar.fixture.type_text("dog").settle();
    assert_eq!(bar.query(), "dog", "with the field holding the keyboard, typing replaces the selected query");

    // The first pass serves the request; the rerun pass asks nothing and keeps the selection it applies.
    bar.ask_in(true);
    bar.fixture.type_text("owl").settle();
    assert_eq!(bar.query(), "owl", "a frame that runs twice still selects the query once");

    let field = bar.fixture.focused();
    bar.fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert_ne!(bar.fixture.focused(), field, "the field lost the keyboard to the next stop");
    bar.ask();
    bar.fixture.type_text("cat").settle();
    assert_eq!(bar.query(), "cat", "the focus-gain caret does not undo the select");

    bar.fixture.frame(vec![Event::Ime(ImeEvent::Preedit { text: "ka".to_owned(), active_range_chars: Some(0..2) })]).settle();
    // Selecting the query here would make the commit replace all of it.
    bar.ask();
    bar.fixture.frame(vec![Event::Ime(ImeEvent::Commit("か".to_owned()))]).settle();
    assert_eq!(bar.query(), "catか", "a request during a composition is dropped");

    bar.ask();
    bar.fixture.type_text("dog").settle();
    assert_eq!(bar.query(), "dog", "after the commit the next request selects the query again");
}

// Production's find field is a plain integrated one: no clear button beside the text, and Escape still clears it.
#[trial]
fn the_find_field_has_no_clear_button_and_escape_clears_it() {
    let mut bar = Bar::new();
    bar.ask();
    bar.fixture.type_text("cat");
    bar.fixture.frame(Vec::new()).settle();
    assert_eq!(bar.query(), "cat");
    assert!(bar.fixture.by_label("Clear").is_none(), "no clear button beside the text");
    bar.fixture.key(Key::Escape, Modifiers::NONE);
    bar.fixture.frame(Vec::new()).settle();
    assert_eq!(bar.query(), "", "Escape clears the query");
}

/// The host sees a new match only when the bar reports a step, as a document viewer does.
struct NumberedBar {
    fixture: Fixture,
    stepped: Rc<Cell<Option<usize>>>,
    closed: Rc<Cell<bool>>,
    palette: Rc<Cell<bool>>,
}

impl NumberedBar {
    fn new(editable: bool) -> Self {
        use craft_ui::contract::Bind;
        use craft_ui::menu::{SearchIndex, SearchWords, Synonyms};
        use craft_ui::patterns::panels::CommandPalette;
        use craft_ui::runtime::commands::{AppCatalog, CommandInput, CommandSet as _};
        use craft_ui::runtime::env::Env;

        let stepped = Rc::new(Cell::new(None));
        let closed = Rc::new(Cell::new(false));
        let palette = Rc::new(Cell::new(false));
        let (picked, dismissed, commands) = (stepped.clone(), closed.clone(), palette.clone());
        let mut query = "cat".to_owned();
        let mut options = FindOptions::default();
        let mut matches = FindMatches::new(0);
        matches.set_page(0, (0..8).map(|i| (i * 4)..(i * 4 + 3)).collect::<Vec<_>>());
        matches.pick(0);
        let mut fixture = Fixture::new(move |ui| {
            let out = FindBar::new(&mut query, &mut options, &mut matches).editable_match_number(editable).show(ui);
            if out.stepped {
                picked.set(matches.current());
            }
            dismissed.set(dismissed.get() || out.closed);
            let mut open = commands.get();
            if open {
                let env = Env::of(ui);
                let view = env.view();
                let index = SearchIndex::new(&view, &[], &Synonyms::of(&view.words::<SearchWords>()));
                CommandPalette::new("Commands", &[], &index, Bind::bound(&mut open)).show(ui);
                commands.set(open);
            }
        });
        let catalog = AppCatalog::new(craft_text::ui::find::FindStep::defs().expect("valid Find commands"), 1).expect("valid Find catalog");
        fixture.os(craft_host::target::Os::Linux).commands(CommandInput::new().catalog(catalog));
        fixture.room(egui::vec2(900.0, 300.0)).settle();
        Self { fixture, stepped, closed, palette }
    }

    fn number(&self) -> craft_ui::testing::Target {
        self.fixture.by_label("Match number").expect("Find offers an editable match number")
    }

    fn type_number(&mut self, text: &str) {
        let number = self.number();
        self.fixture.click(&number).settle();
        self.fixture.key(Key::A, Modifiers::COMMAND).type_text(text).settle();
    }
}

#[trial]
fn the_find_counter_can_opt_in_to_an_editable_number() {
    use craft_ui::runtime::access::Role;

    let default = NumberedBar::new(false);
    assert!(default.fixture.by_label("Match number").is_none(), "match numbers are plain text by default");

    let mut bar = NumberedBar::new(true);
    let number = bar.number();
    assert_eq!(bar.fixture.tree().role_of(number.node), Some(Role::TEXT_INPUT));
    assert_eq!(bar.fixture.tree().value_of(number.node), Some("1"));
    assert!(!bar.fixture.tree().is_disabled_key(number.node));
    let find = bar.fixture.by_label("Find text").expect("the query field");
    bar.fixture.click(&find).settle().key(Key::Tab, Modifiers::NONE).settle();
    bar.fixture.type_text("5").settle();
    assert_eq!(bar.fixture.tree().value_of(bar.number().node), Some("5"), "typing from Tab replaces the number");
    assert_eq!(bar.stepped.get(), None, "typing alone does not move the match");
    bar.fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(bar.stepped.get(), Some(4), "Enter jumps to the typed one-based match");

    for invalid in ["0", "9", "cat", "2.5"] {
        bar.stepped.set(None);
        bar.type_number(invalid);
        bar.fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(bar.stepped.get(), None, "{invalid:?} does not move the match");
        assert_eq!(bar.fixture.tree().value_of(bar.number().node), Some("5"), "the counter returns to the selected match");
    }

    bar.type_number("2");
    bar.fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(!bar.closed.get(), "Escape in the number does not close Find");
    assert_eq!(bar.stepped.get(), None, "Escape abandons the draft");
    assert_eq!(bar.fixture.tree().value_of(bar.number().node), Some("5"));
    assert_eq!(bar.fixture.tree().value_of(find.node), Some("cat"), "the query is kept");
    assert_eq!(bar.fixture.tree().focused_key(), find.node, "the query takes focus again");
    let number = bar.number();
    bar.fixture.click(&number).settle().key(Key::Escape, Modifiers::NONE).settle();
    assert!(!bar.closed.get(), "Escape on an untouched number also keeps Find open");
    assert_eq!(bar.fixture.tree().focused_key(), find.node);

    bar.type_number("2");
    bar.fixture.key(Key::G, Modifiers::CTRL | Modifiers::COMMAND).settle();
    let fired = craft_ui::runtime::frame::take_output(bar.fixture.ctx()).fired;
    assert!(fired.iter().any(|event| event.command.id == "find.next"), "Ctrl+G reaches the host while typing a number");
    assert_eq!(bar.stepped.get(), None, "the shortcut does not submit the draft");

    bar.fixture.key(Key::Escape, Modifiers::NONE).settle();
    bar.fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(bar.stepped.get(), Some(5), "Enter in the query still steps to the next match");
}

#[trial]
fn an_open_palette_gets_escape_after_the_find_number_had_focus() {
    let mut bar = NumberedBar::new(true);
    bar.type_number("2");
    bar.palette.set(true);
    bar.fixture.frame(Vec::new());
    assert!(bar.palette.get(), "the command palette opened");
    bar.fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(!bar.palette.get(), "the palette receives Escape");
    assert!(!bar.closed.get(), "Find stays open under the palette");
    assert_eq!(bar.stepped.get(), None, "the unfinished number never jumps");
    assert_eq!(bar.fixture.tree().value_of(bar.number().node), Some("1"));
}

#[trial]
fn the_editable_match_number_follows_the_translated_counter_order() {
    use craft_ui::runtime::env::{Word, WordRows, WordsOverride, with_env};

    let words = WordRows::new()
        .row(Word::keyed("find.count", "{c} of {n}{more}"), "Total {n}{more}, résultat {c}")
        .row(Word::keyed("find.matchNumber", "Match number"), "Numéro du résultat");
    let mut matches = FindMatches::new(0);
    matches.set_page(0, vec![0..3, 4..7]);
    matches.pick(0);
    let mut query = "cat".to_owned();
    let mut options = FindOptions::default();
    let mut fixture = Fixture::new(move |ui| {
        with_env(
            ui,
            |env| env.words = Some(WordsOverride::Overlay(words.clone())),
            |ui| {
                FindBar::new(&mut query, &mut options, &mut matches).editable_match_number(true).show(ui);
            },
        );
    });
    fixture.room(egui::vec2(900.0, 300.0)).settle();
    let number = fixture.by_label("Numéro du résultat").expect("the match field has its translated name");
    let prefix = fixture.texts().iter().find(|text| text.text.contains("Total 2, résultat")).expect("the translated counter prefix");
    assert!(prefix.rect.right() <= number.rect.left(), "the field follows the label when {c} is last", c = "{c}");
}
