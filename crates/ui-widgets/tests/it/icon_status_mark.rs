//! `IconSpec::status_badge`: a status mark on an icon is a dot in its tone's ink.

use craft_behavior::IconId;
use craft_theme::variant::Tone;
use craft_theme::{Contrast, Mode};
use craft_ui::contract::{Props as _, Show as _};
use craft_ui::display::Icon;
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::env::Env;
use craft_ui::testing::{Fixture, trial};
use egui::{Color32, Shape, Vec2};
use std::cell::Cell;
use std::rc::Rc;

/// The fills of the dots a frame paints, in paint order.
fn dots(shapes: &[Shape]) -> Vec<Color32> {
    shapes.iter().filter_map(|shape| if let Shape::Circle(circle) = shape { Some(circle.fill) } else { None }).collect()
}

/// An icon's status mark paints a dot in the ink of its tone, read from the theme the icon is shown in, so a list
/// that marks a running and a paused item needs no token read of its own and its marks follow a theme change. An icon
/// without a mark paints no dot.
#[trial]
fn a_status_mark_is_a_dot_in_its_tones_ink_in_the_theme_shown() {
    for mode in [Mode::Light, Mode::Dark] {
        let seen = Rc::new(Cell::new((Color32::TRANSPARENT, Color32::TRANSPARENT)));
        let held = seen.clone();
        let mut fixture = Fixture::new(move |ui| {
            let env = Env::of(ui);
            let tokens = env.tokens.tokens();
            let color = |[r, g, b, a]: [u8; 4]| Color32::from_rgba_unmultiplied(r, g, b, a);
            held.set((color(Tone::Good.ink(tokens).0), color(Tone::Warn.ink(tokens).0)));
            let icon = || IconSpec::svg(IconId::new("settings"));
            Icon::new(icon()).label("Stopped").id_salt("plain").show(ui);
            Icon::new(icon().status_badge(Tone::Good)).label("Running").id_salt("good").show(ui);
            Icon::new(icon().status_badge(Tone::Warn)).label("Paused").id_salt("warn").show(ui);
        });
        fixture.theme(mode, Contrast::Standard).room(Vec2::new(200.0, 200.0));
        fixture.settle();
        let (good, warn) = seen.get();
        assert_ne!(good, warn, "{mode:?}: the theme tells the good ink from the warn ink");
        assert_eq!(dots(&fixture.frame_shapes()), [good, warn], "{mode:?}: each marked icon paints one dot, in its tone's ink");
    }
}
