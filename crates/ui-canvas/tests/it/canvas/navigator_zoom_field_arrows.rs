use super::navigator_zoom_field_commit::{displayed, editing};
use craft_behavior::ZoomScheme;
use craft_behavior::kurbo::Size;
use craft_ui::runtime::access::Role;
use craft_ui::runtime::env::RootEnv;
use craft_ui::testing::{pointer, trial};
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

#[trial]
fn scrolling_the_field_keeps_the_zoom_scheme_steps() {
    let (mut fixture, view, _) = editing("100");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    fixture.root(RootEnv::default().pointer_scoped_field_wheel(true)).settle();
    let field = fixture.by_role(Role::SPIN_BUTTON)[0];
    fixture.click(&field).settle();
    let size = Size::new(1600.0, 1000.0);
    for dir in [1, -1] {
        let expected = ZoomScheme::PHOTOSHOP.step(view.get().zoom, dir, size);
        fixture.frame(vec![pointer::moved(field.center()), pointer::wheel_lines(dir as f32)]);
        fixture.advance(craft_behavior::GESTURE_GAP * 2.0).idle(4);
        assert!((view.get().zoom - expected).abs() < 1e-6, "expected {expected}, got {}", view.get().zoom);
    }
}
