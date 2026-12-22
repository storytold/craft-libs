//! Stories of the Levels editor: RGB with a histogram, a stale histogram, a host's rows, fields on demand, outputs
//! that keep their sides, mixed levels and a refused value.

use super::{Levels, LevelsEditor, LevelsFields, LevelsOutputs, LevelsPart};
use crate::ui::curve::stories::story_bins;
use crate::ui::histogram::{ChannelColor, HistogramData, QuarterGuides};
use craft_behavior::Mixed;
use craft_ui::contract::{Show as _, Validity};
use craft_ui::display::{Shade, Text};
use craft_ui::runtime::env::Message;
use craft_ui::style::DataChannel;
use craft_ui::testing::{Drive, Grip, StoryData, StoryOutput, story};
use craft_ui::value_drag::Thumb;
use egui::Ui;

fn identity() -> Levels {
    Levels::identity(0.0..=255.0)
}

#[story(LevelsEditor<'static>, covers = [Default], drive = Drive::DragChild(Grip::part(Thumb::PART.at(0))))]
fn levels_editor(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let bins = story_bins(0.0);
    let histogram = HistogramData::tone(&bins, ChannelColor::Channel(DataChannel::Luma));
    let (levels, levels_at) = data.value_at("levels", identity());
    let output = LevelsEditor::new("Levels", levels_at.bind(&mut *levels)).histogram(&histogram).value("RGB channel").show(ui);
    let facts = output.into();
    let l = *levels;
    let readout = format!("Input {:.3} / {:.2} / {:.3}, output {:.3} / {:.3}", l.in_black, l.gamma, l.in_white, l.out_black, l.out_white);
    Text::new(readout).shade(Shade::Muted).show(ui);
    facts
}

#[story(LevelsEditor<'static>, covers = [], drive = Drive::Never)]
fn levels_editor_stale(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let bins = story_bins(12.0);
    let histogram = HistogramData::tone(&bins, ChannelColor::Channel(DataChannel::Red));
    LevelsEditor::new("Levels", data.bind("stale", identity()))
        .channel(ChannelColor::Channel(DataChannel::Red))
        .histogram(&histogram)
        .stale(true)
        .value("Red channel")
        .show(ui)
        .into()
}

/// A host that sets the levels in its own rows: no number fields, the gamma locked, the clipped levels shaded and the
/// transfer curve drawn.
#[story(LevelsEditor<'static>, covers = [], drive = Drive::Never)]
fn levels_editor_host_rows(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let bins = story_bins(0.0);
    let histogram = HistogramData::tone(&bins, ChannelColor::Channel(DataChannel::Luma));
    LevelsEditor::new("Levels", data.bind("host", Levels::new(30.0, 1.4, 220.0, 10.0, 245.0)))
        .histogram(&histogram)
        .locked(LevelsPart::Gamma)
        .fields(LevelsFields::Never)
        .transfer()
        .value("RGB channel")
        .show(ui)
        .into()
}

/// Fields on demand, closed: each thumb's value prints under it, and a double click or Enter on a thumb opens the
/// five fields.
#[story(LevelsEditor<'static>, covers = [], drive = Drive::Never)]
fn levels_editor_on_demand(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let bins = story_bins(0.0);
    let histogram = HistogramData::tone(&bins, ChannelColor::Channel(DataChannel::Luma));
    LevelsEditor::new("Levels", data.bind("on-demand", Levels::new(18.0, 1.25, 236.0, 0.0, 255.0)))
        .histogram(&histogram)
        .fields(LevelsFields::OnDemand)
        .value("RGB channel")
        .show(ui)
        .into()
}

/// Inverted outputs that keep their sides, over a plot with quarter guides: output black stays above output white.
#[story(LevelsEditor<'static>, covers = [], drive = Drive::Never)]
fn levels_editor_kept_sides(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let bins = story_bins(0.0);
    let histogram = HistogramData::tone(&bins, ChannelColor::Channel(DataChannel::Luma));
    LevelsEditor::new("Levels", data.bind("kept-sides", Levels::new(0.0, 1.0, 255.0, 230.0, 25.0)))
        .histogram(&histogram)
        .outputs(LevelsOutputs::KeepSides)
        .guides(QuarterGuides::Lines)
        .value("RGB channel")
        .show(ui)
        .into()
}

#[story(LevelsEditor<'static>, covers = [Mixed], drive = Drive::Never)]
fn levels_editor_mixed(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    LevelsEditor::new("Levels", data.bind_mixed("mixed", Mixed::<Levels>::Mixed)).show(ui).into()
}

#[story(LevelsEditor<'static>, covers = [Invalid], drive = Drive::Never)]
fn levels_editor_invalid(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let refuse = |levels: &Levels| {
        if levels.in_black > 100.0 { Validity::Refuse(Message::new("Input black is above the limit")) } else { Validity::Ok }
    };
    LevelsEditor::new("Levels", data.bind("over", Levels::new(150.0, 1.0, 255.0, 0.0, 255.0)).check(refuse)).show(ui).into()
}
