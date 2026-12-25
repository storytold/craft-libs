//! `DetailText`: a read-only readout that Tab stops on, ringed and showing its details while focused.

use craft_theme::{Contrast, Mode, Rgba, contrast_ratio, non_text_contrast_min};
use craft_ui::buttons::Button;
use craft_ui::contract::tooltip::DELAY;
use craft_ui::contract::{Show as _, ShowContainer as _};
use craft_ui::display::Shade;
use craft_ui::layout_components::Stack;
use craft_ui::primitives::HAlign;
use craft_ui::style::SurfaceKind;
use craft_ui::testing::style::tokens;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::DetailText;
use egui::{Id, Key, Modifiers, Rect, Shape, vec2};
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

/// In a room one line does not fit, a wrapping readout takes more lines than a cut one and stays inside the room.
#[trial]
fn a_wrapping_detail_text_goes_on_in_the_next_line() {
    let rects = Rc::new([Cell::new(Rect::NOTHING), Cell::new(Rect::NOTHING)]);
    let seen = rects.clone();
    let mut fixture = Fixture::new(move |ui| {
        let long = "a-name-without-a-single-space-that-does-not-fit-in-one-line";
        let _ = Stack::new().show(ui, |ui, _| {
            seen[0].set(DetailText::new(long, DETAILS).show(ui).rect);
            seen[1].set(DetailText::new(long, DETAILS).wraps().show(ui).rect);
        });
    });
    fixture.room(vec2(140.0, 400.0)).settle();
    let (cut, wrapped) = (rects[0].get(), rects[1].get());
    assert!(wrapped.height() > cut.height(), "{wrapped:?} is higher than {cut:?}");
    assert!(wrapped.width() <= 140.0, "{wrapped:?} stays inside the room");
}

/// The lines of a wrapping readout stand one under another by its alignment: a shorter last line in the middle of the
/// first with `Center`, at its start without.
#[trial]
fn a_centred_detail_text_centres_its_shorter_line() {
    let lines = |align: HAlign| {
        let mut fixture = Fixture::new(move |ui| {
            let _ = DetailText::new("abcdefghij-abcdefghij abc", DETAILS).wraps().align(align).show(ui);
        });
        fixture.room(vec2(140.0, 400.0)).settle();
        let shapes = fixture.frame_shapes();
        let text = shapes.iter().find_map(|shape| if let Shape::Text(text) = shape { Some(text) } else { None }).expect("the readout");
        let lines: Vec<_> = text.galley.rows.iter().map(|row| row.rect()).collect();
        assert_eq!(lines.len(), 2, "{lines:?}");
        (lines[0], lines[1])
    };
    let (first, last) = lines(HAlign::Start);
    assert!((last.left() - first.left()).abs() < 1.0, "{first:?} {last:?}");
    let (first, last) = lines(HAlign::Center);
    assert!((last.center().x - first.center().x).abs() < 1.0 && last.left() > first.left() + 1.0, "{first:?} {last:?}");
}

/// A code shows as written and is named by its letters.
#[trial]
fn a_spoken_name_replaces_the_text_for_a_screen_reader_only() {
    let mut fixture = Fixture::new(|ui| {
        let _ = DetailText::new("BCDF", DETAILS).spoken("B, C, D, F").show(ui);
    });
    fixture.settle();
    assert!(fixture.by_label("B, C, D, F").is_some(), "the node is named by the spoken text");
    assert!(fixture.texts().iter().any(|painted| painted.text == "BCDF"), "the screen shows the text");
    assert!(!fixture.texts().iter().any(|painted| painted.text == "B, C, D, F"));
}
