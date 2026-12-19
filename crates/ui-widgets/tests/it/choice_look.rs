//! The small check box looks: a smaller box that still tells checked from unchecked.

use craft_ui::choice::{Checkbox, ChoiceLook};
use craft_ui::contract::{Bind, Props as _, Role, Show as _};
use craft_ui::testing::{Fixture, trial};
use egui::{Color32, Shape};

/// The side and fill of the box a check box draws, and everything it paints
fn drawn(look: ChoiceLook, checked: bool) -> (f32, Color32, Vec<Shape>) {
    let mut fixture = Fixture::new(move |ui| {
        Checkbox::new(Bind::given(checked)).label("Invert").show(ui);
    });
    fixture.root_value(look).settle();
    let whole = fixture.by_role(Role::CHECK_BOX).first().expect("the check box is shown").rect;
    let shapes = fixture.frame_shapes();
    let face = shapes.iter().find_map(|shape| match shape {
        Shape::Rect(rect) if whole.contains_rect(rect.rect) && rect.fill.a() > 0 && (rect.rect.width() - rect.rect.height()).abs() < 0.5 => {
            Some((rect.rect.height(), rect.fill))
        }
        _ => None,
    });
    let (side, fill) = face.expect("the box is painted");
    (side, fill, shapes)
}

/// Both looks draw a smaller box than the default, and a checked box still reads apart from an unchecked one
#[trial]
fn a_small_check_box_is_smaller_and_still_shows_its_state() {
    let (standard, ..) = drawn(ChoiceLook::Accent, false);
    for look in [ChoiceLook::Button, ChoiceLook::ButtonEdged, ChoiceLook::Outline] {
        let (side, _, off) = drawn(look, false);
        let (_, _, on) = drawn(look, true);
        assert!(side < standard, "{look:?} is smaller: {side} against {standard}");
        assert!(on != off, "{look:?} shows its state");
    }
}

/// An empty outlined box is not filled as dark as the edged look's well
#[trial]
fn an_empty_outlined_box_has_a_fill_of_its_own() {
    assert_ne!(drawn(ChoiceLook::Outline, false).1, drawn(ChoiceLook::Well, false).1);
}
