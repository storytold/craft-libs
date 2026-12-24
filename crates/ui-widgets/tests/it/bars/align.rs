//! `AlignBar`: "More" opens a panel of icons in headed groups, which the user works in until they leave it.

use craft_ui::bars::{AlignBar, BarItem, BarItems, PanelGroup};
use craft_ui::contract::{Role, Show as _};
use craft_ui::runtime::commands::{CommandState, EditCommands};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Vec2, pos2};

const BAR: [&str; 8] = [
    "Align left edges",
    "Align horizontal centers",
    "Align right edges",
    "Distribute vertically",
    "Align top edges",
    "Align vertical centers",
    "Align bottom edges",
    "Distribute horizontally",
];
const DISTRIBUTE: [&str; 6] = [
    "Distribute top edges",
    "Distribute vertical centers",
    "Distribute bottom edges",
    "Distribute left edges",
    "Distribute horizontal centers",
    "Distribute right edges",
];

fn align_bar() -> Fixture {
    let mut fixture = Fixture::new(|ui| {
        AlignBar::new().show(ui);
    });
    fixture.room(Vec2::new(600.0, 400.0)).settle();
    fixture
}

/// Opens or closes the panel with a click on "More".
fn click_more(fixture: &mut Fixture) {
    let more = fixture.by_label("More").expect("More always shows");
    fixture.click(&more).settle();
}

fn open(fixture: &Fixture) -> bool {
    fixture.by_label(DISTRIBUTE[0]).is_some()
}

#[trial]
fn the_bar_and_the_panel_show_their_icons_in_order() {
    let mut fixture = align_bar();
    let left = |fixture: &Fixture, label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("no {label}")).rect;
    let strip: Vec<f32> = BAR.iter().map(|label| left(&fixture, label).left()).collect();
    assert!(strip.is_sorted_by(|a, b| a < b), "the bar's buttons run in order: {strip:?}");
    assert!(!open(&fixture));
    click_more(&mut fixture);
    assert!(fixture.by_role(Role::MENU_ITEM).is_empty(), "the panel has icons, not menu rows");
    let row: Vec<egui::Rect> = DISTRIBUTE.iter().map(|label| left(&fixture, label)).collect();
    assert!(row.windows(2).all(|pair| pair[0].right() <= pair[1].left() && pair[0].top() == pair[1].top()), "one row, in order: {row:?}");
    assert!(fixture.texts().iter().any(|run| run.text == "Align") && fixture.texts().iter().any(|run| run.text == "Distribute"), "both headings");
}

#[trial]
fn escape_and_a_command_leave_the_panel_open_and_more_closes_it() {
    let mut fixture = align_bar();
    click_more(&mut fixture);
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(open(&fixture), "Escape with the focus elsewhere");
    let icon = fixture.by_label(DISTRIBUTE[2]).expect("an icon");
    fixture.click(&icon).settle();
    assert!(open(&fixture), "a click on an icon");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(open(&fixture), "Escape after the click");
    click_more(&mut fixture);
    assert!(!open(&fixture), "a second click on More");
    click_more(&mut fixture);
    fixture.click_at(pos2(590.0, 390.0)).settle();
    assert!(!open(&fixture), "a press outside");
}

#[trial]
fn the_keyboard_opens_the_panel_walks_it_and_leaves_it() {
    let mut fixture = align_bar();
    // One Tab stop: the strip's buttons and More are one roving group, whose End is More.
    fixture.key(Key::Tab, Modifiers::NONE).key(Key::End, Modifiers::NONE).key(Key::Enter, Modifiers::NONE).settle();
    assert!(open(&fixture), "Enter on More opens the panel");
    let first = fixture.focused_stop();
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(open(&fixture), "Escape with the focus inside");
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert_ne!(fixture.focused_stop(), first, "Tab goes on to the next group");
    let mut tabs = 0;
    while open(&fixture) && tabs < 4 {
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        tabs += 1;
    }
    assert!(!open(&fixture), "Tab past the last group leaves the panel, which closes it");
}

#[trial]
fn an_item_without_room_or_group_is_still_reached_in_the_panel() {
    let mut fixture = Fixture::new(|ui| {
        let items = vec![BarItem::new(EditCommands::Undo), BarItem::new(EditCommands::Cut).section(1), BarItem::new(EditCommands::Copy).section(1)];
        BarItems::new(items).panel(vec![PanelGroup::new("Clipboard", vec![BarItem::new(EditCommands::Copy)])]).show(ui);
    });
    fixture.command_state(EditCommands::Copy, CommandState::new().enabled(false));
    fixture.room(Vec2::new(70.0, 300.0)).settle();
    assert!(fixture.by_label("Cut").is_none(), "the second group has no room");
    click_more(&mut fixture);
    assert!(fixture.by_label("Cut").is_some(), "the panel has the hidden item in no group");
    let copy = fixture.by_label("Copy").expect("the grouped item");
    assert!(fixture.tree().is_disabled_key(copy.node), "greyed like its command");
}
