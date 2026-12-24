//! The Brush Settings section list: a section the tool does not use shows greyed and takes no input, keeping its
//! stored states.

use craft_draw::ui::brush_settings::{BrushSection, BrushSectionEvent, BrushSectionList};
use craft_ui::contract::Bind;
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
    let button = |pressed| Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
    f.frame(vec![Event::PointerMoved(at)]);
    f.frame(vec![button(true)]);
    f.frame(vec![button(false)]);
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
    assert_eq!(events.borrow().iter().filter(|event| **event == on).count(), 1, "turned on once: {:?}", events.borrow());
    assert!(events.borrow().contains(&BrushSectionEvent::Select(TEXTURE)), "{:?}", events.borrow());

    // The page of a section that is off is already open.
    events.borrow_mut().clear();
    secondary_click(&mut f, texture);
    assert!(events.borrow().contains(&on), "{:?}", events.borrow());

    events.borrow_mut().clear();
    let dual = label(&f, "Dual Brush");
    secondary_click(&mut f, dual);
    assert!(events.borrow().contains(&BrushSectionEvent::Select(DUAL)), "{:?}", events.borrow());
    assert!(!events.borrow().iter().any(|event| matches!(event, BrushSectionEvent::Enable { .. })), "a section that is on stays on");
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
