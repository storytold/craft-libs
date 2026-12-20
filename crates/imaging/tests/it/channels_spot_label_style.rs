use craft_theme::Srgba;
use craft_ui::testing::{Fixture, trial};

use crate::ui::channels::{ChannelKind, ChannelRow, ChannelsPanel, ColorIndicates};

fn painted_italics(shapes: &[egui::Shape], label: &str) -> Option<bool> {
    shapes.iter().find_map(|shape| match shape {
        egui::Shape::Text(text) if text.galley.text() == label => text.galley.job.sections.first().map(|section| section.format.italics),
        egui::Shape::Vec(shapes) => painted_italics(shapes, label),
        _ => None,
    })
}

#[trial]
fn upright_process_ink_labels_do_not_change_other_channel_labels() {
    for upright in [false, true] {
        let rows = [
            ChannelRow::new(1, ChannelKind::Alpha(ColorIndicates::MaskedAreas), "Saved selection"),
            ChannelRow::new(2, ChannelKind::Spot(Srgba::rgb(0.3, 0.4, 0.5)), "Ink name"),
            ChannelRow::new(3, ChannelKind::LayerMask(true), "Layer mask name"),
            ChannelRow::new(4, ChannelKind::QuickMask(ColorIndicates::MaskedAreas), "Quick mask name"),
        ];
        let mut fixture = Fixture::new(move |ui| {
            let _ = ChannelsPanel::new(&rows).upright_spot_labels(upright).show(ui);
        });
        fixture.room(egui::vec2(650.0, 480.0)).idle(4);
        let shapes = fixture.frame_shapes();
        assert_eq!(painted_italics(&shapes, "Ink name"), Some(!upright));
        assert_eq!(painted_italics(&shapes, "Saved selection"), Some(false));
        assert_eq!(painted_italics(&shapes, "Layer mask name"), Some(true));
        assert_eq!(painted_italics(&shapes, "Quick mask name"), Some(true));
    }
}
