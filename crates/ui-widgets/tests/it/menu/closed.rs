//! A closed menu runs nothing: its opener runs, and the menu's run starts when it opens.

use craft_ui::buttons::Button;
use craft_ui::contract::{Show as _, ShowContainer as _, Trigger};
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::testing::{Fixture, last_pass_runs, trial};
use egui::{Key, Modifiers};

fn menu_runs(fixture: &Fixture) -> u32 {
    last_pass_runs(fixture.ctx()).iter().filter(|(ty, _)| ty.ends_with("::Menu<'_>") || ty.ends_with("::Menu")).map(|(_, runs)| runs).sum()
}

/// A settled pass with the menu closed runs no `Menu`; opened from its button it runs, and after Escape and its exit
/// fade it runs no more.
#[trial]
fn a_closed_menu_runs_nothing_until_it_opens() {
    let mut fixture = Fixture::new(|ui| {
        let opener = Button::new("Actions").show(ui);
        Menu::new("Actions menu").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
            MenuItem::new("Rename").show(ui);
        });
    });
    fixture.settle().idle(1);
    assert_eq!(menu_runs(&fixture), 0, "a closed menu ran: {:?}", last_pass_runs(fixture.ctx()));
    let at = fixture.by_label("Actions").expect("the opener has a node").center();
    fixture.click_at(at).settle();
    assert!(fixture.by_label("Rename").is_some(), "a click on the opener opens the menu");
    fixture.idle(1);
    assert!(menu_runs(&fixture) > 0, "an open menu runs");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(fixture.by_label("Rename").is_none(), "Escape closes the menu");
    // The exit fade runs the menu; the pass after it ends runs none.
    let faded = (0..120).find(|_| {
        fixture.idle(1);
        menu_runs(&fixture) == 0
    });
    assert!(faded.is_some(), "a menu closed by Escape still runs after its exit fade");
}

/// A document can leave the window after its menu has closed. Only the next document's opener is live.
#[trial]
fn used_menus_release_their_opener_slots_when_the_documents_leave() {
    use craft_ui::testing::memory::{scoped_by, slot_records_at, sub};
    use craft_ui::testing::pointer;
    use std::cell::Cell;
    use std::rc::Rc;

    let document = Rc::new(Cell::new(None::<u32>));
    let opener = Rc::new(Cell::new(None));
    let (showing, shown) = (document.clone(), opener.clone());
    let mut fixture = Fixture::new(move |ui| {
        let Some(id) = showing.get() else { return };
        scoped_by(ui, ("document", id), |ui| {
            let button = Button::new("Actions").show(ui);
            shown.set(Some(button.id));
            let menu = if id.is_multiple_of(2) {
                Menu::new("Actions menu").opened_by(&button, Trigger::Click)
            } else {
                Menu::context("Actions menu", &button)
            };
            menu.show(ui, |ui, _| {
                MenuItem::new("Rename").show(ui);
            });
        });
    });

    let mut openers = Vec::new();
    for id in 0_u32..8 {
        document.set(Some(id));
        fixture.settle();
        let button = opener.take().expect("the document's opener ran");
        assert!(!openers.contains(&button), "each document has its own opener");
        openers.push(button);
        let at = fixture.by_label("Actions").expect("the button is accessible").center();
        if id.is_multiple_of(2) {
            fixture.click_at(at);
        } else {
            fixture.frame(vec![pointer::moved(at)]);
            fixture.frame(vec![pointer::secondary(at, true)]);
            fixture.frame(vec![pointer::secondary(at, false)]);
        }
        fixture.settle();
        assert!(fixture.by_label("Rename").is_some(), "the menu opened for document {id}");
        assert!(slot_records_at(fixture.ctx(), sub(button, "opens")) > 0, "the open menu has a slot");

        fixture.key(Key::Escape, Modifiers::NONE).settle();
        fixture.advance(1.0).idle(5);
        assert!(fixture.by_label("Rename").is_none(), "Escape closed the menu");
        assert_eq!(menu_runs(&fixture), 0, "the menu has finished fading");
        document.set(None);
        // Pass both the time and pass limits for ordinary owner eviction.
        fixture.advance(1.0).idle(5);
        assert_eq!(slot_records_at(fixture.ctx(), button), 0, "the button's own shown state was evicted");
    }

    let retained: usize = openers.iter().map(|&id| slot_records_at(fixture.ctx(), sub(id, "opens"))).sum();
    assert_eq!(retained, 0, "closed menus kept {retained} records for {} retired openers", openers.len());
}
