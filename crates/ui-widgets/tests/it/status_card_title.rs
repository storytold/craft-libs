//! `StatusCardTitleSize`: a status card sets its title words larger under a larger size, and its other roles alone.

use craft_ui::contract::Show as _;
use craft_ui::display::{StatusCard, StatusCardTitleSize};
use craft_ui::runtime::env::with_env;
use craft_ui::style::TypeRole;
use craft_ui::testing::{Fixture, trial};

/// The card's rect saying `text` in `role` under `size`.
fn card(text: &'static str, role: TypeRole, size: StatusCardTitleSize) -> egui::Rect {
    let mut fixture = Fixture::new(move |ui| {
        with_env(
            ui,
            |overrides| {
                overrides.values.set(size);
            },
            |ui| {
                let _ = StatusCard::new(text).role(role).show(ui);
            },
        );
    });
    fixture.settle();
    fixture.by_label(text).expect("the card").rect
}

#[trial]
fn a_larger_title_size_grows_the_title_words_and_leaves_other_roles() {
    let plain = card("Post-roll", TypeRole::Title, StatusCardTitleSize::default());
    let large = card("Post-roll", TypeRole::Title, StatusCardTitleSize::new(143));
    assert!(large.width() > plain.width() && large.height() > plain.height(), "title words grow: {plain:?} -> {large:?}");
    let digit = card("3", TypeRole::Display, StatusCardTitleSize::default());
    assert_eq!(card("3", TypeRole::Display, StatusCardTitleSize::new(143)).size(), digit.size(), "a display digit keeps its size");
}
