//! `AlignBar`: "More" opens a panel of icons in headed groups, which the user works in until they leave it.

use craft_ui::bars::{AlignAction, AlignBar, BarItem, BarItems, FitKeep, MoreMenu, PanelGroup};
use craft_ui::contract::{Bind, Role, Show as _};
use craft_ui::runtime::commands::{CommandRef, CommandState, EditCommands, FireSource};
use craft_ui::runtime::frame;
use craft_ui::testing::{Fixture, pointer, trial};
use craft_ui::text::TextField;
use egui::{Event, Key, Modifiers, Pos2, Rect, Vec2, pos2};
use std::cell::RefCell;
use std::rc::Rc;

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

/// Clicks the panel's last icon where a window of `window` shows it, and checks that its command runs.
fn run_the_last_icon(fixture: &mut Fixture, window: Vec2) {
    let last = fixture.by_label(DISTRIBUTE[5]).expect("the last icon");
    // The platform's bounds are clamped into the clip the node shows under, so a hidden button has none to speak of.
    let shown = fixture.platform_tree().bounds_of(last.node).expect("its bounds on screen");
    assert!(shown.is_positive() && Rect::from_min_size(Pos2::ZERO, window).contains_rect(shown), "in the window: {shown:?}");
    frame::take_output(fixture.ctx());
    fixture.click_at(shown.center()).settle();
    let command = CommandRef::from(AlignAction::DistributeRightEdges);
    assert!(frame::take_output(fixture.ctx()).fired.iter().any(|fired| fired.command == command), "a click on it runs its command");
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

#[trial]
fn a_strip_with_only_a_panel_shows_more() {
    let mut fixture = Fixture::new(|ui| {
        BarItems::new(Vec::new()).panel(vec![PanelGroup::new("Clipboard", vec![BarItem::new(EditCommands::Copy)])]).show(ui);
    });
    fixture.room(Vec2::new(300.0, 300.0)).settle();
    click_more(&mut fixture);
    assert!(fixture.by_label("Copy").is_some(), "the panel's command");
}

#[trial]
fn a_window_too_short_for_the_panel_scrolls_it_to_its_last_row() {
    let mut fixture = align_bar();
    let window = Vec2::new(600.0, 110.0);
    fixture.window(window).settle();
    click_more(&mut fixture);
    let last = |fixture: &Fixture| fixture.by_label(DISTRIBUTE[5]).expect("the last icon").rect;
    assert!(last(&fixture).bottom() > window.y, "the last row starts below the window: {:?}", last(&fixture));
    let heading = fixture.texts().iter().find(|run| run.text == "Align").expect("the first heading").rect.center();
    fixture.frame(vec![Event::PointerMoved(heading)]).frame(vec![pointer::wheel(-400.0)]).settle();
    assert!(last(&fixture).bottom() <= window.y, "the wheel brings it into the window: {:?}", last(&fixture));
    run_the_last_icon(&mut fixture, window);
}

#[trial]
fn a_key_names_one_button_while_the_panel_is_open() {
    let owners = |width: f32| {
        let mut fixture = Fixture::new(|ui| {
            let undo = BarItem::new(EditCommands::Undo).automation_key("undo");
            let cut = BarItem::new(EditCommands::Cut).section(1).automation_key("cut");
            let copy = BarItem::new(EditCommands::Copy).section(2).automation_key("copy");
            let panel = vec![PanelGroup::new("Edit", vec![undo.clone(), copy.clone()])];
            BarItems::new(vec![undo, cut, copy]).more(MoreMenu::Every).panel(panel).show(ui);
        });
        fixture.room(Vec2::new(width, 300.0)).settle();
        let on_strip = ["undo", "cut", "copy"].map(|key| fixture.tree().find_key(key).len());
        click_more(&mut fixture);
        (on_strip, ["undo", "cut", "copy"].map(|key| fixture.tree().find_key(key).len()))
    };
    assert_eq!(owners(300.0), ([1, 1, 1], [1, 1, 1]), "the strip has room for every item");
    assert_eq!(owners(70.0), ([1, 0, 0], [1, 1, 1]), "the hidden items have their keys in the panel");

    // The panel stays open while the window narrows and widens: its keys follow the strip's pass.
    let mut fixture = Fixture::new(|ui| {
        let undo = BarItem::new(EditCommands::Undo).automation_key("undo");
        let cut = BarItem::new(EditCommands::Cut).section(1).automation_key("cut");
        let copy = BarItem::new(EditCommands::Copy).section(2).automation_key("copy");
        let panel = vec![PanelGroup::new("Edit", vec![undo.clone(), copy.clone()])];
        BarItems::new(vec![undo, cut, copy]).more(MoreMenu::Every).panel(panel).show(ui);
    });
    fixture.room(Vec2::new(300.0, 300.0)).settle();
    click_more(&mut fixture);
    let owners = |fixture: &Fixture| ["undo", "cut", "copy"].map(|key| fixture.tree().find_key(key).len());
    assert_eq!(owners(&fixture), [1, 1, 1], "open at room for every item");
    fixture.room(Vec2::new(70.0, 300.0)).settle();
    assert!(fixture.by_label("Cut").is_some(), "the panel is still open");
    assert_eq!(owners(&fixture), [1, 1, 1], "narrowed with the panel open");
    fixture.room(Vec2::new(300.0, 300.0)).settle();
    assert_eq!(owners(&fixture), [1, 1, 1], "widened with the panel open");
}

#[trial]
fn a_panels_commands_fire_from_the_menu_whether_clicked_or_keyed() {
    let mut fixture = Fixture::new(|ui| {
        BarItems::new(Vec::new()).panel(vec![PanelGroup::new("Clipboard", vec![BarItem::new(EditCommands::Copy)])]).show(ui);
    });
    fixture.room(Vec2::new(300.0, 300.0)).settle();
    let sources = |fixture: &Fixture| -> Vec<FireSource> {
        frame::take_output(fixture.ctx())
            .fired
            .into_iter()
            .filter(|fired| fired.command == CommandRef::from(EditCommands::Copy))
            .map(|fired| fired.source)
            .collect()
    };
    click_more(&mut fixture);
    let copy = fixture.by_label("Copy").expect("the panel's Copy");
    sources(&fixture);
    fixture.click(&copy).settle();
    assert_eq!(sources(&fixture), [FireSource::Menu], "a click");

    click_more(&mut fixture);
    // The keyboard opens the panel and takes the focus into it, onto its only icon.
    fixture.key(Key::Tab, Modifiers::NONE).key(Key::End, Modifiers::NONE).key(Key::Enter, Modifiers::NONE).settle();
    assert!(fixture.by_label("Copy").is_some(), "the keyboard opened the panel");
    sources(&fixture);
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(sources(&fixture), [FireSource::Menu], "the activation key");
}

#[trial]
fn a_panels_edit_command_reaches_the_text_field_that_had_the_focus() {
    let text = Rc::new(RefCell::new("hello".to_owned()));
    let held = text.clone();
    let mut fixture = Fixture::new(move |ui| {
        TextField::new("Name", Bind::bound(&mut *held.borrow_mut())).show(ui);
        BarItems::new(Vec::new()).panel(vec![PanelGroup::new("Clipboard", vec![BarItem::new(EditCommands::Cut)])]).show(ui);
    });
    fixture.room(Vec2::new(300.0, 300.0)).settle();
    fixture.key(Key::Tab, Modifiers::NONE).key(Key::A, Modifiers::COMMAND).settle();
    let field = fixture.focused_stop();
    click_more(&mut fixture);
    let cut = fixture.by_label("Cut").expect("the panel's Cut");
    fixture.click(&cut).settle();
    assert_eq!(*text.borrow(), "", "Cut takes the field's selection");
    assert_eq!(fixture.focused_stop(), field, "the field keeps the focus");
}

#[trial]
fn the_panel_shows_every_item_as_an_icon_however_little_room_it_has() {
    let mut narrow = align_bar();
    let window = Vec2::new(150.0, 400.0);
    narrow.window(window).settle();
    click_more(&mut narrow);
    let last = narrow.by_label(DISTRIBUTE[5]).expect("a window narrower than a row");
    assert!(last.rect.right() > window.x, "the last icon starts past the window: {:?}", last.rect);
    let first = narrow.by_label(DISTRIBUTE[0]).expect("the first icon of the row").rect.center();
    let sideways = Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: Vec2::new(-400.0, 0.0),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
        source: egui::MouseWheelSource::Wheel,
    };
    narrow.frame(vec![Event::PointerMoved(first)]).frame(vec![sideways]).settle();
    run_the_last_icon(&mut narrow, window);

    let mut kept = Fixture::new(|ui| {
        let items = vec![BarItem::new(EditCommands::Cut).keep(FitKeep::Menu)];
        BarItems::new(items).panel(vec![PanelGroup::new("Clipboard", vec![BarItem::new(EditCommands::Copy).keep(FitKeep::Menu)])]).show(ui);
    });
    kept.room(Vec2::new(300.0, 300.0)).settle();
    click_more(&mut kept);
    assert!(kept.by_label("Cut").is_some() && kept.by_label("Copy").is_some(), "items kept off the strip");
}

#[trial]
fn a_groups_item_stands_for_the_strips_item_of_its_command() {
    for width in [300.0, 70.0] {
        let mut fixture = Fixture::new(|ui| {
            let undo = BarItem::new(EditCommands::Undo);
            let copy = BarItem::new(EditCommands::Copy).section(1).automation_key("copy").enabled(false);
            // Built apart from the strip's item: no key, and enabled.
            let panel = vec![PanelGroup::new("Edit", vec![BarItem::new(EditCommands::Copy)])];
            BarItems::new(vec![undo, copy]).panel(panel).show(ui);
        });
        fixture.room(Vec2::new(width, 300.0)).settle();
        click_more(&mut fixture);
        assert_eq!(fixture.tree().find_key("copy").len(), 1, "the key names one button at width {width}");
        let buttons: Vec<_> =
            fixture.by_role(Role::BUTTON).into_iter().filter(|button| fixture.tree().name_of(button.node) == Some("Copy")).collect();
        assert!(!buttons.is_empty() && buttons.iter().all(|button| fixture.tree().is_disabled_key(button.node)), "Copy is greyed at width {width}");
    }
}

#[trial]
fn a_strip_item_that_can_run_stays_in_the_panel_beside_a_disabled_one_of_its_command() {
    let mut fixture = Fixture::new(|ui| {
        let off = BarItem::new(EditCommands::Copy).automation_key("off").enabled(false);
        let on = BarItem::new(EditCommands::Copy).section(1).automation_key("on");
        let panel = vec![PanelGroup::new("Edit", vec![BarItem::new(EditCommands::Copy)])];
        BarItems::new(vec![off, on]).panel(panel).show(ui);
    });
    fixture.room(Vec2::new(70.0, 300.0)).settle();
    assert!(fixture.tree().find_key("on").is_empty(), "the enabled item has no room on the strip");
    click_more(&mut fixture);
    let keyed = fixture.tree().find_key("on");
    assert_eq!(keyed.len(), 1, "its key names one button of the panel");
    let button = fixture.target(keyed[0]).expect("the button's bounds");
    assert!(!fixture.tree().is_disabled_key(button.node), "it can run");
    frame::take_output(fixture.ctx());
    fixture.click(&button).settle();
    let command = CommandRef::from(EditCommands::Copy);
    assert!(frame::take_output(fixture.ctx()).fired.iter().any(|fired| fired.command == command), "a click runs the command");
}
