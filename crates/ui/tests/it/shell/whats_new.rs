//! What's New in a window: the title bar's button and the start screen's both run the one command, which opens the list,
//! and lose their marks once it was shown.

use craft_ui::buttons::IconButton;
use craft_ui::contract::Bind;
use craft_ui::patterns::whats_new::{WhatsNew, WhatsNewButton, WhatsNewCommand, WhatsNewDialog, WhatsNewEntry, WhatsNewPicture};
use craft_ui::runtime::commands::{CommandRef, resolve};
use craft_ui::runtime::frame::take_output;
use craft_ui::shell::{RecentSort, RecentView, StartPlace, StartScreen, Title, TitleBar};
use craft_ui::testing::{Fixture, trial};
use egui::vec2;
use std::cell::Cell;
use std::rc::Rc;

const PICTURE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 3 2"><rect width="3" height="2" fill="#3b6fd8"/></svg>"##;

#[trial]
fn the_title_bar_and_the_start_screen_open_the_one_list() {
    let list = WhatsNew::new([WhatsNewEntry::new("a", "Feature a", "What it does.", WhatsNewPicture::svg(PICTURE))]).expect("one id");
    for from_title_bar in [true, false] {
        let (published, list) = (list.clone(), list.clone());
        let open = Rc::new(Cell::new(false));
        let is_open = open.clone();
        let (mut view, mut sort) = (RecentView::List, RecentSort::Opened);
        let mut fixture = Fixture::new(move |ui| {
            if from_title_bar {
                let _ = TitleBar::new().show_titled(ui, Title::new("Untitled"), |_, _| {}, |ui, _| WhatsNewButton::new(&list).show(ui));
            } else {
                let _ = StartScreen::new(Bind::bound(&mut view), Bind::bound(&mut sort), &[])
                    .section(StartPlace::AfterSections, |ui, _| WhatsNewButton::new(&list).labelled().show(ui))
                    .show(ui);
            }
            let mut opened = is_open.get();
            let _ = WhatsNewDialog::new(&list).opened(Bind::bound(&mut opened)).show(ui);
            is_open.set(opened);
        });
        // Before the first frame the settings are not loaded and the state has no dot.
        fixture.room(vec2(1100.0, 800.0)).idle(2);
        let state = published.command_state(fixture.ctx());
        fixture.command_state(WhatsNewCommand::Open, state).idle(4);
        assert!(fixture.by_label("Feature a").is_none(), "the list waits for the button");
        assert_eq!(fixture.by_label("1 new feature").is_some(), !from_title_bar, "the start screen's button counts in words");
        let button = fixture.by_label("What's New…").expect("the button shows");
        if from_title_bar {
            assert!(IconButton::shows_marker(&resolve(fixture.ctx(), WhatsNewCommand::Open)), "the title bar's button has a dot");
            assert_eq!(fixture.tree().description_of(button.node), Some("1 new feature"), "the dot is told in words too");
        }
        fixture.click(&button);
        // The app opens the list for the command, wherever it was run from.
        open.set(take_output(fixture.ctx()).fired.iter().any(|fired| fired.command == CommandRef::from(WhatsNewCommand::Open)));
        assert!(open.get(), "the button runs the command (title bar: {from_title_bar})");
        fixture.idle(3).advance(1.0).idle(3);
        assert!(fixture.by_label("Feature a").is_some(), "the list shows (title bar: {from_title_bar})");
        assert!(fixture.by_label("1 new feature").is_none(), "the shown list left nothing unread");
        if from_title_bar {
            // The app publishes the command's state again before the next frame.
            let state = published.command_state(fixture.ctx());
            fixture.command_state(WhatsNewCommand::Open, state).idle(4);
            assert!(!IconButton::shows_marker(&resolve(fixture.ctx(), WhatsNewCommand::Open)), "the title bar's button lost its dot");
            let button = fixture.by_label("What's New…").expect("the button stays");
            assert_eq!(fixture.tree().description_of(button.node), None, "and no longer tells of a new feature");
        }
    }
}
