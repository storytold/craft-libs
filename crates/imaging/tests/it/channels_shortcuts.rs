use craft_keymap::{Chord, Key, Mods, Platform};
use craft_ui::testing::{Fixture, trial};

use crate::ui::channels::{ChannelKind, ChannelRow, ChannelsPanel};

fn chord(number: &str) -> String {
    Chord::new(Mods::CMD, Key::parse(number).unwrap()).display(Platform::current())
}

#[trial]
fn the_host_can_label_channels_with_its_own_numbered_shortcuts() {
    let mut fixture = Fixture::new(|ui| {
        let rows = [
            ChannelRow::new(0, ChannelKind::Alpha(Default::default()), "Cyan"),
            ChannelRow::new(1, ChannelKind::QuickMask(Default::default()), "Quick Mask"),
        ];
        let _ = ChannelsPanel::new(&rows).shortcut_numbers(vec![Some(3), Some(4)]).show(ui);
    });
    fixture.room(egui::vec2(440.0, 320.0)).idle(4);
    let texts = fixture.texts();
    assert!(!texts.iter().any(|text| text.text == chord("2")));
    for number in ["3", "4"] {
        assert!(texts.iter().any(|text| text.text == chord(number)), "missing channel shortcut {number}");
    }
}
