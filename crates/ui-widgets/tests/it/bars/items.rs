//! `BarItems`: a strip too short for its items moves whole groups into "More"; the every-item menu lists them all.

use craft_behavior::{IconId, PartKey};
use craft_ui::bars::{BarItem, BarItems, BarWords, ItemDisplay, MoreMenu};
use craft_ui::contract::tooltip::DELAY;
use craft_ui::contract::{ContextMenuRequest, Role, Show as _, ShowContainer as _};
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::runtime::commands::{ChromeCommand, CommandInput, CommandRef, CommandSet as _, EditCommands, FireSource};
use craft_ui::runtime::env::{Env, Label, WindowKey};
use craft_ui::runtime::focus::{FocusTarget, request};
use craft_ui::runtime::frame::{ChromeToggle, take_chrome_toggles, take_output};
use craft_ui::testing::access::Declared;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Id, Key, Modifiers, Rect, Shape, TextureId, Vec2, ViewportId};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

fn strip(width: f32, more: MoreMenu) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        let items = vec![
            BarItem::new(EditCommands::Undo),
            BarItem::new(EditCommands::Redo),
            BarItem::new(EditCommands::Cut).section(1),
            BarItem::new(EditCommands::Copy).section(1),
            BarItem::new(EditCommands::Paste).section(1),
        ];
        BarItems::new(items).more(more).show(ui);
    });
    fixture.room(Vec2::new(width, 80.0)).settle();
    fixture
}

/// How many of `labels` the strip shows.
fn shown(fixture: &Fixture, labels: &[&str]) -> usize {
    labels.iter().filter(|label| fixture.by_label(label).is_some()).count()
}

#[trial]
fn a_narrowing_strip_moves_whole_groups_into_more() {
    let (history, clipboard) = (["Undo", "Redo"], ["Cut", "Copy", "Paste"]);
    let wide = strip(600.0, MoreMenu::Overflow);
    assert_eq!(shown(&wide, &clipboard) + shown(&wide, &history), 5, "a wide strip shows every item");
    assert!(wide.by_label("More").is_none(), "a strip with room has no More");
    let mut split = false;
    for width in (40..=240).rev().step_by(4) {
        let fixture = strip(width as f32, MoreMenu::Overflow);
        let (h, c) = (shown(&fixture, &history), shown(&fixture, &clipboard));
        assert!(c == 0 || c == clipboard.len(), "{c} of the clipboard group show at {width}");
        assert!(h == 0 || h == history.len(), "{h} of the history group show at {width}");
        split |= h == history.len() && c == 0;
    }
    assert!(split, "no width shows the first group without the second");
}

#[trial]
fn the_every_item_menu_lists_the_items_on_the_strip_too() {
    let mut fixture = strip(600.0, MoreMenu::Every);
    assert!(fixture.by_label("Undo").is_some(), "a wide strip shows its items");
    let more = fixture.by_label("More").expect("More shows with the every-item menu");
    fixture.click(&more);
    fixture.settle();
    assert_eq!(fixture.by_role(Role::MENU_ITEM).len(), 5, "the menu lists every item");
}

#[trial]
fn an_item_keeps_its_key_and_disabled_state_in_the_overflow_menu() {
    use super::memo::ToolCommand;
    use craft_ui::contract::{CommandSet, ShowContainer as _};
    use craft_ui::layout_components::Stack;
    use craft_ui::runtime::commands::Commands as _;
    use std::cell::Cell;
    use std::rc::Rc;
    let calls = Rc::new(Cell::new(0));
    let captured = calls.clone();
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().command_scope(<ToolCommand as CommandSet>::SCOPE).show(ui, |ui, cx| {
            while cx.take_command::<ToolCommand>().is_some() {
                captured.set(captured.get() + 1);
            }
            BarItems::new(vec![
                BarItem::new(ToolCommand::Pick).automation_key("tools.enabled"),
                BarItem::new(ToolCommand::Pick).automation_key("tools.disabled").enabled(false),
            ])
            .more(MoreMenu::Every)
            .show(ui);
        });
    });
    fixture.room(Vec2::new(600.0, 80.0)).settle();
    let enabled = fixture.tree().find_key("tools.enabled");
    let disabled = fixture.tree().find_key("tools.disabled");
    assert_eq!(enabled.len(), 1);
    assert_eq!(disabled.len(), 1);
    assert!(!fixture.tree().is_disabled_key(enabled[0]));
    assert!(fixture.tree().is_disabled_key(disabled[0]));
    let more = fixture.by_label("More").expect("overflow");
    fixture.click(&more).settle();
    assert!(fixture.by_role(Role::MENU_ITEM).iter().any(|row| fixture.tree().is_disabled_key(row.node)));
    assert_eq!(calls.get(), 0);
}

/// A text item with painted short text shows that text on its face; the command's label stays its accessible name.
#[trial]
fn a_painted_item_shows_its_short_text_and_keeps_the_commands_name() {
    let mut fixture = Fixture::new(|ui| {
        BarItems::new(vec![BarItem::new(EditCommands::Undo).display(ItemDisplay::Text).painted("Z")]).show(ui);
    });
    fixture.room(Vec2::new(300.0, 80.0)).settle();
    assert!(fixture.by_label("Undo").is_some(), "the item is named by its command");
    let texts: Vec<String> = fixture
        .frame_shapes()
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Text(text) => Some(text.galley.job.text.clone()),
            _ => None,
        })
        .collect();
    assert!(texts.iter().any(|text| text == "Z"), "the face paints the short text: {texts:?}");
    assert!(!texts.iter().any(|text| text.contains("Undo")), "and not the label: {texts:?}");
    // A short painted label packs as an icon button does: about as wide as it is high
    let item = fixture.by_label("Undo").expect("the item").rect;
    assert!(item.width() <= item.height() * 1.25, "a one-letter painted item is about square: {item:?}");
}

/// Toggle and icon-and-text faces keep the command name while painting their short label.
#[trial]
fn every_text_bar_face_can_paint_a_short_label() {
    use craft_ui::runtime::commands::CommandState;
    for display in [ItemDisplay::Text, ItemDisplay::IconText] {
        for toggle in [false, true] {
            let mut fixture = Fixture::new(move |ui| {
                BarItems::new(vec![BarItem::new(EditCommands::Undo).display(display).icon(IconId::new("undo")).painted("Z")]).show(ui);
            });
            if toggle {
                fixture.command_state(EditCommands::Undo, CommandState::new().checked(false));
            }
            fixture.room(Vec2::new(300.0, 80.0)).settle();
            assert!(fixture.by_label("Undo").is_some(), "the accessible command name stays");
            assert!(fixture.texts().iter().any(|run| run.text == "Z"), "{display:?}, toggle {toggle}: short label painted");
            assert!(!fixture.texts().iter().any(|run| run.text == "Undo"), "the long command label is not painted");
        }
    }
}

/// A context request identifies the part, survives input-free passes while its menu is open, and expires on close. It
/// runs no command, as a primary click on the item does.
#[trial]
fn a_secondary_click_on_an_item_reports_its_command_until_the_menu_closes() {
    let menu = Rc::new(RefCell::new(None::<ContextMenuRequest<CommandRef>>));
    let owner = Rc::new(Cell::new(None::<Id>));
    let twice = Rc::new(Cell::new(false));
    let (seen, id, discard) = (menu.clone(), owner.clone(), twice.clone());
    let mut fixture = Fixture::new(move |ui| {
        let output = BarItems::new(vec![BarItem::new(EditCommands::Undo), BarItem::new(EditCommands::Redo)]).show(ui);
        id.set(Some(output.response.id));
        *seen.borrow_mut() = output.menu.clone();
        Menu::context("Item options", &output.response).show(ui, |ui, _| {
            if let Some(request) = &output.menu {
                MenuItem::command(request.key.clone()).show(ui);
            }
        });
        if discard.get() && ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("context menus must survive a second pass without repeating input");
        }
    });
    // The commands fired since the last look.
    let fired = |fixture: &Fixture| -> Vec<CommandRef> { take_output(fixture.ctx()).fired.into_iter().map(|fired| fired.command).collect() };
    fixture.settle();
    let strip = owner.get().expect("the strip is shown");
    let second = fixture.part(strip, PartKey::new("item").at(1)).expect("the second item is shown");
    take_output(fixture.ctx());
    fixture.frame(vec![pointer::moved(second.center()), pointer::secondary(second.center(), true)]);
    twice.set(true);
    fixture.frame(vec![pointer::secondary(second.center(), false)]);
    twice.set(false);
    let asked = menu.borrow().clone().expect("a secondary click asks for the item's menu");
    assert_eq!(asked.key, CommandRef::from(EditCommands::Redo), "the request belongs to the second item");
    assert_eq!(asked.at, second.rect.left_bottom(), "the menu hangs from the requested part");
    fixture.settle();
    assert_eq!(*menu.borrow(), Some(asked.clone()), "the open menu keeps its item without another input event");
    assert!(!fixture.by_role(Role::MENU_ITEM).is_empty(), "the request opens a real context menu");
    let ran = fired(&fixture);
    assert!(ran.is_empty(), "the secondary click runs no command: {ran:?}");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(menu.borrow().is_none(), "the request expires after Escape closes the menu");
    assert!(fixture.by_role(Role::MENU_ITEM).is_empty(), "Escape closes the menu");

    request(fixture.ctx(), FocusTarget::Part(strip, PartKey::new("item").at(1)));
    fixture.settle();
    twice.set(true);
    fixture.key(Key::F10, Modifiers::SHIFT);
    twice.set(false);
    fixture.settle();
    assert_eq!(*menu.borrow(), Some(asked), "Shift+F10 asks for the focused item's menu and keeps it on the second pass");
    assert!(!fixture.by_role(Role::MENU_ITEM).is_empty(), "the keyboard request opens the menu");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(menu.borrow().is_none(), "the keyboard request expires when its menu closes");

    fixture.click(&second).settle();
    assert_eq!(fired(&fixture), [CommandRef::from(EditCommands::Redo)], "a primary click runs the item's command once");
}

/// An item of a strip with a context menu offers that menu on its own node, so automation and assistive technology
/// reach it on the item; a strip without one offers none on its items.
#[trial]
fn an_item_of_a_strip_with_a_context_menu_offers_it_on_its_own_node() {
    for with_menu in [true, false] {
        let owner = Rc::new(Cell::new(None::<Id>));
        let id = owner.clone();
        let mut fixture = Fixture::new(move |ui| {
            let output = BarItems::new(vec![BarItem::new(EditCommands::Undo), BarItem::new(EditCommands::Redo)]).show(ui);
            id.set(Some(output.response.id));
            if with_menu {
                Menu::context("Item options", &output.response).show(ui, |ui, _| {
                    MenuItem::new("Remove").show(ui);
                });
            }
        });
        fixture.settle();
        let strip = owner.get().expect("the strip is shown");
        let item = fixture.part(strip, PartKey::new("item").at(1)).expect("the second item is shown");
        assert_eq!(fixture.tree().declares_key(item.node, Declared::ContextMenu), with_menu, "the item offers the strip's menu: {with_menu}");
        fixture.idle(3);
        let item = fixture.part(strip, PartKey::new("item").at(1)).expect("the settled strip still shows the item");
        assert_eq!(fixture.tree().declares_key(item.node, Declared::ContextMenu), with_menu, "the settled strip keeps the offer");
    }
}

/// The textures and atlas UVs a control paints let the trial compare its icon before and after an override without pixel constants.
fn icon_textures(shapes: &[Shape], rect: Rect) -> Vec<(TextureId, Rect)> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Mesh(mesh) if rect.contains(mesh.calc_bounds().center()) => {
                let uv = Rect::from_points(&mesh.vertices.iter().map(|v| v.uv).collect::<Vec<_>>());
                Some((mesh.texture_id, uv))
            }
            _ => None,
        })
        .collect()
}

/// An item's own label reaches the strip, its tooltip and the separately built overflow row; its icon reaches both faces.
#[trial]
fn an_items_own_label_and_icon_replace_its_commands_in_the_strip_and_in_more() {
    // Paste has no registry icon; Undo has one. Both must honour the item's icon.
    for command in [EditCommands::Undo, EditCommands::Paste] {
        let own = Label::from("Table");
        let original = EditCommands::defs()
            .expect("edit commands have definitions")
            .into_iter()
            .find(|def| def.command == CommandRef::from(command))
            .expect("the item's command has a definition")
            .label;
        let icon = Rc::new(RefCell::new(IconId::new("grid")));
        let more_name = Rc::new(RefCell::new(String::new()));
        let (current, label, word) = (icon.clone(), own.clone(), more_name.clone());
        let mut fixture = Fixture::new(move |ui| {
            let env = Env::of(ui);
            *word.borrow_mut() = env.view().resolve(&env.words::<BarWords>().items_more).as_str().to_owned();
            BarItems::new(vec![
                BarItem::new(EditCommands::Redo).display(ItemDisplay::Text),
                BarItem::new(command).section(1).label(label.clone()).icon(current.borrow().clone()),
            ])
            .show(ui);
        });
        fixture.room(Vec2::new(600.0, 300.0)).settle();
        let item = fixture.by_label(own.as_str()).expect("the item's label is its accessible name");
        assert!(fixture.by_label(&original).is_none(), "the command's name is replaced");
        assert!(!fixture.texts().iter().any(|run| run.text == own.as_str()), "the item's icon keeps its name out of the face");
        let before = icon_textures(&fixture.frame_shapes(), item.rect);
        assert!(!before.is_empty(), "the item's icon is painted even without a registry icon");
        *icon.borrow_mut() = IconId::new("file");
        fixture.settle();
        let after = icon_textures(&fixture.frame_shapes(), item.rect);
        assert_ne!(before, after, "the strip paints the item's chosen icon");

        fixture.frame(vec![pointer::moved(item.center())]);
        assert!(fixture.by_role(Role::TOOLTIP).is_empty(), "the tooltip waits for the pointer to rest");
        fixture.advance(DELAY).settle();
        let tooltip = fixture.by_role(Role::TOOLTIP).into_iter().next().expect("the resting pointer shows the tooltip");
        assert!(
            fixture.texts().iter().any(|run| tooltip.rect.contains(run.rect.center()) && run.text.starts_with(own.as_str())),
            "the tooltip uses the item's name before its chord"
        );
        fixture.frame(vec![pointer::gone()]);
        fixture.room(Vec2::new(40.0, 300.0)).settle();
        assert!(fixture.by_label(own.as_str()).is_none(), "the narrow strip moves the item into More");
        let more = fixture.by_label(more_name.borrow().as_str()).expect("the narrow strip has an overflow menu");
        fixture.click(&more).settle();
        let row = fixture.by_label(own.as_str()).expect("the overflow row uses the item's name");
        assert!(fixture.by_role(Role::MENU_ITEM).iter().any(|item| item.node == row.node), "the item's label names a menu row");
        assert!(fixture.by_label(&original).is_none(), "the overflow row replaces the command's label too");
        let before = icon_textures(&fixture.frame_shapes(), row.rect);
        assert!(!before.is_empty(), "the overflow row paints the item's icon");
        *icon.borrow_mut() = IconId::new("grid");
        fixture.settle();
        let after = icon_textures(&fixture.frame_shapes(), row.rect);
        assert_ne!(before, after, "the separately built overflow row follows the item's chosen icon");
    }
}

/// Paste on a strip waits for the clipboard and reaches the app with its text, however the button is activated.
#[trial]
fn a_strips_paste_brings_the_clipboard_from_the_pointer_and_the_keyboard() {
    for key in [None, Some(Key::Enter), Some(Key::Space)] {
        let mut fixture = Fixture::new(|ui| {
            BarItems::new(vec![BarItem::new(EditCommands::Paste)]).show(ui);
        });
        fixture.commands(CommandInput::new().paste_reads_clipboard(true)).settle();
        let paste = fixture.by_label("Paste").expect("the strip's Paste");
        take_output(fixture.ctx());
        match key {
            None => fixture.click(&paste).settle(),
            Some(key) => fixture.key(Key::Tab, Modifiers::NONE).key(key, Modifiers::NONE).settle(),
        };
        let at_once = take_output(fixture.ctx()).fired;
        assert!(at_once.is_empty(), "{key:?}: the paste waits for the clipboard: {at_once:?}");
        fixture.frame(vec![egui::Event::Paste("clipboard text".to_owned())]).settle();
        let fired = take_output(fixture.ctx()).fired;
        let texts: Vec<_> = fired.iter().map(|fired| fired.pasted.as_ref().and_then(|content| content.text.as_deref())).collect();
        assert_eq!(texts, [Some("clipboard text")], "{key:?}: one paste with the clipboard's text");
        assert_eq!(fired[0].source, FireSource::Pointer, "{key:?}: a button is not a shortcut");
    }
}

/// Show or Hide Panels on a strip toggles the window's panels once, clicked or pressed with Enter.
#[trial]
fn a_strips_panel_toggle_works_from_the_pointer_and_the_keyboard() {
    for by_key in [false, true] {
        let mut fixture = Fixture::new(|ui| {
            BarItems::new(vec![BarItem::new(EditCommands::Paste), BarItem::new(ChromeCommand::TogglePanels)]).show(ui);
        });
        fixture.settle();
        let toggle = fixture.by_label("Show or Hide Panels").expect("the strip's toggle");
        take_output(fixture.ctx());
        if by_key {
            fixture.key(Key::Tab, Modifiers::NONE).key(Key::ArrowRight, Modifiers::NONE).key(Key::Enter, Modifiers::NONE);
        } else {
            fixture.click(&toggle);
        }
        take_output(fixture.ctx());
        let toggles = take_chrome_toggles(fixture.ctx(), ViewportId::ROOT, &WindowKey::main());
        assert_eq!(toggles, [ChromeToggle::Panels], "by key: {by_key}");
    }
}

/// An item that shows its label whole has no tooltip of its own; `BarItem::tooltip` gives it one in other words.
#[trial]
fn a_text_item_shows_the_tooltip_it_is_given() {
    let tip = "Step forward again";
    let rested = |own: bool| {
        let mut fixture = Fixture::new(move |ui| {
            let item = BarItem::new(EditCommands::Redo).display(ItemDisplay::Text);
            BarItems::new(vec![if own { item.tooltip(tip) } else { item }]).show(ui);
        });
        fixture.room(Vec2::new(600.0, 300.0)).settle();
        let item = fixture.by_label("Redo").expect("the command's label stays the accessible name");
        fixture.frame(vec![pointer::moved(item.center())]);
        fixture.advance(DELAY).settle();
        let tooltip = fixture.by_role(Role::TOOLTIP).into_iter().next();
        tooltip.map(|tooltip| fixture.texts().iter().any(|run| tooltip.rect.contains(run.rect.center()) && run.text.starts_with(tip)))
    };
    assert_ne!(rested(false), Some(true), "a text item's tooltip is not the given text without the opt-in");
    assert_eq!(rested(true), Some(true), "the resting pointer shows the item's own tooltip");
}

/// An item that moved into More keeps the tooltip it was given: the menu row shows it under the resting pointer.
#[trial]
fn an_overflow_row_shows_the_tooltip_its_item_is_given() {
    let tip = "Step forward again";
    let rested = |own: bool| {
        let more_name = Rc::new(RefCell::new(String::new()));
        let word = more_name.clone();
        let mut fixture = Fixture::new(move |ui| {
            let env = Env::of(ui);
            *word.borrow_mut() = env.view().resolve(&env.words::<BarWords>().items_more).as_str().to_owned();
            let item = BarItem::new(EditCommands::Redo).section(1).display(ItemDisplay::Text);
            BarItems::new(vec![BarItem::new(EditCommands::Undo).display(ItemDisplay::Text), if own { item.tooltip(tip) } else { item }]).show(ui);
        });
        fixture.room(Vec2::new(40.0, 300.0)).settle();
        assert!(fixture.by_label("Redo").is_none(), "the narrow strip moves the item into More");
        let more = fixture.by_label(more_name.borrow().as_str()).expect("the narrow strip has an overflow menu");
        fixture.click(&more).settle();
        let row = fixture.by_label("Redo").expect("the command's label stays the row's accessible name");
        fixture.frame(vec![pointer::moved(row.center())]);
        fixture.advance(DELAY).settle();
        let tooltip = fixture.by_role(Role::TOOLTIP).into_iter().next();
        tooltip.is_some_and(|tooltip| fixture.texts().iter().any(|run| tooltip.rect.contains(run.rect.center()) && run.text.starts_with(tip)))
    };
    assert!(!rested(false), "a row has no tooltip without the opt-in");
    assert!(rested(true), "the resting pointer shows the item's own tooltip on its overflow row");
}
