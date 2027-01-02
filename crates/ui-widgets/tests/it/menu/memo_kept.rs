//! A menu inside a memoized view: while the view replays, the container does not run, so its opener slot's
//! last-shown frame must be re-issued by the replay. Otherwise the pass the view runs again reads the container as
//! gone and closes a menu it still shows.

use craft_ui::buttons::Button;
use craft_ui::contract::{MemoProps, MemoView, Show as _, ShowContainer as _, Trigger};
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::runtime::focus::{self, FocusTarget};
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Id, Key, Modifiers, Ui};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

thread_local! {
    /// The id of the "Options" opener's response, from its last run.
    static OPENER: RefCell<Option<Id>> = const { RefCell::new(None) };
}

/// A bar whose opener hangs the "Options menu"; `version` is its key, so a changed version runs the view again.
#[derive(MemoProps)]
struct Bar {
    version: u32,
}

fn bar(props: &mut Bar, ui: &mut Ui) {
    let _ = props.version;
    let picker = Button::new("Options").show(ui);
    OPENER.with(|opener| *opener.borrow_mut() = Some(picker.id));
    Menu::new("Options menu").opened_by(&picker, Trigger::Click).show(ui, |ui, _| {
        MenuItem::new("Invert").show(ui);
    });
}

#[trial]
fn an_idle_context_menu_keeps_no_session_slot_on_a_run_or_replay() {
    use craft_ui::testing::memory::{slot_records_at, sub};
    use craft_ui::testing::{MemoRun, last_frame_memo_runs};

    let mut fixture = Fixture::new(|ui| {
        MemoView::new("document", (), |_, ui| {
            let button = Button::new("Document").show(ui);
            OPENER.with(|opener| *opener.borrow_mut() = Some(button.id));
            Menu::context("Document menu", &button).show(ui, |ui, _| {
                MenuItem::new("Duplicate").show(ui);
            });
        })
        .show(ui);
    });
    fixture.settle();
    let opener = OPENER.with(|opener| opener.borrow().expect("the opener ran"));
    let slot = sub(opener, "opens");
    assert_eq!(slot_records_at(fixture.ctx(), slot), 0, "offering a menu allocates no session slot");

    fixture.idle(2);
    let runs = last_frame_memo_runs(fixture.ctx());
    assert!(runs.iter().any(|(_, _, run)| *run == MemoRun::Replayed), "the view replayed: {runs:?}");
    assert_eq!(slot_records_at(fixture.ctx(), slot), 0, "a replay leaves the unopened menu alone");

    let at = fixture.by_label("Document").expect("the opener is in the access tree").center();
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::secondary(at, false)]);
    fixture.settle();
    assert!(fixture.by_label("Duplicate").is_some(), "the first right-click opens the menu");
    assert!(slot_records_at(fixture.ctx(), slot) > 0, "the open menu remembers its opener");
}

#[trial]
fn a_menu_in_a_memoized_view_stays_open_when_the_view_runs_again_after_replays() {
    let version = Rc::new(Cell::new(0u32));
    let key = Rc::clone(&version);
    let mut fixture = Fixture::new(move |ui| {
        let _ = MemoView::new("bar", Bar { version: key.get() }, bar).show(ui);
    });
    fixture.settle();
    let opener = OPENER.with(|opener| opener.borrow().expect("the opener ran"));
    focus::request(fixture.ctx(), FocusTarget::Id(opener));
    fixture.settle();
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.settle();
    assert!(fixture.by_label("Invert").is_some(), "Enter on the opener opens the menu");
    for _ in 0..3 {
        fixture.frame(vec![]);
        fixture.settle();
    }
    assert!(fixture.by_label("Invert").is_some(), "the menu stays open while the view replays it");
    version.set(1);
    fixture.frame(vec![]);
    fixture.settle();
    assert!(fixture.by_label("Invert").is_some(), "the menu stays open in the pass the view runs again");
}

#[trial]
fn a_menu_is_closed_when_its_memoized_view_shows_again_after_an_absence() {
    let version = Rc::new(Cell::new(0u32));
    let shown = Rc::new(Cell::new(true));
    let (key, showing) = (Rc::clone(&version), Rc::clone(&shown));
    let mut fixture = Fixture::new(move |ui| {
        if showing.get() {
            let _ = MemoView::new("bar", Bar { version: key.get() }, bar).show(ui);
        }
    });
    fixture.settle();
    let opener = OPENER.with(|opener| opener.borrow().expect("the opener ran"));
    focus::request(fixture.ctx(), FocusTarget::Id(opener));
    fixture.settle();
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.settle();
    assert!(fixture.by_label("Invert").is_some(), "Enter on the opener opens the menu");
    shown.set(false);
    fixture.frame(vec![]);
    fixture.frame(vec![]);
    shown.set(true);
    // Every frame of the return, before any settle pass could tidy it: a replay of the view must not show the layer the
    // absence closed.
    for frame in 0..3 {
        fixture.frame(vec![]);
        assert!(fixture.by_label("Invert").is_none(), "the menu does not survive the view's absence (frame {frame})");
    }
    fixture.settle();
    assert!(fixture.by_label("Invert").is_none(), "the menu does not survive the view's absence");
}

/// A bar like [`Bar`] whose menu has a submenu row, More, whose submenu has another, Deeper, over the row Deepest.
#[derive(MemoProps)]
struct NestedBar {
    version: u32,
}

fn nested_bar(props: &mut NestedBar, ui: &mut Ui) {
    let _ = props.version;
    let picker = Button::new("Options").show(ui);
    OPENER.with(|opener| *opener.borrow_mut() = Some(picker.id));
    Menu::new("Options menu").opened_by(&picker, Trigger::Click).show(ui, |ui, _| {
        MenuItem::new("Invert").show(ui);
        Menu::submenu_row(ui, "More", |ui, _| {
            MenuItem::new("Deep").show(ui);
            Menu::submenu_row(ui, "Deeper", |ui, _| {
                MenuItem::new("Deepest").show(ui);
            });
        });
    });
}

/// The menus did not run while the view replayed them, but they stayed open: the pass in which the pointer moves on
/// within the open submenu keeps the submenus it opened.
#[trial]
fn open_submenus_stay_open_when_their_memoized_view_runs_again_after_replays() {
    let version = Rc::new(Cell::new(0u32));
    let key = Rc::clone(&version);
    let mut fixture = Fixture::new(move |ui| {
        let _ = MemoView::new("bar", NestedBar { version: key.get() }, nested_bar).show(ui);
    });
    fixture.settle();
    let opener = OPENER.with(|opener| opener.borrow().expect("the opener ran"));
    focus::request(fixture.ctx(), FocusTarget::Id(opener));
    fixture.settle();
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.settle();
    let more = fixture.by_label("More").expect("Enter on the opener opens the menu").center();
    fixture.frame(vec![pointer::moved(more)]).idle(1);
    fixture.settle();
    let deeper = fixture.by_label("Deeper").expect("premise: the pointer on More opens its submenu").center();
    fixture.frame(vec![pointer::moved(deeper)]).idle(1);
    fixture.settle();
    assert!(fixture.by_label("Deepest").is_some(), "premise: the pointer on Deeper opens its submenu");
    for _ in 0..3 {
        fixture.frame(vec![]);
        fixture.settle();
    }
    assert!(fixture.by_label("Deepest").is_some(), "premise: the submenus stay open while the view replays them");
    version.set(1);
    fixture.frame(vec![pointer::moved(deeper + egui::vec2(1.0, 0.0))]).idle(1);
    fixture.settle();
    assert!(fixture.by_label("Deepest").is_some(), "the submenus stay open in the pass the view runs again");
}
