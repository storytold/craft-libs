//! A submenu the app draws: the in-window bar shows the app's content as its body while it is open, the keyboard and
//! the accessibility tree reach that content as they reach rows, and the children stay the fallback where no drawer
//! draws it.

use std::cell::Cell;
use std::rc::Rc;

use craft_host::target::Os;
use craft_menu::{Item, Menu, MenuBar, MenuBarUi, Node, tidy};
use craft_ui::contract::{Show as _, Tracked};
use craft_ui::menu::MenuItem;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Ui};

/// The Track menu: an Instrument submenu the app draws, with one fallback row.
fn bar() -> Tracked<MenuBar> {
    let instrument =
        Node::submenu("Instrument", vec![Item::new("track.fallback", "Fallback Row").into()]).custom_content("instrument").keyed("track.instrument");
    Tracked::new(MenuBar::new(vec![Menu::new("Track", vec![Item::new("track.new", "New Track").into(), instrument])]))
}

/// The app's content: one live row, labelled by the frame's content key.
fn draw(key: &str, ui: &mut Ui) {
    if key == "instrument" {
        MenuItem::new("Live Row").show(ui);
    }
}

/// Opens Track with Alt+T and Instrument with the arrow keys, from the keyboard alone.
fn open_instrument(fixture: &mut Fixture) {
    fixture.os(Os::Linux);
    fixture.settle();
    fixture.key(Key::T, Modifiers::ALT).settle();
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
}

#[trial]
fn the_bar_draws_the_apps_content_as_the_submenus_body_and_the_keyboard_reaches_it() {
    let bar = bar();
    let mut fixture = Fixture::new(move |ui| {
        MenuBarUi::new(&bar).custom_content(&draw).show(ui);
    });
    open_instrument(&mut fixture);
    let live = fixture.by_label("Live Row").expect("the app's content shows as the open submenu's body");
    assert!(fixture.by_label("Fallback Row").is_none(), "the fallback rows give way to the app's content");
    let tree = fixture.tree();
    assert_eq!(tree.focused_key(), live.node, "opening the submenu by key moves the focus into the app's content");
    assert_eq!(tree.name_of(live.node), Some("Live Row"), "the content's row is named for the accessibility tree");
}

/// An open menu with nothing reaching it replays the bar, which would keep the content of its last run.
#[trial]
fn the_apps_content_follows_what_it_reads_in_an_idle_frame_while_the_submenu_is_open() {
    let bar = bar();
    let state = Rc::new(Cell::new(1));
    let read = Rc::clone(&state);
    let draw = move |key: &str, ui: &mut Ui| {
        if key == "instrument" {
            MenuItem::new(format!("Live Row {}", read.get())).show(ui);
        }
    };
    let mut fixture = Fixture::new(move |ui| {
        MenuBarUi::new(&bar).custom_content(&draw).show(ui);
    });
    open_instrument(&mut fixture);
    assert!(fixture.by_label("Live Row 1").is_some(), "the drawer shows what it reads");
    state.set(2);
    fixture.frame(Vec::new());
    assert!(fixture.by_label("Live Row 2").is_some(), "an idle frame runs the drawer again, so the content follows its state");
    assert!(fixture.by_label("Live Row 1").is_none());
}

/// A submenu the app draws inside another submenu is a row that can be chosen, so the menu around it is not greyed.
#[trial]
fn a_nested_submenu_the_app_draws_keeps_the_submenu_around_it_reachable() {
    let nodes = || vec![Node::submenu("Outer", vec![Node::submenu("Inner", Vec::new()).custom_content("instrument")])];
    let outer_is_disabled = |drawn: bool| {
        let bar = Tracked::new(MenuBar::new(vec![Menu::new("Track", nodes())]));
        let mut fixture = Fixture::new(move |ui| {
            let bar = MenuBarUi::new(&bar);
            if drawn {
                bar.custom_content(&draw).show(ui)
            } else {
                bar.show(ui)
            };
        });
        fixture.os(Os::Linux).settle();
        fixture.key(Key::T, Modifiers::ALT).settle();
        let outer = fixture.by_label("Outer").expect("the outer submenu shows");
        fixture.tree().is_disabled_key(outer.node)
    };
    assert!(!outer_is_disabled(true), "with a drawer the nested app-drawn submenu keeps Outer reachable");
    assert!(outer_is_disabled(false), "with no drawer it has no rows, as before");
}

#[trial]
fn without_a_drawer_the_submenu_shows_its_children() {
    let bar = bar();
    let mut fixture = Fixture::new(move |ui| {
        MenuBarUi::new(&bar).show(ui);
    });
    open_instrument(&mut fixture);
    assert!(fixture.by_label("Fallback Row").is_some(), "the children are the fallback");
    assert!(fixture.by_label("Live Row").is_none());
}

#[trial]
fn tidy_keeps_a_submenu_the_app_draws_with_no_children() {
    let mut nodes = vec![Node::submenu("Instrument", Vec::new()).custom_content("instrument"), Node::submenu("Empty", Vec::new())];
    tidy(&mut nodes);
    let kept: Vec<bool> = nodes.iter().map(|node| matches!(node, Node::Submenu { label, .. } if label == "Instrument")).collect();
    assert_eq!(kept, [true], "the app's submenu stays and the empty one goes");
}
