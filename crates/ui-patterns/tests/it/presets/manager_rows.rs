//! The rows of a `HostedPresetManager`: resting on one shows its full name as a tooltip, whether or not the list cut
//! the name (storytold/photocraft#26026).

use craft_ui::contract::Entry;
use craft_ui::contract::tooltip::DELAY;
use craft_ui::dialog::DialogHost;
use craft_ui::patterns::presets::HostedPresetManager;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::Vec2;
use std::cell::RefCell;
use std::rc::Rc;

/// How many painted text runs read `name`.
fn shown(fixture: &Fixture, name: &str) -> usize {
    fixture.texts().iter().filter(|run| run.text == name).count()
}

#[trial]
fn a_rest_on_a_row_shows_its_name_as_a_tooltip() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let run = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| run.borrow_mut().run(ui));
    fixture.room(Vec2::new(900.0, 700.0));
    let mut manager = HostedPresetManager::new("Preset Manager", vec![Entry::new(0u32, "Brushes"), Entry::new(1u32, "Patterns")], 0u32);
    manager.names(vec![String::from("Soft Round"), String::from("Hard Round")]);
    host.borrow_mut().open(manager);
    fixture.idle(6);

    // A short name is painted whole, so the row's own cut-label tooltip does not apply to it.
    let name = "Hard Round";
    let row = fixture.by_label(name).expect("the preset's row is shown");
    let before = shown(&fixture, name);
    let at = fixture.target(row.node).expect("the row has bounds").center();
    fixture.frame(vec![pointer::moved(at)]);
    fixture.advance(DELAY).settle();
    assert!(shown(&fixture, name) > before, "a rest on the row shows its name once more, in a tooltip");
    assert_eq!(shown(&fixture, "Soft Round"), 1, "only the row under the pointer shows a tooltip");
}
