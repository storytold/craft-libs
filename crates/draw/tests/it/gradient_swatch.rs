//! `GradientSwatch`: a swatch that fills its width takes the width its body gives it, never the screen's.

use craft_color_ui::ui::gradient::{ColorStop, GradientStops};
use craft_draw::ui::gradient::GradientSwatch;
use craft_theme::Srgba;
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui::popover::Popover;
use craft_ui::testing::{Frames, trial};
use egui::Rect;
use std::cell::Cell;

#[trial]
fn gradient_swatch_popup_semantics() {
    use craft_ui::runtime::access::PopupKind;
    use craft_ui::testing::Fixture;
    let stops = GradientStops::new(vec![ColorStop::new(0., Srgba::rgb(0.9, 0.6, 0.1)), ColorStop::new(1., Srgba::rgb(0.2, 0.4, 0.9))]);
    let mut f = Fixture::new(move |ui| {
        GradientSwatch::new("Plain", &stops).show(ui);
        GradientSwatch::new("Dialog", &stops).has_popup().show(ui);
        GradientSwatch::new("Open", &stops).list_popup(true).show(ui);
        GradientSwatch::new("Closed", &stops).list_popup(false).show(ui);
    });
    f.settle();
    for (name, kind, open) in [
        ("Plain", None, None),
        ("Dialog", Some(PopupKind::Dialog), None),
        ("Open", Some(PopupKind::Listbox), Some(true)),
        ("Closed", Some(PopupKind::Listbox), Some(false)),
    ] {
        let node = f.by_label(name).unwrap().node;
        assert_eq!(f.tree().has_popup_of(node), kind);
        assert_eq!(f.tree().expanded_of(node), open);
    }
}

/// A fill-width gradient swatch in a popover that sizes to its content shows across the content's width: no wider
/// than the widest content-sized member, and wider than its chip.
#[trial]
fn a_fill_width_gradient_swatch_in_a_popover_takes_the_contents_width() {
    let stops = GradientStops::new(vec![ColorStop::new(0.0, Srgba::rgb(0.9, 0.6, 0.1)), ColorStop::new(1.0, Srgba::rgb(0.2, 0.4, 0.9))]);
    let (frame, button, swatch) = (Cell::new(Rect::NOTHING), Cell::new(Rect::NOTHING), Cell::new(Rect::NOTHING));
    Frames::new().idle(4, |ui| {
        let shown = Popover::new("Gradient", Bind::given(true)).show(ui, |ui, _| {
            button.set(Button::new("A label wider than a gradient chip, which the popover takes its width from").show(ui).rect);
            swatch.set(GradientSwatch::new("Gradient", &stops).sizing(Sizing::FillWidth).show(ui).response.rect);
        });
        frame.set(shown.output.response.rect);
    });
    let (frame, button, swatch) = (frame.get(), button.get(), swatch.get());
    assert!(frame.is_positive() && swatch.is_positive(), "the popover shows its swatch: {frame:?} {swatch:?}");
    assert!(frame.contains_rect(swatch), "the swatch lies inside the popover: {swatch:?} in {frame:?}");
    assert!(swatch.width() <= button.width() + 1.0, "the swatch never sets the width, the widest member does: {swatch:?} vs {button:?}");
    assert!(swatch.width() + 1.0 >= button.width(), "the swatch shows across the popover's content: {swatch:?} vs {button:?}");
}
