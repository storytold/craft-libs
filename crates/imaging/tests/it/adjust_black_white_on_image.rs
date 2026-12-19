//! The optional on-image tool for Black & White.

use craft_behavior::Mixed;
use craft_ui::testing::{Fixture, trial};

use craft_imaging::ui::adjust::{BlackWhite, BlackWhiteEditor};
use craft_ui::contract::Bind;

#[trial]
fn black_white_on_image_toggle_is_opt_in_and_leaves_the_value_unchanged() {
    let original = BlackWhite::default();
    let mut ordinary = Fixture::new(move |ui| {
        BlackWhiteEditor::new("Black & White", Bind::given(original)).show(ui);
    });
    ordinary.settle();
    assert!(ordinary.by_label("Adjust on image").is_none());

    let mut armed = false;
    let mut value = original;
    let mut enabled = Fixture::new(move |ui| {
        let output = BlackWhiteEditor::new("Black & White", Bind::bound(&mut value)).drag_on_image(armed, None).show(ui);
        if let Some(next) = output.drag_on_image_changed {
            armed = next;
        }
        assert_eq!(value, original);
    });
    enabled.settle();
    for armed in [false, true] {
        let toggle = enabled.by_label("Adjust on image").expect("on-image toggle");
        assert_eq!(enabled.tree().toggled_of(toggle.node), Some(Mixed::Same(armed)));
        enabled.click(&toggle).settle();
    }
    let toggle = enabled.by_label("Adjust on image").expect("on-image toggle");
    assert_eq!(enabled.tree().toggled_of(toggle.node), Some(Mixed::Same(false)));
}
