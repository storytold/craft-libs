//! Stories of safe margins over a document.

use super::SafeMargins;
use crate::canvas::testing::canvas_story::{StoryDocument, on_canvas_with, story_view};
use crate::canvas::{Canvas, RasterSource as _};
use crate::contract::Show as _;
use crate::style::DataColor;
use crate::testing::{Drive, StoryData, StoryOutput, stage, story};
use craft_behavior::kurbo::{Point, Size};
use egui::Ui;

// Builds its own canvas: `on_canvas` does not publish the document size that SafeMargins needs.
fn on_margins(ui: &mut Ui, margins: SafeMargins<'_>) -> StoryOutput {
    let document = StoryDocument::STANDARD;
    let size = document.size();
    let room = stage(ui);
    let view = story_view(room, ui.pixels_per_point(), Point::new(f64::from(size.width) / 2.0, f64::from(size.height) / 2.0), 100.0);
    let canvas = Canvas::new("Document").view(view).document(Size::new(f64::from(size.width), f64::from(size.height)));
    on_canvas_with(ui, room, canvas, Some(&document), |ui, at| {
        // The body can run more than once, so build a fresh control each time.
        let mut control = SafeMargins::new("Safe margins").zones(margins.zones);
        if let Some(color) = margins.color {
            control = control.color(color);
        }
        if margins.cross {
            control = control.cross();
        }
        if margins.edge_marks {
            control = control.edge_marks();
        }
        control.show_at(ui, at)
    })
}

#[story(SafeMargins<'static>, covers = [Default], drive = Drive::Never)]
fn safe_margins_default(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    on_margins(ui, SafeMargins::new("Safe margins"))
}

#[story(SafeMargins<'static>, covers = [Default], drive = Drive::Never)]
fn safe_margins_with_cross(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    on_margins(ui, SafeMargins::new("Safe margins").cross())
}

#[story(SafeMargins<'static>, covers = [Default], drive = Drive::Never)]
fn safe_margins_with_edge_marks(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    on_margins(ui, SafeMargins::new("Safe margins").edge_marks())
}

#[story(SafeMargins<'static>, covers = [Default], drive = Drive::Never)]
fn safe_margins_custom_colour(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let color = crate::style::rgba_color(crate::runtime::env::Env::of(ui).tokens.color.text.normal);
    on_margins(ui, SafeMargins::new("Safe margins").color(DataColor::new(color)))
}
