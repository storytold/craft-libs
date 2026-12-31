//! A menu can use its own palette without restyling its opener.

use craft_theme::{Mode, ModeChoice};
use craft_ui::buttons::Button;
use craft_ui::contract::{Show as _, ShowContainer as _, ThemeScope, Trigger};
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::runtime::env::{Env, RootEnv};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers};

#[trial]
fn a_menu_and_its_submenu_share_a_theme_without_changing_the_window() {
    let mut fixture = Fixture::new(|ui| {
        let opener = Button::new("Actions").show(ui);
        let palette = ThemeScope::new().mode(Mode::Light);
        Menu::new("Actions menu").theme(palette).opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
            assert_eq!(Env::of(ui).view().mode(), Mode::Light, "the menu takes the local palette");
            Menu::submenu_row(ui, "More", |ui, _| {
                assert_eq!(Env::of(ui).view().mode(), Mode::Light, "the submenu inherits its parent's palette");
                MenuItem::new("Rename").show(ui);
            });
        });
        assert_eq!(Env::of(ui).view().mode(), Mode::Dark, "the window keeps its own palette");
    });
    fixture.root(RootEnv::new().mode(ModeChoice::Dark)).settle();
    let at = fixture.by_label("Actions").expect("the opener").center();
    fixture.click_at(at).settle();
    assert!(fixture.by_label("More").is_some());
    fixture.key(Key::Home, Modifiers::NONE).settle();
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    assert!(fixture.by_label("Rename").is_some());
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(fixture.by_label("Rename").is_none());
    assert!(fixture.by_label("More").is_some());
}
