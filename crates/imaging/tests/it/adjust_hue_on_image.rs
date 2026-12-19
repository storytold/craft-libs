//! Host-owned Hue/Saturation on-image arming, independent of adjustment values.
use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::Mixed;
use craft_imaging::ui::adjust::{HueSaturation, HueSaturationEditor};
use craft_ui::contract::Bind;
use craft_ui::testing::{Fixture, trial};
use egui::vec2;

#[trial]
fn hue_on_image_is_opt_in_and_keeps_values_and_range_bounds() {
    let original = HueSaturation::default();
    let mut ordinary = Fixture::new(move |ui| {
        HueSaturationEditor::new("Hue/Saturation", Bind::given(original)).show(ui);
    });
    ordinary.room(vec2(400.0, 640.0));
    ordinary.settle();
    assert!(ordinary.by_label("Adjust on image").is_none());

    let state = Rc::new(RefCell::new((original, false, Some(2))));
    let held = Rc::clone(&state);
    let mut offered = Fixture::new(move |ui| {
        let mut state = held.borrow_mut();
        let (value, armed, range) = &mut *state;
        let out = HueSaturationEditor::new("Hue/Saturation", Bind::bound(value)).range(*range).drag_on_image(*armed, None).show(ui);
        *range = out.shown_range;
        if let Some(next) = out.drag_on_image_changed {
            *armed = next;
        }
        assert!(out.edit.events.is_empty(), "arming does not edit the adjustment");
    });
    offered.room(vec2(400.0, 640.0));
    offered.settle();
    for expected in [false, true, false] {
        let toggle = offered.by_label("Adjust on image").expect("offered toggle");
        assert_eq!(offered.tree().toggled_of(toggle.node), Some(Mixed::Same(expected)));
        let master = offered.by_label("Master").expect("Master swatch");
        assert!(toggle.rect.right() <= master.rect.left(), "tool precedes swatches");
        assert_eq!(*state.borrow(), (original, expected, Some(2)));
        offered.click(&toggle).settle();
    }
}
