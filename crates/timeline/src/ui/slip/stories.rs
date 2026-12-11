//! Four-up slip monitor states.

use super::{SlipFrame, SlipMonitor};
use craft_ui::contract::Show as _;
use craft_ui::primitives::TextureCache;
use craft_ui::testing::pictures::{TEST_CARD_SIZE, test_card};
use craft_ui::testing::{Drive, StoryData, StoryOutput, stage_fitting, story};
use egui::{Ui, vec2};

fn shown(ui: &mut Ui, at_limit: bool, short: bool) -> StoryOutput {
    let [width, height] = TEST_CARD_SIZE;
    let frame = Some((TextureCache::texture(ui.ctx(), "slip-card", test_card), vec2(width as f32, height as f32)));
    let slot = |name| SlipFrame::new(frame, "00:00:01:00", name);
    let stage = stage_fitting(ui, |width| width * if short { 0.2 } else { 0.6 });
    SlipMonitor::new(
        "Slip monitor",
        SlipFrame::new(None, "", ""),
        slot("In"),
        slot("Out"),
        SlipFrame::new(None, "00:00:01:00", "Audio").placeholder("♪  Audio"),
    )
    .offset(("+00:00:01:00".into(), 30))
    .at_limit(at_limit)
    .show_at(ui, stage)
    .into()
}

#[story(SlipMonitor<'static>, covers = [Default], drive = Drive::Never)]
fn slip_monitor_default(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    shown(ui, false, false)
}

#[story(SlipMonitor<'static>, covers = [], drive = Drive::Never)]
fn slip_monitor_at_limit(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    shown(ui, true, false)
}

#[story(SlipMonitor<'static>, covers = [], drive = Drive::Never)]
fn slip_monitor_short_canvas(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    shown(ui, false, true)
}
