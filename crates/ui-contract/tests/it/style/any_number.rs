//! An app can set any number in a style: text and the shared helpers that step or hold by one take it.

use craft_ui::fonts::FontRef;
use craft_ui::primitives::{DocRun, DocText, steps};
use craft_ui::runtime::env::Direction;
use craft_ui::style::{DataColor, StyleCx, within};
use craft_ui::testing::{Frames, trial};
use egui::Color32;

const ODD: [f32; 8] = [0.0, -8.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::MAX, f32::MIN_POSITIVE, 1e-40];

#[trial]
fn a_text_of_any_size_is_laid_out() {
    let mut frames = Frames::new();
    frames.frame(vec![], |ui| {
        ui.label("The fonts are installed");
    });
    StyleCx::with_root(&frames.ctx, |cx| {
        for size in ODD {
            let runs = [DocRun::new("i", FontRef::proportional(), size, DataColor::new(Color32::BLACK))];
            let laid = DocText::new(&runs).layout(&frames.ctx, cx.tokens, Direction::Ltr).size();
            assert!(laid.is_finite(), "{size}: {laid}");
        }
    });
}

#[trial]
fn steps_and_bounds_of_any_number_end() {
    for odd in ODD {
        assert!(steps(0.0, 100.0, odd).count() <= 100_000, "a step of {odd}");
        assert!(steps(odd, 100.0, 1.0).count() <= 100_000, "from {odd}");
        for (least, most) in [(odd, 1.0), (1.0, odd), (odd, odd)] {
            within(5.0, least, most);
        }
    }
    assert_eq!(steps(0.0, 100.0, 0.0).count(), 0, "a step of 0 gives no places");
    assert_eq!(within(5.0, 3.0, 1.0), 3.0, "the least stands where the bounds cross");
}
