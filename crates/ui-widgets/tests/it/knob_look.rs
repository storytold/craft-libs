//! The hollow slider knobs under the pointer: an outline alone, where the solid knob gains a halo.

use craft_ui::contract::{Bind, Role, Show as _};
use craft_ui::testing::{Fixture, pointer, trial};
use craft_ui::value_drag::{KnobLook, Slider};
use egui::{Color32, Shape};

/// The colours of the round outlines a slider paints, with the pointer on its knob or away from it
fn outlines(look: KnobLook, hovered: bool) -> Vec<Color32> {
    let mut fixture = Fixture::new(|ui| {
        Slider::new(Bind::given(5.0), 0.0..=10.0).show(ui);
    });
    fixture.root_value(look).settle();
    if hovered {
        let knob = fixture.by_role(Role::SLIDER).first().expect("the slider is shown").rect.center();
        fixture.frame(vec![pointer::moved(knob)]);
        fixture.settle();
    }
    let shapes = fixture.frame_shapes();
    shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Rect(rect) if rect.stroke.width > 0.0 && (rect.rect.width() - rect.rect.height()).abs() < 0.5 => Some(rect.stroke.color),
            _ => None,
        })
        .collect()
}

/// A hollow knob shows no halo under the pointer; the larger one lights its outline and the small one stays as it is
#[trial]
fn a_hollow_knob_has_no_halo_under_the_pointer() {
    assert!(outlines(KnobLook::Solid, true).len() > outlines(KnobLook::Solid, false).len(), "the solid knob gains a halo");

    let (rest, lit) = (outlines(KnobLook::Ring, false), outlines(KnobLook::Ring, true));
    assert!(!rest.is_empty(), "the ring is an outline");
    assert_eq!(rest.len(), lit.len(), "no halo round the ring");
    assert_ne!(rest, lit, "the ring lights up");

    assert_eq!(outlines(KnobLook::SmallRing, false), outlines(KnobLook::SmallRing, true), "the small ring stays as it is");
}
