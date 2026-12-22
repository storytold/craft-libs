//! Level plots with generated traces.

use super::{LevelCodes, LevelFrame, LevelPlot, LevelScale};
use craft_ui::contract::Show as _;
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

fn plot(ui: &mut Ui, channels: usize, scale: LevelScale) -> StoryOutput {
    let (columns, levels) = (96, 64);
    let mut counts = vec![0; columns * levels * channels];
    for channel in 0..channels {
        for column in 0..columns {
            let ramp = (column * (levels - 1) / (columns - 1) + channel * 5).min(levels - 1);
            counts[(channel * levels + ramp) * columns + column] = 100;
            counts[(channel * levels + levels / 3) * columns + column] = 35;
        }
    }
    let frame = LevelFrame::new(&counts, columns, levels, channels, 1);
    LevelPlot::new("Levels", frame, scale).show(ui).into()
}

#[story(LevelPlot<'static>, covers = [Default], drive = Drive::Never)]
fn level_plot_waveform(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    plot(ui, 1, LevelScale::percent((0.0, 1.0), LevelCodes::None))
}

#[story(LevelPlot<'static>, covers = [], drive = Drive::Never)]
fn level_plot_parade(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    plot(ui, 3, LevelScale::percent((0.0, 1.0), LevelCodes::Bits8))
}

#[story(LevelPlot<'static>, covers = [], drive = Drive::Never)]
fn level_plot_parade_with_white(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    plot(ui, 4, LevelScale::percent((0.0, 1.0), LevelCodes::None))
}

#[story(LevelPlot<'static>, covers = [], drive = Drive::Never)]
fn level_plot_unclamped_with_codes(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    plot(ui, 1, LevelScale::percent((-0.1, 1.1), LevelCodes::Float))
}

#[story(LevelPlot<'static>, covers = [], drive = Drive::Never)]
fn level_plot_nits(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    plot(ui, 1, LevelScale::nits(10_000.0))
}
