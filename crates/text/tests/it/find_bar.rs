//! The find bar over a test-held query: asking for the bar again selects its query, so typing replaces it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_text::find::{FindMatches, FindOptions};
use craft_text::ui::find::{FindBar, FindBarState};
use craft_ui::contract::{Role, ShowContainer as _};
use craft_ui::layout_components::Stack;
use craft_ui::runtime::commands::CommandScope;
use craft_ui::testing::input::key_press;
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

/// A click whose frame ends with the app reading the frame's output, as a host does: a command the click fired in that
/// frame and nothing took is the app's then, and no pass of the frame is left to take it.
fn press_release(fixture: &mut Fixture, target: &craft_ui::testing::Target) {
    fixture.press(target).release(target);
    craft_ui::runtime::frame::take_output(fixture.ctx());
    fixture.settle();
}

/// The Previous and Next buttons step through the matches like Enter and the step chords do.
#[trial]
fn the_previous_and_next_buttons_step_one_match() {
    let current = Rc::new(Cell::new(None::<usize>));
    let seen = Rc::clone(&current);
    let mut query = "the".to_owned();
    let mut options = FindOptions::default();
    let mut matches = FindMatches::new(0);
    let ranges = vec![0..3, 10..13, 20..23];
    let count = ranges.len();
    matches.set_page(0, ranges);
    let mut fixture = Fixture::new(move |ui| {
        // The app shell's root is the app-scope instance the bar's step commands are routed to.
        Stack::new().command_scope(CommandScope::APP).show(ui, |ui, _| {
            FindBar::new(&mut query, &mut options, &mut matches).show(ui);
        });
        seen.set(matches.current());
    });
    fixture.frame(Vec::new()).settle();
    // One pass a frame, as a host frame whose layout settles has (#9167): a command the click fires after the bar's
    // first take has no second pass to reach the bar in.
    fixture.ctx().options_mut(|options| options.max_passes = std::num::NonZeroUsize::MIN);
    let button = |fixture: &Fixture, name: &str| {
        fixture.by_role(Role::BUTTON).into_iter().find(|button| fixture.tree().name_of(button.node) == Some(name)).expect("the button shows")
    };
    let start = current.get().expect("a match is current");
    // Exact indices are deliberate: "steps by exactly one" is the behaviour under test.
    let at = |offset: usize| Some((start + offset) % count);
    let next = button(&fixture, "Find Next");
    press_release(&mut fixture, &next);
    assert_eq!(current.get(), at(1), "Find Next moved exactly one match on");
    let previous = button(&fixture, "Find Previous");
    press_release(&mut fixture, &previous);
    assert_eq!(current.get(), Some(start), "Find Previous moved exactly one match back");
    press_release(&mut fixture, &previous);
    assert_eq!(current.get(), at(count - 1), "Find Previous from the start wraps to the last match");
}

/// Enter in the find field steps to the next match and Shift+Enter to the previous one, by the Shift the Enter was
/// pressed with: a slow frame also holds the Shift that comes up after the Enter, or goes down for the next key.
#[trial]
fn enter_steps_by_the_shift_it_was_pressed_with() {
    let current = Rc::new(Cell::new(None::<usize>));
    let seen = Rc::clone(&current);
    let (mut query, mut options, mut matches) = ("the".to_owned(), FindOptions::default(), FindMatches::new(0));
    matches.set_page(0, vec![0..3, 10..13, 20..23]);
    let mut fixture = Fixture::new(move |ui| {
        FindBar::new(&mut query, &mut options, &mut matches).show(ui);
        seen.set(matches.current());
    });
    fixture.settle().key(Key::Tab, Modifiers::NONE).settle();
    let start = current.get().expect("a match is current");
    // With three matches a step on and a step back lead to different ones.
    let at = |offset: usize| Some((start + offset) % 3);
    fixture.frame(vec![key_press(Key::Enter, Modifiers::NONE), Event::ModifiersChanged(Modifiers::SHIFT)]).settle();
    assert_eq!(current.get(), at(1), "Enter steps to the next match when Shift goes down after it");
    fixture.frame(vec![key_press(Key::Enter, Modifiers::SHIFT), Event::ModifiersChanged(Modifiers::NONE)]).settle();
    assert_eq!(current.get(), at(0), "Shift+Enter steps to the previous match when Shift comes up after it");
}
