//! Stories of the gradient field: two folders of presets, a gradient from the first, and Reverse beside it.

use craft_color_ui::gradient::{ColorStop, GradientStops};
use craft_theme::Srgba;
use craft_ui::contract::ShowContainer as _;
use craft_ui::form::Field;
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

use super::{GradientField, GradientPresetGroup};

fn ramp(from: Srgba, to: Srgba) -> GradientStops {
    GradientStops::new(vec![ColorStop::new(0.0, from), ColorStop::new(1.0, to)])
}

fn groups() -> Vec<GradientPresetGroup> {
    vec![
        GradientPresetGroup::new(
            "Basics",
            vec![
                ("Black, White".to_owned(), ramp(Srgba::BLACK, Srgba::WHITE)),
                ("Sunset".to_owned(), ramp(Srgba::rgb(1.0, 0.48, 0.09), Srgba::rgb(0.69, 0.0, 0.18))),
            ],
        ),
        GradientPresetGroup::new("Pastels", vec![("Mint".to_owned(), ramp(Srgba::rgb(0.78, 0.97, 0.86), Srgba::WHITE))]),
    ]
}

#[story(GradientField<'static>, covers = [Default], drive = Drive::Never)]
fn gradient_field(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let groups = groups();
    let ((stops, reverse), at) = data.value_at("field", (ramp(Srgba::BLACK, Srgba::WHITE), Some(false)));
    let shown = Field::new("Gradient")
        .show(ui, |ui, _| GradientField::new("Gradient", at.bind(&mut *stops), &groups).reverse("Reverse", at.bind(&mut *reverse)).show(ui));
    let output = shown.inner.map(StoryOutput::from).unwrap_or_default();
    output.readout(format!("Gradient: {} colour stops, reverse {}.", stops.color.len(), reverse.unwrap_or(false)))
}
