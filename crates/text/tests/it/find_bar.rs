//! The find bar over a test-held query: asking for the bar again selects its query, so typing replaces it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_text::find::{FindMatches, FindOptions};
use craft_text::ui::find::{FindBar, FindBarState};
use craft_ui::contract::{Role, ShowContainer as _};
use craft_ui::layout_components::Stack;
use craft_ui::runtime::commands::CommandScope;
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

/// The count can change after the pointer reaches an arrow and before the press.
/// Even when no layout pass is left to settle the frame, the same position must
/// still hit the same arrow (PdfCraft #11331).
#[trial]
fn the_arrows_stay_under_the_pointer_as_matches_arrive() {
    use craft_behavior::overlay::Align;
    use craft_ui::canvas_controls::TaskBar;
    use craft_ui::testing::canvas_story::on_canvas;

    let total = Rc::new(Cell::new((0usize, 37usize)));
    let shown = Rc::clone(&total);
    let mut query = String::new();
    let mut options = FindOptions::default();
    let mut fixture = Fixture::new(move |ui| {
        let (n, searched) = shown.get();
        let mut matches = FindMatches::new(0);
        matches.set_page(0, (0..n).map(|i| i * 4..i * 4 + 3).collect::<Vec<_>>());
        let _ = on_canvas(ui, |ui, area, _| {
            TaskBar::at_edge("Find", Align::End).show(ui, area, |ui, _| {
                FindBar::new(&mut query, &mut options, &mut matches).progress(searched, 400).show(ui);
            })
        });
    });
    fixture.room(egui::vec2(480.0, 400.0));
    fixture.settle();
    let field = fixture.by_label("Find text").expect("search field");
    assert!(fixture.by_role(Role::LABEL).is_empty(), "no count is announced for an empty query");
    let targets = ["Find text", "Find Previous", "Find Next"].map(|name| (name, fixture.by_label(name).expect("Find control").rect.center()));
    fixture.click(&field).type_text("the").settle();
    fixture.ctx().options_mut(|options| options.max_passes = std::num::NonZeroUsize::MIN);
    for (n, searched, label) in [
        (0, 37, "Searching… 37/400"),
        (0, 400, "No matches"),
        (3, 400, "1 of 3"),
        (10, 200, "1 of 10+"),
        (1400, 400, "1 of 1,400"),
        (12345, 400, "1 of 12,345"),
    ] {
        total.set((n, searched));
        fixture.frame(Vec::new());
        assert!(fixture.by_label(label).is_some(), "missing full accessible count: {label}");
        for (name, point) in targets {
            let current = fixture.by_label(name).expect("Find control").rect;
            assert!(current.center().distance(point) <= 1.0, "{name} moved away from {point:?} to {current:?} at {label}");
        }
    }
}

#[trial]
fn a_click_aimed_at_next_still_steps_when_more_matches_arrive() {
    let current = Rc::new(Cell::new(None));
    let seen = Rc::clone(&current);
    let more = Rc::new(Cell::new(false));
    let arrived = Rc::clone(&more);
    let mut query = "the".to_owned();
    let mut options = FindOptions::default();
    let mut matches = FindMatches::new(0);
    matches.set_page(0, vec![0..3, 10..13, 20..23]);
    let mut fixture = Fixture::new(move |ui| {
        if arrived.take() {
            matches.set_page(1, (0..1400).map(|i| i * 4..i * 4 + 3).collect::<Vec<_>>());
        }
        Stack::new().command_scope(CommandScope::APP).show(ui, |ui, _| {
            FindBar::new(&mut query, &mut options, &mut matches).show(ui);
        });
        seen.set(matches.current());
    });
    fixture.frame(Vec::new()).settle();
    fixture.ctx().options_mut(|options| options.max_passes = std::num::NonZeroUsize::MIN);
    let next = fixture.by_label("Find Next").expect("next arrow");
    let start = current.get().expect("current match");
    // The pointer has reached Next when another page finishes searching.
    fixture.frame(vec![Event::PointerMoved(next.rect.center())]);
    more.set(true);
    fixture.frame(Vec::new());
    assert!(fixture.by_label("1 of 1,403").is_some());
    fixture.press(&next).release(&next);
    craft_ui::runtime::frame::take_output(fixture.ctx());
    fixture.settle();
    assert_eq!(current.get(), Some(start + 1), "the click still advances one match");
}
