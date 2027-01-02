//! Slice Options keeps the field names and describes the measured fields.

use super::{SliceKind, SliceOptions, SliceOptionsDialog};
use craft_ui::dialog::DialogHost;
use craft_ui::testing::{Fixture, trial};
use egui::Vec2;

#[trial]
fn slice_options_describes_the_image_fields_and_the_type_for_both_kinds() {
    for kind in [SliceKind::Image, SliceKind::NoImage] {
        let mut host = DialogHost::new();
        host.open(SliceOptionsDialog::new(SliceOptions { kind, ..Default::default() }));
        let mut fixture = Fixture::new(move |ui| host.run(ui));
        fixture.room(Vec2::new(900.0, 700.0));
        fixture.idle(10);
        let tips = [
            ("Slice Type", "Choose the type of content to export for this slice."),
            ("Name", "Give this slice a name."),
            ("URL", "Enter the address to open when someone clicks the slice."),
            ("Message Text", "Enter the text to show in the browser's status bar."),
        ];
        let fields = if kind == SliceKind::Image { &tips[..] } else { &tips[..1] };
        for &(label, tip) in fields {
            let node = fixture.by_label(label).unwrap().node;
            assert_eq!(fixture.tree().description_of(node), Some(tip), "{kind:?}: {label}");
        }
    }
}
