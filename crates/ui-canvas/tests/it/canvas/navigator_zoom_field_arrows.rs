use super::navigator_zoom_field_commit::{displayed, editing};
use craft_ui::testing::trial;
use egui::{Key, Modifiers};

#[trial]
fn arrows_step_the_draft_in_percentage_points() {
    let (mut fixture, view, _) = editing("125");
    for (key, modifiers, text) in [
        (Key::ArrowUp, Modifiers::NONE, "126"),
        (Key::ArrowUp, Modifiers::SHIFT, "136"),
        (Key::ArrowDown, Modifiers::NONE, "135"),
        (Key::ArrowDown, Modifiers::SHIFT, "125"),
    ] {
        fixture.key(key, modifiers).settle();
        assert_eq!(displayed(&fixture), text);
        assert_eq!(view.get().zoom, 1.0);
    }
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(view.get().zoom, 1.25);
}
