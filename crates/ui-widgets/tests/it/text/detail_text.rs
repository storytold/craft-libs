//! `DetailText`: a read-only readout that Tab stops on, ringed and showing its details while focused.

use craft_theme::{Contrast, Mode, Rgba, contrast_ratio, non_text_contrast_min};
use craft_ui::buttons::Button;
use craft_ui::contract::tooltip::DELAY;
use craft_ui::contract::{Show as _, ShowContainer as _};
use craft_ui::display::Shade;
use craft_ui::layout_components::Stack;
use craft_ui::style::SurfaceKind;
use craft_ui::testing::style::tokens;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::DetailText;
use egui::{Id, Key, Modifiers, Rect, Shape};
use std::cell::Cell;
use std::rc::Rc;

const DETAILS: &str = "Memory cache: 410 MiB of 1 GiB";

/// Whether the details show in a tooltip.
fn details_shown(fixture: &Fixture) -> bool {
    fixture.texts().iter().any(|painted| painted.text.contains(DETAILS))
}

/// Between two buttons on the chrome, the readout is described by its details before anything shows them; Tab
/// stops on it, rings it in a line that reads against the chrome and shows the details after the tooltip delay; the
/// next Tab moves on to the button after it.
#[trial]
fn tab_stops_on_a_detail_text_which_rings_and_shows_its_details() {
    let seen = Rc::new([Cell::new(Id::NULL), Cell::new(Id::NULL)]);
    let rect = Rc::new(Cell::new(Rect::NOTHING));
    let (ids, at) = (seen.clone(), rect.clone());
    let mut fixture = Fixture::new(move |ui| {
        let _ = Stack::new().surface(SurfaceKind::Chrome).show(ui, |ui, _| {
            let _ = Button::new("Before").show(ui);
            let text = DetailText::new("Cache: 40%", DETAILS).shade(Shade::Faint).show(ui);
            ids[0].set(text.id);
            at.set(text.rect);
            ids[1].set(Button::new("After").show(ui).response.id);
        });
    });
    fixture.theme(Mode::Light, Contrast::Standard).settle();
    let text = seen[0].get();
    assert!(fixture.tree().description(text).is_some_and(|description| description.contains(DETAILS)), "the details describe the readout");
    assert!(!details_shown(&fixture), "nothing shows the details before focus or hover");

    fixture.key(Key::Tab, Modifiers::NONE);
    assert_ne!(fixture.focused(), Some(text), "the first Tab stops on the button before the readout");
    fixture.key(Key::Tab, Modifiers::NONE);
    assert_eq!(fixture.focused(), Some(text), "Tab stops on the readout");
    fixture.advance(DELAY);
    fixture.settle();
    assert!(details_shown(&fixture), "keyboard focus shows the details");

    let chrome = tokens(Mode::Light, Contrast::Standard).color.surface.chrome;
    let center = rect.get().center();
    let ringed = fixture.frame_shapes().iter().any(|shape| {
        matches!(shape, Shape::Rect(ring) if ring.rect.center().distance(center) < 1.0
            && ring.stroke.width > 0.0
            && contrast_ratio(Rgba(ring.stroke.color.to_array()), chrome) >= non_text_contrast_min(Contrast::Standard))
    });
    assert!(ringed, "the focused readout is ringed in a line that reads against the chrome");

    fixture.key(Key::Tab, Modifiers::NONE);
    assert_eq!(fixture.focused(), Some(seen[1].get()), "the next Tab moves on to the button after the readout");
}
