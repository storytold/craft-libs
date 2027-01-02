//! The Levels output triangles are filled with the grey of the value they stand for.

use craft_ui::testing::trial;

use super::levels_editor::output_face;
use super::style::{rgb8, tones};

#[trial]
fn output_black_at_the_top_of_the_range_draws_a_white_face() {
    assert_eq!(output_face(255.0, &(0.0..=255.0), tones::BLACK), tones::WHITE);
}

#[trial]
fn output_white_at_the_bottom_of_the_range_draws_a_black_face() {
    assert_eq!(output_face(0.0, &(0.0..=255.0), tones::WHITE), tones::BLACK);
}

#[trial]
fn a_value_between_the_ends_draws_the_grey_of_that_level() {
    assert_eq!(output_face(51.0, &(0.0..=255.0), tones::BLACK), rgb8(51, 51, 51));
    assert_eq!(output_face(50.0, &(0.0..=100.0), tones::BLACK), rgb8(128, 128, 128));
}

#[trial]
fn a_value_outside_the_range_stays_at_its_nearest_end() {
    assert_eq!(output_face(300.0, &(0.0..=255.0), tones::BLACK), tones::WHITE);
    assert_eq!(output_face(-5.0, &(0.0..=255.0), tones::WHITE), tones::BLACK);
}

#[trial]
fn an_unset_value_keeps_the_fallback_face() {
    assert_eq!(output_face(f64::NAN, &(0.0..=255.0), tones::WHITE), tones::WHITE);
}
