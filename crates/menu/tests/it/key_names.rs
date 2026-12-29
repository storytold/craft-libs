//! A shortcut names its key as the active keyboard layout does, in every place that shows one, with nothing typed.

use craft_behavior::IconId;
use craft_host::target::Os;
use craft_keymap::Binding;
use craft_menu::{MenuBarUi, Target, from_items};
use craft_ui::buttons::{Button, ButtonChord, IconButton};
use craft_ui::contract::tooltip::DELAY;
use craft_ui::contract::{Props as _, Show as _, Tracked};
use craft_ui::display::Kbd;
use craft_ui::runtime::commands::{AppCatalog, CommandDef, CommandInput, Scope};
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, audit_replays, trial};
use egui::{Key, KeyboardLayout, Modifiers};

use super::sample::{cmd, row};

/// The layout whose key right of P types `typed`.
fn layout(typed: char) -> KeyboardLayout {
    KeyboardLayout::new([(Key::OpenBracket, Some(typed), None)])
}

fn shows(fixture: &Fixture, part: &str) -> usize {
    fixture.texts().iter().filter(|run| run.text.contains(part)).count()
}

/// The places: an open menu's row, a button with its chord, a keycap line and an icon button's tooltip. Every
/// memoized view among them follows a layout switch (`audit_replays`).
#[trial]
fn every_place_that_shows_a_shortcut_follows_the_layout() {
    let bar = Tracked::new(from_items(&["View"], &[row(&["View"], "view.back", "Back", Some("Cmd+["))]));
    let mut fixture = Fixture::new(move |ui| {
        MenuBarUi::new(&bar).target(Target::Linux).show(ui);
        ui.add_space(300.0);
        Button::command(cmd("view.back")).chord(ButtonChord::Trailing).id_salt("trailing").show(ui);
        Kbd::command(cmd("view.back")).show(ui);
        IconButton::command(IconId::new("undo"), cmd("view.back")).label("Step").show(ui);
    });
    let back = CommandDef::new("view.back", "Back", Scope::app()).with_default(Binding::parse("Cmd+[").unwrap());
    fixture.os(Os::Linux).commands(CommandInput::new().catalog(AppCatalog::new(vec![back], 1).unwrap()));
    audit_replays(fixture.ctx(), true);
    fixture.settle();
    let icon = fixture.by_label("Step").expect("the icon button shows").rect.center();

    // The tooltip and the menu close each other, so each is counted on its own.
    let places = |fixture: &mut Fixture, name: &str| {
        fixture.frame(vec![moved(icon)]);
        fixture.advance(DELAY);
        fixture.settle();
        let with_tooltip = shows(fixture, name);
        fixture.key(Key::V, Modifiers::ALT).settle();
        let with_menu = shows(fixture, name);
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        (with_tooltip, with_menu)
    };
    let us = places(&mut fixture, "Ctrl+[");
    assert!(us.0 >= 3 && us.1 >= 3, "the button, the keycaps and the tooltip or the menu row show the shortcut: {us:?}");

    for (typed, name) in [('ü', "Ctrl+Ü"), ('ğ', "Ctrl+Ğ")] {
        fixture.ctx().set_keyboard_layout(Some(layout(typed)));
        fixture.settle();
        assert_eq!(places(&mut fixture, name), us, "every place names the key by {typed:?}");
        assert_eq!(places(&mut fixture, "Ctrl+["), (0, 0), "and none by its US name");
        let button = fixture.by_label("Step").expect("the icon button shows");
        assert_eq!(fixture.tree().shortcut_of(button.node), Some(name), "assistive technology gets the same name");
    }
}
