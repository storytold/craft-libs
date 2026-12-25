//! The host's shortcut text replaces the panel's own numbering of the rows.

use craft_ui::testing::{Fixture, trial};

use crate::ui::channels::{ChannelKind, ChannelRow, ChannelsPanel};

fn shown(labels: Option<Vec<Option<String>>>) -> Vec<String> {
    let mut fixture = Fixture::new(move |ui| {
        let rows = [(0, ChannelKind::Composite, "RGB"), (1, ChannelKind::Color, "Red"), (2, ChannelKind::Alpha(Default::default()), "Alpha 1")]
            .map(|(key, kind, name)| ChannelRow::new(key, kind, name));
        let panel = ChannelsPanel::new(&rows);
        let _ = match labels.clone() {
            Some(labels) => panel.shortcut_labels(labels),
            None => panel,
        }
        .show(ui);
    });
    fixture.room(egui::vec2(440.0, 320.0)).idle(4);
    fixture.texts().iter().map(|text| text.text.clone()).collect()
}

#[trial]
fn the_host_labels_replace_the_panel_numbering() {
    let own = shown(None);
    assert!(own.iter().any(|text| text.ends_with('2')), "without labels the composite shows its own number: {own:?}");
    let hosted = shown(Some(vec![Some("Ctrl+~".into()), Some("Ctrl+1".into()), None]));
    assert!(hosted.iter().any(|text| text == "Ctrl+~") && hosted.iter().any(|text| text == "Ctrl+1"), "the host's labels show: {hosted:?}");
    assert!(!own.iter().any(|text| text == "Ctrl+~"), "the label came from the host");
    // The Alpha row's own number (the third numbered row, 4) must not come back when the host leaves it unlabelled.
    let alpha_default = own.iter().find(|text| text.ends_with('4')).expect("without labels Alpha 1 shows its own number");
    assert!(!hosted.contains(alpha_default), "a row the host leaves without a label shows none: {hosted:?}");
}
