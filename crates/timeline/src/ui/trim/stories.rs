//! Examples of the trim monitor.

use super::{TrimMonitor, TrimPicture, TrimSide};
use crate::clips::TrimKind;
use craft_ui::primitives::TextureCache;
use craft_ui::testing::pictures::{TEST_CARD_SIZE, test_card};
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::{Ui, vec2};

fn monitor(ui: &mut Ui, side: TrimSide, kind: TrimKind, gap: bool) -> StoryOutput {
    let [width, height] = TEST_CARD_SIZE;
    let frame = Some((TextureCache::texture(ui.ctx(), "trim-test-card", test_card), vec2(width as f32, height as f32)));
    let outgoing = TrimPicture::new(frame, "Outgoing clip");
    let incoming = if gap { TrimPicture::new(None, "Incoming gap").placeholder("(gap)") } else { TrimPicture::new(frame, "Incoming clip") };
    TrimMonitor::new("Trim monitor", outgoing, incoming, side, kind)
        .counters(("00:00:01:00".into(), "0".into(), "0".into(), "00:00:01:01".into()))
        .show(ui)
        .into()
}

#[story(TrimMonitor<'static>, covers = [Default], drive = Drive::Never)]
fn trim_monitor_roll(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    monitor(ui, TrimSide::Both, TrimKind::Roll, false)
}

#[story(TrimMonitor<'static>, covers = [], drive = Drive::Never)]
fn trim_monitor_ripple(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    monitor(ui, TrimSide::Outgoing, TrimKind::Ripple, false)
}

#[story(TrimMonitor<'static>, covers = [], drive = Drive::Never)]
fn trim_monitor_gap(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    monitor(ui, TrimSide::Incoming, TrimKind::Trim, true)
}
