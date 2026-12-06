//! The events panel filters rows without filtering counts and follows the selected visible event.

use craft_behavior::Selection;
use craft_ui::contract::Bind;
use craft_ui::list::{EventLevel, EventLogState, LogEvent};
use craft_ui::patterns::panels::EventsPanel;
use craft_ui::testing::{Fixture, trial};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[trial]
fn the_events_panel_filters_counts_and_shows_details() {
    let state = Rc::new(RefCell::new(EventLogState::default()));
    let selection = Rc::new(RefCell::new(Selection::<u64>::default()));
    let cleared = Rc::new(Cell::new(false));
    let (held_state, held_selection, reported) = (state.clone(), selection.clone(), cleared.clone());
    let events = vec![
        LogEvent::new(1, EventLevel::Info, "Document", "Opened document", 0),
        LogEvent::new(2, EventLevel::Warning, "Render", "Skipped frame", 0),
        LogEvent::new(3, EventLevel::Error, "Save", "Save failed", 0),
    ];
    let mut fixture = Fixture::new(move |ui| {
        let mut state = held_state.borrow_mut();
        let mut selection = held_selection.borrow_mut();
        let out = EventsPanel::new("Events", &events, Bind::bound(&mut *state), Bind::bound(&mut *selection), |_| "a moment ago".into())
            .automation_key("events")
            .show(ui);
        reported.set(reported.get() || out.cleared);
    });
    fixture.settle();
    let info = fixture.by_label("Opened document, Info, a moment ago").expect("the info row");
    fixture.click(&info).settle();
    assert!(fixture.by_label("Opened document").is_some(), "the selected message is in the details pane");

    let filter = fixture.by_label("Show").expect("the filter");
    fixture.click(&filter).settle();
    let errors = fixture.by_label("Errors Only").expect("the errors option");
    fixture.click(&errors).settle();
    assert_eq!(state.borrow().min_level, EventLevel::Error);
    assert!(fixture.by_label("Opened document, Info, a moment ago").is_none(), "the info row is filtered");
    assert!(fixture.by_label("Opened document").is_none(), "a filtered selection has no details");
    let counts =
        fixture.tree().keys().into_iter().filter_map(|key| fixture.tree().numeric_of(key)).filter(|numeric| numeric.value == Some(1.0)).count();
    assert_eq!(counts, 3, "all three counts still include filtered events");

    let error = fixture.by_label("Save failed, Error, a moment ago").expect("the error row");
    fixture.click(&error).settle();
    assert!(fixture.by_label("Save failed").is_some(), "details follow the selected error");
    let clear = fixture.by_label("Clear All").expect("the clear button");
    fixture.click(&clear).settle();
    assert!(cleared.get(), "the clear request reaches the host");
}
