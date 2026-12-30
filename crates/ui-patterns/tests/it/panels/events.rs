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

/// The header's level counts stand the control gap (`space.gap.item`) off the level glyphs on both sides, so each
/// count reads as its own glyph's, not the next one's ('1⚠1').
#[trial]
fn the_level_counts_stand_apart_from_the_next_levels_glyph() {
    let gap = Rc::new(Cell::new(0.0_f32));
    let seen = gap.clone();
    let events = vec![
        LogEvent::new(1, EventLevel::Info, "Document", "Opened document", 0),
        LogEvent::new(2, EventLevel::Warning, "Render", "Skipped frame", 0),
        LogEvent::new(3, EventLevel::Error, "Save", "Save failed", 0),
    ];
    let mut fixture = Fixture::new(move |ui| {
        seen.set(craft_ui::runtime::env::Env::of(ui).tokens.space.gap.item);
        let mut state = EventLogState::default();
        let mut selection = Selection::<u64>::default();
        let _ = EventsPanel::new("Events", &events, Bind::bound(&mut state), Bind::bound(&mut selection), |_| "now".into()).show(ui);
    });
    fixture.room(egui::Vec2::new(600.0, 300.0)).settle();
    let mut counts: Vec<egui::Rect> = fixture.texts().iter().filter(|run| run.text == "1").map(|run| run.rect).collect();
    counts.sort_by(|a, b| a.left().total_cmp(&b.left()));
    assert_eq!(counts.len(), 3, "three counts: {counts:?}");
    for pair in counts.windows(2) {
        let between = pair[1].left() - pair[0].right();
        // A glyph and a control gap on each side of it.
        assert!(between >= 2.0 * gap.get() + 10.0, "a count stands {between} from the next count, past a glyph between gaps of {}", gap.get());
    }
}

/// Guards the Success count: the header counts every level an event can have, a success among them.
#[trial]
fn the_header_counts_successes() {
    let events = vec![
        LogEvent::new(1, EventLevel::Info, "Document", "Opened document", 0),
        LogEvent::new(2, EventLevel::Success, "Export", "Saved export", 0),
    ];
    let mut fixture = Fixture::new(move |ui| {
        let mut state = EventLogState::default();
        let mut selection = Selection::<u64>::default();
        let _ = EventsPanel::new("Events", &events, Bind::bound(&mut state), Bind::bound(&mut selection), |_| "now".into()).show(ui);
    });
    fixture.room(egui::Vec2::new(600.0, 300.0)).settle();
    assert!(fixture.by_label("1 success").is_some(), "the success is counted in the header");
    assert!(fixture.by_label("1 message").is_some(), "beside the message it does not count as");
}
