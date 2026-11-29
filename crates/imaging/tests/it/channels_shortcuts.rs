//! The shortcut chords the rows show: the panel numbers the composite, colour, alpha and spot rows; a Quick Mask or
//! layer-mask row shows the number its host gives it, and none by default (photocraft#17800).

use craft_keymap::{Chord, Key, Mods, Platform};
use craft_ui::testing::{Fixture, trial};
use egui::Vec2;

use crate::ui::channels::{ChannelKind, ChannelRow, ChannelsPanel, ColorIndicates};

fn chord(number: u8) -> String {
    let key = Key::parse(&number.to_string()).expect("a digit key");
    Chord::new(Mods::CMD, key).display(Platform::current())
}

fn rows(quick_mask: Option<u8>, layer_mask: Option<u8>) -> Vec<ChannelRow<u8>> {
    let mut rows: Vec<ChannelRow<u8>> =
        [(0, ChannelKind::Composite, "RGB"), (1, ChannelKind::Color, "Red"), (2, ChannelKind::Color, "Green"), (3, ChannelKind::Color, "Blue")]
            .into_iter()
            .map(|(key, kind, name)| ChannelRow::new(key, kind, name))
            .collect();
    let mut mask = ChannelRow::new(4, ChannelKind::LayerMask(true), "Layer 1 Mask");
    mask.shortcut_number = layer_mask;
    rows.push(mask);
    let mut quick = ChannelRow::new(5, ChannelKind::QuickMask(ColorIndicates::MaskedAreas), "Quick Mask");
    quick.shortcut_number = quick_mask;
    rows.push(quick);
    rows
}

/// The chord painted beside each row's name (on the name's line), in row order.
fn shown(rows: Vec<ChannelRow<u8>>) -> Vec<Option<String>> {
    let names: Vec<String> = rows.iter().map(|row| row.name.clone()).collect();
    let mut fixture = Fixture::new(move |ui| {
        let _ = ChannelsPanel::new(&rows).show(ui);
    });
    fixture.room(Vec2::new(600.0, 700.0)).idle(6);
    let texts = fixture.texts();
    names
        .iter()
        .map(|name| {
            let label = texts.iter().find(|run| &run.text == name).unwrap_or_else(|| panic!("the {name} row is painted"));
            texts
                .iter()
                .find(|run| run.text != *name && run.rect.y_range().contains(label.rect.center().y) && (2..=9).any(|n| run.text == chord(n)))
                .map(|run| run.text.clone())
        })
        .collect()
}

#[trial]
fn a_quick_mask_row_shows_the_number_its_host_gives_it() {
    let numbered = [Some(chord(2)), Some(chord(3)), Some(chord(4)), Some(chord(5))];
    let defaults = shown(rows(None, None));
    assert_eq!(defaults[..4], numbered, "the composite and colour rows are numbered 2 to 5");
    assert_eq!(defaults[4..], [None, None], "Quick Mask and layer-mask rows show no chord by default");

    let given = shown(rows(Some(6), None));
    assert_eq!(given[..4], numbered, "the other rows keep their numbers");
    assert_eq!(given[4], None, "the layer-mask row still shows none");
    assert_eq!(given[5], Some(chord(6)), "the Quick Mask row shows the host's number");
}

#[trial]
fn a_host_number_outside_one_to_nine_shows_nothing() {
    for number in [0, 10, u8::MAX] {
        let given = shown(rows(Some(number), None));
        assert_eq!(given[5], None, "{number} is not a digit shortcut");
    }
}

#[trial]
fn a_layer_mask_row_shows_the_number_its_host_gives_it() {
    let given = shown(rows(None, Some(7)));
    assert_eq!(given[4], Some(chord(7)));
    assert_eq!(given[5], None);
}
