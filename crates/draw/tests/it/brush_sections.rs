//! The Brush Settings section list: a section the tool does not use shows greyed and takes no input, keeping its
//! stored states.

use craft_draw::ui::brush_settings::{BrushSection, BrushSectionEvent, BrushSectionList};
use craft_ui::contract::Bind;
use craft_ui::contract::tooltip::DELAY;
use craft_ui::testing::{Fixture, trial};
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const TIP: u8 = 0;
const TEXTURE: u8 = 1;
const DUAL: u8 = 2;
const COLOR: u8 = 3;
const TRANSFER: u8 = 4;
const NOISE: u8 = 5;

/// Brush Tip Shape, three panes with a box and a lock, Transfer, and a switch; Dual Brush, Color Dynamics and Noise are
/// on and unavailable when `greyed`.
fn sections(greyed: bool) -> Vec<BrushSection<u8>> {
    vec![
        BrushSection::pane(TIP, "Brush Tip Shape"),
        BrushSection::pane(TEXTURE, "Texture").enabled(false).locked(false),
        BrushSection::pane(DUAL, "Dual Brush").enabled(true).locked(false).available(!greyed),
        BrushSection::pane(COLOR, "Color Dynamics").enabled(true).locked(true).available(!greyed),
        BrushSection::pane(TRANSFER, "Transfer").enabled(false).locked(false),
        BrushSection::switch(NOISE, "Noise", true).locked(false).available(!greyed),
    ]
}

struct Host {
    greyed: Rc<Cell<bool>>,
    events: Rc<RefCell<Vec<BrushSectionEvent<u8>>>>,
    fixture: Fixture,
}

fn host() -> Host {
    let greyed = Rc::new(Cell::new(true));
    let events = Rc::new(RefCell::new(Vec::new()));
    let (shown_greyed, seen) = (Rc::clone(&greyed), Rc::clone(&events));
    let mut shown = TIP;
    let mut fixture = Fixture::new(move |ui| {
        let list = sections(shown_greyed.get());
        let out = BrushSectionList::new("Sections", &list, Bind::bound(&mut shown)).show(ui);
        // The host opens the page it is told of, as an app does.
        for event in &out.events {
            if let BrushSectionEvent::Select(key) = event {
                shown = *key;
            }
        }
        seen.borrow_mut().extend(out.events);
    });
    fixture.room(Vec2::new(320.0, 360.0)).settle();
    Host { greyed, events, fixture }
}

#[trial]
fn an_unavailable_section_shows_its_box_and_lock_disabled_and_comes_back() {
    let Host { greyed, fixture: mut f, .. } = host();
    for (name, unavailable) in [
        ("Enable Dual Brush", true),
        ("Lock: Dual Brush", true),
        ("Enable Color Dynamics", true),
        ("Noise", true),
        ("Enable Texture", false),
        ("Lock: Texture", false),
        ("Enable Transfer", false),
    ] {
        let target = f.by_label(name).unwrap_or_else(|| panic!("{name} stays shown"));
        assert_eq!(f.tree().is_disabled_key(target.node), unavailable, "{name}");
    }
    greyed.set(false);
    f.settle();
    for name in ["Enable Dual Brush", "Lock: Dual Brush", "Enable Color Dynamics", "Noise"] {
        let target = f.by_label(name).expect("the row's control");
        assert!(!f.tree().is_disabled_key(target.node), "{name} is live again once its section is available");
    }
}

#[trial]
fn clicks_on_an_unavailable_section_report_nothing() {
    let Host { events, fixture: mut f, .. } = host();
    for name in ["Dual Brush", "Enable Dual Brush", "Lock: Color Dynamics", "Noise"] {
        let target = f.by_label(name).unwrap_or_else(|| panic!("{name} shows"));
        f.click(&target).settle();
        assert!(events.borrow().is_empty(), "a click on {name} reported {:?}", events.borrow());
    }
    let texture = f.by_label("Texture").expect("an available row");
    f.click(&texture).settle();
    assert!(events.borrow().contains(&BrushSectionEvent::Select(TEXTURE)), "an available row still selects");
}

#[trial]
fn the_lead_steps_over_unavailable_sections() {
    let Host { events, fixture: mut f, .. } = host();
    let texture = f.by_label("Texture").expect("an available row");
    f.click(&texture).settle();
    events.borrow_mut().clear();
    f.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_eq!(events.borrow().as_slice(), [BrushSectionEvent::Select(TRANSFER)], "Down from Texture skips the greyed panes");
}

fn secondary_click(f: &mut Fixture, at: Pos2) {
    secondary_drift(f, at, at);
}

/// A secondary press at `from` whose release is at `to`.
fn secondary_drift(f: &mut Fixture, from: Pos2, to: Pos2) {
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
    f.frame(vec![Event::PointerMoved(from)]);
    f.frame(vec![button(from, true)]);
    f.frame(vec![Event::PointerMoved(to)]);
    f.frame(vec![button(to, false)]);
    f.settle();
}

/// A secondary press and release at `at`, with the pointer moving on to `then` in the pass of the release.
fn secondary_click_then_move(f: &mut Fixture, at: Pos2, then: Pos2) {
    let button = |pressed| Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
    f.frame(vec![Event::PointerMoved(at)]);
    f.frame(vec![button(true)]);
    f.frame(vec![button(false), Event::PointerMoved(then)]);
    f.settle();
}

#[trial]
fn a_secondary_click_on_a_pane_label_opens_the_pane_and_turns_it_on() {
    let Host { greyed, events, fixture: mut f } = host();
    greyed.set(false);
    f.settle();
    let label = |f: &Fixture, name: &str| f.by_label(name).unwrap_or_else(|| panic!("{name} shows")).rect.center();

    let texture = label(&f, "Texture");
    secondary_click(&mut f, texture);
    let on = BrushSectionEvent::Enable { key: TEXTURE, on: true };
    assert_eq!(events.borrow().as_slice(), [BrushSectionEvent::Select(TEXTURE), on.clone()]);

    // The page of a section that is off is already open.
    events.borrow_mut().clear();
    secondary_click(&mut f, texture);
    assert_eq!(events.borrow().as_slice(), [on]);

    events.borrow_mut().clear();
    let dual = label(&f, "Dual Brush");
    secondary_click(&mut f, dual);
    assert_eq!(events.borrow().as_slice(), [BrushSectionEvent::Select(DUAL)], "a section that is on stays on");
}

#[trial]
fn a_secondary_click_on_a_box_a_lock_a_switch_or_a_greyed_row_reports_nothing() {
    let Host { greyed, events, fixture: mut f } = host();
    for (off, names) in [(true, &["Dual Brush"][..]), (false, &["Enable Texture", "Lock: Texture", "Noise"][..])] {
        greyed.set(off);
        f.settle();
        for name in names {
            let at = f.by_label(name).unwrap_or_else(|| panic!("{name} shows")).rect.center();
            secondary_click(&mut f, at);
            assert!(events.borrow().is_empty(), "a secondary click on {name} reported {:?}", events.borrow());
        }
    }
}

/// A secondary click is a press and release on one row and column: a drift across an edge, within click slop, turns no
/// section on. Nor does a click that the pointer leaves for the next one in the pass of its release.
#[trial]
fn a_secondary_press_and_release_on_different_rows_or_columns_turns_nothing_on() {
    let Host { greyed, events, fixture: mut f } = host();
    greyed.set(false);
    f.settle();
    let centre = |f: &Fixture, name: &str| f.by_label(name).unwrap_or_else(|| panic!("{name} shows")).rect.center();
    let turned_on = || events.borrow_mut().drain(..).any(|event| matches!(event, BrushSectionEvent::Enable { .. }));
    // From a box to its label, and from a section that is on to the one below it that is off.
    for (silent, turns_on) in [("Enable Texture", "Texture"), ("Color Dynamics", "Transfer")] {
        let from = centre(&f, silent);
        let to = centre(&f, turns_on);
        let step = if silent == "Color Dynamics" { Vec2::new(0.0, (to.y - from.y).signum()) } else { Vec2::new((to.x - from.x).signum(), 0.0) };
        // The last point before the edge: a click one point further turns the section on.
        let mut edge = from;
        loop {
            secondary_click(&mut f, edge + step);
            if turned_on() {
                break;
            }
            edge += step;
            assert!((edge - from).length() < (to - from).length(), "no edge between {silent} and {turns_on}");
        }
        secondary_drift(&mut f, edge, edge + step);
        assert!(!turned_on(), "a drift from {silent} onto {turns_on}");
        // Pressed and released on the one that turns nothing on, with the pointer ending the pass of the release on the
        // other: the request names the other, but the click was not on it.
        secondary_click_then_move(&mut f, edge, edge + step);
        assert!(!turned_on(), "a click on {silent} that the pointer leaves for {turns_on} in the pass of its release");
    }
}

/// The tooltip of the control named `label`: what the list adds while the pointer rests on it.
fn tooltip(fixture: &mut Fixture, label: &str) -> String {
    fixture.frame(vec![Event::PointerGone]);
    fixture.advance(DELAY);
    fixture.settle();
    let target = fixture.by_label(label).unwrap_or_else(|| panic!("{label} shows"));
    let before: Vec<String> = fixture.texts().iter().map(|run| run.text.clone()).collect();
    fixture.frame(vec![Event::PointerMoved(target.rect.center())]);
    fixture.advance(DELAY);
    fixture.settle();
    let added: Vec<String> = fixture.texts().iter().map(|run| run.text.clone()).filter(|text| !before.contains(text)).collect();
    added.join(" ")
}

#[trial]
fn each_locks_tooltip_names_its_section_and_the_link_row_has_one() {
    let mut fixture = Fixture::new(|ui| {
        let list = sections(false);
        let mut shown = TIP;
        let _ = BrushSectionList::new("Sections", &list, Bind::bound(&mut shown)).link_row().show(ui);
    });
    fixture.room(Vec2::new(320.0, 360.0)).settle();
    for (name, closed) in [("Texture", false), ("Dual Brush", false), ("Color Dynamics", true), ("Transfer", false), ("Noise", false)] {
        let tip = tooltip(&mut fixture, &format!("Lock: {name}"));
        assert!(tip.contains(name), "the lock of {name} names it: {tip}");
        assert_eq!(tip.starts_with("Unlock"), closed, "{name}: only a closed lock says that a click unlocks: {tip}");
    }
    let tip = tooltip(&mut fixture, "Brushes");
    assert!(tip.contains("Brushes panel"), "the link row says what it opens: {tip}");
}
