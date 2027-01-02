//! A tool rail under an interface font with a tall line, as an Arabic interface has.

use craft_theme::ControlSize;
use craft_ui::contract::{Role, Tracked};
use craft_ui::docking::{DockGrid, DockSizes};
use craft_ui::fonts::{EmbeddedFace, I18nScripts, SystemFonts, UiFonts};
use craft_ui::rails::{LastUsed, RailDensity, ToolRail, ToolSlot};
use craft_ui::runtime::env::with_env;
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, Vec2};

const ARABIC: EmbeddedFace = EmbeddedFace {
    family: "Noto Sans Arabic",
    style: "Regular",
    scripts: &["Arab"],
    bytes: include_bytes!("../../../../ui-contract/tests/fonts/NotoSansArabic-test.ttf"),
    index: 0,
    role: None,
};

/// A rail of `density` at the width its dock grid gives two columns, in an interface of `language` and a scope of
/// `size` controls: the rail and its buttons.
fn two_columns(language: &str, size: ControlSize, density: RailDensity) -> (Rect, Vec<Rect>) {
    let slots = Tracked::new((0..4_u8).map(|id| ToolSlot::new(u32::from(id), super::tools(&[id]))).collect::<Vec<_>>());
    let last = Tracked::new(LastUsed::default());
    let mut fixture = Fixture::new(move |ui| {
        with_env(
            ui,
            |o| o.size = Some(size),
            |ui| {
                ui.set_max_width(DockGrid::rail(4).density(density).resolved(&DockSizes::of_scope(ui)).width(2));
                ToolRail::new("Tools", &slots, &0, &last).density(density).show_rail(ui, |_, _| {});
            },
        );
    });
    UiFonts::new(&I18nScripts)
        .craft_faces(&[ARABIC])
        .languages(&["en", "ar"])
        .ui_language(language)
        .system_fonts(SystemFonts::Off)
        .install(fixture.ctx());
    fixture.room(Vec2::new(400.0, 400.0)).settle();
    let rail = fixture.by_label("Tools").expect("the rail is shown").rect;
    (rail, fixture.by_role(Role::BUTTON).iter().map(|button| button.rect).collect())
}

/// The columns of a tool rail hold its buttons whatever the line height of the interface font: an Arabic face sets
/// taller lines than the size tokens hold, and a control grows with them. A rail draws medium buttons in a scope of
/// small controls too.
#[trial]
fn a_rails_columns_hold_its_buttons_in_a_language_with_a_tall_line() {
    for density in [RailDensity::Regular, RailDensity::Dense, RailDensity::Dense.scaled(105), RailDensity::Dense.scaled(150)] {
        for (language, size) in [("en", ControlSize::Md), ("ar", ControlSize::Md), ("ar", ControlSize::Sm)] {
            let (rail, buttons) = two_columns(language, size, density);
            assert_eq!(buttons.len(), 4, "every tool is shown");
            assert!(buttons[1].left() > buttons[0].right(), "{language}, {size:?}, {density:?}: two columns: {buttons:?}");
            let cut = buttons.iter().find(|button| !rail.contains_rect(**button));
            assert_eq!(cut, None, "{language}, {size:?}, {density:?}: a button is cut at the edge of the rail {rail:?}");
        }
    }
}
