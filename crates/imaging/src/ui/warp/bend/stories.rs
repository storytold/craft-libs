//! Stories of the bend handle over an Arch warp of the stage's layer.

use craft_behavior::kurbo::{Point, Vec2 as DocVec};
use craft_ui::contract::{Bind, Show as _};
use craft_ui::testing::{Drive, Grip, StoryData, StoryOutput, story};
use egui::{Ui, vec2};

use crate::ui::transform_preview::stories::{Document, Zoom};
use crate::ui::warp::WarpBend;

/// Shows the handle at the top centre of the stage's layer, lifted by the bend: a horizontal style's handle moves up as
/// Bend grows.
fn show(ui: &mut Ui, bend: &mut f64) -> StoryOutput {
    let doc = Document::standard();
    let layer = doc.layer();
    let per_unit = DocVec::new(0.0, -(layer.y1 - layer.y0) / 200.0);
    let at = Point::new((layer.x0 + layer.x1) / 2.0, layer.y0) + per_unit * *bend;
    doc.canvas(ui, Zoom::Fit, None, |ui, rect| WarpBend::new("Bend", Bind::bound(&mut *bend), at, per_unit).show_at(ui, rect).into())
}

#[story(WarpBend<'static>, covers = [Default], drive = Drive::Drag(Grip::new(super::HANDLE).toward(vec2(0.0, -1.0))))]
fn default(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    show(ui, data.value("bend", 50.0))
}
