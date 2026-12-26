use super::navigator_zoom_field_commit::{displayed, editing};
use craft_ui::testing::trial;
use egui::{Key, Modifiers};

#[trial]
fn committing_outside_the_document_range_reports_the_limit_once() {
    for (text, percent, alerts) in [("0", 0.2, 1), ("-5", 0.2, 1), ("0,1", 0.2, 1), ("12801", 12800.0, 1), ("99999", 12800.0, 1), ("250", 250.0, 0)] {
        let (mut fixture, view, reports) = editing(text);
        assert_eq!(reports.get(), 0);
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(reports.get(), alerts, "{text}");
        assert_eq!(view.get().zoom, percent / 100.0, "{text}");
        assert_eq!(displayed(&fixture).replace(',', "."), percent.to_string());
    }
}
